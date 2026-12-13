use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::Command;

use crate::error::AsrError;
use crate::types::{AsrEngine, AsrOptions, AsrResult, AsrWord, AudioInput, RawAsrSegment};
use crate::wav::{compute_compression_ratio, encode_wav_pcm16};
use crate::whisper_cpp::{apply_exe_current_dir, configure_hidden_tokio_command, ScopedTempDir};

/// Supported sherpa-onnx offline ASR model architectures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SherpaModelKind {
    SenseVoice,
    Paraformer,
}

/// Configuration for the `sherpa-onnx` offline CLI worker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SherpaOnnxConfig {
    pub binary_path: PathBuf,
    pub model_dir: PathBuf,
    pub tokens_path: PathBuf,
    pub model_kind: SherpaModelKind,
    #[serde(default = "default_threads")]
    pub num_threads: u32,
    /// Execution provider: "cpu", "cuda", or "directml".
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_threads() -> u32 {
    4
}
fn default_provider() -> String {
    "cpu".to_string()
}
fn default_timeout_ms() -> u64 {
    120_000
}

impl SherpaOnnxConfig {
    pub fn sense_voice(binary_path: impl Into<PathBuf>, model_dir: impl Into<PathBuf>) -> Self {
        let model_dir = model_dir.into();
        let tokens_path = model_dir.join("tokens.txt");
        Self {
            binary_path: binary_path.into(),
            model_dir,
            tokens_path,
            model_kind: SherpaModelKind::SenseVoice,
            num_threads: default_threads(),
            provider: default_provider(),
            timeout_ms: default_timeout_ms(),
        }
    }

    pub fn paraformer(binary_path: impl Into<PathBuf>, model_dir: impl Into<PathBuf>) -> Self {
        let model_dir = model_dir.into();
        let tokens_path = model_dir.join("tokens.txt");
        Self {
            binary_path: binary_path.into(),
            model_dir,
            tokens_path,
            model_kind: SherpaModelKind::Paraformer,
            num_threads: default_threads(),
            provider: default_provider(),
            timeout_ms: default_timeout_ms(),
        }
    }
}

/// Adapter for running SenseVoice / Paraformer models via the isolated `sherpa-onnx-offline` CLI worker.
#[derive(Debug, Clone)]
pub struct SherpaOnnxEngine {
    config: SherpaOnnxConfig,
}

impl SherpaOnnxEngine {
    pub fn new(config: SherpaOnnxConfig) -> Self {
        Self { config }
    }

    pub fn build_args(&self, wav_path: &Path, options: &AsrOptions) -> Vec<String> {
        let threads = options.threads.unwrap_or(self.config.num_threads).max(1);
        let mut args = vec![
            format!("--tokens={}", self.config.tokens_path.display()),
            format!("--num-threads={threads}"),
            format!("--provider={}", self.config.provider),
        ];

        match self.config.model_kind {
            SherpaModelKind::SenseVoice => {
                let model_file = self.config.model_dir.join("model.int8.onnx");
                let chosen = if model_file.exists() {
                    model_file
                } else {
                    self.config.model_dir.join("model.onnx")
                };
                args.push(format!("--sense-voice-model={}", chosen.display()));
                args.push("--sense-voice-use-itn=true".to_string());
                if let Some(lang) = &options.language {
                    args.push(format!("--sense-voice-language={lang}"));
                }
            }
            SherpaModelKind::Paraformer => {
                let model_file = self.config.model_dir.join("model.int8.onnx");
                let chosen = if model_file.exists() {
                    model_file
                } else {
                    self.config.model_dir.join("model.onnx")
                };
                args.push(format!("--paraformer={}", chosen.display()));
            }
        }

        args.push(wav_path.to_string_lossy().to_string());
        args
    }
}

#[async_trait]
impl AsrEngine for SherpaOnnxEngine {
    fn name(&self) -> &str {
        match self.config.model_kind {
            SherpaModelKind::SenseVoice => "sherpa-onnx-sensevoice",
            SherpaModelKind::Paraformer => "sherpa-onnx-paraformer",
        }
    }

