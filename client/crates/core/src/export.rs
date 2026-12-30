//! Full data export as a ZIP archive (GDPR Art. 15 and 20; `docs/plan-promised-features.md` §1).
//!
//! Exports either the entire practice or a single client:
//! - `LIESMICH.txt`
//! - `klienten/<Nachname>_<Vorname>_<id>/` (`klient.docx`, `stammdaten.json`, `sitzungen.json`,
//!   `sitzungsnotizen.txt`, `rechnungen.json`, `termine.json`, `mails.json`, `dateien/`, `rechnungen/`)
//! - `tabellen/<name>.csv` (UTF-8 BOM, `;` delimiter) and `tabellen/<name>.json`
//! - `praxis/` (`praxis.json` without secrets, `logo`, `signature`; whole practice only)
//!
//! Built strictly in memory and written only to the path picked by the shell's save dialog.
//! Always asks the user to re-enter their device passphrase first.

use std::collections::BTreeSet;
use std::io::{Cursor, Write};

use serde::Deserialize;
use serde_json::{json, Map, Value};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::domain::client::{self, load_client};
use crate::domain::practice::load_practice;
use crate::domain::{
    finance, invoice, reports, roadmap, session, settings, supervision, training, APPOINTMENT, CLIENT, INVOICE, MAIL_LOG, MEET_ROOM, PRACTICE,
    REPORT, SESSION, SUPERVISION, TRAINING,
};
use crate::error::{err, internal, Result};
use crate::invoices::{export_target, write_export};
use crate::util::{german_date, now_iso, today};
use crate::Core;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ExportArgs {
    /// None / empty = entire practice; Some = single client.
    #[serde(default)]
    pub(crate) client_id: Option<String>,
    /// Re-entered device passphrase (verified against the vault).
    #[serde(default)]
    pub(crate) passphrase: String,
    /// Target path set by the Tauri shell's save dialog.
    #[serde(default)]
    pub(crate) path: String,
}

fn safe_name(text: &str, fallback: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == ' ' || c == '.' || c == '_');
    let short: String = trimmed.chars().take(80).collect();
    if short.is_empty() { fallback.to_string() } else { short }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\n' | '\r' | '\t') => {}
            c => out.push(c),
        }
    }
    out
}

/// Strips easyPrax's small HTML markup (`<b>`, `<i>`, `<u>`, `<ul>`, `<ol>`, `<li>`) to plain readable text.
fn plain_rich(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    let mut out = String::with_capacity(s.len());
    for line in s.split('\n') {
        let mut l = line.to_string();
        for tag in ["<b>", "</b>", "<i>", "</i>", "<u>", "</u>", "<ul>", "</ul>", "<ol>", "</ol>", "</li>"] {
            l = l.replace(tag, "");
        }
        l = l.replace("<li>", "• ");
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&l);
    }
    out
}

fn docx_run(text: &str, bold: bool, size: Option<u32>) -> String {
    let mut props = String::new();
    if bold {
        props.push_str("<w:b/>");
    }
    if let Some(sz) = size {
        props.push_str(&format!("<w:sz w:val=\"{sz}\"/>"));
    }
    let normalized = text.replace("\r\n", "\n");
    let body = normalized
        .split('\n')
        .map(|line| format!("<w:t xml:space=\"preserve\">{}</w:t>", xml_escape(line)))
        .collect::<Vec<_>>()
        .join("<w:br/>");
    if props.is_empty() {
        format!("<w:r>{body}</w:r>")
    } else {
        format!("<w:r><w:rPr>{props}</w:rPr>{body}</w:r>")
    }
}

enum Block {
    H1(String),
    H2(String),
    Kv(String, String),
    P(String),
}

/// Minimal OOXML `.docx` document built in memory (mirrors `app/praxis/export.py`).
fn build_docx(blocks: &[Block]) -> Result<Vec<u8>> {
    const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

    let mut paras = String::new();
    for b in blocks {
        match b {
            Block::H1(t) => paras.push_str(&format!("<w:p><w:pPr><w:spacing w:after=\"240\"/></w:pPr>{}</w:p>", docx_run(t, true, Some(36)))),
            Block::H2(t) => paras.push_str(&format!("<w:p><w:pPr><w:spacing w:before=\"360\" w:after=\"120\"/></w:pPr>{}</w:p>", docx_run(t, true, Some(26)))),
            Block::Kv(k, v) => paras.push_str(&format!("<w:p>{}{}</w:p>", docx_run(&format!("{k}: "), true, None), docx_run(v, false, None))),
            Block::P(t) => paras.push_str(&format!("<w:p>{}</w:p>", docx_run(t, false, None))),
        }
    }
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{paras}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134"/></w:sectPr></w:body></w:document>"#
    );
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let fail = |e: &dyn std::fmt::Display| internal(format!("DOCX ({e})"));
    for (name, bytes) in [("[Content_Types].xml", CONTENT_TYPES.as_bytes()), ("_rels/.rels", RELS.as_bytes()), ("word/document.xml", doc.as_bytes())] {
        zip.start_file(name, opts).map_err(|e| fail(&e))?;
        zip.write_all(bytes).map_err(|e| fail(&e))?;
    }
    Ok(zip.finish().map_err(|e| fail(&e))?.into_inner())
}

