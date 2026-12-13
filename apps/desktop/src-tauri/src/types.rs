//! Serde DTOs matching `apps/desktop/src/types/subforge.ts` 1:1 with camelCase JSON serialization.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatusDto {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StageKeyDto {
    Extract,
    Asr,
    Translate,
    LayoutQa,
    Export,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StageStatusDto {
    Pending,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TranslationModeDto {
    Fast,
    Standard,
    Polish,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFormatDto {
    Srt,
    Ass,
    Vtt,
    Lrc,
    Txt,
    MkvSoft,
    Mp4Hard,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HardwareBackendDto {
    Cuda,
    Vulkan,
    Metal,
    Cpu,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfileDto {
    pub gpu_name: String,
    pub vram_total_gb: f64,
    pub vram_used_gb: f64,
    pub gpu_utilization_pct: f64,
    pub cuda_version: Option<String>,
    pub backend: HardwareBackendDto,
    pub cpu_model: String,
    pub cpu_cores: usize,
    pub ram_total_gb: f64,
    pub recommended_asr_model: String,
    pub recommended_cjk_asr_model: String,
    pub recommended_cloud_translator: String,
    pub recommended_local_translator: String,
    pub estimated_minutes_per_hour_video: f64,
    pub estimated_speed_multiplier: f64,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageProgressDto {
    pub key: StageKeyDto,
    pub label: String,
    pub progress: f64,
    pub status: StageStatusDto,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryKindDto {
    Vad,
    Hallucination,
    RateLimit,
    Failover,
    Oom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryLogEntryDto {
    pub id: String,
    pub timestamp: String,
    pub kind: RecoveryKindDto,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummaryDto {
    pub id: String,
    pub name: String,
    pub media_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
    pub duration_sec: f64,
    pub source_lang: String,
    pub target_lang: String,
    pub bilingual: bool,
    pub asr_engine: String,
    pub translator_engine: String,
    pub translation_mode: TranslationModeDto,
    pub output_format: SubtitleFormatDto,
    pub status: JobStatusDto,
    pub progress: f64,
    pub stages: [f64; 5],
    pub speed_multiplier: f64,
    pub eta_sec: Option<f64>,
    pub cost_rmb: f64,
    pub estimated_cost_rmb: f64,
    pub cache_hit_pct: f64,
    pub segment_count: usize,
    pub completed_segments: usize,
    pub thumbnail_gradient: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    pub updated_at_label: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateJobRequestDto {
    pub media_paths: Vec<String>,
    pub url: Option<String>,
    pub source_lang: String,
    pub target_lang: String,
    pub bilingual: bool,
    pub asr_engine: String,
    #[serde(default)]
    pub asr_model: Option<String>,
    pub translator_engine: String,
    #[serde(default)]
    pub translator_provider: Option<String>,
    #[serde(default)]
    pub translator_model: Option<String>,
    pub translation_mode: TranslationModeDto,
    pub output_format: SubtitleFormatDto,
    pub style_preset: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateJobResponseDto {
    pub job_ids: Vec<String>,
    pub projects: Vec<ProjectSummaryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteJobResponseDto {
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearJobsResponseDto {
    pub deleted_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobTelemetryDto {
    pub gpu_utilization_pct: f64,
    pub vram_used_gb: f64,
    pub vram_total_gb: f64,
    pub api_concurrency: usize,
    pub api_max_concurrency: usize,
    pub cost_rmb: f64,
    pub estimated_cost_rmb: f64,
    pub cache_hit_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePreviewItemDto {
    pub id: String,
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub source_text: String,
    pub target_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobDetailDto {
    pub project: ProjectSummaryDto,
    pub stages: Vec<StageProgressDto>,
    pub telemetry: JobTelemetryDto,
    pub live_preview: Vec<LivePreviewItemDto>,
    pub recovery_logs: Vec<RecoveryLogEntryDto>,
    pub summary_line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QaIssueCodeDto {
    LowConfidence,
    CpsHigh,
    Overlap,
    LineTooLong,
    Untranslated,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QaSeverityDto {
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaFlagDto {
    pub code: QaIssueCodeDto,
    pub label: String,
    pub severity: QaSeverityDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleSegmentDto {
    pub id: String,
    pub project_id: String,
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub source_text: String,
    pub target_text: String,
    pub speaker: Option<String>,
    pub confidence: f64,
    pub cps: f64,
    pub qa_flags: Vec<QaFlagDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSegmentsResponseDto {
    pub project_id: String,
    pub duration_sec: f64,
    pub waveform_peaks: Vec<f32>,
    pub segments: Vec<SubtitleSegmentDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSegmentRequestDto {
    pub project_id: String,
    pub segment_id: String,
    pub start_sec: Option<f64>,
    pub end_sec: Option<f64>,
    pub source_text: Option<String>,
    pub target_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetranslateSegmentRequestDto {
    pub project_id: String,
    pub segment_id: String,
    pub mode: Option<TranslationModeDto>,
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitSegmentRequestDto {
    pub project_id: String,
    pub segment_id: String,
    pub split_at_sec: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeSegmentsRequestDto {
    pub project_id: String,
    pub segment_ids: [String; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSubtitlesRequestDto {
    pub project_id: String,
    pub format: SubtitleFormatDto,
    pub bilingual: bool,
    pub output_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSubtitlesResponseDto {
    pub output_path: String,
    pub format: SubtitleFormatDto,
    pub segment_count: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelCategoryDto {
    Asr,
    Translation,
    Vad,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelStatusDto {
    Active,
    Installed,
    Downloading,
    Available,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTagDto {
    pub label: String,
    pub tone: String, // "ok" | "ac" | "mu" | "wa"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelDto {
    pub id: String,
    pub name: String,
    pub category: ModelCategoryDto,
    pub category_label: String,
    pub description: String,
    pub size_label: String,
    pub speed_label: String,
    pub languages_label: String,
    pub tags: Vec<ModelTagDto>,
    pub status: ModelStatusDto,
    pub download_progress: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>, // "catalog" | "local_scan" | "ollama"
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStatusDto {
    Healthy,
    RateLimited,
    Unconfigured,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudProviderDto {
    pub id: String,
    pub name: String,
    pub model: String,
    pub kind: String, // "translation" | "asr"
    pub brand_color: String,
    pub status: ProviderStatusDto,
    pub status_label: String,
    pub latency_ms: Option<u64>,
    pub monthly_spend_rmb: f64,
    pub failover_priority: Option<usize>,
    pub enabled: bool,
    pub has_api_key: bool,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProviderRequestDto {
    pub id: String,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestProviderResponseDto {
    pub id: String,
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub status: ProviderStatusDto,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryTermDto {
    pub id: String,
    pub source: String,
    pub target: String,
    pub scope: String,
    pub scope_label: String,
    pub origin: String, // "manual" | "ai"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub do_not_translate: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlossarySuggestionDto {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub source: String,
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListGlossaryResponseDto {
    pub terms: Vec<GlossaryTermDto>,
    pub suggestions: Vec<GlossarySuggestionDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertGlossaryTermRequestDto {
    pub id: Option<String>,
    pub source: String,
    pub target: String,
    pub scope: String,
    pub origin: Option<String>,
    pub do_not_translate: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsDto {
    pub ui_language: String,
    pub theme: String,
    pub default_output_dir: String,
    pub subtitle_naming_template: String,
    pub streaming_pipeline: bool,
    pub auto_hallucination_fix: bool,
    pub auto_vram_fallback: bool,
    pub per_job_cost_limit_rmb: f64,
    pub mpv_plugin_enabled: bool,
    pub mpv_server_endpoint: String,
    pub pot_player_plugin_installed: bool,
    pub watch_folder_enabled: bool,
    pub watch_folder_path: String,
    pub local_first_mode: bool,
    pub send_anonymous_crash_reports: bool,
    pub preferred_mirror: String,
    pub onboarding_completed: bool,
    pub user_mode: String,
    pub extra_model_dirs: Vec<String>,
    pub whisper_cli_path: String,
    pub ollama_base_url: String,
}

impl Default for AppSettingsDto {
    fn default() -> Self {
        Self {
            ui_language: "zh-CN".to_string(),
            theme: "dark".to_string(),
            default_output_dir: String::new(),
            subtitle_naming_template: "{video}.{lang}.{ext}".to_string(),
            streaming_pipeline: true,
            auto_hallucination_fix: true,
            auto_vram_fallback: true,
            per_job_cost_limit_rmb: 10.0,
            mpv_plugin_enabled: true,
            mpv_server_endpoint: "http://127.0.0.1:47823".to_string(),
            pot_player_plugin_installed: false,
            watch_folder_enabled: false,
            watch_folder_path: String::new(),
            local_first_mode: true,
            send_anonymous_crash_reports: false,
            preferred_mirror: "hf-mirror".to_string(),
            onboarding_completed: false,
            user_mode: "local_first".to_string(),
            extra_model_dirs: Vec::new(),
            whisper_cli_path: String::new(),
            ollama_base_url: "http://127.0.0.1:11434".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperCliCheckDto {
    pub path: String,
    pub exists: bool,
    pub is_console_cli: bool,
    pub valid: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickPathResponseDto {
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickMediaFilesResponseDto {
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenInPlayerResponseDto {
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDiagnosticsResponseDto {
    pub archive_path: String,
    pub size_kb: u64,
    pub message: String,
}

/// Tagged `engine:event` payload matching `EngineEvent` in `apps/desktop/src/types/subforge.ts`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FrontendEngineEvent {
    #[serde(rename_all = "camelCase")]
    JobProgress {
        job_id: String,
        progress: f64,
        stages: [f64; 5],
        speed_multiplier: f64,
        eta_sec: Option<f64>,
        completed_segments: usize,
        segment_count: usize,
        cost_rmb: f64,
    },
    #[serde(rename_all = "camelCase")]
    JobStatus {
        job_id: String,
        status: JobStatusDto,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    SegmentPreview {
        job_id: String,
        segment: LivePreviewItemDto,
    },
    #[serde(rename_all = "camelCase")]
    Telemetry {
        gpu_utilization_pct: f64,
        vram_used_gb: f64,
        vram_total_gb: f64,
        api_concurrency: usize,
        api_max_concurrency: usize,
    },
    #[serde(rename_all = "camelCase")]
    RecoveryLog {
        job_id: String,
        entry: RecoveryLogEntryDto,
    },
    #[serde(rename_all = "camelCase")]
    ModelDownload {
        model_id: String,
        progress: f64,
        status: ModelStatusDto,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_event_serializes_with_exact_frontend_contract() {
        let ev = FrontendEngineEvent::JobProgress {
            job_id: "job-1".into(),
            progress: 42.5,
            stages: [100.0, 80.0, 20.0, 0.0, 0.0],
            speed_multiplier: 28.4,
            eta_sec: Some(95.0),
            completed_segments: 120,
            segment_count: 300,
            cost_rmb: 0.14,
        };
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["type"], "job_progress");
        assert_eq!(v["jobId"], "job-1");
        assert_eq!(v["speedMultiplier"], 28.4);
        assert_eq!(v["completedSegments"], 120);
        assert_eq!(v["costRmb"], 0.14);

        let tel = FrontendEngineEvent::Telemetry {
            gpu_utilization_pct: 74.0,
            vram_used_gb: 5.1,
            vram_total_gb: 8.0,
            api_concurrency: 12,
            api_max_concurrency: 16,
        };
        let tv = serde_json::to_value(&tel).unwrap();
        assert_eq!(tv["type"], "telemetry");
        assert_eq!(tv["gpuUtilizationPct"], 74.0);
        assert_eq!(tv["apiMaxConcurrency"], 16);

        let fail = FrontendEngineEvent::JobStatus {
            job_id: "job-fail".into(),
            status: JobStatusDto::Failed,
            error: Some("whisper-cli.exe not found".into()),
            message: Some("whisper-cli.exe not found".into()),
        };
        let fv = serde_json::to_value(&fail).unwrap();
        assert_eq!(fv["type"], "job_status");
        assert_eq!(fv["jobId"], "job-fail");
        assert_eq!(fv["status"], "failed");
        assert_eq!(fv["error"], "whisper-cli.exe not found");
        assert_eq!(fv["message"], "whisper-cli.exe not found");
    }
}
