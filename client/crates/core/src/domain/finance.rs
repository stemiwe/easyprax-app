//! Finance domain records: booking categories, bookings (additional income & expenses), recurring bookings
//! (Daueraufträge), mileage rates (Kilometergeld) and business trips (Fahrtenbuch + Austrian Taggeld).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::practice::{load_practice, Practice};
use super::{load, new_id, out, patched, store_diff, Ctx, BOOKING, BOOKING_CATEGORY, CLIENT, INVOICE, MILEAGE_RATE, RECURRING_BOOKING, TRIP};
use crate::blobs;
use crate::db::{meta_get, meta_set};
use crate::error::{fail, invalid, not_found, Result};
use crate::util::{add_months, is_date, now_iso, parse_date, parse_hhmm, sort_key, split_vat, today, Money};

const SEEDED_KEY: &str = "seeded_finance";

const DEFAULT_CATEGORIES: [&str; 7] = [
    "Miete",
    "Versicherung",
    "Fortbildung",
    "Supervision",
    "Büromaterial",
    "Fahrtkosten",
    "Sonstiges",
];

const DEFAULT_MILEAGE_RATES: [(&str, i64); 2] = [("2008-07-01", 42), ("2025-01-01", 50)];

// ---- BookingCategory ----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct BookingCategory {
    pub(crate) name: String,
    pub(crate) position: u32,
}

pub(crate) fn categories(ctx: &Ctx) -> Result<Vec<(String, BookingCategory)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(BOOKING_CATEGORY)? {
        all.push((id, load::<BookingCategory>(f)?));
    }
    all.sort_by(|a, b| (a.1.position, &a.0).cmp(&(b.1.position, &b.0)));
    Ok(all)
}

pub(crate) fn list_categories(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    categories(ctx)?.iter().map(|(id, c)| out(id, c)).collect()
}

pub(crate) fn get_category(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let cat: BookingCategory = load(ctx.store.get(BOOKING_CATEGORY, id)?.ok_or_else(|| not_found("Diese Kategorie gibt es nicht (mehr)."))?)?;
    out(id, &cat)
}

