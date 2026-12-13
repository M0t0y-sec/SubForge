use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::error::{hide_console_window, map_spawn_error, MediaError, Result};

/// Video encoder preference for hard-burning subtitles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum HardwareEncoder {
    /// Automatically pick the best available hardware encoder (NVENC -> QSV -> AMF -> libx264).
    #[default]
    Auto,
    Nvenc,
    Qsv,
    Amf,
    Libx264,
}

impl HardwareEncoder {
    pub fn ffmpeg_codec_name(&self) -> &'static str {
        match self {
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Amf => "h264_amf",
            Self::Libx264 | Self::Auto => "libx264",
        }
    }
}

/// Options for lossless soft-subtitle muxing into MKV or MP4 containers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoftMuxOptions {
    /// ISO-639-2/1 language tag, e.g. `"zho"`, `"chi"`, `"eng"`.
    pub language: Option<String>,
    /// Display title for the subtitle track, e.g. `"SubForge Bilingual"`.
    pub title: Option<String>,
    /// Mark the muxed subtitle track as default disposition.
    pub set_default: bool,
}

impl Default for SoftMuxOptions {
    fn default() -> Self {
        Self {
            language: None,
            title: Some("SubForge".to_string()),
            set_default: true,
        }
    }
}

/// Options for hard-burning subtitles into the video stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardBurnOptions {
    pub encoder: HardwareEncoder,
    /// Constant Rate Factor (libx264) or Constant Quality (NVENC/QSV/AMF), typically 18–24.
    pub crf_or_cq: u8,
    /// Encoder speed preset (e.g. `"medium"`, `"fast"`, `"p4"`).
    pub preset: String,
    /// Optional ASS `force_style` override for SRT/VTT subtitles.
    pub force_style: Option<String>,
}

impl Default for HardBurnOptions {
    fn default() -> Self {
        Self {
            encoder: HardwareEncoder::Auto,
            crf_or_cq: 20,
            preset: "medium".to_string(),
            force_style: None,
        }
    }
}

