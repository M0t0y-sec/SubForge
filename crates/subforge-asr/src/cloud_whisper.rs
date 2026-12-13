use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, Instant};
use subforge_providers::ProviderKind;

use crate::error::AsrError;
use crate::types::{AsrEngine, AsrOptions, AsrResult, AsrWord, AudioInput, RawAsrSegment};
use crate::wav::{compute_compression_ratio, encode_wav_pcm16};

/// Configuration for OpenAI / Groq Whisper-compatible cloud transcription endpoints.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudWhisperConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub provider_kind: ProviderKind,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_timeout_ms() -> u64 {
    90_000
}

impl CloudWhisperConfig {
    pub fn openai(api_key: impl Into<String>) -> Self {
        Self {
            base_url: ProviderKind::OpenAi.default_base_url().to_string(),
            api_key: api_key.into(),
            model: "whisper-1".to_string(),
            provider_kind: ProviderKind::OpenAi,
            timeout_ms: default_timeout_ms(),
        }
    }

    pub fn groq(api_key: impl Into<String>) -> Self {
        Self {
            base_url: ProviderKind::Groq.default_base_url().to_string(),
            api_key: api_key.into(),
            model: "whisper-large-v3-turbo".to_string(),
            provider_kind: ProviderKind::Groq,
            timeout_ms: default_timeout_ms(),
        }
    }
}

/// Cloud Whisper ASR engine uploading in-memory WAV chunks via multipart HTTP to `/audio/transcriptions`.
#[derive(Debug, Clone)]
pub struct CloudWhisperEngine {
    config: CloudWhisperConfig,
    http: reqwest::Client,
}

impl CloudWhisperEngine {
    pub fn new(config: CloudWhisperConfig) -> Self {
        Self {
            config,
            http: reqwest::Client::new(),
        }
    }

    pub fn with_http_client(mut self, http: reqwest::Client) -> Self {
        self.http = http;
        self
    }
}

#[async_trait]
impl AsrEngine for CloudWhisperEngine {
    fn name(&self) -> &str {
        match self.config.provider_kind {
            ProviderKind::Groq => "groq-whisper",
            _ => "openai-whisper",
        }
    }

    async fn transcribe(
        &self,
        audio: &AudioInput,
        options: &AsrOptions,
    ) -> Result<AsrResult, AsrError> {
        let started = Instant::now();
        let wav_bytes = encode_wav_pcm16(&audio.samples, audio.sample_rate);
        let file_part = Part::bytes(wav_bytes)
            .file_name("chunk.wav")
            .mime_str("audio/wav")
            .map_err(|e| AsrError::InvalidOutput(e.to_string()))?;

        let mut form = Form::new()
            .part("file", file_part)
            .text("model", self.config.model.clone())
            .text("response_format", "verbose_json")
            .text("temperature", format!("{:.2}", options.temperature));

        if options.word_timestamps {
            form = form
                .text("timestamp_granularities[]", "segment")
                .text("timestamp_granularities[]", "word");
        }
        if let Some(lang) = &options.language {
            if !lang.is_empty() && lang != "auto" {
                form = form.text("language", lang.clone());
            }
        }
        if let Some(prompt) = &options.initial_prompt {
            if !prompt.trim().is_empty() {
                form = form.text("prompt", prompt.clone());
            }
        }

        let base = self.config.base_url.trim_end_matches('/');
        let url = format!("{base}/audio/transcriptions");
        let timeout_ms = options.timeout_ms.min(self.config.timeout_ms).max(1_000);

        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.config.api_key)
            .timeout(Duration::from_millis(timeout_ms))
            .multipart(form)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    AsrError::Timeout {
                        kind: "http",
                        timeout_ms,
                    }
                } else {
                    AsrError::ApiError {
                        status: 0,
                        message: e.to_string(),
                    }
                }
            })?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(AsrError::ApiError {
                status: status.as_u16(),
                message: body,
            });
        }

        let payload: Value = resp
            .json()
            .await
            .map_err(|e| AsrError::InvalidOutput(format!("failed to parse verbose_json: {e}")))?;

        let mut result = parse_verbose_json(&payload, audio.offset_ms, self.name())?;
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(result)
    }
}

