use serde_json::Value;
use std::collections::{HashMap, HashSet};

use crate::error::TranslateError;
use crate::types::TranslationLine;

/// Extracts the outermost JSON object `{ ... }` from an LLM response, stripping markdown fences or prose.
pub fn extract_json_object(raw: &str) -> Result<String, TranslateError> {
    let trimmed = raw.trim();
    let without_fences = if trimmed.starts_with("```") {
        let lines: Vec<&str> = trimmed.lines().collect();
        if lines.len() >= 2 {
            let end = if lines.last().map(|l| l.trim().starts_with("```")).unwrap_or(false) {
                lines.len() - 1
            } else {
                lines.len()
            };
            lines[1..end].join("\n")
        } else {
            trimmed.to_string()
        }
    } else {
        trimmed.to_string()
    };

    let bytes = without_fences.as_bytes();
    let Some(start) = without_fences.find('{') else {
        return Err(TranslateError::JsonParse(
            "no JSON object '{' found in LLM response".into(),
        ));
    };

    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut end_idx = None;

    for (idx, &b) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    end_idx = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }

    let Some(end) = end_idx else {
        return Err(TranslateError::JsonParse(
            "unterminated JSON object in LLM response".into(),
        ));
    };

    Ok(without_fences[start..=end].to_string())
}

/// Parses and strictly validates an ID-keyed JSON translation map against the input batch.
/// Enforces:
/// 1. Exact ID set equality (no missing IDs, no unexpected extra IDs).
/// 2. Non-empty translated strings for every line.
/// 3. Reasonable length ratio (accounting for CJK vs Latin information density).
pub fn parse_and_validate_id_map(
    raw: &str,
    batch: &[TranslationLine],
) -> Result<HashMap<u64, String>, TranslateError> {
    let json_str = extract_json_object(raw)?;
    let root: Value = serde_json::from_str(&json_str)
        .map_err(|e| TranslateError::JsonParse(format!("invalid JSON syntax: {e}")))?;

    let root_obj = root
        .as_object()
        .ok_or_else(|| TranslateError::ValidationFailed("JSON root must be an object".into()))?;

    // Unwrap optional `{"translations": { ... }}` envelope if present and matching.
    let map_obj = if root_obj.len() == 1 {
        if let Some(inner) = root_obj
            .get("translations")
            .or_else(|| root_obj.get("subtitles"))
            .and_then(Value::as_object)
        {
            inner
        } else {
            root_obj
        }
    } else {
        root_obj
    };

    let expected_ids: HashSet<u64> = batch.iter().map(|l| l.id).collect();
    let mut parsed = HashMap::with_capacity(batch.len());

    for (k, v) in map_obj {
        let id = k.trim().parse::<u64>().map_err(|_| {
            TranslateError::ValidationFailed(format!("non-numeric subtitle ID key '{k}'"))
        })?;
        if !expected_ids.contains(&id) {
            return Err(TranslateError::ValidationFailed(format!(
                "unexpected extra ID {id} in translation output"
            )));
        }
        let text = v
            .as_str()
            .ok_or_else(|| {
                TranslateError::ValidationFailed(format!(
                    "translation value for ID {id} is not a string"
                ))
            })?
            .trim()
            .to_string();

        if text.is_empty() {
            return Err(TranslateError::ValidationFailed(format!(
                "empty translation returned for ID {id}"
            )));
        }
        parsed.insert(id, text);
    }

    if parsed.len() != expected_ids.len() {
        let missing: Vec<u64> = expected_ids
            .iter()
            .filter(|id| !parsed.contains_key(id))
            .copied()
            .collect();
        return Err(TranslateError::ValidationFailed(format!(
            "ID count mismatch: expected {}, got {} (missing {:?})",
            expected_ids.len(),
            parsed.len(),
            missing
        )));
    }

    // Validate reasonable length ratio per cue to catch truncation or runaway hallucinations.
    for line in batch {
        let translated = &parsed[&line.id];
        if !is_reasonable_length_ratio(&line.text, translated) {
            return Err(TranslateError::ValidationFailed(format!(
                "unreasonable length ratio for ID {} (source_len={}, translated_len={})",
                line.id,
                line.text.chars().count(),
                translated.chars().count()
            )));
        }
    }

    Ok(parsed)
}

/// Checks whether the normalized visual/semantic length ratio between source and translation is sane.
pub fn is_reasonable_length_ratio(source: &str, translated: &str) -> bool {
    let src_weight = effective_length(source);
    let dst_weight = effective_length(translated);
    if src_weight <= 0.0 || dst_weight <= 0.0 {
        return false;
    }
    let ratio = dst_weight / src_weight;
    if src_weight < 10.0 {
        // Short exclamations ("OK", "Wait!", "啊") have wide natural variance across languages.
        (0.10..=10.0).contains(&ratio)
    } else {
        (0.18..=4.5).contains(&ratio)
    }
}

fn effective_length(text: &str) -> f64 {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if is_cjk(c) { 2.2 } else { 1.0 })
        .sum()
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
    )
}
