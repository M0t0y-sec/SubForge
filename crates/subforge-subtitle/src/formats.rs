use regex::Regex;

use crate::error::{Result, SubtitleError};
use crate::model::{AssStyleConfig, BilingualMode, SubtitleFormat, SubtitleSegment};

/// Strips an optional UTF-8 BOM and normalizes line endings to `\n`.
fn normalize_input(input: &str) -> String {
    let trimmed = input.strip_prefix('\u{feff}').unwrap_or(input);
    trimmed.replace("\r\n", "\n").replace('\r', "\n")
}

/// Formats milliseconds as `HH:MM:SS,mmm` (SRT format).
pub fn format_srt_timestamp(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let minutes = (ms % 3_600_000) / 60_000;
    let seconds = (ms % 60_000) / 1_000;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

/// Formats milliseconds as `HH:MM:SS.mmm` (WebVTT format).
pub fn format_vtt_timestamp(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let minutes = (ms % 3_600_000) / 60_000;
    let seconds = (ms % 60_000) / 1_000;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

/// Formats milliseconds as `H:MM:SS.cc` (ASS centisecond format).
pub fn format_ass_timestamp(ms: u64) -> String {
    let total_cs = (ms + 5) / 10;
    let hours = total_cs / 360_000;
    let minutes = (total_cs % 360_000) / 6_000;
    let seconds = (total_cs % 6_000) / 100;
    let centis = total_cs % 100;
    format!("{hours}:{minutes:02}:{seconds:02}.{centis:02}")
}

/// Formats milliseconds as `mm:ss.xx` (LRC centisecond format).
pub fn format_lrc_timestamp(ms: u64) -> String {
    let total_cs = (ms + 5) / 10;
    let minutes = total_cs / 6_000;
    let seconds = (total_cs % 6_000) / 100;
    let centis = total_cs % 100;
    format!("{minutes:02}:{seconds:02}.{centis:02}")
}

/// Parses timestamps in `HH:MM:SS,mmm`, `HH:MM:SS.mmm`, `H:MM:SS.cc`, or `MM:SS.mmm` forms.
pub fn parse_timestamp_ms(raw: &str) -> Result<u64> {
    let s = raw.trim().replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    let (hours, minutes, sec_part) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<u64>()
                .map_err(|_| SubtitleError::InvalidTimestamp(raw.to_string()))?,
            m.parse::<u64>()
                .map_err(|_| SubtitleError::InvalidTimestamp(raw.to_string()))?,
            *s,
        ),
        [m, s] => (
            0,
            m.parse::<u64>()
                .map_err(|_| SubtitleError::InvalidTimestamp(raw.to_string()))?,
            *s,
        ),
        _ => return Err(SubtitleError::InvalidTimestamp(raw.to_string())),
    };

    let (secs, millis) = if let Some((sec_str, frac_str)) = sec_part.split_once('.') {
        let secs = sec_str
            .parse::<u64>()
            .map_err(|_| SubtitleError::InvalidTimestamp(raw.to_string()))?;
        let frac_digits: String = frac_str.chars().take(3).collect();
        let val = frac_digits
            .parse::<u64>()
            .map_err(|_| SubtitleError::InvalidTimestamp(raw.to_string()))?;
        let millis = match frac_digits.len() {
            1 => val * 100,
            2 => val * 10,
            3 => val,
            _ => 0,
        };
        (secs, millis)
    } else {
        let secs = sec_part
            .parse::<u64>()
            .map_err(|_| SubtitleError::InvalidTimestamp(raw.to_string()))?;
        (secs, 0)
    };

    Ok(hours * 3_600_000 + minutes * 60_000 + secs * 1_000 + millis)
}

/// Unified subtitle parser dispatching by [`SubtitleFormat`].
pub fn parse_subtitles(input: &str, format: SubtitleFormat) -> Result<Vec<SubtitleSegment>> {
    match format {
        SubtitleFormat::Srt => parse_srt(input),
        SubtitleFormat::Ass => parse_ass(input),
        SubtitleFormat::Vtt => parse_vtt(input),
        SubtitleFormat::Lrc => parse_lrc(input),
        SubtitleFormat::Txt => parse_txt(input),
    }
}