fn to_json_bytes(value: &Value) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec_pretty(value)?)
}

fn is_plain_negative_number(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('-') else { return false };
    if rest.is_empty() {
        return false;
    }
    match rest.split_once(['.', ',']) {
        Some((whole, frac)) => {
            !whole.is_empty()
                && !frac.is_empty()
                && whole.bytes().all(|b| b.is_ascii_digit())
                && frac.bytes().all(|b| b.is_ascii_digit())
        }
        None => rest.bytes().all(|b| b.is_ascii_digit()),
    }
}

fn csv_cell(v: &Value) -> String {
    let raw = match v {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            let dangerous = s.starts_with(['=', '+', '-', '@', '\t', '\r']) && !is_plain_negative_number(s);
            if dangerous { format!("'{s}") } else { s.clone() }
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    };
    if raw.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw
    }
}

/// CSV with UTF-8 BOM and semicolon delimiter (opens cleanly in German Excel / LibreOffice).
fn to_csv_bytes(rows: &[Map<String, Value>]) -> Vec<u8> {
    let mut cols: Vec<String> = Vec::new();
    for r in rows {
        for k in r.keys() {
            if !cols.iter().any(|c| c == k) {
                cols.push(k.clone());
            }
        }
    }
    let mut out = String::from("\u{FEFF}");
    out.push_str(&cols.iter().map(|c| csv_cell(&Value::String(c.clone()))).collect::<Vec<_>>().join(";"));
    out.push_str("\r\n");
    for r in rows {
        let line = cols.iter().map(|c| csv_cell(r.get(c).unwrap_or(&Value::Null))).collect::<Vec<_>>().join(";");
        out.push_str(&line);
        out.push_str("\r\n");
    }
    out.into_bytes()
}

struct Archive {
    zip: ZipWriter<Cursor<Vec<u8>>>,
    names: BTreeSet<String>,
    missing: Vec<String>,
    count: usize,
}

impl Archive {
    fn new() -> Self {
        Self { zip: ZipWriter::new(Cursor::new(Vec::new())), names: BTreeSet::new(), missing: Vec::new(), count: 0 }
    }

    fn unique_name(&mut self, desired: &str) -> String {
        if !self.names.contains(desired) {
            self.names.insert(desired.to_string());
            return desired.to_string();
        }
        let (dir_prefix, base) = match desired.rsplit_once('/') {
            Some((dir, base)) => (Some(dir), base),
            None => (None, desired),
        };
        let (stem, ext) = match base.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s, Some(e)),
            _ => (base, None),
        };
        let mut n = 2usize;
        loop {
            let file = match ext {
                Some(e) => format!("{stem}_{n}.{e}"),
                None => format!("{stem}_{n}"),
            };
            let candidate = match dir_prefix {
                Some(dir) => format!("{dir}/{file}"),
                None => file,
            };
            if !self.names.contains(&candidate) {
                self.names.insert(candidate.clone());
                return candidate;
            }
            n += 1;
        }
    }

    fn add(&mut self, name: &str, data: &[u8]) -> Result<String> {
        let actual = self.unique_name(name);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        self.zip.start_file(&actual, opts).map_err(|e| internal(format!("ZIP ({e})")))?;
        self.zip.write_all(data).map_err(|e| internal(format!("ZIP ({e})")))?;
        self.count += 1;
        Ok(actual)
    }

    fn finish(self) -> Result<(Vec<u8>, usize, Vec<String>)> {
        let bytes = self.zip.finish().map_err(|e| internal(format!("ZIP ({e})")))?.into_inner();
        Ok((bytes, self.count, self.missing))
    }
}

fn str_field(map: &Map<String, Value>, key: &str) -> String {
    map.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn val_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => if *b { "ja" } else { "nein" }.into(),
        _ => String::new(),
    }
}

