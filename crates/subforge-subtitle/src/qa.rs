use serde::{Deserialize, Serialize};

use crate::hallucination::{detect_hallucination, HallucinationConfig, HallucinationMetrics};
use crate::layout::{is_cjk_char, is_cjk_dominant, readable_char_count};
use crate::model::{QaIssue, QaIssueKind, QaSeverity, SubtitleSegment};

/// Configuration for subtitle QA validation rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QaConfig {
    pub max_cps_cjk: f64,
    pub max_cps_latin: f64,
    pub max_chars_per_line_cjk: usize,
    pub max_chars_per_line_latin: usize,
    pub max_lines: usize,
    pub min_duration_ms: u64,
    pub max_duration_ms: u64,
    pub min_confidence: f32,
    /// When `Some(true)`, always check for empty/untranslated translations.
    /// When `None`, auto-enable translation checks if at least one segment has a translation.
    pub check_translations: Option<bool>,
    /// Optional target language code (e.g. `"zh"`, `"ja"`, `"ko"`) to strengthen
    /// untranslated residual detection.
    pub target_lang: Option<String>,
    pub hallucination: HallucinationConfig,
}

impl Default for QaConfig {
    fn default() -> Self {
        Self {
            max_cps_cjk: 12.0,
            max_cps_latin: 20.0,
            max_chars_per_line_cjk: 18,
            max_chars_per_line_latin: 42,
            max_lines: 2,
            min_duration_ms: 800,
            max_duration_ms: 7000,
            min_confidence: 0.5,
            check_translations: None,
            target_lang: None,
            hallucination: HallucinationConfig::default(),
        }
    }
}

fn is_target_cjk(target_lang: Option<&str>) -> bool {
    target_lang.is_some_and(|lang| {
        let l = lang.to_ascii_lowercase();
        l.starts_with("zh") || l.starts_with("ja") || l.starts_with("ko")
    })
}