/// Queries `ffmpeg -hide_banner -encoders` and returns the available H.264 encoders in priority order.
pub async fn detect_available_hw_encoders() -> Vec<HardwareEncoder> {
    let mut cmd = Command::new("ffmpeg");
    hide_console_window(&mut cmd);
    let output = cmd
        .args(["-hide_banner", "-encoders"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await;

    let Ok(out) = output else {
        return vec![HardwareEncoder::Libx264];
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut found = Vec::new();
    for enc in [
        HardwareEncoder::Nvenc,
        HardwareEncoder::Qsv,
        HardwareEncoder::Amf,
        HardwareEncoder::Libx264,
    ] {
        if text.contains(enc.ffmpeg_codec_name()) {
            found.push(enc);
        }
    }
    if found.is_empty() {
        found.push(HardwareEncoder::Libx264);
    }
    found
}

/// Muxes an external subtitle file into MKV or MP4 as a soft subtitle track using stream copy
/// (`-c:v copy -c:a copy`, zero video/audio re-encoding).
pub async fn mux_soft_subtitle(
    video_path: impl AsRef<Path>,
    subtitle_path: impl AsRef<Path>,
    output_path: impl AsRef<Path>,
    options: &SoftMuxOptions,
) -> Result<()> {
    let output_path = output_path.as_ref();
    let sub_path = subtitle_path.as_ref();

    let out_ext = output_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let sub_ext = sub_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let sub_codec = match out_ext.as_str() {
        "mp4" | "m4v" | "mov" => "mov_text",
        "mkv" | "mka" | "mks" => match sub_ext.as_str() {
            "ass" | "ssa" => "ass",
            "vtt" | "webvtt" => "webvtt",
            _ => "srt",
        },
        _ => "srt",
    };

    let mut cmd = Command::new("ffmpeg");
    hide_console_window(&mut cmd);
    cmd.args(["-v", "error", "-y", "-nostdin", "-i"])
        .arg(video_path.as_ref())
        .arg("-i")
        .arg(sub_path)
        .args([
            "-map",
            "0:v?",
            "-map",
            "0:a?",
            "-map",
            "1:0",
            "-c:v",
            "copy",
            "-c:a",
            "copy",
            "-c:s",
            sub_codec,
        ]);

    if let Some(ref lang) = options.language {
        if !lang.trim().is_empty() {
            cmd.args(["-metadata:s:s:0", &format!("language={}", lang.trim())]);
        }
    }
    if let Some(ref title) = options.title {
        if !title.trim().is_empty() {
            cmd.args(["-metadata:s:s:0", &format!("title={}", title.trim())]);
        }
    }
    if options.set_default {
        cmd.args(["-disposition:s:0", "default"]);
    }

    cmd.arg(output_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let output = cmd.output().await.map_err(|e| map_spawn_error("ffmpeg", e))?;
    if !output.status.success() {
        return Err(MediaError::CommandFailed {
            cmd: "ffmpeg".to_string(),
            status: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    Ok(())
}

/// Escapes a filesystem path for use inside an FFmpeg `subtitles=` / `ass=` filtergraph expression
/// (handles Windows backslashes, drive-letter colons, and quotes).
pub fn escape_ffmpeg_filter_path(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    s.replace(':', "\\:")
        .replace('\'', "\\'")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

/// Hard-burns subtitles into the video stream using the requested hardware encoder
/// (`NVENC`, `QSV`, `AMF`, or `libx264`). When `Auto` is selected, probes available encoders
/// and falls back cleanly to `libx264` if hardware initialization fails on the host.
///
/// Returns the [`HardwareEncoder`] that succeeded.
pub async fn burn_hard_subtitle(
    video_path: impl AsRef<Path>,
    subtitle_path: impl AsRef<Path>,
    output_path: impl AsRef<Path>,
    options: &HardBurnOptions,
) -> Result<HardwareEncoder> {
    let sub_path = subtitle_path.as_ref();
    let escaped = escape_ffmpeg_filter_path(sub_path);
    let is_ass = sub_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ass") || e.eq_ignore_ascii_case("ssa"));

    let vf = if is_ass {
        format!("ass='{escaped}'")
    } else if let Some(ref style) = options.force_style {
        format!("subtitles='{escaped}':force_style='{style}'")
    } else {
        format!("subtitles='{escaped}'")
    };

    let candidates: Vec<HardwareEncoder> = match options.encoder {
        HardwareEncoder::Auto => detect_available_hw_encoders().await,
        specific => vec![specific],
    };

    let mut last_err: Option<MediaError> = None;

    for enc in candidates {
        let mut cmd = Command::new("ffmpeg");
        hide_console_window(&mut cmd);
        cmd.args(["-v", "error", "-y", "-nostdin", "-i"])
            .arg(video_path.as_ref())
            .args(["-vf", &vf, "-c:a", "copy", "-c:v", enc.ffmpeg_codec_name()]);

        match enc {
            HardwareEncoder::Nvenc => {
                cmd.args([
                    "-rc",
                    "vbr",
                    "-cq",
                    &options.crf_or_cq.to_string(),
                    "-preset",
                    "p4",
                ]);
            }
            HardwareEncoder::Qsv => {
                cmd.args(["-global_quality", &options.crf_or_cq.to_string()]);
            }
            HardwareEncoder::Amf => {
                cmd.args([
                    "-rc",
                    "cqp",
                    "-qp_i",
                    &options.crf_or_cq.to_string(),
                    "-qp_p",
                    &options.crf_or_cq.to_string(),
                ]);
            }
            HardwareEncoder::Libx264 | HardwareEncoder::Auto => {
                cmd.args([
                    "-crf",
                    &options.crf_or_cq.to_string(),
                    "-preset",
                    &options.preset,
                    "-pix_fmt",
                    "yuv420p",
                ]);
            }
        }

        cmd.arg(output_path.as_ref())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let output = cmd.output().await.map_err(|e| map_spawn_error("ffmpeg", e))?;
        if output.status.success() {
            return Ok(enc);
        }

        last_err = Some(MediaError::CommandFailed {
            cmd: format!("ffmpeg ({})", enc.ffmpeg_codec_name()),
            status: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    Err(last_err.unwrap_or_else(|| {
        MediaError::InvalidInput("no available video encoder for hard-burn".to_string())
    }))
}
