//! Finance commands: yearly Einnahmen-Ausgaben summary, quarterly VAT overview (Ist/Soll), deterministic
//! recurring bookings, income numbering, 5-sheet tax-adviser `.xlsx` export, Fahrtenbuch PDF, and bank-paste
//! expense preview & import.

use std::collections::{BTreeMap, BTreeSet};

use easyprax_docs::{render_trips, TripRow, TripsData};
use easyprax_proto::RecordId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::domain::finance::{self as df, km_money, km_rate, Booking, RecurringBooking, Trip};
use crate::domain::invoice::{self, Invoice};
use crate::domain::practice::load_practice;
use crate::domain::{load, store_diff, Ctx, BOOKING, INVOICE, RECURRING_BOOKING, TRIP};
use crate::error::{err, internal, invalid, Result};
use crate::import::{as_date, norm, MAX_ROWS};
use crate::invoices::{export_target, write_export};
use crate::payments::{bank_amount, digit_runs, find_header, looks_like_amount, pick, table, AMOUNT, DATE, REF};
use crate::util::{b64, german_date, is_date, now_iso, parse_date, split_vat, today, year_of, Money};
use crate::xlsx::{Cell, Sheet, Workbook};
use crate::Core;

/// Austrian annual Kilometergeld cap: 30,000.0 km = 300,000 tenths of a km.
const KM_ANNUAL_LIMIT_TENTHS: u32 = 300_000;

const MONTH_NAMES: [&str; 12] = [
    "Jänner", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember",
];

const PARTNER_ALIASES: [&str; 12] = [
    "partner", "partnername", "empfanger", "empfaenger", "auftraggeber", "gegenkonto", "name", "begunstigter",
    "beguenstigter", "zahlungsempfanger", "zahlungsempfaenger", "sender",
];

