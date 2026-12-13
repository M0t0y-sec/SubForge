use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::error::{hide_console_window, map_spawn_error, MediaError, Result};

/// Metadata for a video stream reported by `ffprobe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoStreamInfo {
    pub index: usize,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
    pub bit_rate: Option<u64>,
}

/// Metadata for an audio stream reported by `ffprobe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioStreamInfo {
    pub index: usize,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub language: Option<String>,
    pub title: Option<String>,
    pub bit_rate: Option<u64>,
}

/// Metadata for an embedded subtitle stream reported by `ffprobe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleStreamInfo {
    pub index: usize,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_text_based: bool,
}

/// Complete container & stream summary produced by [`probe_media`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub format_name: String,
    pub duration_ms: u64,
    pub size_bytes: u64,
    pub video_streams: Vec<VideoStreamInfo>,
    pub audio_streams: Vec<AudioStreamInfo>,
    pub subtitle_streams: Vec<SubtitleStreamInfo>,
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    #[serde(default)]
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    #[serde(default)]
    format_name: String,
    #[serde(default)]
    duration: Option<String>,
    #[serde(default)]
    size: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    index: usize,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    avg_frame_rate: Option<String>,
    #[serde(default)]
    r_frame_rate: Option<String>,
    #[serde(default)]
    sample_rate: Option<String>,
    #[serde(default)]
    channels: Option<u32>,
    #[serde(default)]
    bit_rate: Option<String>,
    #[serde(default)]
    duration: Option<String>,
    #[serde(default)]
    tags: HashMap<String, String>,
}

fn parse_fraction_fps(raw: Option<&str>) -> Option<f64> {
    let s = raw?.trim();
    if s.is_empty() || s == "0/0" {
        return None;
    }
    if let Some((num, den)) = s.split_once('/') {
        let n: f64 = num.parse().ok()?;
        let d: f64 = den.parse().ok()?;
        if d > 0.0 && n >= 0.0 {
            Some(n / d)
        } else {
            None
        }
    } else {
        s.parse::<f64>().ok()
    }
}

fn is_text_subtitle_codec(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text" | "text" | "ttml" | "sami"
    )
}

fn lookup_tag(tags: &HashMap<String, String>, key: &str) -> Option<String> {
    tags.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Probes a media file using `ffprobe` and returns container metadata plus all
/// video, audio, and embedded subtitle streams.
pub async fn probe_media(path: impl AsRef<Path>) -> Result<MediaInfo> {
    let path = path.as_ref();
    let mut cmd = Command::new("ffprobe");
    hide_console_window(&mut cmd);
    let output = cmd
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| map_spawn_error("ffprobe", e))?;

    if !output.status.success() {
        return Err(MediaError::CommandFailed {
            cmd: "ffprobe".to_string(),
            status: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    let parsed: FfprobeOutput = serde_json::from_slice(&output.stdout)
        .map_err(|e| MediaError::ParseError(format!("ffprobe JSON decode failed: {e}")))?;

    let mut video_streams = Vec::new();
    let mut audio_streams = Vec::new();
    let mut subtitle_streams = Vec::new();
    let mut max_stream_dur_ms: u64 = 0;

    for s in parsed.streams {
        if let Some(d) = s
            .duration
            .as_deref()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
        {
            max_stream_dur_ms = max_stream_dur_ms.max((d * 1000.0).round() as u64);
        }

        let bit_rate = s.bit_rate.as_deref().and_then(|v| v.parse::<u64>().ok());

        match s.codec_type.as_str() {
            "video" => {
                let fps = parse_fraction_fps(s.avg_frame_rate.as_deref())
                    .or_else(|| parse_fraction_fps(s.r_frame_rate.as_deref()));
                video_streams.push(VideoStreamInfo {
                    index: s.index,
                    codec: s.codec_name,
                    width: s.width.unwrap_or(0),
                    height: s.height.unwrap_or(0),
                    fps,
                    bit_rate,
                });
            }
            "audio" => {
                let sample_rate = s
                    .sample_rate
                    .as_deref()
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(0);
                audio_streams.push(AudioStreamInfo {
                    index: s.index,
                    codec: s.codec_name,
                    sample_rate,
                    channels: s.channels.unwrap_or(0),
                    language: lookup_tag(&s.tags, "language"),
                    title: lookup_tag(&s.tags, "title"),
                    bit_rate,
                });
            }
            "subtitle" => {
                let is_text_based = is_text_subtitle_codec(&s.codec_name);
                subtitle_streams.push(SubtitleStreamInfo {
                    index: s.index,
                    codec: s.codec_name,
                    language: lookup_tag(&s.tags, "language"),
                    title: lookup_tag(&s.tags, "title"),
                    is_text_based,
                });
            }
            _ => {}
        }
    }

    let format = parsed.format;
    let format_name = format
        .as_ref()
        .map(|f| f.format_name.clone())
        .unwrap_or_default();
    let duration_ms = format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|secs| (secs * 1000.0).round() as u64)
        .unwrap_or(max_stream_dur_ms);
    let size_bytes = format
        .as_ref()
        .and_then(|f| f.size.as_deref())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);

    Ok(MediaInfo {
        path: path.to_path_buf(),
        format_name,
        duration_ms,
        size_bytes,
        video_streams,
        audio_streams,
        subtitle_streams,
    })
}

/// Extracts an embedded text-based subtitle stream (by global stream `stream_index` from [`SubtitleStreamInfo`])
/// directly to a UTF-8 string via FFmpeg stdout pipe (no temporary file written to disk).
///
/// `format` accepts values such as `"srt"`, `"ass"`, or `"webvtt"`.
pub async fn extract_embedded_subtitle(
    media_path: impl AsRef<Path>,
    stream_index: usize,
    format: &str,
) -> Result<String> {
    let ffmpeg_fmt = match format.trim().to_ascii_lowercase().as_str() {
        "srt" | "subrip" => "srt",
        "ass" | "ssa" => "ass",
        "vtt" | "webvtt" => "webvtt",
        other => {
            return Err(MediaError::InvalidInput(format!(
                "unsupported embedded subtitle extraction format: {other}"
            )))
        }
    };

    let map_arg = format!("0:{stream_index}");
    let mut cmd = Command::new("ffmpeg");
    hide_console_window(&mut cmd);
    let output = cmd
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(media_path.as_ref())
        .args(["-map", &map_arg, "-f", ffmpeg_fmt, "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| map_spawn_error("ffmpeg", e))?;

    if !output.status.success() {
        return Err(MediaError::CommandFailed {
            cmd: "ffmpeg".to_string(),
            status: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
