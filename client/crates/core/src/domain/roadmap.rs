//! Remaining local roadmap items: waitlist, families/couples (`client_group`), custom client fields
//! (`client_field`), manual chronology events (`client_event`), unified `client_chronology`, and `client_notes_text`.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};

use super::appointment::Appointment;
use super::client::{self, load_client, Client};
use super::invoice::Invoice;
use super::reminder::Reminder;
use super::reports::{InsuranceApplication, Report, StatusFinding, TestResult};
use super::session;
use super::settings::{self, MailLog};
use super::{
    load, looks_like_email, new_id, out, patched, store_diff, Ctx, APPOINTMENT, CLIENT, CLIENT_EVENT, CLIENT_FIELD, CLIENT_GROUP,
    INSURANCE_APPLICATION, INVOICE, MAIL_LOG, REMINDER, REPORT, STATUS_FINDING, TEST_RESULT, WAITLIST_ENTRY,
};
use crate::error::{invalid, not_found, Result};
use crate::util::{german_date, is_date, now_iso, sort_key, today};
use crate::Core;

fn null_as_empty<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

// ---- WaitlistEntry ------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WaitlistEntry {
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) first_name: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) last_name: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) phone: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) email: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) insurer: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) note: String,
    pub(crate) priority: u32,
    pub(crate) created_at: String,
}

fn waitlist_entries(ctx: &Ctx) -> Result<Vec<(String, WaitlistEntry)>> {
    let mut all: Vec<(String, WaitlistEntry)> =
        ctx.store.list(WAITLIST_ENTRY)?.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by(|a, b| (a.1.priority, &a.1.created_at, &a.0).cmp(&(b.1.priority, &b.1.created_at, &b.0)));
    Ok(all)
}

pub(crate) fn list_waitlist(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    waitlist_entries(ctx)?.iter().map(|(id, w)| out(id, w)).collect()
}

pub(crate) fn load_waitlist_entry(ctx: &Ctx, id: &str) -> Result<WaitlistEntry> {
    load(ctx.store.get(WAITLIST_ENTRY, id)?.ok_or_else(|| not_found("Dieser Wartelisteneintrag ist nicht (mehr) vorhanden."))?)
}

pub(crate) fn get_waitlist_entry(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    out(id, &load_waitlist_entry(ctx, id)?)
}

