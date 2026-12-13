//! Adapters mapping `subforge-core` domain structs into the exact camelCase DTOs expected by
//! `apps/desktop/src/types/subforge.ts` and `apps/desktop/src/lib/bridge.ts`.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use subforge_core::{
    AppSettings as CoreAppSettings, CreateJobRequest as CoreCreateJobRequest, GlossaryTermRecord,
    GpuVendor, HardwareReport, JobStatus as CoreJobStatus, JobSummary, ModelCategory, ModelInfo,
    PingResult, ProviderRecord, SegmentRecord, WhisperCliCheck,
};

use crate::types::{
    AppSettingsDto, CloudProviderDto, CreateJobRequestDto, GlossarySuggestionDto, GlossaryTermDto,
    HardwareBackendDto, HardwareProfileDto, JobStatusDto, LocalModelDto, ModelCategoryDto,
    ModelStatusDto, ModelTagDto, ProjectSummaryDto, ProviderStatusDto, QaFlagDto, QaIssueCodeDto,
    QaSeverityDto, RecoveryKindDto, RecoveryLogEntryDto, StageKeyDto, StageProgressDto,
    StageStatusDto, SubtitleFormatDto, SubtitleSegmentDto, TestProviderResponseDto,
    TranslationModeDto, WhisperCliCheckDto,
};

/// Fixed USD->RMB display conversion factor used across desktop cost views.
pub const USD_TO_RMB: f64 = 7.2;

const THUMBNAIL_GRADIENTS: &[&str] = &[
    "linear-gradient(135deg,#1E1B4B,#4C1D95 60%,#0EA5E9)",
    "linear-gradient(135deg,#0F172A,#1D4ED8 55%,#38BDF8)",
    "linear-gradient(135deg,#1F1638,#6D28D9 55%,#EC4899)",
    "linear-gradient(135deg,#052e2b,#047857 55%,#34d399)",
];

/// Desktop UI-only preference fields stored alongside `subforge-core` settings in `ui_settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiSettingsExtras {
    pub default_output_dir: String,
    pub subtitle_naming_template: String,
    pub streaming_pipeline: bool,
    pub auto_hallucination_fix: bool,
    pub auto_vram_fallback: bool,
    pub mpv_plugin_enabled: bool,
    pub pot_player_plugin_installed: bool,
    pub watch_folder_enabled: bool,
    pub watch_folder_path: String,
    pub local_first_mode: bool,
    pub send_anonymous_crash_reports: bool,
    pub onboarding_completed: bool,
    pub user_mode: String,
}

impl Default for UiSettingsExtras {
    fn default() -> Self {
        Self {
            default_output_dir: String::new(),
            subtitle_naming_template: "{video}.{lang}.{ext}".to_string(),
            streaming_pipeline: true,
            auto_hallucination_fix: true,
            auto_vram_fallback: true,
            mpv_plugin_enabled: true,
            pot_player_plugin_installed: false,
            watch_folder_enabled: false,
            watch_folder_path: String::new(),
            local_first_mode: true,
            send_anonymous_crash_reports: false,
            onboarding_completed: false,
            user_mode: "local_first".to_string(),
        }
    }
}

pub fn load_ui_extras(data_dir: &Path) -> UiSettingsExtras {
    let path = data_dir.join("ui_settings.json");
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<UiSettingsExtras>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_ui_extras(data_dir: &Path, extras: &UiSettingsExtras) -> Result<(), String> {
    std::fs::create_dir_all(data_dir).map_err(|e| format!("create data dir failed: {e}"))?;
    let path = data_dir.join("ui_settings.json");
    let json = serde_json::to_string_pretty(extras)
        .map_err(|e| format!("serialize ui_settings failed: {e}"))?;
    subforge_core::atomic_write_string(&path, &json, false)
        .map_err(|e| format!("write ui_settings failed: {e}"))?;
    Ok(())
}

pub fn round_1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn round_2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub fn round_3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub fn hardware_report_to_dto(report: &HardwareReport) -> HardwareProfileDto {
    let hw = &report.hardware;
    let rec = &report.recommendation;

    let (gpu_name, vram_total_gb, backend, cuda_version) = match &hw.primary_gpu {
        Some(gpu) => {
            let backend = if gpu.cuda_available || gpu.vendor == GpuVendor::Nvidia {
                HardwareBackendDto::Cuda
            } else if gpu.vendor == GpuVendor::Apple {
                HardwareBackendDto::Metal
            } else if matches!(gpu.vendor, GpuVendor::Amd | GpuVendor::Intel) {
                HardwareBackendDto::Vulkan
            } else {
                HardwareBackendDto::Cpu
            };
            let cuda_ver = if gpu.cuda_available {
                gpu.driver_version
                    .clone()
                    .or_else(|| Some("CUDA".to_string()))
            } else {
                None
            };
            (
                gpu.name.clone(),
                round_1(gpu.vram_mb as f64 / 1024.0),
                backend,
                cuda_ver,
            )
        }
        None => (
            format!("CPU ({})", hw.cpu_brand),
            0.0,
            HardwareBackendDto::Cpu,
            None,
        ),
    };

    let speed = (rec.estimated_speed_multiplier as f64).max(1.0);
    let mins_per_hour = round_1(60.0 / speed);

    HardwareProfileDto {
        gpu_name,
        vram_total_gb,
        vram_used_gb: 0.0,
        gpu_utilization_pct: 0.0,
        cuda_version,
        backend,
        cpu_model: hw.cpu_brand.clone(),
        cpu_cores: hw.cpu_cores,
        ram_total_gb: round_1(hw.total_ram_mb as f64 / 1024.0),
        recommended_asr_model: rec.recommended_asr_model.clone(),
        recommended_cjk_asr_model: "sensevoice-small".to_string(),
        recommended_cloud_translator: "deepseek-v3".to_string(),
        recommended_local_translator: "qwen3-8b-q4km".to_string(),
        estimated_minutes_per_hour_video: mins_per_hour,
        estimated_speed_multiplier: round_1(speed),
        summary: rec.reason.clone(),
    }
}

pub fn core_job_status_to_dto(status: CoreJobStatus) -> JobStatusDto {
    match status {
        CoreJobStatus::Queued => JobStatusDto::Queued,
        CoreJobStatus::Running => JobStatusDto::Running,
        CoreJobStatus::Paused => JobStatusDto::Paused,
        CoreJobStatus::Completed => JobStatusDto::Completed,
        CoreJobStatus::Failed => JobStatusDto::Failed,
        CoreJobStatus::Cancelled => JobStatusDto::Cancelled,
    }
}

pub fn parse_translation_mode_dto(s: &str) -> TranslationModeDto {
    match s.to_ascii_lowercase().as_str() {
        "fast" => TranslationModeDto::Fast,
        "polish" => TranslationModeDto::Polish,
        _ => TranslationModeDto::Standard,
    }
}

pub fn translation_mode_dto_to_str(mode: &TranslationModeDto) -> &'static str {
    match mode {
        TranslationModeDto::Fast => "fast",
        TranslationModeDto::Standard => "standard",
        TranslationModeDto::Polish => "polish",
    }
}