/// Unified subtitle serializer dispatching by [`SubtitleFormat`].
pub fn format_subtitles(
    segments: &[SubtitleSegment],
    format: SubtitleFormat,
    mode: BilingualMode,
    ass_style: Option<&AssStyleConfig>,
) -> String {
    match format {
        SubtitleFormat::Srt => format_srt(segments, mode),
        SubtitleFormat::Ass => {
            let default_style = AssStyleConfig::default();
            format_ass(segments, mode, ass_style.unwrap_or(&default_style))
        }
        SubtitleFormat::Vtt => format_vtt(segments, mode),
        SubtitleFormat::Lrc => format_lrc(segments, mode),
        SubtitleFormat::Txt => format_txt(segments, mode),
    }
}

/// Parses an SRT subtitle document into canonical [`SubtitleSegment`]s.
pub fn parse_srt(input: &str) -> Result<Vec<SubtitleSegment>> {
    let norm = normalize_input(input);
    let mut segments = Vec::new();
    let blocks = norm.split("\n\n");

    for block in blocks {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }

        let (ts_line_idx, parsed_idx) = if lines[0].contains("-->") {
            (0usize, segments.len() + 1)
        } else if lines.len() >= 2 && lines[1].contains("-->") {
            let idx = lines[0].trim().parse::<usize>().unwrap_or(segments.len() + 1);
            (1usize, idx)
        } else {
            continue;
        };

        let (start_raw, end_raw) = lines[ts_line_idx]
            .split_once("-->")
            .ok_or_else(|| SubtitleError::ParseError(format!("malformed SRT timing: {}", lines[ts_line_idx])))?;
        let start_ms = parse_timestamp_ms(start_raw)?;
        let end_token = end_raw.split_whitespace().next().unwrap_or("");
        let end_ms = parse_timestamp_ms(end_token)?;

        let text = lines[ts_line_idx + 1..].join("\n");
        segments.push(SubtitleSegment::new(parsed_idx, start_ms, end_ms, text));
    }

    Ok(segments)
}

/// Serializes segments into standard SRT format.
pub fn format_srt(segments: &[SubtitleSegment], mode: BilingualMode) -> String {
    let mut out = String::new();
    for (i, seg) in segments.iter().enumerate() {
        let idx = i + 1;
        let text = seg.rendered_text(mode);
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "{idx}\n{} --> {}\n{text}\n",
            format_srt_timestamp(seg.start_ms),
            format_srt_timestamp(seg.end_ms)
        ));
    }
    out
}

/// Parses a WebVTT subtitle document into canonical [`SubtitleSegment`]s.
pub fn parse_vtt(input: &str) -> Result<Vec<SubtitleSegment>> {
    let norm = normalize_input(input);
    let mut segments = Vec::new();

    for block in norm.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        let first = lines[0].trim();
        if first.starts_with("WEBVTT")
            || first.starts_with("NOTE")
            || first.starts_with("STYLE")
            || first.starts_with("REGION")
        {
            continue;
        }

        let ts_line_idx = if first.contains("-->") {
            0
        } else if lines.len() >= 2 && lines[1].contains("-->") {
            1
        } else {
            continue;
        };

        let (start_raw, end_raw) = lines[ts_line_idx]
            .split_once("-->")
            .ok_or_else(|| SubtitleError::ParseError(format!("malformed VTT timing: {}", lines[ts_line_idx])))?;
        let start_ms = parse_timestamp_ms(start_raw)?;
        let end_token = end_raw.split_whitespace().next().unwrap_or("");
        let end_ms = parse_timestamp_ms(end_token)?;

        let text = lines[ts_line_idx + 1..].join("\n");
        segments.push(SubtitleSegment::new(segments.len() + 1, start_ms, end_ms, text));
    }

    Ok(segments)
}

/// Serializes segments into standard WebVTT format.
pub fn format_vtt(segments: &[SubtitleSegment], mode: BilingualMode) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (i, seg) in segments.iter().enumerate() {
        let text = seg.rendered_text(mode);
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "{} --> {}\n{text}\n",
            format_vtt_timestamp(seg.start_ms),
            format_vtt_timestamp(seg.end_ms)
        ));
    }
    out
}

