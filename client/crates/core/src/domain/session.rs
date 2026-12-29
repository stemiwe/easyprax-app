//! Session notes: one text per session field. In the store every entry is its own field
//! (`entries.<field id>`), so two devices writing different boxes of the same session both keep their text.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::settings::{self, SessionField};
use super::{load, new_id, out, patched, to_fields, Ctx, CLIENT, CLIENT_GROUP, INVOICE, SESSION};
use crate::error::{invalid, not_found, Result};
use crate::store::Fields;
use crate::util::{is_date, now_iso, today, Units};

const ENTRY_PREFIX: &str = "entries.";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Session {
    pub(crate) client_id: String,
    pub(crate) date: String,
    pub(crate) minutes: Option<u32>,
    /// Units (Einheiten, up to two decimals) chosen from the session durations; older sessions have only minutes.
    pub(crate) units: Option<Units>,
    pub(crate) kind_id: Option<String>,
    /// "zählt als Behandlung" of this session (Stefan 2026-12-08: prefilled from the kind, editable per session).
    /// None (older sessions, imports) = the kind's flag, see [`Flags::of`].
    pub(crate) counts: Option<bool>,
    /// "zählt als Sitzung" of this session; None = the kind's flag.
    pub(crate) counts_session: Option<bool>,
    /// Attached files (stored blob references with key); the UI sees `{id, size, mime, name}`.
    pub(crate) files: Vec<Value>,
    /// Linked calendar appointment (optional, set when created from Kalender → "Sitzung dokumentieren").
    pub(crate) appointment_id: Option<String>,
    /// Linked family / couple / group (optional).
    pub(crate) group_id: Option<String>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Entry {
    pub(crate) label: String,
    pub(crate) text: String,
}

type Entries = BTreeMap<String, Entry>;

fn split(mut fields: Fields) -> Result<(Session, Entries)> {
    let mut entries = Entries::new();
    let names: Vec<String> = fields.keys().filter(|k| k.starts_with(ENTRY_PREFIX)).cloned().collect();
    for name in names {
        if let Some(value) = fields.remove(&name) {
            let entry: Entry = serde_json::from_value(value).unwrap_or_default();
            entries.insert(name[ENTRY_PREFIX.len()..].to_string(), entry);
        }
    }
    Ok((load(fields)?, entries))
}

pub(crate) fn load_session(ctx: &Ctx, id: &str) -> Result<Session> {
    Ok(split(ctx.store.get(SESSION, id)?.ok_or_else(|| not_found("Diese Sitzung gibt es nicht (mehr)."))?)?.0)
}

/// The kinds' counting flags: kind id → ("zählt als Behandlung", "zählt als Sitzung").
pub(crate) struct Flags(BTreeMap<String, (bool, bool)>);

impl Flags {
    pub(crate) fn load(ctx: &Ctx) -> Result<Self> {
        Ok(Self(settings::kinds(ctx)?.into_iter().map(|(id, k)| (id, (k.counts, k.counts_session))).collect()))
    }

    /// ("zählt als Behandlung", "zählt als Sitzung") of a session: its own values, else its kind's; a session
    /// without a kind (or with one that no longer exists) counts both ways.
    pub(crate) fn of(&self, kind_id: Option<&str>, counts: Option<bool>, counts_session: Option<bool>) -> (bool, bool) {
        let (kind_counts, kind_sitting) = kind_id.and_then(|k| self.0.get(k).copied()).unwrap_or((true, true));
        (counts.unwrap_or(kind_counts), counts_session.unwrap_or(kind_sitting))
    }

    fn has(&self, kind_id: &str) -> bool {
        self.0.contains_key(kind_id)
    }
}

/// What the computed fields of many sessions need, read once.
struct SessionView {
    fields: Vec<(String, SessionField)>,
    kinds: Flags,
    /// kind id → one-letter key (`SessionKind.key`)
    kind_keys: BTreeMap<String, String>,
    /// session id → id of the invoice made from it
    invoices: BTreeMap<String, String>,
    /// (client id, date) → an invoice without a session link (imported ones), matched to the session of that day
    by_day: BTreeMap<(String, String), String>,
    minutes_per_unit: u32,
    /// session id → running number within its client
    numbers: BTreeMap<String, u32>,
    /// session id → running number over all sessions of the practice
    overall: BTreeMap<String, u32>,
    /// client_group id → group name
    groups: BTreeMap<String, String>,
}

/// Units of a session: as chosen, else whole units from the minutes (round half up, at least one).
pub(crate) fn units_of(session: &Session, minutes_per_unit: u32) -> Option<Units> {
    session.units.or_else(|| units_from_minutes(session.minutes, minutes_per_unit))
}

/// Whole units from minutes (round half up, at least one); none without minutes.
pub(crate) fn units_from_minutes(minutes: Option<u32>, minutes_per_unit: u32) -> Option<Units> {
    let per = minutes_per_unit.max(1);
    minutes.filter(|m| *m > 0).map(|m| Units::whole(((2 * m + per) / (2 * per)).max(1)))
}

impl SessionView {
    fn load(ctx: &Ctx) -> Result<Self> {
        let all_kinds = settings::kinds(ctx)?;
        let kind_keys = all_kinds.iter().map(|(id, k)| (id.clone(), k.key.clone())).collect();
        let kinds = Flags(all_kinds.into_iter().map(|(id, k)| (id, (k.counts, k.counts_session))).collect());
        Ok(Self {
            fields: settings::fields(ctx)?,
            kinds,
            kind_keys,
            invoices: invoice_of_sessions(ctx)?,
            by_day: invoices_without_session(ctx)?,
            minutes_per_unit: super::practice::load_practice(ctx)?.minutes_per_unit,
            numbers: numbers(ctx)?,
            overall: overall_numbers(ctx)?,
            groups: super::roadmap::group_names(ctx)?,
        })
    }

    fn out(&self, id: &str, session: &Session, entries: &Entries) -> Result<Map<String, Value>> {
        let mut map = out(id, session)?;
        map.insert("files".into(), super::files_out(&session.files));
        let valid_kind = session.kind_id.as_ref().filter(|k| self.kinds.has(k));
        map.insert("kind_id".into(), json!(valid_kind));
        map.insert("kind_key".into(), json!(valid_kind.and_then(|k| self.kind_keys.get(k))));
        let group_id = session.group_id.as_ref().filter(|g| self.groups.contains_key(*g));
        map.insert("group_id".into(), json!(group_id));
        map.insert("group_name".into(), json!(group_id.and_then(|g| self.groups.get(g))));
        // The values in force: the session's own, else its kind's (older sessions).
        let (counts, sitting) = self.kinds.of(session.kind_id.as_deref(), session.counts, session.counts_session);
        map.insert("counts".into(), json!(counts));
        map.insert("counts_session".into(), json!(sitting));
        map.insert("entries".into(), serde_json::to_value(entries)?);
        let invoice = self.invoices.get(id).or_else(|| self.by_day.get(&(session.client_id.clone(), session.date.clone())));
        map.insert("invoice_id".into(), json!(invoice));
        map.insert("units".into(), json!(units_of(session, self.minutes_per_unit)));
        map.insert("nr".into(), json!(self.numbers.get(id)));
        map.insert("total_nr".into(), json!(self.overall.get(id)));
        // Required fields left empty: the session is not fully documented yet.
        let missing: Vec<&String> = self
            .fields
            .iter()
            .filter(|(field_id, field)| field.required && entries.get(field_id).is_none_or(|e| e.text.trim().is_empty()))
            .map(|(field_id, _)| field_id)
            .collect();
        map.insert("missing_fields".into(), json!(missing));
        // Current fields in order, then texts of fields deleted since (under the heading they were saved with).
        let mut rest = entries.clone();
        let mut texts = Vec::new();
        for (field_id, field) in &self.fields {
            let text = rest.remove(field_id).map(|e| e.text).unwrap_or_default();
            texts.push(json!({"label": field.label, "text": text}));
        }
        texts.extend(rest.values().filter(|e| !e.text.is_empty()).map(|e| json!({"label": e.label, "text": e.text})));
        map.insert("texts".into(), Value::Array(texts));
        Ok(map)
    }
}

/// session id → the live invoice made from it.
pub(crate) fn invoice_of_sessions(ctx: &Ctx) -> Result<BTreeMap<String, String>> {
    let mut stmt = ctx.conn().prepare(
        "SELECT json_extract(fields, '$.session_id'), id FROM records
         WHERE type = ?1 AND deleted_hlc IS NULL AND json_extract(fields, '$.session_id') IS NOT NULL ORDER BY id",
    )?;
    let mut out = BTreeMap::new();
    for row in stmt.query_map([INVOICE], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (session, invoice) = row?;
        out.entry(session).or_insert(invoice);
    }
    Ok(out)
}

/// (client id, date) → the first invoice of that client and day that is not linked to a session.
fn invoices_without_session(ctx: &Ctx) -> Result<BTreeMap<(String, String), String>> {
    let mut stmt = ctx.conn().prepare(
        "SELECT json_extract(fields, '$.client_id'), json_extract(fields, '$.date'), id FROM records
         WHERE type = ?1 AND deleted_hlc IS NULL AND json_extract(fields, '$.session_id') IS NULL ORDER BY id",
    )?;
    let mut out = BTreeMap::new();
    for row in stmt.query_map([INVOICE], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?)))? {
        if let (Some(client), Some(date), id) = row? {
            out.entry((client, date)).or_insert(id);
        }
    }
    Ok(out)
}

