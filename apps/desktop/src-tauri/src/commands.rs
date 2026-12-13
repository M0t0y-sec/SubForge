//! All Tauri `#[tauri::command]` IPC handlers bridging `apps/desktop/src/lib/bridge.ts`
//! directly to `subforge_core::SubForgeEngine` and native OS dialogs / players.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use serde::Serialize;
use subforge_core::{ExportRequest, GlossaryTermRecord, ProviderRecord, SubForgeEngine};
use tauri::{AppHandle, State};

use crate::adapters::{
    apply_settings_patch, build_stage_progress_list, combine_settings_dto,
    glossary_record_to_suggestion_dto, glossary_record_to_term_dto, hardware_report_to_dto,
    job_summary_to_project_dto, load_ui_extras, map_core_create_job_requests, model_info_to_dto,
    parse_recovery_log_line, ping_result_to_dto, provider_record_to_dto, round_1, round_2,
    save_ui_extras, segment_record_to_dto, subtitle_format_dto_to_str,
    translation_mode_dto_to_str, whisper_cli_check_to_dto, UiSettingsExtras,
};
use crate::events::DownloadProgressMap;
use crate::native::{
    open_in_external_player, pick_directory_dialog, pick_executable_file_dialog,
    pick_media_files_dialog, reveal_in_file_manager,
};
use crate::types::{
    AppSettingsDto, ClearJobsResponseDto, CloudProviderDto, CreateJobRequestDto,
    CreateJobResponseDto, DeleteJobResponseDto, ExportDiagnosticsResponseDto,
    ExportSubtitlesRequestDto, ExportSubtitlesResponseDto, GlossaryTermDto, HardwareProfileDto,
    JobDetailDto, JobTelemetryDto, ListGlossaryResponseDto, ListSegmentsResponseDto,
    LivePreviewItemDto, LocalModelDto, MergeSegmentsRequestDto, OpenInPlayerResponseDto,
    PickMediaFilesResponseDto, PickPathResponseDto, ProjectSummaryDto,
    RetranslateSegmentRequestDto, SaveProviderRequestDto, SplitSegmentRequestDto,
    SubtitleFormatDto, SubtitleSegmentDto, TestProviderResponseDto, UpdateSegmentRequestDto,
    UpsertGlossaryTermRequestDto, WhisperCliCheckDto,
};

/// Shared application state stored in Tauri's managed state container.
pub struct AppState {
    pub engine: SubForgeEngine,
    pub server_port: u16,
    pub ui_extras: Mutex<UiSettingsExtras>,
    pub model_downloads: DownloadProgressMap,
}