fn client_docx(
    practice_name: &str,
    client: &Map<String, Value>,
    client_fields: &[Map<String, Value>],
    sessions: &[Map<String, Value>],
    invoices: &[Map<String, Value>],
    appointments: &[Map<String, Value>],
) -> Result<Vec<u8>> {
    let full = str_field(client, "full_name");
    let dash = |s: String| if s.trim().is_empty() { "–".to_string() } else { s };
    let date_f = |k: &str| {
        let s = str_field(client, k);
        if s.is_empty() { "–".into() } else { german_date(&s) }
    };
    let address = [str_field(client, "street"), format!("{} {}", str_field(client, "zip_code"), str_field(client, "city")).trim().to_string()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");

    let mut b = vec![
        Block::H1(if full.is_empty() { str_field(client, "last_name") } else { full }),
        Block::P(format!("Datenauszug (Klient:in), erstellt am {} · {practice_name}", german_date(&today()))),
        Block::H2("Stammdaten".into()),
        Block::Kv("Anrede".into(), dash(str_field(client, "salutation_text"))),
        Block::Kv("E-Mail".into(), dash(str_field(client, "email"))),
        Block::Kv("Telefon".into(), dash(str_field(client, "phone"))),
        Block::Kv("Adresse".into(), dash(address)),
        Block::Kv("Geburtsdatum".into(), date_f("birth_date")),
        Block::Kv("Beruf".into(), dash(str_field(client, "occupation"))),
        Block::Kv("SVNR".into(), dash(str_field(client, "svnr_full"))),
        Block::Kv("Krankenkasse".into(), dash(str_field(client, "insurer"))),
        Block::Kv("Diagnose (ICD-10)".into(), dash(str_field(client, "diagnosis"))),
        Block::Kv("Honorar".into(), format!("€ {}", str_field(client, "unit_fee").replace('.', ","))),
        Block::Kv("Beginn".into(), date_f("start")),
        Block::Kv("Abgeschlossen".into(), if client.get("closed").and_then(Value::as_bool) == Some(true) { "ja".into() } else { "nein".into() }),
    ];
    let comment = str_field(client, "comment");
    if !comment.is_empty() {
        b.push(Block::Kv("Kommentar".into(), comment));
    }
    if let Some(cf) = client.get("custom_fields").and_then(Value::as_object) {
        let mut seen = BTreeSet::new();
        for f in client_fields {
            let fid = str_field(f, "id");
            if let Some(val) = cf.get(&fid).and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                b.push(Block::Kv(str_field(f, "label"), val.to_string()));
                seen.insert(fid);
            }
        }
        for (fid, v) in cf {
            if !seen.contains(fid) {
                if let Some(val) = v.as_str().filter(|s| !s.trim().is_empty()) {
                    b.push(Block::Kv(fid.clone(), val.to_string()));
                }
            }
        }
    }

    b.push(Block::H2(format!("Sitzungen ({})", sessions.len())));
    for s in sessions {
        let mut head = vec![german_date(&str_field(s, "date"))];
        if let Some(m) = s.get("minutes").and_then(Value::as_u64) {
            head.push(format!("{m} Minuten"));
        }
        b.push(Block::P(String::new()));
        b.push(Block::Kv("Sitzung".into(), head.join(" · ")));
        if let Some(texts) = s.get("texts").and_then(Value::as_array) {
            for t in texts {
                let text = plain_rich(t.get("text").and_then(Value::as_str).unwrap_or("")).trim().to_string();
                if !text.is_empty() {
                    b.push(Block::Kv(t.get("label").and_then(Value::as_str).unwrap_or("Notiz").into(), text));
                }
            }
        }
    }

    if !appointments.is_empty() {
        b.push(Block::H2(format!("Termine ({})", appointments.len())));
        for a in appointments {
            let line = format!(
                "{} {} ({} Min.) · {}",
                german_date(&str_field(a, "date")),
                str_field(a, "start_time"),
                val_str(a.get("minutes")),
                str_field(a, "status")
            );
            b.push(Block::P(line));
        }
    }

    b.push(Block::H2(format!("Rechnungen ({})", invoices.len())));
    for i in invoices {
        let nr = i.get("number").and_then(Value::as_u64).map(|n| n.to_string()).unwrap_or_else(|| "Entwurf".into());
        let amount = str_field(i, "amount").replace('.', ",");
        let status = str_field(i, "status");
        b.push(Block::P(format!("{nr} · {} · € {amount} · {status}", german_date(&str_field(i, "date")))));
    }
    build_docx(&b)
}