pub fn parse_subtitle_format_dto(s: &str) -> SubtitleFormatDto {
    match s.to_ascii_lowercase().as_str() {
        "ass" => SubtitleFormatDto::Ass,
        "vtt" => SubtitleFormatDto::Vtt,
        "lrc" => SubtitleFormatDto::Lrc,
        "txt" => SubtitleFormatDto::Txt,
        "mkv_soft" | "soft_mux" => SubtitleFormatDto::MkvSoft,
        "mp4_hard" | "hard_burn" => SubtitleFormatDto::Mp4Hard,
        _ => SubtitleFormatDto::Srt,
    }
}

pub fn subtitle_format_dto_to_str(fmt: &SubtitleFormatDto) -> &'static str {
    match fmt {
        SubtitleFormatDto::Srt => "srt",
        SubtitleFormatDto::Ass => "ass",
        SubtitleFormatDto::Vtt => "vtt",
        SubtitleFormatDto::Lrc => "lrc",
        SubtitleFormatDto::Txt => "txt",
        SubtitleFormatDto::MkvSoft => "mkv_soft",
        SubtitleFormatDto::Mp4Hard => "mp4_hard",
    }
}

/// Converts `subforge-core`'s 0.0..=1.0 stage map to the frontend's 0..=100 5-stage tuple.
pub fn extract_five_stages(stage_progress: &HashMap<String, f32>, status: CoreJobStatus) -> [f64; 5] {
    if status == CoreJobStatus::Completed {
        return [100.0, 100.0, 100.0, 100.0, 100.0];
    }
    let pct = |key: &str| -> f64 {
        let raw = stage_progress.get(key).copied().unwrap_or(0.0) as f64;
        let scaled = if raw <= 1.0 { raw * 100.0 } else { raw };
        scaled.clamp(0.0, 100.0).round()
    };
    let layout = pct("layout").max(pct("qa")).max(pct("layout_qa"));
    [
        pct("extract"),
        pct("asr"),
        pct("translate"),
        layout,
        pct("export"),
    ]
}

fn gradient_for_id(id: &str) -> String {
    let hash = id
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    THUMBNAIL_GRADIENTS[hash % THUMBNAIL_GRADIENTS.len()].to_string()
}

pub fn job_summary_to_project_dto(job: &JobSummary, cache_hit_pct: f64) -> ProjectSummaryDto {
    let stages = extract_five_stages(&job.stage_progress, job.status);
    let progress_pct = if job.status == CoreJobStatus::Completed {
        100.0
    } else if job.progress <= 1.0 {
        (job.progress as f64 * 100.0).clamp(0.0, 100.0).round()
    } else {
        (job.progress as f64).clamp(0.0, 100.0).round()
    };
    let status = core_job_status_to_dto(job.status);
    let updated_at_label = match job.status {
        CoreJobStatus::Running => format!("处理中 {}%", progress_pct as u32),
        CoreJobStatus::Queued => "排队中".to_string(),
        CoreJobStatus::Paused => format!("已暂停 {}%", progress_pct as u32),
        CoreJobStatus::Completed => "已完成".to_string(),
        CoreJobStatus::Failed => "处理失败".to_string(),
        CoreJobStatus::Cancelled => "已取消".to_string(),
    };

    let cost_rmb = round_3(job.cost_usd * USD_TO_RMB);
    let estimated_cost_rmb = if cost_rmb > 0.0 {
        round_2(cost_rmb.max(0.01))
    } else {
        round_2((job.duration_secs / 3600.0).max(0.05) * 0.30)
    };

    ProjectSummaryDto {
        id: job.job_id.clone(),
        name: job.name.clone(),
        media_path: job.input_path.clone(),
        media_url: None,
        duration_sec: round_2(job.duration_secs),
        source_lang: job
            .source_lang
            .clone()
            .unwrap_or_else(|| "auto".to_string()),
        target_lang: job.target_lang.clone(),
        bilingual: job.bilingual,
        asr_engine: job.asr_engine.clone(),
        translator_engine: job.translator.clone(),
        translation_mode: parse_translation_mode_dto(&job.translation_mode),
        output_format: parse_subtitle_format_dto(&job.output_format),
        status,
        progress: progress_pct,
        stages,
        speed_multiplier: if job.status == CoreJobStatus::Failed {
            0.0
        } else {
            round_1(job.realtime_factor as f64)
        },
        eta_sec: if matches!(
            job.status,
            CoreJobStatus::Failed | CoreJobStatus::Cancelled | CoreJobStatus::Paused
        ) {
            None
        } else {
            job.eta_seconds.map(round_1)
        },
        cost_rmb,
        estimated_cost_rmb,
        cache_hit_pct: round_1(cache_hit_pct),
        segment_count: job.segment_count,
        completed_segments: if job.status == CoreJobStatus::Completed {
            job.segment_count
        } else if job.total_chunks > 0 {
            (job.segment_count * job.completed_chunks) / job.total_chunks.max(1)
        } else {
            job.segment_count
        },
        thumbnail_gradient: gradient_for_id(&job.job_id),
        thumbnail_url: None,
        updated_at_label,
        created_at: job.created_at.clone(),
        error: job.error.clone(),
    }
}