/// session id → its running number ("Nr.") within its client: 1 for the first counting sitting, ordered by date,
/// then creation time, then id. Sessions with `counts_session == false` are omitted (no number).
/// Computed, never stored, so it needs no coordination between devices (Stefan 2026-12-08).
pub(crate) fn numbers(ctx: &Ctx) -> Result<BTreeMap<String, u32>> {
    let flags = Flags::load(ctx)?;
    let mut stmt = ctx.conn().prepare(
        "SELECT id, json_extract(fields, '$.client_id'), json_extract(fields, '$.date'), json_extract(fields, '$.created_at'),
                json_extract(fields, '$.kind_id'), json_extract(fields, '$.counts_session')
         FROM records WHERE type = ?1 AND deleted_hlc IS NULL",
    )?;
    let mut rows: Vec<(String, String, String, String)> = Vec::new();
    for row in stmt.query_map([SESSION], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<i64>>(5)?.map(|v| v != 0),
        ))
    })? {
        let (id, client, date, created, kind_id, own_sitting) = row?;
        if flags.of(kind_id.as_deref(), None, own_sitting).1 {
            rows.push((client.unwrap_or_default(), date.unwrap_or_default(), created.unwrap_or_default(), id));
        }
    }
    rows.sort();
    let mut out = BTreeMap::new();
    let mut last_client: Option<String> = None;
    let mut n = 0;
    for (client, _, _, id) in rows {
        if last_client.as_ref() != Some(&client) {
            last_client = Some(client);
            n = 0;
        }
        n += 1;
        out.insert(id, n);
    }
    Ok(out)
}

