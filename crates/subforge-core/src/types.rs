use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Priority levels for DAG task scheduling: LiveWatch > Foreground > Batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriority {
    Batch = 1,
    Foreground = 2,
    LiveWatch = 3,
}

impl Default for TaskPriority {
    fn default() -> Self {
        Self::Foreground
    }
}

/// Stages of the streaming subtitle pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStage {
    Probe,
    Extract,
    Vad,
    Asr,
    Align,
    Translate,
    Layout,
    Qa,
    Export,
}

impl JobStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Probe => "probe",
            Self::Extract => "extract",
            Self::Vad => "vad",
            Self::Asr => "asr",
            Self::Align => "align",
            Self::Translate => "translate",
            Self::Layout => "layout",
            Self::Qa => "qa",
            Self::Export => "export",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "probe" => Self::Probe,
            "extract" => Self::Extract,
            "vad" => Self::Vad,
            "asr" => Self::Asr,
            "align" => Self::Align,
            "translate" => Self::Translate,
            "layout" => Self::Layout,
            "qa" => Self::Qa,
            "export" => Self::Export,
            _ => Self::Probe,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    Pending,
    Running,
    Completed,
    Paused,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "paused" => Self::Paused,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Queued,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub source_lang: Option<String>,
    pub target_lang: String,
    pub style_preset: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaRecord {
    pub id: String,
    pub project_id: String,
    pub path: String,
    pub audio_hash: Option<String>,
    pub duration_secs: f64,
    pub src_lang: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub waveform_peaks: Vec<f32>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRecord {
    pub id: String,
    pub media_id: String,
    pub idx: i32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub stage: String,
    pub status: String,
    pub audio_hash: Option<String>,
    pub priority: i32,
    pub attempts: i32,
    pub last_error: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WordTimingRecord {
    pub word: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub probability: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentRecord {
    pub id: String,
    pub media_id: String,
    pub chunk_idx: i32,
    pub idx: i32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub translated_text: Option<String>,
    pub target_lang: Option<String>,
    pub words: Vec<WordTimingRecord>,
    pub speaker: Option<String>,
    pub confidence: f32,
    pub qa_flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslationRecord {
    pub id: String,
    pub segment_id: String,
    pub lang: String,
    pub text: String,
    pub provider: String,
    pub cache_key: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlossaryTermRecord {
    pub id: String,
    pub project_id: Option<String>,
    pub source_term: String,
    pub target_term: String,
    pub domain: Option<String>,
    pub notes: Option<String>,
    pub auto_extracted: bool,
    pub confirmed: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRunRecord {
    pub id: String,
    pub job_id: String,
    pub chunk_id: Option<String>,
    pub stage: String,
    pub provider: String,
    pub status: String,
    pub attempts: i32,
    pub error: Option<String>,
    pub tokens: u64,
    pub cost_usd: f64,
    pub duration_ms: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderRecord {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub model: String,
    pub enabled: bool,
    pub priority: i32,
    pub rpm_limit: u32,
    pub tpm_limit: u32,
    pub max_concurrency: u32,
    pub monthly_cost_usd: f64,
    pub last_latency_ms: Option<u64>,
    pub status: String,
    pub updated_at: String,
}

/// Request options for creating and running a transcription/translation job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateJobRequest {
    pub input_path: String,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub source_lang: Option<String>,
    #[serde(default = "default_target_lang")]
    pub target_lang: String,
    #[serde(default = "default_asr_engine")]
    pub asr_engine: String,
    #[serde(default)]
    pub asr_model: Option<String>,
    #[serde(default = "default_translator")]
    pub translator: String,
    #[serde(default)]
    pub translator_model: Option<String>,
    #[serde(default = "default_translation_mode")]
    pub translation_mode: String,
    #[serde(default = "default_style_preset")]
    pub style_preset: String,
    #[serde(default = "default_format")]
    pub output_format: String,
    #[serde(default = "default_bilingual")]
    pub bilingual: bool,
    #[serde(default = "default_bilingual_mode")]
    pub bilingual_mode: String,
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default)]
    pub priority: TaskPriority,
    #[serde(default)]
    pub use_embedded_subtitles: bool,
    #[serde(default)]
    pub skip_translation: bool,
    #[serde(default)]
    pub soft_mux: bool,
    #[serde(default)]
    pub hard_burn: bool,
    #[serde(default)]
    pub playhead_ms: Option<u64>,
}

fn default_target_lang() -> String {
    "zh".to_string()
}
fn default_asr_engine() -> String {
    "demo".to_string()
}
fn default_translator() -> String {
    "demo".to_string()
}
fn default_translation_mode() -> String {
    "standard".to_string()
}
fn default_style_preset() -> String {
    "movie_colloquial".to_string()
}
fn default_format() -> String {
    "srt".to_string()
}
fn default_bilingual() -> bool {
    true
}
fn default_bilingual_mode() -> String {
    "bilingual_top_target".to_string()
}

impl Default for CreateJobRequest {
    fn default() -> Self {
        Self {
            input_path: String::new(),
            project_name: None,
            source_lang: None,
            target_lang: default_target_lang(),
            asr_engine: default_asr_engine(),
            asr_model: None,
            translator: default_translator(),
            translator_model: None,
            translation_mode: default_translation_mode(),
            style_preset: default_style_preset(),
            output_format: default_format(),
            bilingual: default_bilingual(),
            bilingual_mode: default_bilingual_mode(),
            output_path: None,
            priority: TaskPriority::Foreground,
            use_embedded_subtitles: false,
            skip_translation: false,
            soft_mux: false,
            hard_burn: false,
            playhead_ms: None,
        }
    }
}

/// Summary of an active or historical pipeline job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSummary {
    pub job_id: String,
    pub project_id: String,
    pub media_id: String,
    pub name: String,
    pub input_path: String,
    pub output_path: Option<String>,
    pub source_lang: Option<String>,
    pub target_lang: String,
    pub asr_engine: String,
    pub translator: String,
    pub translation_mode: String,
    pub output_format: String,
    pub bilingual: bool,
    pub status: JobStatus,
    pub current_stage: JobStage,
    pub progress: f32,
    pub stage_progress: HashMap<String, f32>,
    pub completed_chunks: usize,
    pub total_chunks: usize,
    pub segment_count: usize,
    pub duration_secs: f64,
    pub realtime_factor: f32,
    pub eta_seconds: Option<f64>,
    pub cost_usd: f64,
    pub priority: TaskPriority,
    pub error: Option<String>,
    pub recovery_log: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportRequest {
    pub format: String,
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default = "default_bilingual")]
    pub bilingual: bool,
    #[serde(default = "default_bilingual_mode")]
    pub bilingual_mode: String,
    #[serde(default)]
    pub soft_mux: bool,
    #[serde(default)]
    pub hard_burn: bool,
    #[serde(default)]
    pub hardware_encoder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportResult {
    pub subtitle_path: String,
    pub muxed_video_path: Option<String>,
    pub format: String,
    pub segment_count: usize,
    pub backup_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheStats {
    pub total_entries: u64,
    pub total_hits: u64,
    pub total_misses: u64,
    pub hit_rate: f64,
    pub estimated_cost_saved_usd: f64,
    pub total_size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayheadUpdateRequest {
    #[serde(default)]
    pub media_id: Option<String>,
    #[serde(default)]
    pub media_path: Option<String>,
    pub position_ms: u64,
    #[serde(default)]
    pub target_lang: Option<String>,
    #[serde(default)]
    pub auto_start: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayheadUpdateResponse {
    pub job_id: Option<String>,
    pub media_id: Option<String>,
    pub prioritized_chunks: usize,
    pub subtitle_path: Option<String>,
    pub ready_segments: usize,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: String,
    pub ui_language: String,
    pub default_target_lang: String,
    pub default_asr_engine: String,
    pub default_asr_model: String,
    pub default_translator: String,
    pub default_translation_mode: String,
    pub default_style_preset: String,
    pub default_output_format: String,
    pub default_bilingual: bool,
    pub auto_export_sidecar: bool,
    pub backup_existing_subtitles: bool,
    pub local_server_port: u16,
    pub max_vram_mb: u64,
    pub max_api_concurrency: usize,
    pub budget_limit_usd: Option<f64>,
    pub proxy_url: Option<String>,
    pub model_mirror: String,
    pub watch_buffer_seconds: u64,
    #[serde(default = "default_extra_model_dirs")]
    pub extra_model_dirs: Vec<String>,
    #[serde(default)]
    pub whisper_cli_path: Option<String>,
    #[serde(default = "default_ollama_base_url")]
    pub ollama_base_url: String,
}

pub fn default_extra_model_dirs() -> Vec<String> {
    let default_dir = std::path::Path::new(r"D:\ai\models");
    if default_dir.is_dir() {
        vec![default_dir.to_string_lossy().to_string()]
    } else {
        Vec::new()
    }
}

pub fn default_ollama_base_url() -> String {
    "http://127.0.0.1:11434".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            ui_language: "zh-CN".to_string(),
            default_target_lang: "zh".to_string(),
            default_asr_engine: "demo".to_string(),
            default_asr_model: "whisper-large-v3-turbo".to_string(),
            default_translator: "demo".to_string(),
            default_translation_mode: "standard".to_string(),
            default_style_preset: "movie_colloquial".to_string(),
            default_output_format: "srt".to_string(),
            default_bilingual: true,
            auto_export_sidecar: true,
            backup_existing_subtitles: true,
            local_server_port: 47823,
            max_vram_mb: 6144,
            max_api_concurrency: 6,
            budget_limit_usd: Some(10.0),
            proxy_url: None,
            model_mirror: "hf-mirror".to_string(),
            watch_buffer_seconds: 150,
            extra_model_dirs: default_extra_model_dirs(),
            whisper_cli_path: None,
            ollama_base_url: default_ollama_base_url(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardStats {
    pub total_projects: u64,
    pub total_processed_seconds: f64,
    pub average_realtime_factor: f32,
    pub monthly_api_cost_usd: f64,
    pub cache_saved_usd: f64,
    pub cache_hit_rate: f64,
    pub active_jobs: usize,
}
