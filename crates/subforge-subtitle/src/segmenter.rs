use serde::{Deserialize, Serialize};

use crate::layout::is_cjk_char;
use crate::model::{SubtitleSegment, WordTiming};

/// Configuration for punctuation- and pause-aware semantic cue segmentation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SegmentationConfig {
    pub max_cue_duration_ms: u64,
    pub min_cue_duration_ms: u64,
    pub pause_split_ms: u64,
    pub merge_gap_ms: u64,
    pub max_chars_cjk: usize,
    pub max_chars_latin: usize,
}

impl Default for SegmentationConfig {
    fn default() -> Self {
        Self {
            max_cue_duration_ms: 6000,
            min_cue_duration_ms: 800,
            pause_split_ms: 500,
            merge_gap_ms: 250,
            max_chars_cjk: 36,
            max_chars_latin: 84,
        }
    }
}

fn ends_with_strong_punct(text: &str) -> bool {
    let trimmed = text.trim_end_matches(|c: char| matches!(c, '"' | '\'' | ')' | '”' | '’' | '）' | '》'));
    trimmed
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…'))
}

fn ends_with_weak_punct(text: &str) -> bool {
    let trimmed = text.trim_end();
    trimmed
        .chars()
        .last()
        .is_some_and(|c| matches!(c, ',' | ';' | ':' | '，' | '；' | '：' | '、'))
}

/// Joins word tokens cleanly without injecting spaces between adjacent CJK characters
/// or before punctuation.
pub fn join_words(words: &[WordTiming]) -> String {
    let mut out = String::new();
    for w in words {
        let token = w.word.trim();
        if token.is_empty() {
            continue;
        }
        if out.is_empty() {
            out.push_str(token);
            continue;
        }
        let prev_char = out.chars().last().unwrap_or(' ');
        let next_char = token.chars().next().unwrap_or(' ');
        let no_space = is_cjk_char(prev_char) && is_cjk_char(next_char)
            || matches!(
                next_char,
                '.' | ',' | '!' | '?' | ';' | ':' | '。' | '，' | '！' | '？' | '；' | '：' | '、'
                    | ')' | ']' | '）' | '》' | '”' | '’'
            )
            || matches!(prev_char, '(' | '[' | '（' | '《' | '“' | '‘');
        if !no_space {
            out.push(' ');
        }
        out.push_str(token);
    }
    out
}

fn is_cjk_words(words: &[WordTiming]) -> bool {
    let mut cjk = 0usize;
    let mut latin = 0usize;
    for w in words {
        for c in w.word.chars() {
            if is_cjk_char(c) {
                cjk += 1;
            } else if c.is_ascii_alphabetic() {
                latin += 1;
            }
        }
    }
    cjk > 0 && cjk * 3 >= latin
}

fn words_to_segment(idx: usize, words: Vec<WordTiming>) -> SubtitleSegment {
    let start_ms = words.first().map(|w| w.start_ms).unwrap_or(0);
    let end_ms = words.last().map(|w| w.end_ms).unwrap_or(start_ms);
    let text = join_words(&words);
    let confidence = if words.is_empty() {
        1.0
    } else {
        words.iter().map(|w| w.probability).sum::<f32>() / words.len() as f32
    };
    SubtitleSegment {
        idx,
        start_ms,
        end_ms,
        text,
        translated_text: None,
        words,
        speaker: None,
        confidence,
        qa_flags: Vec::new(),
    }
}