/// session id → running number over ALL counting sittings ("Lfd. Nr." of the list): oldest = 1, ordered by date,
/// then creation time, then id. Sessions with `counts_session == false` are omitted. Computed, never stored (Stefan 2026-12-08).
pub(crate) fn overall_numbers(ctx: &Ctx) -> Result<BTreeMap<String, u32>> {
    let flags = Flags::load(ctx)?;
    let mut stmt = ctx.conn().prepare(
        "SELECT json_extract(fields, '$.date'), json_extract(fields, '$.created_at'), id,
                json_extract(fields, '$.kind_id'), json_extract(fields, '$.counts_session')
         FROM records WHERE type = ?1 AND deleted_hlc IS NULL",
    )?;
    let mut rows: Vec<(String, String, String)> = Vec::new();
    for row in stmt.query_map([SESSION], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?.map(|v| v != 0),
        ))
    })? {
        let (date, created, id, kind_id, own_sitting) = row?;
        if flags.of(kind_id.as_deref(), None, own_sitting).1 {
            rows.push((date.unwrap_or_default(), created.unwrap_or_default(), id));
        }
    }
    rows.sort();
    Ok(rows.into_iter().enumerate().map(|(n, (_, _, id))| (id, n as u32 + 1)).collect())
}

pub(crate) fn get(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let (session, entries) = split(ctx.store.get(SESSION, id)?.ok_or_else(|| not_found("Diese Sitzung gibt es nicht (mehr)."))?)?;
    SessionView::load(ctx)?.out(id, &session, &entries)
}