#[derive(Debug, Default, Deserialize)]
pub(crate) struct YearArgs {
    #[serde(default)]
    pub(crate) year: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct VatArgs {
    #[serde(default)]
    pub(crate) year: Option<i64>,
    #[serde(default = "default_true")]
    pub(crate) by_payment: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BookRecurringArgs {
    #[serde(default)]
    pub(crate) until: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ExportYearArgs {
    #[serde(default)]
    pub(crate) year: Option<i64>,
    #[serde(default)]
    pub(crate) path: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BankPreviewArgs {
    #[serde(default)]
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) text_column: Option<i64>,
    #[serde(default)]
    pub(crate) amount_column: Option<i64>,
    #[serde(default)]
    pub(crate) date_column: Option<i64>,
    #[serde(default)]
    pub(crate) partner_column: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BankImportRow {
    #[serde(default = "default_expense")]
    pub(crate) kind: String,
    pub(crate) date: String,
    pub(crate) amount: Value,
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) category_id: Option<String>,
    #[serde(default = "default_transfer")]
    pub(crate) payment_method: String,
    #[serde(default)]
    pub(crate) vat_rate: u32,
}

fn default_expense() -> String {
    "A".into()
}

fn default_transfer() -> String {
    "U".into()
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BankImportArgs {
    #[serde(default)]
    pub(crate) rows: Vec<BankImportRow>,
}

fn resolve_year(year: Option<i64>) -> Result<i64> {
    let y = year.unwrap_or_else(|| year_of(&today()).unwrap_or(2026));
    if !(1900..=3000).contains(&y) {
        return invalid("Ungültiges Jahr.");
    }
    Ok(y)
}

fn month_of(iso: &str) -> Option<usize> {
    let m: usize = iso.get(5..7)?.parse().ok()?;
    (1..=12).contains(&m).then_some(m)
}

fn tenths_label(tenths: u32) -> String {
    if tenths % 10 == 0 {
        format!("{}", tenths / 10)
    } else {
        format!("{},{}", tenths / 10, tenths % 10)
    }
}

fn rate_label(vat_rate_tenths: u32) -> String {
    if vat_rate_tenths == 0 {
        "steuerfrei / ohne USt".into()
    } else {
        format!("{} %", tenths_label(vat_rate_tenths))
    }
}

// ---- Aggregation helpers ------------------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
struct MonthAcc {
    invoices: i64,
    extra: i64,
    expenses: i64,
}

impl MonthAcc {
    fn income(&self) -> i64 {
        self.invoices + self.extra
    }
    fn result(&self) -> i64 {
        self.income() - self.expenses
    }
    fn to_json(&self, month: Option<usize>) -> Value {
        let mut m = Map::new();
        if let Some(mo) = month {
            m.insert("month".into(), json!(mo));
        }
        m.insert("invoices".into(), json!(Money(self.invoices)));
        m.insert("extra".into(), json!(Money(self.extra)));
        m.insert("income".into(), json!(Money(self.income())));
        m.insert("expenses".into(), json!(Money(self.expenses)));
        m.insert("result".into(), json!(Money(self.result())));
        Value::Object(m)
    }
}

#[derive(Debug, Default, Clone)]
struct RateAcc {
    rate: u32,
    count: usize,
    net: i64,
    vat: i64,
    gross: i64,
}

impl RateAcc {
    fn add(&mut self, gross: i64, vat_rate: u32) {
        let (net, vat) = split_vat(gross, vat_rate);
        self.count += 1;
        self.net += net;
        self.vat += vat;
        self.gross += gross;
    }

    fn to_json(&self) -> Value {
        json!({
            "rate": self.rate,
            "count": self.count,
            "net": Money(self.net),
            "vat": Money(self.vat),
            "gross": Money(self.gross),
        })
    }
}

struct InvoiceIncomeEntry {
    /// Day the money counts (payment date for transfers, invoice date for cash/card or Storno).
    day: String,
    invoice: Invoice,
    /// For Storno entries: the cancelled original invoice's number & payment method.
    orig_number: Option<i64>,
    orig_method_label: Option<&'static str>,
}

/// Zufluss-Abfluss invoice income entries, sorted by `(day, number)`:
/// - Finalized non-Storno invoices: cash/card on `invoice.date`, transfers on `invoice.paid_on` (if paid).
/// - Finalized Storno invoices: on `storno.date` ONLY if the cancelled original invoice was paid (cash/card or `paid_on`).
fn invoice_income(ctx: &Ctx, year_filter: Option<i64>) -> Result<Vec<InvoiceIncomeEntry>> {
    let mut all_inv: BTreeMap<String, Invoice> = BTreeMap::new();
    for (id, f) in ctx.store.list(INVOICE)? {
        all_inv.insert(id, load::<Invoice>(f)?);
    }
    let mut entries = Vec::new();
    for inv in all_inv.values() {
        if !inv.locked() {
            continue;
        }
        if let Some(orig_id) = inv.cancels_id.as_deref() {
            let Some(orig) = all_inv.get(orig_id) else { continue };
            if !(orig.cash() || orig.paid_on.is_some()) {
                continue;
            }
            if year_filter.is_none_or(|y| year_of(&inv.date) == Some(y)) {
                entries.push(InvoiceIncomeEntry {
                    day: inv.date.clone(),
                    invoice: inv.clone(),
                    orig_number: orig.number,
                    orig_method_label: Some(orig.method_label()),
                });
            }
        } else {
            let day = if inv.cash() {
                Some(inv.date.clone())
            } else {
                inv.paid_on.clone()
            };
            let Some(day) = day else { continue };
            if year_filter.is_none_or(|y| year_of(&day) == Some(y)) {
                entries.push(InvoiceIncomeEntry {
                    day,
                    invoice: inv.clone(),
                    orig_number: None,
                    orig_method_label: None,
                });
            }
        }
    }
    entries.sort_by(|a, b| (&a.day, a.invoice.number).cmp(&(&b.day, b.invoice.number)));
    Ok(entries)
}

/// Finalized invoices by invoice date (Soll-Besteuerung): includes unpaid invoices and all Stornos.
fn invoice_soll(ctx: &Ctx, year: i64) -> Result<Vec<Invoice>> {
    let mut out = Vec::new();
    for (_, f) in ctx.store.list(INVOICE)? {
        let inv: Invoice = load(f)?;
        if inv.locked() && year_of(&inv.date) == Some(year) {
            out.push(inv);
        }
    }
    out.sort_by(|a, b| (&a.date, a.number).cmp(&(&b.date, b.number)));
    Ok(out)
}

fn bookings_in_year(ctx: &Ctx, year: i64) -> Result<Vec<(String, Booking)>> {
    let mut out = Vec::new();
    for (id, f) in ctx.store.list(BOOKING)? {
        let b: Booking = load(f)?;
        if year_of(&b.date) == Some(year) {
            out.push((id, b));
        }
    }
    out.sort_by(|a, b| (&a.1.date, &a.0).cmp(&(&b.1.date, &b.0)));
    Ok(out)
}

struct TripCalc {
    trip: Trip,
    rate: Money,
    km_money: Money,
}

fn trips_in_year(ctx: &Ctx, year: i64) -> Result<(Vec<TripCalc>, u32, i64, i64)> {
    let rates = df::mileage_rates(ctx)?;
    let mut rows: Vec<(String, Trip)> = Vec::new();
    for (id, f) in ctx.store.list(TRIP)? {
        let t: Trip = load(f)?;
        if year_of(&t.date) == Some(year) {
            rows.push((id, t));
        }
    }
    rows.sort_by(|a, b| (&a.1.date, a.1.start_time.as_deref().unwrap_or(""), &a.0).cmp(&(&b.1.date, b.1.start_time.as_deref().unwrap_or(""), &b.0)));
    let mut calcs = Vec::with_capacity(rows.len());
    let mut total_km: u32 = 0;
    let mut total_km_money: i64 = 0;
    let mut total_per_diem: i64 = 0;
    for (_, trip) in rows {
        let rate = km_rate(&rates, &trip.date);
        let money = km_money(trip.km, rate.0);
        total_km = total_km.saturating_add(trip.km);
        total_km_money += money.0;
        total_per_diem += trip.per_diem.0;
        calcs.push(TripCalc { trip, rate, km_money: money });
    }
    Ok((calcs, total_km, total_km_money, total_per_diem))
}

fn available_years(ctx: &Ctx, include_year: i64) -> Result<Vec<i64>> {
    let mut years = BTreeSet::new();
    years.insert(include_year);
    for entry in invoice_income(ctx, None)? {
        if let Some(y) = year_of(&entry.day) {
            years.insert(y);
        }
    }
    for (_, f) in ctx.store.list(BOOKING)? {
        if let Some(y) = f.get("date").and_then(Value::as_str).and_then(year_of) {
            years.insert(y);
        }
    }
    for (_, f) in ctx.store.list(TRIP)? {
        if let Some(y) = f.get("date").and_then(Value::as_str).and_then(year_of) {
            years.insert(y);
        }
    }
    Ok(years.into_iter().rev().collect())
}

fn add_rate(map: &mut BTreeMap<u32, RateAcc>, gross: i64, vat_rate: u32) {
    let entry = map.entry(vat_rate).or_insert_with(|| RateAcc { rate: vat_rate, ..RateAcc::default() });
    entry.add(gross, vat_rate);
}

fn build_year_summary(ctx: &Ctx, year: i64) -> Result<Value> {
    let mut months: Vec<MonthAcc> = vec![MonthAcc::default(); 12];
    let mut total = MonthAcc::default();
    let mut income_rates: BTreeMap<u32, RateAcc> = BTreeMap::new();
    let mut expense_rates: BTreeMap<u32, RateAcc> = BTreeMap::new();

    let entries = invoice_income(ctx, Some(year))?;
    for e in &entries {
        if let Some(m) = month_of(&e.day) {
            months[m - 1].invoices += e.invoice.amount.0;
        }
        total.invoices += e.invoice.amount.0;
        add_rate(&mut income_rates, e.invoice.amount.0, e.invoice.vat_rate);
    }

    let bookings = bookings_in_year(ctx, year)?;
    for (_, b) in &bookings {
        if let Some(m) = month_of(&b.date) {
            if b.is_income() {
                months[m - 1].extra += b.amount.0;
            } else {
                months[m - 1].expenses += b.amount.0;
            }
        }
        if b.is_income() {
            total.extra += b.amount.0;
            add_rate(&mut income_rates, b.amount.0, b.vat_rate);
        } else {
            total.expenses += b.amount.0;
            add_rate(&mut expense_rates, b.amount.0, b.vat_rate);
        }
    }

    let (trips, km_tenths, km_money_cents, per_diem_cents) = trips_in_year(ctx, year)?;
    let after_trips = total.result() - km_money_cents - per_diem_cents;
    let years = available_years(ctx, year)?;

    let months_json: Vec<Value> = months.iter().enumerate().map(|(i, m)| m.to_json(Some(i + 1))).collect();
    let inc_rates: Vec<Value> = income_rates.values().map(RateAcc::to_json).collect();
    let exp_rates: Vec<Value> = expense_rates.values().map(RateAcc::to_json).collect();

    Ok(json!({
        "year": year,
        "months": months_json,
        "total": total.to_json(None),
        "trips": {
            "count": trips.len(),
            "km_tenths": km_tenths,
            "km_money": Money(km_money_cents),
            "per_diem": Money(per_diem_cents),
            "after_trips": Money(after_trips),
            "over_limit": km_tenths > KM_ANNUAL_LIMIT_TENTHS,
        },
        "income_rates": inc_rates,
        "expense_rates": exp_rates,
        "years": years,
    }))
}

fn build_vat(ctx: &Ctx, year: i64, by_payment: bool) -> Result<Value> {
    let mut q_income: [BTreeMap<u32, RateAcc>; 4] = Default::default();
    let mut q_expense: [BTreeMap<u32, RateAcc>; 4] = Default::default();
    let mut y_income: BTreeMap<u32, RateAcc> = BTreeMap::new();
    let mut y_expense: BTreeMap<u32, RateAcc> = BTreeMap::new();

    if by_payment {
        for e in invoice_income(ctx, Some(year))? {
            if let Some(m) = month_of(&e.day) {
                let q = (m - 1) / 3;
                add_rate(&mut q_income[q], e.invoice.amount.0, e.invoice.vat_rate);
            }
            add_rate(&mut y_income, e.invoice.amount.0, e.invoice.vat_rate);
        }
    } else {
        for inv in invoice_soll(ctx, year)? {
            if let Some(m) = month_of(&inv.date) {
                let q = (m - 1) / 3;
                add_rate(&mut q_income[q], inv.amount.0, inv.vat_rate);
            }
            add_rate(&mut y_income, inv.amount.0, inv.vat_rate);
        }
    }

    for (_, b) in bookings_in_year(ctx, year)? {
        let q = month_of(&b.date).map(|m| (m - 1) / 3);
        if b.is_income() {
            if let Some(q) = q {
                add_rate(&mut q_income[q], b.amount.0, b.vat_rate);
            }
            add_rate(&mut y_income, b.amount.0, b.vat_rate);
        } else {
            if let Some(q) = q {
                add_rate(&mut q_expense[q], b.amount.0, b.vat_rate);
            }
            add_rate(&mut y_expense, b.amount.0, b.vat_rate);
        }
    }

    let sums = |m: &BTreeMap<u32, RateAcc>| -> (i64, i64, i64) {
        m.values().fold((0, 0, 0), |(n, v, g), r| (n + r.net, v + r.vat, g + r.gross))
    };

    let mut quarters = Vec::with_capacity(4);
    for q in 0..4 {
        let (net_sum, vat_sum, gross_sum) = sums(&q_income[q]);
        let (exp_net, exp_vat, exp_gross) = sums(&q_expense[q]);
        quarters.push(json!({
            "quarter": q + 1,
            "rates": q_income[q].values().map(RateAcc::to_json).collect::<Vec<_>>(),
            "net_sum": Money(net_sum),
            "vat_sum": Money(vat_sum),
            "gross_sum": Money(gross_sum),
            "expense_rates": q_expense[q].values().map(RateAcc::to_json).collect::<Vec<_>>(),
            "expense_net_sum": Money(exp_net),
            "expense_vat_sum": Money(exp_vat),
            "expense_gross_sum": Money(exp_gross),
            "payable_vat": Money(vat_sum - exp_vat),
        }));
    }

    let (net_sum, vat_sum, gross_sum) = sums(&y_income);
    let (exp_net, exp_vat, exp_gross) = sums(&y_expense);

    Ok(json!({
        "year": year,
        "by_payment": by_payment,
        "quarters": quarters,
        "rates": y_income.values().map(RateAcc::to_json).collect::<Vec<_>>(),
        "net_sum": Money(net_sum),
        "vat_sum": Money(vat_sum),
        "gross_sum": Money(gross_sum),
        "expense_rates": y_expense.values().map(RateAcc::to_json).collect::<Vec<_>>(),
        "expense_net_sum": Money(exp_net),
        "expense_vat_sum": Money(exp_vat),
        "expense_gross_sum": Money(exp_gross),
        "payable_vat": Money(vat_sum - exp_vat),
    }))
}

// ---- Deterministic recurring booking ------------------------------------------------------------------------

/// Deterministic UUIDv5-style record id from `"easyprax-recurring:{recurring_id}:{due_on}"`.
pub(crate) fn recurring_booking_id(recurring_id: &str, due_on: &str) -> String {
    let hash = easyprax_proto::sha256_bytes(format!("easyprax-recurring:{recurring_id}:{due_on}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    RecordId::from_bytes(bytes).to_string()
}

fn book_recurring_tx(ctx: &Ctx, until: &str) -> Result<usize> {
    if !is_date(until) {
        return invalid("Datum: bitte ein gültiges Datum eingeben.");
    }
    let mut created = 0usize;
    for (rec_id, fields) in ctx.store.list(RECURRING_BOOKING)? {
        let mut rec: RecurringBooking = load(fields.clone())?;
        if rec.start.as_str() > until {
            continue;
        }
        let due: Vec<String> = rec
            .due_dates(until)
            .into_iter()
            .filter(|d| rec.booked_until.as_deref().is_none_or(|b| d.as_str() > b))
            .collect();
        if due.is_empty() {
            continue;
        }
        for day in &due {
            let det_id = recurring_booking_id(&rec_id, day);
            // Check records table including tombstones: if deleted by hand, never recreate!
            let exists: bool = ctx.conn().query_row(
                "SELECT EXISTS (SELECT 1 FROM records WHERE type = ?1 AND id = ?2)",
                rusqlite::params![BOOKING, det_id],
                |r| r.get(0),
            )?;
            if exists {
                continue;
            }
            let booking = Booking {
                kind: rec.kind.clone(),
                date: day.clone(),
                amount: rec.amount,
                text: rec.text.clone(),
                category_id: rec.category_id.clone(),
                payment_method: rec.payment_method.clone(),
                vat_rate: rec.vat_rate,
                number: None,
                receipt: Value::Null,
                recurring_id: Some(rec_id.clone()),
                due_on: Some(day.clone()),
                created_at: now_iso(),
            };
            store_diff(ctx, BOOKING, &det_id, None, &booking)?;
            created += 1;
        }
        if let Some(last) = due.last() {
            rec.booked_until = Some(last.clone());
            store_diff(ctx, RECURRING_BOOKING, &rec_id, Some(&fields), &rec)?;
        }
    }
    Ok(created)
}

// ---- 5-sheet XLSX export (zero client names) ----------------------------------------------------------------

fn invoice_service_label(inv: &Invoice) -> String {
    if let Some(s) = inv.service.as_deref() {
        let first = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        if !first.is_empty() {
            return first.to_string();
        }
    }
    match inv.kind.as_str() {
        "E" => "Erstgespräch".into(),
        "A" => "Ausfallhonorar".into(),
        _ => "Psychotherapie".into(),
    }
}

fn build_xlsx(ctx: &Ctx, year: i64) -> Result<Vec<u8>> {
    let practice = load_practice(ctx)?;
    let cats: BTreeMap<String, String> = df::categories(ctx)?.into_iter().map(|(id, c)| (id, c.name)).collect();

    let mut months: Vec<MonthAcc> = vec![MonthAcc::default(); 12];
    let mut total = MonthAcc::default();
    let mut income_rates: BTreeMap<u32, RateAcc> = BTreeMap::new();
    let mut expense_rates: BTreeMap<u32, RateAcc> = BTreeMap::new();

    let entries = invoice_income(ctx, Some(year))?;
    for e in &entries {
        if let Some(m) = month_of(&e.day) {
            months[m - 1].invoices += e.invoice.amount.0;
        }
        total.invoices += e.invoice.amount.0;
        add_rate(&mut income_rates, e.invoice.amount.0, e.invoice.vat_rate);
    }

    let bookings = bookings_in_year(ctx, year)?;
    let mut inc_bookings = Vec::new();
    let mut exp_bookings = Vec::new();
    for (_, b) in bookings {
        if let Some(m) = month_of(&b.date) {
            if b.is_income() {
                months[m - 1].extra += b.amount.0;
            } else {
                months[m - 1].expenses += b.amount.0;
            }
        }
        if b.is_income() {
            total.extra += b.amount.0;
            add_rate(&mut income_rates, b.amount.0, b.vat_rate);
            inc_bookings.push(b);
        } else {
            total.expenses += b.amount.0;
            add_rate(&mut expense_rates, b.amount.0, b.vat_rate);
            exp_bookings.push(b);
        }
    }

    let (trips, total_km, total_km_money, total_per_diem) = trips_in_year(ctx, year)?;

    let mut wb = Workbook::new();

    // Sheet 1: Übersicht
    let mut s1_rows: Vec<Vec<Cell>> = vec![
        vec![Cell::BoldText(format!("Einnahmen-Ausgaben-Übersicht {year}: {}", practice.name))],
        vec![Cell::Text(format!(
            "Nach Zahlungseingang (Zufluss-Abfluss-Prinzip), Bruttobeträge in Euro. Erstellt am {} mit easyPrax.",
            german_date(&today())
        ))],
        vec![],
        vec![
            Cell::BoldText("Monat".into()),
            Cell::BoldText("Honorare (Rechnungen)".into()),
            Cell::BoldText("Zusatzeinnahmen".into()),
            Cell::BoldText("Einnahmen gesamt".into()),
            Cell::BoldText("Ausgaben".into()),
            Cell::BoldText("Ergebnis".into()),
        ],
    ];
    for (name, m) in MONTH_NAMES.iter().zip(months.iter()) {
        s1_rows.push(vec![
            Cell::Text((*name).into()),
            Cell::Money(m.invoices),
            Cell::Money(m.extra),
            Cell::Money(m.income()),
            Cell::Money(m.expenses),
            Cell::Money(m.result()),
        ]);
    }
    s1_rows.push(vec![
        Cell::BoldText("Summe".into()),
        Cell::BoldMoney(total.invoices),
        Cell::BoldMoney(total.extra),
        Cell::BoldMoney(total.income()),
        Cell::BoldMoney(total.expenses),
        Cell::BoldMoney(total.result()),
    ]);
    s1_rows.push(vec![]);
    s1_rows.push(vec![Cell::BoldText("Fahrtenbuch (nicht in den Ausgaben enthalten)".into())]);
    s1_rows.push(vec![Cell::Text("Kilometer".into()), Cell::Dec1(f64::from(total_km) / 10.0)]);
    s1_rows.push(vec![Cell::Text("Kilometergeld".into()), Cell::Money(total_km_money)]);
    s1_rows.push(vec![Cell::Text("Taggeld".into()), Cell::Money(total_per_diem)]);
    s1_rows.push(vec![
        Cell::BoldText("Ergebnis nach Kilometergeld und Taggeld".into()),
        Cell::BoldMoney(total.result() - total_km_money - total_per_diem),
    ]);

    for (title, rates_map) in [("Einnahmen nach USt-Satz", &income_rates), ("Ausgaben nach USt-Satz", &expense_rates)] {
        s1_rows.push(vec![]);
        s1_rows.push(vec![
            Cell::BoldText(title.into()),
            Cell::BoldText("Belege".into()),
            Cell::BoldText("Netto".into()),
            Cell::BoldText("USt".into()),
            Cell::BoldText("Brutto".into()),
        ]);
        let (mut sc, mut sn, mut sv, mut sg) = (0i64, 0i64, 0i64, 0i64);
        for r in rates_map.values() {
            sc += r.count as i64;
            sn += r.net;
            sv += r.vat;
            sg += r.gross;
            s1_rows.push(vec![
                Cell::Text(rate_label(r.rate)),
                Cell::Int(r.count as i64),
                Cell::Money(r.net),
                Cell::Money(r.vat),
                Cell::Money(r.gross),
            ]);
        }
        s1_rows.push(vec![
            Cell::BoldText("Summe".into()),
            Cell::BoldInt(sc),
            Cell::BoldMoney(sn),
            Cell::BoldMoney(sv),
            Cell::BoldMoney(sg),
        ]);
    }
    wb.add_sheet(Sheet {
        name: "Übersicht".into(),
        widths: vec![40.0, 22.0, 18.0, 18.0, 14.0, 14.0],
        freeze_top_row: false,
        rows: s1_rows,
    });

    // Sheet 2: Einnahmen (anonymised invoices — zero client names!)
    let mut s2_rows: Vec<Vec<Cell>> = vec![vec![
        Cell::BoldText("Rechnungsnummer".into()),
        Cell::BoldText("Rechnungsdatum".into()),
        Cell::BoldText("Zahlungseingang".into()),
        Cell::BoldText("Leistung".into()),
        Cell::BoldText("Brutto".into()),
        Cell::BoldText("USt-Satz (%)".into()),
        Cell::BoldText("Netto".into()),
        Cell::BoldText("USt".into()),
        Cell::BoldText("Zahlungsart".into()),
    ]];
    let (mut e_gross, mut e_net, mut e_vat) = (0i64, 0i64, 0i64);
    for e in &entries {
        let label = if e.invoice.is_storno() {
            match e.orig_number {
                Some(n) => format!("Storno zu {n}"),
                None => "Storno".into(),
            }
        } else {
            invoice_service_label(&e.invoice)
        };
        let method = e.orig_method_label.unwrap_or_else(|| e.invoice.method_label());
        let (net, vat) = split_vat(e.invoice.amount.0, e.invoice.vat_rate);
        e_gross += e.invoice.amount.0;
        e_net += net;
        e_vat += vat;
        s2_rows.push(vec![
            e.invoice.number.map(Cell::Int).unwrap_or(Cell::Empty),
            Cell::Date(e.invoice.date.clone()),
            Cell::Date(e.day.clone()),
            Cell::Text(label),
            Cell::Money(e.invoice.amount.0),
            Cell::Dec1(f64::from(e.invoice.vat_rate) / 10.0),
            Cell::Money(net),
            Cell::Money(vat),
            Cell::Text(method.into()),
        ]);
    }
    s2_rows.push(vec![
        Cell::BoldText("Summe".into()),
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::BoldMoney(e_gross),
        Cell::Empty,
        Cell::BoldMoney(e_net),
        Cell::BoldMoney(e_vat),
        Cell::Empty,
    ]);
    wb.add_sheet(Sheet {
        name: "Einnahmen".into(),
        widths: vec![16.0, 15.0, 15.0, 34.0, 12.0, 12.0, 12.0, 10.0, 14.0],
        freeze_top_row: true,
        rows: s2_rows,
    });

    // Sheets 3 & 4: Zusatzeinnahmen, Ausgaben
    for (title, rows) in [("Zusatzeinnahmen", &inc_bookings), ("Ausgaben", &exp_bookings)] {
        let mut s_rows: Vec<Vec<Cell>> = vec![vec![
            Cell::BoldText("Datum".into()),
            Cell::BoldText("Kategorie".into()),
            Cell::BoldText("Text".into()),
            Cell::BoldText("Brutto".into()),
            Cell::BoldText("USt-Satz (%)".into()),
            Cell::BoldText("Netto".into()),
            Cell::BoldText("USt".into()),
            Cell::BoldText("Zahlungsart".into()),
            Cell::BoldText("Rechnungsnummer".into()),
            Cell::BoldText("Beleg".into()),
        ]];
        let (mut sg, mut sn, mut sv) = (0i64, 0i64, 0i64);
        for b in rows {
            let (net, vat) = split_vat(b.amount.0, b.vat_rate);
            sg += b.amount.0;
            sn += net;
            sv += vat;
            let cat = b.category_id.as_deref().and_then(|c| cats.get(c)).cloned().unwrap_or_default();
            let has_receipt = b.receipt.get("id").and_then(Value::as_str).is_some();
            s_rows.push(vec![
                Cell::Date(b.date.clone()),
                Cell::Text(cat),
                Cell::Text(b.text.clone()),
                Cell::Money(b.amount.0),
                Cell::Dec1(f64::from(b.vat_rate) / 10.0),
                Cell::Money(net),
                Cell::Money(vat),
                Cell::Text(b.method_label().into()),
                b.number.map(Cell::Int).unwrap_or(Cell::Empty),
                Cell::Text(if has_receipt { "ja".into() } else { String::new() }),
            ]);
        }
        s_rows.push(vec![
            Cell::BoldText("Summe".into()),
            Cell::Empty,
            Cell::Empty,
            Cell::BoldMoney(sg),
            Cell::Empty,
            Cell::BoldMoney(sn),
            Cell::BoldMoney(sv),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
        ]);
        wb.add_sheet(Sheet {
            name: title.into(),
            widths: vec![12.0, 20.0, 40.0, 12.0, 12.0, 12.0, 10.0, 14.0, 16.0, 8.0],
            freeze_top_row: true,
            rows: s_rows,
        });
    }

    // Sheet 5: Fahrtenbuch (zero client names!)
    let mut s5_rows: Vec<Vec<Cell>> = vec![vec![
        Cell::BoldText("Datum".into()),
        Cell::BoldText("Abfahrt".into()),
        Cell::BoldText("Rückkehr".into()),
        Cell::BoldText("Von".into()),
        Cell::BoldText("Nach".into()),
        Cell::BoldText("Zweck".into()),
        Cell::BoldText("km".into()),
        Cell::BoldText("€ pro km".into()),
        Cell::BoldText("Kilometergeld".into()),
        Cell::BoldText("Stunden".into()),
        Cell::BoldText("Taggeld".into()),
    ]];
    for tc in &trips {
        let t = &tc.trip;
        let back = match (&t.end_time, &t.end_date) {
            (Some(et), Some(ed)) if ed != &t.date => format!("{} {et}", german_date(ed)),
            (Some(et), _) => et.clone(),
            _ => String::new(),
        };
        let hours = t.hours();
        s5_rows.push(vec![
            Cell::Date(t.date.clone()),
            Cell::Text(t.start_time.clone().unwrap_or_default()),
            Cell::Text(back),
            Cell::Text(t.origin.clone()),
            Cell::Text(t.destination.clone()),
            Cell::Text(t.purpose.clone()),
            Cell::Dec1(f64::from(t.km) / 10.0),
            Cell::Money(tc.rate.0),
            Cell::Money(tc.km_money.0),
            hours.map(Cell::Dec2).unwrap_or(Cell::Empty),
            if hours.is_some() { Cell::Money(t.per_diem.0) } else { Cell::Empty },
        ]);
    }
    s5_rows.push(vec![
        Cell::BoldText("Summe".into()),
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::BoldDec1(f64::from(total_km) / 10.0),
        Cell::Empty,
        Cell::BoldMoney(total_km_money),
        Cell::Empty,
        Cell::BoldMoney(total_per_diem),
    ]);
    wb.add_sheet(Sheet {
        name: "Fahrtenbuch".into(),
        widths: vec![12.0, 9.0, 18.0, 22.0, 22.0, 36.0, 9.0, 10.0, 14.0, 9.0, 10.0],
        freeze_top_row: true,
        rows: s5_rows,
    });

    wb.to_bytes()
}

// ---- Fahrtenbuch PDF (zero client names) --------------------------------------------------------------------

fn build_trips_pdf(ctx: &Ctx, year: i64) -> Result<(Vec<u8>, String)> {
    let practice = load_practice(ctx)?;
    let (trips, total_km, total_km_money, total_per_diem) = trips_in_year(ctx, year)?;
    let rows: Vec<TripRow> = trips
        .into_iter()
        .map(|tc| {
            let t = tc.trip;
            let time_str = match (&t.start_time, &t.end_time, &t.end_date) {
                (Some(st), Some(et), Some(ed)) if ed != &t.date => format!("{st}–{} {et}", german_date(ed)),
                (Some(st), Some(et), _) => format!("{st}–{et}"),
                _ => String::new(),
            };
            TripRow {
                date: german_date(&t.date),
                route: format!("{} – {}", t.origin, t.destination),
                purpose: t.purpose,
                km_tenths: t.km,
                rate_cents: tc.rate.0,
                km_money_cents: tc.km_money.0,
                time_str,
                per_diem_cents: t.per_diem.0,
            }
        })
        .collect();
    let per_diem_note = if practice.per_diem_rate.0 > 0 {
        format!(
            "Taggeld gemäß § 26 Z 4 EStG: {} pro 24 Stunden, 1/{} pro angefangener Stunde ab über {} Stunden.",
            practice.per_diem_rate.german(),
            practice.per_diem_parts,
            tenths_label(practice.per_diem_min_hours),
        )
    } else {
        String::new()
    };
    let data = TripsData {
        practice_name: practice.name,
        year: year as i32,
        created_date: german_date(&today()),
        rows,
        total_km_tenths: total_km,
        total_km_money_cents: total_km_money,
        total_per_diem_cents: total_per_diem,
        per_diem_note,
    };
    let pdf = render_trips(&data).map_err(|e| internal(format!("Fahrtenbuch-PDF ({e})")))?;
    Ok((pdf, format!("Fahrtenbuch-{year}.pdf")))
}

// ---- Bank paste preview & import ----------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct BankPreviewRow {
    line: usize,
    date: String,
    text: String,
    kind: String,
    amount: String,
    signed_amount: i64,
    category_id: Option<String>,
    invoice_match: Option<i64>,
    duplicate: bool,
    importable: bool,
    checked: bool,
    message: String,
}

fn suggest_category(text: &str, history: &[(String, String)]) -> Option<String> {
    let needle = norm(text);
    if needle.is_empty() {
        return None;
    }
    // 1. Exact or substring match against past normalized booking text (preferring longer matches).
    let mut best: Option<(usize, &str)> = None;
    for (past_norm, cat_id) in history {
        if past_norm.len() < 4 {
            continue;
        }
        if needle == *past_norm || needle.contains(past_norm.as_str()) || past_norm.contains(needle.as_str()) {
            let score = past_norm.len().min(needle.len());
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, cat_id.as_str()));
            }
        }
    }
    if let Some((_, cat)) = best {
        return Some(cat.to_string());
    }
    // 2. Shared word tokens (>= 4 chars) weighted by frequency.
    let words: BTreeSet<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .map(norm)
        .filter(|w| w.len() >= 4)
        .collect();
    if words.is_empty() {
        return None;
    }
    let mut votes: BTreeMap<&str, usize> = BTreeMap::new();
    for (past_norm, cat_id) in history {
        for w in &words {
            if past_norm.contains(w.as_str()) {
                *votes.entry(cat_id.as_str()).or_insert(0) += 1;
            }
        }
    }
    votes.into_iter().max_by_key(|(_, count)| *count).map(|(cat, _)| cat.to_string())
}

fn bank_preview(ctx: &Ctx, args: &BankPreviewArgs) -> Result<Value> {
    let (header, rows, has_header) = table(&args.text);
    let width = header.len();
    let mut problems = Vec::new();
    if rows.is_empty() {
        problems.push("Keine Zeilen gefunden: bitte Zeilen aus dem Bankexport einfügen.".to_string());
    }

    let text_col = match pick(args.text_column, width) {
        Some(c) => c,
        None if width == 1 => Some(0),
        None => find_header(&header, &REF).or_else(|| {
            (0..width).max_by_key(|&c| rows.iter().map(|(_, r)| r[c].chars().count()).sum::<usize>())
        }),
    };
    let partner_col = match pick(args.partner_column, width) {
        Some(c) => c,
        None => find_header(&header, &PARTNER_ALIASES).filter(|c| Some(*c) != text_col),
    };
    let is_used = |c: usize| Some(c) == text_col || Some(c) == partner_col;
    let guess = |aliases: &[&str], ok: &dyn Fn(&str) -> bool, skip: Option<usize>| -> Option<usize> {
        find_header(&header, aliases).filter(|c| !is_used(*c) && Some(*c) != skip).or_else(|| {
            if has_header && find_header(&header, aliases).is_some() {
                return None;
            }
            (0..width).find(|&c| {
                let cells: Vec<&str> = rows.iter().map(|(_, r)| r[c].trim()).filter(|v| !v.is_empty()).collect();
                !is_used(c) && Some(c) != skip && !cells.is_empty() && cells.iter().all(|v| ok(v))
            })
        })
    };
    let amount_col = match pick(args.amount_column, width) {
        Some(c) => c,
        None => guess(&AMOUNT, &looks_like_amount, None),
    };
    let date_col = match pick(args.date_column, width) {
        Some(c) => c,
        None => guess(&DATE, &|v| as_date(v).is_some(), amount_col),
    };

    // Existing invoice numbers (to flag positive amounts that look like client invoice payments).
    let mut invoice_numbers: BTreeSet<i64> = BTreeSet::new();
    for (_, f) in ctx.store.list(INVOICE)? {
        if let Some(n) = f.get("number").and_then(Value::as_i64) {
            invoice_numbers.insert(n);
        }
    }

    // Existing bookings: for duplicate detection `(date, amount_cents, norm(text))` and category suggestions.
    let mut existing: BTreeSet<(String, i64, String)> = BTreeSet::new();
    let mut history: Vec<(String, String)> = Vec::new();
    for (_, f) in ctx.store.list(BOOKING)? {
        let b: Booking = load(f)?;
        existing.insert((b.date.clone(), b.amount.0, norm(&b.text)));
        if let Some(cat_id) = b.category_id {
            history.push((norm(&b.text), cat_id));
        }
    }

    let now = today();
    let mut seen_paste: BTreeSet<(String, i64, String)> = BTreeSet::new();
    let mut out = Vec::with_capacity(rows.len());

    for (line, cells) in &rows {
        let raw_text = text_col.map(|c| cells[c].trim()).unwrap_or("");
        let partner = partner_col.map(|c| cells[c].trim()).unwrap_or("");
        let combined = match (partner.is_empty(), raw_text.is_empty()) {
            (true, _) => raw_text.to_string(),
            (false, true) => partner.to_string(),
            (false, false) => {
                if norm(raw_text).contains(&norm(partner)) {
                    raw_text.to_string()
                } else {
                    format!("{partner}: {raw_text}")
                }
            }
        };
        let text: String = combined.chars().take(300).collect();
        let date = date_col.and_then(|c| as_date(&cells[c])).filter(|d| parse_date(d).is_some()).unwrap_or_else(|| now.clone());
        let signed = amount_col.and_then(|c| bank_amount(&cells[c]));

        let (kind, abs_cents, importable, mut checked, mut message, invoice_match) = match signed {
            Some(cents) if cents < 0 => ("A".to_string(), -cents, !text.trim().is_empty(), !text.trim().is_empty(), String::new(), None),
            Some(cents) if cents > 0 => {
                let matched = digit_runs(&text).into_iter().find(|n| invoice_numbers.contains(n));
                let msg = match matched {
                    Some(n) => format!("Passt zu Rechnung {n} (über Zahlungsimport verbuchen, nicht doppelt)."),
                    None => "Gutschrift / Einnahme (bei Bedarf anhaken).".into(),
                };
                ("E".to_string(), cents, !text.trim().is_empty(), false, msg, matched)
            }
            _ => ("A".to_string(), 0, false, false, "Kein gültiger Betrag gefunden.".into(), None),
        };

        let key = (date.clone(), abs_cents, norm(&text));
        let duplicate = importable && (existing.contains(&key) || !seen_paste.insert(key));
        if duplicate {
            checked = false;
            message = "Mögliches Duplikat: Buchung mit Datum, Betrag und Text existiert bereits.".into();
        }
        let category_id = suggest_category(&text, &history);

        out.push(BankPreviewRow {
            line: *line,
            date,
            text,
            kind,
            amount: Money(abs_cents).to_string(),
            signed_amount: signed.unwrap_or(0),
            category_id,
            invoice_match,
            duplicate,
            importable,
            checked,
            message,
        });
    }

    let ok = out.iter().filter(|r| r.checked).count();
    let importable_count = out.iter().filter(|r| r.importable).count();
    let col = |c: Option<usize>| c.map(|c| c as i64).unwrap_or(-1);
    Ok(json!({
        "header": header,
        "text_column": col(text_col),
        "amount_column": col(amount_col),
        "date_column": col(date_col),
        "partner_column": col(partner_col),
        "rows": out,
        "problems": problems,
        "ok": ok,
        "importable": importable_count,
        "truncated": rows.len() >= MAX_ROWS,
    }))
}

// ---- Core command entry points ------------------------------------------------------------------------------

impl Core {
    pub(crate) fn finance_summary(&self, args: &YearArgs) -> Result<Value> {
        let year = resolve_year(args.year)?;
        self.read(|ctx| build_year_summary(ctx, year))
    }

    pub(crate) fn finance_vat(&self, args: &VatArgs) -> Result<Value> {
        let year = resolve_year(args.year)?;
        self.read(|ctx| build_vat(ctx, year, args.by_payment))
    }

    pub(crate) fn finance_book_recurring(&self, args: &BookRecurringArgs) -> Result<Value> {
        let until = args.until.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(today);
        let created = self.write(|ctx| book_recurring_tx(ctx, &until))?;
        Ok(json!({ "created": created }))
    }

    pub(crate) fn finance_next_income_number(&self, args: &YearArgs) -> Result<Value> {
        let year = resolve_year(args.year)?;
        let number = self.read(|ctx| invoice::next_number(ctx, year))?;
        Ok(json!({ "number": number }))
    }

    pub(crate) fn finance_export_xlsx(&self, args: &ExportYearArgs) -> Result<Value> {
        let year = resolve_year(args.year)?;
        let target = export_target(&self.data_dir, &args.path)?;
        let bytes = self.read(|ctx| build_xlsx(ctx, year))?;
        write_export(&target, &bytes).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({}))
    }

    pub(crate) fn finance_trips_pdf(&self, args: &YearArgs) -> Result<Value> {
        let year = resolve_year(args.year)?;
        let (pdf, filename) = self.read(|ctx| build_trips_pdf(ctx, year))?;
        Ok(json!({ "pdf": b64(&pdf), "filename": filename }))
    }

    pub(crate) fn finance_trips_export(&self, args: &ExportYearArgs) -> Result<Value> {
        let year = resolve_year(args.year)?;
        let target = export_target(&self.data_dir, &args.path)?;
        let (pdf, _) = self.read(|ctx| build_trips_pdf(ctx, year))?;
        write_export(&target, &pdf).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({}))
    }

    pub(crate) fn finance_bank_preview(&self, args: &BankPreviewArgs) -> Result<Value> {
        self.read(|ctx| bank_preview(ctx, args))
    }

    pub(crate) fn finance_bank_import(&self, args: &BankImportArgs) -> Result<Value> {
        if args.rows.is_empty() {
            return invalid("Nichts zu übernehmen: keine Zeile ist angehakt.");
        }
        let imported = self.write(|ctx| {
            for r in &args.rows {
                let mut patch = Map::new();
                patch.insert("kind".into(), json!(r.kind));
                patch.insert("date".into(), json!(r.date));
                patch.insert("amount".into(), r.amount.clone());
                patch.insert("text".into(), json!(r.text));
                patch.insert("category_id".into(), json!(r.category_id));
                patch.insert("payment_method".into(), json!(r.payment_method));
                patch.insert("vat_rate".into(), json!(r.vat_rate));
                df::save_booking(ctx, None, &patch)?;
            }
            Ok(args.rows.len())
        })?;
        Ok(json!({ "imported": imported }))
    }
}