    async fn transcribe(
        &self,
        audio: &AudioInput,
        options: &AsrOptions,
    ) -> Result<AsrResult, AsrError> {
        if !self.config.binary_path.exists() {
            return Err(AsrError::BinaryNotFound(
                self.config.binary_path.display().to_string(),
            ));
        }
        if !self.config.tokens_path.exists() {
            return Err(AsrError::ModelNotFound(
                self.config.tokens_path.display().to_string(),
            ));
        }

        let started = Instant::now();
        let temp_guard = ScopedTempDir::new("subforge-sherpa")?;
        let wav_path = temp_guard.path.join("chunk.wav");
        let wav_bytes = encode_wav_pcm16(&audio.samples, audio.sample_rate);
        tokio::fs::write(&wav_path, wav_bytes).await?;

        let args = self.build_args(&wav_path, options);
        let timeout_ms = options.timeout_ms.min(self.config.timeout_ms).max(1_000);

        let mut cmd = Command::new(&self.config.binary_path);
        configure_hidden_tokio_command(&mut cmd);
        apply_exe_current_dir(&mut cmd, &self.config.binary_path);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AsrError::BinaryNotFound(self.config.binary_path.display().to_string())
            } else {
                AsrError::Io(e)
            }
        })?;

        let output =
            match tokio::time::timeout(Duration::from_millis(timeout_ms), child.wait_with_output())
                .await
            {
                Ok(res) => res?,
                Err(_) => {
                    return Err(AsrError::Timeout {
                        kind: "total",
                        timeout_ms,
                    });
                }
            };

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if !output.status.success() {
            return Err(AsrError::ProcessFailed {
                code: output.status.code(),
                stderr,
            });
        }

        let mut result = parse_sherpa_output(
            &stdout,
            &stderr,
            audio.offset_ms,
            audio.duration_ms(),
            self.name(),
        )?;
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(result)
    }
}

/// Parses `sherpa-onnx-offline` stdout/stderr JSON block into a normalized `AsrResult`.
pub fn parse_sherpa_output(
    stdout: &str,
    stderr: &str,
    offset_ms: u64,
    duration_ms: u64,
    engine_name: &str,
) -> Result<AsrResult, AsrError> {
    // sherpa-onnx-offline prints a JSON object line containing `text`, `timestamps`, `tokens`, `lang`.
    let combined = format!("{stdout}\n{stderr}");
    let json_line = combined
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with('{') && line.ends_with('}'));

    let Some(json_str) = json_line else {
        return Err(AsrError::InvalidOutput(
            "could not find JSON result line in sherpa-onnx output".into(),
        ));
    };

    let val: Value = serde_json::from_str(json_str)
        .map_err(|e| AsrError::InvalidOutput(format!("failed to parse sherpa-onnx JSON: {e}")))?;

    let text = val
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let raw_lang = val
        .get("lang")
        .and_then(Value::as_str)
        .unwrap_or("zh")
        .trim_matches(|c| c == '<' || c == '>' || c == '|')
        .to_string();
    let language = if raw_lang.is_empty() {
        "zh".to_string()
    } else {
        raw_lang
    };

    if text.is_empty() {
        return Ok(AsrResult {
            language,
            language_probability: None,
            segments: Vec::new(),
            engine_name: engine_name.to_string(),
            elapsed_ms: 0,
        });
    }

    let mut words = Vec::new();
    if let (Some(tokens), Some(timestamps)) = (
        val.get("tokens").and_then(Value::as_array),
        val.get("timestamps").and_then(Value::as_array),
    ) {
        let n = tokens.len().min(timestamps.len());
        for i in 0..n {
            let tok = tokens[i].as_str().unwrap_or("").trim();
            if tok.is_empty() {
                continue;
            }
            let start_s = timestamps[i].as_f64().unwrap_or(0.0);
            let end_s = if i + 1 < n {
                timestamps[i + 1].as_f64().unwrap_or(start_s + 0.15)
            } else {
                (duration_ms as f64 / 1000.0).max(start_s + 0.15)
            };
            let w_start = offset_ms + (start_s * 1000.0).round() as u64;
            let w_end = offset_ms + (end_s * 1000.0).round() as u64;
            words.push(AsrWord {
                word: tok.to_string(),
                start_ms: w_start,
                end_ms: w_end.max(w_start),
                probability: 0.95,
            });
        }
    }

    let seg_start = words.first().map(|w| w.start_ms).unwrap_or(offset_ms);
    let seg_end = words
        .last()
        .map(|w| w.end_ms)
        .unwrap_or(offset_ms + duration_ms);

    let segment = RawAsrSegment {
        start_ms: seg_start,
        end_ms: seg_end.max(seg_start),
        compression_ratio: compute_compression_ratio(&text),
        text,
        words,
        avg_logprob: -0.20,
        no_speech_prob: 0.02,
        speaker: None,
    };

    Ok(AsrResult {
        language,
        language_probability: Some(0.95),
        segments: vec![segment],
        engine_name: engine_name.to_string(),
        elapsed_ms: 0,
    })
}
