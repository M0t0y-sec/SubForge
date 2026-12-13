use serde::{Deserialize, Serialize};

use crate::model::SubtitleSegment;
use crate::segmenter::join_words;

/// Configuration for typography wrapping, duration clamping, CPS enforcement, and scene-cut snapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutConfig {
    /// Maximum characters per line for CJK text (default: 18).
    pub max_chars_per_line_cjk: usize,
    /// Maximum characters per line for Latin/alphabetic text (default: 42).
    pub max_chars_per_line_latin: usize,
    /// Maximum lines per cue (default: 2).
    pub max_lines: usize,
    /// Maximum reading speed in characters per second for CJK (default: 12.0).
    pub max_cps_cjk: f64,
    /// Maximum reading speed in characters per second for Latin (default: 20.0).
    pub max_cps_latin: f64,
    /// Minimum cue display duration in milliseconds (default: 800).
    pub min_duration_ms: u64,
    /// Maximum cue display duration in milliseconds (default: 7000).
    pub max_duration_ms: u64,
    /// Snap cue boundaries to scene cuts within this many milliseconds (default: 250).
    pub scene_cut_snap_threshold_ms: u64,
    /// Minimum gap between consecutive cues in milliseconds (default: 40).
    pub min_gap_ms: u64,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            max_chars_per_line_cjk: 18,
            max_chars_per_line_latin: 42,
            max_lines: 2,
            max_cps_cjk: 12.0,
            max_cps_latin: 20.0,
            min_duration_ms: 800,
            max_duration_ms: 7000,
            scene_cut_snap_threshold_ms: 250,
            min_gap_ms: 40,
        }
    }
}

/// Returns true if `c` is a CJK Unified Ideograph, Hiragana, Katakana, Hangul, or CJK symbol/punctuation.
pub fn is_cjk_char(c: char) -> bool {
    let u = c as u32;
    (0x4E00..=0x9FFF).contains(&u) // CJK Unified Ideographs
        || (0x3400..=0x4DBF).contains(&u) // CJK Extension A
        || (0x3040..=0x309F).contains(&u) // Hiragana
        || (0x30A0..=0x30FF).contains(&u) // Katakana
        || (0xAC00..=0xD7AF).contains(&u) // Hangul Syllables
        || (0x3000..=0x303F).contains(&u) // CJK Symbols and Punctuation
        || (0xFF00..=0xFFEF).contains(&u) // Halfwidth and Fullwidth Forms
}

/// Returns true if the text is predominantly CJK (Chinese/Japanese/Korean).
pub fn is_cjk_dominant(text: &str) -> bool {
    let mut cjk = 0usize;
    let mut non_cjk_alpha = 0usize;
    for c in text.chars() {
        if is_cjk_char(c) {
            cjk += 1;
        } else if c.is_alphabetic() {
            non_cjk_alpha += 1;
        }
    }
    cjk > 0 && cjk * 3 >= non_cjk_alpha
}

/// Computes effective character count for CPS calculation (excluding line breaks).
pub fn readable_char_count(text: &str) -> usize {
    text.chars().filter(|&c| c != '\n' && c != '\r').count()
}

/// Wraps text cleanly according to language-specific character limits and max line count.
///
/// - CJK text wraps at `max_chars_cjk` characters per line, preferring punctuation breaks
///   and balanced line lengths.
/// - Latin text wraps at `max_chars_latin` characters per line on word boundaries, aiming
///   for visually balanced lines when splitting into 2 lines.
pub fn wrap_text(
    text: &str,
    max_chars_cjk: usize,
    max_chars_latin: usize,
    max_lines: usize,
) -> String {
    let normalized = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(if is_cjk_dominant(text) { "" } else { " " });

    if normalized.is_empty() {
        return String::new();
    }

    let max_lines = max_lines.max(1);
    if is_cjk_dominant(&normalized) {
        wrap_cjk(&normalized, max_chars_cjk.max(1), max_lines)
    } else {
        wrap_latin(&normalized, max_chars_latin.max(1), max_lines)
    }
}

fn is_cjk_break_after(c: char) -> bool {
    matches!(
        c,
        '，' | '。' | '！' | '？' | '、' | '；' | '：' | ',' | '.' | '!' | '?' | ';' | ':' | ' '
    )
}

