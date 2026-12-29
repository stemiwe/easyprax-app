//! Records and the merge rules (design section 6).
//!
//! Every write, local or remote, is a proto [`Change`] that goes through [`Store::apply`]; a local write
//! additionally lands in the outbox in the same transaction. The state of a record is a function of the *set*
//! of changes applied to it, never of their order:
//!
//! - **Per field, the last writer wins** by hlc. A delete is a tombstone with its own hlc; nothing revives a
//!   deleted record, so its fields (and the keys of its files) are erased at once and later ones are not kept.
//! - **Invoices** keep all their changes (`history`) and are recomputed from them: the change with the lowest
//!   hlc that sets `finalized_at` finalises the invoice. Changes with a later hlc count only for the fields in
//!   [`FINAL_OPEN_FIELDS`]; a delete never removes an invoice that was finalised by any change. Exception
//!   (schema 2, Stefan 2026-12-07): an invoice finalised without a stored PDF (= taken over by an import) takes
//!   every field except the PDF from later changes marked `reimport` (a later import overwriting it).
//! - **Revisions** (schema 3, Stefan 2026-12-17): a final invoice made in the app may be edited until it is sent. A
//!   change marked `revision` is a complete snapshot of the invoice with its own PDF, so fields and PDF always fit
//!   together. Without a sending, the revision with the highest hlc counts. Once any change says the invoice was
//!   sent, the version that went out counts (the earliest sending decides, its `sent_pdf` names the version; none =
//!   an app before 0.3, which only knows the original), whatever the hlc of an edit made meanwhile elsewhere. Every
//!   version's PDF stays listed in `versions`, also one that lost.
//! - **Destroyed clients** ("Daten vernichten", schema 3): a client's delete marked `destroyed` erases the sessions
//!   and mail-log entries with that `client_id`, also ones that arrive later. An invoice with a change marked
//!   `anonymized` (or of a destroyed client) keeps only [`redact`]ed changes, whenever they arrive. Redacting drops
//!   nothing the fold decides by, so the state stays a function of the set of changes.
//! - A change from a newer record schema is parked in `unapplied` until the app is updated.

use std::collections::BTreeMap;
use std::str::FromStr;

use easyprax_proto::{Change, DeviceId, Hlc, Op, RecordId, SCHEMA_VERSION};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::db::{meta_get, meta_set};
use crate::error::{internal, Result};
use crate::util::now_ms;

pub(crate) const INVOICE: &str = "invoice";
pub(crate) const REPORT: &str = "report";

/// What may still change on a final invoice: payment and mail status. Everything else, the stored PDF
/// included, is fixed by the finalising change.
pub(crate) const FINAL_OPEN_FIELDS: [&str; 4] = ["paid_on", "last_paid_on", "sent_at", "sent_to"];

/// Set once, by the finalising change; a revision never touches them. (`revision` is only the mark.)
pub(crate) const REVISION_FIXED: [&str; 7] = ["number", "finalized_at", "client_id", "created_at", "sent_pdf", "revision", "versions"];

/// What stays of an anonymised invoice: the accounting data, and what the fold decides by.
const ANONYMOUS_FIELDS: [&str; 20] = [
    "number", "date", "kind", "units", "amount", "payment_method", "due_on", "paid_on", "last_paid_on", "finalized_at", "sent_at", "sent_pdf",
    "created_at", "service", "edited_at", "reimport", "revision", "vat_rate", "cancels_id", "cancel_reason",
];

const CLIENT: &str = "client";
/// Record types that go with their client (`client_id`; it never changes in them).
const OWNED: [&str; 10] = [
    "session",
    "mail_log",
    "appointment",
    "reminder",
    "report",
    "status_finding",
    "test_result",
    "insurance_application",
    "approved_quota",
    "client_event",
];

/// Schema of ordinary changes (what every app version since 0.1.0 understands).
const PLAIN_SCHEMA: u32 = 1;
/// Schema of a change that overwrites an imported invoice (`reimport`).
pub(crate) const REIMPORT_SCHEMA: u32 = 2;
/// Schema of a revision of a final invoice, of its anonymisation and of the destruction of a client.
pub(crate) const REVISION_SCHEMA: u32 = 3;

/// `meta` key: "1" = something was erased and [`crate::wipe::clean_up`] has not run since.
pub(crate) const ERASED: &str = "erased";

pub(crate) type Fields = Map<String, Value>;

/// How far a timestamp may be ahead of this device's system clock. Rule: a remote change further ahead is
/// neither applied nor observed (the sync stops and names the device), so a wrong clock elsewhere can never
/// drag this device's logical clock along. The logical clock can then only be this far ahead of the system
/// clock if the system clock itself jumped back; in that case local writes are refused until it is right.
pub(crate) const MAX_CLOCK_DRIFT_MS: u64 = 24 * 3600 * 1000;

/// Whether a remote timestamp is acceptable at system time `now_ms`.
pub(crate) fn clock_plausible(remote: &Hlc, now_ms: u64) -> bool {
    remote.wall_ms <= now_ms.saturating_add(MAX_CLOCK_DRIFT_MS)
}

pub(crate) struct Store<'a> {
    pub(crate) conn: &'a Connection,
    pub(crate) device_id: DeviceId,
}

fn parse_hlc(text: &str) -> Result<Hlc> {
    Hlc::from_str(text).map_err(|_| internal("hlc"))
}

fn record_id(id: &str) -> Result<RecordId> {
    RecordId::from_str(id).map_err(|_| internal("record id"))
}

fn marked(change: &Change, mark: &str) -> bool {
    change.fields.get(mark) == Some(&Value::Bool(true))
}

fn has_value(change: &Change, name: &str) -> bool {
    change.op == Op::Upsert && change.fields.get(name).is_some_and(|v| !v.is_null())
}

fn pdf_id(fields: &BTreeMap<String, Value>) -> Option<&str> {
    fields.get("pdf").and_then(|p| p.get("id")).and_then(Value::as_str)
}

/// A change of an invoice without anything that can identify the person. Keeps every mark and the bare id of the
/// PDF (no key, so the file cannot be read), because the fold decides by them.
fn redact(change: &Change) -> Change {
    let mut out = change.clone();
    if change.op == Op::Delete {
        out.fields.clear();
        return out;
    }
    out.fields.retain(|name, _| ANONYMOUS_FIELDS.contains(&name.as_str()));
    if let Some(pdf) = change.fields.get("pdf") {
        out.fields.insert("pdf".into(), pdf.get("id").map_or(Value::Null, |id| serde_json::json!({ "id": id })));
    }
    out.fields.insert("anonymized".into(), Value::Bool(true));
    out
}

/// The state of an invoice from all its changes (any order in, same state out).
fn fold_invoice(changes: &mut [Change]) -> (Fields, BTreeMap<String, String>, Option<Hlc>) {
    changes.sort_by_key(|c| c.hlc);
    let finalising = changes.iter().find(|c| has_value(c, "finalized_at") && !marked(c, "revision"));
    let final_hlc = finalising.map(|c| c.hlc);
    // Imported: no PDF in the finalising change nor before it (an app-finalised invoice stores its PDF in that change).
    let imported = finalising.is_some_and(|f| {
        changes.iter().filter(|c| c.hlc <= f.hlc).all(|c| c.fields.get("pdf").is_none_or(Value::is_null))
    });
    let anonymized = changes.iter().any(|c| marked(c, "anonymized"));
    let mut fields = Fields::new();
    let mut hlcs = BTreeMap::new();
    let mut deleted = None;
    for change in changes.iter().filter(|c| !marked(c, "revision")) {
        let after_final = final_hlc.is_some_and(|f| change.hlc > f);
        let reimport = imported && change.schema >= REIMPORT_SCHEMA && marked(change, "reimport");
        match change.op {
            Op::Upsert => {
                for (name, value) in &change.fields {
                    if after_final && !FINAL_OPEN_FIELDS.contains(&name.as_str()) && !(reimport && name != "pdf") {
                        continue;
                    }
                    fields.insert(name.clone(), value.clone());
                    hlcs.insert(name.clone(), change.hlc.to_string());
                }
            }
            // A final invoice is never deleted, whichever came first.
            Op::Delete if final_hlc.is_none() => deleted = Some(change.hlc),
            Op::Delete => {}
        }
    }
    for computed in ["versions", "edited_at", "sent_pdf"] {
        fields.remove(computed);
    }
    if let (Some(original), false) = (final_hlc, imported) {
        fold_revisions(changes, original, &mut fields, &mut hlcs);
    }
    if anonymized {
        fields.remove("pdf");
        fields.remove("versions");
        fields.insert("anonymized".into(), Value::Bool(true));
        // A draft of a destroyed client is gone; if its finalisation turns up after all, the (anonymous) invoice stays.
        if final_hlc.is_none() {
            deleted = deleted.or_else(|| changes.last().map(|c| c.hlc));
        }
    }
    (fields, hlcs, deleted)
}