fn notes_txt(sessions: &[Map<String, Value>]) -> String {
    let mut out = String::new();
    for s in sessions {
        out.push_str(&format!("=== {} ===\n", german_date(&str_field(s, "date"))));
        if let Some(texts) = s.get("texts").and_then(Value::as_array) {
            for t in texts {
                let text = plain_rich(t.get("text").and_then(Value::as_str).unwrap_or("")).trim().to_string();
                if !text.is_empty() {
                    out.push_str(&format!("{}:\n{text}\n\n", t.get("label").and_then(Value::as_str).unwrap_or("Notiz")));
                }
            }
        }
    }
    out
}

fn sanitize_practice(mut map: Map<String, Value>) -> Map<String, Value> {
    map.remove("smtp_password");
    map.remove("meet_key_secret");
    map
}

fn sanitize_client(mut map: Map<String, Value>) -> Map<String, Value> {
    map.remove("invoice_password");
    map
}

impl Core {
    /// Checks `passphrase` against the open vault (used before exporting plaintext health data).
    pub(crate) fn verify_passphrase(&self, passphrase: &str) -> Result<()> {
        let file = {
            let state = self.state();
            state.ready()?;
            state.vault.clone().ok_or_else(crate::error::locked)?
        };
        file.open(&file.derive(passphrase)?).map_err(|e| {
            if e.code == "wrong_passphrase" {
                err("wrong_passphrase", "Das Passwort stimmt nicht.")
            } else {
                e
            }
        })?;
        Ok(())
    }

    /// Reads a blob by id (fetching from sync server if needed); returns `None` when unreachable.
    fn try_blob(&self, id: &str) -> Option<(Vec<u8>, String)> {
        self.blob_bytes(id)
            .ok()
            .map(|(bytes, reference)| (bytes, reference.get("name").and_then(Value::as_str).unwrap_or("datei").to_string()))
    }

    /// Exports the whole practice (or a single client) as a GDPR ZIP file.
    pub(crate) fn export_data(&self, args: &ExportArgs) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let target = export_target(&self.data_dir, &args.path)?;
        self.verify_passphrase(&args.passphrase)?;

        let client_filter = args.client_id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        if let Some(cid) = &client_filter {
            self.read(|ctx| load_client(ctx, cid).map(|_| ()))?;
        }