fn wrap_cjk(text: &str, max_chars: usize, max_lines: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_lines == 1 {
        return text.to_string();
    }

    // Balanced 2-line split when text fits cleanly into 2 lines.
    if max_lines == 2 && chars.len() <= max_chars * 2 {
        let min_split = chars.len().saturating_sub(max_chars).max(1);
        let max_split = max_chars.min(chars.len().saturating_sub(1));
        let ideal = chars.len() / 2;

        // Prefer breaking immediately after punctuation closest to the midpoint.
        let mut best_punct: Option<(usize, usize)> = None;
        for split in min_split..=max_split {
            if is_cjk_break_after(chars[split - 1]) {
                let dist = split.abs_diff(ideal);
                if best_punct.is_none_or(|(_, best_d)| dist < best_d) {
                    best_punct = Some((split, dist));
                }
            }
        }

        let split_at = best_punct
            .map(|(idx, _)| idx)
            .unwrap_or_else(|| ideal.clamp(min_split, max_split));

        let line1: String = chars[..split_at].iter().collect();
        let line2: String = chars[split_at..].iter().collect();
        return format!("{}\n{}", line1.trim(), line2.trim());
    }

    // Greedy wrap up to max_lines
    let mut lines: Vec<String> = Vec::with_capacity(max_lines);
    let mut pos = 0;
    while pos < chars.len() {
        let remaining = chars.len() - pos;
        if lines.len() + 1 == max_lines || remaining <= max_chars {
            let tail: String = chars[pos..].iter().collect();
            lines.push(tail.trim().to_string());
            break;
        }
        let end = (pos + max_chars).min(chars.len());
        // Look back up to 5 chars for punctuation
        let mut split = end;
        for cand in (pos + (max_chars / 2).max(1)..=end).rev() {
            if is_cjk_break_after(chars[cand - 1]) {
                split = cand;
                break;
            }
        }
        let chunk: String = chars[pos..split].iter().collect();
        lines.push(chunk.trim().to_string());
        pos = split;
    }

    lines.join("\n")
}

fn wrap_latin(text: &str, max_chars: usize, max_lines: usize) -> String {
    let total_chars = text.chars().count();
    if total_chars <= max_chars || max_lines == 1 {
        return text.to_string();
    }

    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= 1 {
        // Ultra-long single token: split by character count
        let chars: Vec<char> = text.chars().collect();
        let mut lines = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if lines.len() + 1 == max_lines {
                lines.push(chars[i..].iter().collect::<String>());
                break;
            }
            let end = (i + max_chars).min(chars.len());
            lines.push(chars[i..end].iter().collect::<String>());
            i = end;
        }
        return lines.join("\n");
    }

    // Balanced 2-line word wrap when possible
    if max_lines == 2 {
        let mut best_split: Option<(usize, usize)> = None;
        for split in 1..words.len() {
            let l1 = words[..split].join(" ");
            let l2 = words[split..].join(" ");
            let c1 = l1.chars().count();
            let c2 = l2.chars().count();
            if c1 <= max_chars && c2 <= max_chars {
                let diff = c1.abs_diff(c2);
                // Slight preference for breaking after punctuation
                let punct_bonus = usize::from(
                    words[split - 1]
                        .chars()
                        .last()
                        .is_some_and(|c| matches!(c, ',' | '.' | ';' | ':' | '!' | '?')),
                ) * 4;
                let score = diff.saturating_sub(punct_bonus);
                if best_split.is_none_or(|(_, best_s)| score < best_s) {
                    best_split = Some((split, score));
                }
            }
        }
        if let Some((split, _)) = best_split {
            return format!("{}\n{}", words[..split].join(" "), words[split..].join(" "));
        }
    }

    // General greedy word wrap up to max_lines
    let mut lines: Vec<String> = Vec::with_capacity(max_lines);
    let mut cur = String::new();
    for (idx, word) in words.iter().enumerate() {
        if lines.len() + 1 == max_lines {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(&words[idx..].join(" "));
            break;
        }
        let added = if cur.is_empty() {
            word.chars().count()
        } else {
            cur.chars().count() + 1 + word.chars().count()
        };
        if added <= max_chars || cur.is_empty() {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }

    lines.join("\n")
}