pub(crate) fn save_category(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(BOOKING_CATEGORY, id)?.ok_or_else(|| not_found("Diese Kategorie gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = categories(ctx)?;
    let base = match &stored {
        Some(f) => load(f.clone())?,
        None => BookingCategory { position: all.len() as u32 + 1, ..BookingCategory::default() },
    };
    let mut next: BookingCategory = patched(&base, patch, &[])?;
    next.name = next.name.trim().to_string();
    if next.name.is_empty() {
        return invalid("Der Name der Kategorie fehlt.");
    }
    if next.name.chars().count() > 100 {
        return invalid("Kategorie: höchstens 100 Zeichen.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, BOOKING_CATEGORY, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_category(ctx: &Ctx, id: &str) -> Result<()> {
    let cat: BookingCategory = load(ctx.store.get(BOOKING_CATEGORY, id)?.ok_or_else(|| not_found("Diese Kategorie gibt es nicht (mehr)."))?)?;
    for rtype in [BOOKING, RECURRING_BOOKING] {
        let used: i64 = ctx.conn().query_row(
            "SELECT count(*) FROM records WHERE type = ?1 AND deleted_hlc IS NULL AND json_extract(fields, '$.category_id') = ?2",
            rusqlite::params![rtype, id],
            |r| r.get(0),
        )?;
        if used > 0 {
            return fail("in_use", format!("„{}“ wird noch von Buchungen oder Daueraufträgen verwendet und kann nicht gelöscht werden.", cat.name));
        }
    }
    ctx.store.delete(BOOKING_CATEGORY, id)
}

// ---- Booking ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Booking {
    /// `"A"` = Ausgabe (expense), `"E"` = Zusatzeinnahme (additional income).
    pub(crate) kind: String,
    pub(crate) date: String,
    pub(crate) amount: Money,
    pub(crate) text: String,
    pub(crate) category_id: Option<String>,
    /// `"U"` = Überweisung, `"B"` = Bar, `"K"` = Karte.
    pub(crate) payment_method: String,
    /// VAT rate in tenths of a percent (`0..=990`, default `0`).
    pub(crate) vat_rate: u32,
    /// Optional invoice number (`"E"` only, unique across all invoices + bookings).
    pub(crate) number: Option<i64>,
    /// Stored blob reference (with key) or null; exposed via `blobs::public_ref`.
    pub(crate) receipt: Value,
    pub(crate) recurring_id: Option<String>,
    pub(crate) due_on: Option<String>,
    pub(crate) created_at: String,
}

impl Default for Booking {
    fn default() -> Self {
        Self {
            kind: "A".into(),
            date: String::new(),
            amount: Money(0),
            text: String::new(),
            category_id: None,
            payment_method: "U".into(),
            vat_rate: 0,
            number: None,
            receipt: Value::Null,
            recurring_id: None,
            due_on: None,
            created_at: String::new(),
        }
    }
}

impl Booking {
    pub(crate) fn is_income(&self) -> bool {
        self.kind == "E"
    }

    pub(crate) fn net_and_vat(&self) -> (Money, Money) {
        let (net, vat) = split_vat(self.amount.0, self.vat_rate);
        (Money(net), Money(vat))
    }

    pub(crate) fn method_label(&self) -> &'static str {
        match self.payment_method.as_str() {
            "B" => "Bar",
            "K" => "Karte",
            _ => "Überweisung",
        }
    }
}

fn category_names(ctx: &Ctx) -> Result<BTreeMap<String, String>> {
    Ok(categories(ctx)?.into_iter().map(|(id, c)| (id, c.name)).collect())
}

fn out_booking(id: &str, b: &Booking, cats: &BTreeMap<String, String>) -> Result<Map<String, Value>> {
    let mut map = out(id, b)?;
    let (net, vat) = b.net_and_vat();
    map.insert("receipt".into(), blobs::public_ref(&b.receipt));
    map.insert("net".into(), json!(net));
    map.insert("vat".into(), json!(vat));
    let cat_name = b.category_id.as_deref().and_then(|c| cats.get(c)).cloned();
    map.insert("category_name".into(), json!(cat_name));
    Ok(map)
}

pub(crate) fn load_booking(ctx: &Ctx, id: &str) -> Result<Booking> {
    load(ctx.store.get(BOOKING, id)?.ok_or_else(|| not_found("Diese Buchung gibt es nicht (mehr)."))?)
}

pub(crate) fn list_bookings(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let cats = category_names(ctx)?;
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(BOOKING)? {
        all.push((id, load::<Booking>(f)?));
    }
    all.sort_by(|a, b| (&b.1.date, &b.0).cmp(&(&a.1.date, &a.0)));
    all.iter().map(|(id, b)| out_booking(id, b, &cats)).collect()
}

pub(crate) fn get_booking(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let cats = category_names(ctx)?;
    out_booking(id, &load_booking(ctx, id)?, &cats)
}

fn receipt_ref(ctx: &Ctx, current: &Value, wanted: &Value) -> Result<Value> {
    if wanted.is_null() {
        return Ok(Value::Null);
    }
    let Some(id) = wanted.get("id").and_then(Value::as_str) else {
        return invalid("Ungültige Beleg-Angabe.");
    };
    if current.get("id").and_then(Value::as_str) == Some(id) {
        return Ok(current.clone());
    }
    blobs::stored_ref(ctx.conn(), id)
}

fn number_in_use(ctx: &Ctx, number: i64, exclude_booking_id: &str) -> Result<bool> {
    let exists: bool = ctx.conn().query_row(
        "SELECT EXISTS (
            SELECT 1 FROM records
            WHERE type IN (?1, ?2) AND deleted_hlc IS NULL
              AND json_extract(fields, '$.number') = ?3
              AND NOT (type = ?2 AND id = ?4)
        )",
        rusqlite::params![INVOICE, BOOKING, number, exclude_booking_id],
        |r| r.get(0),
    )?;
    Ok(exists)
}

fn validate_booking_common(ctx: &Ctx, kind: &str, amount: Money, text: &mut String, category_id: &mut Option<String>, payment_method: &str, vat_rate: u32) -> Result<()> {
    if !matches!(kind, "A" | "E") {
        return invalid("Art: Ausgabe (A) oder Zusatzeinnahme (E).");
    }
    if amount.0 < 1 {
        return invalid("Betrag: bitte mindestens 0,01 € eingeben.");
    }
    *text = text.trim().to_string();
    if text.is_empty() {
        return invalid("Der Buchungstext fehlt.");
    }
    if text.chars().count() > 300 {
        return invalid("Text: höchstens 300 Zeichen.");
    }
    if !matches!(payment_method, "U" | "B" | "K") {
        return invalid("Unbekannte Zahlungsart.");
    }
    if vat_rate > 990 {
        return invalid("USt-Satz: 0 bis 99 %.");
    }
    *category_id = category_id.take().filter(|c| !c.is_empty());
    if let Some(cid) = category_id.as_deref() {
        if ctx.store.get(BOOKING_CATEGORY, cid)?.is_none() {
            return invalid("Die gewählte Kategorie gibt es nicht (mehr).");
        }
    }
    Ok(())
}

pub(crate) fn save_booking(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(BOOKING, id)?.ok_or_else(|| not_found("Diese Buchung gibt es nicht (mehr)."))?),
        None => None,
    };
    let base: Booking = match &stored {
        Some(f) => load(f.clone())?,
        None => Booking { date: today(), created_at: now_iso(), ..Booking::default() },
    };
    let mut b: Booking = patched(&base, patch, &["receipt", "recurring_id", "due_on", "created_at"])?;
    if !is_date(&b.date) {
        return invalid("Datum: bitte ein gültiges Datum eingeben.");
    }
    validate_booking_common(ctx, &b.kind, b.amount, &mut b.text, &mut b.category_id, &b.payment_method, b.vat_rate)?;
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    if !b.is_income() {
        if b.number.is_some() {
            return invalid("Rechnungsnummern sind nur bei Zusatzeinnahmen möglich.");
        }
    } else if let Some(n) = b.number {
        if n <= 0 {
            return invalid("Rechnungsnummer: bitte eine positive ganze Zahl eingeben.");
        }
        if number_in_use(ctx, n, &id)? {
            return invalid(format!("Die Rechnungsnummer {n} ist schon vergeben."));
        }
    }
    if let Some(wanted) = patch.get("receipt") {
        b.receipt = receipt_ref(ctx, &base.receipt, wanted)?;
    }
    store_diff(ctx, BOOKING, &id, stored.as_ref(), &b)?;
    let cats = category_names(ctx)?;
    out_booking(&id, &b, &cats)
}