pub fn build_stage_progress_list(job: &JobSummary) -> Vec<StageProgressDto> {
    let stages = extract_five_stages(&job.stage_progress, job.status);
    let is_failed = job.status == CoreJobStatus::Failed;

    let specs: [(StageKeyDto, &str, f64, String); 5] = [
        (
            StageKeyDto::Extract,
            "提取音频",
            stages[0],
            if stages[0] >= 100.0 {
                "流式 16kHz PCM + 波形完成".to_string()
            } else if stages[0] > 0.0 {
                "FFmpeg 管道解码中".to_string()
            } else {
                "等待中".to_string()
            },
        ),
        (
            StageKeyDto::Asr,
            "语音识别",
            stages[1],
            if stages[1] >= 100.0 {
                format!("{} · 已完成 {} 片段", job.asr_engine, job.total_chunks)
            } else if stages[1] > 0.0 {
                format!(
                    "{} 推理中 ({}/{})",
                    job.asr_engine, job.completed_chunks, job.total_chunks
                )
            } else {
                "等待中".to_string()
            },
        ),
        (
            StageKeyDto::Translate,
            "翻译",
            stages[2],
            if stages[2] >= 100.0 {
                format!("{} · 翻译完成", job.translator)
            } else if stages[2] > 0.0 {
                format!("{} · 上下文滑动窗口翻译中", job.translator)
            } else {
                "等待中".to_string()
            },
        ),
        (
            StageKeyDto::LayoutQa,
            "排版质检",
            stages[3],
            if stages[3] >= 100.0 {
                "行长 / CPS / 镜头吸附已通过".to_string()
            } else if stages[3] > 0.0 {
                "实时断句与 QA 校验中".to_string()
            } else {
                "等待中".to_string()
            },
        ),
        (
            StageKeyDto::Export,
            "导出",
            stages[4],
            if stages[4] >= 100.0 {
                format!("已输出 {}", job.output_format.to_ascii_uppercase())
            } else if stages[4] > 0.0 {
                "原子写入字幕文件".to_string()
            } else {
                "等待中".to_string()
            },
        ),
    ];

    let failed_stage_idx: Option<usize> = if is_failed {
        Some(match job.current_stage {
            subforge_core::JobStage::Probe
            | subforge_core::JobStage::Extract
            | subforge_core::JobStage::Vad => 0,
            subforge_core::JobStage::Asr | subforge_core::JobStage::Align => 1,
            subforge_core::JobStage::Translate => 2,
            subforge_core::JobStage::Layout | subforge_core::JobStage::Qa => 3,
            subforge_core::JobStage::Export => 4,
        })
    } else {
        None
    };

    specs
        .into_iter()
        .enumerate()
        .map(|(idx, (key, label, progress, mut detail))| {
            let status = if failed_stage_idx == Some(idx) {
                detail = "执行失败".to_string();
                StageStatusDto::Failed
            } else if progress >= 100.0 {
                StageStatusDto::Done
            } else if progress > 0.0 {
                if is_failed {
                    detail = "执行失败".to_string();
                    StageStatusDto::Failed
                } else {
                    StageStatusDto::Running
                }
            } else {
                StageStatusDto::Pending
            };
            StageProgressDto {
                key,
                label: label.to_string(),
                progress,
                status,
                detail,
            }
        })
        .collect()
}

pub fn parse_recovery_log_line(job_id: &str, idx: usize, line: &str) -> RecoveryLogEntryDto {
    let lower = line.to_ascii_lowercase();
    let kind = if lower.contains("hallucination") || lower.contains("幻觉") {
        RecoveryKindDto::Hallucination
    } else if lower.contains("429") || lower.contains("rate") || lower.contains("限流") {
        RecoveryKindDto::RateLimit
    } else if lower.contains("failover") || lower.contains("切换") {
        RecoveryKindDto::Failover
    } else if lower.contains("oom") || lower.contains("vram") || lower.contains("显存") {
        RecoveryKindDto::Oom
    } else {
        RecoveryKindDto::Vad
    };
    RecoveryLogEntryDto {
        id: format!("rec-{job_id}-{idx}"),
        timestamp: chrono::Utc::now().format("%H:%M:%S").to_string(),
        kind,
        message: line.to_string(),
    }
}

