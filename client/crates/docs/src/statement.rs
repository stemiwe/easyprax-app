//! Performance statement PDF ("Leistungsnachweis" / "Leistungsnachweis für die Krankenkasse").
//! Never contains prices or amounts.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::header::{map_image_err, prepare_head, present, PracticeHeader};
use crate::typeset::pdf;
use crate::DocError;

const TEMPLATE: &str = include_str!("statement.typ");

/// One session row in [`StatementData`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatementRow {
    pub date: String,
    pub service: String,
    pub minutes: Option<u32>,
}

/// Summary row grouped by service kind (shown on the insurer variant).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatementSummaryRow {
    pub service: String,
    pub count: u32,
    pub minutes: u32,
}

/// Input data for [`render_statement`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatementData {
    pub header: PracticeHeader,
    /// Optional "Psychotherapiemethode".
    pub method: Option<String>,
    pub client_name: String,
    pub client_street: Option<String>,
    pub client_zip_city: Option<String>,
    pub birth_date: Option<String>,
    pub svnr_full: Option<String>,
    /// Shown only when `insurer_variant == true`.
    pub insurer: Option<String>,
    /// ICD-10 diagnoses shown only when `insurer_variant == true`.
    pub diagnoses: Vec<String>,
    pub from_date: String,
    pub to_date: String,
    /// Issue date (today) formatted `TT.MM.JJJJ`.
    pub date: String,
    pub rows: Vec<StatementRow>,
    /// Shown only when `insurer_variant == true`.
    pub summary: Vec<StatementSummaryRow>,
    pub insurer_variant: bool,
    /// Optional full-page background letterhead image `(bytes, ext)` (PNG or JPEG).
    pub letterhead_image: Option<(Vec<u8>, String)>,
}

fn format_minutes(minutes: Option<u32>) -> String {
    match minutes {
        Some(m) if m > 0 => format!("{m} Minuten"),
        _ => "–".into(),
    }
}