pub(crate) fn remove_booking(ctx: &Ctx, id: &str) -> Result<()> {
    load_booking(ctx, id)?;
    ctx.store.delete(BOOKING, id)
}

// ---- RecurringBooking ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RecurringBooking {
    pub(crate) kind: String,
    pub(crate) amount: Money,
    pub(crate) text: String,
    pub(crate) category_id: Option<String>,
    pub(crate) payment_method: String,
    pub(crate) vat_rate: u32,
    /// `"M"` = monatlich (1m), `"Q"` = vierteljährlich (3m), `"J"` = jährlich (12m).
    pub(crate) interval: String,
    pub(crate) start: String,
    pub(crate) end: Option<String>,
    pub(crate) booked_until: Option<String>,
    pub(crate) created_at: String,
}

impl Default for RecurringBooking {
    fn default() -> Self {
        Self {
            kind: "A".into(),
            amount: Money(0),
            text: String::new(),
            category_id: None,
            payment_method: "U".into(),
            vat_rate: 0,
            interval: "M".into(),
            start: String::new(),
            end: None,
            booked_until: None,
            created_at: String::new(),
        }
    }
}

impl RecurringBooking {
    fn step_months(&self) -> i32 {
        match self.interval.as_str() {
            "Q" => 3,
            "J" => 12,
            _ => 1,
        }
    }

    /// Every due date from `start` up to and including `until` (and `end` if set).
    pub(crate) fn due_dates(&self, until: &str) -> Vec<String> {
        if !is_date(&self.start) || !is_date(until) {
            return Vec::new();
        }
        let limit = match self.end.as_deref().filter(|e| is_date(e)) {
            Some(end) if end < until => end,
            _ => until,
        };
        let step = self.step_months();
        let mut out = Vec::new();
        let mut n: i32 = 0;
        while let Some(day) = add_months(&self.start, n.saturating_mul(step)) {
            if day.as_str() > limit {
                break;
            }
            out.push(day);
            n += 1;
            if n > 12_000 {
                break;
            }
        }
        out
    }

