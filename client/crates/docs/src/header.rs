//! Shared letterhead header and formatting helpers used across PDF generators.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::rich::{rich, Run};
use crate::typeset::{image_kind, INVOICE_FONTS};
use crate::DocError;

/// Practice letterhead, margins, font, logo and signature shared by letters, reminders, statements,
/// reports and applications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PracticeHeader {
    /// Print the text letterhead (lines left, registration note and logo right). Set `false` when using a
    /// pre-printed or image letterhead that already carries them.
    pub show_head: bool,
    /// Top page margin in mm (default 20).
    pub margin_top_mm: u32,
    /// Bottom page margin in mm (default 18).
    pub margin_bottom_mm: u32,
    /// Letterhead lines, one per line (`<b>`/`<i>`/`<u>` supported; without formatting, first line is bold).
    pub letterhead: Vec<String>,
    /// "Eintragungsvermerk", small and grey at the top right (`<b>`/`<i>`/`<u>` supported).
    pub registration_note: String,
    /// Logo above the registration note (PNG or JPEG bytes), 26 mm wide.
    pub logo: Option<Vec<u8>>,
    /// Stamp / signature at the end (PNG or JPEG bytes), 60 mm wide.
    pub signature: Option<Vec<u8>>,
    /// Where the stamp / signature sits: "left" (default), "center" or "right".
    pub signature_align: String,
    /// Font family, one of [`crate::INVOICE_FONTS`]; anything else falls back to DejaVu Sans.
    pub font: String,
}

impl Default for PracticeHeader {
    fn default() -> Self {
        Self {
            show_head: true,
            margin_top_mm: 20,
            margin_bottom_mm: 18,
            letterhead: Vec::new(),
            registration_note: String::new(),
            logo: None,
            signature: None,
            signature_align: "left".into(),
            font: String::new(),
        }
    }
}

pub(crate) fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

pub(crate) fn validate_margins(top_mm: u32, bottom_mm: u32) -> Result<(), DocError> {
    if top_mm > 150 || bottom_mm > 100 {
        return Err(DocError::Input("page margins leave no room for the document".into()));
    }
    Ok(())
}

pub(crate) fn resolve_font(font: &str) -> &'static str {
    INVOICE_FONTS.iter().find(|f| **f == font.trim()).copied().unwrap_or(INVOICE_FONTS[0])
}

pub(crate) fn resolve_align(align: &str) -> &'static str {
    match align {
        "center" => "center",
        "right" => "right",
        _ => "left",
    }
}

/// Letterhead lines as styled runs: without any formatting tags the first line is bold.
pub(crate) fn head_lines(letterhead: &[String]) -> Vec<Vec<Run>> {
    let text = letterhead.iter().map(|l| l.trim_end()).filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n");
    let legacy = !["<b>", "<i>", "<u>"].iter().any(|t| text.contains(t));
    let mut lines: Vec<Vec<Run>> = vec![Vec::new()];
    for run in rich(&text, &BTreeMap::new()) {
        if run.br {
            lines.push(Vec::new());
        } else if let Some(line) = lines.last_mut() {
            line.push(run);
        }
    }
    lines.retain(|l| !l.is_empty());
    if legacy {
        if let Some(first) = lines.first_mut() {
            first.iter_mut().for_each(|r| r.b = true);
        }
    }
    lines
}

/// Validates PNG/JPEG bytes and registers them as a virtual file for Typst.
pub(crate) fn push_image(files: &mut Vec<(String, Vec<u8>)>, name: &str, data: &Option<Vec<u8>>) -> Result<Option<String>, DocError> {
    let Some(data) = data else { return Ok(None) };
    let kind = image_kind(data).ok_or_else(|| DocError::Image(format!("{name}: neither PNG nor JPEG")))?;
    let file = format!("{name}.{kind}");
    files.push((file.clone(), data.clone()));
    Ok(Some(file))
}

/// Validates a full-page letterhead background image `(bytes, ext)` using magic bytes and registers it.
pub(crate) fn push_letterhead_image(
    files: &mut Vec<(String, Vec<u8>)>,
    image: &Option<(Vec<u8>, String)>,
) -> Result<Option<String>, DocError> {
    let Some((bytes, _ext)) = image else { return Ok(None) };
    let kind = image_kind(bytes).ok_or_else(|| DocError::Image("letterhead_image: neither PNG nor JPEG".into()))?;
    let file = format!("letterhead_bg.{kind}");
    files.push((file.clone(), bytes.clone()));
    Ok(Some(file))
}

/// Formats tenths as German decimal without trailing ".0" (e.g. 200 -> "20", 135 -> "13,5", 5 -> "0,5").
pub(crate) fn tenths_text(tenths: u32) -> String {
    if tenths % 10 == 0 {
        (tenths / 10).to_string()
    } else {
        format!("{},{}", tenths / 10, tenths % 10)
    }
}

/// Splits runs from [`rich`] on blank lines (two consecutive line breaks) into paragraphs.
pub(crate) fn rich_paragraphs(text: &str, vars: &BTreeMap<String, String>) -> Vec<Vec<Run>> {
    let runs = rich(text, vars);
    let mut paragraphs: Vec<Vec<Run>> = Vec::new();
    let mut current: Vec<Run> = Vec::new();
    let mut i = 0;
    while i < runs.len() {
        if runs[i].br && i + 1 < runs.len() && runs[i + 1].br {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
            while i < runs.len() && runs[i].br {
                i += 1;
            }
        } else {
            current.push(runs[i].clone());
            i += 1;
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs
}

/// Prepares the common JSON object fields for a [`PracticeHeader`] and optional background image.
pub(crate) fn prepare_head(
    header: &PracticeHeader,
    letterhead_image: &Option<(Vec<u8>, String)>,
    files: &mut Vec<(String, Vec<u8>)>,
) -> Result<Value, DocError> {
    validate_margins(header.margin_top_mm, header.margin_bottom_mm)?;
    let logo = if header.show_head { push_image(files, "logo", &header.logo)? } else { None };
    let signature = push_image(files, "signature", &header.signature)?;
    let bg = push_letterhead_image(files, letterhead_image)?;
    Ok(json!({
        "show_head": header.show_head,
        "margin_top": header.margin_top_mm,
        "margin_bottom": header.margin_bottom_mm,
        "font": resolve_font(&header.font),
        "letterhead": head_lines(&header.letterhead),
        "registration_note": rich(&header.registration_note, &BTreeMap::new()),
        "logo": logo,
        "signature": signature,
        "signature_align": resolve_align(&header.signature_align),
        "letterhead_image": bg,
    }))
}

/// Maps image-decoding Typst errors into [`DocError::Image`].
pub(crate) fn map_image_err(e: DocError) -> DocError {
    match e {
        DocError::Typeset(text) if text.to_lowercase().contains("image") || text.to_lowercase().contains("decode") => {
            DocError::Image(text)
        }
        other => other,
    }
}