pub(crate) fn save_waitlist_entry(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(WAITLIST_ENTRY, id)?.ok_or_else(|| not_found("Dieser Wartelisteneintrag ist nicht (mehr) vorhanden."))?),
        None => None,
    };
    let all = waitlist_entries(ctx)?;
    let next_priority = all.iter().map(|(_, w)| w.priority).max().unwrap_or(0).saturating_add(1);
    let base: WaitlistEntry = match &stored {
        Some(f) => load(f.clone())?,
        None => WaitlistEntry { priority: next_priority, created_at: now_iso(), ..WaitlistEntry::default() },
    };
    let mut w: WaitlistEntry = patched(&base, patch, &["created_at"])?;
    for s in [&mut w.first_name, &mut w.last_name, &mut w.phone, &mut w.email, &mut w.insurer] {
        *s = s.trim().to_string();
    }
    w.note = w.note.replace("\r\n", "\n").trim_end().to_string();
    if w.first_name.is_empty() && w.last_name.is_empty() {
        return invalid("Vorname oder Nachname wird gebraucht.");
    }
    if w.first_name.chars().count() > 100 || w.last_name.chars().count() > 100 {
        return invalid("Name: höchstens 100 Zeichen.");
    }
    if !w.email.is_empty() && !looks_like_email(&w.email) {
        return invalid("E-Mail: bitte eine gültige E-Mail-Adresse eingeben.");
    }
    if w.note.chars().count() > 5000 {
        return invalid("Notiz: höchstens 5000 Zeichen.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, WAITLIST_ENTRY, &id, stored.as_ref(), &w)?;
    out(&id, &w)
}

pub(crate) fn remove_waitlist_entry(ctx: &Ctx, id: &str) -> Result<()> {
    load_waitlist_entry(ctx, id)?;
    ctx.store.delete(WAITLIST_ENTRY, id)
}

pub(crate) fn waitlist_convert(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let w = load_waitlist_entry(ctx, id)?;
    let mut patch = Map::new();
    patch.insert("first_name".into(), json!(w.first_name));
    patch.insert("last_name".into(), json!(w.last_name));
    if !w.phone.is_empty() {
        patch.insert("phone".into(), json!(w.phone));
    }
    if !w.email.is_empty() {
        patch.insert("email".into(), json!(w.email));
    }
    if !w.insurer.is_empty() {
        patch.insert("insurer".into(), json!(w.insurer));
    }
    if !w.note.is_empty() {
        let comment: String = w.note.chars().take(2000).collect();
        patch.insert("comment".into(), json!(comment));
    }
    let client = client::save(ctx, None, &patch)?;
    ctx.store.delete(WAITLIST_ENTRY, id)?;
    Ok(client)
}

pub(crate) fn waitlist_reorder(ctx: &Ctx, ids: &[String]) -> Result<Vec<Map<String, Value>>> {
    let current = waitlist_entries(ctx)?;
    let mut order: Vec<String> = Vec::with_capacity(current.len());
    for wanted in ids {
        if current.iter().any(|(id, _)| id == wanted) && !order.contains(wanted) {
            order.push(wanted.clone());
        }
    }
    for (id, _) in &current {
        if !order.contains(id) {
            order.push(id.clone());
        }
    }
    for (idx, id) in order.iter().enumerate() {
        let prio = idx as u32 + 1;
        if let Some(fields) = ctx.store.get(WAITLIST_ENTRY, id)? {
            let mut w: WaitlistEntry = load(fields.clone())?;
            if w.priority != prio {
                w.priority = prio;
                store_diff(ctx, WAITLIST_ENTRY, id, Some(&fields), &w)?;
            }
        }
    }
    list_waitlist(ctx)
}

// ---- ClientGroup (Families / Couples) -----------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ClientGroup {
    pub(crate) name: String,
    /// `"paar" | "familie" | "gruppe"`.
    pub(crate) kind: String,
    pub(crate) member_ids: Vec<String>,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) note: String,
    pub(crate) created_at: String,
}

impl Default for ClientGroup {
    fn default() -> Self {
        Self { name: String::new(), kind: "paar".into(), member_ids: Vec::new(), note: String::new(), created_at: String::new() }
    }
}

fn group_kind_label(kind: &str) -> &'static str {
    match kind {
        "familie" => "Familie",
        "gruppe" => "Gruppe",
        _ => "Paar",
    }
}

pub(crate) fn group_names(ctx: &Ctx) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for (id, f) in ctx.store.list(CLIENT_GROUP)? {
        if let Some(name) = f.get("name").and_then(Value::as_str) {
            map.insert(id, name.to_string());
        }
    }
    Ok(map)
}

fn all_client_full_names(ctx: &Ctx) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for (id, f) in ctx.store.list(CLIENT)? {
        if let Ok(c) = Client::from_fields(f) {
            map.insert(id, c.full_name());
        }
    }
    Ok(map)
}

fn out_group(id: &str, g: &ClientGroup, clients: &BTreeMap<String, String>) -> Result<Map<String, Value>> {
    let mut map = out(id, g)?;
    let member_ids: Vec<String> = g.member_ids.iter().filter(|cid| clients.contains_key(*cid)).cloned().collect();
    let member_names: Vec<String> = member_ids.iter().filter_map(|cid| clients.get(cid).cloned()).collect();
    map.insert("member_ids".into(), json!(member_ids));
    map.insert("member_names".into(), json!(member_names));
    map.insert("kind_label".into(), json!(group_kind_label(&g.kind)));
    Ok(map)
}

pub(crate) fn list_groups(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let clients = all_client_full_names(ctx)?;
    let mut all: Vec<(String, ClientGroup)> =
        ctx.store.list(CLIENT_GROUP)?.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by_cached_key(|(id, g)| (sort_key(&g.name), id.clone()));
    all.iter().map(|(id, g)| out_group(id, g, &clients)).collect()
}

