//! Event bridge forwarding `subforge-core` `EngineEvent`s to the Tauri frontend (`engine:event`)
//! with clean throttling for high-frequency progress/telemetry/download updates while delivering
//! state transitions and recovery logs immediately.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use subforge_core::{EngineEvent, JobStage, StageStatus, SubForgeEngine};
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast::error::RecvError;

use crate::adapters::{extract_five_stages, round_1, round_2, round_3, USD_TO_RMB};
use crate::types::{
    FrontendEngineEvent, JobStatusDto, LivePreviewItemDto, ModelStatusDto, RecoveryKindDto,
    RecoveryLogEntryDto,
};

/// Tauri event channel name consumed by `apps/desktop/src/lib/bridge.ts`.
pub const ENGINE_EVENT_CHANNEL: &str = "engine:event";

/// Minimum interval between high-frequency progress/telemetry emissions per throttle key.
pub const DEFAULT_THROTTLE_INTERVAL: Duration = Duration::from_millis(60);

/// Simple per-key throttle helper used so high-frequency events (like progress and GPU telemetry)
/// do not flood the Tauri IPC channel while state-transition events pass immediately.
#[derive(Debug)]
pub struct EventThrottler {
    interval: Duration,
    last_emitted: HashMap<String, Instant>,
}

impl EventThrottler {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last_emitted: HashMap::new(),
        }
    }

    /// Returns `true` if the event for `key` should be emitted now, updating its timestamp.
    pub fn should_emit(&mut self, key: &str, now: Instant) -> bool {
        match self.last_emitted.get(key) {
            Some(&prev) if now.duration_since(prev) < self.interval => false,
            _ => {
                self.last_emitted.insert(key.to_string(), now);
                true
            }
        }
    }

    /// Clears throttle state for a key (e.g., when a job completes or fails).
    pub fn clear(&mut self, key: &str) {
        self.last_emitted.remove(key);
    }
}

/// Shared live model-download tracker so `list_models` reflects active downloads accurately.
pub type DownloadProgressMap = Arc<Mutex<HashMap<String, f64>>>;

/// Spawns the background Tokio task that consumes `engine.subscribe()` and emits
/// `FrontendEngineEvent`s on the `engine:event` Tauri channel.
pub fn spawn_engine_event_bridge(
    app: AppHandle,
    engine: SubForgeEngine,
    downloads: DownloadProgressMap,
) {
    tauri::async_runtime::spawn(async move {
        let mut rx = engine.subscribe();
        let mut throttler = EventThrottler::new(DEFAULT_THROTTLE_INTERVAL);
        let mut stage_cache: HashMap<String, [f64; 5]> = HashMap::new();

        loop {
            match rx.recv().await {
                Ok(event) => {
                    let now = Instant::now();
                    handle_core_event(
                        &app,
                        &engine,
                        &downloads,
                        &mut throttler,
                        &mut stage_cache,
                        event,
                        now,
                    );
                }
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "Tauri event bridge lagged behind engine broadcast");
                }
                Err(RecvError::Closed) => {
                    tracing::info!("SubForge engine event bus closed; stopping Tauri bridge");
                    break;
                }
            }
        }
    });
}

fn emit_frontend(app: &AppHandle, event: &FrontendEngineEvent) {
    if let Err(err) = app.emit(ENGINE_EVENT_CHANNEL, event) {
        tracing::debug!(error = %err, "Failed to emit engine:event to webview");
    }
}

fn stage_index(stage: JobStage) -> usize {
    match stage {
        JobStage::Probe | JobStage::Extract | JobStage::Vad => 0,
        JobStage::Asr | JobStage::Align => 1,
        JobStage::Translate => 2,
        JobStage::Layout | JobStage::Qa => 3,
        JobStage::Export => 4,
    }
}