pub fn map_core_create_job_requests(req: &CreateJobRequestDto) -> Vec<CoreCreateJobRequest> {
    let inputs: Vec<String> = if !req.media_paths.is_empty() {
        req.media_paths.clone()
    } else if let Some(url) = req.url.as_ref().filter(|u| !u.trim().is_empty()) {
        vec![url.clone()]
    } else {
        Vec::new()
    };

    let (output_format, soft_mux, hard_burn) = match req.output_format {
        SubtitleFormatDto::MkvSoft => ("srt".to_string(), true, false),
        SubtitleFormatDto::Mp4Hard => ("ass".to_string(), false, true),
        ref other => (subtitle_format_dto_to_str(other).to_string(), false, false),
    };

    let source_lang = if req.source_lang.trim().is_empty()
        || req.source_lang.eq_ignore_ascii_case("auto")
    {
        None
    } else {
        Some(req.source_lang.clone())
    };

    // Map friendly frontend engine labels/ids to core engine identifiers, preserving explicit
    // `asrModel`, `translatorProvider`, `translatorModel`, and `ollama:<model>` selections.
    let (asr_engine, inferred_asr_model) = normalize_asr_engine(&req.asr_engine);
    let asr_model = req
        .asr_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(inferred_asr_model);

    let (translator, translator_model) = resolve_translator_selection(
        &req.translator_engine,
        req.translator_provider.as_deref(),
        req.translator_model.as_deref(),
    );

    inputs
        .into_iter()
        .map(|input_path| CoreCreateJobRequest {
            input_path,
            project_name: None,
            source_lang: source_lang.clone(),
            target_lang: req.target_lang.clone(),
            asr_engine: asr_engine.clone(),
            asr_model: asr_model.clone(),
            translator: translator.clone(),
            translator_model: translator_model.clone(),
            translation_mode: translation_mode_dto_to_str(&req.translation_mode).to_string(),
            style_preset: req
                .style_preset
                .clone()
                .unwrap_or_else(|| "movie_colloquial".to_string()),
            output_format: output_format.clone(),
            bilingual: req.bilingual,
            bilingual_mode: if req.bilingual {
                "bilingual_top_target".to_string()
            } else {
                "target_only".to_string()
            },
            output_path: None,
            priority: subforge_core::TaskPriority::Foreground,
            use_embedded_subtitles: false,
            skip_translation: false,
            soft_mux,
            hard_burn,
            playhead_ms: None,
        })
        .collect()
}

fn normalize_asr_engine(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("demo") || lower.contains("mock") {
        ("demo".to_string(), None)
    } else if lower.starts_with("local:") {
        ("whisper-cpp".to_string(), Some(trimmed.to_string()))
    } else if lower.contains("sensevoice") || lower.contains("sherpa") || lower.contains("paraformer") {
        ("sherpa-onnx".to_string(), Some("sensevoice-small".to_string()))
    } else if lower.contains("groq") {
        ("groq".to_string(), None)
    } else if lower.contains("openai") {
        ("openai".to_string(), None)
    } else if lower.contains("large-v3-turbo") || lower.contains("turbo") {
        (
            "whisper-cpp".to_string(),
            Some("whisper-large-v3-turbo".to_string()),
        )
    } else if lower.contains("large-v3") {
        (
            "whisper-cpp".to_string(),
            Some("whisper-large-v3".to_string()),
        )
    } else if lower == "whisper-cpp" || lower == "whisper_cpp" || lower == "whisper" {
        ("whisper-cpp".to_string(), None)
    } else if lower.contains("whisper") {
        ("whisper-cpp".to_string(), Some(trimmed.to_string()))
    } else {
        ("demo".to_string(), None)
    }
}

fn resolve_translator_selection(
    raw_engine: &str,
    provider_opt: Option<&str>,
    model_opt: Option<&str>,
) -> (String, Option<String>) {
    let trimmed_engine = raw_engine.trim();
    let clean_model = model_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let clean_provider = provider_opt
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // Direct `ollama:<model>` selector (e.g. `ollama:Hy-MT2`)
    if trimmed_engine.len() > 7 && trimmed_engine[..7].eq_ignore_ascii_case("ollama:") {
        let model_part = trimmed_engine[7..].trim();
        let chosen_model = clean_model.or_else(|| {
            if model_part.is_empty() {
                None
            } else {
                Some(model_part.to_string())
            }
        });
        let engine_str = match &chosen_model {
            Some(m) => format!("ollama:{m}"),
            None => "ollama".to_string(),
        };
        return (engine_str, chosen_model);
    }

    // Explicit provider + model pair
    if let Some(prov) = clean_provider {
        if prov.eq_ignore_ascii_case("ollama") {
            let engine_str = match &clean_model {
                Some(m) => format!("ollama:{m}"),
                None => "ollama".to_string(),
            };
            return (engine_str, clean_model);
        }
        let (norm_prov, inferred_model) = normalize_translator_engine(prov);
        return (norm_prov, clean_model.or(inferred_model));
    }

    let (norm_engine, inferred_model) = normalize_translator_engine(trimmed_engine);
    if norm_engine == "ollama" {
        if let Some(ref m) = clean_model {
            return (format!("ollama:{m}"), Some(m.clone()));
        }
    }
    (norm_engine, clean_model.or(inferred_model))
}

fn normalize_translator_engine(raw: &str) -> (String, Option<String>) {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("demo") || lower.contains("mock") {
        ("demo".to_string(), None)
    } else if lower.contains("deepseek") {
        ("deepseek".to_string(), None)
    } else if lower.contains("gemini") {
        ("gemini".to_string(), None)
    } else if lower.contains("claude") {
        ("claude".to_string(), None)
    } else if lower.contains("qwen") && !lower.contains("ollama") {
        ("qwen".to_string(), None)
    } else if lower.contains("openai") || lower.contains("gpt") {
        ("openai".to_string(), None)
    } else if lower.contains("deepl") {
        ("deepl".to_string(), None)
    } else if lower.contains("ollama") {
        ("ollama".to_string(), None)
    } else {
        ("demo".to_string(), None)
    }
}

