use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::error::{hide_console_window, map_spawn_error, MediaError, Result};

/// Standard ASR sample rate used across SubForge (16 kHz mono).
pub const TARGET_SAMPLE_RATE: u32 = 16_000;

/// In-memory 16kHz mono float32 PCM audio extracted via FFmpeg stdout pipe.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioPcm {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub duration_ms: u64,
}

/// Content-addressed audio fingerprints (both BLAKE3 and SHA-256 hex digests).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFingerprint {
    pub blake3_hex: String,
    pub sha256_hex: String,
}

/// Streams 16kHz mono `f32le` PCM directly from `ffmpeg` stdout into memory.
/// Zero temporary WAV files are written to disk.
///
/// `audio_stream_ordinal` selects the 0-based audio track (`0:a:0` by default when `None`).
pub async fn extract_audio_pcm(
    media_path: impl AsRef<Path>,
    audio_stream_ordinal: Option<usize>,
) -> Result<AudioPcm> {
    let map_spec = format!("0:a:{}", audio_stream_ordinal.unwrap_or(0));
    extract_audio_pcm_with_map(media_path, &map_spec).await
}

/// Same as [`extract_audio_pcm`], selecting a track by its global `ffprobe` stream index.
pub async fn extract_audio_pcm_by_stream_index(
    media_path: impl AsRef<Path>,
    global_stream_index: usize,
) -> Result<AudioPcm> {
    let map_spec = format!("0:{global_stream_index}");
    extract_audio_pcm_with_map(media_path, &map_spec).await
}

async fn extract_audio_pcm_with_map(media_path: impl AsRef<Path>, map_spec: &str) -> Result<AudioPcm> {
    let mut cmd = Command::new("ffmpeg");
    hide_console_window(&mut cmd);
    let mut child = cmd
        .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-i"])
        .arg(media_path.as_ref())
        .args([
            "-map",
            map_spec,
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "f32le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| map_spawn_error("ffmpeg", e))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| MediaError::ParseError("failed to capture ffmpeg stdout".to_string()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| MediaError::ParseError("failed to capture ffmpeg stderr".to_string()))?;

    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).await.map(|_| buf)
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        stderr.read_to_end(&mut buf).await.map(|_| buf)
    });

    let status = child.wait().await?;
    let raw_bytes = stdout_task
        .await
        .map_err(|e| MediaError::ParseError(format!("stdout task join error: {e}")))??;
    let err_bytes = stderr_task
        .await
        .map_err(|e| MediaError::ParseError(format!("stderr task join error: {e}")))??;

    if !status.success() {
        let stderr_str = String::from_utf8_lossy(&err_bytes).trim().to_string();
        if stderr_str.contains("matches no streams") {
            return Err(MediaError::NoAudioStream);
        }
        return Err(MediaError::CommandFailed {
            cmd: "ffmpeg".to_string(),
            status: status.code(),
            stderr: stderr_str,
        });
    }

    let sample_count = raw_bytes.len() / 4;
    let mut samples = Vec::with_capacity(sample_count);
    for chunk in raw_bytes.chunks_exact(4) {
        samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }

    let duration_ms = ((samples.len() as u64) * 1000) / u64::from(TARGET_SAMPLE_RATE);

    Ok(AudioPcm {
        samples,
        sample_rate: TARGET_SAMPLE_RATE,
        duration_ms,
    })
}

/// Computes a BLAKE3 hex digest over canonical little-endian `f32` PCM samples.
pub fn compute_blake3_hash(samples: &[f32]) -> String {
    let mut hasher = blake3::Hasher::new();
    for &s in samples {
        hasher.update(&s.to_le_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

/// Computes a SHA-256 hex digest over canonical little-endian `f32` PCM samples.
pub fn compute_sha256_hash(samples: &[f32]) -> String {
    let mut hasher = Sha256::new();
    for &s in samples {
        hasher.update(s.to_le_bytes());
    }
    let digest = hasher.finalize();
    bytes_to_hex(&digest)
}

/// Computes both BLAKE3 and SHA-256 fingerprints for content-addressed ASR caching.
pub fn compute_audio_fingerprint(samples: &[f32]) -> AudioFingerprint {
    let mut b3 = blake3::Hasher::new();
    let mut sha = Sha256::new();
    for &s in samples {
        let bytes = s.to_le_bytes();
        b3.update(&bytes);
        sha.update(bytes);
    }
    AudioFingerprint {
        blake3_hex: b3.finalize().to_hex().to_string(),
        sha256_hex: bytes_to_hex(&sha.finalize()),
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}
