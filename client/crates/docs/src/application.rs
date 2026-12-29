//! Insurer application datasheet PDF ("Datenblatt zum Erstantrag / Folgeantrag").

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::header::{map_image_err, prepare_head, present, PracticeHeader};
use crate::typeset::pdf;
use crate::DocError;

const TEMPLATE: &str = include_str!("application.typ");

const DISCLAIMER: &str = "Hinweis: Datenblatt zur Unterstützung — kein amtliches Formular der Versicherung.";

/// Input data for [`render_application`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplicationData {
    pub header: PracticeHeader,
    /// e.g. `"Erstantrag"` or `"Folgeantrag"`.
    pub kind_label: String,
    pub insurer_label: String,
    pub requested: Option<u32>,
    /// Requested period as formatted text, e.g. `"01.01.2027 bis 31.12.2027"`.
    pub period: String,
    pub client_name: String,
    pub birth_date: Option<String>,
    pub svnr_full: Option<String>,
    pub address: String,
    pub diagnoses: Vec<String>,
    pub method: Option<String>,
    pub therapy_start: Option<String>,
    pub session_count: u32,
    pub first_session: Option<String>,
    pub last_session: Option<String>,
    pub note: String,
    pub submitted_on: Option<String>,
    pub status_label: Option<String>,
    pub approved_on: Option<String>,
    pub approved_sessions: Option<u32>,
    pub approved_period: Option<String>,
    pub rejected_on: Option<String>,
    /// Issue date formatted `TT.MM.JJJJ`.
    pub date: String,
    /// Optional full-page background letterhead image `(bytes, ext)` (PNG or JPEG).
    pub letterhead_image: Option<(Vec<u8>, String)>,
}

fn dash_or(s: &str) -> Vec<String> {
    let t = s.trim();
    if t.is_empty() { vec!["–".into()] } else { vec![t.to_string()] }
}

fn opt_dash(s: &Option<String>) -> Vec<String> {
    match present(s) {
        Some(v) => vec![v.to_string()],
        None => vec!["–".into()],
    }
}