pub(crate) fn load_group(ctx: &Ctx, id: &str) -> Result<ClientGroup> {
    load(ctx.store.get(CLIENT_GROUP, id)?.ok_or_else(|| not_found("Diese Gruppe gibt es nicht (mehr)."))?)
}

pub(crate) fn get_group(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let clients = all_client_full_names(ctx)?;
    out_group(id, &load_group(ctx, id)?, &clients)
}

pub(crate) fn save_group(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(CLIENT_GROUP, id)?.ok_or_else(|| not_found("Diese Gruppe gibt es nicht (mehr)."))?),
        None => None,
    };
    let base: ClientGroup = match &stored {
        Some(f) => load(f.clone())?,
        None => ClientGroup { created_at: now_iso(), ..ClientGroup::default() },
    };
    let mut g: ClientGroup = patched(&base, patch, &["created_at"])?;
    g.name = g.name.trim().to_string();
    g.kind = g.kind.trim().to_string();
    g.note = g.note.replace("\r\n", "\n").trim_end().to_string();
    if g.name.is_empty() {
        return invalid("Der Name der Gruppe fehlt.");
    }
    if g.name.chars().count() > 150 {
        return invalid("Name: höchstens 150 Zeichen.");
    }
    if !matches!(g.kind.as_str(), "paar" | "familie" | "gruppe") {
        return invalid("Art: Paar, Familie oder Gruppe.");
    }
    if g.note.chars().count() > 5000 {
        return invalid("Notiz: höchstens 5000 Zeichen.");
    }
    let mut unique = Vec::new();
    for cid in g.member_ids {
        let cid = cid.trim().to_string();
        if cid.is_empty() || unique.contains(&cid) {
            continue;
        }
        if ctx.store.get(CLIENT, &cid)?.is_none() {
            return invalid("Ein gewähltes Mitglied gibt es nicht (mehr).");
        }
        unique.push(cid);
    }
    g.member_ids = unique;

    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, CLIENT_GROUP, &id, stored.as_ref(), &g)?;
    let clients = all_client_full_names(ctx)?;
    out_group(&id, &g, &clients)
}

pub(crate) fn remove_group(ctx: &Ctx, id: &str) -> Result<()> {
    load_group(ctx, id)?;
    ctx.store.delete(CLIENT_GROUP, id)
}

/// Removes `client_id` from every `client_group.member_ids` (used on client delete & retention destroy).
pub(crate) fn remove_client_from_groups(ctx: &Ctx, client_id: &str) -> Result<()> {
    for (gid, fields) in ctx.store.list(CLIENT_GROUP)? {
        let mut g: ClientGroup = load(fields.clone())?;
        let before = g.member_ids.len();
        g.member_ids.retain(|m| m != client_id);
        if g.member_ids.len() != before {
            store_diff(ctx, CLIENT_GROUP, &gid, Some(&fields), &g)?;
        }
    }
    Ok(())
}

// ---- ClientField (Custom Client Fields) ---------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ClientField {
    pub(crate) label: String,
    pub(crate) multiline: bool,
    pub(crate) position: u32,
}

pub(crate) fn client_fields(ctx: &Ctx) -> Result<Vec<(String, ClientField)>> {
    let mut all: Vec<(String, ClientField)> =
        ctx.store.list(CLIENT_FIELD)?.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by(|a, b| (a.1.position, &a.0).cmp(&(b.1.position, &b.0)));
    Ok(all)
}

pub(crate) fn list_client_fields(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    client_fields(ctx)?.iter().map(|(id, f)| out(id, f)).collect()
}

pub(crate) fn get_client_field(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let f: ClientField = load(ctx.store.get(CLIENT_FIELD, id)?.ok_or_else(|| not_found("Dieses Feld gibt es nicht (mehr)."))?)?;
    out(id, &f)
}

