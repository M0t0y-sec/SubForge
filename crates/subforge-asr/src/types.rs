use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::AsrError;

/// Word-level timing emitted by ASR engines that support word alignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrWord {
    pub word: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub probability: f32,
}

/// Raw segment returned by an ASR engine, including hallucination-detection metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawAsrSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<AsrWord>,
    /// Average token log-probability (Whisper hallucination signal when < -1.0).
    pub avg_logprob: f32,
    /// Probability that the segment contains no speech (hallucination signal when > 0.6).
    pub no_speech_prob: f32,
    /// Compression ratio of text bytes (hallucination signal when > 2.4).
    pub compression_ratio: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

/// Complete ASR output for a single audio chunk or full stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrResult {
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language_probability: Option<f32>,
    pub segments: Vec<RawAsrSegment>,
    pub engine_name: String,
    pub elapsed_ms: u64,
}

/// In-memory 16kHz mono float32 PCM audio chunk fed into an ASR engine.
#[derive(Debug, Clone)]
pub struct AudioInput {
    /// Normalized mono PCM samples in `[-1.0, 1.0]`.
    pub samples: Vec<f32>,
    /// Sample rate in Hz (typically 16000).
    pub sample_rate: u32,
    /// Offset of this chunk from the start of the source media, in milliseconds.
    /// Returned segment and word timestamps are shifted by `offset_ms`.
    pub offset_ms: u64,
}

impl AudioInput {
    pub fn new(samples: Vec<f32>, sample_rate: u32, offset_ms: u64) -> Self {
        Self {
            samples,
            sample_rate: sample_rate.max(1),
            offset_ms,
        }
    }

    pub fn duration_ms(&self) -> u64 {
        ((self.samples.len() as f64 / self.sample_rate.max(1) as f64) * 1000.0).round() as u64
    }
}

/// Runtime options passed to each ASR transcription call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsrOptions {
    /// ISO-639-1 language hint (e.g. "en", "zh", "ja"); `None` enables auto-detect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Short domain prompt or previous sentence for hotword bias.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_prompt: Option<String>,
    /// Sampling temperature (0.0 for greedy/beam; raise on hallucination retry).
    #[serde(default)]
    pub temperature: f32,
    #[serde(default = "default_beam_size")]
    pub beam_size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
    #[serde(default = "default_true")]
    pub word_timestamps: bool,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_beam_size() -> u32 {
    5
}
fn default_true() -> bool {
    true
}
fn default_timeout_ms() -> u64 {
    120_000
}

impl Default for AsrOptions {
    fn default() -> Self {
        Self {
            language: None,
            initial_prompt: None,
            temperature: 0.0,
            beam_size: default_beam_size(),
            threads: None,
            word_timestamps: true,
            timeout_ms: default_timeout_ms(),
        }
    }
}

/// Common async interface for all local, cloud, and demo ASR backends.
#[async_trait]
pub trait AsrEngine: Send + Sync {
    fn name(&self) -> &str;
    async fn transcribe(
        &self,
        audio: &AudioInput,
        options: &AsrOptions,
    ) -> Result<AsrResult, AsrError>;
}
