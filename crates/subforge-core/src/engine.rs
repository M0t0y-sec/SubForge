use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use subforge_asr::{
    find_sibling_whisper_server, AsrEngine, AsrOptions, AsrResult, AudioInput, CloudWhisperConfig,
    CloudWhisperEngine, DemoAsrEngine, HardwareDetector, HardwareReport, SherpaOnnxConfig,
    SherpaOnnxEngine, WhisperCppConfig, WhisperCppEngine, WhisperServerConfig, WhisperServerEngine,
};
use subforge_media::{
    burn_hard_subtitle, compute_audio_fingerprint, compute_waveform_peaks, detect_scene_cuts,
    extract_audio_pcm, extract_embedded_subtitle, mux_soft_subtitle, probe_media, split_audio_vad,
    AudioChunk, HardBurnOptions, HardwareEncoder, MediaInfo, SceneDetectConfig, SoftMuxOptions,
    VadConfig, TARGET_SAMPLE_RATE,
};
use subforge_providers::{
    ping_provider, CompositeSecretStore, FailoverChain, InMemorySecretStore, PingResult,
    ProviderClient, ProviderConfig, ProviderKind, SecretStore,
};
use subforge_subtitle::{
    apply_qa, detect_hallucination, format_subtitles, layout_segments, parse_subtitles,
    segment_words_into_cues, sidecar_subtitle_path, AssStyleConfig, BilingualMode,
    HallucinationConfig, HallucinationMetrics, LayoutConfig, QaConfig, SegmentationConfig,
    SubtitleFormat, SubtitleSegment, WordTiming,
};
use subforge_translate::{
    DeepLConfig, DeepLTranslator, DemoTranslator, FilmBrief, GlossaryEntry, LlmTranslator,
    StylePreset, TranslateRequest, TranslatedLine, TranslationLine, TranslationMode, Translator,
    PROMPT_VERSION,
};
use uuid::Uuid;

use crate::cache::ContentCache;
use crate::diagnostics::{export_diagnostics as export_diag_bundle, DiagnosticBundle};
use crate::error::{CoreError, CoreResult};
use crate::events::{EngineEvent, EventBus};
use crate::models::{
    validate_whisper_cli as check_whisper_cli_pe, ModelCategory, ModelInfo, ModelManager,
    WhisperCliCheck,
};
use crate::resource::{ResourceManager, ResourceRequirement};
use crate::storage::{atomic_write_string, Storage};
use crate::types::{
    AppSettings, CacheStats, ChunkRecord, CreateJobRequest, DashboardStats, ExportRequest,
    ExportResult, GlossaryTermRecord, JobStage, JobStatus, JobSummary, MediaRecord,
    PlayheadUpdateRequest, PlayheadUpdateResponse, ProjectRecord, ProviderRecord, SegmentRecord,
    StageStatus, TaskPriority, TaskRunRecord, TranslationRecord, WordTimingRecord,
};

#[derive(Clone, Default)]
struct JobControl {
    pause_requested: Arc<AtomicBool>,
    cancel_requested: Arc<AtomicBool>,
}

/// Primary facade for SubForge's core engine, consumed by `subforge-cli`,
/// `LocalServer` (HTTP/WS for mpv/PotPlayer), and `apps/desktop/src-tauri`.
#[derive(Clone)]
pub struct SubForgeEngine {
    storage: Storage,
    cache: ContentCache,
    models: ModelManager,
    events: EventBus,
    resources: ResourceManager,
    secrets: Arc<dyn SecretStore>,
    data_dir: PathBuf,
    controls: Arc<Mutex<HashMap<String, JobControl>>>,
    recovered_jobs: Arc<Vec<String>>,
    hardware_cache: Arc<OnceLock<HardwareReport>>,
    asr_server_pool: Arc<Mutex<HashMap<(PathBuf, PathBuf), Arc<dyn AsrEngine>>>>,
    http: reqwest::Client,
}

impl SubForgeEngine {
    /// Open a persistent SubForge engine backed by SQLite WAL in `data_dir`.
    /// Automatically runs crash recovery for any interrupted jobs from a previous run.
    pub fn open<P: AsRef<Path>>(data_dir: P) -> CoreResult<Self> {
        let data_dir = data_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&data_dir)?;
        let db_path = data_dir.join("subforge.db");
        let models_dir = data_dir.join("models");
        let vault_path = data_dir.join("secrets.vault.json");

