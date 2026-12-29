//! Appointments (Kalender, `docs/plan-promised-features.md` §4).
//!
//! Wall-clock date + start_time (`HH:MM`) + minutes in Vienna local time so weekly series keep
//! their wall-clock time across summer-time transitions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::client::Client;
use super::practice::load_practice;
use super::{load, new_id, out, patched, store_diff, Ctx, APPOINTMENT, CLIENT, CLIENT_GROUP, SESSION};
use crate::error::{invalid, not_found, Result};
use crate::util::{add_days, is_date, now_iso, parse_date};

/// Most appointments created in one recurring series (two years of weekly appointments).
pub(crate) const MAX_SERIES: usize = 104;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Appointment {
    pub(crate) client_id: Option<String>,
    pub(crate) title: String,
    /// Wall-clock date `"YYYY-MM-DD"`.
    pub(crate) date: String,
    /// Wall-clock start time `"HH:MM"`.
    pub(crate) start_time: String,
    pub(crate) minutes: u32,
    /// `"praxis"` | `"online"` | `"other"`.
    pub(crate) location: String,
    pub(crate) location_text: String,
    /// `"planned"` | `"done"` | `"cancelled"` | `"no_show"`.
    pub(crate) status: String,
    /// Optional family / couple / group id.
    pub(crate) group_id: Option<String>,
    /// Internal note (never exported to ICS or mailed).
    pub(crate) note: String,
    pub(crate) series_id: Option<String>,
    pub(crate) series_interval_weeks: Option<u32>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

impl Default for Appointment {
    fn default() -> Self {
        Self {
            client_id: None,
            title: String::new(),
            date: String::new(),
            start_time: "09:00".into(),
            minutes: 50,
            location: "praxis".into(),
            location_text: String::new(),
            status: "planned".into(),
            group_id: None,
            note: String::new(),
            series_id: None,
            series_interval_weeks: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }
}

/// Parses `"HH:MM"` into minutes after midnight.
pub(crate) fn parse_hhmm(text: &str) -> Option<u32> {
    let t = text.trim();
    if t.len() != 5 {
        return None;
    }
    let (h, m) = t.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub(crate) fn format_hhmm(total_minutes: u32) -> String {
    let m = total_minutes % (24 * 60);
    format!("{:02}:{:02}", m / 60, m % 60)
}

impl Appointment {
    pub(crate) fn start_minute(&self) -> u32 {
        parse_hhmm(&self.start_time).unwrap_or(0)
    }

    pub(crate) fn end_minute(&self) -> u32 {
        self.start_minute().saturating_add(self.minutes)
    }

    pub(crate) fn end_time(&self) -> String {
        format_hhmm(self.end_minute())
    }

    pub(crate) fn place(&self) -> String {
        match self.location.as_str() {
            "online" => {
                if self.location_text.trim().is_empty() {
                    "Online (Videotermin)".into()
                } else {
                    self.location_text.trim().to_string()
                }
            }
            "other" => self.location_text.trim().to_string(),
            _ => {
                if self.location_text.trim().is_empty() {
                    "Praxis".into()
                } else {
                    self.location_text.trim().to_string()
                }
            }
        }
    }
}

pub(crate) fn load_appointment(ctx: &Ctx, id: &str) -> Result<Appointment> {
    let fields = ctx.store.get(APPOINTMENT, id)?.ok_or_else(|| not_found("Dieser Termin ist nicht (mehr) vorhanden."))?;
    load(fields)
}

struct AppointmentView {
    /// client_id -> (display_name, kuerzel)
    clients: BTreeMap<String, (String, String)>,
    /// client_group id -> group name
    groups: BTreeMap<String, String>,
    /// all live appointments for overlap checks: (id, date, start_min, end_min, inactive)
    slots: Vec<(String, String, u32, u32, bool)>,
    /// appointment_id -> session_id (explicit link)
    by_appointment: BTreeMap<String, String>,
    /// (client_id, date) -> session_id (fallback match)
    by_client_day: BTreeMap<(String, String), String>,
}

impl AppointmentView {
    fn load(ctx: &Ctx) -> Result<Self> {
        let mut clients = BTreeMap::new();
        for (id, f) in ctx.store.list(CLIENT)? {
            if let Ok(c) = Client::from_fields(f) {
                let name = format!("{} {}", c.last_name, c.first_name).trim().to_string();
                clients.insert(id, (name, c.short()));
            }
        }
        let mut slots = Vec::new();
        for (id, f) in ctx.store.list(APPOINTMENT)? {
            if let Ok(a) = load::<Appointment>(f) {
                let inactive = matches!(a.status.as_str(), "cancelled" | "no_show");
                slots.push((id, a.date.clone(), a.start_minute(), a.end_minute(), inactive));
            }
        }
        let groups = super::roadmap::group_names(ctx)?;
        let mut by_appointment = BTreeMap::new();
        let mut by_client_day = BTreeMap::new();
        let mut stmt = ctx.conn().prepare(
            "SELECT id, json_extract(fields, '$.client_id'), json_extract(fields, '$.date'), json_extract(fields, '$.appointment_id')
             FROM records WHERE type = ?1 AND deleted_hlc IS NULL",
        )?;
        for row in stmt.query_map([SESSION], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?))
        })? {
            let (sid, cid, date, aid) = row?;
            if let Some(aid) = aid.filter(|s| !s.is_empty()) {
                by_appointment.entry(aid).or_insert_with(|| sid.clone());
            }
            if let (Some(cid), Some(date)) = (cid.filter(|s| !s.is_empty()), date.filter(|s| !s.is_empty())) {
                by_client_day.entry((cid, date)).or_insert(sid);
            }
        }
        Ok(Self { clients, groups, slots, by_appointment, by_client_day })
    }

    fn out(&self, id: &str, a: &Appointment) -> Result<Map<String, Value>> {
        let mut map = out(id, a)?;
        let (client_name, client_kuerzel) = a
            .client_id
            .as_deref()
            .and_then(|cid| self.clients.get(cid))
            .cloned()
            .unwrap_or_default();
        let group_id = a.group_id.as_ref().filter(|g| self.groups.contains_key(*g));
        let group_name = group_id.and_then(|g| self.groups.get(g)).cloned();
        let label = if !client_name.is_empty() {
            if a.title.is_empty() { client_name.clone() } else { format!("{client_name} – {}", a.title) }
        } else if let Some(ref gname) = group_name {
            if a.title.is_empty() { gname.clone() } else { format!("{gname} – {}", a.title) }
        } else if !a.title.is_empty() {
            a.title.clone()
        } else {
            "Termin".into()
        };
        let overlaps: Vec<String> = if matches!(a.status.as_str(), "cancelled" | "no_show") {
            Vec::new()
        } else {
            let (s, e) = (a.start_minute(), a.end_minute());
            self.slots
                .iter()
                .filter(|(oid, odate, os, oe, inactive)| !inactive && oid != id && odate == &a.date && *os < e && *oe > s)
                .map(|(oid, ..)| oid.clone())
                .collect()
        };
        let session_id = self
            .by_appointment
            .get(id)
            .cloned()
            .or_else(|| a.client_id.as_ref().and_then(|cid| self.by_client_day.get(&(cid.clone(), a.date.clone())).cloned()));
        map.insert("end_time".into(), json!(a.end_time()));
        map.insert("client_name".into(), json!(client_name));
        map.insert("client_kuerzel".into(), json!(client_kuerzel));
        map.insert("group_id".into(), json!(group_id));
        map.insert("group_name".into(), json!(group_name));
        map.insert("label".into(), json!(label));
        map.insert("place".into(), json!(a.place()));
        map.insert("overlaps".into(), json!(overlaps));
        map.insert("session_id".into(), json!(session_id));
        Ok(map)
    }
}

