use subforge_providers::ProviderError;
use thiserror::Error;

/// Errors produced by local or cloud ASR engines and hardware detection.
#[derive(Debug, Error)]
pub enum AsrError {
    #[error("ASR worker binary not found at '{0}'")]
    BinaryNotFound(String),

    #[error("ASR model file not found at '{0}'")]
    ModelNotFound(String),

    #[error("ASR worker process failed (exit={code:?}): {stderr}")]
    ProcessFailed { code: Option<i32>, stderr: String },

    #[error("ASR worker timed out ({kind}) after {timeout_ms}ms")]
    Timeout { kind: &'static str, timeout_ms: u64 },

    #[error("ASR worker ran out of GPU/system memory: {0}")]
    OutOfMemory(String),

    #[error("cloud ASR API error (HTTP {status}): {message}")]
    ApiError { status: u16, message: String },

    #[error("invalid ASR output: {0}")]
    InvalidOutput(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("provider error: {0}")]
    Provider(#[from] ProviderError),
}
