use async_trait::async_trait;

use crate::error::TranslateError;
use crate::prompts::merge_glossaries;
use crate::types::{
    CharacterProfile, FilmBrief, GlossaryEntry, TranslateRequest, TranslateResult, TranslatedLine,
    TranslationMode, Translator,
};

/// Exact demo phrase mappings aligned with `subforge_asr::DemoAsrEngine` utterances.
const PHRASE_MAP_EN_ZH: &[(&str, &str)] = &[
    (
        "Welcome to SubForge, the next-generation subtitle engine.",
        "欢迎使用新一代字幕引擎 SubForge。",
    ),
    (
        "Our streaming pipeline processes audio and translation in parallel.",
        "我们的流式流水线可并行处理音频识别与字幕翻译。",
    ),
    (
        "Every chunk is checkpointed safely so progress is never lost.",
        "每个片段都会安全保存断点，进度永不丢失。",
    ),
    (
        "Context-aware translation keeps terminology and tone consistent.",
        "上下文感知翻译让术语与语气始终保持一致。",
    ),
    (
        "Hardware detection automatically selects the fastest local model.",
        "硬件检测会自动为您选择最快的本地模型。",
    ),
    (
        "When an API hits rate limits, failover switches providers seamlessly.",
        "当接口触发限流时，故障转移会无缝切换至备用服务商。",
    ),
    (
        "Watch-and-translate lets players prioritize subtitles near the playhead.",
        "边看边译让播放器优先生成播放头附近的字幕。",
    ),
    (
        "Finally, layout rules enforce crisp readability and clean timing.",
        "最后，排版规则确保字幕清晰易读、时间轴精准利落。",
    ),
];

/// Deterministic offline translator for zero-API-key testing, demos, and CI pipelines.
#[derive(Debug, Clone, Default)]
pub struct DemoTranslator;

impl DemoTranslator {
    pub fn new() -> Self {
        Self
    }

    fn translate_line(
        text: &str,
        target_lang: &str,
        glossary: &[GlossaryEntry],
        polish: bool,
    ) -> String {
        let trimmed = text.trim();
        let target_lower = target_lang.to_ascii_lowercase();
        let is_zh = target_lower.starts_with("zh");

        // 1. Exact known demo utterance lookup
        if is_zh {
            for &(en, zh) in PHRASE_MAP_EN_ZH {
                if trimmed.eq_ignore_ascii_case(en) {
                    let mut out = zh.to_string();
                    out = apply_glossary(&out, text, glossary);
                    if polish {
                        out = polish_zh(&out);
                    }
                    return out;
                }
            }
        }

        // 2. Deterministic phrase/word substitution fallback so arbitrary inputs still produce clean output
        let mut translated = if is_zh {
            translate_en_to_zh_fallback(trimmed, glossary)
        } else if target_lower.starts_with("ja") {
            format!("【JA】{trimmed}")
        } else {
            format!("[{target_lang}] {trimmed}")
        };

        if polish && is_zh {
            translated = polish_zh(&translated);
        }
        translated
    }
}

fn apply_glossary(translated: &str, source: &str, glossary: &[GlossaryEntry]) -> String {
    let mut out = translated.to_string();
    for entry in glossary {
        if entry.source.is_empty() || entry.target.is_empty() {
            continue;
        }
        let source_matches = if entry.case_sensitive {
            source.contains(&entry.source)
        } else {
            source
                .to_ascii_lowercase()
                .contains(&entry.source.to_ascii_lowercase())
        };
        if source_matches && !out.contains(&entry.target) {
            if out.contains(&entry.source) {
                out = out.replace(&entry.source, &entry.target);
            }
        }
    }
    out
}

