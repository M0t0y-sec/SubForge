use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::audio::TARGET_SAMPLE_RATE;

/// A speech-bearing audio chunk produced by the VAD chunker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioChunk {
    pub idx: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub samples: Vec<f32>,
    /// Fraction of the source audio skipped as pure silence (`0.0..=1.0`).
    pub skipped_silence_ratio: f32,
}

impl AudioChunk {
    pub fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

/// Configuration for Voice Activity Detection and silence-boundary chunking.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VadConfig {
    pub sample_rate: u32,
    /// Preferred minimum chunk length when searching for a silence cut (default: 20_000 ms).
    pub min_chunk_ms: u64,
    /// Hard maximum chunk length (default: 30_000 ms).
    pub max_chunk_ms: u64,
    /// Overlap added at chunk split boundaries (default: 200 ms).
    pub overlap_ms: u64,
    /// Analysis frame size in milliseconds (default: 30 ms).
    pub frame_ms: u64,
    /// Minimum contiguous speech duration to retain a region (default: 240 ms).
    pub min_speech_ms: u64,
    /// Silence longer than this separates distinct speech regions (default: 600 ms).
    pub min_silence_ms: u64,
    /// Speech probability threshold `[0.0, 1.0]` (default: 0.45).
    pub speech_threshold: f32,
    /// Multiplier over estimated noise-floor RMS for adaptive energy VAD (default: 2.8).
    pub energy_threshold_multiplier: f32,
    /// Absolute minimum RMS energy floor for speech (default: 0.008).
    pub min_rms_threshold: f32,
    /// Minimum zero-crossing rate for voiced/unvoiced speech (default: 0.005).
    pub zcr_min: f32,
    /// Maximum zero-crossing rate before classifying as high-frequency hiss (default: 0.45).
    pub zcr_max: f32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sample_rate: TARGET_SAMPLE_RATE,
            min_chunk_ms: 20_000,
            max_chunk_ms: 30_000,
            overlap_ms: 200,
            frame_ms: 30,
            min_speech_ms: 240,
            min_silence_ms: 600,
            speech_threshold: 0.45,
            energy_threshold_multiplier: 2.8,
            min_rms_threshold: 0.008,
            zcr_min: 0.005,
            zcr_max: 0.45,
        }
    }
}

/// Trait implemented by voice activity detectors (adaptive energy/ZCR or Silero ONNX).
pub trait VadDetector: Send + Sync {
    /// Returns per-frame speech probability in `[0.0, 1.0]` for `samples` divided into
    /// `frame_samples`-wide windows.
    fn speech_probabilities(
        &self,
        samples: &[f32],
        sample_rate: u32,
        frame_samples: usize,
    ) -> Vec<f32>;
}

/// Fast CPU-only adaptive RMS energy + zero-crossing rate (ZCR) voice activity detector.
#[derive(Debug, Clone)]
pub struct AdaptiveEnergyZcrVad {
    pub energy_threshold_multiplier: f32,
    pub min_rms_threshold: f32,
    pub zcr_min: f32,
    pub zcr_max: f32,
}

impl Default for AdaptiveEnergyZcrVad {
    fn default() -> Self {
        let cfg = VadConfig::default();
        Self::from_config(&cfg)
    }
}

impl AdaptiveEnergyZcrVad {
    pub fn from_config(config: &VadConfig) -> Self {
        Self {
            energy_threshold_multiplier: config.energy_threshold_multiplier,
            min_rms_threshold: config.min_rms_threshold,
            zcr_min: config.zcr_min,
            zcr_max: config.zcr_max,
        }
    }
}

