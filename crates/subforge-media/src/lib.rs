//! FFmpeg/ffprobe wrapper, streaming 16kHz PCM audio extraction, adaptive/Silero VAD chunking,
//! waveform peak computation, scene-cut detection, and soft-mux / hard-burn for SubForge.

pub mod audio;
pub mod error;
pub mod mux;
pub mod probe;
pub mod scene;
pub mod vad;
pub mod waveform;

pub use audio::{
    compute_audio_fingerprint, compute_blake3_hash, compute_sha256_hash, extract_audio_pcm,
    extract_audio_pcm_by_stream_index, AudioFingerprint, AudioPcm, TARGET_SAMPLE_RATE,
};
pub use error::{MediaError, Result};
pub use mux::{
    burn_hard_subtitle, detect_available_hw_encoders, escape_ffmpeg_filter_path,
    mux_soft_subtitle, HardBurnOptions, HardwareEncoder, SoftMuxOptions,
};
pub use probe::{
    extract_embedded_subtitle, probe_media, AudioStreamInfo, MediaInfo, SubtitleStreamInfo,
    VideoStreamInfo,
};
pub use scene::{detect_scene_cuts, parse_showinfo_pts_ms, SceneDetectConfig};
pub use vad::{
    split_audio_vad, split_audio_vad_with_detector, AdaptiveEnergyZcrVad, AudioChunk,
    SileroInferenceFn, SileroVadHook, VadConfig, VadDetector,
};
pub use waveform::{compute_waveform_peaks, WaveformPeaks};

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;
    use std::path::PathBuf;
    use std::process::Stdio;

    use tokio::process::Command;

    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "subforge_media_test_{tag}_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn synth_tone(freq_hz: f32, duration_secs: f32, amplitude: f32, sr: u32) -> Vec<f32> {
        let n = (duration_secs * sr as f32) as usize;
        (0..n)
            .map(|i| amplitude * (2.0 * PI * freq_hz * (i as f32 / sr as f32)).sin())
            .collect()
    }

    #[test]
    fn audio_fingerprints_are_deterministic() {
        let a = synth_tone(440.0, 0.5, 0.5, TARGET_SAMPLE_RATE);
        let b = synth_tone(440.0, 0.5, 0.5, TARGET_SAMPLE_RATE);
        let c = synth_tone(880.0, 0.5, 0.5, TARGET_SAMPLE_RATE);

        let fp_a = compute_audio_fingerprint(&a);
        let fp_b = compute_audio_fingerprint(&b);
        let fp_c = compute_audio_fingerprint(&c);

        assert_eq!(fp_a, fp_b);
        assert_ne!(fp_a.blake3_hex, fp_c.blake3_hex);
        assert_ne!(fp_a.sha256_hex, fp_c.sha256_hex);
        assert_eq!(fp_a.blake3_hex.len(), 64);
        assert_eq!(fp_a.sha256_hex.len(), 64);
    }

    #[test]
    fn vad_skips_pure_silence_and_chunks_speech() {
        let sr = TARGET_SAMPLE_RATE;
        // 5s silence + 10s speech + 5s silence + 25s speech + 5s silence = 50s total
        let mut samples = Vec::new();
        samples.extend(vec![0.0f32; 5 * sr as usize]);
        samples.extend(synth_tone(320.0, 10.0, 0.4, sr));
        samples.extend(vec![0.0f32; 5 * sr as usize]);
        samples.extend(synth_tone(440.0, 25.0, 0.4, sr));
        samples.extend(vec![0.0f32; 5 * sr as usize]);

        let cfg = VadConfig::default();
        let chunks = split_audio_vad(&samples, &cfg);

        assert_eq!(chunks.len(), 2, "expected 2 speech chunks separated by 5s silence");
        assert!(chunks[0].start_ms >= 4_500 && chunks[0].start_ms <= 5_200);
        assert!(chunks[0].end_ms >= 14_800 && chunks[0].end_ms <= 15_500);
        assert!(chunks[1].start_ms >= 19_500 && chunks[1].start_ms <= 20_200);
        assert!(chunks[1].duration_ms() <= cfg.max_chunk_ms + 500);
        assert!(
            chunks[0].skipped_silence_ratio > 0.20,
            "expected >20% silence skipped, got {}",
            chunks[0].skipped_silence_ratio
        );

        // Pure silence yields zero chunks
        let pure_silence = vec![0.0f32; 4 * sr as usize];
        assert!(split_audio_vad(&pure_silence, &cfg).is_empty());
    }

    #[test]
    fn vad_splits_continuous_speech_into_20_to_30s_chunks_with_overlap() {
        let sr = TARGET_SAMPLE_RATE;
        // 55s of speech with a brief dip at 24s so VAD picks the silence dip
        let mut samples = synth_tone(300.0, 24.0, 0.35, sr);
        samples.extend(vec![0.0f32; (0.25 * sr as f32) as usize]);
        samples.extend(synth_tone(350.0, 30.75, 0.35, sr));

        let cfg = VadConfig::default();
        let chunks = split_audio_vad(&samples, &cfg);

        assert!(chunks.len() >= 2);
        for chunk in &chunks {
            assert!(
                chunk.duration_ms() <= cfg.max_chunk_ms + 600,
                "chunk {} exceeded max_chunk_ms: {}ms",
                chunk.idx,
                chunk.duration_ms()
            );
        }
        // Adjacent chunks should overlap due to 0.2s overlap_ms
        assert!(
            chunks[1].start_ms <= chunks[0].end_ms,
            "expected overlap between chunk 0 (end={}) and chunk 1 (start={})",
            chunks[0].end_ms,
            chunks[1].start_ms
        );
    }

    #[test]
    fn silero_vad_hook_supports_custom_inference_and_fallback() {
        let samples = synth_tone(440.0, 2.0, 0.3, TARGET_SAMPLE_RATE);
        let fallback_hook = SileroVadHook::new(None);
        let chunks_fb = split_audio_vad_with_detector(&samples, &VadConfig::default(), &fallback_hook);
        assert_eq!(chunks_fb.len(), 1);

        let custom_hook = SileroVadHook::with_inference(
            PathBuf::from("silero_vad.onnx"),
            std::sync::Arc::new(|s, _sr, frame_samples| vec![0.95; s.len().div_ceil(frame_samples)]),
        );
        let chunks_custom =
            split_audio_vad_with_detector(&samples, &VadConfig::default(), &custom_hook);
        assert_eq!(chunks_custom.len(), 1);
    }

    #[test]
    fn waveform_peaks_normalized() {
        let mut samples = vec![0.0f32; 8_000];
        samples.extend(synth_tone(440.0, 1.0, 0.25, TARGET_SAMPLE_RATE));
        samples.extend(synth_tone(440.0, 1.0, 0.8, TARGET_SAMPLE_RATE));

        let wf = compute_waveform_peaks(&samples, TARGET_SAMPLE_RATE, 50);
        assert_eq!(wf.peaks.len(), 50);
        assert_eq!(wf.duration_ms, 2_500);
        let max_peak = wf.peaks.iter().copied().fold(0.0f32, f32::max);
        assert!((max_peak - 1.0).abs() < 1e-4);
        assert!(wf.peaks[0] < 0.01, "initial silent bucket should be ~0");
    }

    #[test]
    fn parse_showinfo_scene_cuts_respects_min_interval() {
        let log = "\
[Parsed_showinfo_1 @ 0x1] n:0 pts:100 pts_time:1.250 pos:100
[Parsed_showinfo_1 @ 0x1] n:1 pts:120 pts_time:1.400 pos:200
[Parsed_showinfo_1 @ 0x1] n:2 pts:500 pts_time:5.800 pos:300
";
        let cuts = parse_showinfo_pts_ms(log, 500);
        assert_eq!(cuts, vec![1_250, 5_800]);
    }

    #[tokio::test]
    async fn real_ffmpeg_probe_stream_pcm_scene_and_soft_mux() {
        let dir = temp_test_dir("ffmpeg_e2e");
        let media_path = dir.join("synthetic.mkv");
        let srt_path = dir.join("synthetic.srt");
        let muxed_path = dir.join("synthetic_muxed.mkv");

        // 1. Generate a 2-second synthetic video (color switch at 1s for scene cut) + 440Hz sine audio
        let mut gen_cmd = Command::new("ffmpeg");
        crate::error::hide_console_window(&mut gen_cmd);
        let status = gen_cmd
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=320x240:r=25:d=1",
                "-f",
                "lavfi",
                "-i",
                "color=c=white:s=320x240:r=25:d=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=44100:duration=2",
                "-filter_complex",
                "[0:v][1:v]concat=n=2:v=1:a=0[v]",
                "-map",
                "[v]",
                "-map",
                "2:a",
                "-c:v",
                "libx264",
                "-t",
                "2",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&media_path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .expect("ffmpeg must be available in PATH");
        assert!(
            status.status.success(),
            "synthetic media generation failed: {}",
            String::from_utf8_lossy(&status.stderr)
        );

        // 2. Probe media
        let info = probe_media(&media_path).await.expect("probe_media");
        assert!(info.duration_ms >= 1_800 && info.duration_ms <= 2_300);
        assert_eq!(info.video_streams.len(), 1);
        assert_eq!(info.video_streams[0].width, 320);
        assert_eq!(info.video_streams[0].height, 240);
        assert_eq!(info.audio_streams.len(), 1);
        assert_eq!(info.audio_streams[0].sample_rate, 44_100);

        // 3. Stream 16kHz mono PCM directly via pipe (no temp WAV)
        let pcm = extract_audio_pcm(&media_path, None)
            .await
            .expect("extract_audio_pcm");
        assert_eq!(pcm.sample_rate, TARGET_SAMPLE_RATE);
        assert!(
            pcm.samples.len() >= 28_000 && pcm.samples.len() <= 36_000,
            "unexpected 16kHz sample count: {}",
            pcm.samples.len()
        );
        let fp = compute_audio_fingerprint(&pcm.samples);
        assert_eq!(fp.blake3_hex.len(), 64);

        // 4. Scene-cut detection should find the black -> white cut at ~1000ms
        let cuts = detect_scene_cuts(&media_path, &SceneDetectConfig::default())
            .await
            .expect("detect_scene_cuts");
        assert!(
            cuts.iter().any(|&c| (800..=1_250).contains(&c)),
            "expected scene cut near 1000ms, got {cuts:?}"
        );

        // 5. Soft-mux an SRT subtitle track into MKV and extract it back via embedded extractor
        std::fs::write(
            &srt_path,
            "1\n00:00:00,200 --> 00:00:01,500\nHello from SubForge\n",
        )
        .expect("write srt");
        mux_soft_subtitle(
            &media_path,
            &srt_path,
            &muxed_path,
            &SoftMuxOptions {
                language: Some("eng".to_string()),
                title: Some("English".to_string()),
                set_default: true,
            },
        )
        .await
        .expect("mux_soft_subtitle");

        let muxed_info = probe_media(&muxed_path).await.expect("probe muxed");
        assert_eq!(muxed_info.subtitle_streams.len(), 1);
        assert!(muxed_info.subtitle_streams[0].is_text_based);
        let sub_idx = muxed_info.subtitle_streams[0].index;

        let extracted = extract_embedded_subtitle(&muxed_path, sub_idx, "srt")
            .await
            .expect("extract_embedded_subtitle");
        assert!(
            extracted.contains("Hello from SubForge"),
            "extracted subtitle missing expected text: {extracted}"
        );

        // 6. Detect available hardware encoders and test hard-burn
        let encoders = detect_available_hw_encoders().await;
        assert!(encoders.contains(&HardwareEncoder::Libx264));
        let burned_path = dir.join("synthetic_burned.mp4");
        let used_enc = burn_hard_subtitle(
            &media_path,
            &srt_path,
            &burned_path,
            &HardBurnOptions {
                encoder: HardwareEncoder::Libx264,
                crf_or_cq: 26,
                preset: "ultrafast".to_string(),
                force_style: None,
            },
        )
        .await
        .expect("burn_hard_subtitle");
        assert_eq!(used_enc, HardwareEncoder::Libx264);
        assert!(burned_path.exists());
        let burned_info = probe_media(&burned_path).await.expect("probe burned");
        assert_eq!(burned_info.video_streams.len(), 1);
        assert_eq!(burned_info.audio_streams.len(), 1);

        // Clean up temp test artifacts
        let _ = std::fs::remove_dir_all(&dir);
    }
}