    /// The next due date not booked yet; `None` once `end` is reached.
    pub(crate) fn next_due(&self) -> Option<String> {
        if !is_date(&self.start) {
            return None;
        }
        let step = self.step_months();
        let mut n: i32 = 0;
        while let Some(day) = add_months(&self.start, n.saturating_mul(step)) {
            if self.end.as_deref().is_some_and(|e| day.as_str() > e) {
                return None;
            }
            if self.booked_until.as_deref().is_none_or(|b| day.as_str() > b) {
                return Some(day);
            }
            n += 1;
            if n > 12_000 {
                return None;
            }
        }
        None
    }
}

fn out_recurring(id: &str, r: &RecurringBooking, cats: &BTreeMap<String, String>) -> Result<Map<String, Value>> {
    let mut map = out(id, r)?;
    let (net, vat) = split_vat(r.amount.0, r.vat_rate);
    map.insert("net".into(), json!(Money(net)));
    map.insert("vat".into(), json!(Money(vat)));
    let cat_name = r.category_id.as_deref().and_then(|c| cats.get(c)).cloned();
    map.insert("category_name".into(), json!(cat_name));
    map.insert("next_due".into(), json!(r.next_due()));
    Ok(map)
}

pub(crate) fn load_recurring(ctx: &Ctx, id: &str) -> Result<RecurringBooking> {
    load(ctx.store.get(RECURRING_BOOKING, id)?.ok_or_else(|| not_found("Dieser Dauerauftrag gibt es nicht (mehr)."))?)
}

pub(crate) fn list_recurring(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let cats = category_names(ctx)?;
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(RECURRING_BOOKING)? {
        all.push((id, load::<RecurringBooking>(f)?));
    }
    all.sort_by(|a, b| (sort_key(&a.1.text), &a.0).cmp(&(sort_key(&b.1.text), &b.0)));
    all.iter().map(|(id, r)| out_recurring(id, r, &cats)).collect()
}

pub(crate) fn get_recurring(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let cats = category_names(ctx)?;
    out_recurring(id, &load_recurring(ctx, id)?, &cats)
}

pub(crate) fn save_recurring(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(RECURRING_BOOKING, id)?.ok_or_else(|| not_found("Dieser Dauerauftrag gibt es nicht (mehr)."))?),
        None => None,
    };
    let base: RecurringBooking = match &stored {
        Some(f) => load(f.clone())?,
        None => RecurringBooking { start: today(), created_at: now_iso(), ..RecurringBooking::default() },
    };
    let mut r: RecurringBooking = patched(&base, patch, &["booked_until", "created_at"])?;
    validate_booking_common(ctx, &r.kind, r.amount, &mut r.text, &mut r.category_id, &r.payment_method, r.vat_rate)?;
    if !matches!(r.interval.as_str(), "M" | "Q" | "J") {
        return invalid("Rhythmus: monatlich (M), vierteljährlich (Q) oder jährlich (J).");
    }
    if !is_date(&r.start) {
        return invalid("Erste Buchung am: bitte ein gültiges Datum eingeben.");
    }
    r.end = r.end.take().filter(|e| !e.is_empty());
    if let Some(end) = r.end.as_deref() {
        if !is_date(end) {
            return invalid("Letzte Buchung bis: bitte ein gültiges Datum eingeben.");
        }
        if end < r.start.as_str() {
            return invalid("Das Enddatum darf nicht vor dem Startdatum liegen.");
        }
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, RECURRING_BOOKING, &id, stored.as_ref(), &r)?;
    let cats = category_names(ctx)?;
    out_recurring(&id, &r, &cats)
}

pub(crate) fn remove_recurring(ctx: &Ctx, id: &str) -> Result<()> {
    load_recurring(ctx, id)?;
    ctx.store.delete(RECURRING_BOOKING, id)
}

// ---- MileageRate --------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MileageRate {
    pub(crate) valid_from: String,
    pub(crate) rate: Money,
}

pub(crate) fn mileage_rates(ctx: &Ctx) -> Result<Vec<(String, MileageRate)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(MILEAGE_RATE)? {
        all.push((id, load::<MileageRate>(f)?));
    }
    all.sort_by(|a, b| (&b.1.valid_from, &a.0).cmp(&(&a.1.valid_from, &b.0)));
    Ok(all)
}