pub fn map_qa_flag_str(flag: &str) -> Option<QaFlagDto> {
    let lower = flag.to_ascii_lowercase();
    if lower.contains("lowconfidence") || lower.contains("low_confidence") || lower.contains("hallucination") {
        Some(QaFlagDto {
            code: QaIssueCodeDto::LowConfidence,
            label: if lower.contains("hallucination") {
                "疑似幻觉".to_string()
            } else {
                "低置信度".to_string()
            },
            severity: QaSeverityDto::Warning,
        })
    } else if lower.contains("cps") || lower.contains("toofast") {
        Some(QaFlagDto {
            code: QaIssueCodeDto::CpsHigh,
            label: "阅读过快".to_string(),
            severity: QaSeverityDto::Warning,
        })
    } else if lower.contains("overlap") {
        Some(QaFlagDto {
            code: QaIssueCodeDto::Overlap,
            label: "时间轴重叠".to_string(),
            severity: QaSeverityDto::Error,
        })
    } else if lower.contains("linetoolong") || lower.contains("line_too_long") {
        Some(QaFlagDto {
            code: QaIssueCodeDto::LineTooLong,
            label: "单行过长".to_string(),
            severity: QaSeverityDto::Warning,
        })
    } else if lower.contains("empty") || lower.contains("untranslated") {
        Some(QaFlagDto {
            code: QaIssueCodeDto::Untranslated,
            label: "未翻译或残留".to_string(),
            severity: QaSeverityDto::Error,
        })
    } else {
        None
    }
}

pub fn segment_record_to_dto(project_id: &str, seg: &SegmentRecord) -> SubtitleSegmentDto {
    let start_sec = round_2(seg.start_ms as f64 / 1000.0);
    let end_sec = round_2(seg.end_ms as f64 / 1000.0);
    let dur = (end_sec - start_sec).max(0.4);
    let target_text = seg.translated_text.clone().unwrap_or_default();
    let char_count = if target_text.is_empty() {
        seg.text.chars().count()
    } else {
        target_text.chars().count()
    };
    let cps = round_1(char_count as f64 / dur);

    let mut qa_flags: Vec<QaFlagDto> = seg
        .qa_flags
        .iter()
        .filter_map(|f| map_qa_flag_str(f))
        .collect();
    if seg.confidence < 0.72
        && !qa_flags
            .iter()
            .any(|f| f.code == QaIssueCodeDto::LowConfidence)
    {
        qa_flags.push(QaFlagDto {
            code: QaIssueCodeDto::LowConfidence,
            label: "低置信度".to_string(),
            severity: QaSeverityDto::Warning,
        });
    }

    SubtitleSegmentDto {
        id: seg.id.clone(),
        project_id: project_id.to_string(),
        index: seg.idx.max(1) as usize,
        start_sec,
        end_sec,
        source_text: seg.text.clone(),
        target_text,
        speaker: seg.speaker.clone(),
        confidence: round_2(seg.confidence as f64),
        cps,
        qa_flags,
    }
}

pub fn model_info_to_dto(
    model: &ModelInfo,
    active_asr_model: &str,
    active_translator_model: &str,
    download_progress: Option<f64>,
    preferred_mirror: &str,
) -> LocalModelDto {
    let (category, category_label) = match model.category {
        ModelCategory::Asr => (ModelCategoryDto::Asr, "语音识别".to_string()),
        ModelCategory::Translate => (ModelCategoryDto::Translation, "本地翻译".to_string()),
        ModelCategory::Vad => (ModelCategoryDto::Vad, "语音活动检测".to_string()),
    };

    let is_active = model.installed
        && (model.id.eq_ignore_ascii_case(active_asr_model)
            || model.id.eq_ignore_ascii_case(active_translator_model)
            || matches!(model.category, ModelCategory::Vad));

    let (status, progress, tags) = if let Some(p) = download_progress {
        (
            ModelStatusDto::Downloading,
            p.clamp(0.0, 100.0).round(),
            vec![ModelTagDto {
                label: "下载中".to_string(),
                tone: "ac".to_string(),
            }],
        )
    } else if is_active {
        let mut t = vec![ModelTagDto {
            label: "使用中".to_string(),
            tone: "ok".to_string(),
        }];
        if model.source == "ollama" {
            t.push(ModelTagDto {
                label: "Ollama".to_string(),
                tone: "ac".to_string(),
            });
        } else if model.recommended {
            t.push(ModelTagDto {
                label: "推荐".to_string(),
                tone: "ac".to_string(),
            });
        }
        (ModelStatusDto::Active, 100.0, t)
    } else if model.installed {
        let mut t = Vec::new();
        if model.source == "ollama" {
            t.push(ModelTagDto {
                label: "Ollama".to_string(),
                tone: "ac".to_string(),
            });
            t.push(ModelTagDto {
                label: "已发现".to_string(),
                tone: "ok".to_string(),
            });
        } else if model.source == "local_scan" {
            t.push(ModelTagDto {
                label: "已发现".to_string(),
                tone: "ok".to_string(),
            });
        } else {
            t.push(ModelTagDto {
                label: "已安装".to_string(),
                tone: "mu".to_string(),
            });
        }
        if model.recommended {
            t.push(ModelTagDto {
                label: "推荐".to_string(),
                tone: "ac".to_string(),
            });
        }
        (ModelStatusDto::Installed, 100.0, t)
    } else {
        let mut t = Vec::new();
        if model.recommended {
            t.push(ModelTagDto {
                label: "推荐".to_string(),
                tone: "ac".to_string(),
            });
        }
        (ModelStatusDto::Available, 0.0, t)
    };

    let effective_size_mb = if model.size_mb > 0 {
        model.size_mb
    } else {
        model
            .disk_size_bytes
            .map(|b| b / (1024 * 1024))
            .unwrap_or(0)
    };
    let size_label = if effective_size_mb >= 1024 {
        format!("{:.1} GB", effective_size_mb as f64 / 1024.0)
    } else if effective_size_mb > 0 {
        format!("{effective_size_mb} MB")
    } else {
        "本地已就绪".to_string()
    };

    LocalModelDto {
        id: model.id.clone(),
        name: model.name.clone(),
        category,
        category_label,
        description: model.description.clone(),
        size_label,
        speed_label: model.speed_hint.clone(),
        languages_label: model.languages.clone(),
        tags,
        status,
        download_progress: progress,
        mirror: Some(preferred_mirror.to_string()),
        local_path: model.local_path.clone(),
        engine: Some(model.engine.clone()),
        source: Some(model.source.clone()),
    }
}

