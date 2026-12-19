//! Supervisions (optional module "Supervisionen", Stefan 2026-12-17): who supervised, when, how many hours, and
//! optionally which session it was about. The hours feed the counter on the dashboard.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{load, new_id, out, patched, store_diff, Ctx, CLIENT, SESSION, SUPERVISION};
use crate::error::{invalid, not_found, Result};
use crate::util::{is_date, now_iso, today, Units};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Supervision {
    /// "Supervisor:in", free text.
    pub(crate) supervisor: String,
    pub(crate) date: String,
    /// Hours with up to two decimals; the default is one hour.
    pub(crate) hours: Units,
    /// The session it belongs to; optional. A session deleted later does not break the supervision: it simply shows
    /// no session any more (see [`view`]).
    pub(crate) session_id: Option<String>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

impl Default for Supervision {
    fn default() -> Self {
        Self { supervisor: String::new(), date: String::new(), hours: Units::whole(1), session_id: None, created_at: String::new(), updated_at: String::new() }
    }
}

/// Largest value for one supervision (a day has 24 hours).
const MAX_HOURS: u32 = 2400;

fn load_one(ctx: &Ctx, id: &str) -> Result<Supervision> {
    load(ctx.store.get(SUPERVISION, id)?.ok_or_else(|| not_found("Diese Supervision gibt es nicht (mehr)."))?)
}

/// The record for the UI, plus the session's date and the client's name; a session that no longer exists reads as none.
fn view(ctx: &Ctx, id: &str, s: &Supervision) -> Result<Map<String, Value>> {
    let mut map = out(id, s)?;
    let session = match &s.session_id {
        Some(sid) => ctx.store.get(SESSION, sid)?,
        None => None,
    };
    let mut session_id = Value::Null;
    let (mut date, mut client_id, mut client_name) = (Value::Null, Value::Null, Value::Null);
    if let (Some(sid), Some(f)) = (&s.session_id, &session) {
        session_id = json!(sid);
        date = f.get("date").cloned().unwrap_or(Value::Null);
        if let Some(cid) = f.get("client_id").and_then(Value::as_str) {
            client_id = json!(cid);
            if let Some(c) = ctx.store.get(CLIENT, cid)? {
                let name = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                client_name = json!(format!("{} {}", name("last_name"), name("first_name")).trim());
            }
        }
    }
    map.insert("session_id".into(), session_id);
    map.insert("session_date".into(), date);
    map.insert("client_id".into(), client_id);
    map.insert("client_name".into(), client_name);
    Ok(map)
}

pub(crate) fn get(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    view(ctx, id, &load_one(ctx, id)?)
}

/// Newest first.
pub(crate) fn list(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(SUPERVISION)? {
        all.push((id, load::<Supervision>(f)?));
    }
    all.sort_by(|a, b| (&b.1.date, &b.0).cmp(&(&a.1.date, &a.0)));
    all.iter().map(|(id, s)| view(ctx, id, s)).collect()
}

pub(crate) fn save(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(SUPERVISION, id)?.ok_or_else(|| not_found("Diese Supervision gibt es nicht (mehr)."))?),
        None => None,
    };
    let now = now_iso();
    let base = match &stored {
        Some(f) => load(f.clone())?,
        None => Supervision { date: today(), created_at: now.clone(), ..Supervision::default() },
    };
    let mut s: Supervision = patched(&base, patch, &["created_at", "updated_at"])?;
    s.supervisor = s.supervisor.trim().to_string();
    if s.supervisor.is_empty() {
        return invalid("Supervisor:in: bitte einen Namen eingeben.");
    }
    if s.supervisor.chars().count() > 200 {
        return invalid("Supervisor:in: höchstens 200 Zeichen.");
    }
    if !is_date(&s.date) {
        return invalid("Datum: bitte ein Datum eingeben.");
    }
    if !s.hours.within(1, MAX_HOURS) {
        return invalid("Stunden: bitte eine Zahl von 0,01 bis 24 eingeben (höchstens zwei Nachkommastellen).");
    }
    s.session_id = s.session_id.filter(|sid| !sid.is_empty());
    // A session is checked when it is chosen; one that is kept unchanged may have been deleted since.
    if s.session_id != base.session_id {
        if let Some(sid) = &s.session_id {
            if ctx.store.get(SESSION, sid)?.is_none() {
                return invalid("Diese Sitzung gibt es nicht (mehr).");
            }
        }
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    let mut next = s.clone();
    if stored.is_none() || diff_exists(stored.as_ref(), &next)? {
        next.updated_at = now;
    }
    store_diff(ctx, SUPERVISION, &id, stored.as_ref(), &next)?;
    view(ctx, &id, &next)
}

fn diff_exists(old: Option<&crate::store::Fields>, new: &Supervision) -> Result<bool> {
    Ok(!super::diff(old, &super::to_fields(new)?).is_empty())
}

pub(crate) fn remove(ctx: &Ctx, id: &str) -> Result<()> {
    load_one(ctx, id)?;
    ctx.store.delete(SUPERVISION, id)
}