/// Renders a performance statement (Leistungsnachweis) as an unencrypted A4 PDF.
/// Never prints prices or monetary amounts.
pub fn render_statement(data: &StatementData) -> Result<Vec<u8>, DocError> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let head = prepare_head(&data.header, &data.letterhead_image, &mut files)?;

    let title = if data.insurer_variant {
        "Leistungsnachweis für die Krankenkasse"
    } else {
        "Leistungsnachweis"
    };
    let period = match (data.from_date.trim(), data.to_date.trim()) {
        ("", "") => String::new(),
        (a, "") => a.to_string(),
        ("", b) => b.to_string(),
        (a, b) => format!("{a} – {b}"),
    };

    let mut recipient: Vec<String> = Vec::new();
    if !data.client_name.trim().is_empty() {
        recipient.push(data.client_name.trim().to_string());
    }
    if let Some(s) = present(&data.client_street) {
        recipient.push(s.to_string());
    }
    if let Some(z) = present(&data.client_zip_city) {
        recipient.push(z.to_string());
    }
    if let Some(b) = present(&data.birth_date) {
        recipient.push(format!("geboren am {b}"));
    }
    if let Some(s) = present(&data.svnr_full) {
        recipient.push(format!("SVNR: {s}"));
    }
    if data.insurer_variant {
        if let Some(ins) = present(&data.insurer) {
            recipient.push(format!("Krankenkasse: {ins}"));
        }
    }

    let total_minutes: u32 = data.rows.iter().filter_map(|r| r.minutes).sum();
    let rows: Vec<_> = data
        .rows
        .iter()
        .map(|r| {
            let service = if r.service.trim().is_empty() { "Psychotherapie" } else { r.service.trim() };
            json!({
                "date": r.date.trim(),
                "service": service,
                "duration": format_minutes(r.minutes),
            })
        })
        .collect();

    let row_count_label = match data.rows.len() {
        1 => "1 Sitzung".to_string(),
        n => format!("{n} Sitzungen"),
    };
    let total_duration = if total_minutes > 0 { format!("{total_minutes} Minuten") } else { String::new() };

    let summary: Vec<_> = if data.insurer_variant {
        data.summary
            .iter()
            .map(|s| {
                json!({
                    "service": s.service.trim(),
                    "count": s.count,
                    "duration": format_minutes((s.minutes > 0).then_some(s.minutes)),
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    let diagnoses: Vec<&str> = if data.insurer_variant {
        data.diagnoses.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect()
    } else {
        Vec::new()
    };

    let payload = json!({
        "head": head,
        "title": title,
        "period": period,
        "recipient": recipient,
        "insurer_variant": data.insurer_variant,
        "diagnoses": diagnoses,
        "rows": rows,
        "row_count_label": row_count_label,
        "total_duration": total_duration,
        "summary": summary,
        "method": present(&data.method),
        "date": data.date.trim(),
    });
    files.push(("data.json".into(), serde_json::to_vec(&payload).map_err(|e| DocError::Input(e.to_string()))?));
    pdf(TEMPLATE, files).map_err(map_image_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample, TINY_PNG};

    fn base_statement(insurer_variant: bool) -> StatementData {
        StatementData {
            header: PracticeHeader {
                letterhead: vec!["Mag. Maria Muster".into(), "Psychotherapeutin".into()],
                signature: Some(TINY_PNG.to_vec()),
                ..Default::default()
            },
            method: Some("Systemische Familientherapie".into()),
            client_name: "Anna Beispiel".into(),
            client_street: Some("Beispielgasse 7/3".into()),
            client_zip_city: Some("1020 Wien".into()),
            birth_date: Some("05.03.1990".into()),
            svnr_full: Some("1234 050390".into()),
            insurer: Some("ÖGK".into()),
            diagnoses: vec!["F32.1 Mittelgradige depressive Episode".into()],
            from_date: "01.10.2026".into(),
            to_date: "31.12.2026".into(),
            date: "31.12.2026".into(),
            rows: vec![
                StatementRow { date: "10.10.2026".into(), service: "Einzelpsychotherapie".into(), minutes: Some(50) },
                StatementRow { date: "24.10.2026".into(), service: "Einzelpsychotherapie".into(), minutes: Some(50) },
            ],
            summary: vec![StatementSummaryRow { service: "Einzelpsychotherapie".into(), count: 2, minutes: 100 }],
            insurer_variant,
            ..Default::default()
        }
    }

    #[test]
    fn client_statement_has_no_prices_or_insurer_details() {
        let pdf = render_statement(&base_statement(false)).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        sample("statement_client.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in [
            "Leistungsnachweis",
            "01.10.2026 – 31.12.2026",
            "Anna Beispiel",
            "geboren am 05.03.1990",
            "SVNR: 1234 050390",
            "10.10.2026",
            "Einzelpsychotherapie",
            "50 Minuten",
            "2 Sitzungen",
            "100 Minuten",
            "Systemische Familientherapie",
            "Hiermit wird bestätigt, dass die angeführten Leistungen in Anspruch genommen wurden.",
            "31.12.2026",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        for absent in ["€", "EUR", "Kosten", "Betrag", "ÖGK", "F32.1", "Art der Leistung"] {
            assert!(!text.contains(absent), "unexpected {absent:?} in: {text}");
        }
    }

    #[test]
    fn insurer_statement_includes_insurer_diagnoses_and_summary_without_prices() {
        let pdf = render_statement(&base_statement(true)).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        sample("statement_insurer.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in [
            "Leistungsnachweis für die Krankenkasse",
            "Krankenkasse: ÖGK",
            "Diagnose(n) nach ICD-10:",
            "F32.1 Mittelgradige depressive Episode",
            "Art der Leistung",
            "Anzahl",
            "Hiermit wird bestätigt, dass die angeführten Leistungen in Anspruch genommen wurden.",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        for absent in ["€", "EUR", "Kosten", "Betrag"] {
            assert!(!text.contains(absent), "unexpected {absent:?} in: {text}");
        }
    }
}
