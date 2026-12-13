use thiserror::Error;

/// Error type for FFmpeg/ffprobe invocation, audio decoding, VAD, and mux/burn operations.
#[derive(Debug, Error)]
pub enum MediaError {
    #[error("ffmpeg executable not found in PATH")]
    FfmpegNotFound,

    #[error("ffprobe executable not found in PATH")]
    FfprobeNotFound,

    #[error("media command `{cmd}` failed (status {status:?}): {stderr}")]
    CommandFailed {
        cmd: String,
        status: Option<i32>,
        stderr: String,
    },

    #[error("failed to parse media output: {0}")]
    ParseError(String),

    #[error("media file contains no audio stream")]
    NoAudioStream,

    #[error("stream index {0} not found")]
    StreamNotFound(usize),

    #[error("invalid media input: {0}")]
    InvalidInput(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, MediaError>;

pub(crate) fn map_spawn_error(tool: &str, err: std::io::Error) -> MediaError {
    if err.kind() == std::io::ErrorKind::NotFound {
        match tool {
            "ffprobe" => MediaError::FfprobeNotFound,
            _ => MediaError::FfmpegNotFound,
        }
    } else {
        MediaError::Io(err)
    }
}

/// Prevents Windows from flashing a console (CMD) window when spawning `ffmpeg`/`ffprobe`
/// from a GUI desktop application (`CREATE_NO_WINDOW = 0x0800_0000`).
pub(crate) fn hide_console_window(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}