        // Snapshot all domain data in one read transaction, then fetch blobs outside the lock.
        let snapshot = self.read(|ctx| {
            let practice = load_practice(ctx)?;
            let practice_map = match crate::domain::practice::get(ctx)? {
                Value::Object(m) => sanitize_practice(m),
                _ => Map::new(),
            };
            let clients: Vec<Map<String, Value>> = match &client_filter {
                Some(cid) => vec![client::get(ctx, cid)?],
                None => client::list(ctx, "")?,
            }
            .into_iter()
            .map(sanitize_client)
            .collect();
            let sessions = session::list(ctx, client_filter.as_deref())?;
            let invoices = invoice::list(ctx, client_filter.as_deref(), "")?;
            let appointments = crate::domain::appointment::list(ctx, client_filter.as_deref())?;
            let mail_log: Vec<Map<String, Value>> = match &client_filter {
                Some(cid) => settings::list_mail_log(ctx)?.into_iter().filter(|m| m.get("client_id").and_then(Value::as_str) == Some(cid.as_str())).collect(),
                None => settings::list_mail_log(ctx)?,
            };
            let supervisions = if client_filter.is_none() { supervision::list(ctx)? } else { Vec::new() };
            let trainings = if client_filter.is_none() { training::list(ctx)? } else { Vec::new() };
            let meet_rooms = if client_filter.is_none() { crate::video::list_rooms(ctx)? } else { Vec::new() };
            let session_fields = if client_filter.is_none() { settings::list_fields(ctx)? } else { Vec::new() };
            let session_kinds = if client_filter.is_none() { settings::list_kinds(ctx)? } else { Vec::new() };
            let session_durations = if client_filter.is_none() { settings::list_durations(ctx)? } else { Vec::new() };
            let mail_templates = if client_filter.is_none() { settings::list_templates(ctx)? } else { Vec::new() };
            let bookings = if client_filter.is_none() { finance::list_bookings(ctx)? } else { Vec::new() };
            let trips = if client_filter.is_none() { finance::list_trips(ctx)? } else { Vec::new() };
            let client_reports = reports::list_reports(ctx, client_filter.as_deref())?;
            let status_findings = reports::list_status_findings(ctx, client_filter.as_deref())?;
            let test_results = reports::list_test_results(ctx, client_filter.as_deref())?;
            let insurance_applications = reports::list_applications(ctx, client_filter.as_deref())?;
            let approved_quotas = reports::list_quotas(ctx, client_filter.as_deref())?;
            let client_events = roadmap::list_events(ctx, client_filter.as_deref())?;
            let client_fields = roadmap::list_client_fields(ctx)?;
            let waitlist = if client_filter.is_none() { roadmap::list_waitlist(ctx)? } else { Vec::new() };
            let client_groups = if client_filter.is_none() { roadmap::list_groups(ctx)? } else { Vec::new() };
            let report_templates = if client_filter.is_none() { reports::list_templates(ctx)? } else { Vec::new() };
            let status_categories = if client_filter.is_none() { reports::list_status_categories(ctx)? } else { Vec::new() };
            let test_catalogue = if client_filter.is_none() { reports::list_test_catalogue(ctx)? } else { Vec::new() };
            let insurer_forms = if client_filter.is_none() { reports::list_insurer_forms(ctx)? } else { Vec::new() };
            let mut report_pdfs: Vec<(String, String, String)> = Vec::new();
            for rep in &client_reports {
                let rid = str_field(rep, "id");
                if let Some(raw) = ctx.store.get(REPORT, &rid)? {
                    if let Some(pid) = raw.get("pdf").and_then(|p| p.get("id")).and_then(Value::as_str) {
                        let label = str_field(rep, "label");
                        let rdate = str_field(rep, "date");
                        report_pdfs.push((rid, format!("{rdate}_{label}"), pid.to_string()));
                    }
                }
            }
            // Stored invoice PDF blob ids per invoice id
            let mut inv_pdfs: Vec<(String, String, Vec<String>)> = Vec::new();
            for inv in &invoices {
                let iid = str_field(inv, "id");
                let nr = inv.get("number").and_then(Value::as_u64).map(|n| n.to_string()).unwrap_or_else(|| iid.chars().take(8).collect());
                let mut pdf_ids = Vec::new();
                if let Some(versions) = inv.get("versions").and_then(Value::as_array) {
                    for v in versions {
                        if let Some(pid) = v.get("id").and_then(Value::as_str) {
                            pdf_ids.push(pid.to_string());
                        }
                    }
                }
                if pdf_ids.is_empty() {
                    if let Some(raw) = ctx.store.get(INVOICE, &iid)? {
                        if let Some(pid) = raw.get("pdf").and_then(|p| p.get("id")).and_then(Value::as_str) {
                            pdf_ids.push(pid.to_string());
                        }
                    }
                }
                inv_pdfs.push((iid, nr, pdf_ids));
            }
            let logo_id = practice.logo.get("id").and_then(Value::as_str).map(str::to_string);
            let sig_id = practice.signature.get("id").and_then(Value::as_str).map(str::to_string);
            let letterhead_id = practice.letterhead_file.get("id").and_then(Value::as_str).map(str::to_string);
            Ok((
                practice.name,
                practice_map,
                clients,
                sessions,
                invoices,
                appointments,
                mail_log,
                supervisions,
                trainings,
                meet_rooms,
                session_fields,
                session_kinds,
                session_durations,
                mail_templates,
                bookings,
                trips,
                inv_pdfs,
                logo_id,
                sig_id,
                letterhead_id,
                (
                    client_reports,
                    status_findings,
                    test_results,
                    insurance_applications,
                    approved_quotas,
                    client_events,
                    client_fields,
                    waitlist,
                    client_groups,
                    report_templates,
                    status_categories,
                    test_catalogue,
                    insurer_forms,
                    report_pdfs,
                ),
            ))
        })?;

        let (
            practice_name,
            practice_map,
            clients,
            sessions,
            invoices,
            appointments,
            mail_log,
            supervisions,
            trainings,
            meet_rooms,
            session_fields,
            session_kinds,
            session_durations,
            mail_templates,
            bookings,
            trips,
            inv_pdfs,
            logo_id,
            sig_id,
            letterhead_id,
            (
                client_reports,
                status_findings,
                test_results,
                insurance_applications,
                approved_quotas,
                client_events,
                client_fields,
                waitlist,
                client_groups,
                report_templates,
                status_categories,
                test_catalogue,
                insurer_forms,
                report_pdfs,
            ),
        ) = snapshot;

