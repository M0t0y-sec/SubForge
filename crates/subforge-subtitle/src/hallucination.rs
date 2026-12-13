use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};

/// Input metrics for Whisper hallucination detection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HallucinationMetrics {
    pub text: String,
    #[serde(default)]
    pub avg_logprob: Option<f32>,
    #[serde(default)]
    pub no_speech_prob: Option<f32>,
    #[serde(default)]
    pub compression_ratio: Option<f32>,
}

impl HallucinationMetrics {
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            avg_logprob: None,
            no_speech_prob: None,
            compression_ratio: None,
        }
    }
}

/// Thresholds for Whisper hallucination detection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HallucinationConfig {
    /// Maximum allowed zlib compression ratio (Whisper default: 2.4).
    pub max_compression_ratio: f32,
    /// Minimum allowed average token log-probability (Whisper default: -1.0).
    pub min_avg_logprob: f32,
    /// Maximum allowed no-speech probability (Whisper default: 0.6).
    pub max_no_speech_prob: f32,
    /// Minimum consecutive repetitions of an n-gram to flag a loop.
    pub min_repeat_ngram_count: usize,
    /// Minimum text length (chars) before checking compression ratio alone.
    pub min_chars_for_compression: usize,
}

impl Default for HallucinationConfig {
    fn default() -> Self {
        Self {
            max_compression_ratio: 2.4,
            min_avg_logprob: -1.0,
            max_no_speech_prob: 0.6,
            min_repeat_ngram_count: 3,
            min_chars_for_compression: 24,
        }
    }
}

/// Specific reason(s) a segment was flagged as a suspected hallucination.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HallucinationReason {
    HighCompressionRatio(f32),
    LowAvgLogprob(f32),
    HighNoSpeechProb(f32),
    RepeatedNGram(String),
    KnownPhantomPhrase(String),
}

/// Result of running hallucination detection on a single segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HallucinationReport {
    pub is_hallucination: bool,
    pub compression_ratio: f32,
    pub reasons: Vec<HallucinationReason>,
}

const KNOWN_PHANTOM_PHRASES: &[&str] = &[
    "thanks for watching",
    "thank you for watching",
    "please subscribe",
    "like and subscribe",
    "subtitles by",
    "amara.org",
    "字幕由",
    "感谢观看",
    "谢谢观看",
    "请订阅",
    "点赞订阅",
    "ご視聴ありがとうございました",
    "チャンネル登録",
];

/// Computes Whisper-compatible zlib compression ratio: `utf8_bytes / zlib_compressed_bytes`.
pub fn compute_compression_ratio(text: &str) -> f32 {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return 0.0;
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    if encoder.write_all(bytes).is_err() {
        return 1.0;
    }
    match encoder.finish() {
        Ok(compressed) if !compressed.is_empty() => bytes.len() as f32 / compressed.len() as f32,
        _ => 1.0,
    }
}

/// Detects consecutive repeated word n-grams (Latin) or character n-grams (CJK/compact text).
pub fn detect_repeated_ngrams(text: &str, min_repeats: usize) -> Option<String> {
    let min_repeats = min_repeats.max(2);
    let normalized = text.trim();
    if normalized.is_empty() {
        return None;
    }

    // 1. Word-level consecutive n-gram loop detection (for whitespace-delimited languages)
    let words: Vec<String> = normalized
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_ascii_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();

    if words.len() >= min_repeats {
        let max_n = (words.len() / min_repeats).min(8);
        for n in 1..=max_n {
            let mut i = 0;
            while i + n * min_repeats <= words.len() {
                let pattern = &words[i..i + n];
                let mut count = 1;
                while i + (count + 1) * n <= words.len()
                    && words[i + count * n..i + (count + 1) * n] == *pattern
                {
                    count += 1;
                }
                if count >= min_repeats {
                    // For single-word repeats, require >= 4 repeats unless word len >= 3
                    if n == 1 && count < 4 && pattern[0].chars().count() < 3 {
                        i += 1;
                        continue;
                    }
                    return Some(pattern.join(" "));
                }
                i += 1;
            }
        }
    }

    // 2. Character-level consecutive n-gram loop detection (essential for CJK without spaces)
    let chars: Vec<char> = normalized
        .chars()
        .filter(|c| !c.is_whitespace() && !is_ascii_or_cjk_punct(*c))
        .collect();

    if chars.len() >= min_repeats * 2 {
        let max_n = (chars.len() / min_repeats).min(12);
        for n in 2..=max_n {
            let mut i = 0;
            while i + n * min_repeats <= chars.len() {
                let pattern = &chars[i..i + n];
                let mut count = 1;
                while i + (count + 1) * n <= chars.len()
                    && chars[i + count * n..i + (count + 1) * n] == *pattern
                {
                    count += 1;
                }
                if count >= min_repeats {
                    return Some(pattern.iter().collect());
                }
                i += 1;
            }
        }
    }

    None
}

fn is_ascii_or_cjk_punct(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(
            c,
            '，' | '。' | '！' | '？' | '、' | '；' | '：' | '“' | '”' | '‘' | '’' | '（' | '）'
                | '《' | '》' | '…' | '—' | '·'
        )
}

/// Checks whether text matches a well-known Whisper silence phantom phrase.
pub fn match_known_phantom_phrase(text: &str) -> Option<String> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.chars().count() > 60 {
        return None;
    }
    for &phrase in KNOWN_PHANTOM_PHRASES {
        if lower.contains(phrase) {
            return Some(phrase.to_string());
        }
    }
    None
}

/// Runs Whisper hallucination detection against compression ratio, logprob,
/// no-speech probability, repeated n-gram loops, and known phantom phrases.
pub fn detect_hallucination(
    metrics: &HallucinationMetrics,
    config: &HallucinationConfig,
) -> HallucinationReport {
    let ratio = metrics
        .compression_ratio
        .unwrap_or_else(|| compute_compression_ratio(&metrics.text));
    let mut reasons = Vec::new();

    if (metrics.compression_ratio.is_some()
        || metrics.text.chars().count() >= config.min_chars_for_compression)
        && ratio > config.max_compression_ratio
    {
        reasons.push(HallucinationReason::HighCompressionRatio(ratio));
    }

    if let Some(lp) = metrics.avg_logprob {
        if lp < config.min_avg_logprob {
            reasons.push(HallucinationReason::LowAvgLogprob(lp));
        }
    }

    if let Some(nsp) = metrics.no_speech_prob {
        if nsp > config.max_no_speech_prob {
            reasons.push(HallucinationReason::HighNoSpeechProb(nsp));
        }
    }

    if let Some(ngram) = detect_repeated_ngrams(&metrics.text, config.min_repeat_ngram_count) {
        reasons.push(HallucinationReason::RepeatedNGram(ngram));
    }

    // Known phantom phrases are flagged when no_speech_prob is elevated or low logprob,
    // or if the entire cue is essentially just the phantom phrase.
    if let Some(phrase) = match_known_phantom_phrase(&metrics.text) {
        let low_signal = metrics.no_speech_prob.is_some_and(|p| p > 0.35)
            || metrics.avg_logprob.is_some_and(|lp| lp < -0.6)
            || metrics.text.trim().chars().count() <= phrase.chars().count() + 8;
        if low_signal {
            reasons.push(HallucinationReason::KnownPhantomPhrase(phrase));
        }
    }

    HallucinationReport {
        is_hallucination: !reasons.is_empty(),
        compression_ratio: ratio,
        reasons,
    }
}
