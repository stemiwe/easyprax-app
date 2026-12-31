//! Client records.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::practice::{load_practice, Practice};
use super::settings::{self, MailTemplate};
use super::{
    load, looks_like_email, new_id, out, patched, store_diff, Ctx, APPOINTMENT, APPROVED_QUOTA, CLIENT, CLIENT_EVENT, INSURANCE_APPLICATION,
    INVOICE, REPORT, SESSION, STATUS_FINDING, TEST_RESULT,
};
use crate::error::{fail, invalid, not_found, Result};
use crate::texts::{fill, PASSWORD_ALPHABET};
use crate::util::{is_date, now_iso, random, sort_key, Money, Units};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Client {
    pub(crate) first_name: String,
    pub(crate) last_name: String,
    pub(crate) title_pre: String,
    pub(crate) title_post: String,
    pub(crate) gender: String,
    pub(crate) salutation: String,
    pub(crate) email: String,
    pub(crate) street: String,
    pub(crate) zip_code: String,
    pub(crate) city: String,
    pub(crate) phone: String,
    pub(crate) occupation: String,
    pub(crate) birth_date: Option<String>,
    pub(crate) svnr: String,
    pub(crate) insurer: String,
    pub(crate) diagnosis: String,
    pub(crate) invoice_diagnosis: String,
    pub(crate) fee: Option<Money>,
    pub(crate) pays_cash: bool,
    pub(crate) mail_template_id: Option<String>,
    /// Start of therapy as typed or imported (may be empty); the shown start is [`ClientView`]'s `start`:
    /// the earlier of this and the first counting session.
    pub(crate) started_on: String,
    /// Short code for anonymised lists and for matching imports; empty in old records = derived from the name.
    pub(crate) kuerzel: String,
    /// Old date of the end of therapy (until 0.1.3); a client with one counts as closed. Cleared on save.
    pub(crate) ended_on: Option<String>,
    /// "Abgeschlossen" (Stefan 2026-12-07: a plain yes/no; the end is the date of the last session).
    pub(crate) closed: bool,
    /// Attached files (stored blob references with key); the UI sees `{id, size, mime, name}`.
    pub(crate) files: Vec<Value>,
    pub(crate) invoice_password: String,
    /// "Kommentar": free note for the therapist, shown in the client list as an icon with hover text.
    pub(crate) comment: String,
    /// "Ärztliche Bestätigung" as uploaded files (stored blob references with key, like `files`; Stefan 2026-12-08).
    pub(crate) medical_files: Vec<Value>,
    /// "Ärztliche Bestätigung gesehen": ticked when it was shown but not uploaded.
    pub(crate) medical_seen: bool,
    /// Optional note for when/where the medical confirmation was seen (shown when `medical_seen` is ticked).
    pub(crate) medical_seen_note: String,
    /// "Informationen für Klient:in": free text that can be mailed as a password-protected ZIP (`client_info`).
    pub(crate) client_info: String,
    /// Personal video room id (meet.easyprax.at v2) and its ISO expiry; managed via `video_client_*`.
    pub(crate) meet_room: String,
    pub(crate) meet_expires: Option<String>,
    /// Values of practice-defined custom fields (`client_field.id -> text`).
    pub(crate) custom_fields: BTreeMap<String, String>,
    pub(crate) created_at: String,
}

impl Client {
    /// The record as stored, with the SVNR in today's form ([`Client::split_svnr`]).
    pub(crate) fn from_fields(fields: crate::store::Fields) -> Result<Self> {
        let mut client: Self = load(fields)?;
        client.split_svnr();
        Ok(client)
    }