fn validate(ctx: &Ctx, a: &mut Appointment) -> Result<()> {
    a.client_id = a.client_id.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    a.group_id = a.group_id.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    a.title = a.title.trim().to_string();
    a.date = a.date.trim().to_string();
    a.start_time = a.start_time.trim().to_string();
    a.location = a.location.trim().to_string();
    a.location_text = a.location_text.trim().to_string();
    a.status = a.status.trim().to_string();
    a.note = a.note.replace("\r\n", "\n").trim_end().to_string();

    if !is_date(&a.date) {
        return invalid("Datum: bitte ein gültiges Datum eingeben.");
    }
    if parse_hhmm(&a.start_time).is_none() {
        return invalid("Uhrzeit: bitte im Format HH:MM eingeben (z. B. 09:00).");
    }
    if a.minutes < 5 || a.minutes > 1440 {
        return invalid("Dauer: 5 bis 1440 Minuten.");
    }
    if !matches!(a.location.as_str(), "praxis" | "online" | "other") {
        return invalid("Ort: Praxis, Online oder Anderer Ort.");
    }
    if !matches!(a.status.as_str(), "planned" | "done" | "cancelled" | "no_show") {
        return invalid("Status: geplant, stattgefunden, nicht erschienen oder abgesagt.");
    }
    if a.title.chars().count() > 200 {
        return invalid("Titel: höchstens 200 Zeichen.");
    }
    if a.location_text.chars().count() > 200 {
        return invalid("Ortsangabe: höchstens 200 Zeichen.");
    }
    if a.note.chars().count() > 2000 {
        return invalid("Notiz: höchstens 2000 Zeichen.");
    }
    if let Some(gid) = &a.group_id {
        if ctx.store.get(CLIENT_GROUP, gid)?.is_none() {
            return invalid("Die gewählte Gruppe gibt es nicht (mehr).");
        }
    }
    if let Some(cid) = &a.client_id {
        if ctx.store.get(CLIENT, cid)?.is_none() {
            return invalid("Die gewählte Person gibt es nicht (mehr).");
        }
    } else if a.title.is_empty() && a.group_id.is_none() {
        return invalid("Bitte eine Person, eine Gruppe oder einen Titel für den Termin angeben.");
    }
    Ok(())
}

