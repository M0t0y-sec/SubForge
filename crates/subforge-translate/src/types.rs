use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::TranslateError;

/// Translation quality vs. speed mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationMode {
    /// Fast traditional MT or single-pass minimal context.
    Fast,
    /// Pass 1 (FilmBrief) + Pass 2 (sliding-window context + glossary).
    #[default]
    Standard,
    /// Standard + Pass 3 reflection & fluency/CPS compression pass.
    Polish,
}

/// Subtitle tone and style presets.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StylePreset {
    #[default]
    MovieColloquial,
    Documentary,
    TechLecture,
    Anime,
    News,
    Custom(String),
}

impl StylePreset {
    pub fn prompt_instruction(&self) -> String {
        match self {
            Self::MovieColloquial => {
                "Natural, idiomatic movie/TV dialogue. Avoid stiff literal phrasing; keep lines crisp and conversational.".to_string()
            }
            Self::Documentary => {
                "Clear, informative, measured documentary narration with accurate domain terminology.".to_string()
            }
            Self::TechLecture => {
                "Precise technical lecture style. Preserve standard engineering terms, APIs, and acronyms accurately.".to_string()
            }
            Self::Anime => {
                "Expressive anime/drama subtitle style preserving character voice, honorific nuance, and emotional rhythm.".to_string()
            }
            Self::News => {
                "Formal, concise broadcast news style with objective tone and accurate proper nouns.".to_string()
            }
            Self::Custom(instructions) => instructions.clone(),
        }
    }
}

/// User-supplied or auto-extracted terminology mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossaryEntry {
    pub source: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
}

impl GlossaryEntry {
    pub fn new(source: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            target: target.into(),
            note: None,
            case_sensitive: false,
        }
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
}

/// Character/speaker profile discovered during Pass 1 Film Brief analysis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterProfile {
    pub name: String,
    #[serde(default)]
    pub translated_name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub speech_style: String,
}

/// Global context brief generated in Pass 1 and cached as a fixed system prompt prefix in Pass 2+.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FilmBrief {
    pub topic: String,
    pub tone: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub characters: Vec<CharacterProfile>,
    #[serde(default)]
    pub extracted_glossary: Vec<GlossaryEntry>,
}

/// Single input subtitle cue to translate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationLine {
    pub id: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

impl TranslationLine {
    pub fn new(id: u64, start_ms: u64, end_ms: u64, text: impl Into<String>) -> Self {
        Self {
            id,
            start_ms,
            end_ms,
            text: text.into(),
            speaker: None,
        }
    }

    pub fn duration_secs(&self) -> f32 {
        ((self.end_ms.saturating_sub(self.start_ms)) as f32 / 1000.0).max(0.5)
    }
}

/// Single translated subtitle cue aligned by original ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslatedLine {
    pub id: u64,
    pub source_text: String,
    pub translated_text: String,
    #[serde(default)]
    pub polish_applied: bool,
}

/// Batch translation request carrying lines, style, glossary, brief, and window parameters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslateRequest {
    pub lines: Vec<TranslationLine>,
    pub source_lang: String,
    pub target_lang: String,
    #[serde(default)]
    pub mode: TranslationMode,
    #[serde(default)]
    pub style: StylePreset,
    #[serde(default)]
    pub glossary: Vec<GlossaryEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_brief: Option<FilmBrief>,
    /// Optional prior translated lines to prime the sliding context window.
    #[serde(default)]
    pub context_lines: Vec<TranslatedLine>,
    /// Number of cues per LLM request (recommended 30-50).
    #[serde(default = "default_batch_size")]
    pub batch_size: usize,
    /// Number of preceding translated lines included as sliding context (default 5).
    #[serde(default = "default_context_window")]
    pub context_window: usize,
    /// Target maximum characters-per-second enforced during Polish pass.
    #[serde(default = "default_max_cps")]
    pub max_cps: f32,
    /// When true and `film_brief` is None in Standard/Polish mode, automatically runs Pass 1 first.
    #[serde(default)]
    pub auto_generate_brief: bool,
}

fn default_batch_size() -> usize {
    35
}
fn default_context_window() -> usize {
    5
}
fn default_max_cps() -> f32 {
    16.0
}

impl TranslateRequest {
    pub fn new(
        lines: Vec<TranslationLine>,
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
    ) -> Self {
        Self {
            lines,
            source_lang: source_lang.into(),
            target_lang: target_lang.into(),
            mode: TranslationMode::Standard,
            style: StylePreset::MovieColloquial,
            glossary: Vec::new(),
            film_brief: None,
            context_lines: Vec::new(),
            batch_size: default_batch_size(),
            context_window: default_context_window(),
            max_cps: default_max_cps(),
            auto_generate_brief: false,
        }
    }
}

/// Output of a translation batch run, including recovery/split telemetry and cost.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslateResult {
    pub lines: Vec<TranslatedLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_brief: Option<FilmBrief>,
    pub batches_processed: usize,
    pub binary_splits: usize,
    pub single_line_fallbacks: usize,
    pub total_cost_usd: f64,
}

/// Common async trait for LLM, traditional MT, and offline Demo translators.
#[async_trait]
pub trait Translator: Send + Sync {
    fn name(&self) -> &str;

    /// Pass 1: Generates a global `FilmBrief` (topic, tone, characters, extracted glossary)
    /// from a transcript sample or summary.
    async fn generate_film_brief(
        &self,
        transcript_sample: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> Result<FilmBrief, TranslateError>;

    /// Pass 2 (and optional Pass 3 in `Polish` mode): translates all cues in `request`.
    async fn translate_batch(
        &self,
        request: &TranslateRequest,
    ) -> Result<TranslateResult, TranslateError>;
}