    /// The SVNR field holds the first 4 digits only (Stefan 2026-12-17). A whole number (older records, imports) is
    /// cut to them when nothing is lost: its last 6 digits (TTMMJJ) are the birth date, or become it when the record
    /// has none. Anything else (no real date in it, another date, letters, a digit missing) stays as it is. Done on
    /// reading, so older records need no migration; the next save writes it.
    pub(crate) fn split_svnr(&mut self) {
        if self.svnr.chars().any(|c| !c.is_ascii_digit() && !c.is_whitespace() && !matches!(c, '.' | '/' | '-')) {
            return;
        }
        let digits: String = self.svnr.chars().filter(char::is_ascii_digit).collect();
        if digits.len() > 4 {
            let Some(born) = svnr_birth_date(&digits[4..]) else { return };
            match self.birth_date.as_deref().filter(|d| !d.is_empty()) {
                Some(known) if known != born => return,
                _ => self.birth_date = Some(born),
            }
        } else if digits.len() < 4 {
            return;
        }
        self.svnr = digits[..4].to_string();
    }

    /// "1234 050390": the 4 digits with the birth date, as shown and printed; without a birth date the digits alone.
    pub(crate) fn svnr_full(&self) -> String {
        match self.birth_date.as_deref().filter(|d| is_date(d)) {
            Some(d) if self.svnr.len() == 4 && self.svnr.bytes().all(|b| b.is_ascii_digit()) => {
                format!("{} {}{}{}", self.svnr, &d[8..10], &d[5..7], &d[2..4])
            }
            _ => self.svnr.clone(),
        }
    }

    /// Closed: ticked, or an end date from before the checkbox.
    pub(crate) fn is_closed(&self) -> bool {
        self.closed || self.ended_on.is_some()
    }

    /// Unified file list: `files` plus any legacy `medical_files` (mapped with label "Ärztliche Bestätigung").
    pub(crate) fn unified_files(&self) -> Vec<Value> {
        let mut out = self.files.clone();
        for m in &self.medical_files {
            let Some(mid) = m.get("id").and_then(Value::as_str) else { continue };
            if out.iter().any(|f| f.get("id").and_then(Value::as_str) == Some(mid)) {
                continue;
            }
            let mut mapped = m.clone();
            if let Some(obj) = mapped.as_object_mut() {
                let has_label = obj.get("label").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty());
                if !has_label {
                    obj.insert("label".into(), json!(MEDICAL_FILE_LABEL));
                }
            }
            out.push(mapped);
        }
        out
    }

    /// A medical confirmation file is uploaded (either in legacy `medical_files` or as a labeled file in `files`).
    pub(crate) fn has_medical_file(&self) -> bool {
        !self.medical_files.is_empty()
            || self.files.iter().any(|f| f.get("label").and_then(Value::as_str).is_some_and(is_medical_label))
    }

    /// A medical confirmation is there: uploaded or ticked as seen.
    pub(crate) fn has_medical(&self) -> bool {
        self.medical_seen || self.has_medical_file()
    }

    pub(crate) fn full_name(&self) -> String {
        [&self.title_pre, &self.first_name, &self.last_name, &self.title_post]
            .iter()
            .filter(|p| !p.is_empty())
            .map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The short code: the stored one, else 2 letters of the first and 2 of the last name ("NiMu").
    pub(crate) fn short(&self) -> String {
        if !self.kuerzel.is_empty() {
            return self.kuerzel.clone();
        }
        derived_kuerzel(&self.first_name, &self.last_name)
    }

    /// Own fee, or the practice default when none is set.
    pub(crate) fn unit_fee(&self, practice: &Practice) -> Money {
        self.fee.unwrap_or(practice.default_fee)
    }

    /// `${anrede}`: the client's own salutation text, else built from gender and the template's form.
    pub(crate) fn anrede(&self, template: Option<&MailTemplate>) -> String {
        if !self.salutation.is_empty() {
            return self.salutation.clone();
        }
        if template.is_some_and(|t| t.informal) {
            let word = match self.gender.as_str() {
                "F" => "Liebe",
                "M" => "Lieber",
                _ => "Hallo",
            };
            return format!("{word} {}", self.first_name);
        }
        let last = [&self.title_pre, &self.last_name].iter().filter(|p| !p.is_empty()).map(|p| p.as_str()).collect::<Vec<_>>().join(" ");
        match self.gender.as_str() {
            "F" => format!("Sehr geehrte Frau {last}"),
            "M" => format!("Sehr geehrter Herr {last}"),
            _ => format!("Guten Tag {} {}", self.first_name, self.last_name),
        }
    }
}