        let storage = Storage::open(&db_path)?;
        let secrets: Arc<dyn SecretStore> = Arc::new(CompositeSecretStore::new(
            "SubForge",
            &vault_path,
            "subforge-local-vault-v1",
        ));
        Self::from_parts(storage, models_dir, data_dir, secrets)
    }

    /// Open using the OS-standard local application data directory (`%LOCALAPPDATA%/SubForge`).
    pub fn open_default() -> CoreResult<Self> {
        let dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("SubForge");
        Self::open(dir)
    }

    /// Open an isolated in-memory engine for tests.
    pub fn open_in_memory<P: AsRef<Path>>(models_dir: P) -> CoreResult<Self> {
        let storage = Storage::open_in_memory()?;
        let secrets: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
        Self::from_parts(
            storage,
            models_dir.as_ref().to_path_buf(),
            models_dir.as_ref().to_path_buf(),
            secrets,
        )
    }

    fn from_parts(
        storage: Storage,
        models_dir: PathBuf,
        data_dir: PathBuf,
        secrets: Arc<dyn SecretStore>,
    ) -> CoreResult<Self> {
        let settings = storage.get_settings()?;
        let events = EventBus::new(1024);
        let cache = ContentCache::new(storage.clone());
        let models = ModelManager::new(&models_dir, events.clone());
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let resources = ResourceManager::new(
            settings.max_vram_mb,
            cpu_cores,
            settings.max_api_concurrency,
        );

        let recovered = storage.recover_interrupted_jobs()?;
        for job_id in &recovered {
            if let Ok(Some(job)) = storage.get_job(job_id) {
                events.publish(EngineEvent::RecoveryNotice {
                    job_id: job.job_id,
                    media_id: job.media_id,
                    kind: "crash_recovery".to_string(),
                    message: "Interrupted job recovered from SQLite WAL checkpoints.".to_string(),
                    action_taken: "Paused job and reset in-flight chunks to pending for resume."
                        .to_string(),
                    timestamp: Utc::now().to_rfc3339(),
                });
            }
        }

        // Seed default provider entries if none exist yet, and ensure Ollama is always present.
        if storage.list_providers()?.is_empty() {
            seed_default_providers(&storage)?;
        }
        ensure_ollama_provider(&storage, &models, &settings)?;

        let http = reqwest::Client::builder()
            .user_agent("SubForge/0.1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Ok(Self {
            storage,
            cache,
            models,
            events,
            resources,
            secrets,
            data_dir,
            controls: Arc::new(Mutex::new(HashMap::new())),
            recovered_jobs: Arc::new(recovered),
            hardware_cache: Arc::new(OnceLock::new()),
            asr_server_pool: Arc::new(Mutex::new(HashMap::new())),
            http,
        })
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    pub fn cache(&self) -> &ContentCache {
        &self.cache
    }

    pub fn models(&self) -> &ModelManager {
        &self.models
    }

    pub fn events(&self) -> &EventBus {
        &self.events
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }

    pub fn resources(&self) -> &ResourceManager {
        &self.resources
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn recovered_job_ids(&self) -> Vec<String> {
        (*self.recovered_jobs).clone()
    }

    // -------------------------------------------------------------------------
    // Hardware & Media Probe
    // -------------------------------------------------------------------------

    pub fn detect_hardware(&self) -> HardwareReport {
        self.hardware_cache
            .get_or_init(HardwareDetector::detect)
            .clone()
    }

    pub async fn probe_media<P: AsRef<Path>>(&self, path: P) -> CoreResult<MediaInfo> {
        probe_media(path)
            .await
            .map_err(|e| CoreError::Media(e.to_string()))
    }

    // -------------------------------------------------------------------------
    // Projects, Jobs, Dashboard
    // -------------------------------------------------------------------------

    pub fn list_projects(&self) -> CoreResult<Vec<ProjectRecord>> {
        self.storage.list_projects()
    }

    pub fn delete_project(&self, project_id: &str) -> CoreResult<bool> {
        self.storage.delete_project(project_id)
    }

    pub fn list_jobs(&self) -> CoreResult<Vec<JobSummary>> {
        self.storage.list_jobs()
    }

    pub fn get_job(&self, job_id: &str) -> CoreResult<Option<JobSummary>> {
        self.storage.get_job(job_id)
    }

    pub fn get_media(&self, media_id: &str) -> CoreResult<Option<MediaRecord>> {
        self.storage.get_media(media_id)
    }

    pub fn get_media_by_project(&self, project_id: &str) -> CoreResult<Option<MediaRecord>> {
        self.storage.get_media_by_project(project_id)
    }

    pub fn get_dashboard_stats(&self) -> CoreResult<DashboardStats> {
        self.storage.get_dashboard_stats()
    }

    pub fn cache_stats(&self) -> CoreResult<CacheStats> {
        self.cache.stats()
    }

    /// Create a new transcription/translation job in SQLite and spawn it asynchronously.
    pub fn create_job(&self, request: CreateJobRequest) -> CoreResult<JobSummary> {
        let (job, req) = self.prepare_job_records(request)?;
        let engine = self.clone();
        let job_id = job.job_id.clone();
        tokio::spawn(async move {
            if let Err(err) = engine.execute_job_pipeline(&job_id).await {
                tracing::error!(job_id = %job_id, error = %err, "Background pipeline failed");
            }
        });
        let _ = req;
        Ok(job)
    }

    /// Create a job and await full pipeline completion (ideal for CLI & integration tests).
    pub async fn run_job_to_completion(&self, request: CreateJobRequest) -> CoreResult<JobSummary> {
        let (job, _) = self.prepare_job_records(request)?;
        self.execute_job_pipeline(&job.job_id).await?;
        self.storage
            .get_job(&job.job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Job '{}'", job.job_id)))
    }

    fn prepare_job_records(
        &self,
        request: CreateJobRequest,
    ) -> CoreResult<(JobSummary, CreateJobRequest)> {
        if request.input_path.trim().is_empty() {
            return Err(CoreError::InvalidArgument(
                "input_path cannot be empty".to_string(),
            ));
        }

        let input_path = PathBuf::from(&request.input_path);
        let default_name = input_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled")
            .to_string();
        let name = request
            .project_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_name);

        let now = Utc::now().to_rfc3339();
        let project_id = format!("proj_{}", Uuid::new_v4().simple());
        let media_id = format!("media_{}", Uuid::new_v4().simple());
        let job_id = format!("job_{}", Uuid::new_v4().simple());

        let project = ProjectRecord {
            id: project_id.clone(),
            name: name.clone(),
            source_lang: request.source_lang.clone(),
            target_lang: request.target_lang.clone(),
            style_preset: request.style_preset.clone(),
            status: "queued".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        self.storage.upsert_project(&project)?;

        let media = MediaRecord {
            id: media_id.clone(),
            project_id: project_id.clone(),
            path: request.input_path.clone(),
            audio_hash: None,
            duration_secs: 0.0,
            src_lang: request.source_lang.clone(),
            video_codec: None,
            audio_codec: None,
            width: None,
            height: None,
            waveform_peaks: Vec::new(),
            created_at: now.clone(),
        };
        self.storage.upsert_media(&media)?;

        let fmt = parse_subtitle_format(&request.output_format);
        let output_path = request.output_path.clone().unwrap_or_else(|| {
            sidecar_subtitle_path(&input_path, Some(&request.target_lang), fmt)
                .to_string_lossy()
                .to_string()
        });

        let mut stage_progress = HashMap::new();
        for st in ["extract", "asr", "translate", "layout", "export"] {
            stage_progress.insert(st.to_string(), 0.0);
        }

        let job = JobSummary {
            job_id: job_id.clone(),
            project_id,
            media_id,
            name,
            input_path: request.input_path.clone(),
            output_path: Some(output_path),
            source_lang: request.source_lang.clone(),
            target_lang: request.target_lang.clone(),
            asr_engine: request.asr_engine.clone(),
            translator: request.translator.clone(),
            translation_mode: request.translation_mode.clone(),
            output_format: request.output_format.clone(),
            bilingual: request.bilingual,
            status: JobStatus::Queued,
            current_stage: JobStage::Probe,
            progress: 0.0,
            stage_progress,
            completed_chunks: 0,
            total_chunks: 0,
            segment_count: 0,
            duration_secs: 0.0,
            realtime_factor: 0.0,
            eta_seconds: None,
            cost_usd: 0.0,
            priority: request.priority,
            error: None,
            recovery_log: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        };
        self.storage.upsert_job(&job, &request)?;
        Ok((job, request))
    }

    pub fn pause_job(&self, job_id: &str) -> CoreResult<JobSummary> {
        let (mut job, req) = self
            .storage
            .get_job_with_request(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Job '{}'", job_id)))?;
        if let Ok(guard) = self.controls.lock() {
            if let Some(ctrl) = guard.get(job_id) {
                ctrl.pause_requested.store(true, Ordering::SeqCst);
            }
        }
        job.status = JobStatus::Paused;
        job.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_job(&job, &req)?;
        Ok(job)
    }

    pub fn cancel_job(&self, job_id: &str) -> CoreResult<JobSummary> {
        let (mut job, req) = self
            .storage
            .get_job_with_request(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Job '{}'", job_id)))?;
        if let Ok(guard) = self.controls.lock() {
            if let Some(ctrl) = guard.get(job_id) {
                ctrl.cancel_requested.store(true, Ordering::SeqCst);
            }
        }
        job.status = JobStatus::Cancelled;
        job.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_job(&job, &req)?;
        Ok(job)
    }

    /// Delete a job cleanly: cancels it if active, removes its `JobControl` handle,
    /// deletes the job & its `task_runs`, and cascades deletion to orphaned `media`
    /// (chunks/segments/translations) and `project` records when no other jobs reference them.
    pub fn delete_job(&self, job_id: &str) -> CoreResult<bool> {
        if let Ok(mut guard) = self.controls.lock() {
            if let Some(ctrl) = guard.remove(job_id) {
                ctrl.cancel_requested.store(true, Ordering::SeqCst);
            }
        }
        self.storage.delete_job_cascade(job_id)
    }

    /// Delete all finished jobs (`completed`, `failed`, `cancelled`) with cascade cleanup,
    /// leaving active (`running`, `queued`) and `paused` jobs intact.
    pub fn clear_finished_jobs(&self) -> CoreResult<usize> {
        let finished_ids = self.storage.list_finished_job_ids()?;
        let mut deleted_count = 0usize;
        for id in finished_ids {
            if self.delete_job(&id)? {
                deleted_count += 1;
            }
        }
        Ok(deleted_count)
    }

    /// Resume a paused/failed/interrupted job asynchronously from its last completed chunk checkpoint.
    pub fn resume_job(&self, job_id: &str) -> CoreResult<JobSummary> {
        let (mut job, req) = self
            .storage
            .get_job_with_request(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Job '{}'", job_id)))?;
        if job.status == JobStatus::Completed {
            return Ok(job);
        }
        job.status = JobStatus::Queued;
        job.error = None;
        job.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_job(&job, &req)?;

        let engine = self.clone();
        let id = job_id.to_string();
        tokio::spawn(async move {
            if let Err(err) = engine.execute_job_pipeline(&id).await {
                tracing::error!(job_id = %id, error = %err, "Resumed pipeline failed");
            }
        });
        Ok(job)
    }

    /// Resume a job and await completion (used by `subforge resume <job_id>`).
    pub async fn resume_job_to_completion(&self, job_id: &str) -> CoreResult<JobSummary> {
        let (mut job, req) = self
            .storage
            .get_job_with_request(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Job '{}'", job_id)))?;
        if job.status == JobStatus::Completed {
            return Ok(job);
        }
        job.status = JobStatus::Queued;
        job.error = None;
        job.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_job(&job, &req)?;

        self.execute_job_pipeline(job_id).await?;
        self.storage
            .get_job(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Job '{}'", job_id)))
    }

    /// Watch-and-translate playhead reprioritization for mpv / PotPlayer plugins.
    pub fn prioritize_playhead(
        &self,
        req: PlayheadUpdateRequest,
    ) -> CoreResult<PlayheadUpdateResponse> {
        let settings = self.storage.get_settings()?;
        let window_ms = settings.watch_buffer_seconds.saturating_mul(1_000).max(60_000);

        let mut media = if let Some(mid) = &req.media_id {
            self.storage.get_media(mid)?
        } else {
            None
        };
        if media.is_none() {
            if let Some(path) = &req.media_path {
                media = self.storage.find_media_by_path(path)?;
            }
        }

        let mut job = if let Some(ref m) = media {
            self.storage.find_job_by_media(&m.id)?
        } else {
            None
        };

        // If player requests auto_start and no job exists yet, launch a LiveWatch priority job!
        if job.is_none() && req.auto_start {
            if let Some(path) = &req.media_path {
                let target_lang = req
                    .target_lang
                    .clone()
                    .unwrap_or_else(|| settings.default_target_lang.clone());
                let create_req = CreateJobRequest {
                    input_path: path.clone(),
                    target_lang,
                    asr_engine: settings.default_asr_engine.clone(),
                    translator: settings.default_translator.clone(),
                    translation_mode: settings.default_translation_mode.clone(),
                    style_preset: settings.default_style_preset.clone(),
                    output_format: settings.default_output_format.clone(),
                    bilingual: settings.default_bilingual,
                    priority: TaskPriority::LiveWatch,
                    playhead_ms: Some(req.position_ms),
                    ..Default::default()
                };
                let created = self.create_job(create_req)?;
                media = self.storage.get_media(&created.media_id)?;
                job = Some(created);
            }
        }

        let Some(m) = media else {
            return Ok(PlayheadUpdateResponse {
                job_id: None,
                media_id: None,
                prioritized_chunks: 0,
                subtitle_path: None,
                ready_segments: 0,
                status: "idle".to_string(),
            });
        };

        let prioritized = self.storage.reprioritize_chunks_around_playhead(
            &m.id,
            req.position_ms,
            window_ms,
        )?;
        let ready_segments = self.storage.list_segments(&m.id)?.len();
        let (job_id, subtitle_path, status) = match job {
            Some(j) => (
                Some(j.job_id),
                j.output_path,
                j.status.as_str().to_string(),
            ),
            None => (None, None, "ready".to_string()),
        };

        Ok(PlayheadUpdateResponse {
            job_id,
            media_id: Some(m.id),
            prioritized_chunks: prioritized,
            subtitle_path,
            ready_segments,
            status,
        })
    }

    // -------------------------------------------------------------------------
    // Core Streaming DAG Pipeline
    // -------------------------------------------------------------------------

    async fn execute_job_pipeline(&self, job_id: &str) -> CoreResult<()> {
        let control = JobControl::default();
        if let Ok(mut guard) = self.controls.lock() {
            guard.insert(job_id.to_string(), control.clone());
        }

        let result = self.run_pipeline_inner(job_id, &control).await;

        if let Ok(mut guard) = self.controls.lock() {
            guard.remove(job_id);
        }

        if let Err(ref err) = result {
            if let Ok(Some((mut job, req))) = self.storage.get_job_with_request(job_id) {
                if !matches!(job.status, JobStatus::Paused | JobStatus::Cancelled) {
                    let now = Utc::now().to_rfc3339();
                    job.status = JobStatus::Failed;
                    job.error = Some(err.to_string());
                    job.updated_at = now.clone();
                    let _ = self.storage.upsert_job(&job, &req);
                    if let Ok(Some(mut proj)) = self.storage.get_project(&job.project_id) {
                        proj.status = "failed".to_string();
                        proj.updated_at = now;
                        let _ = self.storage.upsert_project(&proj);
                    }
                    self.events.publish(EngineEvent::JobFailed {
                        job_id: job.job_id.clone(),
                        project_id: job.project_id.clone(),
                        media_id: job.media_id.clone(),
                        error: err.to_string(),
                        recoverable: true,
                    });
                }
            }
        }
        result
    }

    async fn run_pipeline_inner(&self, job_id: &str, control: &JobControl) -> CoreResult<()> {
        let started_wall = Instant::now();
        let (mut job, req) = self
            .storage
            .get_job_with_request(job_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Job '{}'", job_id)))?;
        let mut media = self
            .storage
            .get_media(&job.media_id)?
            .ok_or_else(|| CoreError::NotFound(format!("Media '{}'", job.media_id)))?;
        let settings = self.storage.get_settings()?;

        job.status = JobStatus::Running;
        job.current_stage = JobStage::Probe;
        job.error = None;
        job.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_job(&job, &req)?;
        self.emit_stage(&job, JobStage::Probe, StageStatus::Running, 0.0, None);

        // ---------------------------------------------------------------------
        // Stage 1: Probe Media (ffprobe)
        // ---------------------------------------------------------------------
        let input_path = PathBuf::from(&req.input_path);
        let media_info = probe_media(&input_path)
            .await
            .map_err(|e| CoreError::Media(format!("ffprobe failed: {e}")))?;

        media.duration_secs = media_info.duration_ms as f64 / 1000.0;
        if let Some(v) = media_info.video_streams.first() {
            media.video_codec = Some(v.codec.clone());
            media.width = Some(v.width);
            media.height = Some(v.height);
        }
        if let Some(a) = media_info.audio_streams.first() {
            media.audio_codec = Some(a.codec.clone());
            if media.src_lang.is_none() {
                media.src_lang = a.language.clone();
            }
        }
        job.duration_secs = media.duration_secs;
        job.current_stage = JobStage::Extract;
        job.stage_progress.insert("extract".into(), 0.15);
        job.progress = 0.03;
        job.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_media(&media)?;
        self.storage.upsert_job(&job, &req)?;
        self.emit_stage(&job, JobStage::Probe, StageStatus::Completed, 1.0, None);
        self.emit_stage(
            &job,
            JobStage::Extract,
            StageStatus::Running,
            0.15,
            Some(format!("Media duration {:.1}s probed; extracting audio", media.duration_secs)),
        );
        self.events.publish(EngineEvent::JobProgress {
            job_id: job.job_id.clone(),
            project_id: job.project_id.clone(),
            media_id: media.id.clone(),
            stage: JobStage::Extract,
            progress: job.progress,
            completed_chunks: 0,
            total_chunks: 0,
            realtime_factor: 0.0,
            eta_seconds: None,
            cost_usd: job.cost_usd,
            message: Some("Audio extraction started".to_string()),
        });

        // Optional shortcut: extract embedded text subtitle track directly and skip ASR.
        let mut embedded_segments: Option<Vec<SubtitleSegment>> = None;
        if req.use_embedded_subtitles {
            if let Some(sub_stream) = media_info.subtitle_streams.iter().find(|s| s.is_text_based) {
                if let Ok(raw_srt) =
                    extract_embedded_subtitle(&input_path, sub_stream.index, "srt").await
                {
                    if let Ok(parsed) = parse_subtitles(&raw_srt, SubtitleFormat::Srt) {
                        if !parsed.is_empty() {
                            embedded_segments = Some(parsed);
                        }
                    }
                }
            }
        }

        // Prepare engines (preferring resident WhisperServerEngine when whisper-server.exe exists!)
        let (asr_engine, is_cold_cli_whisper) = self.build_asr_engine_with_mode(&req)?;
        let translator = self.build_translator(&req)?;
        let confirmed_glossary = self.load_confirmed_glossary(&job.project_id)?;
        let style_preset = parse_style_preset(&req.style_preset);
        let translation_mode = parse_translation_mode(&req.translation_mode);
        let export_fmt = parse_subtitle_format(&req.output_format);
        let bilingual_mode = parse_bilingual_mode(req.bilingual, &req.bilingual_mode);
        let output_path = job
            .output_path
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                sidecar_subtitle_path(&input_path, Some(&req.target_lang), export_fmt)
            });

        let mut scene_cuts: Vec<u64> = Vec::new();

        if let Some(mut pre_segments) = embedded_segments {
            // Fast path: translate embedded subtitles directly!
            job.current_stage = JobStage::Translate;
            job.stage_progress.insert("extract".into(), 1.0);
            job.stage_progress.insert("asr".into(), 1.0);
            self.storage.upsert_job(&job, &req)?;

            if !req.skip_translation {
                let src_lang = req
                    .source_lang
                    .clone()
                    .or_else(|| media.src_lang.clone())
                    .unwrap_or_else(|| "en".to_string());
                let tr_lines: Vec<TranslationLine> = pre_segments
                    .iter()
                    .enumerate()
                    .map(|(i, s)| TranslationLine::new((i + 1) as u64, s.start_ms, s.end_ms, &s.text))
                    .collect();
                let mut tr_req = TranslateRequest::new(tr_lines, &src_lang, &req.target_lang);
                tr_req.mode = translation_mode;
                tr_req.style = style_preset;
                tr_req.glossary = confirmed_glossary.clone();
                tr_req.auto_generate_brief = translation_mode != TranslationMode::Fast;
                let tr_res = translator
                    .translate_batch(&tr_req)
                    .await
                    .map_err(|e| CoreError::Pipeline(format!("Translation failed: {e}")))?;
                for (seg, translated) in pre_segments.iter_mut().zip(tr_res.lines.into_iter()) {
                    seg.translated_text = Some(translated.translated_text);
                }
                job.cost_usd += tr_res.total_cost_usd;
            }

            let records = segments_to_records(&media.id, 0, &pre_segments, Some(&req.target_lang));
            self.storage.replace_all_segments(&media.id, &records)?;
        } else {
            // -----------------------------------------------------------------
            // Stage 2: Extract 16kHz Mono PCM + Waveform Peaks (in-memory pipe)
            // -----------------------------------------------------------------
            let _cpu_lease = self
                .resources
                .acquire(ResourceRequirement::cpu_work(1, req.priority))
                .await;

            let pcm = extract_audio_pcm(&input_path, None)
                .await
                .map_err(|e| CoreError::Media(format!("Audio extraction failed: {e}")))?;
            let fingerprint = compute_audio_fingerprint(&pcm.samples);
            let waveform = compute_waveform_peaks(&pcm.samples, pcm.sample_rate, 240);
            media.audio_hash = Some(fingerprint.blake3_hex.clone());
            media.waveform_peaks = waveform.peaks;
            self.storage.upsert_media(&media)?;

            // Only run CPU video-frame scene-cut detection on short clips (<= 180s) to avoid
            // decoding hundreds of thousands of frames on full-length movies.
            if !media_info.video_streams.is_empty() && media.duration_secs <= 180.0 {
                if let Ok(cuts) = detect_scene_cuts(&input_path, &SceneDetectConfig::default()).await
                {
                    scene_cuts = cuts;
                }
            }

            job.stage_progress.insert("extract".into(), 1.0);
            job.progress = 0.12;
            self.storage.upsert_job(&job, &req)?;
            self.emit_stage(&job, JobStage::Extract, StageStatus::Completed, 1.0, None);
            drop(_cpu_lease);

            if self.check_control(control, &mut job, &req)? {
                return Ok(());
            }

            // -----------------------------------------------------------------
            // Stage 3: VAD Chunking
            //   - Resident WhisperServer / Cloud / Demo: 20-30s chunks for fast streaming
            //   - Cold-start whisper-cli fallback: 120-150s chunks (5x fewer model reloads)
            // -----------------------------------------------------------------
            job.current_stage = JobStage::Vad;
            self.emit_stage(&job, JobStage::Vad, StageStatus::Running, 0.0, None);
            let vad_cfg = if is_cold_cli_whisper {
                VadConfig {
                    min_chunk_ms: 120_000,
                    max_chunk_ms: 150_000,
                    ..VadConfig::default()
                }
            } else {
                VadConfig::default()
            };
            let mut audio_chunks = split_audio_vad(&pcm.samples, &vad_cfg);
            if audio_chunks.is_empty() && !pcm.samples.is_empty() {
                // Fallback when synthetic test clips are uniform tone/silence.
                let dur_ms = ((pcm.samples.len() as f64 / TARGET_SAMPLE_RATE as f64) * 1000.0)
                    .round() as u64;
                audio_chunks.push(AudioChunk {
                    idx: 0,
                    start_ms: 0,
                    end_ms: dur_ms.max(1_000),
                    samples: pcm.samples.clone(),
                    skipped_silence_ratio: 0.0,
                });
            }

            // Reconcile chunks with persisted checkpoints so resume skips finished chunks!
            let existing_chunks = self.storage.list_chunks(&media.id)?;
            if existing_chunks.is_empty() {
                let now = Utc::now().to_rfc3339();
                let chunk_records: Vec<ChunkRecord> = audio_chunks
                    .iter()
                    .map(|c| {
                        let ch_hash = compute_audio_fingerprint(&c.samples).blake3_hex;
                        ChunkRecord {
                            id: format!("chunk_{}_{}", media.id, c.idx),
                            media_id: media.id.clone(),
                            idx: c.idx as i32,
                            start_ms: c.start_ms,
                            end_ms: c.end_ms,
                            stage: "asr".to_string(),
                            status: "pending".to_string(),
                            audio_hash: Some(ch_hash),
                            priority: req.priority as i32,
                            attempts: 0,
                            last_error: None,
                            updated_at: now.clone(),
                        }
                    })
                    .collect();
                self.storage.upsert_chunks(&chunk_records)?;
                if let Some(pos_ms) = req.playhead_ms {
                    let window_ms = settings.watch_buffer_seconds.saturating_mul(1_000).max(60_000);
                    let _ = self.storage.reprioritize_chunks_around_playhead(
                        &media.id,
                        pos_ms,
                        window_ms,
                    );
                }
            }

            let chunk_map: HashMap<i32, AudioChunk> = audio_chunks
                .into_iter()
                .map(|c| (c.idx as i32, c))
                .collect();
            let total_chunks = chunk_map.len();
            let initial_completed = self
                .storage
                .list_chunks(&media.id)?
                .iter()
                .filter(|c| c.status == "completed")
                .count();
            job.total_chunks = total_chunks;
            job.completed_chunks = initial_completed;
            self.storage.upsert_job(&job, &req)?;
            self.emit_stage(&job, JobStage::Vad, StageStatus::Completed, 1.0, None);

            // -----------------------------------------------------------------
            // Stages 4-6: TRUE Streaming Concurrent ASR -> Parallel Translation
            // -----------------------------------------------------------------
            struct AsrChunkMsg {
                chunk_id: String,
                chunk_idx: i32,
                attempts: i32,
                segments: Vec<SubtitleSegment>,
                detected_lang: Option<String>,
            }

            struct TranslatedBatchDone {
                chunk_indices: Vec<i32>,
                segments: Vec<SegmentRecord>,
                tail_context: Vec<TranslatedLine>,
                cost_usd: f64,
            }

            let (asr_tx, mut asr_rx) = tokio::sync::mpsc::channel::<CoreResult<AsrChunkMsg>>(32);
            let asr_engine_bg = Arc::clone(&asr_engine);
            let engine_asr = self.clone();
            let control_asr = control.clone();
            let media_id_asr = media.id.clone();
            let job_id_asr = job.job_id.clone();
            let project_id_asr = job.project_id.clone();
            let req_asr = req.clone();
            let media_duration = media.duration_secs;

            // Producer task: transcribes pending chunks in priority order & streams immediately
            let asr_handle = tokio::spawn(async move {
                let mut prev_prompt: Option<String> = None;
                let mut asr_done = initial_completed;
                let mut handled_indices: std::collections::HashSet<i32> =
                    std::collections::HashSet::new();

                loop {
                    if control_asr.cancel_requested.load(Ordering::SeqCst)
                        || control_asr.pause_requested.load(Ordering::SeqCst)
                    {
                        break;
                    }

                    let mut persisted = match engine_asr.storage.list_chunks(&media_id_asr) {
                        Ok(list) => list,
                        Err(e) => {
                            let _ = asr_tx.send(Err(e)).await;
                            break;
                        }
                    };
                    persisted.retain(|c| c.status != "completed" && !handled_indices.contains(&c.idx));
                    if persisted.is_empty() {
                        break;
                    }
                    persisted.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.idx.cmp(&b.idx)));
                    let next_chunk = persisted.remove(0);
                    handled_indices.insert(next_chunk.idx);

                    let Some(audio_chunk) = chunk_map.get(&next_chunk.idx) else {
                        let _ = engine_asr.storage.update_chunk_status(
                            &media_id_asr,
                            next_chunk.idx,
                            "export",
                            "completed",
                            next_chunk.attempts + 1,
                            None,
                        );
                        continue;
                    };

                    let _ = engine_asr.storage.update_chunk_status(
                        &media_id_asr,
                        next_chunk.idx,
                        "asr",
                        "running",
                        next_chunk.attempts + 1,
                        None,
                    );

                    let chunk_hash = next_chunk.audio_hash.clone().unwrap_or_else(|| {
                        compute_audio_fingerprint(&audio_chunk.samples).blake3_hex
                    });
                    let asr_model_id = req_asr
                        .asr_model
                        .as_deref()
                        .unwrap_or(asr_engine_bg.name());
                    let asr_params_sig = format!(
                        "lang={:?};engine={}",
                        req_asr.source_lang,
                        asr_engine_bg.name()
                    );
                    let asr_key =
                        ContentCache::asr_cache_key(&chunk_hash, asr_model_id, &asr_params_sig);

                    let asr_started = Instant::now();
                    let asr_result: CoreResult<AsrResult> = match engine_asr.cache.get::<AsrResult>(&asr_key) {
                        Ok(Some(cached)) => Ok(cached),
                        Ok(None) => {
                            let _asr_lease = engine_asr
                                .resources
                                .acquire(ResourceRequirement::asr_local(1024, req_asr.priority))
                                .await;
                            let audio_input = AudioInput::new(
                                audio_chunk.samples.clone(),
                                TARGET_SAMPLE_RATE,
                                audio_chunk.start_ms,
                            );
                            let mut asr_opts = AsrOptions {
                                language: req_asr.source_lang.clone(),
                                initial_prompt: prev_prompt.clone(),
                                temperature: 0.0,
                                ..Default::default()
                            };
                            match asr_engine_bg.transcribe(&audio_input, &asr_opts).await {
                                Ok(mut res) => {
                                    let has_hallucination = res.segments.iter().any(|seg| {
                                        detect_hallucination(
                                            &HallucinationMetrics {
                                                text: seg.text.clone(),
                                                avg_logprob: Some(seg.avg_logprob),
                                                no_speech_prob: Some(seg.no_speech_prob),
                                                compression_ratio: Some(seg.compression_ratio),
                                            },
                                            &HallucinationConfig::default(),
                                        )
                                        .is_hallucination
                                    });
                                    if has_hallucination {
                                        asr_opts.temperature = 0.4;
                                        asr_opts.initial_prompt = None;
                                        if let Ok(retried) =
                                            asr_engine_bg.transcribe(&audio_input, &asr_opts).await
                                        {
                                            res = retried;
                                        }
                                        let notice = format!(
                                            "Chunk #{} flagged by hallucination guard; retried at temperature 0.4 without prior prompt.",
                                            next_chunk.idx
                                        );
                                        engine_asr.events.publish(EngineEvent::RecoveryNotice {
                                            job_id: job_id_asr.clone(),
                                            media_id: media_id_asr.clone(),
                                            kind: "hallucination".to_string(),
                                            message: notice,
                                            action_taken: "Re-decoded chunk with temperature=0.4"
                                                .to_string(),
                                            timestamp: Utc::now().to_rfc3339(),
                                        });
                                    }
                                    let _ = engine_asr.cache.put(&asr_key, "asr", &res, 0.001);
                                    Ok(res)
                                }
                                Err(e) => Err(CoreError::Pipeline(format!("ASR failed: {e}"))),
                            }
                        }
                        Err(e) => Err(e),
                    };

                    let asr_res = match asr_result {
                        Ok(r) => r,
                        Err(e) => {
                            let _ = asr_tx.send(Err(e)).await;
                            break;
                        }
                    };

                    if let Some(last_seg) = asr_res.segments.last() {
                        let snippet: String = last_seg.text.chars().take(120).collect();
                        if !snippet.trim().is_empty() {
                            prev_prompt = Some(snippet);
                        }
                    }

                    let _ = engine_asr.storage.insert_task_run(&TaskRunRecord {
                        id: format!("run_{}", Uuid::new_v4().simple()),
                        job_id: job_id_asr.clone(),
                        chunk_id: Some(next_chunk.id.clone()),
                        stage: "asr".to_string(),
                        provider: asr_engine_bg.name().to_string(),
                        status: "completed".to_string(),
                        attempts: next_chunk.attempts + 1,
                        error: None,
                        tokens: 0,
                        cost_usd: 0.0,
                        duration_ms: asr_started.elapsed().as_millis() as u64,
                        created_at: Utc::now().to_rfc3339(),
                    });

                    let chunk_segments = build_chunk_subtitle_segments(&asr_res);
                    let detected_lang = if !asr_res.language.is_empty() {
                        Some(asr_res.language.clone())
                    } else {
                        None
                    };

                    // Save raw ASR segments immediately so progress is checkpointed even if translation pauses
                    let raw_records = segments_to_records(&media_id_asr, next_chunk.idx, &chunk_segments, None);
                    let _ = engine_asr
                        .storage
                        .replace_chunk_segments(&media_id_asr, next_chunk.idx, &raw_records);

                    asr_done += 1;
                    let asr_frac = if total_chunks > 0 {
                        (asr_done as f32 / total_chunks as f32).min(1.0)
                    } else {
                        1.0
                    };
                    engine_asr.events.publish(EngineEvent::StageUpdate {
                        job_id: job_id_asr.clone(),
                        stage: JobStage::Asr,
                        status: if asr_done >= total_chunks {
                            StageStatus::Completed
                        } else {
                            StageStatus::Running
                        },
                        progress: asr_frac,
                        detail: Some(format!("ASR chunk {}/{}", asr_done, total_chunks)),
                    });
                    if !req_asr.skip_translation {
                        let elapsed = started_wall.elapsed().as_secs_f64().max(0.05);
                        let rt = ((media_duration * asr_frac as f64) / elapsed) as f32;
                        engine_asr.events.publish(EngineEvent::JobProgress {
                            job_id: job_id_asr.clone(),
                            project_id: project_id_asr.clone(),
                            media_id: media_id_asr.clone(),
                            stage: JobStage::Asr,
                            progress: 0.12 + 0.38 * asr_frac,
                            completed_chunks: asr_done,
                            total_chunks,
                            realtime_factor: rt,
                            eta_seconds: if asr_frac > 0.03 && asr_frac < 1.0 {
                                Some(elapsed * ((1.0 - asr_frac as f64) / asr_frac as f64))
                            } else {
                                None
                            },
                            cost_usd: 0.0,
                            message: Some(format!("ASR transcribed chunk {}/{}", asr_done, total_chunks)),
                        });
                    }

                    if asr_tx
                        .send(Ok(AsrChunkMsg {
                            chunk_id: next_chunk.id,
                            chunk_idx: next_chunk.idx,
                            attempts: next_chunk.attempts,
                            segments: chunk_segments,
                            detected_lang,
                        }))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            });

            // Consumer + Bounded Parallel Translation Pool
            const BATCH_TARGET_LINES: usize = 35;
            let tr_lower = req.translator.to_ascii_lowercase();
            let max_tr_concurrency = if tr_lower == "ollama" || tr_lower.starts_with("ollama:") || tr_lower == "demo" || tr_lower == "mock" {
                2usize
            } else {
                settings.max_api_concurrency.clamp(2, 8)
            };
            let tr_semaphore = Arc::new(tokio::sync::Semaphore::new(max_tr_concurrency));
            let mut tr_join_set: tokio::task::JoinSet<CoreResult<TranslatedBatchDone>> =
                tokio::task::JoinSet::new();

            let mut film_brief: Arc<Option<FilmBrief>> = Arc::new(None);
            let mut brief_attempted = false;
            let mut sliding_context: Vec<TranslatedLine> = Vec::new();
            let mut pending_batch: Vec<AsrChunkMsg> = Vec::new();
            let mut pending_line_count: usize = 0;
            let mut first_batch_dispatched = false;
            let mut global_line_id: u64 = 1;
            let mut completed_chunks = initial_completed;
            let mut asr_closed = false;
            let mut last_sidecar_write = Instant::now() - Duration::from_secs(10);
            let mut pipeline_error: Option<CoreError> = None;

            // Helper closure to dispatch a buffered translation batch onto `tr_join_set`
            let media_id_shared = media.id.clone();
            let job_id_shared = job.job_id.clone();
            let spawn_translation_batch = |batch: Vec<AsrChunkMsg>,
                                           brief: Arc<Option<FilmBrief>>,
                                           ctx_snapshot: Vec<TranslatedLine>,
                                           src_lang: String,
                                           line_id_start: u64,
                                           join_set: &mut tokio::task::JoinSet<CoreResult<TranslatedBatchDone>>| {
                let engine_tr = self.clone();
                let translator_tr = Arc::clone(&translator);
                let sem = Arc::clone(&tr_semaphore);
                let req_tr = req.clone();
                let media_id_tr = media_id_shared.clone();
                let job_id_tr = job_id_shared.clone();
                let glossary_tr = confirmed_glossary.clone();
                let style_tr = style_preset.clone();

                join_set.spawn(async move {
                    let _sem_permit = sem
                        .acquire_owned()
                        .await
                        .map_err(|_| CoreError::Internal("translation semaphore closed".into()))?;

                    let mut flat_segments: Vec<(usize, usize, SubtitleSegment)> = Vec::new();
                    for (ci, msg) in batch.iter().enumerate() {
                        let _ = engine_tr.storage.update_chunk_status(
                            &media_id_tr,
                            msg.chunk_idx,
                            "translate",
                            "running",
                            msg.attempts + 1,
                            None,
                        );
                        for (si, seg) in msg.segments.iter().enumerate() {
                            flat_segments.push((ci, si, seg.clone()));
                        }
                    }

                    let mut batch_cost = 0.0f64;
                    let mut out_tail_ctx = Vec::new();

                    let mut updated_chunks: Vec<Vec<SubtitleSegment>> =
                        batch.iter().map(|m| m.segments.clone()).collect();

                    if !flat_segments.is_empty() {
                        let glossary_sig = glossary_signature(&glossary_tr);
                        let context_sig: String = ctx_snapshot
                            .iter()
                            .rev()
                            .take(5)
                            .map(|l| l.translated_text.as_str())
                            .collect::<Vec<_>>()
                            .join("|");
                        let source_joined: String = flat_segments
                            .iter()
                            .map(|(_, _, s)| s.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        let tr_model_id = req_tr
                            .translator_model
                            .as_deref()
                            .unwrap_or(translator_tr.name());
                        let tr_cache_key = ContentCache::translation_cache_key(
                            &source_joined,
                            &context_sig,
                            &glossary_sig,
                            &format!(
                                "{}:{}:{}",
                                tr_model_id, req_tr.target_lang, req_tr.translation_mode
                            ),
                            PROMPT_VERSION,
                        );

                        let tr_started = Instant::now();
                        let translated_lines: Vec<TranslatedLine> =
                            match engine_tr.cache.get::<Vec<TranslatedLine>>(&tr_cache_key)? {
                                Some(cached) if cached.len() == flat_segments.len() => cached,
                                _ => {
                                    let _api_lease = engine_tr
                                        .resources
                                        .acquire(ResourceRequirement::api_call(req_tr.priority))
                                        .await;
                                    let mut tr_lines = Vec::with_capacity(flat_segments.len());
                                    for (offset, (_, _, seg)) in flat_segments.iter().enumerate() {
                                        tr_lines.push(TranslationLine::new(
                                            line_id_start + offset as u64,
                                            seg.start_ms,
                                            seg.end_ms,
                                            &seg.text,
                                        ));
                                    }
                                    let mut tr_req = TranslateRequest::new(
                                        tr_lines,
                                        &src_lang,
                                        &req_tr.target_lang,
                                    );
                                    tr_req.mode = translation_mode;
                                    tr_req.style = style_tr;
                                    tr_req.glossary = glossary_tr;
                                    tr_req.film_brief = (*brief).clone();
                                    tr_req.context_lines = ctx_snapshot;
                                    tr_req.auto_generate_brief = false;

                                    let res = translator_tr
                                        .translate_batch(&tr_req)
                                        .await
                                        .map_err(|e| {
                                            CoreError::Pipeline(format!("Translate failed: {e}"))
                                        })?;

                                    batch_cost = res.total_cost_usd;
                                    let _ = engine_tr.cache.put(
                                        &tr_cache_key,
                                        "translate",
                                        &res.lines,
                                        res.total_cost_usd.max(0.0005),
                                    );

                                    let first_chunk_id = batch.first().map(|b| b.chunk_id.clone());
                                    let _ = engine_tr.storage.insert_task_run(&TaskRunRecord {
                                        id: format!("run_{}", Uuid::new_v4().simple()),
                                        job_id: job_id_tr.clone(),
                                        chunk_id: first_chunk_id,
                                        stage: "translate".to_string(),
                                        provider: translator_tr.name().to_string(),
                                        status: "completed".to_string(),
                                        attempts: 1,
                                        error: None,
                                        tokens: (source_joined.len() / 3) as u64,
                                        cost_usd: res.total_cost_usd,
                                        duration_ms: tr_started.elapsed().as_millis() as u64,
                                        created_at: Utc::now().to_rfc3339(),
                                    });
                                    res.lines
                                }
                            };

                        for ((ci, si, _), tr_line) in
                            flat_segments.iter().zip(translated_lines.iter())
                        {
                            updated_chunks[*ci][*si].translated_text =
                                Some(tr_line.translated_text.clone());
                        }
                        out_tail_ctx = translated_lines
                            .into_iter()
                            .rev()
                            .take(5)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                    }

                    let mut all_batch_records = Vec::new();
                    let mut chunk_indices = Vec::with_capacity(batch.len());
                    let now = Utc::now().to_rfc3339();
                    for (msg, segs) in batch.iter().zip(updated_chunks.iter()) {
                        let recs = segments_to_records(
                            &media_id_tr,
                            msg.chunk_idx,
                            segs,
                            Some(&req_tr.target_lang),
                        );
                        engine_tr.storage.replace_chunk_segments(
                            &media_id_tr,
                            msg.chunk_idx,
                            &recs,
                        )?;
                        for sr in &recs {
                            if let Some(tr_text) = &sr.translated_text {
                                let _ = engine_tr.storage.upsert_translation(&TranslationRecord {
                                    id: format!("tr_{}", Uuid::new_v4().simple()),
                                    segment_id: sr.id.clone(),
                                    lang: req_tr.target_lang.clone(),
                                    text: tr_text.clone(),
                                    provider: translator_tr.name().to_string(),
                                    cache_key: format!("{}:{}", media_id_tr, sr.id),
                                    created_at: now.clone(),
                                });
                            }
                        }
                        engine_tr.storage.update_chunk_status(
                            &media_id_tr,
                            msg.chunk_idx,
                            "export",
                            "completed",
                            msg.attempts + 1,
                            None,
                        )?;
                        chunk_indices.push(msg.chunk_idx);
                        all_batch_records.extend(recs);
                    }

                    Ok(TranslatedBatchDone {
                        chunk_indices,
                        segments: all_batch_records,
                        tail_context: out_tail_ctx,
                        cost_usd: batch_cost,
                    })
                });
            };

            while !asr_closed || !tr_join_set.is_empty() {
                if self.check_control(control, &mut job, &req)? {
                    tr_join_set.abort_all();
                    asr_handle.abort();
                    return Ok(());
                }

                tokio::select! {
                    maybe_asr = asr_rx.recv(), if !asr_closed => {
                        match maybe_asr {
                            Some(Ok(msg)) => {
                                if media.src_lang.is_none() {
                                    if let Some(lang) = &msg.detected_lang {
                                        media.src_lang = Some(lang.clone());
                                        job.source_lang = Some(lang.clone());
                                        let _ = self.storage.upsert_media(&media);
                                    }
                                }

                                if req.skip_translation {
                                    self.storage.update_chunk_status(
                                        &media.id,
                                        msg.chunk_idx,
                                        "export",
                                        "completed",
                                        msg.attempts + 1,
                                        None,
                                    )?;
                                    let recs = segments_to_records(&media.id, msg.chunk_idx, &msg.segments, None);
                                    completed_chunks += 1;
                                    let all_so_far = self.storage.list_segments(&media.id)?;
                                    if last_sidecar_write.elapsed() >= Duration::from_millis(1500) || completed_chunks >= total_chunks {
                                        let sub_so_far = records_to_segments(&all_so_far);
                                        let rendered = format_subtitles(&sub_so_far, export_fmt, bilingual_mode, None);
                                        let _ = atomic_write_string(&output_path, &rendered, false);
                                        last_sidecar_write = Instant::now();
                                    }
                                    let frac = if total_chunks > 0 { completed_chunks as f32 / total_chunks as f32 } else { 1.0 };
                                    let elapsed_secs = started_wall.elapsed().as_secs_f64().max(0.05);
                                    let rt_factor = ((media.duration_secs * frac as f64) / elapsed_secs) as f32;
                                    let eta = if frac > 0.03 && frac < 1.0 {
                                        Some(elapsed_secs * ((1.0 - frac as f64) / frac as f64))
                                    } else {
                                        Some(0.0)
                                    };
                                    job.current_stage = JobStage::Asr;
                                    job.completed_chunks = completed_chunks;
                                    job.segment_count = all_so_far.len();
                                    job.progress = 0.12 + 0.78 * frac;
                                    job.realtime_factor = rt_factor;
                                    job.eta_seconds = eta;
                                    job.stage_progress.insert("asr".into(), frac);
                                    job.stage_progress.insert("translate".into(), 1.0);
                                    job.updated_at = Utc::now().to_rfc3339();
                                    self.storage.upsert_job(&job, &req)?;
                                    self.events.publish(EngineEvent::SubtitleReady {
                                        job_id: job.job_id.clone(),
                                        media_id: media.id.clone(),
                                        chunk_idx: msg.chunk_idx,
                                        segments: recs,
                                        output_path: Some(output_path.to_string_lossy().to_string()),
                                    });
                                    self.events.publish(EngineEvent::JobProgress {
                                        job_id: job.job_id.clone(),
                                        project_id: job.project_id.clone(),
                                        media_id: media.id.clone(),
                                        stage: JobStage::Asr,
                                        progress: job.progress,
                                        completed_chunks,
                                        total_chunks,
                                        realtime_factor: rt_factor,
                                        eta_seconds: eta,
                                        cost_usd: job.cost_usd,
                                        message: Some(format!("Processed chunk {}/{}", completed_chunks, total_chunks)),
                                    });
                                    continue;
                                }

                                pending_line_count += msg.segments.len();
                                pending_batch.push(msg);

                                // Flush first chunk immediately for instant live preview, then batch 35+ lines!
                                let should_flush = !first_batch_dispatched
                                    || pending_line_count >= BATCH_TARGET_LINES
                                    || pending_batch.len() >= 4;
                                if should_flush {
                                    let batch = std::mem::take(&mut pending_batch);
                                    let batch_lines = pending_line_count;
                                    pending_line_count = 0;
                                    first_batch_dispatched = true;

                                    let src_lang = media
                                        .src_lang
                                        .clone()
                                        .or_else(|| req.source_lang.clone())
                                        .unwrap_or_else(|| "en".to_string());

                                    if !brief_attempted && translation_mode != TranslationMode::Fast {
                                        brief_attempted = true;
                                        let sample: String = batch
                                            .iter()
                                            .flat_map(|m| m.segments.iter())
                                            .take(25)
                                            .map(|s| s.text.as_str())
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        if !sample.trim().is_empty() {
                                            if let Ok(brief) = translator
                                                .generate_film_brief(&sample, &src_lang, &req.target_lang)
                                                .await
                                            {
                                                let now = Utc::now().to_rfc3339();
                                                for entry in &brief.extracted_glossary {
                                                    let _ = self.storage.upsert_glossary_term(&GlossaryTermRecord {
                                                        id: format!("gl_ai_{}", Uuid::new_v4().simple()),
                                                        project_id: Some(job.project_id.clone()),
                                                        source_term: entry.source.clone(),
                                                        target_term: entry.target.clone(),
                                                        domain: Some(brief.topic.clone()),
                                                        notes: entry.note.clone(),
                                                        auto_extracted: true,
                                                        confirmed: false,
                                                        created_at: now.clone(),
                                                    });
                                                }
                                                film_brief = Arc::new(Some(brief));
                                            }
                                        }
                                    }

                                    let start_id = global_line_id;
                                    global_line_id += batch_lines.max(1) as u64;
                                    spawn_translation_batch(
                                        batch,
                                        Arc::clone(&film_brief),
                                        sliding_context.clone(),
                                        src_lang,
                                        start_id,
                                        &mut tr_join_set,
                                    );
                                }
                            }
                            Some(Err(err)) => {
                                pipeline_error = Some(err);
                                tr_join_set.abort_all();
                                break;
                            }
                            None => {
                                asr_closed = true;
                                // Flush any remaining buffered ASR chunks into a final translation batch
                                if !pending_batch.is_empty() && !req.skip_translation {
                                    let batch = std::mem::take(&mut pending_batch);
                                    let batch_lines = pending_line_count;
                                    pending_line_count = 0;
                                    let src_lang = media
                                        .src_lang
                                        .clone()
                                        .or_else(|| req.source_lang.clone())
                                        .unwrap_or_else(|| "en".to_string());
                                    if !brief_attempted && translation_mode != TranslationMode::Fast {
                                        brief_attempted = true;
                                        let sample: String = batch
                                            .iter()
                                            .flat_map(|m| m.segments.iter())
                                            .take(25)
                                            .map(|s| s.text.as_str())
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        if !sample.trim().is_empty() {
                                            if let Ok(brief) = translator
                                                .generate_film_brief(&sample, &src_lang, &req.target_lang)
                                                .await
                                            {
                                                film_brief = Arc::new(Some(brief));
                                            }
                                        }
                                    }
                                    let start_id = global_line_id;
                                    global_line_id += batch_lines.max(1) as u64;
                                    spawn_translation_batch(
                                        batch,
                                        Arc::clone(&film_brief),
                                        sliding_context.clone(),
                                        src_lang,
                                        start_id,
                                        &mut tr_join_set,
                                    );
                                }
                            }
                        }
                    }

                    maybe_done = tr_join_set.join_next(), if !tr_join_set.is_empty() => {
                        match maybe_done {
                            Some(Ok(Ok(done))) => {
                                completed_chunks += done.chunk_indices.len();
                                job.cost_usd += done.cost_usd;
                                if !done.tail_context.is_empty() {
                                    sliding_context = done.tail_context;
                                }

                                let all_so_far = self.storage.list_segments(&media.id)?;
                                if last_sidecar_write.elapsed() >= Duration::from_millis(1500) || completed_chunks >= total_chunks {
                                    let sub_so_far = records_to_segments(&all_so_far);
                                    let rendered = format_subtitles(&sub_so_far, export_fmt, bilingual_mode, None);
                                    let _ = atomic_write_string(&output_path, &rendered, false);
                                    last_sidecar_write = Instant::now();
                                }

                                let frac = if total_chunks > 0 {
                                    (completed_chunks as f32 / total_chunks as f32).min(1.0)
                                } else {
                                    1.0
                                };
                                let elapsed_secs = started_wall.elapsed().as_secs_f64().max(0.05);
                                let processed_media_secs = media.duration_secs * (frac as f64);
                                let rt_factor = (processed_media_secs / elapsed_secs) as f32;
                                let eta = if frac > 0.03 && frac < 1.0 {
                                    Some(elapsed_secs * ((1.0 - frac as f64) / frac as f64))
                                } else {
                                    Some(0.0)
                                };

                                job.current_stage = JobStage::Translate;
                                job.completed_chunks = completed_chunks;
                                job.segment_count = all_so_far.len();
                                job.progress = 0.12 + 0.78 * frac;
                                job.realtime_factor = rt_factor;
                                job.eta_seconds = eta;
                                job.stage_progress.insert("translate".into(), frac);
                                if asr_closed {
                                    job.stage_progress.insert("asr".into(), 1.0);
                                }
                                job.updated_at = Utc::now().to_rfc3339();
                                self.storage.upsert_job(&job, &req)?;

                                let last_idx = *done.chunk_indices.last().unwrap_or(&0);
                                self.events.publish(EngineEvent::SubtitleReady {
                                    job_id: job.job_id.clone(),
                                    media_id: media.id.clone(),
                                    chunk_idx: last_idx,
                                    segments: done.segments,
                                    output_path: Some(output_path.to_string_lossy().to_string()),
                                });
                                self.events.publish(EngineEvent::JobProgress {
                                    job_id: job.job_id.clone(),
                                    project_id: job.project_id.clone(),
                                    media_id: media.id.clone(),
                                    stage: JobStage::Translate,
                                    progress: job.progress,
                                    completed_chunks,
                                    total_chunks,
                                    realtime_factor: rt_factor,
                                    eta_seconds: eta,
                                    cost_usd: job.cost_usd,
                                    message: Some(format!("Translated {}/{} chunks", completed_chunks, total_chunks)),
                                });
                                self.publish_telemetry(&job);
                            }
                            Some(Ok(Err(err))) => {
                                pipeline_error = Some(err);
                                tr_join_set.abort_all();
                                asr_handle.abort();
                                break;
                            }
                            Some(Err(join_err)) => {
                                if !join_err.is_cancelled() {
                                    pipeline_error = Some(CoreError::Pipeline(format!(
                                        "Translation task panicked: {join_err}"
                                    )));
                                    tr_join_set.abort_all();
                                    asr_handle.abort();
                                    break;
                                }
                            }
                            None => {}
                        }
                    }
                }
            }

            let _ = asr_handle.await;
            if let Some(err) = pipeline_error {
                return Err(err);
            }
            if self.check_control(control, &mut job, &req)? {
                return Ok(());
            }
        }

        // ---------------------------------------------------------------------
        // Stages 7 & 8: Typography Layout + QA
        // ---------------------------------------------------------------------
        job.current_stage = JobStage::Layout;
        self.emit_stage(&job, JobStage::Layout, StageStatus::Running, 0.0, None);

        let all_records = self.storage.list_segments(&media.id)?;
        let raw_subs = records_to_segments(&all_records);
        let mut laid_out = layout_segments(&raw_subs, &scene_cuts, &LayoutConfig::default());

        job.current_stage = JobStage::Qa;
        let qa_cfg = QaConfig {
            check_translations: Some(!req.skip_translation),
            target_lang: if req.skip_translation {
                None
            } else {
                Some(req.target_lang.clone())
            },
            ..Default::default()
        };
        let _issues = apply_qa(&mut laid_out, &qa_cfg);

        // Persist finalized laid-out + QA-tagged segments.
        let final_records = segments_to_records(
            &media.id,
            0,
            &laid_out,
            if req.skip_translation {
                None
            } else {
                Some(&req.target_lang)
            },
        );
        self.storage.replace_all_segments(&media.id, &final_records)?;
        job.stage_progress.insert("layout".into(), 1.0);
        job.progress = 0.94;
        self.storage.upsert_job(&job, &req)?;
        self.emit_stage(&job, JobStage::Qa, StageStatus::Completed, 1.0, None);

        // ---------------------------------------------------------------------
        // Stage 9: Final Atomic Export (+ optional soft-mux / hard-burn)
        // ---------------------------------------------------------------------
        job.current_stage = JobStage::Export;
        self.emit_stage(&job, JobStage::Export, StageStatus::Running, 0.0, None);

        let export_res = self
            .export_subtitles(
                &job.job_id,
                ExportRequest {
                    format: req.output_format.clone(),
                    output_path: Some(output_path.to_string_lossy().to_string()),
                    bilingual: req.bilingual,
                    bilingual_mode: req.bilingual_mode.clone(),
                    soft_mux: req.soft_mux,
                    hard_burn: req.hard_burn,
                    hardware_encoder: None,
                },
            )
            .await?;

        let mut output_paths = vec![export_res.subtitle_path.clone()];
        if let Some(muxed) = export_res.muxed_video_path {
            output_paths.push(muxed);
        }

        let total_elapsed = started_wall.elapsed().as_secs_f64().max(0.01);
        job.status = JobStatus::Completed;
        job.progress = 1.0;
        job.segment_count = final_records.len();
        job.realtime_factor = (media.duration_secs / total_elapsed) as f32;
        job.eta_seconds = Some(0.0);
        job.output_path = Some(export_res.subtitle_path);
        job.stage_progress.insert("export".into(), 1.0);
        job.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_job(&job, &req)?;

        if let Some(mut proj) = self.storage.get_project(&job.project_id)? {
            proj.status = "completed".to_string();
            proj.source_lang = job.source_lang.clone();
            proj.updated_at = Utc::now().to_rfc3339();
            self.storage.upsert_project(&proj)?;
        }

        self.emit_stage(&job, JobStage::Export, StageStatus::Completed, 1.0, None);
        self.events.publish(EngineEvent::JobCompleted {
            job_id: job.job_id.clone(),
            project_id: job.project_id.clone(),
            media_id: media.id.clone(),
            output_paths,
            segment_count: final_records.len(),
            duration_secs: total_elapsed,
            cost_usd: job.cost_usd,
        });
        Ok(())
    }

    fn check_control(
        &self,
        control: &JobControl,
        job: &mut JobSummary,
        req: &CreateJobRequest,
    ) -> CoreResult<bool> {
        if control.cancel_requested.load(Ordering::SeqCst) {
            job.status = JobStatus::Cancelled;
            job.updated_at = Utc::now().to_rfc3339();
            self.storage.upsert_job(job, req)?;
            return Ok(true);
        }
        if control.pause_requested.load(Ordering::SeqCst) {
            job.status = JobStatus::Paused;
            job.updated_at = Utc::now().to_rfc3339();
            self.storage.upsert_job(job, req)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn emit_stage(
        &self,
        job: &JobSummary,
        stage: JobStage,
        status: StageStatus,
        progress: f32,
        detail: Option<String>,
    ) {
        self.events.publish(EngineEvent::StageUpdate {
            job_id: job.job_id.clone(),
            stage,
            status,
            progress,
            detail,
        });
    }

    fn publish_telemetry(&self, job: &JobSummary) {
        let res = self.resources.snapshot();
        let cache = self.cache.stats().ok();
        let active_jobs = self
            .storage
            .get_dashboard_stats()
            .map(|s| s.active_jobs)
            .unwrap_or(1);
        self.events.publish(EngineEvent::TelemetryUpdate {
            gpu_name: "Auto".to_string(),
            gpu_util_pct: if res.vram_allocated_mb > 0 { 65.0 } else { 15.0 },
            vram_used_mb: res.vram_allocated_mb,
            vram_total_mb: res.vram_budget_mb,
            active_api_concurrency: res.api_in_use_slots,
            max_api_concurrency: res.api_max_concurrency,
            cache_hit_rate: cache.as_ref().map(|c| c.hit_rate).unwrap_or(0.0),
            cache_saved_usd: cache
                .as_ref()
                .map(|c| c.estimated_cost_saved_usd)
                .unwrap_or(0.0),
            total_cost_usd: job.cost_usd,
            active_jobs,
        });
    }

    // -------------------------------------------------------------------------
    // Segment Editing & Re-translation
    // -------------------------------------------------------------------------

    /// Resolve an identifier (job_id, project_id, or media_id) to its `MediaRecord`.
    pub fn resolve_media(&self, id: &str) -> CoreResult<MediaRecord> {
        if let Some(m) = self.storage.get_media(id)? {
            return Ok(m);
        }
        if let Some(job) = self.storage.get_job(id)? {
            if let Some(m) = self.storage.get_media(&job.media_id)? {
                return Ok(m);
            }
        }
        if let Some(m) = self.storage.get_media_by_project(id)? {
            return Ok(m);
        }
        Err(CoreError::NotFound(format!("Media/Project/Job '{}'", id)))
    }

    pub fn list_segments(
        &self,
        id: &str,
    ) -> CoreResult<(Option<MediaRecord>, Vec<SegmentRecord>)> {
        let media = self.resolve_media(id)?;
        let segments = self.storage.list_segments(&media.id)?;
        Ok((Some(media), segments))
    }

    pub fn update_segment(&self, mut segment: SegmentRecord) -> CoreResult<SegmentRecord> {
        if segment.end_ms <= segment.start_ms {
            segment.end_ms = segment.start_ms + 500;
        }
        self.storage.update_segment(&segment)?;
        // Refresh QA flags across the media's segments.
        self.refresh_media_qa(&segment.media_id)?;
        let updated = self
            .storage
            .list_segments(&segment.media_id)?
            .into_iter()
            .find(|s| s.id == segment.id)
            .unwrap_or(segment);
        Ok(updated)
    }

    pub async fn retranslate_segment(
        &self,
        id: &str,
        segment_id: &str,
        mode: Option<&str>,
        translator_name: Option<&str>,
    ) -> CoreResult<SegmentRecord> {
        let media = self.resolve_media(id)?;
        let segments = self.storage.list_segments(&media.id)?;
        let pos = segments
            .iter()
            .position(|s| s.id == segment_id)
            .ok_or_else(|| CoreError::NotFound(format!("Segment '{}'", segment_id)))?;
        let mut target = segments[pos].clone();

        let job = self.storage.find_job_by_media(&media.id)?;
        let target_lang = target
            .target_lang
            .clone()
            .or_else(|| job.as_ref().map(|j| j.target_lang.clone()))
            .unwrap_or_else(|| "zh".to_string());
        let src_lang = media.src_lang.clone().unwrap_or_else(|| "en".to_string());
        let req = CreateJobRequest {
            translator: translator_name
                .map(str::to_string)
                .or_else(|| job.as_ref().map(|j| j.translator.clone()))
                .unwrap_or_else(|| "demo".to_string()),
            translation_mode: mode.unwrap_or("polish").to_string(),
            target_lang: target_lang.clone(),
            ..Default::default()
        };

        let translator = self.build_translator(&req)?;
        let context_lines: Vec<TranslatedLine> = segments[..pos]
            .iter()
            .rev()
            .take(5)
            .rev()
            .filter_map(|s| {
                s.translated_text.as_ref().map(|t| TranslatedLine {
                    id: s.idx as u64,
                    source_text: s.text.clone(),
                    translated_text: t.clone(),
                    polish_applied: false,
                })
            })
            .collect();

        let mut tr_req = TranslateRequest::new(
            vec![TranslationLine::new(
                target.idx as u64,
                target.start_ms,
                target.end_ms,
                &target.text,
            )],
            src_lang,
            &target_lang,
        );
        tr_req.mode = parse_translation_mode(&req.translation_mode);
        tr_req.glossary = self.load_confirmed_glossary(&media.project_id)?;
        tr_req.context_lines = context_lines;

        let res = translator
            .translate_batch(&tr_req)
            .await
            .map_err(|e| CoreError::Pipeline(format!("Retranslate failed: {e}")))?;

        if let Some(first) = res.lines.into_iter().next() {
            target.translated_text = Some(first.translated_text);
            target.target_lang = Some(target_lang);
        }
        self.update_segment(target)
    }

    pub fn split_segment(
        &self,
        id: &str,
        segment_id: &str,
        split_at_ms: Option<u64>,
    ) -> CoreResult<Vec<SegmentRecord>> {
        let media = self.resolve_media(id)?;
        let mut segments = self.storage.list_segments(&media.id)?;
        let pos = segments
            .iter()
            .position(|s| s.id == segment_id)
            .ok_or_else(|| CoreError::NotFound(format!("Segment '{}'", segment_id)))?;

        let orig = segments.remove(pos);
        let mid_ms = split_at_ms
            .filter(|&m| m > orig.start_ms && m < orig.end_ms)
            .unwrap_or_else(|| orig.start_ms + (orig.end_ms.saturating_sub(orig.start_ms) / 2).max(200));

        let (src_a, src_b) = split_text_half(&orig.text);
        let (tr_a, tr_b) = match &orig.translated_text {
            Some(t) => {
                let (a, b) = split_text_half(t);
                (Some(a), Some(b))
            }
            None => (None, None),
        };

        let first = SegmentRecord {
            id: orig.id.clone(),
            media_id: orig.media_id.clone(),
            chunk_idx: orig.chunk_idx,
            idx: orig.idx,
            start_ms: orig.start_ms,
            end_ms: mid_ms,
            text: src_a,
            translated_text: tr_a,
            target_lang: orig.target_lang.clone(),
            words: Vec::new(),
            speaker: orig.speaker.clone(),
            confidence: orig.confidence,
            qa_flags: Vec::new(),
        };
        let second = SegmentRecord {
            id: format!("seg_{}", Uuid::new_v4().simple()),
            media_id: orig.media_id,
            chunk_idx: orig.chunk_idx,
            idx: orig.idx + 1,
            start_ms: mid_ms,
            end_ms: orig.end_ms.max(mid_ms + 200),
            text: src_b,
            translated_text: tr_b,
            target_lang: orig.target_lang,
            words: Vec::new(),
            speaker: orig.speaker,
            confidence: orig.confidence,
            qa_flags: Vec::new(),
        };

        segments.insert(pos, second);
        segments.insert(pos, first);
        for (i, s) in segments.iter_mut().enumerate() {
            s.idx = (i + 1) as i32;
        }
        self.storage.replace_all_segments(&media.id, &segments)?;
        self.refresh_media_qa(&media.id)?;
        self.storage.list_segments(&media.id)
    }

    pub fn merge_segments(
        &self,
        id: &str,
        first_id: &str,
        second_id: &str,
    ) -> CoreResult<Vec<SegmentRecord>> {
        let media = self.resolve_media(id)?;
        let mut segments = self.storage.list_segments(&media.id)?;
        let i1 = segments
            .iter()
            .position(|s| s.id == first_id)
            .ok_or_else(|| CoreError::NotFound(format!("Segment '{}'", first_id)))?;
        let i2 = segments
            .iter()
            .position(|s| s.id == second_id)
            .ok_or_else(|| CoreError::NotFound(format!("Segment '{}'", second_id)))?;
        if i1 == i2 {
            return Ok(segments);
        }
        let (lo, hi) = if i1 < i2 { (i1, i2) } else { (i2, i1) };
        let b = segments.remove(hi);
        let a = &mut segments[lo];
        a.end_ms = a.end_ms.max(b.end_ms);
        a.text = format!("{} {}", a.text.trim(), b.text.trim()).trim().to_string();
        a.translated_text = match (&a.translated_text, &b.translated_text) {
            (Some(ta), Some(tb)) => Some(format!("{} {}", ta.trim(), tb.trim()).trim().to_string()),
            (Some(ta), None) => Some(ta.clone()),
            (None, Some(tb)) => Some(tb.clone()),
            (None, None) => None,
        };
        a.confidence = a.confidence.min(b.confidence);
        for (i, s) in segments.iter_mut().enumerate() {
            s.idx = (i + 1) as i32;
        }
        self.storage.replace_all_segments(&media.id, &segments)?;
        self.refresh_media_qa(&media.id)?;
        self.storage.list_segments(&media.id)
    }

    fn refresh_media_qa(&self, media_id: &str) -> CoreResult<()> {
        let mut records = self.storage.list_segments(media_id)?;
        let mut subs = records_to_segments(&records);
        let target_lang = records.iter().find_map(|r| r.target_lang.clone());
        let qa_cfg = QaConfig {
            check_translations: Some(target_lang.is_some()),
            target_lang,
            ..Default::default()
        };
        let _ = apply_qa(&mut subs, &qa_cfg);
        for (rec, sub) in records.iter_mut().zip(subs.iter()) {
            rec.qa_flags = sub.qa_flags.iter().map(|f| format!("{:?}", f)).collect();
        }
        self.storage.replace_all_segments(media_id, &records)?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Export (SRT/ASS/VTT/LRC/TXT + MKV Soft-Mux + Hard-Burn)
    // -------------------------------------------------------------------------

    pub async fn export_subtitles(&self, id: &str, req: ExportRequest) -> CoreResult<ExportResult> {
        let media = self.resolve_media(id)?;
        let job = self.storage.find_job_by_media(&media.id)?;
        let settings = self.storage.get_settings()?;
        let records = self.storage.list_segments(&media.id)?;
        let subs = records_to_segments(&records);

        let (fmt, mut soft_mux, mut hard_burn) = match req.format.to_ascii_lowercase().as_str() {
            "mkv_soft" | "soft_mux" => (SubtitleFormat::Srt, true, req.hard_burn),
            "mp4_hard" | "hard_burn" => (SubtitleFormat::Ass, req.soft_mux, true),
            other => (parse_subtitle_format(other), req.soft_mux, req.hard_burn),
        };
        soft_mux = soft_mux || req.soft_mux;
        hard_burn = hard_burn || req.hard_burn;

        let target_lang = records
            .iter()
            .find_map(|r| r.target_lang.clone())
            .or_else(|| job.as_ref().map(|j| j.target_lang.clone()))
            .unwrap_or_else(|| "zh".to_string());

        let bilingual_mode = parse_bilingual_mode(req.bilingual, &req.bilingual_mode);
        let style = AssStyleConfig::default();
        let rendered = format_subtitles(&subs, fmt, bilingual_mode, Some(&style));

        let subtitle_path = req
            .output_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| sidecar_subtitle_path(&media.path, Some(&target_lang), fmt));

        let backup_path =
            atomic_write_string(&subtitle_path, &rendered, settings.backup_existing_subtitles)?;

        let mut muxed_video_path = None;
        let media_path = PathBuf::from(&media.path);
        if media_path.exists() {
            if soft_mux {
                let stem = media_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("output");
                let out_mkv = media_path.with_file_name(format!("{stem}.{target_lang}.subforge.mkv"));
                mux_soft_subtitle(
                    &media_path,
                    &subtitle_path,
                    &out_mkv,
                    &SoftMuxOptions {
                        language: Some(target_lang.clone()),
                        title: Some(format!("SubForge ({})", target_lang)),
                        set_default: true,
                    },
                )
                .await
                .map_err(|e| CoreError::Media(format!("Soft-mux failed: {e}")))?;
                muxed_video_path = Some(out_mkv.to_string_lossy().to_string());
            } else if hard_burn {
                let stem = media_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("output");
                let out_mp4 = media_path.with_file_name(format!("{stem}.{target_lang}.burned.mp4"));
                let encoder = match req.hardware_encoder.as_deref() {
                    Some("nvenc") => HardwareEncoder::Nvenc,
                    Some("qsv") => HardwareEncoder::Qsv,
                    Some("amf") => HardwareEncoder::Amf,
                    Some("libx264") => HardwareEncoder::Libx264,
                    _ => HardwareEncoder::Auto,
                };
                burn_hard_subtitle(
                    &media_path,
                    &subtitle_path,
                    &out_mp4,
                    &HardBurnOptions {
                        encoder,
                        crf_or_cq: 20,
                        preset: "medium".to_string(),
                        force_style: None,
                    },
                )
                .await
                .map_err(|e| CoreError::Media(format!("Hard-burn failed: {e}")))?;
                muxed_video_path = Some(out_mp4.to_string_lossy().to_string());
            }
        }

        Ok(ExportResult {
            subtitle_path: subtitle_path.to_string_lossy().to_string(),
            muxed_video_path,
            format: fmt.extension().to_string(),
            segment_count: subs.len(),
            backup_path,
        })
    }

    // -------------------------------------------------------------------------
    // Models, Providers, Glossary, Settings, Diagnostics
    // -------------------------------------------------------------------------

    pub fn list_models(&self) -> Vec<ModelInfo> {
        let settings = self.storage.get_settings().unwrap_or_default();
        self.models
            .list_models_with_discovery(&settings.extra_model_dirs, &settings.ollama_base_url)
    }

    /// Re-scan configured external model directories and Ollama manifests/API,
    /// refreshing the Ollama provider default model if needed.
    pub fn rescan_models(&self) -> CoreResult<Vec<ModelInfo>> {
        let settings = self.storage.get_settings()?;
        ensure_ollama_provider(&self.storage, &self.models, &settings)?;
        Ok(self
            .models
            .list_models_with_discovery(&settings.extra_model_dirs, &settings.ollama_base_url))
    }

    /// Validate that `path` points to a real console `whisper-cli.exe` (PE CUI subsystem),
    /// rejecting Windows GUI desktop apps that would hang when invoked as a worker.
    pub fn validate_whisper_cli(&self, path: &str) -> WhisperCliCheck {
        check_whisper_cli_pe(path)
    }

    /// Download & install an official `whisper.cpp` Windows x64 CLI release into
    /// `<data_dir>/bin/whisper-cpp/`, validate its PE CUI subsystem, and persist
    /// `whisper_cli_path` into SQLite `AppSettings`.
    pub async fn install_whisper_cli(
        &self,
        preferred_backend: Option<&str>,
    ) -> CoreResult<WhisperCliCheck> {
        let resolved_backend: String = match preferred_backend.map(str::trim) {
            Some(b) if !b.is_empty() && !b.eq_ignore_ascii_case("auto") => b.to_ascii_lowercase(),
            _ => {
                let hw = self.detect_hardware();
                if hw.hardware.cuda_available {
                    "cuda".to_string()
                } else if hw.hardware.primary_gpu.is_some() {
                    "vulkan".to_string()
                } else {
                    "cpu".to_string()
                }
            }
        };

        let check = self
            .models
            .install_whisper_cli(Some(&resolved_backend))
            .await?;

        if check.valid {
            let mut settings = self.storage.get_settings()?;
            settings.whisper_cli_path = Some(check.path.clone());
            self.storage.save_settings(&settings)?;
        }
        Ok(check)
    }

    pub async fn download_model(
        &self,
        model_id: &str,
        preferred_mirror: Option<&str>,
    ) -> CoreResult<PathBuf> {
        let settings = self.storage.get_settings()?;
        let mirror = preferred_mirror.or(Some(settings.model_mirror.as_str()));
        self.models.download_model(model_id, mirror).await
    }

    pub fn delete_model(&self, model_id: &str) -> CoreResult<bool> {
        self.models.delete_model(model_id)
    }

    pub fn list_providers(&self) -> CoreResult<Vec<ProviderRecord>> {
        self.storage.list_providers()
    }

    pub fn has_provider_api_key(&self, provider_id: &str) -> bool {
        self.secrets
            .get_secret(&format!("provider:{provider_id}"))
            .ok()
            .flatten()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn save_provider(
        &self,
        mut provider: ProviderRecord,
        api_key: Option<String>,
    ) -> CoreResult<ProviderRecord> {
        if let Some(key) = api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                self.secrets
                    .set_secret(&format!("provider:{}", provider.id), trimmed)
                    .map_err(|e| CoreError::Provider(e.to_string()))?;
            }
        }
        provider.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_provider(&provider)?;
        Ok(provider)
    }

    pub async fn test_provider(&self, provider_id: &str) -> CoreResult<PingResult> {
        let mut providers = self.storage.list_providers()?;
        let rec = providers
            .iter_mut()
            .find(|p| p.id == provider_id)
            .ok_or_else(|| CoreError::NotFound(format!("Provider '{}'", provider_id)))?;
        let kind = parse_provider_kind(&rec.kind);
        let cfg = ProviderConfig::new(&rec.id, kind)
            .with_base_url(&rec.base_url)
            .with_model(&rec.model);
        let api_key = self
            .secrets
            .get_secret(&format!("provider:{}", rec.id))
            .ok()
            .flatten();
        let res = ping_provider(&self.http, &cfg, api_key.as_deref()).await;

        rec.last_latency_ms = Some(res.latency_ms);
        rec.status = if res.reachable {
            "healthy".to_string()
        } else {
            "error".to_string()
        };
        rec.updated_at = Utc::now().to_rfc3339();
        self.storage.upsert_provider(rec)?;
        Ok(res)
    }

    pub fn update_failover_order(
        &self,
        ordered_ids: &[String],
    ) -> CoreResult<Vec<ProviderRecord>> {
        let mut providers = self.storage.list_providers()?;
        let now = Utc::now().to_rfc3339();
        for p in &mut providers {
            if let Some(pos) = ordered_ids.iter().position(|id| id == &p.id) {
                p.priority = (pos + 1) as i32;
                p.updated_at = now.clone();
                self.storage.upsert_provider(p)?;
            }
        }
        self.storage.list_providers()
    }

    pub fn list_glossary(&self, project_id: Option<&str>) -> CoreResult<Vec<GlossaryTermRecord>> {
        self.storage.list_glossary_terms(project_id)
    }

    pub fn upsert_glossary_term(
        &self,
        mut term: GlossaryTermRecord,
    ) -> CoreResult<GlossaryTermRecord> {
        if term.id.trim().is_empty() {
            term.id = format!("gl_{}", Uuid::new_v4().simple());
        }
        if term.created_at.trim().is_empty() {
            term.created_at = Utc::now().to_rfc3339();
        }
        self.storage.upsert_glossary_term(&term)?;
        Ok(term)
    }

    pub fn delete_glossary_term(&self, term_id: &str) -> CoreResult<bool> {
        self.storage.delete_glossary_term(term_id)
    }

    pub fn get_settings(&self) -> CoreResult<AppSettings> {
        self.storage.get_settings()
    }

    pub fn save_settings(&self, settings: AppSettings) -> CoreResult<AppSettings> {
        self.storage.save_settings(&settings)?;
        Ok(settings)
    }

    pub fn export_diagnostics(
        &self,
        output_dir: Option<&Path>,
    ) -> CoreResult<(PathBuf, DiagnosticBundle)> {
        export_diag_bundle(&self.storage, &self.cache, &self.models, output_dir)
    }

    // -------------------------------------------------------------------------
    // Engine Builders
    // -------------------------------------------------------------------------

    #[cfg(test)]
    fn build_asr_engine(&self, req: &CreateJobRequest) -> CoreResult<Arc<dyn AsrEngine>> {
        self.build_asr_engine_with_mode(req).map(|(engine, _)| engine)
    }

    /// Returns `(asr_engine, is_cold_cli_whisper)`.
    /// When a sibling `whisper-server.exe` sits alongside `whisper-cli.exe`, returns a pooled
    /// resident `WhisperServerEngine` so the GGML model stays loaded in GPU VRAM across all chunks
    /// and consecutive jobs (`is_cold_cli_whisper = false`).
    fn build_asr_engine_with_mode(
        &self,
        req: &CreateJobRequest,
    ) -> CoreResult<(Arc<dyn AsrEngine>, bool)> {
        let engine_lower = req.asr_engine.to_ascii_lowercase();
        if engine_lower == "demo" || engine_lower == "mock" {
            return Ok((Arc::new(DemoAsrEngine::new()), false));
        }

        // Check if caller selected whisper-cpp OR passed a Whisper model ID directly (e.g. "whisper-large-v3-turbo", "local:ggml-...")
        let discovered_models = self.list_models();
        let matched_whisper_model = discovered_models.iter().find(|m| {
            m.engine == "whisper-cpp"
                && (m.id.eq_ignore_ascii_case(&req.asr_engine)
                    || req
                        .asr_model
                        .as_deref()
                        .map(|id| m.id.eq_ignore_ascii_case(id))
                        .unwrap_or(false))
        });

        if matches!(
            engine_lower.as_str(),
            "whisper-cpp" | "whisper_cpp" | "whisper"
        ) || matched_whisper_model.is_some()
        {
            let requested_model = req
                .asr_model
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    if matched_whisper_model.is_some() {
                        req.asr_engine.as_str()
                    } else {
                        "whisper-large-v3-turbo"
                    }
                });

            let model_path = self.resolve_whisper_model_path(requested_model, &discovered_models)?;
            let cli_path = self.resolve_whisper_cli_path()?;

            // Prefer resident WhisperServerEngine when sibling whisper-server.exe exists!
            if let Some(server_path) = find_sibling_whisper_server(&cli_path) {
                if check_whisper_cli_pe(&server_path.to_string_lossy()).valid {
                    let key = (server_path.clone(), model_path.clone());
                    let mut pool = self
                        .asr_server_pool
                        .lock()
                        .map_err(|_| CoreError::Internal("asr_server_pool lock poisoned".into()))?;
                    if let Some(existing) = pool.get(&key) {
                        return Ok((Arc::clone(existing), false));
                    }
                    let server_engine: Arc<dyn AsrEngine> = Arc::new(WhisperServerEngine::new(
                        WhisperServerConfig::new(server_path, model_path),
                    ));
                    pool.insert(key, Arc::clone(&server_engine));
                    return Ok((server_engine, false));
                }
            }

            let cfg = WhisperCppConfig::new(cli_path, model_path);
            return Ok((Arc::new(WhisperCppEngine::new(cfg)), true));
        }

        match engine_lower.as_str() {
            "sherpa-onnx" | "sherpa_onnx" | "sensevoice" | "sensevoice-small" => {
                let model_id = req.asr_model.as_deref().unwrap_or("sensevoice-small");
                let model_path = discovered_models
                    .iter()
                    .find(|m| m.id.eq_ignore_ascii_case(model_id))
                    .and_then(|m| m.local_path.as_deref().map(PathBuf::from))
                    .or_else(|| self.models.model_path(model_id))
                    .unwrap_or_else(|| PathBuf::from(model_id));
                let bin = std::env::var("SHERPA_ONNX_BIN")
                    .unwrap_or_else(|_| "sherpa-onnx-offline".to_string());
                let model_dir = model_path
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.models.models_dir().to_path_buf());
                let cfg = SherpaOnnxConfig::sense_voice(bin, model_dir);
                Ok((Arc::new(SherpaOnnxEngine::new(cfg)), false))
            }
            "openai" | "cloud-openai" => {
                let key = self
                    .resolve_provider_key("openai", "OPENAI_API_KEY")
                    .ok_or_else(|| {
                        CoreError::Provider("OpenAI API key not configured".to_string())
                    })?;
                Ok((
                    Arc::new(CloudWhisperEngine::new(CloudWhisperConfig::openai(key))),
                    false,
                ))
            }
            "groq" | "cloud-groq" => {
                let key = self
                    .resolve_provider_key("groq", "GROQ_API_KEY")
                    .ok_or_else(|| {
                        CoreError::Provider("Groq API key not configured".to_string())
                    })?;
                Ok((
                    Arc::new(CloudWhisperEngine::new(CloudWhisperConfig::groq(key))),
                    false,
                ))
            }
            _ => Ok((Arc::new(DemoAsrEngine::new()), false)),
        }
    }

    fn resolve_whisper_model_path(
        &self,
        model_id_or_path: &str,
        discovered_models: &[ModelInfo],
    ) -> CoreResult<PathBuf> {
        let direct = PathBuf::from(model_id_or_path);
        if direct.is_file() {
            return Ok(direct);
        }

        if let Some(found) = discovered_models
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(model_id_or_path) && m.installed)
        {
            if let Some(lp) = &found.local_path {
                let p = PathBuf::from(lp);
                if p.is_file() {
                    return Ok(p);
                }
            }
        }

        // Fall back to first installed whisper-cpp model if default requested
        if let Some(any_whisper) = discovered_models
            .iter()
            .find(|m| m.engine == "whisper-cpp" && m.installed)
        {
            if let Some(lp) = &any_whisper.local_path {
                let p = PathBuf::from(lp);
                if p.is_file() {
                    return Ok(p);
                }
            }
        }

        Err(CoreError::NotFound(format!(
            "Whisper model '{}' not found locally. Add your model folder (e.g. D:\\ai\\models) in Models & Services or download a Whisper model.",
            model_id_or_path
        )))
    }

    fn resolve_whisper_cli_path(&self) -> CoreResult<PathBuf> {
        let settings = self.storage.get_settings()?;

        // 1. Explicitly configured whisper_cli_path in settings (validate strictly and report clear errors!)
        if let Some(configured) = settings
            .whisper_cli_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let check = check_whisper_cli_pe(configured);
            if check.valid {
                return Ok(PathBuf::from(configured));
            }
            return Err(CoreError::InvalidArgument(check.message));
        }

        // 2. Environment variable WHISPER_CPP_BIN
        if let Ok(env_bin) = std::env::var("WHISPER_CPP_BIN") {
            let trimmed = env_bin.trim();
            if !trimmed.is_empty() {
                let check = check_whisper_cli_pe(trimmed);
                if check.valid {
                    return Ok(PathBuf::from(trimmed));
                }
                return Err(CoreError::InvalidArgument(check.message));
            }
        }

        // 3. Auto-detect inside managed `<data_dir>/bin/whisper-cpp/` and `<data_dir>/bin/`
        if let Some(managed) = self.models.auto_detect_whisper_cli() {
            return Ok(managed);
        }

        // 4. Auto-search OS local app bin dir and PATH
        let mut candidates: Vec<PathBuf> = vec![
            self.data_dir.join("bin").join("whisper-cpp").join("whisper-cli.exe"),
            self.data_dir.join("bin").join("whisper-cli.exe"),
        ];
        if let Some(local_app) = dirs::data_local_dir() {
            candidates.push(
                local_app
                    .join("SubForge")
                    .join("bin")
                    .join("whisper-cpp")
                    .join("whisper-cli.exe"),
            );
            candidates.push(local_app.join("SubForge").join("bin").join("whisper-cli.exe"));
        }
        if let Ok(path_var) = std::env::var("PATH") {
            for entry in std::env::split_paths(&path_var) {
                candidates.push(entry.join("whisper-cli.exe"));
                candidates.push(entry.join("whisper-cli"));
            }
        }

        for cand in candidates {
            if cand.is_file() {
                let s = cand.to_string_lossy();
                if check_whisper_cli_pe(&s).valid {
                    return Ok(cand);
                }
            }
        }

        Err(CoreError::InvalidArgument(
            "未找到 whisper-cli.exe（whisper.cpp 命令行工具）。请在「模型与服务」点击「一键安装 whisper-cli」，或手动指定官方 whisper.cpp Release 中的 whisper-cli.exe（请勿选择 GUI 版 whisper.exe）。 / whisper-cli.exe not found. Click 'One-Click Install whisper-cli' in Models & Services or configure whisper-cli.exe path."
                .to_string(),
        ))
    }

    /// Resolve a `ProviderConfig` for an `"ollama"` or `"ollama:<model>"` translator target.
    pub fn resolve_ollama_provider_config(
        &self,
        translator_spec: &str,
        model_override: Option<&str>,
    ) -> CoreResult<ProviderConfig> {
        let settings = self.storage.get_settings()?;
        let base_root = settings.ollama_base_url.trim().trim_end_matches('/');
        let base_url = if base_root.ends_with("/v1") {
            base_root.to_string()
        } else {
            format!("{}/v1", base_root)
        };

        let explicit_model = translator_spec
            .strip_prefix("ollama:")
            .or_else(|| translator_spec.strip_prefix("OLLAMA:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                model_override
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            });

        let model_name = if let Some(m) = explicit_model {
            m
        } else if let Some(stored) = self
            .storage
            .list_providers()?
            .into_iter()
            .find(|p| p.id == "ollama")
            .filter(|p| !p.model.trim().is_empty())
        {
            stored.model
        } else {
            preferred_ollama_model(&self.list_models())
        };

        Ok(ProviderConfig::new("ollama", ProviderKind::Ollama)
            .with_base_url(base_url)
            .with_model(model_name))
    }

    fn build_translator(&self, req: &CreateJobRequest) -> CoreResult<Arc<dyn Translator>> {
        let lower = req.translator.to_ascii_lowercase();
        if lower == "demo" || lower == "mock" {
            return Ok(Arc::new(DemoTranslator::new()));
        }
        if lower == "deepl" {
            let key = self
                .resolve_provider_key("deepl", "DEEPL_API_KEY")
                .ok_or_else(|| CoreError::Provider("DeepL API key not configured".to_string()))?;
            return Ok(Arc::new(DeepLTranslator::new(DeepLConfig::new(key))));
        }
        if lower == "ollama" || lower.starts_with("ollama:") {
            let cfg = self.resolve_ollama_provider_config(
                &req.translator,
                req.translator_model.as_deref(),
            )?;
            let model_name = cfg.model.clone();
            let chain = FailoverChain::new(vec![cfg]);
            let client = ProviderClient::new(chain)
                .map_err(|e| CoreError::Provider(e.to_string()))?
                .with_secret_store(self.secrets.clone());
            return Ok(Arc::new(
                LlmTranslator::new(Arc::new(client)).with_model(model_name),
            ));
        }

        let other = req.translator.as_str();
        let kind = parse_provider_kind(other);
        let mut cfg = ProviderConfig::new(other, kind);
        if let Some(model) = &req.translator_model {
            cfg = cfg.with_model(model);
        }
        let env_name = match kind {
            ProviderKind::DeepSeek => "DEEPSEEK_API_KEY",
            ProviderKind::OpenAi => "OPENAI_API_KEY",
            ProviderKind::Gemini => "GEMINI_API_KEY",
            ProviderKind::Claude => "ANTHROPIC_API_KEY",
            ProviderKind::Qwen => "DASHSCOPE_API_KEY",
            ProviderKind::Groq => "GROQ_API_KEY",
            _ => "OPENAI_API_KEY",
        };
        if let Some(key) = self.resolve_provider_key(other, env_name) {
            cfg = cfg.with_api_key(key);
        }
        let settings = self.storage.get_settings()?;
        let mut chain = FailoverChain::new(vec![cfg]);
        if let Some(limit) = settings.budget_limit_usd {
            chain = chain.with_budget_limit(limit);
        }
        let client = ProviderClient::new(chain)
            .map_err(|e| CoreError::Provider(e.to_string()))?
            .with_secret_store(self.secrets.clone());
        Ok(Arc::new(LlmTranslator::new(Arc::new(client))))
    }

    fn resolve_provider_key(&self, provider_id: &str, env_var: &str) -> Option<String> {
        if let Ok(Some(secret)) = self.secrets.get_secret(&format!("provider:{provider_id}")) {
            if !secret.trim().is_empty() {
                return Some(secret);
            }
        }
        std::env::var(env_var).ok().filter(|v| !v.trim().is_empty())
    }

    fn load_confirmed_glossary(&self, project_id: &str) -> CoreResult<Vec<GlossaryEntry>> {
        let terms = self.storage.list_glossary_terms(Some(project_id))?;
        Ok(terms
            .into_iter()
            .filter(|t| t.confirmed)
            .map(|t| {
                let mut e = GlossaryEntry::new(t.source_term, t.target_term);
                if let Some(n) = t.notes {
                    e = e.with_note(n);
                }
                e
            })
            .collect())
    }
}

fn seed_default_providers(storage: &Storage) -> CoreResult<()> {
    let now = Utc::now().to_rfc3339();
    let defaults = [
        (
            "deepseek",
            "DeepSeek",
            "deepseek",
            ProviderKind::DeepSeek.default_base_url(),
            ProviderKind::DeepSeek.default_model(),
            1,
        ),
        (
            "openai",
            "OpenAI",
            "openai",
            ProviderKind::OpenAi.default_base_url(),
            ProviderKind::OpenAi.default_model(),
            2,
        ),
        (
            "gemini",
            "Google Gemini",
            "gemini",
            ProviderKind::Gemini.default_base_url(),
            ProviderKind::Gemini.default_model(),
            3,
        ),
        (
            "claude",
            "Anthropic Claude",
            "claude",
            ProviderKind::Claude.default_base_url(),
            ProviderKind::Claude.default_model(),
            4,
        ),
        (
            "qwen",
            "Qwen (DashScope)",
            "qwen",
            ProviderKind::Qwen.default_base_url(),
            ProviderKind::Qwen.default_model(),
            5,
        ),
        (
            "ollama",
            "Ollama (本地)",
            "ollama",
            ProviderKind::Ollama.default_base_url(),
            "qwen3:8b",
            6,
        ),
    ];
    for (id, name, kind, base_url, model, priority) in defaults {
        storage.upsert_provider(&ProviderRecord {
            id: id.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            base_url: base_url.to_string(),
            model: model.to_string(),
            enabled: priority <= 3 || id == "ollama",
            priority,
            rpm_limit: 60,
            tpm_limit: 120_000,
            max_concurrency: 6,
            monthly_cost_usd: 0.0,
            last_latency_ms: None,
            status: if id == "ollama" {
                "ready".to_string()
            } else {
                "unconfigured".to_string()
            },
            updated_at: now.clone(),
        })?;
    }
    Ok(())
}

fn preferred_ollama_model(models: &[ModelInfo]) -> String {
    if let Some(hymt) = models.iter().find(|m| {
        m.engine == "ollama"
            && m.category == ModelCategory::Translate
            && m.filename.to_ascii_lowercase().contains("hy-mt")
    }) {
        return hymt.filename.clone();
    }
    if let Some(any_ollama) = models
        .iter()
        .find(|m| m.engine == "ollama" && m.category == ModelCategory::Translate)
    {
        return any_ollama.filename.clone();
    }
    "qwen3:8b".to_string()
}

fn ensure_ollama_provider(
    storage: &Storage,
    models: &ModelManager,
    settings: &AppSettings,
) -> CoreResult<()> {
    let discovered =
        models.list_models_with_discovery(&settings.extra_model_dirs, &settings.ollama_base_url);
    let preferred = preferred_ollama_model(&discovered);
    let base_root = settings.ollama_base_url.trim().trim_end_matches('/');
    let base_url = if base_root.ends_with("/v1") {
        base_root.to_string()
    } else {
        format!("{}/v1", base_root)
    };
    let now = Utc::now().to_rfc3339();
    let providers = storage.list_providers()?;

    match providers.into_iter().find(|p| p.id == "ollama") {
        None => {
            storage.upsert_provider(&ProviderRecord {
                id: "ollama".to_string(),
                name: "Ollama (本地)".to_string(),
                kind: "ollama".to_string(),
                base_url,
                model: preferred,
                enabled: true,
                priority: 6,
                rpm_limit: 120,
                tpm_limit: 500_000,
                max_concurrency: 4,
                monthly_cost_usd: 0.0,
                last_latency_ms: None,
                status: "ready".to_string(),
                updated_at: now,
            })?;
        }
        Some(mut existing) => {
            let mut changed = false;
            if existing.model == "qwen2.5:7b"
                || (existing.model == "qwen3:8b" && preferred.to_ascii_lowercase().contains("hy-mt"))
            {
                existing.model = preferred;
                changed = true;
            }
            if existing.status == "unconfigured" {
                existing.status = "ready".to_string();
                changed = true;
            }
            if changed {
                existing.base_url = base_url;
                existing.updated_at = now;
                storage.upsert_provider(&existing)?;
            }
        }
    }
    Ok(())
}

fn build_chunk_subtitle_segments(asr: &AsrResult) -> Vec<SubtitleSegment> {
    let all_words: Vec<WordTiming> = asr
        .segments
        .iter()
        .flat_map(|s| s.words.iter())
        .map(|w| WordTiming::new(&w.word, w.start_ms, w.end_ms, w.probability))
        .collect();

    if !all_words.is_empty() && asr.segments.len() == 1 {
        let cues = segment_words_into_cues(&all_words, &SegmentationConfig::default());
        if !cues.is_empty() {
            return cues;
        }
    }

    asr.segments
        .iter()
        .enumerate()
        .map(|(i, raw)| {
            let mut seg = SubtitleSegment::new(i + 1, raw.start_ms, raw.end_ms, raw.text.trim());
            seg.words = raw
                .words
                .iter()
                .map(|w| WordTiming::new(&w.word, w.start_ms, w.end_ms, w.probability))
                .collect();
            seg.speaker = raw.speaker.clone();
            seg.confidence = (raw.avg_logprob.exp()).clamp(0.05, 1.0);
            seg
        })
        .collect()
}

fn segments_to_records(
    media_id: &str,
    chunk_idx: i32,
    segments: &[SubtitleSegment],
    target_lang: Option<&str>,
) -> Vec<SegmentRecord> {
    segments
        .iter()
        .enumerate()
        .map(|(i, s)| SegmentRecord {
            id: format!("seg_{}_{}_{}", media_id, chunk_idx, i + 1),
            media_id: media_id.to_string(),
            chunk_idx,
            idx: (i + 1) as i32,
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            text: s.text.clone(),
            translated_text: s.translated_text.clone(),
            target_lang: target_lang.map(str::to_string),
            words: s
                .words
                .iter()
                .map(|w| WordTimingRecord {
                    word: w.word.clone(),
                    start_ms: w.start_ms,
                    end_ms: w.end_ms,
                    probability: w.probability,
                })
                .collect(),
            speaker: s.speaker.clone(),
            confidence: s.confidence,
            qa_flags: s.qa_flags.iter().map(|f| format!("{:?}", f)).collect(),
        })
        .collect()
}

fn records_to_segments(records: &[SegmentRecord]) -> Vec<SubtitleSegment> {
    records
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut seg = SubtitleSegment::new(i + 1, r.start_ms, r.end_ms, &r.text);
            seg.translated_text = r.translated_text.clone();
            seg.words = r
                .words
                .iter()
                .map(|w| WordTiming::new(&w.word, w.start_ms, w.end_ms, w.probability))
                .collect();
            seg.speaker = r.speaker.clone();
            seg.confidence = r.confidence;
            seg
        })
        .collect()
}