impl VadDetector for AdaptiveEnergyZcrVad {
    fn speech_probabilities(
        &self,
        samples: &[f32],
        _sample_rate: u32,
        frame_samples: usize,
    ) -> Vec<f32> {
        let frame_samples = frame_samples.max(1);
        if samples.is_empty() {
            return Vec::new();
        }

        let num_frames = samples.len().div_ceil(frame_samples);
        let mut rms_vals = Vec::with_capacity(num_frames);
        let mut zcr_vals = Vec::with_capacity(num_frames);

        for chunk in samples.chunks(frame_samples) {
            let mut sum_sq = 0.0f64;
            let mut crossings = 0usize;
            for (i, &s) in chunk.iter().enumerate() {
                let v = f64::from(s);
                sum_sq += v * v;
                if i > 0 && ((chunk[i - 1] >= 0.0) != (s >= 0.0)) {
                    crossings += 1;
                }
            }
            let rms = (sum_sq / chunk.len() as f64).sqrt() as f32;
            let zcr = if chunk.len() > 1 {
                crossings as f32 / (chunk.len() - 1) as f32
            } else {
                0.0
            };
            rms_vals.push(rms);
            zcr_vals.push(zcr);
        }

        // Estimate noise floor from 10th percentile of RMS energy.
        // If the entire clip has nearly uniform energy above the minimum speech floor
        // (e.g., continuous speech with <10% silence), avoid treating speech itself as noise.
        let mut sorted_rms = rms_vals.clone();
        sorted_rms.sort_by(|a, b| a.total_cmp(b));
        let p10_idx = ((sorted_rms.len() as f32 * 0.10) as usize).min(sorted_rms.len() - 1);
        let p90_idx = ((sorted_rms.len() as f32 * 0.90) as usize).min(sorted_rms.len() - 1);
        let p10 = sorted_rms[p10_idx];
        let p90 = sorted_rms[p90_idx];

        let noise_floor = if p90 >= self.min_rms_threshold * 2.0 && p10 >= p90 * 0.5 {
            self.min_rms_threshold * 0.5
        } else {
            p10.min(0.04)
        };
        let adaptive_thresh =
            (noise_floor * self.energy_threshold_multiplier).max(self.min_rms_threshold);

        let mut probs = Vec::with_capacity(num_frames);
        for (&rms, &zcr) in rms_vals.iter().zip(zcr_vals.iter()) {
            if rms < self.min_rms_threshold * 0.5 {
                probs.push(0.0);
                continue;
            }
            let energy_ratio = rms / adaptive_thresh.max(1e-6);
            // Smooth sigmoid-like mapping around energy_ratio == 1.0
            let energy_score = 1.0 / (1.0 + (-3.0 * (energy_ratio - 1.0)).exp());

            let zcr_score = if zcr >= self.zcr_min && zcr <= self.zcr_max {
                1.0
            } else if zcr < self.zcr_min {
                0.75 // low-frequency voiced vowel / tone still counts if strong energy
            } else {
                // High-ZCR broadband hiss penalized
                (1.0 - ((zcr - self.zcr_max) / 0.35)).clamp(0.15, 1.0)
            };

            probs.push((energy_score * zcr_score).clamp(0.0, 1.0));
        }

        // 3-frame moving average to reduce single-frame jitter
        if probs.len() >= 3 {
            let mut smoothed = vec![0.0; probs.len()];
            smoothed[0] = (probs[0] + probs[1]) * 0.5;
            for i in 1..probs.len() - 1 {
                smoothed[i] = (probs[i - 1] + probs[i] + probs[i + 1]) / 3.0;
            }
            smoothed[probs.len() - 1] = (probs[probs.len() - 2] + probs[probs.len() - 1]) * 0.5;
            smoothed
        } else {
            probs
        }
    }
}

/// Function hook signature for plugging a Silero VAD ONNX Runtime inference session into [`SileroVadHook`].
pub type SileroInferenceFn = Arc<dyn Fn(&[f32], u32, usize) -> Vec<f32> + Send + Sync>;

/// Silero VAD ONNX integration hook.
///
/// When constructed with an ONNX runtime callback via [`SileroVadHook::with_inference`],
/// delegates frame speech probability inference directly to Silero VAD. Otherwise,
/// transparently falls back to [`AdaptiveEnergyZcrVad`] so pipelines work out-of-the-box
/// even before Silero ONNX weights are downloaded.
#[derive(Clone)]
pub struct SileroVadHook {
    pub model_path: Option<PathBuf>,
    inference: Option<SileroInferenceFn>,
    fallback: AdaptiveEnergyZcrVad,
}