/// Default label used for medical confirmation files (and for migrating legacy `medical_files`).
pub(crate) const MEDICAL_FILE_LABEL: &str = "Ärztliche Bestätigung";

pub(crate) fn is_medical_label(label: &str) -> bool {
    let l = label.trim().to_lowercase();
    l.contains("ärztliche bestätigung") || l.contains("aerztliche bestaetigung")
}

/// "050390" → "1990-03-05" (a two-digit year after the current one is 19xx), also "05031990"; no real date = none.
fn svnr_birth_date(digits: &str) -> Option<String> {
    if !matches!(digits.len(), 6 | 8) {
        return None;
    }
    crate::import::as_date(&format!("{}.{}.{}", &digits[..2], &digits[2..4], &digits[4..])).filter(|d| *d <= crate::util::today())
}

/// "Nina", "Muster" → "NiMu" (as in the old Excel workbook).
pub(crate) fn derived_kuerzel(first: &str, last: &str) -> String {
    let take = |s: &str| s.trim().chars().filter(|c| c.is_alphanumeric()).take(2).collect::<String>();
    take(first) + &take(last)
}

pub(crate) fn load_client(ctx: &Ctx, id: &str) -> Result<Client> {
    Client::from_fields(ctx.store.get(CLIENT, id)?.ok_or_else(|| not_found("Diese Person gibt es nicht (mehr)."))?)
}

fn random_chars(n: usize) -> Result<String> {
    // 32 symbols: a byte modulo 32 is uniform.
    let mut out = String::with_capacity(n);
    while out.len() < n {
        for byte in random::<16>()? {
            if out.len() < n {
                out.push(PASSWORD_ALPHABET[usize::from(byte) % PASSWORD_ALPHABET.len()] as char);
            }
        }
    }
    Ok(out)
}

const WOERTER: &str = include_str!("../woerter.txt");

/// `n` random German words joined by "-" (list `woerter.txt`, see `woerter.LICENSE.md`; 4 words are about 52 bits).
pub(crate) fn random_words(n: usize) -> Result<String> {
    let list: Vec<&str> = WOERTER.lines().filter(|l| !l.is_empty()).collect();
    let len = list.len() as u32;
    let limit = u32::MAX - u32::MAX % len; // reject the biased tail
    let mut picked: Vec<&str> = Vec::with_capacity(n);
    while picked.len() < n {
        let r = u32::from_le_bytes(random::<4>()?);
        if r < limit {
            picked.push(list[(r % len) as usize]);
        }
    }
    Ok(picked.join("-"))
}

/// 12 random characters in groups of four (about 60 bits), e.g. `k7mp-x3qa-9hzt`.
pub(crate) fn random_password() -> Result<String> {
    let c = random_chars(12)?;
    Ok(format!("{}-{}-{}", &c[0..4], &c[4..8], &c[8..12]))
}

/// A new invoice password: the practice's pattern filled with the client's data; random without a pattern or
/// when a value the pattern uses is missing.
pub(crate) fn invoice_password(client: &Client, pattern: &str) -> Result<String> {
    if pattern.is_empty() {
        return random_password();
    }
    let first: String = client.first_name.clone();
    let last: String = client.last_name.clone();
    let take = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let born = client.birth_date.as_deref().filter(|d| is_date(d));
    let values = BTreeMap::from([
        ("vorname".to_string(), first.clone()),
        ("nachname".to_string(), last.clone()),
        ("initialen".to_string(), take(&first, 1) + &take(&last, 1)),
        ("kuerzel".to_string(), client.short()),
        ("geburtsdatum".to_string(), born.map(|d| format!("{}{}{}", &d[8..10], &d[5..7], &d[0..4])).unwrap_or_default()),
        ("geburtsjahr".to_string(), born.map(|d| d[0..4].to_string()).unwrap_or_default()),
        // no start yet (a new client): the current year
        ("beginnjahr".to_string(), client.started_on.get(0..4).map(str::to_string).unwrap_or_else(|| crate::util::today()[0..4].to_string())),
        ("zufall".to_string(), random_chars(4)?),
        ("woerter".to_string(), random_words(4)?),
    ]);
    let used = crate::texts::unknown(pattern, &[], false);
    if used.iter().any(|name| values.get(name).is_none_or(|v| v.is_empty())) {
        return random_password();
    }
    let filled = fill(pattern, &values, false).trim().to_string();
    if filled.is_empty() {
        random_password()
    } else {
        Ok(filled)
    }
}

