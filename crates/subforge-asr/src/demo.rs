use async_trait::async_trait;
use std::time::Instant;

use crate::error::AsrError;
use crate::types::{AsrEngine, AsrOptions, AsrResult, AsrWord, AudioInput, RawAsrSegment};
use crate::wav::compute_compression_ratio;

const DEMO_UTTERANCES: &[&str] = &[
    "Welcome to SubForge, the next-generation subtitle engine.",
    "Our streaming pipeline processes audio and translation in parallel.",
    "Every chunk is checkpointed safely so progress is never lost.",
    "Context-aware translation keeps terminology and tone consistent.",
    "Hardware detection automatically selects the fastest local model.",
    "When an API hits rate limits, failover switches providers seamlessly.",
    "Watch-and-translate lets players prioritize subtitles near the playhead.",
    "Finally, layout rules enforce crisp readability and clean timing.",
];

/// Deterministic offline ASR engine for end-to-end testing and zero-model demos.
#[derive(Debug, Clone, Default)]
pub struct DemoAsrEngine {
    custom_lines: Option<Vec<String>>,
}

impl DemoAsrEngine {
    pub fn new() -> Self {
        Self { custom_lines: None }
    }

    pub fn with_lines(lines: Vec<String>) -> Self {
        Self {
            custom_lines: Some(lines),
        }
    }
}

#[async_trait]
impl AsrEngine for DemoAsrEngine {
    fn name(&self) -> &str {
        "demo-asr"
    }

    async fn transcribe(
        &self,
        audio: &AudioInput,
        options: &AsrOptions,
    ) -> Result<AsrResult, AsrError> {
        let started = Instant::now();
        let duration_ms = audio.duration_ms();
        let language = options
            .language
            .clone()
            .unwrap_or_else(|| "en".to_string());

        if duration_ms == 0 {
            return Ok(AsrResult {
                language,
                language_probability: Some(0.99),
                segments: Vec::new(),
                engine_name: self.name().to_string(),
                elapsed_ms: started.elapsed().as_millis() as u64,
            });
        }

        // Target ~2.5s - 3.5s per subtitle cue so short clips (e.g. 8s) yield 2-3 realistic cues.
        let cue_count = ((duration_ms as f64 / 3000.0).ceil() as usize).clamp(1, 20);
        let slot_ms = (duration_ms / cue_count as u64).max(800);
        let chunk_seed = (audio.offset_ms / 3000) as usize;

        let mut segments = Vec::with_capacity(cue_count);
        for i in 0..cue_count {
            let rel_start = i as u64 * slot_ms;
            if rel_start >= duration_ms {
                break;
            }
            let rel_end = ((i as u64 + 1) * slot_ms)
                .saturating_sub(120)
                .min(duration_ms)
                .max(rel_start + 300)
                .min(duration_ms);

            let text = match &self.custom_lines {
                Some(lines) if !lines.is_empty() => {
                    lines[(chunk_seed + i) % lines.len()].clone()
                }
                _ => DEMO_UTTERANCES[(chunk_seed + i) % DEMO_UTTERANCES.len()].to_string(),
            };

            let start_ms = audio.offset_ms + rel_start;
            let end_ms = audio.offset_ms + rel_end;
            let words = synthesize_word_timings(&text, start_ms, end_ms);
            let compression_ratio = compute_compression_ratio(&text);

            segments.push(RawAsrSegment {
                start_ms,
                end_ms,
                text,
                words,
                avg_logprob: -0.18,
                no_speech_prob: 0.02,
                compression_ratio,
                speaker: Some("Speaker 1".to_string()),
            });
        }

        Ok(AsrResult {
            language,
            language_probability: Some(0.98),
            segments,
            engine_name: self.name().to_string(),
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }
}

fn synthesize_word_timings(text: &str, start_ms: u64, end_ms: u64) -> Vec<AsrWord> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() || end_ms <= start_ms {
        return Vec::new();
    }
    let span = end_ms - start_ms;
    let total_chars: usize = tokens.iter().map(|t| t.chars().count().max(1)).sum();
    let mut cursor = start_ms;
    let mut words = Vec::with_capacity(tokens.len());

    for (idx, token) in tokens.iter().enumerate() {
        let weight = token.chars().count().max(1) as f64 / total_chars.max(1) as f64;
        let word_end = if idx + 1 == tokens.len() {
            end_ms
        } else {
            (cursor + (span as f64 * weight).round().max(40.0) as u64).min(end_ms)
        };
        words.push(AsrWord {
            word: (*token).to_string(),
            start_ms: cursor,
            end_ms: word_end.max(cursor),
            probability: 0.96,
        });
        cursor = word_end;
    }
    words
}
