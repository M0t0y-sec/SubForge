use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::types::{JobStage, SegmentRecord, StageStatus};

/// Real-time engine events broadcast over tokio::sync::broadcast
/// and consumed by both Tauri frontend bridge and the LocalServer WebSocket stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineEvent {
    JobProgress {
        job_id: String,
        project_id: String,
        media_id: String,
        stage: JobStage,
        progress: f32,
        completed_chunks: usize,
        total_chunks: usize,
        realtime_factor: f32,
        eta_seconds: Option<f64>,
        cost_usd: f64,
        message: Option<String>,
    },
    StageUpdate {
        job_id: String,
        stage: JobStage,
        status: StageStatus,
        progress: f32,
        detail: Option<String>,
    },
    SubtitleReady {
        job_id: String,
        media_id: String,
        chunk_idx: i32,
        segments: Vec<SegmentRecord>,
        output_path: Option<String>,
    },
    TelemetryUpdate {
        gpu_name: String,
        gpu_util_pct: f32,
        vram_used_mb: u64,
        vram_total_mb: u64,
        active_api_concurrency: usize,
        max_api_concurrency: usize,
        cache_hit_rate: f64,
        cache_saved_usd: f64,
        total_cost_usd: f64,
        active_jobs: usize,
    },
    RecoveryNotice {
        job_id: String,
        media_id: String,
        kind: String,
        message: String,
        action_taken: String,
        timestamp: String,
    },
    JobCompleted {
        job_id: String,
        project_id: String,
        media_id: String,
        output_paths: Vec<String>,
        segment_count: usize,
        duration_secs: f64,
        cost_usd: f64,
    },
    JobFailed {
        job_id: String,
        project_id: String,
        media_id: String,
        error: String,
        recoverable: bool,
    },
    ModelDownloadProgress {
        model_id: String,
        mirror: String,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        speed_bytes_per_sec: u64,
        status: String,
    },
}

/// Broadcast event bus wrapping `tokio::sync::broadcast::Sender<EngineEvent>`.
#[derive(Clone)]
pub struct EventBus {
    sender: broadcast::Sender<EngineEvent>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(64));
        Self { sender }
    }

    pub fn publish(&self, event: EngineEvent) {
        let _ = self.sender.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.sender.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(512)
    }
}