/// "f32.1; F41.1" → "F32.1, F41.1", or the Django form's error.
pub(crate) fn clean_icd(value: &str) -> Result<String> {
    let mut codes: Vec<String> = Vec::new();
    for code in value.to_uppercase().split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        if code.is_empty() {
            continue;
        }
        if !is_icd(code) {
            return invalid(format!("„{code}“ ist kein ICD-10-Code (z. B. F32.1)."));
        }
        if !codes.iter().any(|c| c == code) {
            codes.push(code.to_string());
        }
    }
    Ok(codes.join(", "))
}

/// `[A-Z][0-9]{2}(\.[0-9A-Z]{1,2})?[!*+]?`
fn is_icd(code: &str) -> bool {
    let code = code.strip_suffix(['!', '*', '+']).unwrap_or(code);
    let (head, tail) = match code.split_once('.') {
        Some((h, t)) => (h, Some(t)),
        None => (code, None),
    };
    let h = head.as_bytes();
    let head_ok = h.len() == 3 && h[0].is_ascii_uppercase() && h[1].is_ascii_digit() && h[2].is_ascii_digit();
    let tail_ok = tail.is_none_or(|t| (1..=2).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase()));
    head_ok && tail_ok
}

/// How long the documentation is kept after the last session (Psychotherapiegesetz).
const RETENTION_YEARS: i64 = 10;

/// The day the retention period ends. From 29 February it may name a day that doesn't exist; compared as text it
/// then simply ends on 1 March.
fn retention_end(last: &str) -> Option<String> {
    crate::util::year_of(last).map(|year| format!("{:04}{}", year + RETENTION_YEARS, &last[4..]))
}

/// What the computed fields of many clients need, read once.
pub(crate) struct ClientView {
    practice: Practice,
    templates: Vec<(String, MailTemplate)>,
    session_counts: BTreeMap<String, u32>,
    /// client id → (sessions whose kind counts as a session, the sum of their units)
    sittings: BTreeMap<String, (u32, Units)>,
    /// client id → date of the first counting session
    first_sessions: BTreeMap<String, String>,
    /// client id → date of the last session of any kind; without sessions the date of the last invoice
    last_dates: BTreeMap<String, String>,
    last_invoices: BTreeMap<String, String>,
    /// normalised short code → how many clients have it
    shorts: BTreeMap<String, u32>,
    /// client id → total approved insurer quota sessions
    quotas: BTreeMap<String, u32>,
}