fn normalize_for_residual_cmp(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn looks_untranslated(source: &str, translated: &str, target_lang: Option<&str>) -> bool {
    let src_norm = normalize_for_residual_cmp(source);
    let tgt_norm = normalize_for_residual_cmp(translated);

    if src_norm.chars().count() < 4 || tgt_norm.is_empty() {
        return false;
    }

    // Must contain alphabetic or CJK characters (ignore pure numbers like "2026")
    let has_letters = source
        .chars()
        .any(|c| c.is_alphabetic() || is_cjk_char(c));
    if !has_letters {
        return false;
    }

    if src_norm == tgt_norm {
        return true;
    }

    // If target language is CJK, flag translations that contain zero CJK characters
    // while having substantial Latin letters (>= 6)
    if is_target_cjk(target_lang) {
        let cjk_count = translated.chars().filter(|&c| is_cjk_char(c)).count();
        let latin_count = translated
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .count();
        if cjk_count == 0 && latin_count >= 6 {
            return true;
        }
    }

    false
}

/// Runs all subtitle QA checks and returns every detected [`QaIssue`] with segment index and severity.
pub fn run_qa(segments: &[SubtitleSegment], config: &QaConfig) -> Vec<QaIssue> {
    let mut issues = Vec::new();
    let should_check_translations = config
        .check_translations
        .unwrap_or_else(|| segments.iter().any(|s| s.translated_text.is_some()));

    for (i, seg) in segments.iter().enumerate() {
        let seg_idx = seg.idx;
        let dur_ms = seg.duration_ms();

        // 1. Overlap with next segment
        if let Some(next) = segments.get(i + 1) {
            if seg.end_ms > next.start_ms {
                let overlap_ms = seg.end_ms - next.start_ms;
                issues.push(QaIssue::new(
                    seg_idx,
                    QaIssueKind::Overlap,
                    QaSeverity::Error,
                    format!(
                        "Overlaps with next segment (#{}) by {}ms",
                        next.idx, overlap_ms
                    ),
                ));
            }
        }

        // 2. Duration bounds
        if dur_ms < config.min_duration_ms {
            issues.push(QaIssue::new(
                seg_idx,
                QaIssueKind::TooShortDuration,
                QaSeverity::Warning,
                format!("Duration {}ms is below minimum {}ms", dur_ms, config.min_duration_ms),
            ));
        }
        if dur_ms > config.max_duration_ms {
            issues.push(QaIssue::new(
                seg_idx,
                QaIssueKind::TooLongDuration,
                QaSeverity::Warning,
                format!("Duration {}ms exceeds maximum {}ms", dur_ms, config.max_duration_ms),
            ));
        }

        // Check active display text (translated if present, else source) for CPS and line length
        let primary_text = seg
            .translated_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&seg.text);

        // 3. Reading speed (CPS)
        if dur_ms > 0 {
            let chars = readable_char_count(primary_text);
            let cps = chars as f64 / (dur_ms as f64 / 1000.0);
            let max_cps = if is_cjk_dominant(primary_text) {
                config.max_cps_cjk
            } else {
                config.max_cps_latin
            };
            if cps > max_cps {
                issues.push(QaIssue::new(
                    seg_idx,
                    QaIssueKind::TooFastCps,
                    QaSeverity::Warning,
                    format!("Reading speed {:.1} CPS exceeds limit {:.1} CPS", cps, max_cps),
                ));
            }
        }

        // 4. Line length & line count (check both source and translated if present)
        let mut line_too_long_reported = false;
        let texts_to_check: Vec<&str> = match seg.translated_text.as_deref() {
            Some(t) if !t.trim().is_empty() => vec![&seg.text, t],
            _ => vec![&seg.text],
        };
        for txt in texts_to_check {
            if line_too_long_reported {
                break;
            }
            let lines: Vec<&str> = txt.lines().collect();
            let max_chars = if is_cjk_dominant(txt) {
                config.max_chars_per_line_cjk
            } else {
                config.max_chars_per_line_latin
            };
            if lines.len() > config.max_lines {
                issues.push(QaIssue::new(
                    seg_idx,
                    QaIssueKind::LineTooLong,
                    QaSeverity::Warning,
                    format!("Cue has {} lines (max {})", lines.len(), config.max_lines),
                ));
                line_too_long_reported = true;
            } else if let Some(max_len) = lines
                .iter()
                .map(|l| l.chars().count())
                .find(|&c| c > max_chars)
            {
                issues.push(QaIssue::new(
                    seg_idx,
                    QaIssueKind::LineTooLong,
                    QaSeverity::Warning,
                    format!("Line length {} exceeds limit {} chars", max_len, max_chars),
                ));
                line_too_long_reported = true;
            }
        }

        // 5 & 6. Empty translation & untranslated residual
        if should_check_translations && !seg.text.trim().is_empty() {
            match seg.translated_text.as_deref().map(str::trim) {
                None | Some("") => {
                    issues.push(QaIssue::new(
                        seg_idx,
                        QaIssueKind::EmptyTranslation,
                        QaSeverity::Error,
                        "Translation is missing or empty",
                    ));
                }
                Some(translated) => {
                    if looks_untranslated(&seg.text, translated, config.target_lang.as_deref()) {
                        issues.push(QaIssue::new(
                            seg_idx,
                            QaIssueKind::UntranslatedResidual,
                            QaSeverity::Warning,
                            "Translation appears untranslated or retains source language",
                        ));
                    }
                }
            }
        }

        // 7. Hallucination heuristic check on source text
        let metrics = HallucinationMetrics::from_text(&seg.text);
        let report = detect_hallucination(&metrics, &config.hallucination);
        if report.is_hallucination {
            issues.push(QaIssue::new(
                seg_idx,
                QaIssueKind::SuspectedHallucination,
                QaSeverity::Warning,
                format!("Suspected ASR hallucination: {:?}", report.reasons),
            ));
        }

        // 8. Low confidence
        if seg.confidence < config.min_confidence {
            issues.push(QaIssue::new(
                seg_idx,
                QaIssueKind::LowConfidence,
                QaSeverity::Warning,
                format!(
                    "ASR confidence {:.2} is below threshold {:.2}",
                    seg.confidence, config.min_confidence
                ),
            ));
        }
    }

    issues
}

/// Runs QA checks, populates each segment's `qa_flags`, and returns all detected [`QaIssue`]s.
pub fn apply_qa(segments: &mut [SubtitleSegment], config: &QaConfig) -> Vec<QaIssue> {
    let issues = run_qa(segments, config);
    for seg in segments.iter_mut() {
        seg.qa_flags.clear();
    }
    for issue in &issues {
        if let Some(seg) = segments.iter_mut().find(|s| s.idx == issue.segment_idx) {
            if !seg.qa_flags.contains(&issue.kind) {
                seg.qa_flags.push(issue.kind);
            }
        }
    }
    issues
}