/// The state of a report from all its changes (any order in, same state out).
/// Once any change sets `finalized_at`, later edits and non-destroy deletes are ignored.
fn fold_report(changes: &mut [Change]) -> (Fields, BTreeMap<String, String>, Option<Hlc>) {
    changes.sort_by_key(|c| c.hlc);
    let final_hlc = changes.iter().find(|c| has_value(c, "finalized_at")).map(|c| c.hlc);
    let mut fields = Fields::new();
    let mut hlcs = BTreeMap::new();
    let mut deleted = None;
    for change in changes.iter() {
        let after_final = final_hlc.is_some_and(|f| change.hlc > f);
        match change.op {
            Op::Upsert => {
                if after_final {
                    continue;
                }
                for (name, value) in &change.fields {
                    fields.insert(name.clone(), value.clone());
                    hlcs.insert(name.clone(), change.hlc.to_string());
                }
            }
            Op::Delete if final_hlc.is_none() => deleted = Some(change.hlc),
            Op::Delete => {}
        }
    }
    (fields, hlcs, deleted)
}

/// Lays the version of a final invoice that counts over `fields` (which hold the original) and lists all versions.
/// `changes` are sorted; see the module docs for the rule.
fn fold_revisions(changes: &[Change], original: Hlc, fields: &mut Fields, hlcs: &mut BTreeMap<String, String>) {
    let revisions: Vec<&Change> = changes
        .iter()
        .filter(|c| c.op == Op::Upsert && c.hlc > original && c.schema >= REVISION_SCHEMA && marked(c, "revision") && pdf_id(&c.fields).is_some())
        .collect();
    if revisions.is_empty() {
        return;
    }
    let sendings: Vec<&Change> = changes.iter().filter(|c| has_value(c, "sent_at")).collect();
    let sent_pdf = |c: &Change| c.fields.get("sent_pdf").and_then(Value::as_str).map(str::to_string);
    // None = the original.
    let current: Option<&Change> = match sendings.first() {
        None => revisions.last().copied(),
        Some(first) => match sent_pdf(first) {
            None => None,
            Some(id) => revisions.iter().find(|r| pdf_id(&r.fields) == Some(id.as_str())).copied(),
        },
    };
    let original_pdf = fields.get("pdf").cloned().unwrap_or(Value::Null);
    let original_id = original_pdf.get("id").and_then(Value::as_str).map(str::to_string);
    let sent: Vec<Option<String>> = sendings.iter().map(|c| sent_pdf(c).or_else(|| original_id.clone())).collect();
    let version = |at: Option<&Value>, pdf: &Value, hlc: Hlc| {
        let id = pdf.get("id").and_then(Value::as_str).map(str::to_string);
        serde_json::json!({
            "at": at, "pdf": pdf,
            "current": current.map_or(original, |c| c.hlc) == hlc,
            // Made after the version that counts: it lost against a sending.
            "late": hlc > current.map_or(original, |c| c.hlc),
            "sent": id.is_some() && sent.contains(&id),
        })
    };
    let mut versions = vec![version(fields.get("finalized_at"), &original_pdf, original)];
    versions.extend(revisions.iter().map(|r| version(r.fields.get("edited_at"), &r.fields["pdf"], r.hlc)));
    if let Some(current) = current {
        for (name, value) in &current.fields {
            if !FINAL_OPEN_FIELDS.contains(&name.as_str()) && !REVISION_FIXED.contains(&name.as_str()) {
                fields.insert(name.clone(), value.clone());
                hlcs.insert(name.clone(), current.hlc.to_string());
            }
        }
    }
    fields.insert("versions".into(), Value::Array(versions));
}

/// The stored blob references (with key) in a value, at any depth.
pub(crate) fn blob_refs<'v>(value: &'v Value, out: &mut Vec<(&'v str, &'v Value)>) {
    match value {
        Value::Object(map) => {
            if let (Some(id), Some(_), Some(_)) = (map.get("id").and_then(Value::as_str), map.get("key"), map.get("size")) {
                out.push((id, value));
            }
            map.values().for_each(|v| blob_refs(v, out));
        }
        Value::Array(items) => items.iter().for_each(|v| blob_refs(v, out)),
        _ => {}
    }
}

impl<'a> Store<'a> {
    pub(crate) fn new(conn: &'a Connection, device_id: DeviceId) -> Self {
        Self { conn, device_id }
    }

    fn clock(&self) -> Result<Option<Hlc>> {
        match meta_get(self.conn, "clock")? {
            Some(text) => Ok(Some(parse_hlc(&text)?)),
            None => Ok(None),
        }
    }

    /// A timestamp for a new local change, later than everything this device has made or seen.
    pub(crate) fn next_hlc(&self) -> Result<Hlc> {
        let (prev, now) = (self.clock()?, now_ms());
        if prev.as_ref().is_some_and(|p| !clock_plausible(p, now)) {
            return Err(crate::error::err(
                "clock_wrong",
                "Die Uhr dieses Geräts geht falsch: Sie liegt mehr als 24 Stunden hinter dem Stand der Praxisdaten. Bitte Datum und Uhrzeit des Geräts richtig stellen; bis dahin lässt sich nichts speichern.",
            ));
        }
        let hlc = Hlc::now(prev.as_ref(), now, self.device_id);
        meta_set(self.conn, "clock", &hlc.to_string())?;
        Ok(hlc)
    }

    /// Moves the local clock past a timestamp seen from another device.
    pub(crate) fn observe(&self, remote: &Hlc) -> Result<()> {
        let now = now_ms();
        let local = self.clock()?.unwrap_or_else(|| Hlc::now(None, now, self.device_id));
        if remote.device_id == self.device_id && *remote <= local {
            return Ok(());
        }
        meta_set(self.conn, "clock", &local.observe(remote, now).to_string())?;
        Ok(())
    }

    /// A local change, not yet applied: `fields` are only the ones that changed.
    pub(crate) fn change(&self, rtype: &str, id: &str, op: Op, fields: BTreeMap<String, Value>) -> Result<Change> {
        Ok(Change { record_type: rtype.into(), record_id: record_id(id)?, op, fields, hlc: self.next_hlc()?, schema: PLAIN_SCHEMA })
    }

    /// Overwrites an imported invoice (see the module docs); `fields` must not be empty.
    pub(crate) fn write_reimport(&self, id: &str, mut fields: BTreeMap<String, Value>) -> Result<()> {
        fields.insert("reimport".into(), Value::Bool(true));
        let change = Change { record_type: INVOICE.into(), record_id: record_id(id)?, op: Op::Upsert, fields, hlc: self.next_hlc()?, schema: REIMPORT_SCHEMA };
        self.commit_local(&change)
    }

    /// A new version of a final invoice: `fields` = all its fields with the new PDF (see the module docs).
    pub(crate) fn write_revision(&self, id: &str, mut fields: BTreeMap<String, Value>) -> Result<()> {
        fields.retain(|name, _| !FINAL_OPEN_FIELDS.contains(&name.as_str()) && !REVISION_FIXED.contains(&name.as_str()));
        fields.insert("revision".into(), Value::Bool(true));
        let change = Change { record_type: INVOICE.into(), record_id: record_id(id)?, op: Op::Upsert, fields, hlc: self.next_hlc()?, schema: REVISION_SCHEMA };
        self.commit_local(&change)
    }

    /// Removes everything about the person from an invoice; a draft goes altogether. Irreversible.
    pub(crate) fn anonymize_invoice(&self, id: &str) -> Result<()> {
        let fields = BTreeMap::from([("anonymized".to_string(), Value::Bool(true))]);
        let change = Change { record_type: INVOICE.into(), record_id: record_id(id)?, op: Op::Upsert, fields, hlc: self.next_hlc()?, schema: REVISION_SCHEMA };
        self.commit_local(&change)
    }