/// Renders an insurer application datasheet as an unencrypted A4 PDF.
pub fn render_application(data: &ApplicationData) -> Result<Vec<u8>, DocError> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let head = prepare_head(&data.header, &data.letterhead_image, &mut files)?;

    let kind = if data.kind_label.trim().is_empty() { "Antrag" } else { data.kind_label.trim() };
    let title = format!("Datenblatt zum {kind} auf Kostenzuschuss für Psychotherapie");

    // 1. Antrag
    let mut antrag_rows: Vec<(&str, Vec<String>)> = vec![
        ("Versicherungsträger", dash_or(&data.insurer_label)),
        ("Antragsart", vec![kind.to_string()]),
        (
            "Beantragte Sitzungen",
            vec![data.requested.map(|n| n.to_string()).unwrap_or_else(|| "–".into())],
        ),
        ("Beantragter Zeitraum", dash_or(&data.period)),
    ];
    if let Some(sub) = present(&data.submitted_on) {
        antrag_rows.push(("Eingereicht am", vec![sub.to_string()]));
    }
    if let Some(st) = present(&data.status_label) {
        antrag_rows.push(("Status", vec![st.to_string()]));
    }

    // 2. Versicherte Person
    let address_lines: Vec<String> = data
        .address
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let person_rows: Vec<(&str, Vec<String>)> = vec![
        ("Name", dash_or(&data.client_name)),
        ("Geburtsdatum", opt_dash(&data.birth_date)),
        ("Sozialversicherungsnummer", opt_dash(&data.svnr_full)),
        ("Adresse", if address_lines.is_empty() { vec!["–".into()] } else { address_lines }),
    ];

    // 3. Behandlung
    let diag_lines: Vec<String> = data
        .diagnoses
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let sessions_text = match (present(&data.first_session), present(&data.last_session)) {
        (Some(f), Some(l)) => format!("{} (erste am {f}, letzte am {l})", data.session_count),
        (Some(f), None) => format!("{} (erste am {f})", data.session_count),
        _ => data.session_count.to_string(),
    };
    let mut treatment_rows: Vec<(&str, Vec<String>)> = vec![(
        "Diagnose(n) nach ICD-10",
        if diag_lines.is_empty() { vec!["–".into()] } else { diag_lines },
    )];
    if let Some(m) = present(&data.method) {
        treatment_rows.push(("Psychotherapiemethode", vec![m.to_string()]));
    }
    treatment_rows.push(("Beginn der Behandlung", opt_dash(&data.therapy_start)));
    treatment_rows.push(("Sitzungen bisher", vec![sessions_text]));
    let note_lines: Vec<String> = data
        .note
        .replace("\r\n", "\n")
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect();
    if note_lines.iter().any(|l| !l.trim().is_empty()) {
        treatment_rows.push(("Anmerkungen", note_lines));
    }

    let mut sections = vec![
        json!({ "heading": "Antrag", "rows": antrag_rows }),
        json!({ "heading": "Versicherte Person", "rows": person_rows }),
        json!({ "heading": "Behandlung", "rows": treatment_rows }),
    ];

    // 4. Entscheidung (only if any decision field is present)
    let mut decision_rows: Vec<(&str, Vec<String>)> = Vec::new();
    if let Some(a) = present(&data.approved_on) {
        decision_rows.push(("Bewilligt am", vec![a.to_string()]));
    }
    if let Some(n) = data.approved_sessions {
        decision_rows.push(("Bewilligte Sitzungen", vec![n.to_string()]));
    }
    if let Some(p) = present(&data.approved_period) {
        decision_rows.push(("Bewilligungszeitraum", vec![p.to_string()]));
    }
    if let Some(r) = present(&data.rejected_on) {
        decision_rows.push(("Abgelehnt am", vec![r.to_string()]));
    }
    if !decision_rows.is_empty() {
        sections.push(json!({ "heading": "Entscheidung", "rows": decision_rows }));
    }

    let payload = json!({
        "head": head,
        "title": title,
        "disclaimer": DISCLAIMER,
        "sections": sections,
        "date": data.date.trim(),
    });
    files.push(("data.json".into(), serde_json::to_vec(&payload).map_err(|e| DocError::Input(e.to_string()))?));
    pdf(TEMPLATE, files).map_err(map_image_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample, TINY_PNG};

    fn sample_application(with_decision: bool) -> ApplicationData {
        ApplicationData {
            header: PracticeHeader {
                letterhead: vec!["Mag. Maria Muster".into(), "Psychotherapeutin".into()],
                signature: Some(TINY_PNG.to_vec()),
                ..Default::default()
            },
            kind_label: if with_decision { "Folgeantrag".into() } else { "Erstantrag".into() },
            insurer_label: "ÖGK – Österreichische Gesundheitskasse".into(),
            requested: Some(50),
            period: "01.01.2027 bis 31.12.2027".into(),
            client_name: "Anna Beispiel".into(),
            birth_date: Some("05.03.1990".into()),
            svnr_full: Some("1234 050390".into()),
            address: "Beispielgasse 7/3, 1020 Wien".into(),
            diagnoses: vec!["F32.1 Mittelgradige depressive Episode".into(), "F41.1 Generalisierte Angststörung".into()],
            method: Some("Systemische Familientherapie".into()),
            therapy_start: Some("10.02.2026".into()),
            session_count: 10,
            first_session: Some("10.02.2026".into()),
            last_session: Some("15.12.2026".into()),
            note: "Fortführung der Behandlung indiziert.".into(),
            submitted_on: Some("18.12.2026".into()),
            status_label: Some(if with_decision { "Bewilligt".into() } else { "Eingereicht".into() }),
            approved_on: with_decision.then(|| "23.12.2026".into()),
            approved_sessions: with_decision.then_some(40),
            approved_period: with_decision.then(|| "ab 01.01.2027 bis 31.12.2027".into()),
            rejected_on: None,
            date: "26.12.2026".into(),
            letterhead_image: None,
        }
    }

    #[test]
    fn application_without_decision_omits_decision_section() {
        let pdf = render_application(&sample_application(false)).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        sample("application_erstantrag.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in [
            "Datenblatt zum Erstantrag auf Kostenzuschuss für Psychotherapie",
            "Hinweis: Datenblatt zur Unterstützung — kein amtliches Formular der Versicherung.",
            "Antrag",
            "ÖGK – Österreichische Gesundheitskasse",
            "50",
            "01.01.2027 bis 31.12.2027",
            "Versicherte Person",
            "Anna Beispiel",
            "05.03.1990",
            "1234 050390",
            "Behandlung",
            "F32.1 Mittelgradige depressive Episode",
            "Systemische Familientherapie",
            "10 (erste am 10.02.2026, letzte am 15.12.2026)",
            "Fortführung der Behandlung indiziert.",
            "26.12.2026",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        assert!(!text.contains("Entscheidung"), "unexpected Entscheidung section: {text}");
    }

    #[test]
    fn application_with_decision_includes_decision_section() {
        let pdf = render_application(&sample_application(true)).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        sample("application_folgeantrag.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in [
            "Datenblatt zum Folgeantrag auf Kostenzuschuss für Psychotherapie",
            "Entscheidung",
            "Bewilligt am",
            "23.12.2026",
            "Bewilligte Sitzungen",
            "40",
            "ab 01.01.2027 bis 31.12.2027",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
    }
}