/// Splits a segment that exceeds `max_duration_ms` into balanced child segments.
fn split_overlong_segment(seg: &SubtitleSegment, max_duration_ms: u64) -> Vec<SubtitleSegment> {
    let dur = seg.duration_ms();
    if dur <= max_duration_ms || max_duration_ms == 0 {
        return vec![seg.clone()];
    }

    let parts = dur.div_ceil(max_duration_ms) as usize;
    if parts <= 1 {
        return vec![seg.clone()];
    }

    // Prefer splitting using word timings when available
    if seg.words.len() >= parts {
        let mut result = Vec::with_capacity(parts);
        let chunk_size = seg.words.len().div_ceil(parts);
        for chunk in seg.words.chunks(chunk_size) {
            if chunk.is_empty() {
                continue;
            }
            let start_ms = chunk.first().map(|w| w.start_ms).unwrap_or(seg.start_ms);
            let end_ms = chunk.last().map(|w| w.end_ms).unwrap_or(seg.end_ms);
            let mut s = seg.clone();
            s.start_ms = start_ms;
            s.end_ms = end_ms;
            s.text = join_words(chunk);
            s.words = chunk.to_vec();
            s.translated_text = None;
            result.push(s);
        }
        if !result.is_empty() {
            return result;
        }
    }

    // Fallback: proportional text split
    let text_parts = split_text_evenly(&seg.text, parts);
    let trans_parts = seg
        .translated_text
        .as_deref()
        .map(|t| split_text_evenly(t, text_parts.len()));

    let actual_parts = text_parts.len().max(1);
    let slice_ms = dur / actual_parts as u64;
    let mut out = Vec::with_capacity(actual_parts);
    for i in 0..actual_parts {
        let s_ms = seg.start_ms + slice_ms * i as u64;
        let e_ms = if i + 1 == actual_parts {
            seg.end_ms
        } else {
            (seg.start_ms + slice_ms * (i + 1) as u64).min(seg.end_ms)
        };
        let mut piece = seg.clone();
        piece.start_ms = s_ms;
        piece.end_ms = e_ms;
        piece.text = text_parts[i].clone();
        piece.translated_text = trans_parts.as_ref().and_then(|v| v.get(i).cloned());
        piece.words.clear();
        out.push(piece);
    }
    out
}

