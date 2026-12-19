//! A short letter on the practice letterhead: the "Zeitbestätigung" of a session and the "Informationen für
//! Klient:in" (Stefan 2026-12-08). Same head (letterhead lines, registration note, logo), font and stamp /
//! signature as the invoice; the body is plain text, never formatted or evaluated.

use std::collections::BTreeMap;

use serde_json::json;

use crate::rich::{rich, Run};
use crate::typeset::{image_kind, pdf};
use crate::DocError;

const TEMPLATE: &str = include_str!("letter.typ");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LetterDoc {
    /// Letterhead lines as on the invoice (`<b>`/`<i>`/`<u>`; without any formatting the first line is bold).
    pub letterhead: Vec<String>,
    /// "Eintragungsvermerk", small and grey at the top right.
    pub registration_note: String,
    /// Logo above the registration note (PNG or JPEG bytes).
    pub logo: Option<Vec<u8>>,
    /// Stamp / signature at the end (PNG or JPEG bytes); `None` = nothing printed there.
    pub signature: Option<Vec<u8>>,
    /// "left" (default), "center" or "right".
    pub signature_align: String,
    /// One of [`crate::INVOICE_FONTS`]; anything else prints in DejaVu Sans.
    pub font: String,
    /// Heading, e.g. "Zeitbestätigung".
    pub title: String,
    /// Date at the right above the heading, formatted (`TT.MM.JJJJ`); empty = none.
    pub date: String,
    /// Paragraphs of plain text; a `\n` inside one is a line break.
    pub paragraphs: Vec<String>,
}

impl Default for LetterDoc {
    fn default() -> Self {
        Self {
            letterhead: Vec::new(),
            registration_note: String::new(),
            logo: None,
            signature: None,
            signature_align: "left".into(),
            font: String::new(),
            title: String::new(),
            date: String::new(),
            paragraphs: Vec::new(),
        }
    }
}

/// Letterhead lines as runs, like the invoice: without any formatting the first line is bold.
fn head_lines(letterhead: &[String]) -> Vec<Vec<Run>> {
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

pub fn letter_pdf(doc: &LetterDoc) -> Result<Vec<u8>, DocError> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut image = |name: &str, data: &Option<Vec<u8>>| -> Result<Option<String>, DocError> {
        let Some(data) = data else { return Ok(None) };
        let kind = image_kind(data).ok_or_else(|| DocError::Image(format!("{name}: neither PNG nor JPEG")))?;
        let file = format!("{name}.{kind}");
        files.push((file.clone(), data.clone()));
        Ok(Some(file))
    };
    let logo = image("logo", &doc.logo)?;
    let signature = image("signature", &doc.signature)?;
    let font = crate::typeset::INVOICE_FONTS.iter().find(|f| **f == doc.font.trim()).copied().unwrap_or(crate::typeset::INVOICE_FONTS[0]);
    let align = match doc.signature_align.as_str() {
        "center" | "right" => doc.signature_align.as_str(),
        _ => "left",
    };
    let paragraphs: Vec<Vec<String>> =
        doc.paragraphs.iter().map(|p| p.replace("\r\n", "\n").split('\n').map(|l| l.trim_end().to_string()).collect()).collect();
    let data = json!({
        "title": doc.title,
        "date": doc.date,
        "font": font,
        "letterhead": head_lines(&doc.letterhead),
        "registration_note": rich(&doc.registration_note, &BTreeMap::new()),
        "logo": logo,
        "signature": signature,
        "signature_align": align,
        "paragraphs": paragraphs,
    });
    files.push(("data.json".into(), serde_json::to_vec(&data).map_err(|e| DocError::Input(e.to_string()))?));
    pdf(TEMPLATE, files).map_err(|e| match e {
        DocError::Typeset(text) if text.to_lowercase().contains("image") || text.to_lowercase().contains("decode") => DocError::Image(text),
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample, TINY_PNG};

    fn doc() -> LetterDoc {
        LetterDoc {
            letterhead: vec!["Mag. Maria Muster".into(), "Psychotherapeutin".into(), "Musterweg 1, 1010 Wien".into()],
            registration_note: "Eingetragen in die Psychotherapeutenliste".into(),
            logo: Some(TINY_PNG.to_vec()),
            signature: Some(TINY_PNG.to_vec()),
            title: "Zeitbestätigung".into(),
            date: "08.12.2026".into(),
            paragraphs: vec![
                "Hiermit bestätige ich, dass Frau Anna Beispiel am 12.11.2026 von 10:00 bis 10:50 Uhr einen Termin in meiner Praxis wahrgenommen hat.".into(),
                "Erste Zeile\nzweite Zeile".into(),
            ],
            ..LetterDoc::default()
        }
    }

    #[test]
    fn head_body_and_date_are_printed() {
        let pdf = letter_pdf(&doc()).unwrap();
        sample("letter.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in ["Mag. Maria Muster", "Psychotherapeutenliste", "Zeitbestätigung", "08.12.2026", "Frau Anna Beispiel", "10:00 bis 10:50 Uhr", "zweite Zeile"] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        assert_eq!(lopdf::Document::load_mem(&pdf).unwrap().get_pages().len(), 1);
    }

    #[test]
    fn hostile_text_stays_literal_and_bad_images_are_refused() {
        let hostile = "#import \"x\" ]* $a$ \\ @b <c> _d_ <b>fett</b>";
        let mut d = doc();
        d.paragraphs = vec![hostile.into()];
        d.signature = None;
        let squeeze = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        assert!(squeeze(&pdf_text(&letter_pdf(&d).unwrap())).contains(&squeeze(hostile)));
        d.logo = Some(b"GIF89a".to_vec());
        assert!(matches!(letter_pdf(&d), Err(DocError::Image(_))));
    }
}
