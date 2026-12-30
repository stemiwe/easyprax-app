//! "Sitzungsprotokolle": all session notes of one client as a PDF, either every field or only the public ones
//! (Stefan 2026-12-08). Built in memory on request, never stored; saving goes through the shell's save dialog.

use serde::Deserialize;
use serde_json::{json, Value};

use easyprax_docs::{notes_pdf, NotesDoc, NotesSession};

use crate::domain::client::load_client;
use crate::domain::practice::load_practice;
use crate::domain::{session, settings, Ctx};
use crate::error::{err, internal, Result};
use crate::util::{b64, german_date, today};
use crate::Core;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct NotesArgs {
    pub(crate) client_id: String,
    /// Only fields marked "öffentlich".
    #[serde(default)]
    pub(crate) public_only: bool,
    /// Set by the shell's save dialog (`client_notes_export`).
    #[serde(default)]
    pub(crate) path: String,
}

/// The PDF and its suggested file name.
pub(crate) fn build(ctx: &Ctx, args: &NotesArgs) -> Result<(Vec<u8>, String)> {
    let client = load_client(ctx, &args.client_id)?;
    let practice = load_practice(ctx)?;
    let fields = settings::fields(ctx)?;
    let kinds = settings::kinds(ctx)?;
    let mut sessions = session::list(ctx, Some(&args.client_id))?;
    sessions.reverse(); // oldest first
    let mut out = Vec::new();
    for s in &sessions {
        let text = |v: &Value| v.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let entries: Vec<(String, String)> = if args.public_only {
            fields
                .iter()
                .filter(|(_, f)| f.public)
                .map(|(id, f)| (f.label.clone(), s["entries"].get(id).map(text).unwrap_or_default()))
                .filter(|(_, t)| !t.is_empty())
                .collect()
        } else {
            s["texts"]
                .as_array()
                .map(|all| all.iter().map(|e| (e["label"].as_str().unwrap_or("").to_string(), text(e))).filter(|(_, t)| !t.is_empty()).collect())
                .unwrap_or_default()
        };
        let date = german_date(s["date"].as_str().unwrap_or(""));
        let title = match s["nr"].as_u64() {
            Some(nr) => format!("Sitzung {nr} · {date}"),
            None => format!("Sitzung · {date}"),
        };
        let kind = s["kind_id"].as_str().and_then(|k| kinds.iter().find(|(id, _)| id == k)).map(|(_, k)| {
            if k.label.is_empty() { k.name.lines().next().unwrap_or("").to_string() } else { k.label.clone() }
        });
        let mut meta: Vec<String> = kind.into_iter().collect();
        if let Some(m) = s["minutes"].as_u64() {
            meta.push(format!("{m} Minuten"));
        }
        out.push(NotesSession { title, meta: meta.join(" · "), entries });
    }
    let scope = if args.public_only { "nur öffentliche Felder" } else { "alle Felder" }.to_string();
    let term = if practice.terminology == "P" { "Patient:in" } else { "Klient:in" };
    let mut head = vec![(term.to_string(), client.full_name()), ("Kürzel".into(), client.short())];
    if let (Some(first), Some(last)) = (sessions.first(), sessions.last()) {
        head.push((
            "Zeitraum".into(),
            format!("{} bis {}", german_date(first["date"].as_str().unwrap_or("")), german_date(last["date"].as_str().unwrap_or(""))),
        ));
    }
    head.push(("Sitzungen".into(), sessions.len().to_string()));
    head.push(("Inhalt".into(), scope.clone()));
    head.push(("Erstellt am".into(), german_date(&today())));
    let doc = NotesDoc { practice: practice.name.clone(), client: client.full_name(), scope, head, sessions: out };
    let pdf = notes_pdf(&doc).map_err(|e| internal(format!("PDF ({e})")))?;
    let name: String = client.short().chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
    let suffix = if args.public_only { "-oeffentlich" } else { "" };
    Ok((pdf, format!("Sitzungsprotokolle-{}{suffix}.pdf", if name.is_empty() { "Klient".into() } else { name })))
}

impl Core {
    pub(crate) fn client_notes_pdf(&self, args: &NotesArgs) -> Result<Value> {
        let (pdf, filename) = self.read(|ctx| build(ctx, args))?;
        Ok(json!({ "pdf": b64(&pdf), "filename": filename }))
    }

    pub(crate) fn client_notes_export(&self, args: &NotesArgs) -> Result<Value> {
        let target = crate::invoices::export_target(&self.data_dir, &args.path)?;
        let (pdf, _) = self.read(|ctx| build(ctx, args))?;
        crate::invoices::write_export(&target, &pdf).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({}))
    }
}