fn glossary_signature(entries: &[GlossaryEntry]) -> String {
    entries
        .iter()
        .map(|g| format!("{}={}", g.source, g.target))
        .collect::<Vec<_>>()
        .join(";")
}

fn split_text_half(text: &str) -> (String, String) {
    let trimmed = text.trim();
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() >= 2 {
        let mid = words.len() / 2;
        return (words[..mid].join(" "), words[mid..].join(" "));
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mid = (chars.len() / 2).max(1).min(chars.len());
    (
        chars[..mid].iter().collect(),
        chars[mid..].iter().collect(),
    )
}

pub fn parse_subtitle_format(s: &str) -> SubtitleFormat {
    SubtitleFormat::from_extension(s).unwrap_or(SubtitleFormat::Srt)
}

pub fn parse_bilingual_mode(bilingual: bool, mode_str: &str) -> BilingualMode {
    if !bilingual {
        return match mode_str.to_ascii_lowercase().as_str() {
            "source_only" | "source" => BilingualMode::SourceOnly,
            _ => BilingualMode::TargetOnly,
        };
    }
    match mode_str.to_ascii_lowercase().as_str() {
        "bilingual_top_source" | "top_source" => BilingualMode::BilingualTopSource,
        "target_only" | "target" => BilingualMode::TargetOnly,
        "source_only" | "source" => BilingualMode::SourceOnly,
        _ => BilingualMode::BilingualTopTarget,
    }
}

pub fn parse_translation_mode(s: &str) -> TranslationMode {
    match s.to_ascii_lowercase().as_str() {
        "fast" => TranslationMode::Fast,
        "polish" => TranslationMode::Polish,
        _ => TranslationMode::Standard,
    }
}

pub fn parse_style_preset(s: &str) -> StylePreset {
    match s.to_ascii_lowercase().as_str() {
        "documentary" => StylePreset::Documentary,
        "tech_lecture" | "tech" => StylePreset::TechLecture,
        "anime" => StylePreset::Anime,
        "news" => StylePreset::News,
        "movie_colloquial" | "movie" | "" => StylePreset::MovieColloquial,
        custom => StylePreset::Custom(custom.to_string()),
    }
}

pub fn parse_provider_kind(s: &str) -> ProviderKind {
    match s.to_ascii_lowercase().as_str() {
        "openai" => ProviderKind::OpenAi,
        "deepseek" => ProviderKind::DeepSeek,
        "gemini" => ProviderKind::Gemini,
        "claude" | "anthropic" => ProviderKind::Claude,
        "qwen" | "dashscope" => ProviderKind::Qwen,
        "groq" => ProviderKind::Groq,
        "deepl" => ProviderKind::DeepL,
        "ollama" => ProviderKind::Ollama,
        "lmstudio" | "lm_studio" => ProviderKind::LmStudio,
        _ => ProviderKind::CustomOpenAi,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::process::Command;

    #[tokio::test]
    async fn end_to_end_demo_pipeline_and_sqlite_resume() {
        let dir = tempfile::tempdir().unwrap();
        let video_path = dir.path().join("sample.mp4");

        // Synthesize a 4-second MP4 clip with 440Hz tone using ffmpeg
        let mut ffmpeg_cmd = Command::new("ffmpeg");
        #[cfg(windows)]
        {
            ffmpeg_cmd.creation_flags(0x0800_0000);
        }
        let out = ffmpeg_cmd
            .args([
                "-v", "error", "-y",
                "-f", "lavfi", "-i", "color=c=blue:s=320x240:r=24:d=4",
                "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=4",
                "-c:v", "libx264", "-pix_fmt", "yuv420p",
                "-c:a", "aac", "-shortest",
            ])
            .arg(&video_path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .expect("ffmpeg must be available in PATH");
        assert!(
            out.status.success(),
            "ffmpeg failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let engine = SubForgeEngine::open(dir.path().join("data")).unwrap();
        let req = CreateJobRequest {
            input_path: video_path.to_string_lossy().to_string(),
            target_lang: "zh".to_string(),
            asr_engine: "demo".to_string(),
            translator: "demo".to_string(),
            translation_mode: "standard".to_string(),
            output_format: "srt".to_string(),
            bilingual: true,
            ..Default::default()
        };

        let job = engine.run_job_to_completion(req).await.unwrap();
        assert_eq!(job.status, JobStatus::Completed);
        assert!(job.segment_count > 0);

        let srt_path = PathBuf::from(job.output_path.unwrap());
        assert!(srt_path.exists());
        let srt_content = std::fs::read_to_string(&srt_path).unwrap();
        assert!(srt_content.contains("-->"));
        assert!(srt_content.contains("SubForge"));

        // Export ASS and VTT from persisted SQLite segments
        let ass_res = engine
            .export_subtitles(
                &job.job_id,
                ExportRequest {
                    format: "ass".into(),
                    output_path: None,
                    bilingual: true,
                    bilingual_mode: "bilingual_top_target".into(),
                    soft_mux: false,
                    hard_burn: false,
                    hardware_encoder: None,
                },
            )
            .await
            .unwrap();
        assert!(PathBuf::from(&ass_res.subtitle_path).exists());

        // Test playhead reprioritization endpoint
        let ph = engine
            .prioritize_playhead(PlayheadUpdateRequest {
                media_id: Some(job.media_id.clone()),
                media_path: None,
                position_ms: 1500,
                target_lang: Some("zh".into()),
                auto_start: false,
            })
            .unwrap();
        assert!(ph.ready_segments > 0);

        // Test segment editing: split, merge, update, retranslate
        let (_, segs) = engine.list_segments(&job.job_id).unwrap();
        let initial_count = segs.len();
        assert!(initial_count >= 1);
        let first_id = segs[0].id.clone();

        let after_split = engine.split_segment(&job.job_id, &first_id, None).unwrap();
        assert_eq!(after_split.len(), initial_count + 1);

        let after_merge = engine
            .merge_segments(&job.job_id, &after_split[0].id, &after_split[1].id)
            .unwrap();
        assert_eq!(after_merge.len(), initial_count);

        let retr = engine
            .retranslate_segment(&job.job_id, &after_merge[0].id, Some("polish"), Some("demo"))
            .await
            .unwrap();
        assert!(retr.translated_text.is_some());

        // Second run on same video hits ContentCache for ASR + Translation!
        let job2 = engine
            .run_job_to_completion(CreateJobRequest {
                input_path: video_path.to_string_lossy().to_string(),
                target_lang: "zh".to_string(),
                asr_engine: "demo".to_string(),
                translator: "demo".to_string(),
                translation_mode: "standard".to_string(),
                output_format: "vtt".to_string(),
                bilingual: true,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(job2.status, JobStatus::Completed);
        let cache_stats = engine.cache_stats().unwrap();
        assert!(cache_stats.total_hits >= 1, "expected cache hit on second run");
    }

    #[test]
    fn ollama_provider_routing_and_whisper_cli_gui_rejection() {
        let dir = tempfile::tempdir().unwrap();
        let ext = dir.path().join("external_models");
        let whisper_dir = ext.join("whisper-models");
        std::fs::create_dir_all(&whisper_dir).unwrap();
        let turbo_bin = whisper_dir.join("ggml-large-v3-turbo.bin");
        std::fs::write(&turbo_bin, vec![7u8; 4096]).unwrap();

        let hymt_dir = ext
            .join("ollama")
            .join("manifests")
            .join("registry.ollama.ai")
            .join("library")
            .join("Hy-MT2");
        std::fs::create_dir_all(&hymt_dir).unwrap();
        std::fs::write(hymt_dir.join("latest"), r#"{"layers":[{"size":4096000000}]}"#).unwrap();

        // Synthetic Windows GUI PE executable (Subsystem = 2) vs Console CUI PE (Subsystem = 3)
        let make_pe = |subsystem: u16| {
            let mut b = vec![0u8; 256];
            b[0] = b'M';
            b[1] = b'Z';
            b[60..64].copy_from_slice(&0x80u32.to_le_bytes());
            b[0x80..0x84].copy_from_slice(b"PE\0\0");
            b[0x98..0x9A].copy_from_slice(&0x020bu16.to_le_bytes());
            b[0xDC..0xDE].copy_from_slice(&subsystem.to_le_bytes());
            b
        };
        let gui_exe = dir.path().join("whisper.exe");
        let cli_exe = dir.path().join("whisper-cli.exe");
        std::fs::write(&gui_exe, make_pe(2)).unwrap();
        std::fs::write(&cli_exe, make_pe(3)).unwrap();

        let engine = SubForgeEngine::open(dir.path().join("data")).unwrap();
        let mut settings = engine.get_settings().unwrap();
        settings.extra_model_dirs = vec![ext.to_string_lossy().to_string()];
        settings.ollama_base_url = "http://127.0.0.1:19999".to_string(); // closed port -> manifest fallback
        settings.whisper_cli_path = Some(gui_exe.to_string_lossy().to_string());
        engine.save_settings(settings.clone()).unwrap();

        let models = engine.rescan_models().unwrap();
        assert!(models
            .iter()
            .any(|m| m.id == "whisper-large-v3-turbo" && m.installed));
        assert!(models
            .iter()
            .any(|m| m.id == "ollama:Hy-MT2" && m.installed && m.recommended));

        // Ollama provider was auto-updated to Hy-MT2 and routes cleanly without API key
        let ollama_prov = engine
            .list_providers()
            .unwrap()
            .into_iter()
            .find(|p| p.id == "ollama")
            .unwrap();
        assert_eq!(ollama_prov.model, "Hy-MT2");

        let cfg_direct = engine
            .resolve_ollama_provider_config("ollama:Hy-MT2", None)
            .unwrap();
        assert_eq!(cfg_direct.model, "Hy-MT2");
        assert_eq!(cfg_direct.base_url, "http://127.0.0.1:19999/v1");
        assert!(cfg_direct.api_key.is_none());

        // Building translator for "ollama:Hy-MT2" succeeds cleanly
        let tr = engine
            .build_translator(&CreateJobRequest {
                translator: "ollama:Hy-MT2".to_string(),
                ..Default::default()
            })
            .unwrap();
        assert!(!tr.name().is_empty());

        // Building whisper-cpp ASR with GUI whisper.exe fails fast with a clear GUI error
        let err = engine
            .build_asr_engine(&CreateJobRequest {
                asr_engine: "whisper-large-v3-turbo".to_string(),
                ..Default::default()
            })
            .err()
            .expect("GUI whisper.exe must be rejected");
        assert!(err.to_string().contains("GUI"));

        // Switching to valid CUI whisper-cli.exe succeeds cleanly!
        settings.whisper_cli_path = Some(cli_exe.to_string_lossy().to_string());
        engine.save_settings(settings.clone()).unwrap();
        let asr = engine
            .build_asr_engine(&CreateJobRequest {
                asr_engine: "whisper-large-v3-turbo".to_string(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(asr.name(), "whisper-cpp");

        // Clearing whisper_cli_path still auto-detects `<data_dir>/bin/whisper-cpp/whisper-cli.exe`!
        let managed_dir = dir.path().join("data").join("bin").join("whisper-cpp");
        std::fs::create_dir_all(&managed_dir).unwrap();
        std::fs::write(managed_dir.join("whisper-cli.exe"), make_pe(3)).unwrap();
        settings.whisper_cli_path = None;
        engine.save_settings(settings).unwrap();
        let auto_asr = engine
            .build_asr_engine(&CreateJobRequest {
                asr_engine: "whisper-large-v3-turbo".to_string(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(auto_asr.name(), "whisper-cpp");

        // When sibling `whisper-server.exe` exists alongside `whisper-cli.exe`, engine selects
        // and pools resident `WhisperServerEngine` across consecutive calls!
        std::fs::write(managed_dir.join("whisper-server.exe"), make_pe(3)).unwrap();
        let (srv_a, cold_a) = engine
            .build_asr_engine_with_mode(&CreateJobRequest {
                asr_engine: "whisper-large-v3-turbo".to_string(),
                ..Default::default()
            })
            .unwrap();
        let (srv_b, cold_b) = engine
            .build_asr_engine_with_mode(&CreateJobRequest {
                asr_engine: "whisper-large-v3-turbo".to_string(),
                ..Default::default()
            })
            .unwrap();
        assert!(!cold_a && !cold_b);
        assert_eq!(srv_a.name(), "whisper-server");
        assert!(Arc::ptr_eq(&srv_a, &srv_b), "resident server must be reused across jobs");

        // HardwareReport is cached so subsequent calls return instantly without re-running PowerShell
        let hw1 = engine.detect_hardware();
        let t0 = Instant::now();
        let hw2 = engine.detect_hardware();
        assert!(t0.elapsed() < Duration::from_millis(20));
        assert_eq!(hw1, hw2);
    }

    #[test]
    fn delete_job_cascades_and_clear_finished_preserves_active_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let engine = SubForgeEngine::open_in_memory(dir.path()).unwrap();

        let make_job_with_status = |name: &str, status: JobStatus| -> JobSummary {
            let (mut job, req) = engine
                .prepare_job_records(CreateJobRequest {
                    input_path: format!("{name}.mp4"),
                    project_name: Some(name.to_string()),
                    ..Default::default()
                })
                .unwrap();
            job.status = status;
            engine.storage().upsert_job(&job, &req).unwrap();
            engine
                .storage()
                .replace_all_segments(
                    &job.media_id,
                    &[SegmentRecord {
                        id: format!("seg_{}", job.job_id),
                        media_id: job.media_id.clone(),
                        chunk_idx: 0,
                        idx: 1,
                        start_ms: 0,
                        end_ms: 2000,
                        text: "Hello".into(),
                        translated_text: Some("你好".into()),
                        target_lang: Some("zh".into()),
                        words: vec![],
                        speaker: None,
                        confidence: 0.99,
                        qa_flags: vec![],
                    }],
                )
                .unwrap();
            engine
                .storage()
                .insert_task_run(&TaskRunRecord {
                    id: format!("run_{}", job.job_id),
                    job_id: job.job_id.clone(),
                    chunk_id: None,
                    stage: "asr".into(),
                    provider: "demo".into(),
                    status: status.as_str().into(),
                    attempts: 1,
                    error: None,
                    tokens: 0,
                    cost_usd: 0.0,
                    duration_ms: 10,
                    created_at: Utc::now().to_rfc3339(),
                })
                .unwrap();
            job
        };

        let j_done = make_job_with_status("done_clip", JobStatus::Completed);
        let j_fail = make_job_with_status("fail_clip", JobStatus::Failed);
        let j_cancel = make_job_with_status("cancel_clip", JobStatus::Cancelled);
        let j_run = make_job_with_status("run_clip", JobStatus::Running);
        let j_queue = make_job_with_status("queue_clip", JobStatus::Queued);

        // 1. Delete individual failed job & confirm cascade cleanup of project, media, segments, task_runs
        assert!(engine.delete_job(&j_fail.job_id).unwrap());
        assert!(!engine.delete_job(&j_fail.job_id).unwrap()); // non-existent returns Ok(false)
        assert!(engine.get_job(&j_fail.job_id).unwrap().is_none());
        assert!(engine.get_media(&j_fail.media_id).unwrap().is_none());
        assert!(engine.storage().get_project(&j_fail.project_id).unwrap().is_none());
        assert!(engine.storage().list_segments(&j_fail.media_id).unwrap().is_empty());

        // 2. Clear remaining finished jobs (completed + cancelled = 2), preserving running & queued
        let cleared = engine.clear_finished_jobs().unwrap();
        assert_eq!(cleared, 2);

        let remaining = engine.list_jobs().unwrap();
        assert_eq!(remaining.len(), 2);
        let rem_ids: Vec<&str> = remaining.iter().map(|j| j.job_id.as_str()).collect();
        assert!(rem_ids.contains(&j_run.job_id.as_str()));
        assert!(rem_ids.contains(&j_queue.job_id.as_str()));
        assert!(engine.get_job(&j_done.job_id).unwrap().is_none());
        assert!(engine.get_job(&j_cancel.job_id).unwrap().is_none());
        assert_eq!(engine.list_projects().unwrap().len(), 2);
    }
}