        let mut archive = Archive::new();
        let pdf_map: std::collections::BTreeMap<String, (String, Vec<String>)> =
            inv_pdfs.into_iter().map(|(id, nr, pdfs)| (id, (nr, pdfs))).collect();
        let report_pdf_map: std::collections::BTreeMap<String, (String, String)> =
            report_pdfs.into_iter().map(|(id, label, bid)| (id, (label, bid))).collect();

        for c in &clients {
            let cid = str_field(c, "id");
            let short_id = safe_name(&cid.chars().take(8).collect::<String>(), "id");
            let folder = format!(
                "klienten/{}_{}",
                safe_name(&format!("{}_{}", str_field(c, "last_name"), str_field(c, "first_name")), "klient"),
                short_id
            );
            let mut cs: Vec<Map<String, Value>> = sessions.iter().filter(|s| str_field(s, "client_id") == cid).cloned().collect();
            cs.reverse(); // oldest first
            let ci: Vec<Map<String, Value>> = invoices.iter().filter(|i| str_field(i, "client_id") == cid).cloned().collect();
            let ca: Vec<Map<String, Value>> = appointments.iter().filter(|a| str_field(a, "client_id") == cid).cloned().collect();
            let cm: Vec<Map<String, Value>> = mail_log.iter().filter(|m| str_field(m, "client_id") == cid).cloned().collect();
            let crep: Vec<Map<String, Value>> = client_reports.iter().filter(|r| str_field(r, "client_id") == cid).cloned().collect();
            let csf: Vec<Map<String, Value>> = status_findings.iter().filter(|s| str_field(s, "client_id") == cid).cloned().collect();
            let ctr: Vec<Map<String, Value>> = test_results.iter().filter(|t| str_field(t, "client_id") == cid).cloned().collect();
            let capp: Vec<Map<String, Value>> = insurance_applications.iter().filter(|a| str_field(a, "client_id") == cid).cloned().collect();
            let cquo: Vec<Map<String, Value>> = approved_quotas.iter().filter(|q| str_field(q, "client_id") == cid).cloned().collect();
            let cev: Vec<Map<String, Value>> = client_events.iter().filter(|e| str_field(e, "client_id") == cid).cloned().collect();

            archive.add(&format!("{folder}/klient.docx"), &client_docx(&practice_name, c, &client_fields, &cs, &ci, &ca)?)?;
            archive.add(&format!("{folder}/stammdaten.json"), &to_json_bytes(&Value::Object(c.clone()))?)?;
            archive.add(&format!("{folder}/sitzungen.json"), &to_json_bytes(&Value::Array(cs.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/sitzungsnotizen.txt"), notes_txt(&cs).as_bytes())?;
            archive.add(&format!("{folder}/rechnungen.json"), &to_json_bytes(&Value::Array(ci.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/termine.json"), &to_json_bytes(&Value::Array(ca.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/mails.json"), &to_json_bytes(&Value::Array(cm.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/berichte.json"), &to_json_bytes(&Value::Array(crep.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/status_psychicus.json"), &to_json_bytes(&Value::Array(csf.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/testergebnisse.json"), &to_json_bytes(&Value::Array(ctr.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/kassenantraege.json"), &to_json_bytes(&Value::Array(capp.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/kontingente.json"), &to_json_bytes(&Value::Array(cquo.iter().cloned().map(Value::Object).collect()))?)?;
            archive.add(&format!("{folder}/ereignisse.json"), &to_json_bytes(&Value::Array(cev.iter().cloned().map(Value::Object).collect()))?)?;

            // Finalized report PDFs
            for rep in &crep {
                let rid = str_field(rep, "id");
                if let Some((label, bid)) = report_pdf_map.get(&rid) {
                    let fname = format!("{}.pdf", safe_name(label, "bericht"));
                    match self.try_blob(bid) {
                        Some((bytes, _)) => {
                            archive.add(&format!("{folder}/berichte/{fname}"), &bytes)?;
                        }
                        None => archive.missing.push(format!("{folder}/berichte/{fname}")),
                    }
                }
            }

            // Client attachments (including any legacy medical_files without duplicates)
            let mut seen_blobs = std::collections::BTreeSet::new();
            for field in ["files", "medical_files"] {
                if let Some(arr) = c.get(field).and_then(Value::as_array) {
                    for f in arr {
                        if let Some(bid) = f.get("id").and_then(Value::as_str) {
                            if !seen_blobs.insert(bid.to_string()) {
                                continue;
                            }
                            let fname = safe_name(f.get("name").and_then(Value::as_str).unwrap_or("datei"), "datei");
                            match self.try_blob(bid) {
                                Some((bytes, _)) => {
                                    archive.add(&format!("{folder}/dateien/{fname}"), &bytes)?;
                                }
                                None => archive.missing.push(format!("{folder}/dateien/{fname}")),
                            }
                        }
                    }
                }
            }
            // Session attachments
            for s in &cs {
                if let Some(arr) = s.get("files").and_then(Value::as_array) {
                    let sdate = safe_name(&str_field(s, "date"), "datum");
                    for f in arr {
                        if let Some(bid) = f.get("id").and_then(Value::as_str) {
                            let fname = safe_name(f.get("name").and_then(Value::as_str).unwrap_or("datei"), "datei");
                            match self.try_blob(bid) {
                                Some((bytes, _)) => {
                                    archive.add(&format!("{folder}/dateien/{sdate}_{fname}"), &bytes)?;
                                }
                                None => archive.missing.push(format!("{folder}/dateien/{sdate}_{fname}")),
                            }
                        }
                    }
                }
            }
            // Invoice PDFs (including earlier revisions)
            for inv in &ci {
                let iid = str_field(inv, "id");
                if let Some((nr, pdfs)) = pdf_map.get(&iid) {
                    let safe_nr = safe_name(nr, "rechnung");
                    for (idx, bid) in pdfs.iter().enumerate() {
                        let fname = if idx == 0 { format!("{safe_nr}.pdf") } else { format!("{safe_nr}_fassung_{}.pdf", idx + 1) };
                        match self.try_blob(bid) {
                            Some((bytes, _)) => {
                                archive.add(&format!("{folder}/rechnungen/{fname}"), &bytes)?;
                            }
                            None => archive.missing.push(format!("{folder}/rechnungen/{fname}")),
                        }
                    }
                }
            }
        }

        // Practice files (whole practice only)
        if client_filter.is_none() {
            archive.add("praxis/praxis.json", &to_json_bytes(&Value::Object(practice_map.clone()))?)?;
            for (label, bid) in [("logo", logo_id), ("unterschrift", sig_id), ("briefpapier", letterhead_id)] {
                if let Some(bid) = bid {
                    match self.try_blob(&bid) {
                        Some((bytes, orig)) => {
                            let ext = orig.rsplit_once('.').map(|(_, e)| safe_name(e, "bin")).unwrap_or_else(|| "png".into());
                            archive.add(&format!("praxis/{label}.{ext}"), &bytes)?;
                        }
                        None => archive.missing.push(format!("praxis/{label}")),
                    }
                }
            }
            // Training attachments
            for tr in &trainings {
                if let Some(arr) = tr.get("files").and_then(Value::as_array) {
                    let tdate = safe_name(&str_field(tr, "date"), "datum");
                    for f in arr {
                        if let Some(bid) = f.get("id").and_then(Value::as_str) {
                            let fname = safe_name(f.get("name").and_then(Value::as_str).unwrap_or("datei"), "datei");
                            match self.try_blob(bid) {
                                Some((bytes, _)) => {
                                    archive.add(&format!("ausbildungen/{tdate}_{fname}"), &bytes)?;
                                }
                                None => archive.missing.push(format!("ausbildungen/{tdate}_{fname}")),
                            }
                        }
                    }
                }
            }
        }

        // Tables (CSV + JSON)
        let mut tables: Vec<(&str, &[Map<String, Value>])> = vec![
            ("klienten", &clients),
            ("sitzungen", &sessions),
            ("rechnungen", &invoices),
            ("termine", &appointments),
            ("mail_protokoll", &mail_log),
            ("berichte", &client_reports),
            ("status_psychicus", &status_findings),
            ("testergebnisse", &test_results),
            ("kassenantraege", &insurance_applications),
            ("kontingente", &approved_quotas),
            ("ereignisse", &client_events),
        ];
        let practice_rows = vec![practice_map];
        if client_filter.is_none() {
            tables.extend([
                ("praxis", practice_rows.as_slice()),
                ("supervisionen", supervisions.as_slice()),
                ("ausbildungen", trainings.as_slice()),
                ("videolinks", meet_rooms.as_slice()),
                ("sitzungsfelder", session_fields.as_slice()),
                ("dienstleistungen", session_kinds.as_slice()),
                ("sitzungsdauer", session_durations.as_slice()),
                ("mailvorlagen", mail_templates.as_slice()),
                ("buchungen", bookings.as_slice()),
                ("fahrtenbuch", trips.as_slice()),
                ("warteliste", waitlist.as_slice()),
                ("gruppen", client_groups.as_slice()),
                ("klientenfelder", client_fields.as_slice()),
                ("berichtsvorlagen", report_templates.as_slice()),
                ("statuskategorien", status_categories.as_slice()),
                ("testkatalog", test_catalogue.as_slice()),
                ("formulare", insurer_forms.as_slice()),
            ]);
        }
        for (name, rows) in tables {
            archive.add(&format!("tabellen/{name}.csv"), &to_csv_bytes(rows))?;
            archive.add(&format!("tabellen/{name}.json"), &to_json_bytes(&Value::Array(rows.iter().cloned().map(Value::Object).collect()))?)?;
        }

        let scope = match (&client_filter, clients.first()) {
            (Some(_), Some(c)) => format!("nur {}", str_field(c, "full_name")),
            _ => "gesamte Praxis".into(),
        };
        let missing_note = if archive.missing.is_empty() {
            String::new()
        } else {
            format!("- Nicht verfügbar und daher nicht enthalten: {}\n", archive.missing.join(", "))
        };
        let readme = format!(
            "easyPrax – Datenexport (DSGVO Art. 15 / 20)\n===========================================\n\n\
             Praxis:    {practice_name}\n\
             Umfang:    {scope}\n\
             Erstellt:  {}\n\n\
             Inhalt\n------\n\
             klienten/   Ein Ordner je Person: klient.docx (lesbare Übersicht), stammdaten.json, sitzungen.json,\n\
                         sitzungsnotizen.txt, rechnungen.json, termine.json, mails.json, dateien/, rechnungen/.\n\
             tabellen/   Jede Tabelle als CSV (UTF-8 mit BOM, Strichpunkt) und JSON (maschinenlesbar).\n\
             praxis/     Praxiseinstellungen (ohne Passwörter/Schlüssel), Logo, Unterschrift (nur Gesamtexport).\n\n\
             Hinweise\n--------\n\
             - Dieser Export enthält unverschlüsselte Gesundheitsdaten. Bitte nur verschlüsselt aufbewahren.\n\
             {missing_note}",
            now_iso()
        );
        archive.add("LIESMICH.txt", readme.as_bytes())?;

        let (bytes, files, missing) = archive.finish()?;
        write_export(&target, &bytes).map_err(|e| err("invalid", format!("Der Export lässt sich dort nicht speichern ({e}).")))?;
        // Suppress unused constant warnings while documenting all covered types.
        let _ = (PRACTICE, CLIENT, SESSION, INVOICE, APPOINTMENT, MAIL_LOG, SUPERVISION, TRAINING, MEET_ROOM);
        Ok(json!({ "files": files, "missing": missing }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_cell_neutralizes_formulas_but_keeps_numbers() {
        assert_eq!(csv_cell(&json!("=CMD|' /C calc'!A0")), "'=CMD|' /C calc'!A0");
        assert_eq!(csv_cell(&json!("+1+1")), "'+1+1");
        assert_eq!(csv_cell(&json!("-1+1")), "'-1+1");
        assert_eq!(csv_cell(&json!("@SUM(A1:A2)")), "'@SUM(A1:A2)");
        assert_eq!(csv_cell(&json!("\t=1")), "'\t=1");
        assert_eq!(csv_cell(&json!("\r=1")), "\"'\r=1\"");
        // Plain numbers stay untouched.
        assert_eq!(csv_cell(&json!(-42)), "-42");
        assert_eq!(csv_cell(&json!("-90.00")), "-90.00");
        assert_eq!(csv_cell(&json!("-12,50")), "-12,50");
        assert_eq!(csv_cell(&json!("Nina")), "Nina");
    }

    #[test]
    fn unique_name_handles_dots_in_directories() {
        let mut archive = Archive::new();
        assert_eq!(archive.unique_name("klienten/Dr.Muster_1234/dateien/README"), "klienten/Dr.Muster_1234/dateien/README");
        assert_eq!(archive.unique_name("klienten/Dr.Muster_1234/dateien/README"), "klienten/Dr.Muster_1234/dateien/README_2");
        assert_eq!(archive.unique_name("klienten/Dr.Muster_1234/dateien/a.pdf"), "klienten/Dr.Muster_1234/dateien/a.pdf");
        assert_eq!(archive.unique_name("klienten/Dr.Muster_1234/dateien/a.pdf"), "klienten/Dr.Muster_1234/dateien/a_2.pdf");
    }
}