pub fn whisper_cli_check_to_dto(check: &WhisperCliCheck) -> WhisperCliCheckDto {
    WhisperCliCheckDto {
        path: check.path.clone(),
        exists: check.exists,
        is_console_cli: check.is_console_cli,
        valid: check.valid,
        message: check.message.clone(),
    }
}

pub fn provider_record_to_dto(rec: &ProviderRecord, has_api_key: bool) -> CloudProviderDto {
    let lower_kind = rec.kind.to_ascii_lowercase();
    let lower_id = rec.id.to_ascii_lowercase();
    let kind = if lower_kind.contains("groq") || lower_id.contains("whisper") {
        "asr".to_string()
    } else {
        "translation".to_string()
    };

    let brand_color = match lower_kind.as_str() {
        "deepseek" => "#4D6BFE",
        "gemini" => "#4285F4",
        "openai" => "#10A37F",
        "claude" => "#D97757",
        "qwen" => "#615CED",
        "groq" => "#F55036",
        "deepl" => "#0F2B46",
        "ollama" | "lm_studio" => "#8D8D97",
        _ => "#7C6CFF",
    }
    .to_string();

    let is_local = matches!(lower_kind.as_str(), "ollama" | "lm_studio");
    let (status, status_label) = if !has_api_key && !is_local {
        (ProviderStatusDto::Unconfigured, "未配置".to_string())
    } else {
        match rec.status.to_ascii_lowercase().as_str() {
            "healthy" | "ok" | "active" => (ProviderStatusDto::Healthy, "正常".to_string()),
            "rate_limited" | "degraded" => (ProviderStatusDto::RateLimited, "限流中".to_string()),
            "error" | "failed" | "unhealthy" => (ProviderStatusDto::Error, "连接异常".to_string()),
            _ => (ProviderStatusDto::Healthy, "就绪".to_string()),
        }
    };

    CloudProviderDto {
        id: rec.id.clone(),
        name: rec.name.clone(),
        model: rec.model.clone(),
        kind,
        brand_color,
        status,
        status_label,
        latency_ms: rec.last_latency_ms,
        monthly_spend_rmb: round_2(rec.monthly_cost_usd * USD_TO_RMB),
        failover_priority: if rec.priority > 0 {
            Some(rec.priority as usize)
        } else {
            None
        },
        enabled: rec.enabled,
        has_api_key: has_api_key || is_local,
        base_url: if rec.base_url.trim().is_empty() {
            None
        } else {
            Some(rec.base_url.clone())
        },
    }
}

pub fn ping_result_to_dto(rec: &ProviderRecord, ping: &PingResult, has_key: bool) -> TestProviderResponseDto {
    if !has_key && !matches!(rec.kind.to_ascii_lowercase().as_str(), "ollama" | "lm_studio") {
        return TestProviderResponseDto {
            id: rec.id.clone(),
            ok: false,
            latency_ms: None,
            status: ProviderStatusDto::Unconfigured,
            message: format!("{} 尚未配置 API Key", rec.name),
        };
    }
    if ping.reachable {
        TestProviderResponseDto {
            id: rec.id.clone(),
            ok: true,
            latency_ms: Some(ping.latency_ms),
            status: ProviderStatusDto::Healthy,
            message: format!("{} 连接正常（{} ms）", rec.name, ping.latency_ms),
        }
    } else {
        let err_msg = ping
            .error
            .clone()
            .unwrap_or_else(|| "无法连接到服务端点".to_string());
        TestProviderResponseDto {
            id: rec.id.clone(),
            ok: false,
            latency_ms: Some(ping.latency_ms),
            status: ProviderStatusDto::Error,
            message: format!("{} 连接失败：{}", rec.name, err_msg),
        }
    }
}

pub fn glossary_record_to_term_dto(rec: &GlossaryTermRecord) -> GlossaryTermDto {
    let scope = rec
        .project_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "global".to_string());
    let scope_label = if scope == "global" {
        "全局".to_string()
    } else {
        scope.clone()
    };
    let do_not_translate = rec
        .notes
        .as_deref()
        .map(|n| n.contains("do_not_translate"))
        .or_else(|| Some(rec.source_term.eq_ignore_ascii_case(&rec.target_term)));
    GlossaryTermDto {
        id: rec.id.clone(),
        source: rec.source_term.clone(),
        target: rec.target_term.clone(),
        scope,
        scope_label,
        origin: if rec.auto_extracted {
            "ai".to_string()
        } else {
            "manual".to_string()
        },
        do_not_translate,
    }
}

pub fn glossary_record_to_suggestion_dto(rec: &GlossaryTermRecord) -> GlossarySuggestionDto {
    let project_id = rec
        .project_id
        .clone()
        .unwrap_or_else(|| "global".to_string());
    GlossarySuggestionDto {
        id: rec.id.clone(),
        project_id: project_id.clone(),
        project_name: rec.domain.clone().unwrap_or(project_id),
        source: rec.source_term.clone(),
        target: rec.target_term.clone(),
        context: rec.notes.clone(),
    }
}