pub(crate) fn save_client_field(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(CLIENT_FIELD, id)?.ok_or_else(|| not_found("Dieses Feld gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = client_fields(ctx)?;
    let base = match &stored {
        Some(f) => load(f.clone())?,
        None => ClientField { position: all.len() as u32 + 1, ..ClientField::default() },
    };
    let mut next: ClientField = patched(&base, patch, &[])?;
    next.label = next.label.trim().to_string();
    if next.label.is_empty() {
        return invalid("Die Bezeichnung des Feldes fehlt.");
    }
    if next.label.chars().count() > 100 {
        return invalid("Bezeichnung: höchstens 100 Zeichen.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, CLIENT_FIELD, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_client_field(ctx: &Ctx, id: &str) -> Result<()> {
    ctx.store.get(CLIENT_FIELD, id)?.ok_or_else(|| not_found("Dieses Feld gibt es nicht (mehr)."))?;
    ctx.store.delete(CLIENT_FIELD, id)
}

// ---- ClientEvent --------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ClientEvent {
    pub(crate) client_id: String,
    pub(crate) date: String,
    /// `"notiz" | "telefonat" | "mail" | "sonstiges"`.
    pub(crate) kind: String,
    pub(crate) title: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) note: String,
    pub(crate) created_at: String,
}

impl Default for ClientEvent {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            date: String::new(),
            kind: "notiz".into(),
            title: String::new(),
            note: String::new(),
            created_at: String::new(),
        }
    }
}

fn event_kind_label(kind: &str) -> &'static str {
    match kind {
        "telefonat" => "Telefonat",
        "mail" => "E-Mail",
        "sonstiges" => "Sonstiges",
        _ => "Notiz",
    }
}

fn out_event(id: &str, e: &ClientEvent) -> Result<Map<String, Value>> {
    let mut map = out(id, e)?;
    map.insert("kind_label".into(), json!(event_kind_label(&e.kind)));
    Ok(map)
}

pub(crate) fn list_events(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let rows = match client_id {
        Some(cid) => ctx.store.list_of_client(CLIENT_EVENT, cid)?,
        None => ctx.store.list(CLIENT_EVENT)?,
    };
    let mut all: Vec<(String, ClientEvent)> = rows.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by(|a, b| (&b.1.date, &b.1.created_at, &b.0).cmp(&(&a.1.date, &a.1.created_at, &a.0)));
    all.iter().map(|(id, e)| out_event(id, e)).collect()
}

pub(crate) fn load_event(ctx: &Ctx, id: &str) -> Result<ClientEvent> {
    load(ctx.store.get(CLIENT_EVENT, id)?.ok_or_else(|| not_found("Dieser Eintrag ist nicht (mehr) vorhanden."))?)
}

pub(crate) fn get_event(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    out_event(id, &load_event(ctx, id)?)
}