pub(crate) fn list(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let view = AppointmentView::load(ctx)?;
    let rows = match client_id {
        Some(cid) => ctx.store.list_of_client(APPOINTMENT, cid)?,
        None => ctx.store.list(APPOINTMENT)?,
    };
    let mut items: Vec<(String, Appointment)> = rows.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    items.sort_by(|(id1, a1), (id2, a2)| (a1.date.as_str(), a1.start_time.as_str(), id1.as_str()).cmp(&(a2.date.as_str(), a2.start_time.as_str(), id2.as_str())));
    items.iter().map(|(id, a)| view.out(id, a)).collect()
}

pub(crate) fn get(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let a = load_appointment(ctx, id)?;
    AppointmentView::load(ctx)?.out(id, &a)
}

pub(crate) fn save(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(APPOINTMENT, id)?.ok_or_else(|| not_found("Dieser Termin ist nicht (mehr) vorhanden."))?),
        None => None,
    };
    let now = now_iso();
    let base: Appointment = match &stored {
        Some(f) => load(f.clone())?,
        None => {
            let practice = load_practice(ctx)?;
            Appointment { minutes: practice.minutes_per_unit.max(5), created_at: now.clone(), ..Appointment::default() }
        }
    };
    let mut a: Appointment = patched(&base, patch, &["created_at", "updated_at"])?;
    validate(ctx, &mut a)?;
    a.updated_at = now;
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, APPOINTMENT, &id, stored.as_ref(), &a)?;
    AppointmentView::load(ctx)?.out(&id, &a)
}

pub(crate) fn remove(ctx: &Ctx, id: &str) -> Result<()> {
    load_appointment(ctx, id)?;
    ctx.store.delete(APPOINTMENT, id)
}

/// Computes all dates of a recurring series: every `interval_weeks` weeks, up to `count` or `until` (max `MAX_SERIES`).
pub(crate) fn series_dates(first: &str, interval_weeks: u32, count: Option<usize>, until: Option<&str>) -> Result<Vec<String>> {
    if !(1..=12).contains(&interval_weeks) {
        return invalid("Wiederholung: alle 1 bis 12 Wochen.");
    }
    if count.is_none() && until.is_none() {
        return invalid("Bitte Anzahl oder Enddatum der Serie angeben.");
    }
    if let Some(c) = count {
        if !(2..=MAX_SERIES).contains(&c) {
            return invalid(format!("Anzahl der Termine: 2 bis {MAX_SERIES}."));
        }
    }
    if let Some(u) = until {
        if !is_date(u) {
            return invalid("Enddatum der Serie: bitte ein gültiges Datum eingeben.");
        }
        if u < first {
            return invalid("Enddatum liegt vor dem ersten Termin.");
        }
    }
    let limit = count.unwrap_or(MAX_SERIES).min(MAX_SERIES);
    let step_days = i64::from(interval_weeks) * 7;
    let mut out = Vec::new();
    let mut cur = first.to_string();
    while out.len() < limit && until.is_none_or(|u| cur.as_str() <= u) {
        out.push(cur.clone());
        cur = match add_days(&cur, step_days) {
            Some(next) => next,
            None => break,
        };
    }
    Ok(out)
}