/// Serializes segments into a clean, modern styled ASS document with `Default` and `Secondary`
/// bilingual styles.
pub fn format_ass(
    segments: &[SubtitleSegment],
    mode: BilingualMode,
    style: &AssStyleConfig,
) -> String {
    let bold_flag = if style.bold { -1 } else { 0 };
    let mut out = format!(
        "[Script Info]\n\
Title: {title}\n\
ScriptType: v4.00+\n\
WrapStyle: 0\n\
ScaledBorderAndShadow: yes\n\
PlayResX: {rx}\n\
PlayResY: {ry}\n\
\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,{pf},{ps},{pc},&H000000FF,{oc},{bc},{bold},0,0,0,100,100,0,0,1,{ow:.1},{sh:.1},{al},{ml},{mr},{mv},1\n\
Style: Secondary,{sf},{ss},{sc},&H000000FF,{oc},{bc},0,0,0,0,100,100,0,0,1,{sow:.1},{ssh:.1},{al},{ml},{mr},{mv},1\n\
\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        title = style.title,
        rx = style.play_res_x,
        ry = style.play_res_y,
        pf = style.primary_font,
        ps = style.primary_font_size,
        pc = style.primary_color,
        sf = style.secondary_font,
        ss = style.secondary_font_size,
        sc = style.secondary_color,
        oc = style.outline_color,
        bc = style.back_color,
        bold = bold_flag,
        ow = style.outline_width,
        sh = style.shadow_depth,
        sow = (style.outline_width * 0.85).max(1.0),
        ssh = (style.shadow_depth * 0.85).max(0.5),
        al = style.alignment,
        ml = style.margin_l,
        mr = style.margin_r,
        mv = style.margin_v,
    );

    for seg in segments {
        let start = format_ass_timestamp(seg.start_ms);
        let end = format_ass_timestamp(seg.end_ms);
        let actor = seg.speaker.as_deref().unwrap_or("");
        let src = escape_ass_text(seg.text.trim());
        let tgt = seg
            .translated_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(escape_ass_text);

        let dialogue_text = match mode {
            BilingualMode::SourceOnly => src,
            BilingualMode::TargetOnly => tgt.unwrap_or(src),
            BilingualMode::BilingualTopTarget => match tgt {
                Some(t) if !src.is_empty() => format!("{t}\\N{{\\rSecondary}}{src}"),
                Some(t) => t,
                None => src,
            },
            BilingualMode::BilingualTopSource => match tgt {
                Some(t) if !src.is_empty() => format!("{src}\\N{{\\rSecondary}}{t}"),
                Some(t) => t,
                None => src,
            },
        };

        out.push_str(&format!(
            "Dialogue: 0,{start},{end},Default,{actor},0,0,0,,{dialogue_text}\n"
        ));
    }

    out
}

fn escape_ass_text(text: &str) -> String {
    text.replace('\n', "\\N")
}

/// Parses an ASS/SSA subtitle document into canonical [`SubtitleSegment`]s.
/// Recognizes SubForge's `{\rSecondary}` bilingual separator as well as generic ASS events.
pub fn parse_ass(input: &str) -> Result<Vec<SubtitleSegment>> {
    let norm = normalize_input(input);
    let override_re = Regex::new(r"\{[^}]*\}").expect("valid regex");
    let mut segments = Vec::new();
    let mut in_events = false;

    for line in norm.lines() {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("[Events]") {
            in_events = true;
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_events = false;
            continue;
        }
        if !in_events {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };

        // Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
        let fields: Vec<&str> = rest.splitn(10, ',').collect();
        if fields.len() < 10 {
            continue;
        }

        let start_ms = parse_timestamp_ms(fields[1])?;
        let end_ms = parse_timestamp_ms(fields[2])?;
        let actor = fields[4].trim();
        let raw_text = fields[9].trim();

        let (text, translated_text) =
            if let Some((top, bottom)) = raw_text.split_once("\\N{\\rSecondary}") {
                let top_clean = clean_ass_text(top, &override_re);
                let bottom_clean = clean_ass_text(bottom, &override_re);
                (bottom_clean, Some(top_clean))
            } else {
                (clean_ass_text(raw_text, &override_re), None)
            };

        let mut seg = SubtitleSegment::new(segments.len() + 1, start_ms, end_ms, text);
        seg.translated_text = translated_text;
        if !actor.is_empty() {
            seg.speaker = Some(actor.to_string());
        }
        segments.push(seg);
    }

    Ok(segments)
}

