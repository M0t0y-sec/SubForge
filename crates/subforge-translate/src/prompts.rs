use serde_json::{json, Map, Value};
use std::collections::HashSet;
use subforge_providers::ChatMessage;

use crate::types::{FilmBrief, GlossaryEntry, StylePreset, TranslatedLine, TranslationLine};

/// Prompt schema version string for content-addressed translation caching.
pub const PROMPT_VERSION: &str = "subforge-translate-v1";

/// Pass 1 prompt: analyze transcript sample and return structured `FilmBrief` JSON.
pub fn build_film_brief_messages(
    transcript_sample: &str,
    source_lang: &str,
    target_lang: &str,
) -> Vec<ChatMessage> {
    let system = ChatMessage::system(
        "You are an expert audiovisual localization director. Analyze the provided video transcript sample and produce a concise Film Brief in strict JSON format for subtitle translators.\n\
         Return ONLY valid JSON matching this schema:\n\
         {\n\
           \"topic\": \"brief domain/topic\",\n\
           \"tone\": \"overall register and tone\",\n\
           \"summary\": \"2-3 sentence overview of plot or subject matter\",\n\
           \"characters\": [{\"name\": \"...\", \"translated_name\": \"...\", \"role\": \"...\", \"speech_style\": \"...\"}],\n\
           \"extracted_glossary\": [{\"source\": \"...\", \"target\": \"...\", \"note\": \"optional context\", \"case_sensitive\": false}]\n\
         }",
    );

    let truncated = truncate_chars(transcript_sample, 12_000);
    let user = ChatMessage::user(format!(
        "Source language: {source_lang}\nTarget language: {target_lang}\n\nTranscript sample:\n{truncated}"
    ));

    vec![system, user]
}

/// Pass 2 fixed, cacheable system prompt prefix containing Film Brief, merged Glossary, and Style.
/// Because this string stays byte-identical across all sliding windows of a video, OpenAI/Claude/DeepSeek
/// prompt caching achieves 50-90% input token cost reduction.
pub fn build_cacheable_system_prefix(
    source_lang: &str,
    target_lang: &str,
    style: &StylePreset,
    brief: Option<&FilmBrief>,
    user_glossary: &[GlossaryEntry],
) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(&format!(
        "You are a professional subtitle translator specializing in {source_lang} -> {target_lang} localization.\n"
    ));
    out.push_str(&format!("Style guideline: {}\n\n", style.prompt_instruction()));

    if let Some(b) = brief {
        out.push_str("### Film Brief\n");
        if !b.topic.is_empty() {
            out.push_str(&format!("- Topic: {}\n", b.topic));
        }
        if !b.tone.is_empty() {
            out.push_str(&format!("- Tone: {}\n", b.tone));
        }
        if !b.summary.is_empty() {
            out.push_str(&format!("- Summary: {}\n", b.summary));
        }
        if !b.characters.is_empty() {
            out.push_str("- Characters:\n");
            for ch in &b.characters {
                out.push_str(&format!(
                    "  * {} -> {} ({}; {})\n",
                    ch.name, ch.translated_name, ch.role, ch.speech_style
                ));
            }
        }
        out.push('\n');
    }

    let merged_glossary = merge_glossaries(user_glossary, brief);
    if !merged_glossary.is_empty() {
        out.push_str("### Mandatory Glossary (MUST follow consistently)\n");
        for entry in &merged_glossary {
            if let Some(note) = &entry.note {
                out.push_str(&format!("- {} => {} ({})\n", entry.source, entry.target, note));
            } else {
                out.push_str(&format!("- {} => {}\n", entry.source, entry.target));
            }
        }
        out.push('\n');
    }

    out.push_str(
        "### Strict Output Rules\n\
         1. Return ONLY a single valid JSON object mapping each exact string ID to its translated subtitle text.\n\
         2. Every input ID must appear once in the JSON object; do NOT merge, skip, split, or add IDs.\n\
         3. Never leave any value empty. Keep subtitle lines concise and natural for on-screen reading.\n\
         4. Do not wrap output in explanations or commentary.",
    );
    out
}