pub(crate) fn save_event(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(CLIENT_EVENT, id)?.ok_or_else(|| not_found("Dieser Eintrag ist nicht (mehr) vorhanden."))?),
        None => None,
    };
    let base: ClientEvent = match &stored {
        Some(f) => load(f.clone())?,
        None => ClientEvent { date: today(), created_at: now_iso(), ..ClientEvent::default() },
    };
    let mut e: ClientEvent = patched(&base, patch, &["created_at"])?;
    e.date = e.date.trim().to_string();
    e.kind = e.kind.trim().to_string();
    e.title = e.title.trim().to_string();
    e.note = e.note.replace("\r\n", "\n").trim_end().to_string();

    if stored.is_some() && e.client_id != base.client_id {
        return invalid("Der Eintrag gehört zu einer anderen Person und lässt sich nicht verschieben.");
    }
    if ctx.store.get(CLIENT, &e.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if !is_date(&e.date) {
        return invalid("Datum: bitte ein gültiges Datum eingeben.");
    }
    if !matches!(e.kind.as_str(), "notiz" | "telefonat" | "mail" | "sonstiges") {
        return invalid("Art: Notiz, Telefonat, E-Mail oder Sonstiges.");
    }
    if e.title.is_empty() {
        return invalid("Der Titel fehlt.");
    }
    if e.title.chars().count() > 200 {
        return invalid("Titel: höchstens 200 Zeichen.");
    }
    if e.note.chars().count() > 10_000 {
        return invalid("Notiz: höchstens 10000 Zeichen.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, CLIENT_EVENT, &id, stored.as_ref(), &e)?;
    out_event(&id, &e)
}

pub(crate) fn remove_event(ctx: &Ctx, id: &str) -> Result<()> {
    load_event(ctx, id)?;
    ctx.store.delete(CLIENT_EVENT, id)
}

// ---- Plain rich-text stripper & client_notes_text -----------------------------------------------------------

/// Strips easyPrax's small HTML markup (`<b>`, `<i>`, `<u>`, `<ul>`, `<ol>`, `<li>`) to plain readable text.
pub(crate) fn strip_rich_html(s: &str) -> String {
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

fn snippet(s: &str, max_chars: usize) -> String {
    let clean = strip_rich_html(s).replace('\n', " ");
    let collapsed = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let cut: String = collapsed.chars().take(max_chars).collect();
        format!("{cut}…")
    }
}

pub(crate) fn client_notes_text(ctx: &Ctx, client_id: &str) -> Result<String> {
    load_client(ctx, client_id)?;
    let kinds = settings::kinds(ctx)?;
    let mut sessions = session::list(ctx, Some(client_id))?;
    sessions.reverse(); // oldest first

    let mut blocks: Vec<String> = Vec::new();
    for s in &sessions {
        let date = german_date(s.get("date").and_then(Value::as_str).unwrap_or(""));
        let kind_name = s
            .get("kind_id")
            .and_then(Value::as_str)
            .and_then(|kid| kinds.iter().find(|(id, _)| id == kid))
            .map(|(_, k)| {
                let first = k.name.lines().next().unwrap_or("").trim();
                if !k.label.trim().is_empty() {
                    k.label.trim().to_string()
                } else if !first.is_empty() {
                    first.to_string()
                } else {
                    "Psychotherapie".into()
                }
            })
            .unwrap_or_else(|| "Psychotherapie".into());
        let mut head = vec![date, kind_name];
        if let Some(m) = s.get("minutes").and_then(Value::as_u64) {
            head.push(format!("{m} Min."));
        }
        let mut lines = vec![format!("=== {} ===", head.join(" · "))];
        if let Some(texts) = s.get("texts").and_then(Value::as_array) {
            for t in texts {
                let raw = t.get("text").and_then(Value::as_str).unwrap_or("");
                let clean = strip_rich_html(raw).trim().to_string();
                if !clean.is_empty() {
                    let label = t.get("label").and_then(Value::as_str).unwrap_or("Notiz");
                    lines.push(format!("{label}:\n{clean}"));
                }
            }
        }
        blocks.push(lines.join("\n"));
    }
    Ok(blocks.join("\n\n"))
}

// ---- Unified Chronology -------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ChronologyItem {
    pub(crate) date: String,
    pub(crate) kind: String,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) ref_type: String,
    pub(crate) ref_id: String,
}