impl std::fmt::Debug for SileroVadHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SileroVadHook")
            .field("model_path", &self.model_path)
            .field("onnx_loaded", &self.inference.is_some())
            .finish()
    }
}

impl SileroVadHook {
    pub fn new(model_path: Option<PathBuf>) -> Self {
        Self {
            model_path,
            inference: None,
            fallback: AdaptiveEnergyZcrVad::default(),
        }
    }

    pub fn with_inference(model_path: PathBuf, inference: SileroInferenceFn) -> Self {
        Self {
            model_path: Some(model_path),
            inference: Some(inference),
            fallback: AdaptiveEnergyZcrVad::default(),
        }
    }

    pub fn is_onnx_ready(&self) -> bool {
        self.inference.is_some()
            && self
                .model_path
                .as_ref()
                .is_some_and(|p| p.exists())
    }
}

impl VadDetector for SileroVadHook {
    fn speech_probabilities(
        &self,
        samples: &[f32],
        sample_rate: u32,
        frame_samples: usize,
    ) -> Vec<f32> {
        if let Some(ref infer) = self.inference {
            infer(samples, sample_rate, frame_samples)
        } else {
            self.fallback
                .speech_probabilities(samples, sample_rate, frame_samples)
        }
    }
}

/// Splits PCM audio into 20–30s speech chunks at silence boundaries with 0.2s overlap,
/// skipping pure silence regions using the built-in adaptive energy + ZCR VAD.
pub fn split_audio_vad(samples: &[f32], config: &VadConfig) -> Vec<AudioChunk> {
    let detector = AdaptiveEnergyZcrVad::from_config(config);
    split_audio_vad_with_detector(samples, config, &detector)
}