/// Groups word-level timings into semantically natural subtitle cues using
/// sentence punctuation, pause gaps, character budgets, and duration bounds.
pub fn segment_words_into_cues(
    words: &[WordTiming],
    config: &SegmentationConfig,
) -> Vec<SubtitleSegment> {
    if words.is_empty() {
        return Vec::new();
    }

    let mut raw_groups: Vec<Vec<WordTiming>> = Vec::new();
    let mut current: Vec<WordTiming> = Vec::new();

    for word in words {
        if word.word.trim().is_empty() {
            continue;
        }

        if let Some(prev) = current.last() {
            let pause = word.start_ms.saturating_sub(prev.end_ms);
            let group_start = current.first().map(|w| w.start_ms).unwrap_or(word.start_ms);
            let projected_dur = word.end_ms.saturating_sub(group_start);

            let projected_text = {
                let mut tmp = current.clone();
                tmp.push(word.clone());
                join_words(&tmp)
            };
            let max_chars = if is_cjk_words(&current) {
                config.max_chars_cjk
            } else {
                config.max_chars_latin
            };
            let projected_chars = projected_text.chars().count();

            let hit_pause = pause >= config.pause_split_ms;
            let hit_duration = projected_dur > config.max_cue_duration_ms;
            let hit_chars = projected_chars > max_chars;
            let soft_break = ends_with_weak_punct(&prev.word)
                && (projected_dur > (config.max_cue_duration_ms * 7 / 10)
                    || projected_chars > (max_chars * 7 / 10));

            if hit_pause || hit_duration || hit_chars || soft_break {
                // If hitting hard duration/char limit and there was a recent weak punctuation
                // inside `current`, prefer splitting right after that weak punctuation.
                if (hit_duration || hit_chars) && !hit_pause && current.len() > 2 {
                    if let Some(split_pos) = current
                        .iter()
                        .enumerate()
                        .skip(1)
                        .rev()
                        .find(|(_, w)| ends_with_weak_punct(&w.word))
                        .map(|(i, _)| i + 1)
                    {
                        let tail = current.split_off(split_pos);
                        raw_groups.push(std::mem::take(&mut current));
                        current = tail;
                    } else {
                        raw_groups.push(std::mem::take(&mut current));
                    }
                } else {
                    raw_groups.push(std::mem::take(&mut current));
                }
            }
        }

        current.push(word.clone());

        if ends_with_strong_punct(&word.word) {
            raw_groups.push(std::mem::take(&mut current));
        }
    }

    if !current.is_empty() {
        raw_groups.push(current);
    }

    // Merge very short orphan cues with an adjacent cue if gap & budget allow.
    let mut merged: Vec<Vec<WordTiming>> = Vec::with_capacity(raw_groups.len());
    for group in raw_groups {
        if let Some(prev) = merged.last_mut() {
            let prev_start = prev.first().map(|w| w.start_ms).unwrap_or(0);
            let prev_end = prev.last().map(|w| w.end_ms).unwrap_or(prev_start);
            let prev_dur = prev_end.saturating_sub(prev_start);
            let cur_start = group.first().map(|w| w.start_ms).unwrap_or(prev_end);
            let cur_end = group.last().map(|w| w.end_ms).unwrap_or(cur_start);
            let cur_dur = cur_end.saturating_sub(cur_start);
            let gap = cur_start.saturating_sub(prev_end);

            let prev_ends_sentence = prev
                .last()
                .is_some_and(|w| ends_with_strong_punct(&w.word));

            if !prev_ends_sentence
                && gap <= config.merge_gap_ms
                && (prev_dur < config.min_cue_duration_ms || cur_dur < config.min_cue_duration_ms)
            {
                let combined_dur = cur_end.saturating_sub(prev_start);
                let mut candidate = prev.clone();
                candidate.extend(group.iter().cloned());
                let max_chars = if is_cjk_words(&candidate) {
                    config.max_chars_cjk
                } else {
                    config.max_chars_latin
                };
                if combined_dur <= config.max_cue_duration_ms
                    && join_words(&candidate).chars().count() <= max_chars
                {
                    *prev = candidate;
                    continue;
                }
            }
        }
        merged.push(group);
    }

    merged
        .into_iter()
        .enumerate()
        .map(|(i, words)| words_to_segment(i + 1, words))
        .collect()
}

/// Punctuation-aware merge/split helper for existing segments (when word timings
/// are absent or after initial ASR segmentation).
pub fn merge_or_split_segments(
    segments: &[SubtitleSegment],
    config: &SegmentationConfig,
) -> Vec<SubtitleSegment> {
    if segments.is_empty() {
        return Vec::new();
    }

    let mut out: Vec<SubtitleSegment> = Vec::with_capacity(segments.len());
    for seg in segments {
        if !seg.words.is_empty() {
            let sub = segment_words_into_cues(&seg.words, config);
            for mut s in sub {
                s.speaker = seg.speaker.clone();
                out.push(s);
            }
            continue;
        }

        // Merge with previous if previous didn't finish a sentence and gap is small
        if let Some(prev) = out.last_mut() {
            let gap = seg.start_ms.saturating_sub(prev.end_ms);
            let combined_dur = seg.end_ms.saturating_sub(prev.start_ms);
            let prev_dur = prev.duration_ms();
            let cur_dur = seg.duration_ms();
            let same_speaker = prev.speaker == seg.speaker;
            let prev_ends_sentence = ends_with_strong_punct(&prev.text);

            if same_speaker
                && !prev_ends_sentence
                && gap <= config.merge_gap_ms
                && (prev_dur < config.min_cue_duration_ms || cur_dur < config.min_cue_duration_ms)
                && combined_dur <= config.max_cue_duration_ms
            {
                let joiner = if prev.text.chars().last().is_some_and(is_cjk_char)
                    && seg.text.chars().next().is_some_and(is_cjk_char)
                {
                    ""
                } else {
                    " "
                };
                let combined_text = format!("{}{}{}", prev.text.trim(), joiner, seg.text.trim());
                let max_chars = if combined_text.chars().any(is_cjk_char) {
                    config.max_chars_cjk
                } else {
                    config.max_chars_latin
                };
                if combined_text.chars().count() <= max_chars {
                    prev.end_ms = seg.end_ms;
                    prev.text = combined_text;
                    prev.confidence = (prev.confidence + seg.confidence) * 0.5;
                    continue;
                }
            }
        }

        out.push(seg.clone());
    }

    for (i, seg) in out.iter_mut().enumerate() {
        seg.idx = i + 1;
    }
    out
}
