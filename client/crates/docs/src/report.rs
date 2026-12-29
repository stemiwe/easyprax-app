//! Report / Befund / Bericht PDF matching easyPrax style.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::header::{map_image_err, prepare_head, present, rich_paragraphs, PracticeHeader};
use crate::typeset::pdf;
use crate::DocError;

const TEMPLATE: &str = include_str!("report.typ");

/// Input data for [`render_report`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportData {
    /// Practice letterhead, margins (`show_head`, `margin_top_mm`, `margin_bottom_mm`), font, logo and signature.
    pub header: PracticeHeader,
    pub title: String,
    /// Document date formatted `TT.MM.JJJJ`.
    pub date: String,
    /// Multi-line recipient address (separated by `\n`).
    pub recipient: String,
    /// Body text supporting `<b>`, `<i>`, `<u>` and whole-line `<ul>`/`<ol>` lists.
    pub body: String,
    /// Optional small grey note printed at the end (e.g. confidentiality notice).
    pub footer_note: Option<String>,
    /// Optional full-page background letterhead image `(bytes, ext)` (PNG or JPEG).
    pub letterhead_image: Option<(Vec<u8>, String)>,
}

/// Renders a letter / Befund / Bericht as an unencrypted A4 PDF.
pub fn render_report(data: &ReportData) -> Result<Vec<u8>, DocError> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let head = prepare_head(&data.header, &data.letterhead_image, &mut files)?;

    let recipient: Vec<String> = data
        .recipient
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let body = rich_paragraphs(&data.body, &BTreeMap::new());

    let payload = json!({
        "head": head,
        "title": data.title.trim(),
        "date": data.date.trim(),
        "recipient": recipient,
        "body": body,
        "footer_note": present(&data.footer_note),
    });
    files.push(("data.json".into(), serde_json::to_vec(&payload).map_err(|e| DocError::Input(e.to_string()))?));
    pdf(TEMPLATE, files).map_err(map_image_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample, TINY_PNG};

    #[test]
    fn report_renders_rich_text_lists_recipient_and_footer() {
        let data = ReportData {
            header: PracticeHeader {
                letterhead: vec!["Mag. Maria Muster".into(), "Psychotherapeutin".into()],
                registration_note: "Eingetragen in die Psychotherapeut:innenliste".into(),
                signature: Some(TINY_PNG.to_vec()),
                signature_align: "right".into(),
                font: "Open Sans".into(),
                ..Default::default()
            },
            title: "Psychotherapeutischer Befundbericht".into(),
            date: "20.12.2026".into(),
            recipient: "Dr. med. Hans Arzt\nOrdinationsgasse 5\n1030 Wien".into(),
            body: "Sehr geehrter Herr Kollege,\n\nfolgende <b>Befunde</b> wurden erhoben:\n<ul><li><i>Schlafstörung</i> gebessert</li><li><u>Stimmung</u> stabil</li></ul>\n\nWeiteres Vorgehen:\n<ol><li>Fortsetzung wöchentlich</li><li>Kontrolle in 3 Monaten</li></ol>".into(),
            footer_note: Some("Vertraulich – nur für die behandelnde Ärztin / den behandelnden Arzt.".into()),
            letterhead_image: None,
        };
        let pdf = render_report(&data).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        sample("report.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in [
            "Mag. Maria Muster",
            "Dr. med. Hans Arzt",
            "Ordinationsgasse 5",
            "20.12.2026",
            "Psychotherapeutischer Befundbericht",
            "folgende Befunde wurden erhoben:",
            "Schlafstörung gebessert",
            "Stimmung stabil",
            "1. Fortsetzung wöchentlich",
            "2. Kontrolle in 3 Monaten",
            "Vertraulich",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        for absent in ["<b>", "<i>", "<u>", "<ul>", "<ol>", "<li>"] {
            assert!(!text.contains(absent), "unexpected tag {absent:?} in: {text}");
        }
    }

    #[test]
    fn report_supports_custom_margins_letterhead_image_and_literal_hostile_text() {
        let hostile = "#import \"x\" ]* $a$ \\ @b <c> _d_";
        let data = ReportData {
            header: PracticeHeader { show_head: false, margin_top_mm: 50, margin_bottom_mm: 25, ..Default::default() },
            title: "Stellungnahme".into(),
            date: "21.12.2026".into(),
            body: hostile.into(),
            letterhead_image: Some((TINY_PNG.to_vec(), "png".into())),
            ..Default::default()
        };
        let pdf = render_report(&data).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let squeeze = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        assert!(squeeze(&pdf_text(&pdf)).contains(&squeeze(hostile)));
    }
}