fn translate_en_to_zh_fallback(text: &str, glossary: &[GlossaryEntry]) -> String {
    let word_map: &[(&str, &str)] = &[
        ("hello", "你好"),
        ("world", "世界"),
        ("welcome", "欢迎"),
        ("subtitle", "字幕"),
        ("subtitles", "字幕"),
        ("video", "视频"),
        ("audio", "音频"),
        ("translation", "翻译"),
        ("pipeline", "流水线"),
        ("model", "模型"),
        ("fast", "快速"),
        ("local", "本地"),
        ("cloud", "云端"),
        ("engine", "引擎"),
        ("thank you", "谢谢"),
        ("good morning", "早上好"),
    ];

    // Check if glossary terms appear directly
    let mut working = text.to_string();
    for entry in glossary {
        if !entry.source.is_empty() && !entry.target.is_empty() {
            if entry.case_sensitive {
                working = working.replace(&entry.source, &entry.target);
            } else {
                let lower = working.to_ascii_lowercase();
                let needle = entry.source.to_ascii_lowercase();
                if let Some(pos) = lower.find(&needle) {
                    working.replace_range(pos..pos + entry.source.len(), &entry.target);
                }
            }
        }
    }

    let lower = working.to_ascii_lowercase();
    let mut matched_any = false;
    let mut buf = working.clone();
    for &(en, zh) in word_map {
        if lower.contains(en) {
            matched_any = true;
            // Case-insensitive single-pass replacement
            let cur_lower = buf.to_ascii_lowercase();
            if let Some(idx) = cur_lower.find(en) {
                buf.replace_range(idx..idx + en.len(), zh);
            }
        }
    }

    if matched_any {
        buf
    } else {
        format!("【译】{working}")
    }
}

fn polish_zh(text: &str) -> String {
    // Tighten filler phrasing slightly to simulate Pass 3 CPS compression.
    text.replace("我们的", "")
        .replace("可并行", "并行")
        .replace("为您选择", "优选")
}

#[async_trait]
impl Translator for DemoTranslator {
    fn name(&self) -> &str {
        "demo-translator"
    }

    async fn generate_film_brief(
        &self,
        _transcript_sample: &str,
        _source_lang: &str,
        _target_lang: &str,
    ) -> Result<FilmBrief, TranslateError> {
        Ok(FilmBrief {
            topic: "SubForge Audio-Visual Localization Overview".to_string(),
            tone: "Clear, modern technical showcase".to_string(),
            summary: "Demonstrates streaming ASR, checkpointed execution, context-aware translation, and watch-and-translate playback.".to_string(),
            characters: vec![CharacterProfile {
                name: "Speaker 1".to_string(),
                translated_name: "主讲人".to_string(),
                role: "Narrator".to_string(),
                speech_style: "Concise and informative".to_string(),
            }],
            extracted_glossary: vec![
                GlossaryEntry::new("SubForge", "SubForge").with_note("Product brand name"),
                GlossaryEntry::new("Watch-and-translate", "边看边译")
                    .with_note("Core real-time playback translation feature"),
            ],
        })
    }

    async fn translate_batch(
        &self,
        request: &TranslateRequest,
    ) -> Result<TranslateResult, TranslateError> {
        let film_brief = if request.film_brief.is_some() {
            request.film_brief.clone()
        } else if request.auto_generate_brief && request.mode != TranslationMode::Fast {
            Some(
                self.generate_film_brief("", &request.source_lang, &request.target_lang)
                    .await?,
            )
        } else {
            None
        };

        let merged_glossary = merge_glossaries(&request.glossary, film_brief.as_ref());
        let polish = request.mode == TranslationMode::Polish;
        let batch_size = request.batch_size.clamp(1, 100);
        let batches_processed = if request.lines.is_empty() {
            0
        } else {
            request.lines.len().div_ceil(batch_size)
        };

        let lines = request
            .lines
            .iter()
            .map(|line| TranslatedLine {
                id: line.id,
                source_text: line.text.clone(),
                translated_text: Self::translate_line(
                    &line.text,
                    &request.target_lang,
                    &merged_glossary,
                    polish,
                ),
                polish_applied: polish,
            })
            .collect();

        Ok(TranslateResult {
            lines,
            film_brief,
            batches_processed,
            binary_splits: 0,
            single_line_fallbacks: 0,
            total_cost_usd: 0.0,
        })
    }
}
