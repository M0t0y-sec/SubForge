use subforge_providers::ProviderError;
use thiserror::Error;

/// Errors emitted by the subtitle translation pipeline.
#[derive(Debug, Error)]
pub enum TranslateError {
    #[error("provider error: {0}")]
    Provider(#[from] ProviderError),

    #[error("JSON parse error: {0}")]
    JsonParse(String),

    #[error("translation batch validation failed: {0}")]
    ValidationFailed(String),

    #[error("MT API error (HTTP {status}): {message}")]
    ApiError { status: u16, message: String },

    #[error("invalid translation configuration: {0}")]
    InvalidConfig(String),
}