impl ClientView {
    pub(crate) fn load(ctx: &Ctx) -> Result<Self> {
        let flags = super::session::Flags::load(ctx)?;
        let practice = load_practice(ctx)?;
        let mut stmt = ctx.conn().prepare(
            "SELECT json_extract(fields, '$.client_id'), json_extract(fields, '$.kind_id'), json_extract(fields, '$.date'),
                    json_extract(fields, '$.units'), json_extract(fields, '$.minutes'),
                    json_extract(fields, '$.counts'), json_extract(fields, '$.counts_session') FROM records
             WHERE type = ?1 AND deleted_hlc IS NULL",
        )?;
        let mut session_counts = BTreeMap::new();
        let mut sittings: BTreeMap<String, (u32, Units)> = BTreeMap::new();
        let mut first_sessions: BTreeMap<String, String> = BTreeMap::new();
        let mut last_dates: BTreeMap<String, String> = BTreeMap::new();
        let rows = stmt.query_map([SESSION], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<f64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, Option<i64>>(5)?.map(|v| v != 0),
                r.get::<_, Option<i64>>(6)?.map(|v| v != 0),
            ))
        })?;
        for row in rows {
            let (client, kind, date, units, minutes, own_counts, own_sitting) = row?;
            // The session's own flags, else its kind's; a session without a kind (or with one that no longer
            // exists) counts both as a sitting and as treatment. A non-counting one (Erstgespräch) neither counts
            // nor starts the therapy.
            let (counts, sitting) = flags.of(kind.as_deref(), own_counts, own_sitting);
            if let (Some(client), Some(date)) = (&client, date.as_ref().filter(|d| is_date(d))) {
                let last = last_dates.entry(client.clone()).or_default();
                if date > last {
                    *last = date.clone();
                }
            }
            if let (Some(client), true) = (&client, sitting) {
                let units = units.and_then(|u| Units::from_value(&json!(u)));
                let minutes = minutes.and_then(|m| u32::try_from(m).ok());
                let units = units.or_else(|| super::session::units_from_minutes(minutes, practice.minutes_per_unit)).unwrap_or_default();
                let entry = sittings.entry(client.clone()).or_insert((0, Units(0)));
                entry.0 += 1;
                entry.1 = Units(entry.1 .0.saturating_add(units.0));
            }
            if let (Some(client), true) = (client, counts) {
                *session_counts.entry(client.clone()).or_insert(0) += 1;
                if let Some(date) = date.filter(|d| is_date(d)) {
                    let first = first_sessions.entry(client).or_insert_with(|| date.clone());
                    if date < *first {
                        *first = date;
                    }
                }
            }
        }
        let mut stmt = ctx.conn().prepare(
            "SELECT json_extract(fields, '$.client_id'), max(json_extract(fields, '$.date')) FROM records
             WHERE type = ?1 AND deleted_hlc IS NULL GROUP BY 1",
        )?;
        let mut last_invoices = BTreeMap::new();
        for row in stmt.query_map([INVOICE], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))? {
            if let (Some(client), Some(date)) = row? {
                if is_date(&date) {
                    last_dates.entry(client.clone()).or_insert_with(|| date.clone());
                    last_invoices.insert(client, date);
                }
            }
        }
        let mut shorts = BTreeMap::new();
        for (_, f) in ctx.store.list(CLIENT)? {
            let c: Client = load(f)?;
            *shorts.entry(crate::import::norm(&c.short())).or_insert(0) += 1;
        }
        let quotas = super::reports::quotas_by_client(ctx)?;
        Ok(Self { practice, templates: settings::templates(ctx)?, session_counts, sittings, first_sessions, last_dates, last_invoices, shorts, quotas })
    }

    pub(crate) fn out(&self, ctx: &Ctx, id: &str, client: &Client) -> Result<Map<String, Value>> {
        let mut map = out(id, client)?;
        map.remove("ended_on");
        map.remove("meet_room");
        map.remove("meet_expires");
        map.insert("closed".into(), json!(client.is_closed()));
        map.insert("files".into(), super::files_out(&client.unified_files()));
        map.insert("medical_files".into(), super::files_out(&client.medical_files));
        map.insert("medical".into(), json!(client.has_medical()));
        map.insert("medical_uploaded".into(), json!(client.has_medical_file()));
        let own_template = client.mail_template_id.as_deref().filter(|t| self.templates.iter().any(|(i, _)| i == t));
        map.insert("mail_template_id".into(), json!(own_template));
        map.insert("full_name".into(), json!(client.full_name()));
        map.insert("svnr_full".into(), json!(client.svnr_full()));
        map.insert("unit_fee".into(), json!(client.unit_fee(&self.practice)));
        map.insert("salutation_text".into(), json!(client.anrede(settings::template_for(&self.templates, own_template))));
        let session_count = self.session_counts.get(id).copied().unwrap_or(0);
        map.insert("session_count".into(), json!(session_count));
        let (sitting_count, unit_total) = self.sittings.get(id).copied().unwrap_or((0, Units(0)));
        map.insert("sitting_count".into(), json!(sitting_count));
        map.insert("unit_total".into(), json!(unit_total));
        let quota_approved = self.quotas.get(id).copied().unwrap_or(0);
        let (quota_covered, quota_left, quota_over) = if quota_approved > 0 {
            let covered = self.practice.free_sessions.saturating_add(quota_approved);
            (Some(covered), Some(covered.saturating_sub(session_count)), session_count.saturating_sub(covered))
        } else {
            (None, None, 0)
        };
        map.insert("quota_approved".into(), json!(quota_approved));
        map.insert("quota_covered".into(), json!(quota_covered));
        map.insert("quota_left".into(), json!(quota_left));
        map.insert("quota_over".into(), json!(quota_over));
        map.insert("start".into(), json!(self.start(id, client)));
        map.insert("last_date".into(), json!(self.last_dates.get(id)));
        map.insert("retention_over".into(), json!(self.retention_over(id)));
        let short = client.short();
        map.insert("kuerzel".into(), json!(short));
        map.insert("kuerzel_duplicate".into(), json!(self.shorts.get(&crate::import::norm(&short)).copied().unwrap_or(0) > 1));
        map.insert("video_links".into(), json!(crate::video::client_links(ctx, client)?));
        Ok(map)
    }

    /// The documentation has to be destroyed: the last session is at least [`RETENTION_YEARS`] ago, and so is the
    /// last invoice (a newer one means sessions are missing here, or accounts still needed). No date, no end.
    pub(crate) fn retention_over(&self, id: &str) -> bool {
        self.last_dates.get(id).max(self.last_invoices.get(id)).and_then(|d| retention_end(d)).is_some_and(|end| end <= crate::util::today())
    }

    /// Start of therapy: the earlier of the typed/imported start and the first counting session; null if neither.
    pub(crate) fn start(&self, id: &str, client: &Client) -> Option<String> {
        let typed = Some(client.started_on.clone()).filter(|d| is_date(d));
        match (typed, self.first_sessions.get(id).cloned()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

pub(crate) fn get(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    ClientView::load(ctx)?.out(ctx, id, &load_client(ctx, id)?)
}

pub(crate) fn list(ctx: &Ctx, filter: &str) -> Result<Vec<Map<String, Value>>> {
    let view = ClientView::load(ctx)?;
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(CLIENT)? {
        let client = Client::from_fields(f)?;
        let keep = match filter {
            "active" => !client.is_closed(),
            "ended" => client.is_closed(),
            _ => true,
        };
        if keep {
            all.push((id, client));
        }
    }
    all.sort_by_cached_key(|(id, c)| (sort_key(&c.last_name), sort_key(&c.first_name), id.clone()));
    all.iter().map(|(id, c)| view.out(ctx, id, c)).collect()
}

pub(crate) fn save(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(CLIENT, id)?.ok_or_else(|| not_found("Diese Person gibt es nicht (mehr)."))?),
        None => None,
    };
    let mut base: Client = match &stored {
        Some(f) => Client::from_fields(f.clone())?,
        None => Client { created_at: now_iso(), ..Client::default() },
    };
    // An old end date becomes the checkbox (the update of 2026-12-07); the date itself goes.
    base.closed = base.is_closed();
    base.ended_on = None;
    let mut c: Client = patched(&base, patch, &["created_at", "ended_on", "files", "medical_files", "meet_room", "meet_expires", "custom_fields"])?;
    if let Some(wanted) = patch.get("custom_fields") {
        match wanted {
            Value::Null => c.custom_fields.clear(),
            Value::Object(obj) => {
                if obj.len() > 200 {
                    return invalid("Eigene Felder: höchstens 200 Einträge.");
                }
                let mut next = BTreeMap::new();
                for (k, v) in obj {
                    let key = k.trim().to_string();
                    if key.is_empty() {
                        continue;
                    }
                    let val = match v {
                        Value::Null => String::new(),
                        Value::String(s) => s.replace("\r\n", "\n").trim_end().to_string(),
                        _ => return invalid("Eigene Felder: bitte nur Text angeben."),
                    };
                    if val.chars().count() > 10_000 {
                        return invalid("Eigene Felder: höchstens 10000 Zeichen pro Feld.");
                    }
                    if !val.trim().is_empty() {
                        next.insert(key, val);
                    }
                }
                c.custom_fields = next;
            }
            _ => return invalid("Ungültige Angabe bei eigenen Feldern."),
        }
    }
    if let Some(wanted) = patch.get("files") {
        let mut known = base.files.clone();
        known.extend(base.medical_files.iter().cloned());
        c.files = super::files_in(ctx, &known, wanted)?;
        if !patch.contains_key("medical_files") {
            c.medical_files.clear();
        }
    }
    if let Some(wanted) = patch.get("medical_files") {
        c.medical_files = super::files_in(ctx, &base.medical_files, wanted)?;
    }
    c.client_info = c.client_info.trim_end().to_string();
    if c.client_info.chars().count() > 20_000 {
        return invalid("Informationen: höchstens 20000 Zeichen.");
    }

    for text in [
        &mut c.first_name, &mut c.last_name, &mut c.title_pre, &mut c.title_post, &mut c.salutation, &mut c.email, &mut c.street,
        &mut c.zip_code, &mut c.city, &mut c.phone, &mut c.occupation, &mut c.svnr, &mut c.insurer, &mut c.invoice_password,
        &mut c.kuerzel, &mut c.started_on,
    ] {
        *text = text.trim().to_string();
    }
    c.split_svnr();
    if c.first_name.is_empty() || c.last_name.is_empty() {
        return invalid("Vorname und Nachname werden gebraucht.");
    }
    if !c.started_on.is_empty() && !is_date(&c.started_on) {
        return invalid("Beginn: bitte ein Datum eingeben (oder leer lassen).");
    }
    c.comment = c.comment.trim().to_string();
    if c.comment.chars().count() > 2000 {
        return invalid("Kommentar: höchstens 2000 Zeichen.");
    }
    c.medical_seen_note = c.medical_seen_note.trim().to_string();
    if c.medical_seen_note.chars().count() > 500 {
        return invalid("Notiz zur ärztlichen Bestätigung: höchstens 500 Zeichen.");
    }
    if !c.medical_seen {
        c.medical_seen_note.clear();
    }
    if c.kuerzel.chars().count() > 20 {
        return invalid("Kürzel: höchstens 20 Zeichen.");
    }
    if c.kuerzel.is_empty() {
        c.kuerzel = derived_kuerzel(&c.first_name, &c.last_name);
    }
    if c.birth_date.as_deref().is_some_and(|d| !is_date(d)) {
        return invalid("Geburtsdatum: bitte ein Datum eingeben.");
    }
    if !matches!(c.gender.as_str(), "" | "F" | "M" | "N") {
        return invalid("Anrede: Frau, Herr oder neutral.");
    }
    if !matches!(c.invoice_diagnosis.as_str(), "" | "J" | "N") {
        return invalid("Diagnose auf Rechnungen: angeben, nicht angeben oder Standard.");
    }
    if !c.email.is_empty() && !looks_like_email(&c.email) {
        return invalid("E-Mail: bitte eine gültige E-Mail-Adresse eingeben.");
    }
    c.diagnosis = clean_icd(&c.diagnosis)?;
    if let Some(template) = &c.mail_template_id {
        if ctx.store.get(super::MAIL_TEMPLATE, template)?.is_none() {
            c.mail_template_id = None;
        }
    }
    if c.invoice_password.is_empty() {
        c.invoice_password = invoice_password(&c, &load_practice(ctx)?.invoice_password_pattern)?;
    }

    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, CLIENT, &id, stored.as_ref(), &c)?;
    ClientView::load(ctx)?.out(ctx, &id, &c)
}