fn clean_ass_text(raw: &str, override_re: &Regex) -> String {
    let stripped = override_re.replace_all(raw, "");
    stripped
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_string()
}

/// Parses an LRC lyric/subtitle document into [`SubtitleSegment`]s.
pub fn parse_lrc(input: &str) -> Result<Vec<SubtitleSegment>> {
    let norm = normalize_input(input);
    let ts_re = Regex::new(r"\[(\d{1,3}:\d{2}(?:\.\d{1,3})?)\]").expect("valid regex");
    let mut entries: Vec<(u64, String)> = Vec::new();

    for line in norm.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut timestamps = Vec::new();
        let mut last_end = 0usize;
        for cap in ts_re.captures_iter(trimmed) {
            let full = cap.get(0).unwrap();
            let ts_str = cap.get(1).unwrap().as_str();
            if let Ok(ms) = parse_timestamp_ms(ts_str) {
                timestamps.push(ms);
                last_end = full.end();
            }
        }

        if timestamps.is_empty() {
            continue;
        }

        let text = trimmed[last_end..].trim().to_string();
        if text.is_empty() {
            continue;
        }
        for ts in timestamps {
            entries.push((ts, text.clone()));
        }
    }

    entries.sort_by_key(|(ts, _)| *ts);

    let mut segments = Vec::with_capacity(entries.len());
    for i in 0..entries.len() {
        let (start_ms, ref text) = entries[i];
        let end_ms = entries
            .get(i + 1)
            .map(|(next_start, _)| *next_start)
            .filter(|&next| next > start_ms)
            .unwrap_or(start_ms + 3_000);
        segments.push(SubtitleSegment::new(i + 1, start_ms, end_ms, text.clone()));
    }

    Ok(segments)
}

/// Serializes segments into LRC format (single line per cue, joining multi-line text with ` / `).
pub fn format_lrc(segments: &[SubtitleSegment], mode: BilingualMode) -> String {
    let mut out = String::new();
    for seg in segments {
        let text = seg
            .rendered_text(mode)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" / ");
        out.push_str(&format!("[{}]{text}\n", format_lrc_timestamp(seg.start_ms)));
    }
    out
}

/// Parses plain text transcripts into segments (supports optional `[HH:MM:SS]` prefixes).
pub fn parse_txt(input: &str) -> Result<Vec<SubtitleSegment>> {
    let norm = normalize_input(input);
    let ts_prefix_re =
        Regex::new(r"^\[(\d{1,2}:\d{2}(?::\d{2})?(?:\.\d{1,3})?)\]\s*(.+)$").expect("valid regex");
    let mut raw: Vec<(Option<u64>, String)> = Vec::new();

    for line in norm.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(cap) = ts_prefix_re.captures(trimmed) {
            let ts = parse_timestamp_ms(cap.get(1).unwrap().as_str())?;
            let text = cap.get(2).unwrap().as_str().trim().to_string();
            raw.push((Some(ts), text));
        } else {
            raw.push((None, trimmed.to_string()));
        }
    }

    let mut segments = Vec::with_capacity(raw.len());
    for (i, (maybe_ts, text)) in raw.iter().enumerate() {
        let start_ms = maybe_ts.unwrap_or(i as u64 * 3_000);
        let end_ms = raw
            .get(i + 1)
            .and_then(|(next_ts, _)| *next_ts)
            .filter(|&next| next > start_ms)
            .unwrap_or(start_ms + 3_000);
        segments.push(SubtitleSegment::new(i + 1, start_ms, end_ms, text.clone()));
    }

    Ok(segments)
}

/// Serializes segments into clean plain text (one cue per paragraph/line).
pub fn format_txt(segments: &[SubtitleSegment], mode: BilingualMode) -> String {
    let mut out = String::new();
    for seg in segments {
        let text = seg.rendered_text(mode).replace('\n', " ");
        out.push_str(text.trim());
        out.push('\n');
    }
    out
}
