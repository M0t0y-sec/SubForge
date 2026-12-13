use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::SubtitleError;

fn default_confidence() -> f32 {
    1.0
}

/// Word-level timing emitted by ASR or forced alignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WordTiming {
    pub word: String,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default = "default_confidence")]
    pub probability: f32,
}

impl WordTiming {
    pub fn new(word: impl Into<String>, start_ms: u64, end_ms: u64, probability: f32) -> Self {
        Self {
            word: word.into(),
            start_ms,
            end_ms,
            probability,
        }
    }
}

/// Severity level for a subtitle QA issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum QaSeverity {
    Info,
    Warning,
    Error,
}

/// Classification of subtitle quality-assurance issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum QaIssueKind {
    Overlap,
    TooFastCps,
    LineTooLong,
    TooShortDuration,
    TooLongDuration,
    EmptyTranslation,
    UntranslatedResidual,
    SuspectedHallucination,
    LowConfidence,
}

/// A QA finding associated with a specific subtitle segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QaIssue {
    pub segment_idx: usize,
    pub kind: QaIssueKind,
    pub severity: QaSeverity,
    pub message: String,
}

impl QaIssue {
    pub fn new(
        segment_idx: usize,
        kind: QaIssueKind,
        severity: QaSeverity,
        message: impl Into<String>,
    ) -> Self {
        Self {
            segment_idx,
            kind,
            severity,
            message: message.into(),
        }
    }
}

/// Canonical subtitle segment shared across ASR, translation, layout, QA, storage, and export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleSegment {
    pub idx: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    #[serde(default)]
    pub translated_text: Option<String>,
    #[serde(default)]
    pub words: Vec<WordTiming>,
    #[serde(default)]
    pub speaker: Option<String>,
    #[serde(default = "default_confidence")]
    pub confidence: f32,
    #[serde(default)]
    pub qa_flags: Vec<QaIssueKind>,
}

impl SubtitleSegment {
    pub fn new(idx: usize, start_ms: u64, end_ms: u64, text: impl Into<String>) -> Self {
        Self {
            idx,
            start_ms,
            end_ms,
            text: text.into(),
            translated_text: None,
            words: Vec::new(),
            speaker: None,
            confidence: 1.0,
            qa_flags: Vec::new(),
        }
    }

    pub fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_ms() as f64 / 1000.0
    }

    /// Returns the rendered cue text according to the chosen bilingual mode.
    pub fn rendered_text(&self, mode: BilingualMode) -> String {
        let src = self.text.trim();
        let tgt = self
            .translated_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        match mode {
            BilingualMode::SourceOnly => src.to_string(),
            BilingualMode::TargetOnly => tgt.unwrap_or(src).to_string(),
            BilingualMode::BilingualTopTarget => match tgt {
                Some(t) if !src.is_empty() => format!("{t}\n{src}"),
                Some(t) => t.to_string(),
                None => src.to_string(),
            },
            BilingualMode::BilingualTopSource => match tgt {
                Some(t) if !src.is_empty() => format!("{src}\n{t}"),
                Some(t) => t.to_string(),
                None => src.to_string(),
            },
        }
    }
}

/// Supported subtitle file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleFormat {
    Srt,
    Ass,
    Vtt,
    Lrc,
    Txt,
}

impl SubtitleFormat {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Ass => "ass",
            Self::Vtt => "vtt",
            Self::Lrc => "lrc",
            Self::Txt => "txt",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
            "srt" => Some(Self::Srt),
            "ass" | "ssa" => Some(Self::Ass),
            "vtt" | "webvtt" => Some(Self::Vtt),
            "lrc" => Some(Self::Lrc),
            "txt" => Some(Self::Txt),
            _ => None,
        }
    }
}

impl FromStr for SubtitleFormat {
    type Err = SubtitleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_extension(s).ok_or_else(|| SubtitleError::UnsupportedFormat(s.to_string()))
    }
}

/// Controls how source and translated text are combined when exporting subtitles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum BilingualMode {
    #[default]
    BilingualTopTarget,
    BilingualTopSource,
    TargetOnly,
    SourceOnly,
}

/// Styling configuration for ASS subtitle export (primary + bilingual secondary style).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssStyleConfig {
    pub title: String,
    pub play_res_x: u32,
    pub play_res_y: u32,
    pub primary_font: String,
    pub primary_font_size: u32,
    pub primary_color: String,
    pub secondary_font: String,
    pub secondary_font_size: u32,
    pub secondary_color: String,
    pub outline_color: String,
    pub back_color: String,
    pub outline_width: f32,
    pub shadow_depth: f32,
    pub bold: bool,
    pub margin_v: u32,
    pub margin_l: u32,
    pub margin_r: u32,
    pub alignment: u8,
}

impl Default for AssStyleConfig {
    fn default() -> Self {
        Self {
            title: "SubForge Subtitles".to_string(),
            play_res_x: 1920,
            play_res_y: 1080,
            primary_font: "Noto Sans SC".to_string(),
            primary_font_size: 54,
            primary_color: "&H00FFFFFF".to_string(),
            secondary_font: "Inter".to_string(),
            secondary_font_size: 36,
            secondary_color: "&H00D8E2EC".to_string(),
            outline_color: "&H00141414".to_string(),
            back_color: "&H80000000".to_string(),
            outline_width: 2.4,
            shadow_depth: 1.2,
            bold: false,
            margin_v: 42,
            margin_l: 60,
            margin_r: 60,
            alignment: 2,
        }
    }
}

/// Builds a player-auto-discoverable sidecar subtitle path, e.g. `movie.zh.srt`.
pub fn sidecar_subtitle_path(
    video_path: impl AsRef<Path>,
    lang_code: Option<&str>,
    format: SubtitleFormat,
) -> PathBuf {
    let video_path = video_path.as_ref();
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("subtitles");
    let ext = format.extension();
    let file_name = match lang_code.map(str::trim).filter(|s| !s.is_empty()) {
        Some(lang) => format!("{stem}.{lang}.{ext}"),
        None => format!("{stem}.{ext}"),
    };
    match video_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}
