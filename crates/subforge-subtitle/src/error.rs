use thiserror::Error;

/// Error type for subtitle parsing, formatting, and processing operations.
#[derive(Debug, Error)]
pub enum SubtitleError {
    #[error("subtitle parse error: {0}")]
    ParseError(String),

    #[error("unsupported subtitle format: {0}")]
    UnsupportedFormat(String),

    #[error("invalid timestamp: {0}")]
    InvalidTimestamp(String),

    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, SubtitleError>;