pub fn combine_settings_dto(core: &CoreAppSettings, extras: &UiSettingsExtras) -> AppSettingsDto {
    AppSettingsDto {
        ui_language: core.ui_language.clone(),
        theme: core.theme.clone(),
        default_output_dir: extras.default_output_dir.clone(),
        subtitle_naming_template: extras.subtitle_naming_template.clone(),
        streaming_pipeline: extras.streaming_pipeline,
        auto_hallucination_fix: extras.auto_hallucination_fix,
        auto_vram_fallback: extras.auto_vram_fallback,
        per_job_cost_limit_rmb: round_2(core.budget_limit_usd.unwrap_or(1.5) * USD_TO_RMB),
        mpv_plugin_enabled: extras.mpv_plugin_enabled,
        mpv_server_endpoint: format!("http://127.0.0.1:{}", core.local_server_port),
        pot_player_plugin_installed: extras.pot_player_plugin_installed,
        watch_folder_enabled: extras.watch_folder_enabled,
        watch_folder_path: extras.watch_folder_path.clone(),
        local_first_mode: extras.local_first_mode,
        send_anonymous_crash_reports: extras.send_anonymous_crash_reports,
        preferred_mirror: core.model_mirror.clone(),
        onboarding_completed: extras.onboarding_completed,
        user_mode: extras.user_mode.clone(),
        extra_model_dirs: core.extra_model_dirs.clone(),
        whisper_cli_path: core.whisper_cli_path.clone().unwrap_or_default(),
        ollama_base_url: core.ollama_base_url.clone(),
    }
}