fn split_text_evenly(text: &str, parts: usize) -> Vec<String> {
    if parts <= 1 {
        return vec![text.to_string()];
    }
    if is_cjk_dominant(text) {
        let chars: Vec<char> = text.chars().collect();
        if chars.len() < parts * 2 {
            return vec![text.to_string()];
        }
        let step = chars.len().div_ceil(parts);
        chars
            .chunks(step)
            .map(|c| c.iter().collect::<String>().trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.len() < parts * 2 {
            return vec![text.to_string()];
        }
        let step = words.len().div_ceil(parts);
        words
            .chunks(step)
            .map(|w| w.join(" "))
            .filter(|s| !s.is_empty())
            .collect()
    }
}

fn nearest_scene_cut(ts_ms: u64, sorted_cuts: &[u64], threshold_ms: u64) -> Option<u64> {
    if sorted_cuts.is_empty() || threshold_ms == 0 {
        return None;
    }
    let idx = sorted_cuts.partition_point(|&c| c < ts_ms);
    let mut best: Option<(u64, u64)> = None;
    for candidate_idx in [idx.saturating_sub(1), idx] {
        if let Some(&cut) = sorted_cuts.get(candidate_idx) {
            let diff = cut.abs_diff(ts_ms);
            if diff <= threshold_ms && best.is_none_or(|(_, d)| diff < d) {
                best = Some((cut, diff));
            }
        }
    }
    best.map(|(cut, _)| cut)
}

/// Applies SubForge's typography and timing layout rules:
/// 1. Splits cues longer than `max_duration_ms`.
/// 2. Snaps start/end boundaries to scene cuts within `scene_cut_snap_threshold_ms`.
/// 3. Enforces `min_duration_ms` and CPS reading-speed comfort by extending into available silence.
/// 4. Eliminates overlaps while preserving `min_gap_ms`.
/// 5. Wraps both source and translated text per-language (`<= 18` CJK, `<= 42` Latin, max 2 lines).
pub fn layout_segments(
    segments: &[SubtitleSegment],
    scene_cuts_ms: &[u64],
    config: &LayoutConfig,
) -> Vec<SubtitleSegment> {
    if segments.is_empty() {
        return Vec::new();
    }

    let mut cuts = scene_cuts_ms.to_vec();
    cuts.sort_unstable();
    cuts.dedup();

    // 1. Expand overlong segments
    let mut laid_out: Vec<SubtitleSegment> = Vec::with_capacity(segments.len());
    for seg in segments {
        laid_out.extend(split_overlong_segment(seg, config.max_duration_ms));
    }

    // Ensure sorted by start time
    laid_out.sort_by_key(|s| (s.start_ms, s.end_ms));

    // 2. Scene-cut snapping
    if !cuts.is_empty() && config.scene_cut_snap_threshold_ms > 0 {
        for seg in &mut laid_out {
            if let Some(snapped_start) =
                nearest_scene_cut(seg.start_ms, &cuts, config.scene_cut_snap_threshold_ms)
            {
                if snapped_start < seg.end_ms
                    && seg.end_ms.saturating_sub(snapped_start) >= config.min_duration_ms / 2
                {
                    seg.start_ms = snapped_start;
                }
            }
            if let Some(snapped_end) =
                nearest_scene_cut(seg.end_ms, &cuts, config.scene_cut_snap_threshold_ms)
            {
                let target_end = snapped_end.saturating_sub(config.min_gap_ms);
                if target_end > seg.start_ms
                    && target_end.saturating_sub(seg.start_ms) >= config.min_duration_ms / 2
                {
                    seg.end_ms = target_end;
                }
            }
        }
    }

    // 3. Enforce min_duration_ms, max_duration_ms, CPS extension into silence, and non-overlap
    let len = laid_out.len();
    for i in 0..len {
        let next_start = if i + 1 < len {
            Some(laid_out[i + 1].start_ms)
        } else {
            None
        };

        let seg = &mut laid_out[i];
        if seg.end_ms < seg.start_ms {
            seg.end_ms = seg.start_ms;
        }

        // Compute desired duration from min_duration_ms and CPS of primary displayed text
        let primary_text = seg
            .translated_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&seg.text);
        let chars = readable_char_count(primary_text);
        let max_cps = if is_cjk_dominant(primary_text) {
            config.max_cps_cjk
        } else {
            config.max_cps_latin
        };
        let cps_needed_ms = if max_cps > 0.0 {
            ((chars as f64 / max_cps) * 1000.0).ceil() as u64
        } else {
            0
        };

        let desired_dur = seg
            .duration_ms()
            .max(config.min_duration_ms)
            .max(cps_needed_ms)
            .min(config.max_duration_ms);

        let mut desired_end = seg.start_ms.saturating_add(desired_dur);
        if let Some(ns) = next_start {
            let max_allowed = ns.saturating_sub(config.min_gap_ms);
            if max_allowed > seg.start_ms {
                desired_end = desired_end.min(max_allowed);
            } else {
                desired_end = ns;
            }
        }

        // Never exceed max_duration_ms
        desired_end = desired_end.min(seg.start_ms.saturating_add(config.max_duration_ms));
        if desired_end >= seg.start_ms {
            seg.end_ms = desired_end;
        }
    }

    // Final overlap cleanup pass & line wrapping
    for i in 0..len {
        if i + 1 < len {
            let next_start = laid_out[i + 1].start_ms;
            if laid_out[i].end_ms > next_start {
                laid_out[i].end_ms = next_start;
            }
        }
        let seg = &mut laid_out[i];
        seg.idx = i + 1;
        seg.text = wrap_text(
            &seg.text,
            config.max_chars_per_line_cjk,
            config.max_chars_per_line_latin,
            config.max_lines,
        );
        if let Some(ref translated) = seg.translated_text {
            seg.translated_text = Some(wrap_text(
                translated,
                config.max_chars_per_line_cjk,
                config.max_chars_per_line_latin,
                config.max_lines,
            ));
        }
    }

    laid_out
}
