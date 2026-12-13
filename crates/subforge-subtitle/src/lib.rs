//! Canonical subtitle models, format parsers/serializers, semantic segmentation,
//! typography layout, QA validation, and Whisper hallucination detection for SubForge.

pub mod error;
pub mod formats;
pub mod hallucination;
pub mod layout;
pub mod model;
pub mod qa;
pub mod segmenter;

pub use error::{Result, SubtitleError};
pub use formats::{
    format_ass, format_ass_timestamp, format_lrc, format_lrc_timestamp, format_srt,
    format_srt_timestamp, format_subtitles, format_txt, format_vtt, format_vtt_timestamp,
    parse_ass, parse_lrc, parse_srt, parse_subtitles, parse_timestamp_ms, parse_txt, parse_vtt,
};
pub use hallucination::{
    compute_compression_ratio, detect_hallucination, detect_repeated_ngrams,
    match_known_phantom_phrase, HallucinationConfig, HallucinationMetrics, HallucinationReason,
    HallucinationReport,
};
pub use layout::{is_cjk_char, is_cjk_dominant, layout_segments, readable_char_count, wrap_text, LayoutConfig};
pub use model::{
    sidecar_subtitle_path, AssStyleConfig, BilingualMode, QaIssue, QaIssueKind, QaSeverity,
    SubtitleFormat, SubtitleSegment, WordTiming,
};
pub use qa::{apply_qa, run_qa, QaConfig};
pub use segmenter::{join_words, merge_or_split_segments, segment_words_into_cues, SegmentationConfig};

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_segments() -> Vec<SubtitleSegment> {
        let mut s1 = SubtitleSegment::new(1, 1_250, 3_800, "Hello world, welcome to SubForge.");
        s1.translated_text = Some("你好世界，欢迎使用 SubForge。".to_string());
        s1.speaker = Some("Alice".to_string());

        let mut s2 = SubtitleSegment::new(2, 4_100, 6_900, "Fast pipelines keep translations accurate.");
        s2.translated_text = Some("高速流水线让翻译保持准确。".to_string());
        s2.speaker = Some("Bob".to_string());

        vec![s1, s2]
    }

    #[test]
    fn srt_round_trip() {
        let segs = sample_segments();
        let srt = format_srt(&segs, BilingualMode::SourceOnly);
        let parsed = parse_srt(&srt).expect("parse srt");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].start_ms, 1_250);
        assert_eq!(parsed[0].end_ms, 3_800);
        assert_eq!(parsed[0].text, segs[0].text);
        assert_eq!(parsed[1].start_ms, 4_100);
        assert_eq!(parsed[1].end_ms, 6_900);
        assert_eq!(parsed[1].text, segs[1].text);
    }

    #[test]
    fn vtt_round_trip() {
        let segs = sample_segments();
        let vtt = format_vtt(&segs, BilingualMode::SourceOnly);
        assert!(vtt.starts_with("WEBVTT"));
        let parsed = parse_vtt(&vtt).expect("parse vtt");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].start_ms, 1_250);
        assert_eq!(parsed[0].text, segs[0].text);
        assert_eq!(parsed[1].end_ms, 6_900);
    }

    #[test]
    fn ass_bilingual_round_trip() {
        let segs = sample_segments();
        let style = AssStyleConfig::default();
        let ass = format_ass(&segs, BilingualMode::BilingualTopTarget, &style);
        assert!(ass.contains("[V4+ Styles]"));
        assert!(ass.contains("Style: Default,"));
        assert!(ass.contains("Style: Secondary,"));
        assert!(ass.contains("\\N{\\rSecondary}"));

        let parsed = parse_ass(&ass).expect("parse ass");
        assert_eq!(parsed.len(), 2);
        // ASS has 10ms centisecond precision
        assert_eq!(parsed[0].start_ms, 1_250);
        assert_eq!(parsed[0].end_ms, 3_800);
        assert_eq!(parsed[0].text, segs[0].text);
        assert_eq!(parsed[0].translated_text, segs[0].translated_text);
        assert_eq!(parsed[0].speaker.as_deref(), Some("Alice"));
    }

    #[test]
    fn lrc_round_trip() {
        let segs = sample_segments();
        let lrc = format_lrc(&segs, BilingualMode::SourceOnly);
        let parsed = parse_lrc(&lrc).expect("parse lrc");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].start_ms, 1_250);
        assert_eq!(parsed[0].end_ms, 4_100);
        assert_eq!(parsed[0].text, segs[0].text);
        assert_eq!(parsed[1].start_ms, 4_100);
        assert_eq!(parsed[1].text, segs[1].text);
    }

    #[test]
    fn txt_round_trip() {
        let segs = sample_segments();
        let txt = format_txt(&segs, BilingualMode::SourceOnly);
        let parsed = parse_txt(&txt).expect("parse txt");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].text, segs[0].text);
        assert_eq!(parsed[1].text, segs[1].text);
    }

    #[test]
    fn unified_format_dispatch_and_sidecar_path() {
        let segs = sample_segments();
        for fmt in [
            SubtitleFormat::Srt,
            SubtitleFormat::Ass,
            SubtitleFormat::Vtt,
            SubtitleFormat::Lrc,
            SubtitleFormat::Txt,
        ] {
            let rendered = format_subtitles(&segs, fmt, BilingualMode::SourceOnly, None);
            let parsed = parse_subtitles(&rendered, fmt).expect("parse unified");
            assert_eq!(parsed.len(), 2, "failed for {fmt:?}");
        }

        let p = sidecar_subtitle_path("D:/Videos/movie.mkv", Some("zh-en"), SubtitleFormat::Ass);
        assert_eq!(p.file_name().unwrap().to_str().unwrap(), "movie.zh-en.ass");
    }

    #[test]
    fn cjk_and_latin_wrapping_rules() {
        // CJK > 18 chars wraps into <= 2 balanced lines, each <= 18 chars
        let cjk = "今天我们来测试一款高性能视频字幕翻译软件的自动换行功能";
        let wrapped_cjk = wrap_text(cjk, 18, 42, 2);
        let lines: Vec<&str> = wrapped_cjk.lines().collect();
        assert_eq!(lines.len(), 2);
        for line in &lines {
            assert!(
                line.chars().count() <= 18,
                "CJK line exceeded 18 chars: {line}"
            );
        }

        // Latin > 42 chars wraps into <= 2 balanced lines on word boundaries, each <= 42 chars
        let en = "SubForge streams audio directly from FFmpeg without writing temp WAV files.";
        let wrapped_en = wrap_text(en, 18, 42, 2);
        let en_lines: Vec<&str> = wrapped_en.lines().collect();
        assert_eq!(en_lines.len(), 2);
        for line in &en_lines {
            assert!(
                line.chars().count() <= 42,
                "Latin line exceeded 42 chars: {line}"
            );
        }
    }

    #[test]
    fn layout_duration_cps_and_scene_cut_snapping() {
        let mut s1 = SubtitleSegment::new(1, 1_000, 1_300, "Short cue."); // 300ms -> extended to >= 800ms
        s1.translated_text = Some("短字幕。".to_string());

        let mut s2 = SubtitleSegment::new(2, 3_120, 5_000, "Near scene cut.");
        s2.translated_text = Some("靠近镜头切换点。".to_string());

        // Overlong 12s segment -> should split into two <= 7000ms segments
        let s3 = SubtitleSegment::new(
            3,
            8_000,
            20_000,
            "One two three four five six seven eight nine ten eleven twelve.",
        );

        let scene_cuts = vec![3_000, 5_100];
        let cfg = LayoutConfig::default();
        let laid = layout_segments(&[s1, s2, s3], &scene_cuts, &cfg);

        assert!(laid[0].duration_ms() >= cfg.min_duration_ms);
        assert_eq!(laid[1].start_ms, 3_000, "should snap to 3000ms scene cut");
        // s3 was 12s and should be split so no segment exceeds 7000ms
        assert!(laid.len() >= 4);
        for seg in &laid {
            assert!(
                seg.duration_ms() <= cfg.max_duration_ms,
                "segment {} exceeded max duration: {}ms",
                seg.idx,
                seg.duration_ms()
            );
        }
    }

    #[test]
    fn semantic_word_segmentation() {
        let words = vec![
            WordTiming::new("Hello", 0, 400, 0.98),
            WordTiming::new("world.", 420, 900, 0.97),
            WordTiming::new("How", 1_600, 1_850, 0.95),
            WordTiming::new("are", 1_860, 2_050, 0.96),
            WordTiming::new("you?", 2_060, 2_500, 0.94),
        ];
        let cues = segment_words_into_cues(&words, &SegmentationConfig::default());
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "Hello world.");
        assert_eq!(cues[0].start_ms, 0);
        assert_eq!(cues[0].end_ms, 900);
        assert_eq!(cues[1].text, "How are you?");
        assert_eq!(cues[1].start_ms, 1_600);
        assert_eq!(cues[1].end_ms, 2_500);
    }

    #[test]
    fn qa_detects_all_issue_kinds() {
        let mut s1 = SubtitleSegment::new(1, 0, 500, "A very fast sentence that has far too many characters to read quickly in half a second.");
        s1.translated_text = Some("这是一条在半秒钟内绝对无法读完的超长中文字幕测试句子".to_string());
        s1.confidence = 0.25; // LowConfidence

        // Overlaps with s1 (start 400 < 500), TooLongDuration (9000ms), EmptyTranslation
        let mut s2 = SubtitleSegment::new(2, 400, 9_400, "Missing translation here.");
        s2.translated_text = Some("   ".to_string());

        // UntranslatedResidual (identical English text when target is zh)
        let mut s3 = SubtitleSegment::new(3, 10_000, 12_500, "This line was never translated.");
        s3.translated_text = Some("This line was never translated.".to_string());

        // SuspectedHallucination (repeated loop)
        let mut s4 = SubtitleSegment::new(
            4,
            13_000,
            16_000,
            "thank you very much thank you very much thank you very much thank you very much",
        );
        s4.translated_text = Some("非常感谢".to_string());

        let mut segs = vec![s1, s2, s3, s4];
        let cfg = QaConfig {
            check_translations: Some(true),
            target_lang: Some("zh".to_string()),
            ..QaConfig::default()
        };

        let issues = apply_qa(&mut segs, &cfg);
        let kinds: Vec<QaIssueKind> = issues.iter().map(|i| i.kind).collect();

        assert!(kinds.contains(&QaIssueKind::Overlap), "missing Overlap");
        assert!(kinds.contains(&QaIssueKind::TooShortDuration), "missing TooShortDuration");
        assert!(kinds.contains(&QaIssueKind::TooLongDuration), "missing TooLongDuration");
        assert!(kinds.contains(&QaIssueKind::TooFastCps), "missing TooFastCps");
        assert!(kinds.contains(&QaIssueKind::LineTooLong), "missing LineTooLong");
        assert!(kinds.contains(&QaIssueKind::EmptyTranslation), "missing EmptyTranslation");
        assert!(kinds.contains(&QaIssueKind::UntranslatedResidual), "missing UntranslatedResidual");
        assert!(kinds.contains(&QaIssueKind::SuspectedHallucination), "missing SuspectedHallucination");
        assert!(kinds.contains(&QaIssueKind::LowConfidence), "missing LowConfidence");

        // Verify qa_flags were populated onto segments
        assert!(segs[0].qa_flags.contains(&QaIssueKind::LowConfidence));
        assert!(segs[1].qa_flags.contains(&QaIssueKind::EmptyTranslation));
        assert!(segs[2].qa_flags.contains(&QaIssueKind::UntranslatedResidual));
        assert!(segs[3].qa_flags.contains(&QaIssueKind::SuspectedHallucination));
    }

    #[test]
    fn hallucination_detection_thresholds_and_loops() {
        let cfg = HallucinationConfig::default();

        // Clean speech should pass
        let clean = HallucinationMetrics {
            text: "Today we are going to build a reliable video subtitle pipeline.".to_string(),
            avg_logprob: Some(-0.25),
            no_speech_prob: Some(0.05),
            compression_ratio: None,
        };
        let clean_report = detect_hallucination(&clean, &cfg);
        assert!(!clean_report.is_hallucination);

        // Low avg_logprob + high no_speech_prob + high compression ratio
        let noisy = HallucinationMetrics {
            text: "hello world hello world hello world hello world hello world hello world hello world hello world hello world hello world".to_string(),
            avg_logprob: Some(-1.45),
            no_speech_prob: Some(0.85),
            compression_ratio: None,
        };
        let noisy_report = detect_hallucination(&noisy, &cfg);
        assert!(noisy_report.is_hallucination);
        assert!(noisy_report.compression_ratio > 2.4);
        assert!(noisy_report
            .reasons
            .iter()
            .any(|r| matches!(r, HallucinationReason::HighCompressionRatio(_))));
        assert!(noisy_report
            .reasons
            .iter()
            .any(|r| matches!(r, HallucinationReason::LowAvgLogprob(_))));
        assert!(noisy_report
            .reasons
            .iter()
            .any(|r| matches!(r, HallucinationReason::HighNoSpeechProb(_))));
        assert!(noisy_report
            .reasons
            .iter()
            .any(|r| matches!(r, HallucinationReason::RepeatedNGram(_))));

        // CJK repeated n-gram loop
        let cjk_loop = HallucinationMetrics::from_text("谢谢观看谢谢观看谢谢观看谢谢观看");
        let cjk_report = detect_hallucination(&cjk_loop, &cfg);
        assert!(cjk_report.is_hallucination);
        assert!(cjk_report
            .reasons
            .iter()
            .any(|r| matches!(r, HallucinationReason::RepeatedNGram(_))));
    }
}