pub(crate) fn km_rate(rates: &[(String, MileageRate)], day: &str) -> Money {
    let mut best: Option<&MileageRate> = None;
    for (_, r) in rates {
        if r.valid_from.as_str() <= day && best.is_none_or(|b| r.valid_from > b.valid_from) {
            best = Some(r);
        }
    }
    best.map(|r| r.rate).unwrap_or(Money(0))
}

/// Kilometergeld in cents for `km_tenths` (tenths of a km) at `rate_cents` (cents per km), rounded half up.
pub(crate) fn km_money(km_tenths: u32, rate_cents: i64) -> Money {
    let prod = i128::from(km_tenths) * i128::from(rate_cents);
    let rounded = if prod >= 0 { (prod + 5) / 10 } else { (prod - 5) / 10 };
    Money(rounded as i64)
}

pub(crate) fn list_mileage_rates(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    mileage_rates(ctx)?.iter().map(|(id, r)| out(id, r)).collect()
}

pub(crate) fn get_mileage_rate(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let rate: MileageRate = load(ctx.store.get(MILEAGE_RATE, id)?.ok_or_else(|| not_found("Diesen Kilometergeld-Satz gibt es nicht (mehr)."))?)?;
    out(id, &rate)
}

pub(crate) fn save_mileage_rate(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(MILEAGE_RATE, id)?.ok_or_else(|| not_found("Diesen Kilometergeld-Satz gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = mileage_rates(ctx)?;
    let base: MileageRate = match &stored {
        Some(f) => load(f.clone())?,
        None => MileageRate::default(),
    };
    let next: MileageRate = patched(&base, patch, &[])?;
    if !is_date(&next.valid_from) {
        return invalid("Gültig ab: bitte ein gültiges Datum eingeben.");
    }
    if next.rate.0 < 0 || next.rate.0 > 10_000 {
        return invalid("Kilometergeld: bitte einen Betrag zwischen 0,00 und 100,00 € eingeben.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    if all.iter().any(|(i, r)| *i != id && r.valid_from == next.valid_from) {
        return invalid("Für dieses Datum gibt es schon einen Kilometergeld-Satz.");
    }
    store_diff(ctx, MILEAGE_RATE, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_mileage_rate(ctx: &Ctx, id: &str) -> Result<()> {
    if ctx.store.get(MILEAGE_RATE, id)?.is_none() {
        return Err(not_found("Diesen Kilometergeld-Satz gibt es nicht (mehr)."));
    }
    ctx.store.delete(MILEAGE_RATE, id)
}

// ---- Trip & Austrian Taggeld --------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Trip {
    pub(crate) date: String,
    pub(crate) start_time: Option<String>,
    pub(crate) end_date: Option<String>,
    pub(crate) end_time: Option<String>,
    pub(crate) origin: String,
    pub(crate) destination: String,
    pub(crate) purpose: String,
    /// Distance in tenths of a km (e.g. `125` = 12.5 km; `0` allowed for trips without own car).
    pub(crate) km: u32,
    /// Optional internal reference to a client (NEVER included in XLSX or PDF; nulled on `client_destroy`).
    pub(crate) client_id: Option<String>,
    /// Austrian Taggeld in cents, computed on save and persisted.
    pub(crate) per_diem: Money,
    pub(crate) created_at: String,
}

/// Duration of a trip in minutes, if both `start_time` and `end_time` are valid `"HH:MM"`.
pub(crate) fn trip_duration_minutes(date: &str, start_time: Option<&str>, end_date: Option<&str>, end_time: Option<&str>) -> Option<i64> {
    let (start_s, end_s) = (start_time?, end_time?);
    let d1 = parse_date(date)?;
    let d2 = match end_date.filter(|s| !s.is_empty()) {
        Some(ed) => parse_date(ed)?,
        None => d1,
    };
    let t1 = i64::from(parse_hhmm(start_s)?);
    let t2 = i64::from(parse_hhmm(end_s)?);
    let days = d2.signed_duration_since(d1).num_days();
    Some(days * 1440 + (t2 - t1))
}

/// Austrian per-diem (Taggeld, § 26 Z 4 EStG):
/// - Nothing up to and including `practice.per_diem_min_hours` (tenths of an hour, default 30 = 3.0 h).
/// - Above minimum: `ceil(duration_minutes / 60)` started hours, split into full 24h days + remaining hours.
/// - Each 24h day gives `per_diem_parts` parts (full daily rate), remaining hours give `min(rem_hours, per_diem_parts)`.
/// - Exact integer rounding half up: `(per_diem_rate * parts) / per_diem_parts`.
pub(crate) fn compute_per_diem(practice: &Practice, duration_minutes: Option<i64>) -> Money {
    let Some(mins) = duration_minutes else { return Money(0) };
    if practice.per_diem_rate.0 <= 0 || practice.per_diem_parts == 0 || mins <= 0 {
        return Money(0);
    }
    let seconds = mins.saturating_mul(60);
    let min_seconds = i64::from(practice.per_diem_min_hours) * 360;
    if seconds <= min_seconds {
        return Money(0);
    }
    let started_hours = (seconds + 3599) / 3600;
    let days = started_hours / 24;
    let rem_hours = started_hours % 24;
    let parts_per_day = i64::from(practice.per_diem_parts);
    let parts = days * parts_per_day + rem_hours.min(parts_per_day);
    let num = i128::from(practice.per_diem_rate.0) * i128::from(parts);
    let denom = i128::from(parts_per_day);
    let cents = (2 * num + denom) / (2 * denom);
    Money(cents as i64)
}

impl Trip {
    pub(crate) fn duration_minutes(&self) -> Option<i64> {
        trip_duration_minutes(&self.date, self.start_time.as_deref(), self.end_date.as_deref(), self.end_time.as_deref())
    }

    pub(crate) fn hours(&self) -> Option<f64> {
        let mins = self.duration_minutes()?;
        Some(((mins as f64 / 60.0) * 100.0).round() / 100.0)
    }
}

fn client_names(ctx: &Ctx) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for (id, f) in ctx.store.list(CLIENT)? {
        let last = f.get("last_name").and_then(Value::as_str).unwrap_or("");
        let first = f.get("first_name").and_then(Value::as_str).unwrap_or("");
        out.insert(id, format!("{last} {first}").trim().to_string());
    }
    Ok(out)
}

fn out_trip(id: &str, t: &Trip, rates: &[(String, MileageRate)], clients: &BTreeMap<String, String>) -> Result<Map<String, Value>> {
    let mut map = out(id, t)?;
    let rate = km_rate(rates, &t.date);
    let money = km_money(t.km, rate.0);
    map.insert("rate".into(), json!(rate));
    map.insert("km_money".into(), json!(money));
    map.insert("hours".into(), json!(t.hours()));
    let client_name = t.client_id.as_deref().and_then(|c| clients.get(c)).cloned();
    map.insert("client_name".into(), json!(client_name));
    Ok(map)
}

pub(crate) fn load_trip(ctx: &Ctx, id: &str) -> Result<Trip> {
    load(ctx.store.get(TRIP, id)?.ok_or_else(|| not_found("Diese Fahrt gibt es nicht (mehr)."))?)
}

pub(crate) fn list_trips(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let rates = mileage_rates(ctx)?;
    let clients = client_names(ctx)?;
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(TRIP)? {
        all.push((id, load::<Trip>(f)?));
    }
    all.sort_by(|a, b| (&b.1.date, &b.0).cmp(&(&a.1.date, &a.0)));
    all.iter().map(|(id, t)| out_trip(id, t, &rates, &clients)).collect()
}

pub(crate) fn get_trip(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let rates = mileage_rates(ctx)?;
    let clients = client_names(ctx)?;
    out_trip(id, &load_trip(ctx, id)?, &rates, &clients)
}

pub(crate) fn save_trip(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(TRIP, id)?.ok_or_else(|| not_found("Diese Fahrt gibt es nicht (mehr)."))?),
        None => None,
    };
    let base: Trip = match &stored {
        Some(f) => load(f.clone())?,
        None => Trip { date: today(), created_at: now_iso(), ..Trip::default() },
    };
    let mut t: Trip = patched(&base, patch, &["per_diem", "created_at"])?;
    if !is_date(&t.date) {
        return invalid("Datum: bitte ein gültiges Datum eingeben.");
    }
    t.start_time = t.start_time.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    t.end_time = t.end_time.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    t.end_date = t.end_date.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if t.end_date.as_deref() == Some(t.date.as_str()) {
        t.end_date = None;
    }
    if let Some(ed) = t.end_date.as_deref() {
        if !is_date(ed) {
            return invalid("Rückkehrdatum: bitte ein gültiges Datum eingeben.");
        }
        if ed < t.date.as_str() {
            return invalid("Das Rückkehrdatum darf nicht vor dem Fahrtdatum liegen.");
        }
    }
    if t.start_time.is_some() != t.end_time.is_some() {
        return invalid("Für das Taggeld bitte sowohl Abfahrts- als auch Rückkehrzeit angeben (oder beide leer lassen).");
    }
    if let (Some(st), Some(et)) = (t.start_time.as_deref(), t.end_time.as_deref()) {
        if parse_hhmm(st).is_none() || parse_hhmm(et).is_none() {
            return invalid("Uhrzeit: bitte im Format HH:MM eingeben.");
        }
        let mins = trip_duration_minutes(&t.date, Some(st), t.end_date.as_deref(), Some(et)).unwrap_or(0);
        if mins <= 0 {
            return invalid("Die Rückkehr muss nach der Abfahrt liegen.");
        }
    }
    t.origin = t.origin.trim().to_string();
    t.destination = t.destination.trim().to_string();
    t.purpose = t.purpose.trim().to_string();
    if t.origin.is_empty() || t.destination.is_empty() {
        return invalid("Bitte Abfahrtsort („Von“) und Zielort („Nach“) angeben.");
    }
    if t.origin.chars().count() > 200 || t.destination.chars().count() > 200 {
        return invalid("Von / Nach: höchstens 200 Zeichen.");
    }
    if t.purpose.is_empty() {
        return invalid("Bitte den Zweck der Fahrt angeben.");
    }
    if t.purpose.chars().count() > 300 {
        return invalid("Zweck: höchstens 300 Zeichen.");
    }
    if t.km > 10_000_000 {
        return invalid("Kilometer: Wert zu groß.");
    }
    t.client_id = t.client_id.take().filter(|c| !c.is_empty());
    if let Some(cid) = t.client_id.as_deref() {
        if ctx.store.get(CLIENT, cid)?.is_none() {
            t.client_id = None;
        }
    }
    let practice = load_practice(ctx)?;
    t.per_diem = compute_per_diem(&practice, t.duration_minutes());

    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, TRIP, &id, stored.as_ref(), &t)?;
    let rates = mileage_rates(ctx)?;
    let clients = client_names(ctx)?;
    out_trip(&id, &t, &rates, &clients)
}