    /// Deletes a client and everything that belongs to it, also what arrives later from other devices.
    pub(crate) fn destroy_client(&self, id: &str) -> Result<()> {
        // The plain delete hides the record on apps before 0.3 too; they park the marked one until they are updated.
        self.delete(CLIENT, id)?;
        let fields = BTreeMap::from([("destroyed".to_string(), Value::Bool(true))]);
        let change = Change { record_type: CLIENT.into(), record_id: record_id(id)?, op: Op::Delete, fields, hlc: self.next_hlc()?, schema: REVISION_SCHEMA };
        self.commit_local(&change)
    }

    /// Irreversibly destroys a report (even if finalized), wiping its history and PDF blob (used by retention & wipe).
    pub(crate) fn destroy_report(&self, id: &str) -> Result<()> {
        let fields = BTreeMap::from([("destroyed".to_string(), Value::Bool(true))]);
        let change = Change { record_type: REPORT.into(), record_id: record_id(id)?, op: Op::Delete, fields, hlc: self.next_hlc()?, schema: REVISION_SCHEMA };
        self.commit_local(&change)
    }

    /// The one way a local write happens: apply the change and queue it for the server.
    pub(crate) fn commit_local(&self, change: &Change) -> Result<()> {
        self.apply(change)?;
        // Scrubbed: a write that raced with a destruction (a mail just sent) must not carry the data to the server.
        if let Some(change) = self.scrubbed(change.clone())? {
            self.conn.execute("INSERT INTO outbox (change) VALUES (?1)", [serde_json::to_string(&change)?])?;
        }
        meta_set(self.conn, "last_local_change", &now_ms().to_string())?;
        Ok(())
    }

    pub(crate) fn write(&self, rtype: &str, id: &str, fields: BTreeMap<String, Value>) -> Result<()> {
        if fields.is_empty() {
            return Ok(());
        }
        let change = self.change(rtype, id, Op::Upsert, fields)?;
        self.commit_local(&change)
    }

    pub(crate) fn delete(&self, rtype: &str, id: &str) -> Result<()> {
        let change = self.change(rtype, id, Op::Delete, BTreeMap::new())?;
        self.commit_local(&change)
    }

