//! Parser for Apple Music Timed Text Markup Language (TTML) synced lyrics.

use crate::error::{ApiError, Result};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

/// A single timed lyric line extracted from TTML `<p>` elements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Parsed synced lyrics document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedLyrics {
    pub lines: Vec<LyricLine>,
}

impl SyncedLyrics {
    /// Find the active lyric line index for a given playback position in milliseconds.
    pub fn active_line_index(&self, position_ms: u64) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| position_ms >= line.start_ms && position_ms < line.end_ms)
    }

    /// Find the active lyric line for a given playback position in milliseconds.
    pub fn line_at(&self, position_ms: u64) -> Option<&LyricLine> {
        self.active_line_index(position_ms)
            .and_then(|idx| self.lines.get(idx))
    }
}

/// Parse an Apple Music TTML XML string into [`SyncedLyrics`].
pub fn parse_ttml(xml: &str) -> Result<SyncedLyrics> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut lines = Vec::new();
    let mut in_p = false;
    let mut current_start_ms: Option<u64> = None;
    let mut current_end_ms: Option<u64> = None;
    let mut current_text = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                if local_name(e.name().as_ref()) == b"p" {
                    in_p = true;
                    current_start_ms = None;
                    current_end_ms = None;
                    current_text.clear();

                    for attr in e.attributes().flatten() {
                        let key = local_name(attr.key.as_ref());
                        let val = attr
                            .unescape_value()
                            .map_err(|err| ApiError::TtmlParse(err.to_string()))?;
                        if key == b"begin" {
                            current_start_ms = Some(parse_ttml_timestamp(&val)?);
                        } else if key == b"end" {
                            current_end_ms = Some(parse_ttml_timestamp(&val)?);
                        }
                    }
                }
            }
            Ok(Event::Text(e)) if in_p => {
                let text = e
                    .unescape()
                    .map_err(|err| ApiError::TtmlParse(err.to_string()))?;
                current_text.push_str(&text);
            }
            Ok(Event::End(ref e)) => {
                if local_name(e.name().as_ref()) == b"p" && in_p {
                    in_p = false;
                    let normalized = normalize_whitespace(&current_text);
                    if !normalized.is_empty() {
                        let start_ms = current_start_ms.unwrap_or(0);
                        let end_ms = current_end_ms.unwrap_or(start_ms);
                        lines.push(LyricLine {
                            start_ms,
                            end_ms,
                            text: normalized,
                        });
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(ApiError::TtmlParse(err.to_string())),
            _ => {}
        }
    }

    lines.sort_by_key(|l| l.start_ms);
    Ok(SyncedLyrics { lines })
}

fn local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|&b| b == b':').next().unwrap_or(name)
}

fn normalize_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse TTML timestamps in `HH:MM:SS.mmm`, `MM:SS.mmm`, `SS.mmm`, or `12.34s` / `1234ms` format.
pub fn parse_ttml_timestamp(raw: &str) -> Result<u64> {
    let s = raw.trim();
    if let Some(ms_str) = s.strip_suffix("ms") {
        let ms: f64 = ms_str
            .parse()
            .map_err(|_| ApiError::TtmlParse(format!("invalid ms timestamp: {raw}")))?;
        return Ok(ms.round().max(0.0) as u64);
    }
    if let Some(sec_str) = s.strip_suffix('s') {
        let secs: f64 = sec_str
            .parse()
            .map_err(|_| ApiError::TtmlParse(format!("invalid seconds timestamp: {raw}")))?;
        return Ok((secs * 1000.0).round().max(0.0) as u64);
    }

    let parts: Vec<&str> = s.split(':').collect();
    match parts.as_slice() {
        [secs] => {
            let secs: f64 = secs
                .parse()
                .map_err(|_| ApiError::TtmlParse(format!("invalid timestamp: {raw}")))?;
            Ok((secs * 1000.0).round().max(0.0) as u64)
        }
        [mins, secs] => {
            let mins: u64 = mins
                .parse()
                .map_err(|_| ApiError::TtmlParse(format!("invalid minutes in: {raw}")))?;
            let secs: f64 = secs
                .parse()
                .map_err(|_| ApiError::TtmlParse(format!("invalid seconds in: {raw}")))?;
            Ok(mins * 60_000 + (secs * 1000.0).round().max(0.0) as u64)
        }
        [hours, mins, secs] => {
            let hours: u64 = hours
                .parse()
                .map_err(|_| ApiError::TtmlParse(format!("invalid hours in: {raw}")))?;
            let mins: u64 = mins
                .parse()
                .map_err(|_| ApiError::TtmlParse(format!("invalid minutes in: {raw}")))?;
            let secs: f64 = secs
                .parse()
                .map_err(|_| ApiError::TtmlParse(format!("invalid seconds in: {raw}")))?;
            Ok(hours * 3_600_000 + mins * 60_000 + (secs * 1000.0).round().max(0.0) as u64)
        }
        _ => Err(ApiError::TtmlParse(format!(
            "unsupported timestamp format: {raw}"
        ))),
    }
}