pub fn apply_settings_patch(
    core: &mut CoreAppSettings,
    extras: &mut UiSettingsExtras,
    patch: &serde_json::Value,
) {
    let Some(map) = patch.as_object() else {
        return;
    };
    if let Some(v) = map.get("uiLanguage").and_then(|v| v.as_str()) {
        core.ui_language = v.to_string();
    }
    if let Some(v) = map.get("theme").and_then(|v| v.as_str()) {
        core.theme = v.to_string();
    }
    if let Some(v) = map.get("perJobCostLimitRmb").and_then(|v| v.as_f64()) {
        core.budget_limit_usd = Some((v / USD_TO_RMB).max(0.0));
    }
    if let Some(v) = map.get("preferredMirror").and_then(|v| v.as_str()) {
        core.model_mirror = v.to_string();
    }
    if let Some(v) = map.get("mpvServerEndpoint").and_then(|v| v.as_str()) {
        if let Some(port) = v.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) {
            core.local_server_port = port;
        }
    }
    if let Some(v) = map.get("defaultOutputDir").and_then(|v| v.as_str()) {
        extras.default_output_dir = v.to_string();
    }
    if let Some(v) = map.get("subtitleNamingTemplate").and_then(|v| v.as_str()) {
        extras.subtitle_naming_template = v.to_string();
    }
    if let Some(v) = map.get("streamingPipeline").and_then(|v| v.as_bool()) {
        extras.streaming_pipeline = v;
    }
    if let Some(v) = map.get("autoHallucinationFix").and_then(|v| v.as_bool()) {
        extras.auto_hallucination_fix = v;
    }
    if let Some(v) = map.get("autoVramFallback").and_then(|v| v.as_bool()) {
        extras.auto_vram_fallback = v;
    }
    if let Some(v) = map.get("mpvPluginEnabled").and_then(|v| v.as_bool()) {
        extras.mpv_plugin_enabled = v;
    }
    if let Some(v) = map.get("potPlayerPluginInstalled").and_then(|v| v.as_bool()) {
        extras.pot_player_plugin_installed = v;
    }
    if let Some(v) = map.get("watchFolderEnabled").and_then(|v| v.as_bool()) {
        extras.watch_folder_enabled = v;
    }
    if let Some(v) = map.get("watchFolderPath").and_then(|v| v.as_str()) {
        extras.watch_folder_path = v.to_string();
    }
    if let Some(v) = map.get("localFirstMode").and_then(|v| v.as_bool()) {
        extras.local_first_mode = v;
    }
    if let Some(v) = map.get("sendAnonymousCrashReports").and_then(|v| v.as_bool()) {
        extras.send_anonymous_crash_reports = v;
    }
    if let Some(v) = map.get("onboardingCompleted").and_then(|v| v.as_bool()) {
        extras.onboarding_completed = v;
    }
    if let Some(v) = map.get("userMode").and_then(|v| v.as_str()) {
        extras.user_mode = v.to_string();
    }
    if let Some(arr) = map.get("extraModelDirs").and_then(|v| v.as_array()) {
        let mut dirs = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if !dirs.iter().any(|existing: &String| existing.eq_ignore_ascii_case(s)) {
                    dirs.push(s.to_string());
                }
            }
        }
        core.extra_model_dirs = dirs;
    }
    if let Some(v) = map.get("whisperCliPath").and_then(|v| v.as_str()) {
        let trimmed = v.trim();
        core.whisper_cli_path = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(v) = map.get("ollamaBaseUrl").and_then(|v| v.as_str()) {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            core.ollama_base_url = trimmed.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn maps_five_stage_progress_and_completed_status() {
        let mut map = HashMap::new();
        map.insert("extract".to_string(), 1.0);
        map.insert("asr".to_string(), 0.5);
        map.insert("translate".to_string(), 0.25);
        map.insert("layout".to_string(), 0.1);
        map.insert("export".to_string(), 0.0);

        let running = extract_five_stages(&map, CoreJobStatus::Running);
        assert_eq!(running, [100.0, 50.0, 25.0, 10.0, 0.0]);

        let done = extract_five_stages(&map, CoreJobStatus::Completed);
        assert_eq!(done, [100.0, 100.0, 100.0, 100.0, 100.0]);
    }

    #[test]
    fn maps_create_job_request_formats_and_engines() {
        let req = CreateJobRequestDto {
            media_paths: vec!["D:\\Videos\\ep1.mkv".into(), "D:\\Videos\\ep2.mkv".into()],
            url: None,
            source_lang: "auto".into(),
            target_lang: "zh".into(),
            bilingual: true,
            asr_engine: "Whisper large-v3-turbo".into(),
            asr_model: Some("whisper-large-v3-turbo".into()),
            translator_engine: "DeepSeek V3".into(),
            translator_provider: Some("deepseek".into()),
            translator_model: None,
            translation_mode: TranslationModeDto::Polish,
            output_format: SubtitleFormatDto::MkvSoft,
            style_preset: Some("documentary".into()),
        };

        let core_reqs = map_core_create_job_requests(&req);
        assert_eq!(core_reqs.len(), 2);
        assert_eq!(core_reqs[0].source_lang, None);
        assert_eq!(core_reqs[0].asr_engine, "whisper-cpp");
        assert_eq!(
            core_reqs[0].asr_model.as_deref(),
            Some("whisper-large-v3-turbo")
        );
        assert_eq!(core_reqs[0].translator, "deepseek");
        assert_eq!(core_reqs[0].translation_mode, "polish");
        assert_eq!(core_reqs[0].output_format, "srt");
        assert!(core_reqs[0].soft_mux);
        assert!(!core_reqs[0].hard_burn);
    }

    #[test]
    fn maps_segment_record_qa_flags_and_cps() {
        let seg = SegmentRecord {
            id: "seg-1".into(),
            media_id: "media-1".into(),
            chunk_idx: 0,
            idx: 1,
            start_ms: 1000,
            end_ms: 2000,
            text: "Hello world".into(),
            translated_text: Some("这是一个非常非常非常非常长的字幕测试句子".into()),
            target_lang: Some("zh".into()),
            words: Vec::new(),
            speaker: Some("Speaker 1".into()),
            confidence: 0.65,
            qa_flags: vec!["TooFastCps".into(), "Overlap".into()],
        };
        let dto = segment_record_to_dto("job-1", &seg);
        assert_eq!(dto.start_sec, 1.0);
        assert_eq!(dto.end_sec, 2.0);
        assert!(dto.cps > 15.0);
        assert!(dto.qa_flags.iter().any(|f| f.code == QaIssueCodeDto::CpsHigh));
        assert!(dto.qa_flags.iter().any(|f| f.code == QaIssueCodeDto::Overlap));
        assert!(dto
            .qa_flags
            .iter()
            .any(|f| f.code == QaIssueCodeDto::LowConfidence));
    }

    #[test]
    fn settings_patch_updates_both_core_and_ui_extras() {
        let mut core = CoreAppSettings::default();
        let mut extras = UiSettingsExtras::default();
        let patch = json!({
            "theme": "light",
            "uiLanguage": "en-US",
            "perJobCostLimitRmb": 14.4,
            "preferredMirror": "modelscope",
            "onboardingCompleted": true,
            "userMode": "cloud_boost",
            "mpvServerEndpoint": "http://127.0.0.1:47899"
        });
        apply_settings_patch(&mut core, &mut extras, &patch);
        let combined = combine_settings_dto(&core, &extras);
        assert_eq!(combined.theme, "light");
        assert_eq!(combined.ui_language, "en-US");
        assert_eq!(combined.per_job_cost_limit_rmb, 14.4);
        assert_eq!(combined.preferred_mirror, "modelscope");
        assert!(combined.onboarding_completed);
        assert_eq!(combined.user_mode, "cloud_boost");
        assert_eq!(combined.mpv_server_endpoint, "http://127.0.0.1:47899");
    }

    #[test]
    fn maps_ollama_model_and_custom_model_dir_settings() {
        let req = CreateJobRequestDto {
            media_paths: vec!["D:\\Videos\\clip.mp4".into()],
            url: None,
            source_lang: "en".into(),
            target_lang: "zh".into(),
            bilingual: true,
            asr_engine: "whisper-cpp".into(),
            asr_model: Some("whisper-large-v3-turbo".into()),
            translator_engine: "ollama:Hy-MT2".into(),
            translator_provider: Some("ollama".into()),
            translator_model: Some("Hy-MT2".into()),
            translation_mode: TranslationModeDto::Standard,
            output_format: SubtitleFormatDto::Srt,
            style_preset: None,
        };
        let core_reqs = map_core_create_job_requests(&req);
        assert_eq!(core_reqs.len(), 1);
        assert_eq!(core_reqs[0].asr_engine, "whisper-cpp");
        assert_eq!(
            core_reqs[0].asr_model.as_deref(),
            Some("whisper-large-v3-turbo")
        );
        assert_eq!(core_reqs[0].translator, "ollama:Hy-MT2");
        assert_eq!(core_reqs[0].translator_model.as_deref(), Some("Hy-MT2"));

        let mut core = CoreAppSettings::default();
        let mut extras = UiSettingsExtras::default();
        let patch = json!({
            "extraModelDirs": ["D:\\ai\\models", "E:\\models", "d:\\ai\\models"],
            "whisperCliPath": "D:\\tools\\whisper-cli.exe",
            "ollamaBaseUrl": "http://127.0.0.1:11434"
        });
        apply_settings_patch(&mut core, &mut extras, &patch);
        let combined = combine_settings_dto(&core, &extras);
        assert_eq!(combined.extra_model_dirs, vec!["D:\\ai\\models", "E:\\models"]);
        assert_eq!(combined.whisper_cli_path, "D:\\tools\\whisper-cli.exe");
        assert_eq!(combined.ollama_base_url, "http://127.0.0.1:11434");
    }
}
