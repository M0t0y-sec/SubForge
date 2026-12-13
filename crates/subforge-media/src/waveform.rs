use serde::{Deserialize, Serialize};

/// Normalized audio peak amplitudes for rendering a timeline waveform in the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaveformPeaks {
    /// Peak amplitudes normalized to `[0.0, 1.0]`.
    pub peaks: Vec<f32>,
    pub duration_ms: u64,
    pub samples_per_peak: usize,
}

/// Computes `num_buckets` normalized peak amplitudes (`0.0..=1.0`) from mono PCM audio.
pub fn compute_waveform_peaks(
    samples: &[f32],
    sample_rate: u32,
    num_buckets: usize,
) -> WaveformPeaks {
    if samples.is_empty() || sample_rate == 0 || num_buckets == 0 {
        return WaveformPeaks {
            peaks: Vec::new(),
            duration_ms: 0,
            samples_per_peak: 0,
        };
    }

    let duration_ms = (samples.len() as u64 * 1000) / u64::from(sample_rate);
    let bucket_count = num_buckets.min(samples.len());
    let samples_per_peak = (samples.len() / bucket_count).max(1);

    let mut raw_peaks = Vec::with_capacity(bucket_count);
    let mut global_max = 0.0f32;

    for b in 0..bucket_count {
        let start = (b * samples.len()) / bucket_count;
        let end = (((b + 1) * samples.len()) / bucket_count).max(start + 1).min(samples.len());
        let mut peak = 0.0f32;
        for &s in &samples[start..end] {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
        }
        if peak > global_max {
            global_max = peak;
        }
        raw_peaks.push(peak);
    }

    let peaks = if global_max > 1e-7 {
        raw_peaks
            .into_iter()
            .map(|p| (p / global_max).clamp(0.0, 1.0))
            .collect()
    } else {
        vec![0.0; bucket_count]
    };

    WaveformPeaks {
        peaks,
        duration_ms,
        samples_per_peak,
    }
}