/// Splits PCM audio into speech chunks using any [`VadDetector`] implementation
/// (e.g. [`AdaptiveEnergyZcrVad`] or [`SileroVadHook`]).
pub fn split_audio_vad_with_detector(
    samples: &[f32],
    config: &VadConfig,
    detector: &dyn VadDetector,
) -> Vec<AudioChunk> {
    if samples.is_empty() || config.sample_rate == 0 {
        return Vec::new();
    }

    let sr = config.sample_rate as usize;
    let frame_samples = ((sr as u64 * config.frame_ms.max(10)) / 1000).max(1) as usize;
    let probs = detector.speech_probabilities(samples, config.sample_rate, frame_samples);
    if probs.is_empty() {
        return Vec::new();
    }

    let min_speech_frames = (config.min_speech_ms / config.frame_ms.max(1)).max(1) as usize;
    let min_silence_frames = (config.min_silence_ms / config.frame_ms.max(1)).max(1) as usize;
    let min_chunk_frames = (config.min_chunk_ms / config.frame_ms.max(1)).max(1) as usize;
    let max_chunk_frames = ((config.max_chunk_ms / config.frame_ms.max(1)) as usize)
        .max(min_chunk_frames);
    let pad_frames = (config.overlap_ms / config.frame_ms.max(1)).max(1) as usize;

    // 1. Identify raw speech islands separated by >= min_silence_frames of silence
    let mut regions: Vec<(usize, usize)> = Vec::new();
    let mut in_speech = false;
    let mut region_start = 0usize;
    let mut silence_run = 0usize;

    for (f, &p) in probs.iter().enumerate() {
        let is_speech = p >= config.speech_threshold;
        if is_speech {
            if !in_speech {
                in_speech = true;
                region_start = f;
            }
            silence_run = 0;
        } else if in_speech {
            silence_run += 1;
            if silence_run >= min_silence_frames {
                let region_end = f + 1 - silence_run;
                if region_end.saturating_sub(region_start) >= min_speech_frames {
                    regions.push((region_start, region_end));
                }
                in_speech = false;
                silence_run = 0;
            }
        }
    }
    if in_speech {
        let region_end = probs.len().saturating_sub(silence_run);
        if region_end.saturating_sub(region_start) >= min_speech_frames {
            regions.push((region_start, region_end));
        }
    }

    if regions.is_empty() {
        return Vec::new();
    }

    // 2. Pack adjacent speech regions into chunks of min_chunk_ms..=max_chunk_ms,
    //    splitting overlong regions at lowest-probability silence boundaries inside [min, max].
    let mut frame_chunks: Vec<(usize, usize)> = Vec::new();
    let mut cur_start: Option<usize> = None;
    let mut cur_end: usize = 0;

    for (r_start, r_end) in regions {
        // Add small speech padding around isolated regions
        let padded_start = r_start.saturating_sub(pad_frames);
        let padded_end = (r_end + pad_frames).min(probs.len());

        // If a single region itself exceeds max_chunk_frames, flush current and split it
        if padded_end - padded_start > max_chunk_frames {
            if let Some(cs) = cur_start.take() {
                frame_chunks.push((cs, cur_end));
            }
            let mut sub_start = padded_start;
            while padded_end - sub_start > max_chunk_frames {
                let search_lo = (sub_start + min_chunk_frames).min(padded_end - 1);
                let search_hi = (sub_start + max_chunk_frames).min(padded_end - 1);

                // Pick frame with lowest speech probability (best silence dip) in [search_lo, search_hi]
                let mut best_cut = search_hi;
                let mut best_prob = f32::INFINITY;
                for f in search_lo..=search_hi {
                    if probs[f] < best_prob {
                        best_prob = probs[f];
                        best_cut = f;
                    }
                }
                let cut_end = (best_cut + pad_frames).min(padded_end);
                frame_chunks.push((sub_start, cut_end));
                // Overlap on next chunk start
                sub_start = best_cut.saturating_sub(pad_frames).max(sub_start + 1);
                if sub_start >= padded_end {
                    break;
                }
            }
            if sub_start < padded_end {
                cur_start = Some(sub_start);
                cur_end = padded_end;
            }
            continue;
        }

        match cur_start {
            None => {
                cur_start = Some(padded_start);
                cur_end = padded_end;
            }
            Some(cs) => {
                // Only merge across a gap if the gap isn't huge silence (> 3s) AND total fits in max_chunk_frames
                let gap_frames = padded_start.saturating_sub(cur_end);
                let max_bridge_gap = (3_000 / config.frame_ms.max(1)) as usize;
                if gap_frames <= max_bridge_gap && padded_end.saturating_sub(cs) <= max_chunk_frames {
                    cur_end = padded_end;
                } else {
                    frame_chunks.push((cs, cur_end));
                    cur_start = Some(padded_start);
                    cur_end = padded_end;
                }
            }
        }
    }
    if let Some(cs) = cur_start {
        frame_chunks.push((cs, cur_end));
    }

    // 3. Compute skipped silence ratio over total audio timeline
    let total_samples = samples.len();
    let mut covered_samples = 0usize;
    let mut last_covered_end = 0usize;
    let mut sample_ranges = Vec::with_capacity(frame_chunks.len());
    for &(f_start, f_end) in &frame_chunks {
        let s_start = (f_start * frame_samples).min(total_samples);
        let s_end = (f_end * frame_samples).min(total_samples);
        if s_end <= s_start {
            continue;
        }
        let non_overlap_start = s_start.max(last_covered_end);
        if s_end > non_overlap_start {
            covered_samples += s_end - non_overlap_start;
            last_covered_end = s_end;
        }
        sample_ranges.push((s_start, s_end));
    }

    let skipped_silence_ratio = if total_samples > 0 {
        (1.0 - (covered_samples as f32 / total_samples as f32)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    sample_ranges
        .into_iter()
        .enumerate()
        .map(|(idx, (s_start, s_end))| {
            let start_ms = (s_start as u64 * 1000) / u64::from(config.sample_rate);
            let end_ms = (s_end as u64 * 1000) / u64::from(config.sample_rate);
            AudioChunk {
                idx,
                start_ms,
                end_ms,
                samples: samples[s_start..s_end].to_vec(),
                skipped_silence_ratio,
            }
        })
        .collect()
}