fn handle_core_event(
    app: &AppHandle,
    engine: &SubForgeEngine,
    downloads: &DownloadProgressMap,
    throttler: &mut EventThrottler,
    stage_cache: &mut HashMap<String, [f64; 5]>,
    event: EngineEvent,
    now: Instant,
) {
    match event {
        EngineEvent::JobProgress {
            job_id,
            stage,
            progress,
            completed_chunks,
            total_chunks,
            realtime_factor,
            eta_seconds,
            cost_usd,
            ..
        } => {
            let pct = if progress <= 1.0 {
                (progress as f64 * 100.0).clamp(0.0, 100.0).round()
            } else {
                (progress as f64).clamp(0.0, 100.0).round()
            };

            let key = format!("progress:{job_id}");
            if pct < 100.0 && !throttler.should_emit(&key, now) {
                return;
            }

            let job_opt = engine.get_job(&job_id).ok().flatten();
            let stages = if let Some(ref job) = job_opt {
                let s = extract_five_stages(&job.stage_progress, job.status);
                stage_cache.insert(job_id.clone(), s);
                s
            } else {
                let entry = stage_cache.entry(job_id.clone()).or_insert([0.0; 5]);
                let idx = stage_index(stage);
                if total_chunks > 0 {
                    entry[idx] = ((completed_chunks as f64 / total_chunks as f64) * 100.0)
                        .clamp(0.0, 100.0)
                        .round();
                }
                *entry
            };

            let segment_count = job_opt.as_ref().map(|j| j.segment_count).unwrap_or(0);
            let completed_segments = if total_chunks > 0 {
                (segment_count * completed_chunks) / total_chunks.max(1)
            } else {
                segment_count
            };

            emit_frontend(
                app,
                &FrontendEngineEvent::JobProgress {
                    job_id,
                    progress: pct,
                    stages,
                    speed_multiplier: round_1(realtime_factor as f64),
                    eta_sec: eta_seconds.map(round_1),
                    completed_segments,
                    segment_count,
                    cost_rmb: round_3(cost_usd * USD_TO_RMB),
                },
            );
        }

        EngineEvent::StageUpdate {
            job_id,
            stage,
            status,
            progress,
            ..
        } => {
            let entry = stage_cache.entry(job_id.clone()).or_insert([0.0; 5]);
            let idx = stage_index(stage);
            if matches!(stage, JobStage::Probe) && matches!(status, StageStatus::Running) {
                emit_frontend(
                    app,
                    &FrontendEngineEvent::JobStatus {
                        job_id: job_id.clone(),
                        status: JobStatusDto::Running,
                        error: None,
                        message: None,
                    },
                );
            }
            let stage_pct = match status {
                StageStatus::Completed | StageStatus::Skipped => 100.0,
                _ => {
                    let p = progress as f64;
                    (if p <= 1.0 { p * 100.0 } else { p })
                        .clamp(0.0, 100.0)
                        .round()
                }
            };
            entry[idx] = stage_pct.max(entry[idx]);

            let is_terminal = matches!(
                status,
                StageStatus::Completed | StageStatus::Failed | StageStatus::Skipped
            );
            let key = format!("stage:{job_id}");
            if !is_terminal && !throttler.should_emit(&key, now) {
                return;
            }

            let stages = *entry;
            let job_opt = engine.get_job(&job_id).ok().flatten();
            let total_pct = job_opt
                .as_ref()
                .map(|j| {
                    let p = j.progress as f64;
                    (if p <= 1.0 { p * 100.0 } else { p })
                        .clamp(0.0, 100.0)
                        .round()
                })
                .unwrap_or_else(|| {
                    (stages[0] * 0.1
                        + stages[1] * 0.4
                        + stages[2] * 0.35
                        + stages[3] * 0.1
                        + stages[4] * 0.05)
                        .round()
                });

            emit_frontend(
                app,
                &FrontendEngineEvent::JobProgress {
                    job_id,
                    progress: total_pct,
                    stages,
                    speed_multiplier: job_opt
                        .as_ref()
                        .map(|j| round_1(j.realtime_factor as f64))
                        .unwrap_or(0.0),
                    eta_sec: job_opt.as_ref().and_then(|j| j.eta_seconds.map(round_1)),
                    completed_segments: job_opt.as_ref().map(|j| j.segment_count).unwrap_or(0),
                    segment_count: job_opt.as_ref().map(|j| j.segment_count).unwrap_or(0),
                    cost_rmb: job_opt
                        .as_ref()
                        .map(|j| round_3(j.cost_usd * USD_TO_RMB))
                        .unwrap_or(0.0),
                },
            );
        }

        EngineEvent::SubtitleReady {
            job_id, segments, ..
        } => {
            // Stream up to the 3 most recent segments in this chunk so the live preview stays crisp.
            for seg in segments.iter().rev().take(3).rev() {
                emit_frontend(
                    app,
                    &FrontendEngineEvent::SegmentPreview {
                        job_id: job_id.clone(),
                        segment: LivePreviewItemDto {
                            id: seg.id.clone(),
                            index: seg.idx.max(1) as usize,
                            start_sec: round_2(seg.start_ms as f64 / 1000.0),
                            end_sec: round_2(seg.end_ms as f64 / 1000.0),
                            source_text: seg.text.clone(),
                            target_text: seg.translated_text.clone().unwrap_or_default(),
                        },
                    },
                );
            }
        }

        EngineEvent::TelemetryUpdate {
            gpu_util_pct,
            vram_used_mb,
            vram_total_mb,
            active_api_concurrency,
            max_api_concurrency,
            ..
        } => {
            if !throttler.should_emit("telemetry", now) {
                return;
            }
            emit_frontend(
                app,
                &FrontendEngineEvent::Telemetry {
                    gpu_utilization_pct: round_1(gpu_util_pct as f64),
                    vram_used_gb: round_1(vram_used_mb as f64 / 1024.0),
                    vram_total_gb: round_1(vram_total_mb as f64 / 1024.0),
                    api_concurrency: active_api_concurrency,
                    api_max_concurrency: max_api_concurrency.max(1),
                },
            );
        }

        EngineEvent::RecoveryNotice {
            job_id,
            kind,
            message,
            action_taken,
            timestamp,
            ..
        } => {
            let lower = kind.to_ascii_lowercase();
            let mapped_kind = if lower.contains("hallucination") {
                RecoveryKindDto::Hallucination
            } else if lower.contains("rate") || lower.contains("429") {
                RecoveryKindDto::RateLimit
            } else if lower.contains("failover") {
                RecoveryKindDto::Failover
            } else if lower.contains("oom") || lower.contains("vram") {
                RecoveryKindDto::Oom
            } else {
                RecoveryKindDto::Vad
            };
            let full_message = if action_taken.trim().is_empty() {
                message
            } else {
                format!("{message} — {action_taken}")
            };
            emit_frontend(
                app,
                &FrontendEngineEvent::RecoveryLog {
                    job_id: job_id.clone(),
                    entry: RecoveryLogEntryDto {
                        id: format!("rec-{job_id}-{}", now.elapsed().as_nanos()),
                        timestamp,
                        kind: mapped_kind,
                        message: full_message,
                    },
                },
            );
        }

        EngineEvent::JobCompleted {
            job_id,
            segment_count,
            cost_usd,
            ..
        } => {
            throttler.clear(&format!("progress:{job_id}"));
            throttler.clear(&format!("stage:{job_id}"));
            stage_cache.remove(&job_id);

            emit_frontend(
                app,
                &FrontendEngineEvent::JobProgress {
                    job_id: job_id.clone(),
                    progress: 100.0,
                    stages: [100.0, 100.0, 100.0, 100.0, 100.0],
                    speed_multiplier: engine
                        .get_job(&job_id)
                        .ok()
                        .flatten()
                        .map(|j| round_1(j.realtime_factor as f64))
                        .unwrap_or(0.0),
                    eta_sec: Some(0.0),
                    completed_segments: segment_count,
                    segment_count,
                    cost_rmb: round_3(cost_usd * USD_TO_RMB),
                },
            );
            emit_frontend(
                app,
                &FrontendEngineEvent::JobStatus {
                    job_id,
                    status: JobStatusDto::Completed,
                    error: None,
                    message: Some("处理完成，字幕已保存至视频同目录".to_string()),
                },
            );
        }

        EngineEvent::JobFailed { job_id, error, .. } => {
            throttler.clear(&format!("progress:{job_id}"));
            throttler.clear(&format!("stage:{job_id}"));
            stage_cache.remove(&job_id);

            emit_frontend(
                app,
                &FrontendEngineEvent::JobStatus {
                    job_id,
                    status: JobStatusDto::Failed,
                    error: Some(error.clone()),
                    message: Some(error),
                },
            );
        }

        EngineEvent::ModelDownloadProgress {
            model_id,
            downloaded_bytes,
            total_bytes,
            status,
            ..
        } => {
            let pct = match total_bytes {
                Some(total) if total > 0 => {
                    ((downloaded_bytes as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
                }
                _ if status.eq_ignore_ascii_case("completed") => 100.0,
                _ => 0.0,
            }
            .round();

            let mapped_status = match status.to_ascii_lowercase().as_str() {
                "completed" | "done" | "installed" => ModelStatusDto::Installed,
                "failed" | "error" | "cancelled" => ModelStatusDto::Available,
                _ => ModelStatusDto::Downloading,
            };

            if let Ok(mut map) = downloads.lock() {
                if mapped_status == ModelStatusDto::Downloading {
                    map.insert(model_id.clone(), pct);
                } else {
                    map.remove(&model_id);
                }
            }

            let key = format!("model:{model_id}");
            if mapped_status == ModelStatusDto::Downloading && !throttler.should_emit(&key, now) {
                return;
            }
            if mapped_status != ModelStatusDto::Downloading {
                throttler.clear(&key);
            }

            emit_frontend(
                app,
                &FrontendEngineEvent::ModelDownload {
                    model_id,
                    progress: pct,
                    status: mapped_status,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttler_rate_limits_same_key_and_allows_distinct_keys() {
        let mut throttler = EventThrottler::new(Duration::from_millis(50));
        let t0 = Instant::now();
        assert!(throttler.should_emit("job:1", t0));
        assert!(!throttler.should_emit("job:1", t0 + Duration::from_millis(10)));
        assert!(throttler.should_emit("job:2", t0 + Duration::from_millis(10)));
        assert!(throttler.should_emit("job:1", t0 + Duration::from_millis(60)));
        throttler.clear("job:1");
        assert!(throttler.should_emit("job:1", t0 + Duration::from_millis(61)));
    }
}