pub(crate) fn client_chronology(ctx: &Ctx, client_id: &str) -> Result<Vec<ChronologyItem>> {
    load_client(ctx, client_id)?;
    let kinds = settings::kinds(ctx)?;
    let mut items: Vec<ChronologyItem> = Vec::new();

    // 1. Sessions
    for s in session::list(ctx, Some(client_id))? {
        let id = s.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let date = s.get("date").and_then(Value::as_str).unwrap_or("").to_string();
        let nr = s.get("nr").and_then(Value::as_u64);
        let kind_name = s
            .get("kind_id")
            .and_then(Value::as_str)
            .and_then(|kid| kinds.iter().find(|(i, _)| i == kid))
            .map(|(_, k)| if !k.label.trim().is_empty() { k.label.trim().to_string() } else { k.name.lines().next().unwrap_or("").trim().to_string() })
            .unwrap_or_default();
        let mut title = match nr {
            Some(n) => format!("Sitzung {n}"),
            None => "Sitzung".into(),
        };
        if !kind_name.is_empty() {
            title.push_str(&format!(" · {kind_name}"));
        }
        let mut detail_parts = Vec::new();
        if let Some(m) = s.get("minutes").and_then(Value::as_u64) {
            detail_parts.push(format!("{m} Min."));
        }
        if let Some(texts) = s.get("texts").and_then(Value::as_array) {
            if let Some(first_text) = texts.iter().filter_map(|t| t.get("text").and_then(Value::as_str)).find(|t| !t.trim().is_empty()) {
                detail_parts.push(snippet(first_text, 120));
            }
        }
        items.push(ChronologyItem {
            date,
            kind: "session".into(),
            title,
            detail: detail_parts.join(" · "),
            ref_type: "session".into(),
            ref_id: id,
        });
    }

    // 2. Invoices
    for (id, fields) in ctx.store.list_of_client(INVOICE, client_id)? {
        let inv: Invoice = load(fields)?;
        let title = if inv.is_storno() {
            match inv.number {
                Some(n) => format!("Stornorechnung {n}"),
                None => "Stornorechnung".into(),
            }
        } else {
            match inv.number {
                Some(n) => format!("Rechnung {n}"),
                None => "Rechnungsentwurf".into(),
            }
        };
        let status = if inv.is_storno() {
            "Storno"
        } else if inv.paid_on.is_some() {
            "bezahlt"
        } else if inv.finalized_at.is_some() {
            "offen"
        } else {
            "Entwurf"
        };
        items.push(ChronologyItem {
            date: inv.date,
            kind: "invoice".into(),
            title,
            detail: format!("{} · {status}", inv.amount.german()),
            ref_type: "invoice".into(),
            ref_id: id,
        });
    }

    // 3. Reminders (Mahnungen)
    for (id, fields) in ctx.store.list_of_client(REMINDER, client_id)? {
        let r: Reminder = load(fields)?;
        let title = easyprax_docs::reminder_title(r.level).to_string();
        let detail = if r.sent_at.is_some() {
            format!("Fällig {} · verschickt", german_date(&r.due_on))
        } else {
            format!("Fällig {}", german_date(&r.due_on))
        };
        items.push(ChronologyItem {
            date: r.date,
            kind: "reminder".into(),
            title,
            detail,
            ref_type: "reminder".into(),
            ref_id: id,
        });
    }

    // 4. Appointments
    for (id, fields) in ctx.store.list_of_client(APPOINTMENT, client_id)? {
        let a: Appointment = load(fields)?;
        let status_de = match a.status.as_str() {
            "done" => "stattgefunden",
            "cancelled" => "abgesagt",
            "no_show" => "nicht erschienen",
            _ => "geplant",
        };
        let title = if a.title.is_empty() {
            format!("Termin {} ({} Min.)", a.start_time, a.minutes)
        } else {
            format!("Termin {} · {}", a.start_time, a.title)
        };
        let place = a.place();
        items.push(ChronologyItem {
            date: a.date,
            kind: "appointment".into(),
            title,
            detail: format!("{place} · {status_de}"),
            ref_type: "appointment".into(),
            ref_id: id,
        });
    }

    // 5. Reports
    for (id, fields) in ctx.store.list_of_client(REPORT, client_id)? {
        let r: Report = load(fields)?;
        items.push(ChronologyItem {
            date: r.date.clone(),
            kind: "report".into(),
            title: r.label(),
            detail: if r.is_final() { "abgeschlossen".into() } else { "Entwurf".into() },
            ref_type: "report".into(),
            ref_id: id,
        });
    }

    // 6. Status Findings
    for (id, fields) in ctx.store.list_of_client(STATUS_FINDING, client_id)? {
        let sf: StatusFinding = load(fields)?;
        items.push(ChronologyItem {
            date: sf.date,
            kind: "status_finding".into(),
            title: "Status psychicus".into(),
            detail: snippet(&sf.text, 140),
            ref_type: "status_finding".into(),
            ref_id: id,
        });
    }

    // 7. Test Results
    for (id, fields) in ctx.store.list_of_client(TEST_RESULT, client_id)? {
        let tr: TestResult = load(fields)?;
        let detail = if !tr.scores.trim().is_empty() {
            snippet(&tr.scores, 120)
        } else {
            snippet(&tr.interpretation, 120)
        };
        items.push(ChronologyItem {
            date: tr.date,
            kind: "test_result".into(),
            title: tr.name,
            detail,
            ref_type: "test_result".into(),
            ref_id: id,
        });
    }

    // 8. Insurance Applications
    for (id, fields) in ctx.store.list_of_client(INSURANCE_APPLICATION, client_id)? {
        let app: InsuranceApplication = load(fields)?;
        let date = [&app.approved_on, &app.rejected_on, &app.submitted_on, &app.period_from]
            .into_iter()
            .find(|d| is_date(d))
            .cloned()
            .unwrap_or_else(|| app.created_at.get(0..10).unwrap_or("").to_string());
        let mut detail = app.status().to_string();
        if let Some(n) = app.approved_sessions {
            detail.push_str(&format!(" · {n} Sitzungen"));
        } else if let Some(n) = app.requested {
            detail.push_str(&format!(" · {n} beantragt"));
        }
        items.push(ChronologyItem {
            date,
            kind: "insurance_application".into(),
            title: format!("{} ({})", app.kind_label(), app.insurer_label()),
            detail,
            ref_type: "insurance_application".into(),
            ref_id: id,
        });
    }

    // 9. Mail Logs
    for (id, fields) in ctx.store.list_of_client(MAIL_LOG, client_id)? {
        let m: MailLog = load(fields)?;
        let date = m.at.get(0..10).unwrap_or(&m.at).to_string();
        let title = if m.subject.trim().is_empty() { format!("E-Mail ({})", m.kind) } else { m.subject };
        let detail = format!("an {} · {}", m.recipient, if m.ok { "gesendet" } else { "fehlgeschlagen" });
        items.push(ChronologyItem {
            date,
            kind: "mail_log".into(),
            title,
            detail,
            ref_type: "mail_log".into(),
            ref_id: id,
        });
    }

    // 10. Manual Client Events
    for (id, fields) in ctx.store.list_of_client(CLIENT_EVENT, client_id)? {
        let ev: ClientEvent = load(fields)?;
        items.push(ChronologyItem {
            date: ev.date,
            kind: ev.kind,
            title: ev.title,
            detail: ev.note,
            ref_type: "client_event".into(),
            ref_id: id,
        });
    }

    // Reverse chronological
    items.sort_by(|a, b| (&b.date, &b.ref_id, &b.ref_type).cmp(&(&a.date, &a.ref_id, &a.ref_type)));
    Ok(items)
}

// ---- Core command wrappers ----------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
pub(crate) struct IdArg {
    pub(crate) id: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ReorderArgs {
    #[serde(default)]
    pub(crate) ids: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ClientIdArg {
    pub(crate) client_id: String,
}

impl Core {
    pub(crate) fn waitlist_convert(&self, args: &IdArg) -> Result<Value> {
        self.write(|ctx| Ok(Value::Object(waitlist_convert(ctx, &args.id)?)))
    }

    pub(crate) fn waitlist_reorder(&self, args: &ReorderArgs) -> Result<Value> {
        self.write(|ctx| Ok(Value::Array(waitlist_reorder(ctx, &args.ids)?.into_iter().map(Value::Object).collect())))
    }

    pub(crate) fn client_chronology(&self, args: &ClientIdArg) -> Result<Value> {
        let items = self.read(|ctx| client_chronology(ctx, &args.client_id))?;
        Ok(json!({ "items": items }))
    }

    pub(crate) fn client_notes_text(&self, args: &ClientIdArg) -> Result<Value> {
        let text = self.read(|ctx| client_notes_text(ctx, &args.client_id))?;
        Ok(json!({ "text": text }))
    }
}