/// Newest first.
pub(crate) fn list(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let view = SessionView::load(ctx)?;
    let rows = match client_id {
        Some(client) => ctx.store.list_of_client(SESSION, client)?,
        None => ctx.store.list(SESSION)?,
    };
    let mut all = Vec::new();
    for (id, f) in rows {
        let (session, entries) = split(f)?;
        all.push((id, session, entries));
    }
    all.sort_by(|a, b| (&b.1.date, &b.0).cmp(&(&a.1.date, &a.0)));
    all.iter().map(|(id, s, e)| view.out(id, s, e)).collect()
}

pub(crate) fn save(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(SESSION, id)?.ok_or_else(|| not_found("Diese Sitzung gibt es nicht (mehr)."))?),
        None => None,
    };
    let now = now_iso();
    let (base, mut entries) = match &stored {
        Some(f) => split(f.clone())?,
        None => (Session { date: today(), created_at: now.clone(), ..Session::default() }, Entries::new()),
    };
    let mut s: Session = patched(&base, patch, &["created_at", "updated_at", "files"])?;
    if let Some(wanted) = patch.get("files") {
        s.files = super::files_in(ctx, &base.files, wanted)?;
    }
    if stored.is_some() && s.client_id != base.client_id {
        return invalid("Die Sitzung gehört zu einer anderen Person und lässt sich nicht verschieben.");
    }
    if ctx.store.get(CLIENT, &s.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if !is_date(&s.date) {
        return invalid("Datum: bitte ein Datum eingeben.");
    }
    if s.minutes.is_some_and(|m| m == 0 || m > 24 * 60) {
        return invalid("Dauer: bitte die Minuten als Zahl über 0 eingeben (oder leer lassen).");
    }
    if s.units.is_some_and(|u| !u.within(1, 9999)) {
        return invalid("Einheiten: bitte eine Zahl von 0,01 bis 99,99 eingeben (oder leer lassen).");
    }
    // Units without minutes (e.g. imported): the minutes of that duration, else units × minutes per unit.
    if let (Some(units), None) = (s.units, s.minutes) {
        s.minutes = Some(match settings::duration_of(ctx, units)? {
            Some(d) => d.minutes,
            None => units.times_minutes(super::practice::load_practice(ctx)?.minutes_per_unit).max(1),
        });
    }
    if let Some(kind) = &s.kind_id {
        if ctx.store.get(super::SESSION_KIND, kind)?.is_none() {
            s.kind_id = None;
        }
    }
    s.group_id = s.group_id.take().map(|g| g.trim().to_string()).filter(|g| !g.is_empty());
    if let Some(gid) = &s.group_id {
        if ctx.store.get(CLIENT_GROUP, gid)?.is_none() {
            s.group_id = None;
        }
    }
    // The heading is a snapshot of the field's label at saving time; texts of deleted fields are kept.
    if let Some(Value::Object(typed)) = patch.get("entries") {
        let fields = settings::fields(ctx)?;
        for (field_id, value) in typed {
            if let Some((_, field)) = fields.iter().find(|(id, _)| id == field_id) {
                let text = value.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                entries.insert(field_id.clone(), Entry { label: field.label.clone(), text });
            }
        }
    } else if patch.get("entries").is_some_and(|e| !e.is_null()) {
        return invalid("Ungültige Eingabe (Sitzungstexte).");
    }

    let mut next = to_fields(&s)?;
    for (field_id, entry) in &entries {
        next.insert(format!("{ENTRY_PREFIX}{field_id}"), serde_json::to_value(entry)?);
    }
    let mut changed = super::diff(stored.as_ref(), &next);
    if stored.is_none() || !changed.is_empty() {
        s.updated_at = now.clone();
        changed.insert("updated_at".into(), json!(now));
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    ctx.store.write(SESSION, &id, changed)?;
    SessionView::load(ctx)?.out(&id, &s, &entries)
}

pub(crate) fn remove(ctx: &Ctx, id: &str) -> Result<()> {
    load_session(ctx, id)?;
    // A draft made from the session lets go of it; a final invoice keeps the (now dangling) id, which the
    // output shows as null.
    for (invoice, fields) in ctx.store.list(INVOICE)? {
        let from_this = fields.get("session_id").and_then(Value::as_str) == Some(id);
        let is_final = fields.get("finalized_at").is_some_and(|v| !v.is_null());
        if from_this && !is_final {
            ctx.store.write(INVOICE, &invoice, [("session_id".to_string(), Value::Null)].into())?;
        }
    }
    ctx.store.delete(SESSION, id)
}