/// A client with invoices stays (retention duty); otherwise the record goes, with its sessions.
pub(crate) fn remove(ctx: &Ctx, id: &str) -> Result<()> {
    load_client(ctx, id)?;
    let invoices = ctx.store.list_of_client(INVOICE, id)?.len();
    if invoices > 0 {
        let count = if invoices == 1 { "eine Rechnung".to_string() } else { format!("{invoices} Rechnungen") };
        return fail(
            "has_invoices",
            format!("Zu dieser Person gibt es {count}: Sie lässt sich wegen der Aufbewahrungspflicht nicht löschen. Stattdessen als abgeschlossen markieren (Häkchen „Abgeschlossen“ beim Bearbeiten)."),
        );
    }
    let reports = ctx.store.list_of_client(REPORT, id)?;
    let final_reports = reports.iter().filter(|(_, f)| f.get("finalized_at").is_some_and(|v| !v.is_null())).count();
    if final_reports > 0 {
        return fail(
            "has_reports",
            "Zu dieser Person gibt es abgeschlossene Dokumente: Sie lässt sich nicht löschen. Stattdessen als abgeschlossen markieren (Häkchen „Abgeschlossen“ beim Bearbeiten).",
        );
    }
    for (rid, _) in reports {
        ctx.store.delete(REPORT, &rid)?;
    }
    for (session, _) in ctx.store.list_of_client(SESSION, id)? {
        ctx.store.delete(SESSION, &session)?;
    }
    for (appointment, _) in ctx.store.list_of_client(APPOINTMENT, id)? {
        ctx.store.delete(APPOINTMENT, &appointment)?;
    }
    for rtype in [STATUS_FINDING, TEST_RESULT, INSURANCE_APPLICATION, APPROVED_QUOTA, CLIENT_EVENT] {
        for (oid, _) in ctx.store.list_of_client(rtype, id)? {
            ctx.store.delete(rtype, &oid)?;
        }
    }
    super::roadmap::remove_client_from_groups(ctx, id)?;
    ctx.store.delete(CLIENT, id)
}