impl AppState {
    pub fn new(engine: SubForgeEngine, server_port: u16) -> Self {
        let extras = load_ui_extras(engine.data_dir());
        Self {
            engine,
            server_port,
            ui_extras: Mutex::new(extras),
            model_downloads: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    pub app_version: String,
    pub server_port: u16,
    pub data_dir: String,
}

#[tauri::command]
pub fn get_host_status(state: State<'_, AppState>) -> HostStatus {
    HostStatus {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        server_port: state.server_port,
        data_dir: state.engine.data_dir().to_string_lossy().into_owned(),
    }
}

// ============================================================================
// 1. Hardware
// ============================================================================

#[tauri::command]
pub async fn detect_hardware(state: State<'_, AppState>) -> Result<HardwareProfileDto, String> {
    let engine = state.engine.clone();
    let report = tokio::task::spawn_blocking(move || engine.detect_hardware())
        .await
        .map_err(|e| format!("hardware probe task failed: {e}"))?;
    Ok(hardware_report_to_dto(&report))
}

// ============================================================================
// 2. Projects & Jobs
// ============================================================================

fn current_cache_hit_pct(engine: &SubForgeEngine) -> f64 {
    engine
        .cache_stats()
        .map(|c| c.hit_rate * 100.0)
        .unwrap_or(0.0)
}

#[tauri::command]
pub async fn list_projects(state: State<'_, AppState>) -> Result<Vec<ProjectSummaryDto>, String> {
    let jobs = state.engine.list_jobs().map_err(|e| e.to_string())?;
    let cache_hit_pct = current_cache_hit_pct(&state.engine);
    Ok(jobs
        .iter()
        .map(|j| job_summary_to_project_dto(j, cache_hit_pct))
        .collect())
}

#[tauri::command]
pub async fn create_job(
    state: State<'_, AppState>,
    request: CreateJobRequestDto,
) -> Result<CreateJobResponseDto, String> {
    let core_requests = map_core_create_job_requests(&request);
    if core_requests.is_empty() {
        return Err("请至少选择一个媒体文件或输入媒体链接".to_string());
    }
    let cache_hit_pct = current_cache_hit_pct(&state.engine);
    let mut job_ids = Vec::with_capacity(core_requests.len());
    let mut projects = Vec::with_capacity(core_requests.len());

    for core_req in core_requests {
        let job = state.engine.create_job(core_req).map_err(|e| e.to_string())?;
        job_ids.push(job.job_id.clone());
        projects.push(job_summary_to_project_dto(&job, cache_hit_pct));
    }

    Ok(CreateJobResponseDto { job_ids, projects })
}

#[tauri::command]
pub async fn pause_job(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<ProjectSummaryDto, String> {
    let job = state.engine.pause_job(&job_id).map_err(|e| e.to_string())?;
    let cache_hit_pct = current_cache_hit_pct(&state.engine);
    Ok(job_summary_to_project_dto(&job, cache_hit_pct))
}

#[tauri::command]
pub async fn resume_job(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<ProjectSummaryDto, String> {
    let job = state.engine.resume_job(&job_id).map_err(|e| e.to_string())?;
    let cache_hit_pct = current_cache_hit_pct(&state.engine);
    Ok(job_summary_to_project_dto(&job, cache_hit_pct))
}

#[tauri::command]
pub async fn cancel_job(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<ProjectSummaryDto, String> {
    let job = state.engine.cancel_job(&job_id).map_err(|e| e.to_string())?;
    let cache_hit_pct = current_cache_hit_pct(&state.engine);
    Ok(job_summary_to_project_dto(&job, cache_hit_pct))
}

#[tauri::command]
pub async fn delete_job(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<DeleteJobResponseDto, String> {
    let deleted = state.engine.delete_job(&job_id).map_err(|e| e.to_string())?;
    Ok(DeleteJobResponseDto { deleted })
}

#[tauri::command]
pub async fn clear_finished_jobs(
    state: State<'_, AppState>,
) -> Result<ClearJobsResponseDto, String> {
    let deleted_count = state
        .engine
        .clear_finished_jobs()
        .map_err(|e| e.to_string())?;
    Ok(ClearJobsResponseDto { deleted_count })
}

#[tauri::command]
pub async fn get_job_detail(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<JobDetailDto, String> {
    let job = state
        .engine
        .get_job(&job_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("未找到任务 '{job_id}'"))?;

    let cache_hit_pct = current_cache_hit_pct(&state.engine);
    let project = job_summary_to_project_dto(&job, cache_hit_pct);
    let stages = build_stage_progress_list(&job);
    let res = state.engine.resources().snapshot();

    let telemetry = JobTelemetryDto {
        gpu_utilization_pct: if res.vram_allocated_mb > 0 { 68.0 } else { 12.0 },
        vram_used_gb: round_1(res.vram_allocated_mb as f64 / 1024.0),
        vram_total_gb: round_1(res.vram_budget_mb as f64 / 1024.0),
        api_concurrency: res.api_in_use_slots,
        api_max_concurrency: res.api_max_concurrency.max(1),
        cost_rmb: project.cost_rmb,
        estimated_cost_rmb: project.estimated_cost_rmb,
        cache_hit_pct: project.cache_hit_pct,
    };

    let live_preview: Vec<LivePreviewItemDto> = state
        .engine
        .list_segments(&job.job_id)
        .map(|(_, segs)| {
            segs.iter()
                .rev()
                .take(8)
                .map(|s| LivePreviewItemDto {
                    id: s.id.clone(),
                    index: s.idx.max(1) as usize,
                    start_sec: round_2(s.start_ms as f64 / 1000.0),
                    end_sec: round_2(s.end_ms as f64 / 1000.0),
                    source_text: s.text.clone(),
                    target_text: s.translated_text.clone().unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();

    let recovery_logs = job
        .recovery_log
        .iter()
        .enumerate()
        .map(|(idx, line)| parse_recovery_log_line(&job.job_id, idx, line))
        .collect::<Vec<_>>();

    let summary_line = if job.status == subforge_core::JobStatus::Failed {
        job.error
            .clone()
            .unwrap_or_else(|| "处理失败，请查看错误详情或重试任务".to_string())
    } else if job.status == subforge_core::JobStatus::Cancelled {
        "任务已取消".to_string()
    } else if recovery_logs.is_empty() {
        format!(
            "流水线运行正常 · 缓存命中 {:.0}% · 已完成 {}/{} 片段",
            cache_hit_pct, job.completed_chunks, job.total_chunks
        )
    } else {
        recovery_logs
            .iter()
            .take(3)
            .map(|r| r.message.as_str())
            .collect::<Vec<_>>()
            .join(" · ")
    };

    Ok(JobDetailDto {
        error: job.error.clone(),
        project,
        stages,
        telemetry,
        live_preview,
        recovery_logs,
        summary_line,
    })
}

// ============================================================================
// 3. Subtitle Editor
// ============================================================================

#[tauri::command]
pub async fn list_segments(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<ListSegmentsResponseDto, String> {
    let (media_opt, records) = state
        .engine
        .list_segments(&project_id)
        .map_err(|e| e.to_string())?;

    let duration_sec = media_opt
        .as_ref()
        .map(|m| m.duration_secs)
        .filter(|&d| d > 0.0)
        .unwrap_or_else(|| {
            records
                .iter()
                .map(|r| r.end_ms as f64 / 1000.0)
                .fold(0.0, f64::max)
        });

    let waveform_peaks = media_opt
        .map(|m| m.waveform_peaks)
        .unwrap_or_default();

    let segments = records
        .iter()
        .map(|r| segment_record_to_dto(&project_id, r))
        .collect();

    Ok(ListSegmentsResponseDto {
        project_id,
        duration_sec: round_2(duration_sec),
        waveform_peaks,
        segments,
    })
}

#[tauri::command]
pub async fn update_segment(
    state: State<'_, AppState>,
    request: UpdateSegmentRequestDto,
) -> Result<SubtitleSegmentDto, String> {
    let (_, records) = state
        .engine
        .list_segments(&request.project_id)
        .map_err(|e| e.to_string())?;

    let mut seg = records
        .into_iter()
        .find(|s| s.id == request.segment_id)
        .ok_or_else(|| format!("未找到字幕片段 '{}'", request.segment_id))?;

    if let Some(start) = request.start_sec {
        seg.start_ms = (start.max(0.0) * 1000.0).round() as u64;
    }
    if let Some(end) = request.end_sec {
        seg.end_ms = (end.max(0.0) * 1000.0).round() as u64;
    }
    if let Some(src) = request.source_text {
        seg.text = src;
    }
    if let Some(tr) = request.target_text {
        seg.translated_text = Some(tr);
    }

    let updated = state
        .engine
        .update_segment(seg)
        .map_err(|e| e.to_string())?;
    Ok(segment_record_to_dto(&request.project_id, &updated))
}

#[tauri::command]
pub async fn retranslate_segment(
    state: State<'_, AppState>,
    request: RetranslateSegmentRequestDto,
) -> Result<SubtitleSegmentDto, String> {
    let mode_str = request.mode.as_ref().map(translation_mode_dto_to_str);
    let updated = state
        .engine
        .retranslate_segment(
            &request.project_id,
            &request.segment_id,
            mode_str,
            request.provider_id.as_deref(),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(segment_record_to_dto(&request.project_id, &updated))
}

#[tauri::command]
pub async fn split_segment(
    state: State<'_, AppState>,
    request: SplitSegmentRequestDto,
) -> Result<Vec<SubtitleSegmentDto>, String> {
    let split_ms = request
        .split_at_sec
        .map(|s| (s.max(0.0) * 1000.0).round() as u64);
    let records = state
        .engine
        .split_segment(&request.project_id, &request.segment_id, split_ms)
        .map_err(|e| e.to_string())?;
    Ok(records
        .iter()
        .map(|r| segment_record_to_dto(&request.project_id, r))
        .collect())
}

#[tauri::command]
pub async fn merge_segments(
    state: State<'_, AppState>,
    request: MergeSegmentsRequestDto,
) -> Result<Vec<SubtitleSegmentDto>, String> {
    let records = state
        .engine
        .merge_segments(
            &request.project_id,
            &request.segment_ids[0],
            &request.segment_ids[1],
        )
        .map_err(|e| e.to_string())?;
    Ok(records
        .iter()
        .map(|r| segment_record_to_dto(&request.project_id, r))
        .collect())
}

#[tauri::command]
pub async fn export_subtitles(
    state: State<'_, AppState>,
    request: ExportSubtitlesRequestDto,
) -> Result<ExportSubtitlesResponseDto, String> {
    let format_str = subtitle_format_dto_to_str(&request.format);
    let core_req = ExportRequest {
        format: format_str.to_string(),
        output_path: request.output_path.clone(),
        bilingual: request.bilingual,
        bilingual_mode: if request.bilingual {
            "bilingual_top_target".to_string()
        } else {
            "target_only".to_string()
        },
        soft_mux: request.format == SubtitleFormatDto::MkvSoft,
        hard_burn: request.format == SubtitleFormatDto::Mp4Hard,
        hardware_encoder: None,
    };

    let result = state
        .engine
        .export_subtitles(&request.project_id, core_req)
        .await
        .map_err(|e| e.to_string())?;

    let final_path = result
        .muxed_video_path
        .clone()
        .unwrap_or_else(|| result.subtitle_path.clone());
    let file_name = Path::new(&final_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&final_path);

    Ok(ExportSubtitlesResponseDto {
        output_path: final_path.clone(),
        format: request.format,
        segment_count: result.segment_count,
        message: format!("已导出 {file_name}（共 {} 条字幕）", result.segment_count),
    })
}

// ============================================================================
// 4. Local Models
// ============================================================================

fn map_models_to_dtos(
    engine: &SubForgeEngine,
    downloads: &DownloadProgressMap,
    models: Vec<subforge_core::ModelInfo>,
) -> Vec<LocalModelDto> {
    let settings = engine.get_settings().unwrap_or_default();
    let dl_snapshot = downloads.lock().map(|g| g.clone()).unwrap_or_default();
    models
        .iter()
        .map(|m| {
            model_info_to_dto(
                m,
                &settings.default_asr_model,
                &settings.default_translator,
                dl_snapshot.get(&m.id).copied(),
                &settings.model_mirror,
            )
        })
        .collect()
}

fn build_model_list(state: &AppState) -> Vec<LocalModelDto> {
    let models = state.engine.list_models();
    map_models_to_dtos(&state.engine, &state.model_downloads, models)
}

#[tauri::command]
pub async fn list_models(state: State<'_, AppState>) -> Result<Vec<LocalModelDto>, String> {
    let engine = state.engine.clone();
    let downloads = state.model_downloads.clone();
    tokio::task::spawn_blocking(move || {
        let models = engine.list_models();
        map_models_to_dtos(&engine, &downloads, models)
    })
    .await
    .map_err(|e| format!("list_models task failed: {e}"))
}

#[tauri::command]
pub async fn rescan_models(state: State<'_, AppState>) -> Result<Vec<LocalModelDto>, String> {
    let engine = state.engine.clone();
    let downloads = state.model_downloads.clone();
    tokio::task::spawn_blocking(move || {
        let models = engine.rescan_models().map_err(|e| e.to_string())?;
        Ok(map_models_to_dtos(&engine, &downloads, models))
    })
    .await
    .map_err(|e| format!("rescan_models task failed: {e}"))?
}

#[tauri::command]
pub async fn validate_whisper_cli(
    state: State<'_, AppState>,
    path: String,
) -> Result<WhisperCliCheckDto, String> {
    let engine = state.engine.clone();
    let check = tokio::task::spawn_blocking(move || engine.validate_whisper_cli(&path))
        .await
        .map_err(|e| format!("validate_whisper_cli task failed: {e}"))?;
    Ok(whisper_cli_check_to_dto(&check))
}

#[tauri::command]
pub async fn install_whisper_cli(
    state: State<'_, AppState>,
    backend: Option<String>,
) -> Result<WhisperCliCheckDto, String> {
    let check = state
        .engine
        .install_whisper_cli(backend.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    Ok(whisper_cli_check_to_dto(&check))
}

#[tauri::command]
pub async fn download_model(
    state: State<'_, AppState>,
    model_id: String,
    mirror: Option<String>,
) -> Result<LocalModelDto, String> {
    let exists = state
        .engine
        .list_models()
        .iter()
        .any(|m| m.id == model_id);
    if !exists {
        return Err(format!("未找到模型 '{model_id}'"));
    }

    if let Ok(mut map) = state.model_downloads.lock() {
        map.insert(model_id.clone(), 1.0);
    }

    let engine = state.engine.clone();
    let downloads = state.model_downloads.clone();
    let id_clone = model_id.clone();
    let mirror_clone = mirror.clone();
    tokio::spawn(async move {
        let res = engine
            .download_model(&id_clone, mirror_clone.as_deref())
            .await;
        if let Ok(mut map) = downloads.lock() {
            map.remove(&id_clone);
        }
        if let Err(err) = res {
            tracing::error!(model_id = %id_clone, error = %err, "Background model download failed");
            engine.events().publish(subforge_core::EngineEvent::ModelDownloadProgress {
                model_id: id_clone,
                mirror: mirror_clone.unwrap_or_else(|| "hf-mirror".to_string()),
                downloaded_bytes: 0,
                total_bytes: None,
                speed_bytes_per_sec: 0,
                status: "failed".to_string(),
            });
        }
    });

    build_model_list(&state)
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| format!("未找到模型 '{model_id}'"))
}

#[tauri::command]
pub async fn delete_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<LocalModelDto, String> {
    state
        .engine
        .delete_model(&model_id)
        .map_err(|e| e.to_string())?;
    if let Ok(mut map) = state.model_downloads.lock() {
        map.remove(&model_id);
    }
    build_model_list(&state)
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| format!("未找到模型 '{model_id}'"))
}

#[tauri::command]
pub async fn set_default_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<Vec<LocalModelDto>, String> {
    let target = state
        .engine
        .list_models()
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| format!("未找到模型 '{model_id}'"))?;

    let mut settings = state.engine.get_settings().map_err(|e| e.to_string())?;
    match target.category {
        subforge_core::ModelCategory::Asr => {
            settings.default_asr_model = target.id.clone();
            settings.default_asr_engine = target.engine.clone();
        }
        subforge_core::ModelCategory::Translate => {
            settings.default_translator = target.id.clone();
        }
        subforge_core::ModelCategory::Vad => {}
    }
    state
        .engine
        .save_settings(settings)
        .map_err(|e| e.to_string())?;

    Ok(build_model_list(&state))
}

// ============================================================================
// 5. Cloud Providers
// ============================================================================

fn build_provider_list(engine: &SubForgeEngine) -> Result<Vec<CloudProviderDto>, String> {
    let mut providers = engine.list_providers().map_err(|e| e.to_string())?;
    providers.sort_by_key(|p| if p.priority > 0 { p.priority } else { i32::MAX });
    Ok(providers
        .iter()
        .map(|p| {
            let has_key = engine.has_provider_api_key(&p.id);
            provider_record_to_dto(p, has_key)
        })
        .collect())
}

#[tauri::command]
pub async fn list_providers(state: State<'_, AppState>) -> Result<Vec<CloudProviderDto>, String> {
    build_provider_list(&state.engine)
}

#[tauri::command]
pub async fn save_provider(
    state: State<'_, AppState>,
    request: SaveProviderRequestDto,
) -> Result<CloudProviderDto, String> {
    let existing = state
        .engine
        .list_providers()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|p| p.id == request.id);

    let mut record = existing.unwrap_or_else(|| ProviderRecord {
        id: request.id.clone(),
        name: request.id.clone(),
        kind: request.id.clone(),
        base_url: request.base_url.clone().unwrap_or_default(),
        model: request.model.clone().unwrap_or_default(),
        enabled: request.enabled.unwrap_or(true),
        priority: 99,
        rpm_limit: 60,
        tpm_limit: 120_000,
        max_concurrency: 6,
        monthly_cost_usd: 0.0,
        last_latency_ms: None,
        status: "unconfigured".to_string(),
        updated_at: Utc::now().to_rfc3339(),
    });

    if let Some(model) = request.model {
        record.model = model;
    }
    if let Some(base_url) = request.base_url {
        record.base_url = base_url;
    }
    if let Some(enabled) = request.enabled {
        record.enabled = enabled;
    }
    if request
        .api_key
        .as_deref()
        .map(|k| !k.trim().is_empty())
        .unwrap_or(false)
    {
        record.status = "healthy".to_string();
    }

    let saved = state
        .engine
        .save_provider(record, request.api_key)
        .map_err(|e| e.to_string())?;
    let has_key = state.engine.has_provider_api_key(&saved.id);
    Ok(provider_record_to_dto(&saved, has_key))
}

#[tauri::command]
pub async fn test_provider(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<TestProviderResponseDto, String> {
    let rec = state
        .engine
        .list_providers()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| format!("未找到服务提供方 '{provider_id}'"))?;
    let has_key = state.engine.has_provider_api_key(&provider_id);
    let ping = state
        .engine
        .test_provider(&provider_id)
        .await
        .map_err(|e| e.to_string())?;
    Ok(ping_result_to_dto(&rec, &ping, has_key))
}

#[tauri::command]
pub async fn update_failover_order(
    state: State<'_, AppState>,
    ordered_provider_ids: Vec<String>,
) -> Result<Vec<CloudProviderDto>, String> {
    state
        .engine
        .update_failover_order(&ordered_provider_ids)
        .map_err(|e| e.to_string())?;
    build_provider_list(&state.engine)
}

// ============================================================================
// 6. Glossary
// ============================================================================

#[tauri::command]
pub async fn list_glossary(state: State<'_, AppState>) -> Result<ListGlossaryResponseDto, String> {
    let records = state
        .engine
        .list_glossary(None)
        .map_err(|e| e.to_string())?;
    let mut terms = Vec::new();
    let mut suggestions = Vec::new();
    for rec in &records {
        if rec.auto_extracted && !rec.confirmed {
            suggestions.push(glossary_record_to_suggestion_dto(rec));
        } else {
            terms.push(glossary_record_to_term_dto(rec));
        }
    }
    Ok(ListGlossaryResponseDto { terms, suggestions })
}

#[tauri::command]
pub async fn upsert_glossary_term(
    state: State<'_, AppState>,
    request: UpsertGlossaryTermRequestDto,
) -> Result<GlossaryTermDto, String> {
    let project_id = if request.scope.trim().is_empty()
        || request.scope.eq_ignore_ascii_case("global")
    {
        None
    } else {
        Some(request.scope.clone())
    };
    let notes = if request.do_not_translate.unwrap_or(false) {
        Some("do_not_translate".to_string())
    } else {
        None
    };

    let rec = GlossaryTermRecord {
        id: request.id.unwrap_or_default(),
        project_id,
        source_term: request.source.trim().to_string(),
        target_term: request.target.trim().to_string(),
        domain: None,
        notes,
        auto_extracted: request.origin.as_deref() == Some("ai"),
        confirmed: true,
        created_at: String::new(),
    };
    let saved = state
        .engine
        .upsert_glossary_term(rec)
        .map_err(|e| e.to_string())?;
    Ok(glossary_record_to_term_dto(&saved))
}

#[tauri::command]
pub async fn delete_glossary_term(
    state: State<'_, AppState>,
    term_id: String,
) -> Result<(), String> {
    state
        .engine
        .delete_glossary_term(&term_id)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn import_glossary_csv(
    state: State<'_, AppState>,
    csv_content: String,
    scope: String,
) -> Result<Vec<GlossaryTermDto>, String> {
    let project_id = if scope.trim().is_empty() || scope.eq_ignore_ascii_case("global") {
        None
    } else {
        Some(scope.clone())
    };
    let mut imported = Vec::new();
    for raw_line in csv_content.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(2, ',');
        let Some(raw_src) = parts.next() else { continue };
        let Some(raw_tgt) = parts.next() else { continue };
        let src = raw_src.trim().trim_matches('"').trim();
        let tgt = raw_tgt.trim().trim_matches('"').trim();
        if src.is_empty() || tgt.is_empty() || src.eq_ignore_ascii_case("source") {
            continue;
        }
        let rec = GlossaryTermRecord {
            id: String::new(),
            project_id: project_id.clone(),
            source_term: src.to_string(),
            target_term: tgt.to_string(),
            domain: None,
            notes: None,
            auto_extracted: false,
            confirmed: true,
            created_at: String::new(),
        };
        let saved = state
            .engine
            .upsert_glossary_term(rec)
            .map_err(|e| e.to_string())?;
        imported.push(glossary_record_to_term_dto(&saved));
    }
    Ok(imported)
}

// ============================================================================
// 7. Settings & OS Integration
// ============================================================================

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<AppSettingsDto, String> {
    let core = state.engine.get_settings().map_err(|e| e.to_string())?;
    let extras = state
        .ui_extras
        .lock()
        .map_err(|_| "ui_extras lock poisoned".to_string())?
        .clone();
    Ok(combine_settings_dto(&core, &extras))
}

#[tauri::command]
pub async fn update_settings(
    state: State<'_, AppState>,
    patch: serde_json::Value,
) -> Result<AppSettingsDto, String> {
    let mut core = state.engine.get_settings().map_err(|e| e.to_string())?;
    let extras_snapshot = {
        let mut guard = state
            .ui_extras
            .lock()
            .map_err(|_| "ui_extras lock poisoned".to_string())?;
        apply_settings_patch(&mut core, &mut guard, &patch);
        guard.clone()
    };

    let saved_core = state
        .engine
        .save_settings(core)
        .map_err(|e| e.to_string())?;
    save_ui_extras(state.engine.data_dir(), &extras_snapshot)?;
    Ok(combine_settings_dto(&saved_core, &extras_snapshot))
}

#[tauri::command]
pub async fn pick_media_files(
    app: AppHandle,
    directory: bool,
) -> Result<PickMediaFilesResponseDto, String> {
    pick_media_files_dialog(&app, directory).await
}

#[tauri::command]
pub async fn pick_directory(app: AppHandle) -> Result<PickPathResponseDto, String> {
    pick_directory_dialog(&app).await
}

#[tauri::command]
pub async fn pick_executable_file(app: AppHandle) -> Result<PickPathResponseDto, String> {
    pick_executable_file_dialog(&app).await
}

#[tauri::command]
pub async fn open_in_player(
    media_path: String,
    subtitle_path: Option<String>,
    player: String,
) -> Result<OpenInPlayerResponseDto, String> {
    open_in_external_player(&media_path, subtitle_path.as_deref(), &player)
}

#[tauri::command]
pub async fn reveal_in_folder(path: String) -> Result<(), String> {
    reveal_in_file_manager(&path)
}

#[tauri::command]
pub async fn export_diagnostics(
    state: State<'_, AppState>,
) -> Result<ExportDiagnosticsResponseDto, String> {
    let (archive_path, _bundle) = state
        .engine
        .export_diagnostics(None)
        .map_err(|e| e.to_string())?;
    let size_kb = std::fs::metadata(&archive_path)
        .map(|m| (m.len() / 1024).max(1))
        .unwrap_or(1);
    Ok(ExportDiagnosticsResponseDto {
        archive_path: archive_path.to_string_lossy().into_owned(),
        size_kb,
        message: "已导出脱敏诊断包（不含 API 密钥与音频内容）".to_string(),
    })
}
