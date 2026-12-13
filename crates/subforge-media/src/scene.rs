use std::path::Path;
use std::process::Stdio;

use regex::Regex;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::error::{hide_console_window, map_spawn_error, MediaError, Result};

/// Configuration for FFmpeg visual scene-cut detection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneDetectConfig {
    /// FFmpeg `scene` change score threshold in `(0.0, 1.0)` (default: 0.35).
    pub threshold: f32,
    /// Minimum separation between consecutive scene cuts in milliseconds (default: 500).
    pub min_interval_ms: u64,
}

impl Default for SceneDetectConfig {
    fn default() -> Self {
        Self {
            threshold: 0.35,
            min_interval_ms: 500,
        }
    }
}

/// Parses FFmpeg `showinfo` log output for `pts_time:<seconds>` scene-cut timestamps.
pub fn parse_showinfo_pts_ms(stderr: &str, min_interval_ms: u64) -> Vec<u64> {
    let re = Regex::new(r"pts_time:([0-9]+(?:\.[0-9]+)?)").expect("valid regex");
    let mut cuts = Vec::new();
    for cap in re.captures_iter(stderr) {
        if let Ok(secs) = cap[1].parse::<f64>() {
            if secs.is_finite() && secs >= 0.0 {
                let ms = (secs * 1000.0).round() as u64;
                if cuts
                    .last()
                    .is_none_or(|&prev: &u64| ms.saturating_sub(prev) >= min_interval_ms)
                {
                    cuts.push(ms);
                }
            }
        }
    }
    cuts
}

/// Detects visual scene-cut timestamps (in milliseconds) using FFmpeg's `select='gt(scene,T)'`
/// and `showinfo` filters.
pub async fn detect_scene_cuts(
    media_path: impl AsRef<Path>,
    config: &SceneDetectConfig,
) -> Result<Vec<u64>> {
    let threshold = config.threshold.clamp(0.05, 0.95);
    let filter = format!("select='gt(scene,{threshold:.3})',showinfo");

    let mut cmd = Command::new("ffmpeg");
    hide_console_window(&mut cmd);
    let output = cmd
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(media_path.as_ref())
        .args(["-an", "-sn", "-vf", &filter, "-fps_mode", "vfr", "-f", "null", "-"])
        .stdout(Stdio::null())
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

    let stderr = String::from_utf8_lossy(&output.stderr);
    Ok(parse_showinfo_pts_ms(&stderr, config.min_interval_ms))
}
