pub mod cache;
pub mod diagnostics;
pub mod engine;
pub mod error;
pub mod events;
pub mod models;
pub mod resource;
pub mod server;
pub mod storage;
pub mod types;

pub use cache::ContentCache;
pub use diagnostics::{export_diagnostics, DiagnosticBundle};
pub use engine::SubForgeEngine;
pub use error::{CoreError, CoreResult};
pub use events::{EngineEvent, EventBus};
pub use models::{
    extract_whisper_cli_zip, inspect_pe_subsystem, validate_whisper_cli, ModelCategory, ModelInfo,
    ModelManager, ModelMirror, WhisperCliCheck,
};
pub use resource::{ResourceLease, ResourceManager, ResourceRequirement, ResourceSnapshot};
pub use server::{LocalServer, DEFAULT_SERVER_ADDR};
pub use storage::{atomic_write_string, Storage};
pub use types::*;

// Re-export key sibling crate modules/types so `subforge-cli` and `apps/desktop/src-tauri`
// can consume them cleanly through `subforge-core`.
pub use subforge_asr::{
    GpuInfo, GpuVendor, HardwareDetector, HardwareInfo, HardwareRecommendation, HardwareReport,
};
pub use subforge_media::{AudioStreamInfo, MediaInfo, SubtitleStreamInfo, VideoStreamInfo};
pub use subforge_providers::{PingResult, ProviderKind};
pub use subforge_subtitle::{AssStyleConfig, BilingualMode, SubtitleFormat};
pub use subforge_translate::{StylePreset, TranslationMode};
