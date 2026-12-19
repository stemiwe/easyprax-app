//! The session notes of one client as a PDF ("Sitzungsprotokolle", Stefan 2026-12-08).

use serde::Serialize;
use serde_json::json;

use std::collections::BTreeMap;

use crate::rich::rich;
use crate::typeset::pdf;
use crate::DocError;

const TEMPLATE: &str = include_str!("notes.typ");

/// One session: heading ("Sitzung 3 · 12.11.2026"), a small second line (kind, length) and the texts.
#[derive(Debug, Clone, Default, Serialize)]
pub struct NotesSession {
    pub title: String,
    pub meta: String,
    /// (field heading, text with the small `<b><i><u>` markup of the session form); empty texts are left out by the caller.
    pub entries: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct NotesDoc {
    /// Practice name, small above the title.
    pub practice: String,
    /// Client name, also in the footer of every page.
    pub client: String,
    /// What the PDF holds, e.g. "alle Felder" / "nur öffentliche Felder" (footer and head).
    pub scope: String,
    /// Label/value lines under the title (Klient:in, Kürzel, Zeitraum, Inhalt, Erstellt am).
    pub head: Vec<(String, String)>,
    pub sessions: Vec<NotesSession>,
}

pub fn notes_pdf(doc: &NotesDoc) -> Result<Vec<u8>, DocError> {
    let sessions: Vec<_> = doc
        .sessions
        .iter()
        .map(|s| json!({"title": s.title, "meta": s.meta, "entries": s.entries.iter().map(|(l, t)| json!({"label": l, "runs": rich(t, &BTreeMap::new())})).collect::<Vec<_>>()}))
        .collect();
    let data = json!({
        "practice": doc.practice,
        "client": doc.client,
        "scope": doc.scope,
        "head": doc.head.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "sessions": sessions,
    });
    let data = serde_json::to_vec(&data).map_err(|e| DocError::Input(e.to_string()))?;
    pdf(TEMPLATE, vec![("data.json".into(), data)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample};

    fn doc() -> NotesDoc {
        NotesDoc {
            practice: "Praxis Mag. Maria Muster".into(),
            client: "Anna Beispiel".into(),
            scope: "nur öffentliche Felder".into(),
            head: vec![("Klient:in".into(), "Anna Beispiel".into()), ("Kürzel".into(), "AnBe".into())],
            sessions: vec![
                NotesSession {
                    title: "Sitzung 1 · 03.11.2026".into(),
                    meta: "Psychotherapie · 1 Einheit".into(),
                    entries: vec![("Thema".into(), "Erstes Kennenlernen\nzweite Zeile".into())],
                },
                NotesSession { title: "Sitzung 2 · 10.11.2026".into(), meta: String::new(), entries: vec![] },
            ],
        }
    }

    #[test]
    fn sessions_and_texts_are_printed() {
        let pdf = notes_pdf(&doc()).unwrap();
        sample("notes.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in ["Sitzungsprotokolle", "Anna Beispiel", "AnBe", "Sitzung 1 · 03.11.2026", "Thema", "Erstes Kennenlernen", "zweite Zeile", "Keine Notizen.", "Seite 1 von 1"] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
    }

    #[test]
    fn formatting_tags_are_never_printed() {
        let mut d = doc();
        d.sessions[0].entries = vec![("Thema".into(), "<b>fett</b> und <i>schief</i> <u>unter</u>\nZeile 2".into())];
        let text = pdf_text(&notes_pdf(&d).unwrap());
        assert!(text.contains("fett und schief unter"), "{text}");
        assert!(!text.contains("<b>") && !text.contains("</i>"), "{text}");
    }

    #[test]
    fn hostile_text_is_literal_and_long_notes_break_pages() {
        let hostile = "#import \"x\" ]* $a$ \\ @b <c> _d_";
        let mut d = doc();
        d.sessions[0].entries.push(("Notiz".into(), hostile.into()));
        for i in 0..40 {
            d.sessions.push(NotesSession { title: format!("Sitzung {}", i + 3), meta: String::new(), entries: vec![("Thema".into(), "Text ".repeat(80))] });
        }
        let pdf = notes_pdf(&d).unwrap();
        assert!(lopdf::Document::load_mem(&pdf).unwrap().get_pages().len() > 2);
        let squeeze = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        assert!(squeeze(&pdf_text(&pdf)).contains(&squeeze(hostile)));
    }
}