pub(crate) fn remove_trip(ctx: &Ctx, id: &str) -> Result<()> {
    load_trip(ctx, id)?;
    ctx.store.delete(TRIP, id)
}

// ---- Seeding ------------------------------------------------------------------------------------------------

pub(crate) fn seed(ctx: &Ctx) -> Result<()> {
    for (i, name) in DEFAULT_CATEGORIES.iter().enumerate() {
        let cat = BookingCategory { name: (*name).into(), position: i as u32 + 1 };
        store_diff(ctx, BOOKING_CATEGORY, &new_id(), None, &cat)?;
    }
    for (valid_from, rate) in DEFAULT_MILEAGE_RATES {
        let mr = MileageRate { valid_from: valid_from.into(), rate: Money(rate) };
        store_diff(ctx, MILEAGE_RATE, &new_id(), None, &mr)?;
    }
    meta_set(ctx.conn(), SEEDED_KEY, "1")
}

/// Lazy one-time seeding for vaults upgrading from <= 0.4.0: runs on unlock when `seeded_finance` is missing.
pub(crate) fn ensure_seeded(ctx: &Ctx) -> Result<()> {
    if meta_get(ctx.conn(), SEEDED_KEY)?.is_some() {
        return Ok(());
    }
    if ctx.store.list(BOOKING_CATEGORY)?.is_empty() {
        for (i, name) in DEFAULT_CATEGORIES.iter().enumerate() {
            let cat = BookingCategory { name: (*name).into(), position: i as u32 + 1 };
            store_diff(ctx, BOOKING_CATEGORY, &new_id(), None, &cat)?;
        }
    }
    if ctx.store.list(MILEAGE_RATE)?.is_empty() {
        for (valid_from, rate) in DEFAULT_MILEAGE_RATES {
            let mr = MileageRate { valid_from: valid_from.into(), rate: Money(rate) };
            store_diff(ctx, MILEAGE_RATE, &new_id(), None, &mr)?;
        }
    }
    meta_set(ctx.conn(), SEEDED_KEY, "1")
}