/// Builds the sliding-window user payload: up to 5 previous translated lines (read-only context)
/// followed by the current batch as an ID-keyed JSON object.
pub fn build_batch_user_message(
    context_lines: &[TranslatedLine],
    batch_lines: &[TranslationLine],
) -> String {
    let mut out = String::new();
    if !context_lines.is_empty() {
        out.push_str("Previous translated lines (context only — DO NOT include these IDs in output):\n");
        for ctx in context_lines {
            out.push_str(&format!(
                "[{}] {} => {}\n",
                ctx.id, ctx.source_text, ctx.translated_text
            ));
        }
        out.push('\n');
    }

    let mut payload = Map::new();
    for line in batch_lines {
        let text = if let Some(speaker) = &line.speaker {
            format!("[{speaker}] {}", line.text)
        } else {
            line.text.clone()
        };
        payload.insert(line.id.to_string(), Value::String(text));
    }

    let json_input = serde_json::to_string_pretty(&Value::Object(payload))
        .unwrap_or_else(|_| "{}".to_string());
    out.push_str("Translate the following ID-keyed subtitle batch and return a JSON object with the exact same IDs:\n");
    out.push_str(&json_input);
    out
}

/// Plain-text fallback prompt used only when a single-line batch still fails JSON parsing.
pub fn build_single_line_fallback_messages(
    source_lang: &str,
    target_lang: &str,
    style: &StylePreset,
    line: &TranslationLine,
) -> Vec<ChatMessage> {
    vec![
        ChatMessage::system(format!(
            "Translate the subtitle line from {source_lang} to {target_lang}. Style: {}. Return ONLY the translated subtitle text with no quotes, IDs, or extra commentary.",
            style.prompt_instruction()
        )),
        ChatMessage::user(line.text.clone()),
    ]
}

/// Pass 3 cacheable system prompt for reflection, fluency polishing, and reading-speed (CPS) compression.
pub fn build_polish_system_prefix(
    source_lang: &str,
    target_lang: &str,
    style: &StylePreset,
    brief: Option<&FilmBrief>,
    user_glossary: &[GlossaryEntry],
    max_cps: f32,
) -> String {
    let mut base = build_cacheable_system_prefix(source_lang, target_lang, style, brief, user_glossary);
    base.push_str(&format!(
        "\n\n### Pass 3 Polish & Reading-Speed Directives\n\
         - Review each draft translation against its original line.\n\
         - Improve natural flow, spoken rhythm, and consistency with the Film Brief and Glossary.\n\
         - Where current CPS exceeds {max_cps:.1} chars/sec, tighten wording cleanly without losing core meaning.\n\
         - Output ONLY the JSON object mapping every exact string ID to its polished translation."
    ));
    base
}

/// Builds Pass 3 user payload with source text, draft translation, duration, and measured CPS.
pub fn build_polish_user_message(
    source_lines: &[TranslationLine],
    draft_lines: &[TranslatedLine],
) -> String {
    let mut map = Map::new();
    for (src, draft) in source_lines.iter().zip(draft_lines.iter()) {
        let dur = src.duration_secs();
        let char_count = draft.translated_text.chars().count() as f32;
        let cps = (char_count / dur * 10.0).round() / 10.0;
        map.insert(
            src.id.to_string(),
            json!({
                "source": src.text,
                "draft": draft.translated_text,
                "duration_sec": (dur * 100.0).round() / 100.0,
                "cps": cps,
            }),
        );
    }

    let body = serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_else(|_| "{}".into());
    format!(
        "Polish the following draft subtitle translations and return a JSON object mapping each exact ID string to the refined translation string:\n{body}"
    )
}

/// Merges user glossary (higher priority) with FilmBrief extracted glossary without duplicates.
pub fn merge_glossaries(
    user_glossary: &[GlossaryEntry],
    brief: Option<&FilmBrief>,
) -> Vec<GlossaryEntry> {
    let mut merged = Vec::new();
    let mut seen = HashSet::new();

    for entry in user_glossary {
        let key = entry.source.to_ascii_lowercase();
        if seen.insert(key) {
            merged.push(entry.clone());
        }
    }
    if let Some(b) = brief {
        for entry in &b.extracted_glossary {
            let key = entry.source.to_ascii_lowercase();
            if seen.insert(key) {
                merged.push(entry.clone());
            }
        }
    }
    merged
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        s.chars().take(max_chars).collect()
    }
}