#[cfg(test)]
mod retention_tests {
    #[test]
    fn ten_years_to_the_day() {
        assert_eq!(super::retention_end("2016-12-17").as_deref(), Some("2026-12-17"));
        assert!(super::retention_end("2016-02-29").unwrap().as_str() > "2026-02-28");
        assert!(super::retention_end("2016-02-29").unwrap().as_str() < "2026-03-01");
    }
}

#[cfg(test)]
mod svnr_tests {
    use super::*;

    fn split(svnr: &str, born: Option<&str>) -> (String, Option<String>, String) {
        let mut c = Client { svnr: svnr.into(), birth_date: born.map(str::to_string), ..Client::default() };
        c.split_svnr();
        (c.svnr.clone(), c.birth_date.clone(), c.svnr_full())
    }

    #[test]
    fn long_numbers_give_four_digits_and_the_birth_date() {
        let born = Some("1990-03-05".to_string());
        for long in ["1234 050390", "1234050390", "1234/05.03.90", "1234 05031990"] {
            assert_eq!(split(long, None), ("1234".into(), born.clone(), "1234 050390".into()), "{long}");
        }
        assert_eq!(split("1234 050310", None).1.as_deref(), Some("2010-03-05"));
        assert_eq!(split("1234 050390", born.as_deref()).0, "1234");
        // another birth date: both stay as they are
        assert_eq!(split("1234 050390", Some("1991-04-06")), ("1234 050390".into(), Some("1991-04-06".into()), "1234 050390".into()));
        // no real date in it (month 13 exists), letters, a digit missing: nothing is cut
        for odd in ["1234 051390", "A123456789", "123405039", "1234 05039"] {
            assert_eq!(split(odd, None), (odd.into(), None, odd.into()));
            assert_eq!(split(odd, Some("1990-12-05")).2, odd);
        }
        assert_eq!(split("1234", None), ("1234".into(), None, "1234".into()));
        assert_eq!(split("12 34", None).0, "1234");
        assert_eq!(split("12", None).0, "12");
        assert_eq!(split("", Some("1990-03-05")).2, "");
    }
}

#[cfg(test)]
mod woerter_tests {
    use super::*;

    #[test]
    fn four_random_words_from_the_list() {
        let list: std::collections::HashSet<&str> = WOERTER.lines().collect();
        assert!(list.len() >= 7000);
        let a = random_words(4).unwrap();
        let parts: Vec<&str> = a.split('-').collect();
        assert_eq!(parts.len(), 4);
        assert!(parts.iter().all(|w| list.contains(w) && w.is_ascii()));
        assert_ne!(a, random_words(4).unwrap());
    }
}