/// Parses OpenAI/Groq `verbose_json` transcription payload with word & segment timestamps.
pub fn parse_verbose_json(
    payload: &Value,
    offset_ms: u64,
    engine_name: &str,
) -> Result<AsrResult, AsrError> {
    let language = payload
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("en")
        .to_string();

    // Parse top-level words array (OpenAI returns top-level `words` with `start`/`end` in seconds).
    let top_words: Vec<AsrWord> = payload
        .get("words")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|w| {
                    let word = w.get("word").and_then(Value::as_str)?.trim().to_string();
                    if word.is_empty() {
                        return None;
                    }
                    let start = (w.get("start").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0)
                        .round() as u64
                        + offset_ms;
                    let end = (w.get("end").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0)
                        .round() as u64
                        + offset_ms;
                    let prob = w
                        .get("probability")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.95) as f32;
                    Some(AsrWord {
                        word,
                        start_ms: start,
                        end_ms: end.max(start),
                        probability: prob,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let mut segments = Vec::new();
    if let Some(seg_arr) = payload.get("segments").and_then(Value::as_array) {
        for seg in seg_arr {
            let text = seg
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let start_ms = (seg.get("start").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0)
                .round() as u64
                + offset_ms;
            let end_ms = (seg.get("end").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0)
                .round() as u64
                + offset_ms;

            let avg_logprob = seg
                .get("avg_logprob")
                .and_then(Value::as_f64)
                .unwrap_or(-0.2) as f32;
            let no_speech_prob = seg
                .get("no_speech_prob")
                .and_then(Value::as_f64)
                .unwrap_or(0.02) as f32;
            let compression_ratio = seg
                .get("compression_ratio")
                .and_then(Value::as_f64)
                .map(|v| v as f32)
                .unwrap_or_else(|| compute_compression_ratio(&text));

            // Prefer segment-embedded words; otherwise slice matching top-level words.
            let seg_words = if let Some(embedded) = seg.get("words").and_then(Value::as_array) {
                embedded
                    .iter()
                    .filter_map(|w| {
                        let word = w.get("word").and_then(Value::as_str)?.trim().to_string();
                        let ws = (w.get("start").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0)
                            .round() as u64
                            + offset_ms;
                        let we = (w.get("end").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0)
                            .round() as u64
                            + offset_ms;
                        Some(AsrWord {
                            word,
                            start_ms: ws,
                            end_ms: we.max(ws),
                            probability: 0.95,
                        })
                    })
                    .collect()
            } else {
                top_words
                    .iter()
                    .filter(|w| w.start_ms >= start_ms.saturating_sub(50) && w.end_ms <= end_ms + 50)
                    .cloned()
                    .collect()
            };

            segments.push(RawAsrSegment {
                start_ms,
                end_ms: end_ms.max(start_ms),
                text,
                words: seg_words,
                avg_logprob,
                no_speech_prob,
                compression_ratio,
                speaker: None,
            });
        }
    } else if let Some(full_text) = payload.get("text").and_then(Value::as_str) {
        let trimmed = full_text.trim();
        if !trimmed.is_empty() {
            let duration_ms = (payload.get("duration").and_then(Value::as_f64).unwrap_or(0.0)
                * 1000.0)
                .round() as u64;
            segments.push(RawAsrSegment {
                start_ms: offset_ms,
                end_ms: offset_ms + duration_ms,
                compression_ratio: compute_compression_ratio(trimmed),
                text: trimmed.to_string(),
                words: top_words,
                avg_logprob: -0.2,
                no_speech_prob: 0.02,
                speaker: None,
            });
        }
    }

    Ok(AsrResult {
        language,
        language_probability: None,
        segments,
        engine_name: engine_name.to_string(),
        elapsed_ms: 0,
    })
}