    /// Applies one change by the merge rules. Idempotent; the order of calls does not matter.
    pub(crate) fn apply(&self, change: &Change) -> Result<()> {
        if change.schema > SCHEMA_VERSION {
            if let Some(change) = self.scrubbed(change.clone())? {
                self.conn.execute("INSERT INTO unapplied (change) VALUES (?1)", [serde_json::to_string(&change)?])?;
            }
            return Ok(());
        }
        let id = change.record_id.to_string();
        if change.record_type == INVOICE {
            return self.refold_invoice(&id, Some(change), false);
        }
        if change.record_type == REPORT {
            return self.refold_report(&id, Some(change), false, None);
        }

        let current = self
            .conn
            .query_row(
                "SELECT fields, hlcs, deleted_hlc FROM records WHERE type = ?1 AND id = ?2",
                params![change.record_type, id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)),
            )
            .optional()?;
        let (mut fields, mut hlcs, mut deleted): (Fields, BTreeMap<String, String>, Option<Hlc>) = match current {
            Some((f, h, d)) => (serde_json::from_str(&f)?, serde_json::from_str(&h)?, d.as_deref().map(parse_hlc).transpose()?),
            None => Default::default(),
        };
        match change.op {
            Op::Upsert if deleted.is_some() => return Ok(()),
            Op::Upsert => {
                for (name, value) in &change.fields {
                    let newer = match hlcs.get(name) {
                        Some(have) => change.hlc > parse_hlc(have)?,
                        None => true,
                    };
                    if newer {
                        fields.insert(name.clone(), value.clone());
                        hlcs.insert(name.clone(), change.hlc.to_string());
                    }
                }
                let owner = fields.get("client_id").and_then(Value::as_str);
                if OWNED.contains(&change.record_type.as_str()) && self.client_destroyed(owner)? {
                    return self.erase(&change.record_type, &id, &fields, change.hlc, false);
                }
                self.note_blobs(change)?;
                self.put(&change.record_type, &id, &fields, &hlcs, None)
            }
            Op::Delete => {
                deleted = deleted.max(Some(change.hlc));
                let destroys = change.record_type == CLIENT && marked(change, "destroyed");
                let destroyed = destroys || fields.get("destroyed") == Some(&Value::Bool(true));
                self.erase(&change.record_type, &id, &fields, deleted.unwrap_or(change.hlc), destroyed)?;
                if destroys {
                    self.erase_belongings(&id, change.hlc)?;
                }
                Ok(())
            }
        }
    }

    /// Recomputes an invoice from its history, with `change` added. `anonymize` (or a mark in the history, or a
    /// destroyed client) replaces every change by its redacted form, so nothing personal stays in the database.
    fn refold_invoice(&self, id: &str, change: Option<&Change>, anonymize: bool) -> Result<()> {
        let mut changes = self.history(INVOICE, id)?;
        let added = change.filter(|new| changes.iter().all(|c| c.hlc != new.hlc));
        changes.extend(added.cloned());
        let (mut fields, mut hlcs, mut deleted) = fold_invoice(&mut changes);
        let gone = anonymize || fields.contains_key("anonymized") || self.client_destroyed(fields.get("client_id").and_then(Value::as_str))?;
        if gone {
            let full = std::mem::take(&mut changes);
            changes = full.iter().map(redact).collect();
            self.conn.execute("DELETE FROM history WHERE type = ?1 AND id = ?2", params![INVOICE, id])?;
            for c in &changes {
                self.add_history(INVOICE, id, c)?;
            }
            (fields, hlcs, deleted) = fold_invoice(&mut changes);
            self.put(INVOICE, id, &fields, &hlcs, deleted)?;
            self.forget_blobs(full.iter().flat_map(|c| c.fields.values()))?;
            return meta_set(self.conn, ERASED, "1");
        }
        if let Some(new) = added {
            self.add_history(INVOICE, id, new)?;
            self.note_blobs(new)?;
        }
        self.put(INVOICE, id, &fields, &hlcs, deleted)
    }

    /// Recomputes a report from its history, locking it once finalized unless explicitly destroyed or its client was destroyed.
    fn refold_report(&self, id: &str, change: Option<&Change>, destroy: bool, destroy_hlc: Option<Hlc>) -> Result<()> {
        let already_destroyed: Option<String> = self
            .conn
            .query_row(
                "SELECT deleted_hlc FROM records WHERE type = ?1 AND id = ?2 AND deleted_hlc IS NOT NULL AND json_extract(fields, '$.destroyed') = 1",
                params![REPORT, id],
                |r| r.get(0),
            )
            .optional()?;
        let mut changes = self.history(REPORT, id)?;
        let added = change.filter(|new| changes.iter().all(|c| c.hlc != new.hlc));
        changes.extend(added.cloned());
        let (fields, hlcs, deleted) = fold_report(&mut changes);
        let marked_destroyed = changes.iter().any(|c| c.op == Op::Delete && marked(c, "destroyed"));
        let gone = already_destroyed.is_some()
            || destroy
            || marked_destroyed
            || self.client_destroyed(fields.get("client_id").and_then(Value::as_str))?;
        if gone {
            let prev_hlc = already_destroyed.as_deref().map(parse_hlc).transpose()?;
            let hlc = destroy_hlc
                .or(prev_hlc)
                .or_else(|| changes.iter().map(|c| c.hlc).max())
                .ok_or_else(|| internal("report destroy hlc"))?;
            self.conn.execute("DELETE FROM history WHERE type = ?1 AND id = ?2", params![REPORT, id])?;
            self.erase(REPORT, id, &fields, hlc, true)?;
            self.forget_blobs(changes.iter().flat_map(|c| c.fields.values()))?;
            return Ok(());
        }
        if let Some(new) = added {
            self.add_history(REPORT, id, new)?;
            self.note_blobs(new)?;
        }
        self.put(REPORT, id, &fields, &hlcs, deleted)
    }

    fn history(&self, rtype: &str, id: &str) -> Result<Vec<Change>> {
        let mut stmt = self.conn.prepare_cached("SELECT change FROM history WHERE type = ?1 AND id = ?2")?;
        let mut changes = Vec::new();
        for row in stmt.query_map(params![rtype, id], |r| r.get::<_, String>(0))? {
            changes.push(serde_json::from_str::<Change>(&row?)?);
        }
        Ok(changes)
    }

    fn add_history(&self, rtype: &str, id: &str, change: &Change) -> Result<()> {
        self.conn.execute(
            "INSERT INTO history (type, id, hlc, change) VALUES (?1, ?2, ?3, ?4)",
            params![rtype, id, change.hlc.to_string(), serde_json::to_string(change)?],
        )?;
        Ok(())
    }

    /// Turns a record into a bare tombstone. Its hlc may differ between devices (it only says "deleted").
    fn erase(&self, rtype: &str, id: &str, fields: &Fields, deleted: Hlc, destroyed: bool) -> Result<()> {
        let mut rest = Fields::new();
        if destroyed {
            rest.insert("destroyed".into(), Value::Bool(true));
        }
        self.put(rtype, id, &rest, &BTreeMap::new(), Some(deleted))?;
        self.forget_blobs(fields.values())?;
        meta_set(self.conn, ERASED, "1")
    }

    fn client_destroyed(&self, id: Option<&str>) -> Result<bool> {
        let Some(id) = id.filter(|i| !i.is_empty()) else { return Ok(false) };
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM records WHERE type = ?1 AND id = ?2 AND deleted_hlc IS NOT NULL AND json_extract(fields, '$.destroyed') = 1)",
            params![CLIENT, id],
            |r| r.get(0),
        )?)
    }

    /// After a client was destroyed: what else this device has of it, deleted drafts and waiting changes included.
    fn erase_belongings(&self, client_id: &str, hlc: Hlc) -> Result<()> {
        let ids = |rtype: &str| -> Result<Vec<String>> {
            let mut stmt = self.conn.prepare_cached("SELECT id FROM records WHERE type = ?1 AND json_extract(fields, '$.client_id') = ?2")?;
            let rows = stmt.query_map(params![rtype, client_id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        };
        for rtype in OWNED {
            if rtype == REPORT {
                continue;
            }
            for id in ids(rtype)? {
                let fields = self.get(rtype, &id)?.unwrap_or_default();
                self.erase(rtype, &id, &fields, hlc, false)?;
            }
        }
        let mut reports = ids(REPORT)?;
        let mut invoices = ids(INVOICE)?;
        // A sealed envelope goes out as it is: the other devices will anonymise what it says about this client, so
        // this one does too, even if the draft has moved to another client since.
        for change in self.sealed_changes()?.into_iter().flat_map(|(_, changes)| changes) {
            if change.fields.get("client_id").and_then(Value::as_str) == Some(client_id) {
                if change.record_type == INVOICE {
                    invoices.push(change.record_id.to_string());
                } else if change.record_type == REPORT {
                    reports.push(change.record_id.to_string());
                }
            }
        }
        for id in reports {
            self.refold_report(&id, None, true, Some(hlc))?;
        }
        for id in invoices {
            self.refold_invoice(&id, None, true)?;
        }
        self.scrub_queues()
    }

    fn sealed_changes(&self) -> Result<Vec<(i64, Vec<Change>)>> {
        let mut stmt = self.conn.prepare_cached("SELECT device_seq, payload FROM sealed WHERE payload IS NOT NULL")?;
        let rows: Vec<(i64, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        rows.into_iter().map(|(seq, text)| Ok((seq, serde_json::from_str(&text)?))).collect()
    }

    /// What may still be kept or sent of a change: nothing that was written into a record that is gone, only the
    /// redacted form for an anonymised invoice, and no reference to a destroyed client.
    fn scrubbed(&self, mut change: Change) -> Result<Option<Change>> {
        let row: Option<(bool, bool)> = self
            .conn
            .query_row(
                "SELECT deleted_hlc IS NOT NULL, coalesce(json_extract(fields, '$.anonymized'), 0) FROM records WHERE type = ?1 AND id = ?2",
                params![change.record_type, change.record_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (deleted, anonymized) = row.unwrap_or_default();
        if change.record_type == INVOICE && anonymized {
            return Ok(Some(redact(&change)));
        }
        if change.op == Op::Delete {
            return Ok(Some(change));
        }
        if change.record_type != INVOICE && deleted {
            return Ok(None);
        }
        if self.client_destroyed(change.fields.get("client_id").and_then(Value::as_str))? {
            change.fields.remove("client_id");
        }
        Ok((!change.fields.is_empty()).then_some(change))
    }

    /// Runs [`Store::scrubbed`] over the outbox, the parked changes and the copies kept beside sealed envelopes.
    pub(crate) fn scrub_queues(&self) -> Result<()> {
        for table in ["outbox", "unapplied"] {
            let rows: Vec<(i64, String)> = {
                let mut stmt = self.conn.prepare(&format!("SELECT n, change FROM {table}"))?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
                rows
            };
            for (n, text) in rows {
                let change: Change = serde_json::from_str(&text)?;
                match self.scrubbed(change.clone())? {
                    Some(kept) if kept == change => {}
                    Some(kept) => {
                        self.conn.execute(&format!("UPDATE {table} SET change = ?2 WHERE n = ?1"), params![n, serde_json::to_string(&kept)?])?;
                    }
                    None => {
                        self.conn.execute(&format!("DELETE FROM {table} WHERE n = ?1"), [n])?;
                    }
                }
            }
        }
        for (seq, changes) in self.sealed_changes()? {
            let mut kept = Vec::new();
            for change in changes {
                kept.extend(self.scrubbed(change)?);
            }
            self.conn.execute("UPDATE sealed SET payload = ?2 WHERE device_seq = ?1", params![seq, serde_json::to_string(&kept)?])?;
        }
        Ok(())
    }

    /// Applies the parked changes this version understands by now (after an update of the app).
    pub(crate) fn apply_parked(&self) -> Result<()> {
        let rows: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare("SELECT n, change FROM unapplied ORDER BY n")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        for (n, text) in rows {
            let change: Change = serde_json::from_str(&text)?;
            if change.schema <= SCHEMA_VERSION {
                self.conn.execute("DELETE FROM unapplied WHERE n = ?1", [n])?;
                self.apply(&change)?;
            }
        }
        Ok(())
    }

    fn put(&self, rtype: &str, id: &str, fields: &Fields, hlcs: &BTreeMap<String, String>, deleted: Option<Hlc>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO records (type, id, fields, hlcs, deleted_hlc) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (type, id) DO UPDATE SET fields = ?3, hlcs = ?4, deleted_hlc = ?5",
            params![rtype, id, serde_json::to_string(fields)?, serde_json::to_string(hlcs)?, deleted.map(|d| d.to_string())],
        )?;
        Ok(())
    }

    /// Remembers the key of every blob a change refers to, so the blob can be fetched when it is wanted.
    fn note_blobs(&self, change: &Change) -> Result<()> {
        let mut refs = Vec::new();
        for value in change.fields.values() {
            blob_refs(value, &mut refs);
        }
        for (id, value) in refs {
            self.conn.execute(
                "INSERT OR IGNORE INTO blobs (id, key, file, uploaded) VALUES (?1, ?2, NULL, 1)",
                params![id, serde_json::to_string(value)?],
            )?;
        }
        Ok(())
    }

    /// Drops the keys of the blobs in erased fields, unless a live record refers to them too. Without its key the
    /// file can't be read any more; the file itself goes with [`crate::wipe::clean_up`].
    fn forget_blobs<'v>(&self, values: impl Iterator<Item = &'v Value>) -> Result<()> {
        let mut refs = Vec::new();
        values.for_each(|v| blob_refs(v, &mut refs));
        for (id, reference) in refs {
            let Some(key) = reference.get("key").and_then(Value::as_str) else { continue };
            let used: bool = self.conn.query_row("SELECT EXISTS (SELECT 1 FROM records WHERE deleted_hlc IS NULL AND instr(fields, ?1) > 0)", [key], |r| r.get(0))?;
            if !used {
                self.conn.execute("DELETE FROM blobs WHERE id = ?1", [id])?;
            }
        }
        Ok(())
    }

    /// The fields of a live record.
    pub(crate) fn get(&self, rtype: &str, id: &str) -> Result<Option<Fields>> {
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT fields FROM records WHERE type = ?1 AND id = ?2 AND deleted_hlc IS NULL",
                params![rtype, id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match row {
            Some(text) => Some(serde_json::from_str(&text)?),
            None => None,
        })
    }

    /// All live records of a type, ordered by id (UUIDv7: oldest first).
    pub(crate) fn list(&self, rtype: &str) -> Result<Vec<(String, Fields)>> {
        self.query("SELECT id, fields FROM records WHERE type = ?1 AND deleted_hlc IS NULL ORDER BY id", params![rtype])
    }

    /// The live records of a type that belong to one client.
    pub(crate) fn list_of_client(&self, rtype: &str, client_id: &str) -> Result<Vec<(String, Fields)>> {
        self.query(
            "SELECT id, fields FROM records WHERE type = ?1 AND json_extract(fields, '$.client_id') = ?2
             AND deleted_hlc IS NULL ORDER BY id",
            params![rtype, client_id],
        )
    }

    fn query(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<(String, Fields)>> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        let mut out = Vec::new();
        for row in stmt.query_map(args, |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (id, fields) = row?;
            out.push((id, serde_json::from_str(&fields)?));
        }
        Ok(out)
    }

    /// Local changes the server has not confirmed yet.
    pub(crate) fn pending(&self) -> Result<u64> {
        let outbox: i64 = self.conn.query_row("SELECT count(*) FROM outbox", [], |r| r.get(0))?;
        let sealed: i64 = self.conn.query_row("SELECT coalesce(sum(changes), 0) FROM sealed", [], |r| r.get(0))?;
        Ok((outbox + sealed).max(0) as u64)
    }

    pub(crate) fn unapplied(&self) -> Result<u64> {
        let n: i64 = self.conn.query_row("SELECT count(*) FROM unapplied", [], |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(dir.path(), &[9; 32]).unwrap();
        (dir, conn)
    }

    fn hlc(wall: u64, device: DeviceId) -> Hlc {
        Hlc { wall_ms: wall, counter: 0, device_id: device }
    }

    fn up(rtype: &str, id: RecordId, at: Hlc, fields: Value) -> Change {
        let fields = fields.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        Change { record_type: rtype.into(), record_id: id, op: Op::Upsert, fields, hlc: at, schema: SCHEMA_VERSION }
    }

    fn del(rtype: &str, id: RecordId, at: Hlc) -> Change {
        Change { record_type: rtype.into(), record_id: id, op: Op::Delete, fields: BTreeMap::new(), hlc: at, schema: SCHEMA_VERSION }
    }

    /// Everything in `records`, as one comparable value.
    fn dump(conn: &Connection) -> Vec<(String, String, Value, bool)> {
        let mut stmt = conn.prepare("SELECT type, id, fields, deleted_hlc IS NOT NULL FROM records ORDER BY type, id").unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, bool>(3)?)))
            .unwrap();
        rows.map(|r| r.unwrap()).map(|(t, i, f, d)| (t, i, serde_json::from_str(&f).unwrap(), d)).collect()
    }

    /// A small deterministic generator (xorshift), so a failing order can be reproduced.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn shuffle<T>(&mut self, items: &mut [T]) {
            for i in (1..items.len()).rev() {
                items.swap(i, (self.next() % (i as u64 + 1)) as usize);
            }
        }
    }

    #[test]
    fn last_writer_wins_per_field() {
        let (_dir, conn) = db();
        let (a, b) = (DeviceId::new(), DeviceId::new());
        let store = Store::new(&conn, a);
        let id = RecordId::new();
        store.apply(&up("client", id, hlc(10, a), json!({"first_name": "Nina", "city": "Wien"}))).unwrap();
        store.apply(&up("client", id, hlc(30, b), json!({"city": "Graz"}))).unwrap();
        store.apply(&up("client", id, hlc(20, a), json!({"city": "Linz", "phone": "1"}))).unwrap();
        let got = store.get("client", &id.to_string()).unwrap().unwrap();
        assert_eq!(Value::Object(got), json!({"first_name": "Nina", "city": "Graz", "phone": "1"}));
        // The same change again changes nothing.
        store.apply(&up("client", id, hlc(20, a), json!({"city": "Linz", "phone": "1"}))).unwrap();
        assert_eq!(store.get("client", &id.to_string()).unwrap().unwrap()["city"], "Graz");
    }

    #[test]
    fn tombstones_win_and_nothing_revives() {
        let (_dir, conn) = db();
        let a = DeviceId::new();
        let store = Store::new(&conn, a);
        let id = RecordId::new();
        store.apply(&up("session", id, hlc(10, a), json!({"date": "2026-01-01"}))).unwrap();
        store.apply(&del("session", id, hlc(20, a))).unwrap();
        assert!(store.get("session", &id.to_string()).unwrap().is_none());
        store.apply(&up("session", id, hlc(30, a), json!({"date": "2026-02-02"}))).unwrap();
        assert!(store.get("session", &id.to_string()).unwrap().is_none(), "an upsert after the delete does not revive");
        assert!(store.list("session").unwrap().is_empty());
        // A delete that arrives before the record exists still wins.
        let other = RecordId::new();
        store.apply(&del("session", other, hlc(5, a))).unwrap();
        store.apply(&up("session", other, hlc(1, a), json!({"date": "2026-03-03"}))).unwrap();
        assert!(store.get("session", &other.to_string()).unwrap().is_none());
    }

    #[test]
    fn final_invoices_are_immutable_except_payment_and_mail_status() {
        let (_dir, conn) = db();
        let (a, b) = (DeviceId::new(), DeviceId::new());
        let store = Store::new(&conn, a);
        let id = RecordId::new();
        let key = id.to_string();
        store.apply(&up(INVOICE, id, hlc(10, a), json!({"amount": "90.00", "remarks": "", "finalized_at": null, "number": null}))).unwrap();
        store.apply(&up(INVOICE, id, hlc(20, a), json!({"amount": "90.00", "finalized_at": "2026-01-05T10:00:00Z", "number": 2026001}))).unwrap();
        // Later changes: only the open fields count.
        store.apply(&up(INVOICE, id, hlc(30, b), json!({"amount": "10.00", "remarks": "x", "paid_on": "2026-01-20", "last_paid_on": "2026-01-20"}))).unwrap();
        store.apply(&up(INVOICE, id, hlc(31, b), json!({"sent_at": "2026-01-05T10:01:00Z", "sent_to": "a@example.at", "number": 2026999}))).unwrap();
        store.apply(&del(INVOICE, id, hlc(40, b))).unwrap();
        let got = store.get(INVOICE, &key).unwrap().expect("a final invoice cannot be deleted");
        assert_eq!(got["amount"], "90.00");
        assert_eq!(got["remarks"], "");
        assert_eq!(got["number"], 2026001);
        assert_eq!(got["paid_on"], "2026-01-20");
        assert_eq!(got["sent_to"], "a@example.at");
        // paid_on still merges by last writer.
        store.apply(&up(INVOICE, id, hlc(50, a), json!({"paid_on": null}))).unwrap();
        let got = store.get(INVOICE, &key).unwrap().unwrap();
        assert!(got["paid_on"].is_null());
        assert_eq!(got["last_paid_on"], "2026-01-20");
        // A second finalisation with a later hlc loses against the first.
        store.apply(&up(INVOICE, id, hlc(60, b), json!({"finalized_at": "2026-02-01T00:00:00Z", "number": 2026002}))).unwrap();
        assert_eq!(store.get(INVOICE, &key).unwrap().unwrap()["number"], 2026001);
        // One with an earlier hlc that arrives late wins: the lowest hlc finalises.
        store.apply(&up(INVOICE, id, hlc(15, b), json!({"finalized_at": "2026-01-04T00:00:00Z", "number": 2026000, "amount": "80.00"}))).unwrap();
        let got = store.get(INVOICE, &key).unwrap().unwrap();
        assert_eq!((got["number"].clone(), got["amount"].clone()), (json!(2026000), json!("80.00")));
        // A draft that was deleted and never finalised is gone.
        let draft = RecordId::new();
        store.apply(&up(INVOICE, draft, hlc(10, a), json!({"amount": "1.00", "finalized_at": null}))).unwrap();
        store.apply(&del(INVOICE, draft, hlc(11, a))).unwrap();
        assert!(store.get(INVOICE, &draft.to_string()).unwrap().is_none());
    }

    #[test]
    fn imported_invoices_take_a_reimport_app_final_ones_never() {
        let (_dir, conn) = db();
        let (a, b) = (DeviceId::new(), DeviceId::new());
        let store = Store::new(&conn, a);
        let reimport = |id, at, fields: Value| {
            let mut c = up(INVOICE, id, at, fields);
            c.fields.insert("reimport".into(), Value::Bool(true));
            c.schema = REIMPORT_SCHEMA;
            c
        };
        // imported: finalised without a PDF
        let imported = RecordId::new();
        store.apply(&up(INVOICE, imported, hlc(10, a), json!({"amount": "90.00", "finalized_at": null, "number": null}))).unwrap();
        store.apply(&up(INVOICE, imported, hlc(11, a), json!({"finalized_at": "2025-02-03T12:00:00.000Z", "number": 7}))).unwrap();
        store.apply(&reimport(imported, hlc(20, b), json!({"amount": "120.00", "pdf": {"id": "x"}}))).unwrap();
        // without the mark, or as schema 1, nothing but the open fields changes
        let mut plain = reimport(imported, hlc(30, b), json!({"amount": "1.00"}));
        plain.schema = PLAIN_SCHEMA;
        store.apply(&plain).unwrap();
        store.apply(&up(INVOICE, imported, hlc(31, b), json!({"amount": "2.00"}))).unwrap();
        let got = store.get(INVOICE, &imported.to_string()).unwrap().unwrap();
        assert_eq!((got["amount"].clone(), got["number"].clone()), (json!("120.00"), json!(7)));
        assert!(got.get("pdf").is_none(), "a reimport never brings a PDF");
        // finalised in the app (with its PDF): a reimport changes nothing
        let mine = RecordId::new();
        store.apply(&up(INVOICE, mine, hlc(10, a), json!({"amount": "90.00", "finalized_at": "2026-01-05T10:00:00Z", "number": 2026001, "pdf": {"id": "p"}}))).unwrap();
        store.apply(&reimport(mine, hlc(20, b), json!({"amount": "120.00"}))).unwrap();
        assert_eq!(store.get(INVOICE, &mine.to_string()).unwrap().unwrap()["amount"], "90.00");
    }

    #[test]
    fn any_order_gives_the_same_state() {
        let (a, b, c) = (DeviceId::new(), DeviceId::new(), DeviceId::new());
        let (client, session, gone, inv, inv_deleted, inv_twice) =
            (RecordId::new(), RecordId::new(), RecordId::new(), RecordId::new(), RecordId::new(), RecordId::new());
        let mut changes = vec![
            up("client", client, hlc(1, a), json!({"first_name": "Nina", "last_name": "Muster", "city": ""})),
            up("client", client, hlc(5, b), json!({"city": "Wien", "phone": "1"})),
            up("client", client, hlc(5, c), json!({"city": "Graz"})),
            up("client", client, hlc(9, a), json!({"phone": "2"})),
            up("session", session, hlc(2, a), json!({"date": "2026-01-01", "entries.f1": {"label": "Verlauf", "text": "a"}})),
            up("session", session, hlc(6, b), json!({"entries.f1": {"label": "Verlauf", "text": "b"}})),
            up("session", session, hlc(7, c), json!({"entries.f2": {"label": "Ziel", "text": "c"}})),
            up("session", gone, hlc(2, a), json!({"date": "2026-01-02"})),
            del("session", gone, hlc(4, b)),
            up("session", gone, hlc(8, c), json!({"date": "2026-01-03"})),
            del("session", gone, hlc(3, c)),
            // an invoice: draft, edits before and after the finalisation, payment
            up(INVOICE, inv, hlc(10, a), json!({"amount": "90.00", "units": 1, "finalized_at": null, "number": null, "paid_on": null})),
            up(INVOICE, inv, hlc(12, b), json!({"amount": "180.00", "units": 2})),
            up(INVOICE, inv, hlc(20, a), json!({"amount": "180.00", "units": 2, "finalized_at": "t1", "number": 2026001})),
            up(INVOICE, inv, hlc(25, b), json!({"amount": "5.00", "remarks": "late edit"})),
            up(INVOICE, inv, hlc(26, c), json!({"paid_on": "2026-02-01", "last_paid_on": "2026-02-01"})),
            up(INVOICE, inv, hlc(27, b), json!({"paid_on": null})),
            del(INVOICE, inv, hlc(28, c)),
            // a draft deleted on one device and finalised on another: the finalisation wins
            up(INVOICE, inv_deleted, hlc(10, a), json!({"amount": "70.00", "finalized_at": null})),
            del(INVOICE, inv_deleted, hlc(11, b)),
            up(INVOICE, inv_deleted, hlc(13, c), json!({"amount": "70.00", "finalized_at": "t2", "number": 2026002})),
            // finalised twice (should not happen with exclusive pushes): the lower hlc wins
            up(INVOICE, inv_twice, hlc(10, a), json!({"amount": "60.00", "finalized_at": null})),
            up(INVOICE, inv_twice, hlc(30, b), json!({"finalized_at": "t4", "number": 2026004})),
            up(INVOICE, inv_twice, hlc(29, c), json!({"finalized_at": "t3", "number": 2026003, "amount": "61.00"})),
        ];

        let reference = {
            let (_dir, conn) = db();
            let store = Store::new(&conn, a);
            for change in &changes {
                store.apply(change).unwrap();
            }
            dump(&conn)
        };
        let find = |rtype: &str, id: RecordId| reference.iter().find(|r| r.0 == rtype && r.1 == id.to_string()).unwrap().clone();
        assert_eq!(find("client", client).2, json!({"first_name": "Nina", "last_name": "Muster", "city": if b > c { "Wien" } else { "Graz" }, "phone": "2"}));
        assert!(find("session", gone).3);
        let invoice = find(INVOICE, inv);
        assert!(!invoice.3);
        assert_eq!(invoice.2["amount"], "180.00");
        assert_eq!(invoice.2.get("remarks"), None);
        assert!(invoice.2["paid_on"].is_null());
        assert_eq!(invoice.2["last_paid_on"], "2026-02-01");
        assert!(!find(INVOICE, inv_deleted).3);
        assert_eq!(find(INVOICE, inv_twice).2["number"], 2026003);

        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..40 {
            rng.shuffle(&mut changes);
            let (_dir, conn) = db();
            let store = Store::new(&conn, b);
            for change in &changes {
                store.apply(change).unwrap();
                if rng.next().is_multiple_of(4) {
                    store.apply(change).unwrap(); // duplicates are harmless
                }
            }
            assert_eq!(dump(&conn), reference, "order {round} gave another state");
        }
    }

    /// The state after applying `changes` in many orders; panics if two orders disagree.
    fn settled(changes: &[Change]) -> Vec<(String, String, Value, bool)> {
        let mut changes = changes.to_vec();
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let mut reference = None;
        for round in 0..40 {
            let (_dir, conn) = db();
            let store = Store::new(&conn, DeviceId::new());
            for change in &changes {
                store.apply(change).unwrap();
                if rng.next().is_multiple_of(4) {
                    store.apply(change).unwrap();
                }
            }
            let state = dump(&conn);
            assert_eq!(*reference.get_or_insert_with(|| state.clone()), state, "order {round} gave another state");
            rng.shuffle(&mut changes);
        }
        reference.unwrap()
    }

    fn pdf(id: &str) -> Value {
        json!({"id": id, "key": format!("key-{id}"), "size": 10, "mime": "application/pdf", "name": "2026001.pdf"})
    }

    fn revision(id: RecordId, at: Hlc, amount: &str, file: &str) -> Change {
        // A hostile or buggy one also tries the fields a revision must not touch.
        up(INVOICE, id, at, json!({"revision": true, "amount": amount, "pdf": pdf(file), "edited_at": file, "number": 1, "paid_on": "2000-01-01", "finalized_at": "x", "client_id": "other"}))
    }

    /// (pdf, current, late, sent) of every version
    fn versions(fields: &Value) -> Vec<(&str, bool, bool, bool)> {
        let flag = |v: &Value, k: &str| v[k].as_bool().unwrap();
        fields["versions"].as_array().unwrap().iter().map(|v| (v["pdf"]["id"].as_str().unwrap(), flag(v, "current"), flag(v, "late"), flag(v, "sent"))).collect()
    }

    #[test]
    fn revisions_replace_a_final_invoice_until_it_is_sent() {
        let (a, b) = (DeviceId::new(), DeviceId::new());
        let id = RecordId::new();
        let base = vec![
            up(INVOICE, id, hlc(10, a), json!({"client_id": "c", "amount": "90.00", "remarks": "r", "finalized_at": null, "number": null})),
            up(INVOICE, id, hlc(20, a), json!({"client_id": "c", "amount": "90.00", "remarks": "r", "finalized_at": "t", "number": 2026001, "pdf": pdf("v1")})),
        ];
        let with = |more: Vec<Change>| settled(&[base.clone(), more].concat())[0].2.clone();

        // Two devices edit at the same time: the later one counts as a whole, all three PDFs stay, payment merges.
        let both = vec![revision(id, hlc(30, a), "80.00", "v2"), revision(id, hlc(31, b), "70.00", "v3"), up(INVOICE, id, hlc(25, b), json!({"paid_on": "2026-02-01"}))];
        let got = with(both.clone());
        assert_eq!((got["amount"].as_str(), got["pdf"]["id"].as_str(), got["edited_at"].as_str()), (Some("70.00"), Some("v3"), Some("v3")));
        assert_eq!((got["number"].clone(), got["client_id"].clone(), got["finalized_at"].clone(), got["paid_on"].clone()), (json!(2026001), json!("c"), json!("t"), json!("2026-02-01")));
        assert_eq!(versions(&got), [("v1", false, false, false), ("v2", false, false, false), ("v3", true, false, false)]);

        // Sent as v2 while the other device edited: v2 counts, whether the edit was stamped before or after the mail.
        for sent_at in [30, 40] {
            let mut sent = both.clone();
            sent.push(up(INVOICE, id, Hlc { counter: 5, ..hlc(sent_at, a) }, json!({"sent_at": "s", "sent_to": "x@example.at", "sent_pdf": "v2"})));
            let got = with(sent);
            assert_eq!((got["amount"].as_str(), got["pdf"]["id"].as_str(), got["sent_at"].as_str()), (Some("80.00"), Some("v2"), Some("s")));
            assert_eq!(versions(&got), [("v1", false, false, false), ("v2", true, false, true), ("v3", false, true, false)]);
        }

        // Sent by an app before 0.3, which only has the original and doesn't name it.
        let mut old = both.clone();
        old.push(up(INVOICE, id, hlc(50, b), json!({"sent_at": "s", "sent_to": "x@example.at"})));
        let got = with(old);
        assert_eq!((got["amount"].as_str(), got["pdf"]["id"].as_str(), got.get("edited_at")), (Some("90.00"), Some("v1"), None));
        assert_eq!(versions(&got), [("v1", true, false, true), ("v2", false, true, false), ("v3", false, true, false)]);

        // Both versions went out: the first mail decides, and the list shows that the other was sent too.
        let mut twice = both.clone();
        twice.push(up(INVOICE, id, hlc(41, b), json!({"sent_at": "s1", "sent_pdf": "v1"})));
        twice.push(up(INVOICE, id, hlc(42, a), json!({"sent_at": "s2", "sent_pdf": "v3"})));
        assert_eq!(versions(&with(twice)), [("v1", true, false, true), ("v2", false, true, false), ("v3", false, true, true)]);

        // Without the schema, or without a PDF, it is no revision; an imported invoice takes none.
        let mut plain = revision(id, hlc(30, a), "1.00", "v2");
        plain.schema = REIMPORT_SCHEMA;
        let mut bare = revision(id, hlc(31, a), "2.00", "v2");
        bare.fields.remove("pdf");
        let got = with(vec![plain, bare]);
        assert_eq!((got["amount"].as_str(), got.get("versions")), (Some("90.00"), None));
        let imported = RecordId::new();
        let got = settled(&[
            up(INVOICE, imported, hlc(11, a), json!({"amount": "90.00", "finalized_at": "t", "number": 7})),
            revision(imported, hlc(30, a), "1.00", "v2"),
        ])[0].2.clone();
        assert_eq!((got["amount"].as_str(), got.get("pdf"), got.get("versions")), (Some("90.00"), None, None));
    }

    /// The text of every table, to look for what must be gone.
    fn all_text(conn: &Connection) -> String {
        let mut out = String::new();
        for sql in [
            "SELECT type || id || fields || hlcs FROM records", "SELECT change FROM history", "SELECT change FROM outbox",
            "SELECT change FROM unapplied", "SELECT coalesce(payload, '') FROM sealed", "SELECT id || key FROM blobs",
        ] {
            let mut stmt = conn.prepare(sql).unwrap();
            for row in stmt.query_map([], |r| r.get::<_, String>(0)).unwrap() {
                out += &row.unwrap();
                out.push('\n');
            }
        }
        out
    }

    #[test]
    fn a_destroyed_client_is_gone_in_any_order_and_late_changes_bring_nothing_back() {
        let (a, b) = (DeviceId::new(), DeviceId::new());
        let (client, other, session, late_session, mail, inv, draft, late_final) =
            (RecordId::new(), RecordId::new(), RecordId::new(), RecordId::new(), RecordId::new(), RecordId::new(), RecordId::new(), RecordId::new());
        let c = client.to_string();
        let mark = |rtype: &str, id, at, op, name: &str| Change {
            record_type: rtype.into(), record_id: id, op, fields: BTreeMap::from([(name.to_string(), Value::Bool(true))]), hlc: at, schema: REVISION_SCHEMA,
        };
        let changes = vec![
            up("client", client, hlc(1, a), json!({"first_name": "Geheim", "files": [pdf("geheim-f1")]})),
            up("client", client, hlc(2, a), json!({"files": [pdf("geheim-f2")]})),
            up("client", other, hlc(1, a), json!({"first_name": "Paul"})),
            up("session", session, hlc(3, a), json!({"client_id": c, "date": "2016-01-01", "entries.x": {"label": "Verlauf", "text": "Geheim"}})),
            up("mail_log", mail, hlc(4, a), json!({"client_id": c, "recipient": "geheim@example.at"})),
            up(INVOICE, inv, hlc(5, a), json!({"client_id": c, "amount": "90.00", "remarks": "Geheim", "finalized_at": null})),
            up(INVOICE, inv, hlc(6, a), json!({"client_id": c, "session_id": session.to_string(), "amount": "90.00", "units": 1, "remarks": "Geheim", "extra_text": "Geheim", "service": "Psychotherapie", "date": "2016-01-01", "finalized_at": "t", "number": 2016001, "pdf": pdf("geheim-v1")})),
            revision(inv, hlc(7, a), "80.00", "geheim-v2"),
            up(INVOICE, inv, hlc(8, a), json!({"sent_at": "s", "sent_to": "geheim@example.at", "sent_pdf": "geheim-v2"})),
            up(INVOICE, draft, hlc(8, a), json!({"client_id": c, "amount": "50.00", "remarks": "Geheim", "finalized_at": null})),
            // destroyed on A
            mark(INVOICE, inv, hlc(20, a), Op::Upsert, "anonymized"),
            mark(INVOICE, draft, hlc(21, a), Op::Upsert, "anonymized"),
            del(INVOICE, draft, hlc(22, a)),
            del("session", session, hlc(23, a)),
            del("mail_log", mail, hlc(24, a)),
            del("client", client, hlc(25, a)),
            mark("client", client, hlc(26, a), Op::Delete, "destroyed"),
            // B was offline all the time
            up("client", client, hlc(30, b), json!({"phone": "Geheim"})),
            up("session", session, hlc(31, b), json!({"entries.x": {"label": "Verlauf", "text": "Geheim 2"}})),
            up("session", late_session, hlc(32, b), json!({"client_id": c, "date": "2026-01-01", "entries.x": {"label": "Verlauf", "text": "Geheim 3"}})),
            revision(inv, hlc(33, b), "70.00", "geheim-v3"),
            up(INVOICE, inv, hlc(34, b), json!({"paid_on": "2026-02-01", "sent_to": "geheim@example.at"})),
            up(INVOICE, late_final, hlc(35, b), json!({"client_id": c, "amount": "60.00", "remarks": "Geheim", "finalized_at": "t", "number": 2016002, "pdf": pdf("geheim-v4")})),
        ];
        let state = settled(&changes);
        let find = |id: RecordId| state.iter().find(|r| r.1 == id.to_string()).unwrap();
        assert!([client, session, late_session, mail, draft].iter().all(|id| find(*id).3));
        assert!(!find(other).3);
        let kept = &find(inv).2;
        assert!(!find(inv).3);
        // The version that was sent still counts (80), the late payment too; everything personal is gone.
        assert_eq!(
            *kept,
            json!({"amount": "80.00", "units": 1, "service": "Psychotherapie", "date": "2016-01-01", "finalized_at": "t", "number": 2016001, "sent_at": "s",
                   "edited_at": "geheim-v2", "paid_on": "2026-02-01", "anonymized": true})
        );
        assert_eq!((find(late_final).3, find(late_final).2["number"].clone()), (false, json!(2016002)));

        // Whatever the order, nothing of the person is left in any table (the bare PDF ids are no data: renamed here).
        let mut rng = Rng(77);
        let mut changes = changes;
        for _ in 0..20 {
            rng.shuffle(&mut changes);
            let (dir, conn) = db();
            let store = Store::new(&conn, b);
            for change in &changes {
                store.apply(change).unwrap();
            }
            store.scrub_queues().unwrap();
            assert!(!crate::blobs::forget_unused(&conn, dir.path()).unwrap());
            let left = all_text(&conn);
            for id in ["v1", "v2", "v3", "v4"] {
                assert!(!left.contains(&format!("key-geheim-{id}")), "{left}");
            }
            let left = left.replace("geheim-v", "");
            assert!(!left.to_lowercase().contains("geheim"), "{left}");
            assert!(!left.contains(&format!("\"client_id\":\"{c}")), "{left}");
            assert!(left.contains("Paul"));
        }
    }

    #[test]
    fn destroying_also_cleans_what_waits_to_be_sent_or_understood() {
        let (_dir, conn) = db();
        let a = DeviceId::new();
        let store = Store::new(&conn, a);
        let (client, other) = (RecordId::new().to_string(), RecordId::new().to_string());
        let (session, inv, moved) = (RecordId::new().to_string(), RecordId::new().to_string(), RecordId::new().to_string());
        let write = |rtype: &str, id: &str, fields: Value| store.write(rtype, id, fields.as_object().unwrap().clone().into_iter().collect()).unwrap();
        write("client", &client, json!({"first_name": "Geheim"}));
        write("client", &other, json!({"first_name": "Paul"}));
        write("session", &session, json!({"client_id": client, "text": "Geheim"}));
        write(INVOICE, &inv, json!({"client_id": client, "remarks": "Geheim", "amount": "90.00", "number": 1, "finalized_at": "t", "pdf": pdf("geheim-p")}));
        // a draft made for the client and then moved to another one
        write(INVOICE, &moved, json!({"client_id": client, "amount": "10.00"}));
        write(INVOICE, &moved, json!({"client_id": other}));
        let mut future = up("client", client.parse().unwrap(), hlc(1, a), json!({"new_field": "Geheim"}));
        future.schema = SCHEMA_VERSION + 1;
        store.apply(&future).unwrap();
        let payload = serde_json::to_string(&[up("session", session.parse().unwrap(), hlc(2, a), json!({"text": "Geheim"}))]).unwrap();
        conn.execute("INSERT INTO sealed (device_seq, envelope, changes, payload) VALUES (1, '', 1, ?1)", [payload]).unwrap();

        store.anonymize_invoice(&inv).unwrap();
        store.delete("session", &session).unwrap();
        store.destroy_client(&client).unwrap();
        let left = all_text(&conn);
        assert!(!left.replace("geheim-p", "").to_lowercase().contains("geheim") && !left.contains("key-geheim"), "{left}");
        assert_eq!(store.unapplied().unwrap(), 0);
        assert_eq!(store.get(INVOICE, &moved).unwrap().unwrap()["client_id"], json!(other), "another client's draft stays");
        // A mail that was on its way when the client was destroyed: its log entry is neither kept nor sent.
        write("mail_log", &RecordId::new().to_string(), json!({"client_id": client, "recipient": "geheim@example.at"}));
        assert!(!all_text(&conn).contains("geheim@"));
        // What goes out gives another device the same state.
        let queued: Vec<Change> = {
            let mut stmt = conn.prepare("SELECT change FROM outbox ORDER BY n").unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
            rows.map(|t| serde_json::from_str(&t.unwrap()).unwrap()).collect()
        };
        let there = settled(&queued);
        let live = |d: &[(String, String, Value, bool)]| d.iter().filter(|r| !r.3).cloned().collect::<Vec<_>>();
        assert_eq!(live(&there), live(&dump(&conn)));
    }

    #[test]
    fn parked_changes_apply_once_the_app_understands_them() {
        let (_dir, conn) = db();
        let store = Store::new(&conn, DeviceId::new());
        let id = RecordId::new();
        // As an app with schema 2 left it.
        for (schema, city) in [(SCHEMA_VERSION, "Wien"), (SCHEMA_VERSION + 1, "Graz")] {
            let mut change = up("client", id, hlc(u64::from(schema), DeviceId::new()), json!({"city": city}));
            change.schema = schema;
            conn.execute("INSERT INTO unapplied (change) VALUES (?1)", [serde_json::to_string(&change).unwrap()]).unwrap();
        }
        store.apply_parked().unwrap();
        assert_eq!(store.get("client", &id.to_string()).unwrap().unwrap()["city"], "Wien");
        assert_eq!(store.unapplied().unwrap(), 1);
    }

    #[test]
    fn local_writes_reach_the_outbox_and_newer_schemas_wait() {
        let (_dir, conn) = db();
        let a = DeviceId::new();
        let store = Store::new(&conn, a);
        let id = RecordId::new().to_string();
        store.write("client", &id, BTreeMap::from([("city".to_string(), json!("Wien"))])).unwrap();
        store.write("client", &id, BTreeMap::new()).unwrap();
        store.delete("client", &id).unwrap();
        assert_eq!(store.pending().unwrap(), 2);
        let first: String = conn.query_row("SELECT change FROM outbox ORDER BY n LIMIT 1", [], |r| r.get(0)).unwrap();
        let first: Change = serde_json::from_str(&first).unwrap();
        assert_eq!(first.fields.keys().collect::<Vec<_>>(), ["city"]);
        assert_eq!(first.hlc.device_id, a);

        let other = RecordId::new();
        let mut future = up("client", other, hlc(1, a), json!({"city": "Wien"}));
        future.schema = SCHEMA_VERSION + 1;
        store.apply(&future).unwrap();
        assert!(store.get("client", &other.to_string()).unwrap().is_none());
        assert_eq!(store.unapplied().unwrap(), 1);

        // The clock never goes back and moves past what it sees.
        let far = Hlc { wall_ms: now_ms() + 3_600_000, counter: 7, device_id: DeviceId::new() };
        assert!(clock_plausible(&far, now_ms()));
        store.observe(&far).unwrap();
        assert!(store.next_hlc().unwrap() > far);

        // More than 24 h ahead is not plausible; a local clock that far ahead of the system clock (the
        // system clock was set back) refuses to stamp new changes instead of writing misleading times.
        let wild = Hlc { wall_ms: now_ms() + MAX_CLOCK_DRIFT_MS + 60_000, counter: 0, device_id: a };
        assert!(!clock_plausible(&wild, now_ms()));
        meta_set(&conn, "clock", &wild.to_string()).unwrap();
        assert_eq!(store.next_hlc().unwrap_err().code, "clock_wrong");
        assert_eq!(store.write("client", &id, BTreeMap::from([("city".to_string(), json!("Graz"))])).unwrap_err().code, "clock_wrong");
    }

    #[test]
    fn final_reports_lock_against_edits_and_plain_deletes_but_yield_to_destroy() {
        let (a, b) = (DeviceId::new(), DeviceId::new());
        let (rep, destroyed_rep) = (RecordId::new(), RecordId::new());
        let mark_destroy = |id, at| Change {
            record_type: REPORT.into(),
            record_id: id,
            op: Op::Delete,
            fields: BTreeMap::from([("destroyed".to_string(), Value::Bool(true))]),
            hlc: at,
            schema: REVISION_SCHEMA,
        };
        let changes = vec![
            up(REPORT, rep, hlc(10, a), json!({"client_id": "c1", "title": "Entwurf", "body": "Alt", "finalized_at": null})),
            up(REPORT, rep, hlc(20, a), json!({"client_id": "c1", "title": "Befund", "body": "Final", "finalized_at": "2026-06-01T10:00:00Z", "pdf": pdf("rep-p1")})),
            up(REPORT, rep, hlc(30, b), json!({"title": "Manipuliert", "body": "Geändert"})),
            del(REPORT, rep, hlc(40, b)),
            up(REPORT, destroyed_rep, hlc(10, a), json!({"client_id": "c1", "title": "Alt", "body": "Geheim", "finalized_at": "2026-06-01T10:00:00Z", "pdf": pdf("rep-p2")})),
            mark_destroy(destroyed_rep, hlc(50, a)),
            up(REPORT, destroyed_rep, hlc(60, b), json!({"body": "Spät"})),
        ];
        let state = settled(&changes);
        let find = |id: RecordId| state.iter().find(|r| r.1 == id.to_string()).unwrap();
        assert!(!find(rep).3, "finalized report survives plain delete");
        assert_eq!(find(rep).2["title"], "Befund");
        assert_eq!(find(rep).2["body"], "Final");
        assert!(find(destroyed_rep).3, "destroyed report stays erased regardless of order");
    }
}