/// Creates a recurring series of appointments sharing one `series_id`.
pub(crate) fn create_series(
    ctx: &Ctx,
    patch: &Map<String, Value>,
    interval_weeks: u32,
    count: Option<usize>,
    until: Option<&str>,
) -> Result<Vec<Map<String, Value>>> {
    let now = now_iso();
    let practice = load_practice(ctx)?;
    let base = Appointment { minutes: practice.minutes_per_unit.max(5), created_at: now.clone(), updated_at: now.clone(), ..Appointment::default() };
    let mut template: Appointment = patched(&base, patch, &["created_at", "updated_at", "series_id", "series_interval_weeks"])?;
    validate(ctx, &mut template)?;
    let dates = series_dates(&template.date, interval_weeks, count, until)?;
    let series_id = new_id();
    let mut created_ids = Vec::with_capacity(dates.len());
    for date in dates {
        let mut item = template.clone();
        item.date = date;
        item.series_id = Some(series_id.clone());
        item.series_interval_weeks = Some(interval_weeks);
        let id = new_id();
        store_diff(ctx, APPOINTMENT, &id, None, &item)?;
        created_ids.push((id, item));
    }
    let view = AppointmentView::load(ctx)?;
    created_ids.iter().map(|(id, a)| view.out(id, a)).collect()
}

/// Updates this appointment and (when `following == true`) all later appointments in the same series,
/// shifting their dates by the same day delta while preserving their wall-clock time.
pub(crate) fn update_series(ctx: &Ctx, id: &str, patch: &Map<String, Value>, following: bool) -> Result<Vec<Map<String, Value>>> {
    let old = load_appointment(ctx, id)?;
    let saved = save(ctx, Some(id), patch)?;
    if !following || old.series_id.is_none() {
        return Ok(vec![saved]);
    }
    let updated = load_appointment(ctx, id)?;
    let day_delta = match (parse_date(&old.date), parse_date(&updated.date)) {
        (Some(d0), Some(d1)) => d1.signed_duration_since(d0).num_days(),
        _ => 0,
    };
    let series_id = old.series_id.as_deref().unwrap_or("");
    let now = now_iso();
    let mut affected = vec![(id.to_string(), updated.clone())];
    for (oid, fields) in ctx.store.list(APPOINTMENT)? {
        if oid == id {
            continue;
        }
        let mut other: Appointment = load(fields.clone())?;
        if other.series_id.as_deref() != Some(series_id) {
            continue;
        }
        if (other.date.as_str(), other.start_time.as_str()) <= (old.date.as_str(), old.start_time.as_str()) {
            continue;
        }
        if day_delta != 0 {
            if let Some(shifted) = add_days(&other.date, day_delta) {
                other.date = shifted;
            }
        }
        if patch.contains_key("start_time") {
            other.start_time = updated.start_time.clone();
        }
        if patch.contains_key("minutes") {
            other.minutes = updated.minutes;
        }
        if patch.contains_key("location") {
            other.location = updated.location.clone();
        }
        if patch.contains_key("location_text") {
            other.location_text = updated.location_text.clone();
        }
        if patch.contains_key("title") {
            other.title = updated.title.clone();
        }
        if patch.contains_key("status") {
            other.status = updated.status.clone();
        }
        if patch.contains_key("note") {
            other.note = updated.note.clone();
        }
        if patch.contains_key("client_id") {
            other.client_id = updated.client_id.clone();
        }
        if patch.contains_key("group_id") {
            other.group_id = updated.group_id.clone();
        }
        other.updated_at = now.clone();
        store_diff(ctx, APPOINTMENT, &oid, Some(&fields), &other)?;
        affected.push((oid, other));
    }
    let view = AppointmentView::load(ctx)?;
    affected.iter().map(|(aid, a)| view.out(aid, a)).collect()
}

/// Removes one appointment or this appointment and all later ones in the same series.
pub(crate) fn remove_series(ctx: &Ctx, id: &str, following: bool) -> Result<usize> {
    let target = load_appointment(ctx, id)?;
    let mut removed = 1usize;
    ctx.store.delete(APPOINTMENT, id)?;
    if following {
        if let Some(series_id) = &target.series_id {
            for (oid, fields) in ctx.store.list(APPOINTMENT)? {
                if oid == id {
                    continue;
                }
                if let Ok(other) = load::<Appointment>(fields) {
                    if other.series_id.as_deref() == Some(series_id.as_str())
                        && (other.date.as_str(), other.start_time.as_str()) > (target.date.as_str(), target.start_time.as_str())
                    {
                        ctx.store.delete(APPOINTMENT, &oid)?;
                        removed += 1;
                    }
                }
            }
        }
    }
    Ok(removed)
}
