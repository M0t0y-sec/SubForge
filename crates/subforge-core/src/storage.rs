use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{CoreError, CoreResult};
use crate::types::{
    AppSettings, ChunkRecord, CreateJobRequest, DashboardStats, GlossaryTermRecord, JobStage,
    JobStatus, JobSummary, MediaRecord, ProjectRecord, ProviderRecord, SegmentRecord,
    TaskPriority, TaskRunRecord, TranslationRecord, WordTimingRecord,
};

/// SQLite WAL-backed persistent storage for projects, media, chunks, segments,
/// translations, glossary terms, task runs, content cache, providers, settings, and jobs.
#[derive(Clone)]
pub struct Storage {
    conn: Arc<Mutex<Connection>>,
    db_path: PathBuf,
}

impl Storage {
    /// Open or create a SQLite database at `path` in WAL mode and run migrations.
    pub fn open<P: AsRef<Path>>(path: P) -> CoreResult<Self> {
        let db_path = path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(&db_path)?;
        let storage = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path,
        };
        storage.configure_and_migrate()?;
        Ok(storage)
    }

    /// Open an in-memory SQLite database (ideal for unit tests).
    pub fn open_in_memory() -> CoreResult<Self> {
        let conn = Connection::open_in_memory()?;
        let storage = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path: PathBuf::from(":memory:"),
        };
        storage.configure_and_migrate()?;
        Ok(storage)
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub(crate) fn with_conn<F, R>(&self, f: F) -> CoreResult<R>
    where
        F: FnOnce(&mut Connection) -> CoreResult<R>,
    {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| CoreError::Internal("SQLite connection mutex poisoned".to_string()))?;
        f(&mut guard)
    }

    fn configure_and_migrate(&self) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute_batch(
                "
                PRAGMA journal_mode = WAL;
                PRAGMA synchronous = NORMAL;
                PRAGMA foreign_keys = ON;
                PRAGMA busy_timeout = 5000;

                CREATE TABLE IF NOT EXISTS projects (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    source_lang TEXT,
                    target_lang TEXT NOT NULL,
                    style_preset TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'active',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS media (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    path TEXT NOT NULL,
                    audio_hash TEXT,
                    duration_secs REAL NOT NULL DEFAULT 0.0,
                    src_lang TEXT,
                    video_codec TEXT,
                    audio_codec TEXT,
                    width INTEGER,
                    height INTEGER,
                    waveform_json TEXT NOT NULL DEFAULT '[]',
                    created_at TEXT NOT NULL,
                    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
                );
                CREATE INDEX IF NOT EXISTS idx_media_project ON media(project_id);
                CREATE INDEX IF NOT EXISTS idx_media_path ON media(path);

                CREATE TABLE IF NOT EXISTS jobs (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    media_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    input_path TEXT NOT NULL,
                    output_path TEXT,
                    request_json TEXT NOT NULL,
                    status TEXT NOT NULL,
                    current_stage TEXT NOT NULL,
                    progress REAL NOT NULL DEFAULT 0.0,
                    stage_progress_json TEXT NOT NULL DEFAULT '{}',
                    completed_chunks INTEGER NOT NULL DEFAULT 0,
                    total_chunks INTEGER NOT NULL DEFAULT 0,
                    segment_count INTEGER NOT NULL DEFAULT 0,
                    duration_secs REAL NOT NULL DEFAULT 0.0,
                    realtime_factor REAL NOT NULL DEFAULT 0.0,
                    eta_seconds REAL,
                    cost_usd REAL NOT NULL DEFAULT 0.0,
                    priority INTEGER NOT NULL DEFAULT 2,
                    error TEXT,
                    recovery_log_json TEXT NOT NULL DEFAULT '[]',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE,
                    FOREIGN KEY (media_id) REFERENCES media(id) ON DELETE CASCADE
                );
                CREATE INDEX IF NOT EXISTS idx_jobs_status ON jobs(status);
                CREATE INDEX IF NOT EXISTS idx_jobs_media ON jobs(media_id);

                CREATE TABLE IF NOT EXISTS chunks (
                    id TEXT PRIMARY KEY,
                    media_id TEXT NOT NULL,
                    idx INTEGER NOT NULL,
                    start_ms INTEGER NOT NULL,
                    end_ms INTEGER NOT NULL,
                    stage TEXT NOT NULL,
                    status TEXT NOT NULL,
                    audio_hash TEXT,
                    priority INTEGER NOT NULL DEFAULT 2,
                    attempts INTEGER NOT NULL DEFAULT 0,
                    last_error TEXT,
                    updated_at TEXT NOT NULL,
                    UNIQUE(media_id, idx),
                    FOREIGN KEY (media_id) REFERENCES media(id) ON DELETE CASCADE
                );
                CREATE INDEX IF NOT EXISTS idx_chunks_media_status ON chunks(media_id, status);

                CREATE TABLE IF NOT EXISTS segments (
                    id TEXT PRIMARY KEY,
                    media_id TEXT NOT NULL,
                    chunk_idx INTEGER NOT NULL,
                    idx INTEGER NOT NULL,
                    start_ms INTEGER NOT NULL,
                    end_ms INTEGER NOT NULL,
                    text TEXT NOT NULL,
                    translated_text TEXT,
                    target_lang TEXT,
                    words_json TEXT NOT NULL DEFAULT '[]',
                    speaker TEXT,
                    confidence REAL NOT NULL DEFAULT 1.0,
                    qa_flags_json TEXT NOT NULL DEFAULT '[]',
                    FOREIGN KEY (media_id) REFERENCES media(id) ON DELETE CASCADE
                );
                CREATE INDEX IF NOT EXISTS idx_segments_media_idx ON segments(media_id, idx);

                CREATE TABLE IF NOT EXISTS translations (
                    id TEXT PRIMARY KEY,
                    segment_id TEXT NOT NULL,
                    lang TEXT NOT NULL,
                    text TEXT NOT NULL,
                    provider TEXT NOT NULL,
                    cache_key TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    UNIQUE(segment_id, lang),
                    FOREIGN KEY (segment_id) REFERENCES segments(id) ON DELETE CASCADE
                );
                CREATE INDEX IF NOT EXISTS idx_translations_segment ON translations(segment_id);

                CREATE TABLE IF NOT EXISTS glossary_terms (
                    id TEXT PRIMARY KEY,
                    project_id TEXT,
                    source_term TEXT NOT NULL,
                    target_term TEXT NOT NULL,
                    domain TEXT,
                    notes TEXT,
                    auto_extracted INTEGER NOT NULL DEFAULT 0,
                    confirmed INTEGER NOT NULL DEFAULT 1,
                    created_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_glossary_project ON glossary_terms(project_id);

                CREATE TABLE IF NOT EXISTS task_runs (
                    id TEXT PRIMARY KEY,
                    job_id TEXT NOT NULL,
                    chunk_id TEXT,
                    stage TEXT NOT NULL,
                    provider TEXT NOT NULL,
                    status TEXT NOT NULL,
                    attempts INTEGER NOT NULL DEFAULT 1,
                    error TEXT,
                    tokens INTEGER NOT NULL DEFAULT 0,
                    cost_usd REAL NOT NULL DEFAULT 0.0,
                    duration_ms INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_task_runs_job ON task_runs(job_id);

                CREATE TABLE IF NOT EXISTS content_cache (
                    cache_key TEXT PRIMARY KEY,
                    namespace TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    estimated_cost_usd REAL NOT NULL DEFAULT 0.0,
                    hit_count INTEGER NOT NULL DEFAULT 0,
                    size_bytes INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL,
                    last_accessed_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_cache_namespace ON content_cache(namespace);

                CREATE TABLE IF NOT EXISTS providers (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    base_url TEXT NOT NULL,
                    model TEXT NOT NULL,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    priority INTEGER NOT NULL DEFAULT 10,
                    rpm_limit INTEGER NOT NULL DEFAULT 60,
                    tpm_limit INTEGER NOT NULL DEFAULT 100000,
                    max_concurrency INTEGER NOT NULL DEFAULT 4,
                    monthly_cost_usd REAL NOT NULL DEFAULT 0.0,
                    last_latency_ms INTEGER,
                    status TEXT NOT NULL DEFAULT 'ready',
                    updated_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value_json TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                ",
            )?;
            Ok(())
        })
    }

    // -------------------------------------------------------------------------
    // Projects & Media
    // -------------------------------------------------------------------------

    pub fn upsert_project(&self, project: &ProjectRecord) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, name, source_lang, target_lang, style_preset, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   source_lang = excluded.source_lang,
                   target_lang = excluded.target_lang,
                   style_preset = excluded.style_preset,
                   status = excluded.status,
                   updated_at = excluded.updated_at",
                params![
                    project.id,
                    project.name,
                    project.source_lang,
                    project.target_lang,
                    project.style_preset,
                    project.status,
                    project.created_at,
                    project.updated_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_project(&self, id: &str) -> CoreResult<Option<ProjectRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, name, source_lang, target_lang, style_preset, status, created_at, updated_at
                     FROM projects WHERE id = ?1",
                    params![id],
                    |r| {
                        Ok(ProjectRecord {
                            id: r.get(0)?,
                            name: r.get(1)?,
                            source_lang: r.get(2)?,
                            target_lang: r.get(3)?,
                            style_preset: r.get(4)?,
                            status: r.get(5)?,
                            created_at: r.get(6)?,
                            updated_at: r.get(7)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn list_projects(&self) -> CoreResult<Vec<ProjectRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, source_lang, target_lang, style_preset, status, created_at, updated_at
                 FROM projects ORDER BY updated_at DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(ProjectRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    source_lang: r.get(2)?,
                    target_lang: r.get(3)?,
                    style_preset: r.get(4)?,
                    status: r.get(5)?,
                    created_at: r.get(6)?,
                    updated_at: r.get(7)?,
                })
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn delete_project(&self, project_id: &str) -> CoreResult<bool> {
        self.with_conn(|conn| {
            let affected = conn.execute("DELETE FROM projects WHERE id = ?1", params![project_id])?;
            Ok(affected > 0)
        })
    }

    pub fn upsert_media(&self, media: &MediaRecord) -> CoreResult<()> {
        let waveform_json = serde_json::to_string(&media.waveform_peaks)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO media (id, project_id, path, audio_hash, duration_secs, src_lang, video_codec, audio_codec, width, height, waveform_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                   audio_hash = excluded.audio_hash,
                   duration_secs = excluded.duration_secs,
                   src_lang = excluded.src_lang,
                   video_codec = excluded.video_codec,
                   audio_codec = excluded.audio_codec,
                   width = excluded.width,
                   height = excluded.height,
                   waveform_json = excluded.waveform_json",
                params![
                    media.id,
                    media.project_id,
                    media.path,
                    media.audio_hash,
                    media.duration_secs,
                    media.src_lang,
                    media.video_codec,
                    media.audio_codec,
                    media.width,
                    media.height,
                    waveform_json,
                    media.created_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_media(&self, media_id: &str) -> CoreResult<Option<MediaRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, project_id, path, audio_hash, duration_secs, src_lang, video_codec, audio_codec, width, height, waveform_json, created_at
                     FROM media WHERE id = ?1",
                    params![media_id],
                    |r| {
                        let wf: String = r.get(10)?;
                        let peaks: Vec<f32> = serde_json::from_str(&wf).unwrap_or_default();
                        Ok(MediaRecord {
                            id: r.get(0)?,
                            project_id: r.get(1)?,
                            path: r.get(2)?,
                            audio_hash: r.get(3)?,
                            duration_secs: r.get(4)?,
                            src_lang: r.get(5)?,
                            video_codec: r.get(6)?,
                            audio_codec: r.get(7)?,
                            width: r.get(8)?,
                            height: r.get(9)?,
                            waveform_peaks: peaks,
                            created_at: r.get(11)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn get_media_by_project(&self, project_id: &str) -> CoreResult<Option<MediaRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, project_id, path, audio_hash, duration_secs, src_lang, video_codec, audio_codec, width, height, waveform_json, created_at
                     FROM media WHERE project_id = ?1 ORDER BY created_at DESC LIMIT 1",
                    params![project_id],
                    |r| {
                        let wf: String = r.get(10)?;
                        let peaks: Vec<f32> = serde_json::from_str(&wf).unwrap_or_default();
                        Ok(MediaRecord {
                            id: r.get(0)?,
                            project_id: r.get(1)?,
                            path: r.get(2)?,
                            audio_hash: r.get(3)?,
                            duration_secs: r.get(4)?,
                            src_lang: r.get(5)?,
                            video_codec: r.get(6)?,
                            audio_codec: r.get(7)?,
                            width: r.get(8)?,
                            height: r.get(9)?,
                            waveform_peaks: peaks,
                            created_at: r.get(11)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn find_media_by_path(&self, path: &str) -> CoreResult<Option<MediaRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, project_id, path, audio_hash, duration_secs, src_lang, video_codec, audio_codec, width, height, waveform_json, created_at
                     FROM media WHERE path = ?1 ORDER BY created_at DESC LIMIT 1",
                    params![path],
                    |r| {
                        let wf: String = r.get(10)?;
                        let peaks: Vec<f32> = serde_json::from_str(&wf).unwrap_or_default();
                        Ok(MediaRecord {
                            id: r.get(0)?,
                            project_id: r.get(1)?,
                            path: r.get(2)?,
                            audio_hash: r.get(3)?,
                            duration_secs: r.get(4)?,
                            src_lang: r.get(5)?,
                            video_codec: r.get(6)?,
                            audio_codec: r.get(7)?,
                            width: r.get(8)?,
                            height: r.get(9)?,
                            waveform_peaks: peaks,
                            created_at: r.get(11)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    // -------------------------------------------------------------------------
    // Jobs & Checkpoint Recovery
    // -------------------------------------------------------------------------

    pub fn upsert_job(&self, job: &JobSummary, request: &CreateJobRequest) -> CoreResult<()> {
        let request_json = serde_json::to_string(request)?;
        let stage_progress_json = serde_json::to_string(&job.stage_progress)?;
        let recovery_log_json = serde_json::to_string(&job.recovery_log)?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO jobs (
                    id, project_id, media_id, name, input_path, output_path, request_json,
                    status, current_stage, progress, stage_progress_json,
                    completed_chunks, total_chunks, segment_count, duration_secs,
                    realtime_factor, eta_seconds, cost_usd, priority, error,
                    recovery_log_json, created_at, updated_at
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11,
                    ?12, ?13, ?14, ?15,
                    ?16, ?17, ?18, ?19, ?20,
                    ?21, ?22, ?23
                 )
                 ON CONFLICT(id) DO UPDATE SET
                    output_path = excluded.output_path,
                    request_json = excluded.request_json,
                    status = excluded.status,
                    current_stage = excluded.current_stage,
                    progress = excluded.progress,
                    stage_progress_json = excluded.stage_progress_json,
                    completed_chunks = excluded.completed_chunks,
                    total_chunks = excluded.total_chunks,
                    segment_count = excluded.segment_count,
                    duration_secs = excluded.duration_secs,
                    realtime_factor = excluded.realtime_factor,
                    eta_seconds = excluded.eta_seconds,
                    cost_usd = excluded.cost_usd,
                    priority = excluded.priority,
                    error = excluded.error,
                    recovery_log_json = excluded.recovery_log_json,
                    updated_at = excluded.updated_at",
                params![
                    job.job_id,
                    job.project_id,
                    job.media_id,
                    job.name,
                    job.input_path,
                    job.output_path,
                    request_json,
                    job.status.as_str(),
                    job.current_stage.as_str(),
                    job.progress,
                    stage_progress_json,
                    job.completed_chunks as i64,
                    job.total_chunks as i64,
                    job.segment_count as i64,
                    job.duration_secs,
                    job.realtime_factor,
                    job.eta_seconds,
                    job.cost_usd,
                    job.priority as i32,
                    job.error,
                    recovery_log_json,
                    job.created_at,
                    job.updated_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_job_with_request(
        &self,
        job_id: &str,
    ) -> CoreResult<Option<(JobSummary, CreateJobRequest)>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, project_id, media_id, name, input_path, output_path, request_json,
                            status, current_stage, progress, stage_progress_json,
                            completed_chunks, total_chunks, segment_count, duration_secs,
                            realtime_factor, eta_seconds, cost_usd, priority, error,
                            recovery_log_json, created_at, updated_at
                     FROM jobs WHERE id = ?1",
                    params![job_id],
                    row_to_job_and_request,
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn get_job(&self, job_id: &str) -> CoreResult<Option<JobSummary>> {
        Ok(self.get_job_with_request(job_id)?.map(|(j, _)| j))
    }

    pub fn find_job_by_media(&self, media_id: &str) -> CoreResult<Option<JobSummary>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, project_id, media_id, name, input_path, output_path, request_json,
                            status, current_stage, progress, stage_progress_json,
                            completed_chunks, total_chunks, segment_count, duration_secs,
                            realtime_factor, eta_seconds, cost_usd, priority, error,
                            recovery_log_json, created_at, updated_at
                     FROM jobs WHERE media_id = ?1 ORDER BY updated_at DESC LIMIT 1",
                    params![media_id],
                    row_to_job_and_request,
                )
                .optional()?;
            Ok(row.map(|(j, _)| j))
        })
    }

    pub fn list_jobs(&self) -> CoreResult<Vec<JobSummary>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, media_id, name, input_path, output_path, request_json,
                        status, current_stage, progress, stage_progress_json,
                        completed_chunks, total_chunks, segment_count, duration_secs,
                        realtime_factor, eta_seconds, cost_usd, priority, error,
                        recovery_log_json, created_at, updated_at
                 FROM jobs ORDER BY priority DESC, updated_at DESC",
            )?;
            let rows = stmt.query_map([], row_to_job_and_request)?;
            let mut out = Vec::new();
            for item in rows {
                let (job, _) = item?;
                out.push(job);
            }
            Ok(out)
        })
    }

    pub fn list_finished_job_ids(&self) -> CoreResult<Vec<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM jobs WHERE status IN ('completed', 'failed', 'cancelled')",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row?);
            }
            Ok(ids)
        })
    }

    /// Delete a job and its `task_runs`, and cascade-delete orphaned `media` (plus chunks/segments/translations)
    /// and `project` rows if no other jobs reference them. Returns `Ok(false)` if the job does not exist.
    pub fn delete_job_cascade(&self, job_id: &str) -> CoreResult<bool> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let found: Option<(String, String)> = tx
                .query_row(
                    "SELECT project_id, media_id FROM jobs WHERE id = ?1",
                    params![job_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;

            let Some((project_id, media_id)) = found else {
                return Ok(false);
            };

            tx.execute("DELETE FROM task_runs WHERE job_id = ?1", params![job_id])?;
            tx.execute("DELETE FROM jobs WHERE id = ?1", params![job_id])?;

            let remaining_media_jobs: i64 = tx.query_row(
                "SELECT COUNT(*) FROM jobs WHERE media_id = ?1",
                params![media_id],
                |r| r.get(0),
            )?;
            if remaining_media_jobs == 0 {
                tx.execute("DELETE FROM media WHERE id = ?1", params![media_id])?;
            }

            let remaining_project_jobs: i64 = tx.query_row(
                "SELECT COUNT(*) FROM jobs WHERE project_id = ?1",
                params![project_id],
                |r| r.get(0),
            )?;
            if remaining_project_jobs == 0 {
                tx.execute(
                    "DELETE FROM glossary_terms WHERE project_id = ?1 AND auto_extracted = 1 AND confirmed = 0",
                    params![project_id],
                )?;
                tx.execute("DELETE FROM projects WHERE id = ?1", params![project_id])?;
            }

            tx.commit()?;
            Ok(true)
        })
    }

    /// Crash / power-loss recovery: detects any jobs or chunks left in `running` state
    /// from an unclean shutdown, resets in-flight chunks back to `pending` so checkpoint
    /// resumption can continue cleanly, and marks interrupted jobs as `paused`.
    pub fn recover_interrupted_jobs(&self) -> CoreResult<Vec<String>> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut stmt = tx.prepare(
                "SELECT id, media_id, recovery_log_json FROM jobs WHERE status = 'running'",
            )?;
            let rows: Vec<(String, String, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            drop(stmt);

            let mut recovered = Vec::new();
            for (job_id, media_id, log_json) in rows {
                tx.execute(
                    "UPDATE chunks SET status = 'pending', updated_at = ?1
                     WHERE media_id = ?2 AND status = 'running'",
                    params![now, media_id],
                )?;

                let mut logs: Vec<String> = serde_json::from_str(&log_json).unwrap_or_default();
                logs.push(format!(
                    "[{}] Recovered interrupted job after unexpected shutdown; unfinished chunks reset to pending.",
                    now
                ));
                let updated_logs = serde_json::to_string(&logs)?;

                tx.execute(
                    "UPDATE jobs SET status = 'paused', recovery_log_json = ?1, updated_at = ?2
                     WHERE id = ?3",
                    params![updated_logs, now, job_id],
                )?;
                recovered.push(job_id);
            }

            tx.commit()?;
            Ok(recovered)
        })
    }

    // -------------------------------------------------------------------------
    // Chunks
    // -------------------------------------------------------------------------

    pub fn upsert_chunks(&self, chunks: &[ChunkRecord]) -> CoreResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO chunks (id, media_id, idx, start_ms, end_ms, stage, status, audio_hash, priority, attempts, last_error, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                     ON CONFLICT(media_id, idx) DO UPDATE SET
                        stage = excluded.stage,
                        status = excluded.status,
                        audio_hash = COALESCE(excluded.audio_hash, chunks.audio_hash),
                        priority = excluded.priority,
                        attempts = excluded.attempts,
                        last_error = excluded.last_error,
                        updated_at = excluded.updated_at",
                )?;
                for c in chunks {
                    stmt.execute(params![
                        c.id,
                        c.media_id,
                        c.idx,
                        c.start_ms as i64,
                        c.end_ms as i64,
                        c.stage,
                        c.status,
                        c.audio_hash,
                        c.priority,
                        c.attempts,
                        c.last_error,
                        c.updated_at,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn list_chunks(&self, media_id: &str) -> CoreResult<Vec<ChunkRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, media_id, idx, start_ms, end_ms, stage, status, audio_hash, priority, attempts, last_error, updated_at
                 FROM chunks WHERE media_id = ?1 ORDER BY idx ASC",
            )?;
            let rows = stmt.query_map(params![media_id], |r| {
                Ok(ChunkRecord {
                    id: r.get(0)?,
                    media_id: r.get(1)?,
                    idx: r.get(2)?,
                    start_ms: r.get::<_, i64>(3)? as u64,
                    end_ms: r.get::<_, i64>(4)? as u64,
                    stage: r.get(5)?,
                    status: r.get(6)?,
                    audio_hash: r.get(7)?,
                    priority: r.get(8)?,
                    attempts: r.get(9)?,
                    last_error: r.get(10)?,
                    updated_at: r.get(11)?,
                })
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn update_chunk_status(
        &self,
        media_id: &str,
        chunk_idx: i32,
        stage: &str,
        status: &str,
        attempts: i32,
        last_error: Option<&str>,
    ) -> CoreResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE chunks SET stage = ?1, status = ?2, attempts = ?3, last_error = ?4, updated_at = ?5
                 WHERE media_id = ?6 AND idx = ?7",
                params![stage, status, attempts, last_error, now, media_id, chunk_idx],
            )?;
            Ok(())
        })
    }

    /// Reprioritize unfinished chunks around a live playback position (window ahead of playhead).
    pub fn reprioritize_chunks_around_playhead(
        &self,
        media_id: &str,
        position_ms: u64,
        window_ms: u64,
    ) -> CoreResult<usize> {
        let now = Utc::now().to_rfc3339();
        let window_end = position_ms.saturating_add(window_ms);
        self.with_conn(|conn| {
            let count = conn.execute(
                "UPDATE chunks
                 SET priority = CASE
                    WHEN end_ms >= ?1 AND start_ms <= ?2 THEN 1000 - ABS(start_ms - ?1) / 1000
                    ELSE 10
                 END,
                 updated_at = ?3
                 WHERE media_id = ?4 AND status != 'completed'",
                params![position_ms as i64, window_end as i64, now, media_id],
            )?;
            Ok(count)
        })
    }

    // -------------------------------------------------------------------------
    // Segments & Translations
    // -------------------------------------------------------------------------

    pub fn replace_chunk_segments(
        &self,
        media_id: &str,
        chunk_idx: i32,
        segments: &[SegmentRecord],
    ) -> CoreResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "DELETE FROM segments WHERE media_id = ?1 AND chunk_idx = ?2",
                params![media_id, chunk_idx],
            )?;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO segments (id, media_id, chunk_idx, idx, start_ms, end_ms, text, translated_text, target_lang, words_json, speaker, confidence, qa_flags_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                )?;
                for s in segments {
                    let words_json = serde_json::to_string(&s.words)?;
                    let qa_json = serde_json::to_string(&s.qa_flags)?;
                    stmt.execute(params![
                        s.id,
                        s.media_id,
                        s.chunk_idx,
                        s.idx,
                        s.start_ms as i64,
                        s.end_ms as i64,
                        s.text,
                        s.translated_text,
                        s.target_lang,
                        words_json,
                        s.speaker,
                        s.confidence,
                        qa_json,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn replace_all_segments(&self, media_id: &str, segments: &[SegmentRecord]) -> CoreResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM segments WHERE media_id = ?1", params![media_id])?;
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO segments (id, media_id, chunk_idx, idx, start_ms, end_ms, text, translated_text, target_lang, words_json, speaker, confidence, qa_flags_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                )?;
                for s in segments {
                    let words_json = serde_json::to_string(&s.words)?;
                    let qa_json = serde_json::to_string(&s.qa_flags)?;
                    stmt.execute(params![
                        s.id,
                        s.media_id,
                        s.chunk_idx,
                        s.idx,
                        s.start_ms as i64,
                        s.end_ms as i64,
                        s.text,
                        s.translated_text,
                        s.target_lang,
                        words_json,
                        s.speaker,
                        s.confidence,
                        qa_json,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn update_segment(&self, segment: &SegmentRecord) -> CoreResult<bool> {
        let words_json = serde_json::to_string(&segment.words)?;
        let qa_json = serde_json::to_string(&segment.qa_flags)?;
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE segments SET
                    start_ms = ?1,
                    end_ms = ?2,
                    text = ?3,
                    translated_text = ?4,
                    target_lang = ?5,
                    words_json = ?6,
                    speaker = ?7,
                    confidence = ?8,
                    qa_flags_json = ?9
                 WHERE id = ?10",
                params![
                    segment.start_ms as i64,
                    segment.end_ms as i64,
                    segment.text,
                    segment.translated_text,
                    segment.target_lang,
                    words_json,
                    segment.speaker,
                    segment.confidence,
                    qa_json,
                    segment.id,
                ],
            )?;
            Ok(changed > 0)
        })
    }

    pub fn list_segments(&self, media_id: &str) -> CoreResult<Vec<SegmentRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, media_id, chunk_idx, idx, start_ms, end_ms, text, translated_text, target_lang, words_json, speaker, confidence, qa_flags_json
                 FROM segments WHERE media_id = ?1 ORDER BY start_ms ASC, idx ASC",
            )?;
            let rows = stmt.query_map(params![media_id], |r| {
                let words_json: String = r.get(9)?;
                let qa_json: String = r.get(12)?;
                let words: Vec<WordTimingRecord> =
                    serde_json::from_str(&words_json).unwrap_or_default();
                let qa_flags: Vec<String> = serde_json::from_str(&qa_json).unwrap_or_default();
                Ok(SegmentRecord {
                    id: r.get(0)?,
                    media_id: r.get(1)?,
                    chunk_idx: r.get(2)?,
                    idx: r.get(3)?,
                    start_ms: r.get::<_, i64>(4)? as u64,
                    end_ms: r.get::<_, i64>(5)? as u64,
                    text: r.get(6)?,
                    translated_text: r.get(7)?,
                    target_lang: r.get(8)?,
                    words,
                    speaker: r.get(10)?,
                    confidence: r.get(11)?,
                    qa_flags,
                })
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn upsert_translation(&self, tr: &TranslationRecord) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO translations (id, segment_id, lang, text, provider, cache_key, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(segment_id, lang) DO UPDATE SET
                    text = excluded.text,
                    provider = excluded.provider,
                    cache_key = excluded.cache_key,
                    created_at = excluded.created_at",
                params![
                    tr.id,
                    tr.segment_id,
                    tr.lang,
                    tr.text,
                    tr.provider,
                    tr.cache_key,
                    tr.created_at,
                ],
            )?;
            Ok(())
        })
    }

    // -------------------------------------------------------------------------
    // Glossary
    // -------------------------------------------------------------------------

    pub fn upsert_glossary_term(&self, term: &GlossaryTermRecord) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO glossary_terms (id, project_id, source_term, target_term, domain, notes, auto_extracted, confirmed, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                    source_term = excluded.source_term,
                    target_term = excluded.target_term,
                    domain = excluded.domain,
                    notes = excluded.notes,
                    auto_extracted = excluded.auto_extracted,
                    confirmed = excluded.confirmed",
                params![
                    term.id,
                    term.project_id,
                    term.source_term,
                    term.target_term,
                    term.domain,
                    term.notes,
                    if term.auto_extracted { 1 } else { 0 },
                    if term.confirmed { 1 } else { 0 },
                    term.created_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_glossary_terms(
        &self,
        project_id: Option<&str>,
    ) -> CoreResult<Vec<GlossaryTermRecord>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            if let Some(pid) = project_id {
                let mut stmt = conn.prepare(
                    "SELECT id, project_id, source_term, target_term, domain, notes, auto_extracted, confirmed, created_at
                     FROM glossary_terms WHERE project_id IS NULL OR project_id = ?1
                     ORDER BY confirmed DESC, created_at DESC",
                )?;
                let rows = stmt.query_map(params![pid], row_to_glossary)?;
                for item in rows {
                    out.push(item?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT id, project_id, source_term, target_term, domain, notes, auto_extracted, confirmed, created_at
                     FROM glossary_terms ORDER BY confirmed DESC, created_at DESC",
                )?;
                let rows = stmt.query_map([], row_to_glossary)?;
                for item in rows {
                    out.push(item?);
                }
            }
            Ok(out)
        })
    }

    pub fn delete_glossary_term(&self, id: &str) -> CoreResult<bool> {
        self.with_conn(|conn| {
            let affected =
                conn.execute("DELETE FROM glossary_terms WHERE id = ?1", params![id])?;
            Ok(affected > 0)
        })
    }

    // -------------------------------------------------------------------------
    // Task Runs
    // -------------------------------------------------------------------------

    pub fn insert_task_run(&self, run: &TaskRunRecord) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO task_runs (id, job_id, chunk_id, stage, provider, status, attempts, error, tokens, cost_usd, duration_ms, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    run.id,
                    run.job_id,
                    run.chunk_id,
                    run.stage,
                    run.provider,
                    run.status,
                    run.attempts,
                    run.error,
                    run.tokens as i64,
                    run.cost_usd,
                    run.duration_ms as i64,
                    run.created_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_recent_task_runs(&self, limit: usize) -> CoreResult<Vec<TaskRunRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, job_id, chunk_id, stage, provider, status, attempts, error, tokens, cost_usd, duration_ms, created_at
                 FROM task_runs ORDER BY created_at DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit as i64], |r| {
                Ok(TaskRunRecord {
                    id: r.get(0)?,
                    job_id: r.get(1)?,
                    chunk_id: r.get(2)?,
                    stage: r.get(3)?,
                    provider: r.get(4)?,
                    status: r.get(5)?,
                    attempts: r.get(6)?,
                    error: r.get(7)?,
                    tokens: r.get::<_, i64>(8)? as u64,
                    cost_usd: r.get(9)?,
                    duration_ms: r.get::<_, i64>(10)? as u64,
                    created_at: r.get(11)?,
                })
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    // -------------------------------------------------------------------------
    // Providers
    // -------------------------------------------------------------------------

    pub fn upsert_provider(&self, provider: &ProviderRecord) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO providers (id, name, kind, base_url, model, enabled, priority, rpm_limit, tpm_limit, max_concurrency, monthly_cost_usd, last_latency_ms, status, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    kind = excluded.kind,
                    base_url = excluded.base_url,
                    model = excluded.model,
                    enabled = excluded.enabled,
                    priority = excluded.priority,
                    rpm_limit = excluded.rpm_limit,
                    tpm_limit = excluded.tpm_limit,
                    max_concurrency = excluded.max_concurrency,
                    monthly_cost_usd = excluded.monthly_cost_usd,
                    last_latency_ms = excluded.last_latency_ms,
                    status = excluded.status,
                    updated_at = excluded.updated_at",
                params![
                    provider.id,
                    provider.name,
                    provider.kind,
                    provider.base_url,
                    provider.model,
                    if provider.enabled { 1 } else { 0 },
                    provider.priority,
                    provider.rpm_limit,
                    provider.tpm_limit,
                    provider.max_concurrency,
                    provider.monthly_cost_usd,
                    provider.last_latency_ms.map(|v| v as i64),
                    provider.status,
                    provider.updated_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_providers(&self) -> CoreResult<Vec<ProviderRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, kind, base_url, model, enabled, priority, rpm_limit, tpm_limit, max_concurrency, monthly_cost_usd, last_latency_ms, status, updated_at
                 FROM providers ORDER BY priority ASC, name ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(ProviderRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    base_url: r.get(3)?,
                    model: r.get(4)?,
                    enabled: r.get::<_, i32>(5)? != 0,
                    priority: r.get(6)?,
                    rpm_limit: r.get(7)?,
                    tpm_limit: r.get(8)?,
                    max_concurrency: r.get(9)?,
                    monthly_cost_usd: r.get(10)?,
                    last_latency_ms: r.get::<_, Option<i64>>(11)?.map(|v| v as u64),
                    status: r.get(12)?,
                    updated_at: r.get(13)?,
                })
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    // -------------------------------------------------------------------------
    // Settings & Stats
    // -------------------------------------------------------------------------

    pub fn get_settings(&self) -> CoreResult<AppSettings> {
        self.with_conn(|conn| {
            let val: Option<String> = conn
                .query_row(
                    "SELECT value_json FROM settings WHERE key = 'app_settings'",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            match val {
                Some(json) => Ok(serde_json::from_str(&json).unwrap_or_default()),
                None => Ok(AppSettings::default()),
            }
        })
    }

    pub fn save_settings(&self, settings: &AppSettings) -> CoreResult<()> {
        let json = serde_json::to_string(settings)?;
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value_json, updated_at)
                 VALUES ('app_settings', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                    value_json = excluded.value_json,
                    updated_at = excluded.updated_at",
                params![json, now],
            )?;
            Ok(())
        })
    }

    pub fn get_dashboard_stats(&self) -> CoreResult<DashboardStats> {
        self.with_conn(|conn| {
            let total_projects: i64 =
                conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?;
            let total_processed_seconds: f64 = conn.query_row(
                "SELECT COALESCE(SUM(duration_secs), 0.0) FROM jobs WHERE status = 'completed'",
                [],
                |r| r.get(0),
            )?;
            let avg_rt: f64 = conn.query_row(
                "SELECT COALESCE(AVG(realtime_factor), 0.0) FROM jobs WHERE realtime_factor > 0.0",
                [],
                |r| r.get(0),
            )?;
            let monthly_api_cost_usd: f64 = conn.query_row(
                "SELECT COALESCE(SUM(cost_usd), 0.0) FROM task_runs",
                [],
                |r| r.get(0),
            )?;
            let active_jobs: i64 = conn.query_row(
                "SELECT COUNT(*) FROM jobs WHERE status IN ('queued', 'running')",
                [],
                |r| r.get(0),
            )?;
            let cache_saved_usd: f64 = conn.query_row(
                "SELECT COALESCE(SUM(estimated_cost_usd * hit_count), 0.0) FROM content_cache",
                [],
                |r| r.get(0),
            )?;
            let total_hits: i64 = conn.query_row(
                "SELECT COALESCE(SUM(hit_count), 0) FROM content_cache",
                [],
                |r| r.get(0),
            )?;
            let total_entries: i64 =
                conn.query_row("SELECT COUNT(*) FROM content_cache", [], |r| r.get(0))?;
            let denom = total_hits + total_entries;
            let cache_hit_rate = if denom > 0 {
                total_hits as f64 / denom as f64
            } else {
                0.0
            };
            Ok(DashboardStats {
                total_projects: total_projects as u64,
                total_processed_seconds,
                average_realtime_factor: avg_rt as f32,
                monthly_api_cost_usd,
                cache_saved_usd,
                cache_hit_rate,
                active_jobs: active_jobs as usize,
            })
        })
    }
}

/// Atomically writes text content to `target` via temp file + rename.
/// If `backup_existing` is true and `target` already exists, creates a `.bak` backup first.
pub fn atomic_write_string<P: AsRef<Path>>(
    target: P,
    content: &str,
    backup_existing: bool,
) -> CoreResult<Option<String>> {
    let target = target.as_ref();
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let mut backup_path = None;
    if backup_existing && target.exists() {
        let bak = PathBuf::from(format!("{}.bak", target.display()));
        std::fs::copy(target, &bak)?;
        backup_path = Some(bak.to_string_lossy().to_string());
    }

    let tmp_name = format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("subforge"),
        uuid::Uuid::new_v4()
    );
    let tmp_path = target.with_file_name(tmp_name);
    std::fs::write(&tmp_path, content.as_bytes())?;

    // On Windows, `rename` fails if destination exists; remove destination right before rename
    // (or use replace strategy). Since we already backed up, replace cleanly.
    if target.exists() {
        let _ = std::fs::remove_file(target);
    }
    std::fs::rename(&tmp_path, target)?;
    Ok(backup_path)
}

fn row_to_glossary(r: &rusqlite::Row<'_>) -> rusqlite::Result<GlossaryTermRecord> {
    Ok(GlossaryTermRecord {
        id: r.get(0)?,
        project_id: r.get(1)?,
        source_term: r.get(2)?,
        target_term: r.get(3)?,
        domain: r.get(4)?,
        notes: r.get(5)?,
        auto_extracted: r.get::<_, i32>(6)? != 0,
        confirmed: r.get::<_, i32>(7)? != 0,
        created_at: r.get(8)?,
    })
}

fn row_to_job_and_request(
    r: &rusqlite::Row<'_>,
) -> rusqlite::Result<(JobSummary, CreateJobRequest)> {
    let req_json: String = r.get(6)?;
    let req: CreateJobRequest = serde_json::from_str(&req_json).unwrap_or_default();
    let stage_json: String = r.get(10)?;
    let stage_progress: HashMap<String, f32> =
        serde_json::from_str(&stage_json).unwrap_or_default();
    let recovery_json: String = r.get(20)?;
    let recovery_log: Vec<String> = serde_json::from_str(&recovery_json).unwrap_or_default();
    let priority_num: i32 = r.get(18)?;
    let priority = match priority_num {
        3 => TaskPriority::LiveWatch,
        1 => TaskPriority::Batch,
        _ => TaskPriority::Foreground,
    };

    let job = JobSummary {
        job_id: r.get(0)?,
        project_id: r.get(1)?,
        media_id: r.get(2)?,
        name: r.get(3)?,
        input_path: r.get(4)?,
        output_path: r.get(5)?,
        source_lang: req.source_lang.clone(),
        target_lang: req.target_lang.clone(),
        asr_engine: req.asr_engine.clone(),
        translator: req.translator.clone(),
        translation_mode: req.translation_mode.clone(),
        output_format: req.output_format.clone(),
        bilingual: req.bilingual,
        status: JobStatus::from_str_lossy(&r.get::<_, String>(7)?),
        current_stage: JobStage::from_str_lossy(&r.get::<_, String>(8)?),
        progress: r.get(9)?,
        stage_progress,
        completed_chunks: r.get::<_, i64>(11)? as usize,
        total_chunks: r.get::<_, i64>(12)? as usize,
        segment_count: r.get::<_, i64>(13)? as usize,
        duration_secs: r.get(14)?,
        realtime_factor: r.get(15)?,
        eta_seconds: r.get(16)?,
        cost_usd: r.get(17)?,
        priority,
        error: r.get(19)?,
        recovery_log,
        created_at: r.get(21)?,
        updated_at: r.get(22)?,
    };
    Ok((job, req))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wal_mode_and_crash_recovery_work() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("subforge.db");
        let storage = Storage::open(&db).unwrap();

        let now = Utc::now().to_rfc3339();
        let project = ProjectRecord {
            id: "proj-1".into(),
            name: "Demo".into(),
            source_lang: Some("en".into()),
            target_lang: "zh".into(),
            style_preset: "movie_colloquial".into(),
            status: "active".into(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        storage.upsert_project(&project).unwrap();

        let media = MediaRecord {
            id: "media-1".into(),
            project_id: "proj-1".into(),
            path: "demo.mp4".into(),
            audio_hash: Some("abc123".into()),
            duration_secs: 60.0,
            src_lang: Some("en".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            width: Some(1920),
            height: Some(1080),
            waveform_peaks: vec![0.1, 0.5, 0.9],
            created_at: now.clone(),
        };
        storage.upsert_media(&media).unwrap();

        let req = CreateJobRequest {
            input_path: "demo.mp4".into(),
            ..Default::default()
        };
        let job = JobSummary {
            job_id: "job-1".into(),
            project_id: "proj-1".into(),
            media_id: "media-1".into(),
            name: "Demo".into(),
            input_path: "demo.mp4".into(),
            output_path: None,
            source_lang: Some("en".into()),
            target_lang: "zh".into(),
            asr_engine: "demo".into(),
            translator: "demo".into(),
            translation_mode: "standard".into(),
            output_format: "srt".into(),
            bilingual: true,
            status: JobStatus::Running,
            current_stage: JobStage::Asr,
            progress: 0.5,
            stage_progress: HashMap::new(),
            completed_chunks: 1,
            total_chunks: 2,
            segment_count: 3,
            duration_secs: 60.0,
            realtime_factor: 10.0,
            eta_seconds: Some(3.0),
            cost_usd: 0.0,
            priority: TaskPriority::Foreground,
            error: None,
            recovery_log: vec![],
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        storage.upsert_job(&job, &req).unwrap();

        storage
            .upsert_chunks(&[
                ChunkRecord {
                    id: "c0".into(),
                    media_id: "media-1".into(),
                    idx: 0,
                    start_ms: 0,
                    end_ms: 30_000,
                    stage: "translate".into(),
                    status: "completed".into(),
                    audio_hash: Some("h0".into()),
                    priority: 2,
                    attempts: 1,
                    last_error: None,
                    updated_at: now.clone(),
                },
                ChunkRecord {
                    id: "c1".into(),
                    media_id: "media-1".into(),
                    idx: 1,
                    start_ms: 30_000,
                    end_ms: 60_000,
                    stage: "asr".into(),
                    status: "running".into(),
                    audio_hash: Some("h1".into()),
                    priority: 2,
                    attempts: 1,
                    last_error: None,
                    updated_at: now,
                },
            ])
            .unwrap();

        // Simulate restart & crash recovery
        let recovered = storage.recover_interrupted_jobs().unwrap();
        assert_eq!(recovered, vec!["job-1".to_string()]);

        let after_job = storage.get_job("job-1").unwrap().unwrap();
        assert_eq!(after_job.status, JobStatus::Paused);
        assert!(!after_job.recovery_log.is_empty());

        let chunks = storage.list_chunks("media-1").unwrap();
        assert_eq!(chunks[0].status, "completed");
        assert_eq!(chunks[1].status, "pending");
    }

    #[test]
    fn atomic_write_creates_backup() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("movie.zh.srt");
        atomic_write_string(&file, "v1", true).unwrap();
        let bak = atomic_write_string(&file, "v2", true).unwrap();
        assert!(bak.is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "v2");
        assert_eq!(std::fs::read_to_string(bak.unwrap()).unwrap(), "v1");
    }
}
