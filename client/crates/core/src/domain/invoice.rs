//! Invoice records: drafts, defaults, numbers and the computed fields. Finalising, PDFs and mail are in
//! `crate::invoices`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::client::{load_client, Client};
use super::practice::{load_practice, Practice};
use super::session::load_session;
use super::settings;
use super::{load, new_id, out, patched, store_diff, Ctx, BOOKING, CLIENT, INVOICE, MAIL_LOG, SESSION};
use crate::error::{fail, invalid, not_found, Result};
use crate::util::{add_days, is_date, now_iso, split_vat, today, year_of, Money, Units};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Invoice {
    pub(crate) client_id: String,
    pub(crate) number: Option<i64>,
    pub(crate) date: String,
    pub(crate) kind: String,
    /// 0,01 to 999,99 units.
    pub(crate) units: Units,
    #[serde(deserialize_with = "crate::util::deserialize_signed_money")]
    pub(crate) amount: Money,
    pub(crate) payment_method: String,
    pub(crate) due_on: Option<String>,
    pub(crate) show_diagnosis: String,
    pub(crate) remarks: String,
    pub(crate) session_id: Option<String>,
    pub(crate) paid_on: Option<String>,
    pub(crate) last_paid_on: Option<String>,
    pub(crate) finalized_at: Option<String>,
    pub(crate) sent_at: Option<String>,
    pub(crate) sent_to: String,
    pub(crate) created_at: String,
    /// Stored blob reference (with key) of the final PDF; never shown to the UI.
    pub(crate) pdf: Value,
    /// VAT rate in tenths of a percent (`0..=990`, default `0` = VAT-exempt).
    pub(crate) vat_rate: u32,
    /// Set on a Storno invoice: the id of the original finalized invoice being cancelled.
    pub(crate) cancels_id: Option<String>,
    /// Optional cancellation reason on a Storno invoice.
    pub(crate) cancel_reason: String,
    // The invoice's own print texts and switches (Stefan 2026-12-08: an invoice is self-contained). Prefilled from the
    // session's kind when the invoice is made or its session changes, then only these count. `None` = an invoice from
    // before 0.2.2: it prints as it always did (texts from its session's kind, see `invoices::render`).
    /// "Dienstleistung auf Rechnung", one line per line; empty = the built-in wording of `kind`.
    pub(crate) service: Option<String>,
    /// "Zusatztext auf Rechnung": own paragraph under the method (variables, `<b>`/`<i>`/`<u>`).
    pub(crate) extra_text: Option<String>,
    /// Print the client's ICD-10 diagnosis.
    pub(crate) print_diagnosis: Option<bool>,
    /// Print the client's SVNR under the address.
    pub(crate) print_svnr: Option<bool>,
    /// Print street and postcode / town (the name always prints).
    pub(crate) print_address: Option<bool>,
    // Computed by the store from the invoice's changes (`store::fold_revisions`); read, never written back.
    /// When the version that counts was made, if the final invoice was edited.
    #[serde(skip_serializing)]
    pub(crate) edited_at: Option<String>,
    /// All versions with their PDFs, the original first; empty if it was never edited.
    #[serde(skip_serializing)]
    pub(crate) versions: Vec<Value>,
    /// The client's data was destroyed ("Daten vernichten"): only the accounting data is left.
    #[serde(skip_serializing)]
    pub(crate) anonymized: bool,
}

impl Default for Invoice {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            number: None,
            date: String::new(),
            kind: "T".into(),
            units: Units::whole(1),
            amount: Money(0),
            payment_method: "U".into(),
            due_on: None,
            show_diagnosis: String::new(),
            remarks: String::new(),
            session_id: None,
            paid_on: None,
            last_paid_on: None,
            finalized_at: None,
            sent_at: None,
            sent_to: String::new(),
            created_at: String::new(),
            pdf: Value::Null,
            vat_rate: 0,
            cancels_id: None,
            cancel_reason: String::new(),
            service: None,
            extra_text: None,
            print_diagnosis: None,
            print_svnr: None,
            print_address: None,
            edited_at: None,
            versions: Vec::new(),
            anonymized: false,
        }
    }
}

impl Invoice {
    /// Made with 0.2.2 or later: carries its own print texts and switches (else the old derivation applies).
    pub(crate) fn self_contained(&self) -> bool {
        self.service.is_some()
    }

    fn take(&mut self, p: Prefill) {
        self.kind = p.kind;
        self.vat_rate = p.vat_rate;
        self.service = Some(p.service);
        self.extra_text = Some(p.extra_text);
        self.print_diagnosis = Some(p.print_diagnosis);
        self.print_svnr = Some(p.print_svnr);
        self.print_address = Some(p.print_address);
    }

    pub(crate) fn is_storno(&self) -> bool {
        self.cancels_id.is_some()
    }

    pub(crate) fn net_and_vat(&self) -> (Money, Money) {
        let (net, vat) = split_vat(self.amount.0, self.vat_rate);
        (Money(net), Money(vat))
    }

    pub(crate) fn locked(&self) -> bool {
        self.finalized_at.is_some()
    }

    /// Final from an import: no stored PDF. It may still be edited (number and final state stay).
    pub(crate) fn imported(&self) -> bool {
        self.locked() && self.pdf.is_null() && !self.anonymized
    }

    /// Paid on the spot: cash or card.
    pub(crate) fn cash(&self) -> bool {
        self.payment_method != "U"
    }

    pub(crate) fn is_open(&self) -> bool {
        self.locked() && !self.is_storno() && !self.cash() && self.paid_on.is_none()
    }

    /// The due date; without one the invoice counts from its date plus the practice's payment term.
    pub(crate) fn effective_due(&self, practice: &Practice) -> String {
        self.due_on.clone().or_else(|| add_days(&self.date, i64::from(practice.payment_term_days))).unwrap_or_else(|| self.date.clone())
    }

    pub(crate) fn is_overdue(&self, practice: &Practice) -> bool {
        self.is_open() && self.effective_due(practice) < today()
    }

    /// Minutes printed on the invoice: a first talk is half a unit.
    pub(crate) fn minutes(&self, practice: &Practice) -> u32 {
        if self.kind == "E" {
            practice.minutes_per_unit / 2
        } else {
            self.units.times_minutes(practice.minutes_per_unit)
        }
    }

    /// Practice default, overridden by the client, overridden by the invoice.
    pub(crate) fn prints_diagnosis(&self, client: &Client, practice: &Practice) -> bool {
        let choice = if self.show_diagnosis.is_empty() { &client.invoice_diagnosis } else { &self.show_diagnosis };
        if choice.is_empty() {
            practice.show_diagnosis
        } else {
            choice == "J"
        }
    }

    pub(crate) fn method_label(&self) -> &'static str {
        match self.payment_method.as_str() {
            "B" => "Bar",
            "K" => "Karte",
            _ => "Überweisung",
        }
    }
}

pub(crate) fn missing() -> crate::CoreError {
    not_found("Diese Rechnung gibt es nicht (mehr).")
}

pub(crate) fn load_invoice(ctx: &Ctx, id: &str) -> Result<Invoice> {
    load(ctx.store.get(INVOICE, id)?.ok_or_else(missing)?)
}

/// Numbers are YYYYnnn, counted per year: the highest one in use across both invoices and income bookings
/// plus one (2026001, 2026002, …).
pub(crate) fn next_number(ctx: &Ctx, year: i64) -> Result<i64> {
    let start = year * 1000;
    let last: Option<i64> = ctx.conn().query_row(
        "SELECT max(json_extract(fields, '$.number')) FROM records
         WHERE type IN (?1, ?2) AND deleted_hlc IS NULL
           AND json_extract(fields, '$.number') > ?3 AND json_extract(fields, '$.number') < ?4",
        rusqlite::params![INVOICE, BOOKING, start, start + 1000],
        |r| r.get(0),
    )?;
    let next = last.unwrap_or(start) + 1;
    if next >= start + 1000 {
        return invalid(format!("Für {year} sind alle 999 Rechnungsnummern vergeben."));
    }
    Ok(next)
}

/// Returns the Storno invoice id if `invoice_id` has already been cancelled.
pub(crate) fn cancelled_by(ctx: &Ctx, invoice_id: &str) -> Result<Option<String>> {
    for (id, f) in ctx.store.list(INVOICE)? {
        if f.get("cancels_id").and_then(Value::as_str) == Some(invoice_id) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// fee × units for psychotherapy, the plain fee for a first talk or a cancellation fee. A client without an own
/// fee pays the fee of the session duration with these units when the practice set one (Sitzungsdauer).
pub(crate) fn default_amount(client: &Client, practice: &Practice, units: Units, kind: &str, duration_fee: Option<Money>) -> Money {
    let fee = client.unit_fee(practice);
    if kind == "T" {
        match (client.fee, duration_fee) {
            (None, Some(fee)) => fee,
            // fee × units, rounded to whole cents (half up): 90 € × 1,25 = 112,50 €.
            _ => Money(units.times_cents(fee.0)),
        }
    } else {
        fee
    }
}

/// The invoice kind a session stands for: its kind's "Abrechnung als" (a session without kind is psychotherapy).
/// None when the session is gone.
pub(crate) fn kind_of_session(ctx: &Ctx, session_id: &str) -> Result<Option<String>> {
    let Some(fields) = ctx.store.get(SESSION, session_id)? else { return Ok(None) };
    let kind_id = fields.get("kind_id").and_then(Value::as_str).map(str::to_string);
    let kind = match kind_id {
        Some(id) => settings::kinds(ctx)?.into_iter().find(|(i, _)| *i == id).map(|(_, k)| k.invoice_kind()),
        None => None,
    };
    Ok(Some(kind.unwrap_or_else(|| "T".into())))
}

/// The kind an older draft (before 0.2.2) prints with: linked to a session it follows the session's kind; final
/// invoices, drafts without a session and self-contained invoices keep the stored kind.
pub(crate) fn effective_kind(ctx: &Ctx, invoice: &Invoice) -> Result<String> {
    // Since 0.2.2 the kind is set once, when the invoice is made or its session changes.
    if !invoice.locked() && !invoice.self_contained() {
        if let Some(session) = invoice.session_id.as_deref() {
            if let Some(kind) = kind_of_session(ctx, session)? {
                return Ok(kind);
            }
        }
    }
    Ok(invoice.kind.clone())
}

/// Which invoice kind fits a session kind, by its name (older kinds without "Abrechnung als").
pub(crate) fn kind_of_session_kind(name: &str) -> &'static str {
    let name = name.to_lowercase();
    if name.contains("erstgespr") {
        "E"
    } else if name.contains("ausfall") || name.contains("absage") {
        "A"
    } else {
        "T"
    }
}

/// What a new invoice (or one whose session changes) takes over from the session's kind, once.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Prefill {
    /// Print layout: "Abrechnung als" of the kind (or the guess from its name), T without a kind.
    pub(crate) kind: String,
    pub(crate) vat_rate: u32,
    pub(crate) kind_fee: Option<Money>,
    pub(crate) service: String,
    pub(crate) extra_text: String,
    pub(crate) print_diagnosis: bool,
    pub(crate) print_svnr: bool,
    pub(crate) print_address: bool,
}

/// The prefill from a session (its kind) or, without one, from the layout kind given (built-in wording, no extra
/// text). Diagnosis: on for a kind with "Diagnose auf Rechnung", else for psychotherapy as the client / practice
/// setting says (the rule printing followed before 0.2.2). SVNR and address: on.
pub(crate) fn prefill(ctx: &Ctx, client: &Client, practice: &Practice, session_id: Option<&str>, kind: Option<&str>) -> Result<Prefill> {
    let session_kind = match session_id {
        Some(id) => match load_session(ctx, id)?.kind_id {
            Some(kind_id) => settings::kinds(ctx)?.into_iter().find(|(i, _)| *i == kind_id).map(|(_, k)| k),
            None => None,
        },
        None => None,
    };
    let kind = match (&session_kind, session_id) {
        (Some(k), _) => k.invoice_kind(),
        (None, Some(_)) => "T".to_string(),
        (None, None) => kind.filter(|k| !k.is_empty()).unwrap_or("T").to_string(),
    };
    let layout = match kind.as_str() {
        "E" => easyprax_docs::InvoiceKind::FirstTalk,
        "A" => easyprax_docs::InvoiceKind::Cancellation,
        _ => easyprax_docs::InvoiceKind::Therapy,
    };
    let own_name = session_kind.as_ref().map(|k| k.name.trim().to_string()).filter(|n| !n.is_empty());
    let service = own_name.unwrap_or_else(|| easyprax_docs::default_service(layout).join("\n"));
    let legacy_rule = Invoice::default().prints_diagnosis(client, practice);
    let print_diagnosis = session_kind.as_ref().is_some_and(|k| k.invoice_diagnosis) || (kind == "T" && legacy_rule);
    let print_svnr = kind == "T" && !practice.in_training();
    Ok(Prefill {
        extra_text: session_kind.as_ref().map(|k| k.invoice_text.clone()).unwrap_or_default(),
        vat_rate: session_kind.as_ref().map(|k| k.vat_rate).unwrap_or(0),
        kind_fee: session_kind.as_ref().and_then(|k| k.fee),
        kind,
        service,
        print_diagnosis,
        // SVNR only on psychotherapy invoices by default, as before (refundable ones); never in training.
        print_svnr,
        print_address: true,
    })
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DefaultsArgs {
    pub(crate) client_id: String,
    #[serde(default)]
    pub(crate) session_id: Option<String>,
    #[serde(default)]
    pub(crate) kind: Option<String>,
    /// Wanted units; anything that is no valid number of units falls back to the session's or 1.
    #[serde(default)]
    pub(crate) units: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Defaults {
    pub(crate) date: String,
    pub(crate) kind: String,
    pub(crate) units: Units,
    pub(crate) amount: Money,
    pub(crate) payment_method: String,
    pub(crate) due_on: Option<String>,
    pub(crate) vat_rate: u32,
    // the prefill from the session's kind (see `prefill`)
    pub(crate) service: String,
    pub(crate) extra_text: String,
    pub(crate) print_diagnosis: bool,
    pub(crate) print_svnr: bool,
    pub(crate) print_address: bool,
}

fn check_kind(kind: &str) -> Result<()> {
    if matches!(kind, "T" | "E" | "A") {
        Ok(())
    } else {
        invalid("Unbekannte Rechnungsart.")
    }
}

/// What a new invoice starts with: the session's date (else today), the kind from the session's kind ("Abrechnung als"), units from the session's
/// minutes, the amount from the fee, the payment method from the client, the due date from the payment term.
pub(crate) fn defaults(ctx: &Ctx, args: &DefaultsArgs) -> Result<Defaults> {
    let client = load_client(ctx, &args.client_id)?;
    let practice = load_practice(ctx)?;
    let mut kind = args.kind.clone().filter(|k| !k.is_empty());
    let mut units = args.units.as_ref().and_then(Units::from_value).filter(|u| u.within(1, 99999));
    // The invoice's date is the session's date (Stefan 2026-12-08), else today.
    let mut date = today();
    if let Some(session_id) = args.session_id.as_deref().filter(|s| !s.is_empty()) {
        let session = load_session(ctx, session_id)?;
        // The session decides the kind; a kind passed along is ignored.
        kind = kind_of_session(ctx, session_id)?;
        if is_date(&session.date) {
            date = session.date.clone();
        }
        if units.is_none() {
            units = super::session::units_of(&session, practice.minutes_per_unit);
        }
    }
    let kind = kind.unwrap_or_else(|| "T".into());
    check_kind(&kind)?;
    let units = units.filter(|u| u.within(1, 99999)).unwrap_or(Units::whole(1));
    let payment_method = if client.pays_cash { "B" } else { "U" }.to_string();
    let due_on = if payment_method == "U" && practice.payment_term_days > 0 {
        add_days(&date, i64::from(practice.payment_term_days))
    } else {
        None
    };
    let duration_fee = settings::duration_of(ctx, units)?.and_then(|d| d.fee);
    let p = prefill(ctx, &client, &practice, args.session_id.as_deref().filter(|s| !s.is_empty()), Some(&kind))?;
    let amount = p.kind_fee.unwrap_or_else(|| default_amount(&client, &practice, units, &kind, duration_fee));
    Ok(Defaults {
        amount,
        date,
        kind,
        units,
        payment_method,
        due_on,
        vat_rate: p.vat_rate,
        service: p.service,
        extra_text: p.extra_text,
        print_diagnosis: p.print_diagnosis,
        print_svnr: p.print_svnr,
        print_address: p.print_address,
    })
}

/// What the computed fields of many invoices need, read once.
pub(crate) struct InvoiceView {
    practice: Practice,
    client_names: BTreeMap<String, String>,
    /// Live sessions: id → kind id.
    sessions: BTreeMap<String, Option<String>>,
    /// Session kinds: id → (label for lists, invoice kind).
    kinds: BTreeMap<String, (String, String)>,
    failed_mail: BTreeSet<String>,
    /// original invoice id → storno invoice id
    cancelled_by: BTreeMap<String, String>,
    next_numbers: std::cell::RefCell<BTreeMap<i64, i64>>,
}

impl InvoiceView {
    pub(crate) fn load(ctx: &Ctx) -> Result<Self> {
        type Row = (String, Option<String>, Option<String>);
        let ids_and = |rtype: &str, paths: [&str; 2]| -> Result<Vec<Row>> {
            let sql = format!(
                "SELECT id, json_extract(fields, '$.{}'), json_extract(fields, '$.{}') FROM records WHERE type = ?1 AND deleted_hlc IS NULL",
                paths[0], paths[1]
            );
            let mut stmt = ctx.conn().prepare(&sql)?;
            let rows = stmt.query_map([rtype], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        };
        let client_names = ids_and(CLIENT, ["last_name", "first_name"])?
            .into_iter()
            .map(|(id, last, first)| (id, format!("{} {}", last.unwrap_or_default(), first.unwrap_or_default()).trim().to_string()))
            .collect();
        let sessions = ids_and(SESSION, ["kind_id", "kind_id"])?.into_iter().map(|r| (r.0, r.1)).collect();
        let kinds = settings::kinds(ctx)?
            .into_iter()
            .map(|(id, k)| {
                let label = if k.label.trim().is_empty() { k.name.lines().next().unwrap_or_default().trim().to_string() } else { k.label.clone() };
                (id, (label, k.invoice_kind()))
            })
            .collect();
        let mut failed_mail = BTreeSet::new();
        for (_, fields) in ctx.store.list(MAIL_LOG)? {
            if fields.get("ok") == Some(&json!(false)) {
                if let Some(invoice) = fields.get("invoice_id").and_then(Value::as_str) {
                    failed_mail.insert(invoice.to_string());
                }
            }
        }
        let mut cancelled_by = BTreeMap::new();
        for (id, fields) in ctx.store.list(INVOICE)? {
            if let Some(orig) = fields.get("cancels_id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                cancelled_by.insert(orig.to_string(), id);
            }
        }
        Ok(Self { practice: load_practice(ctx)?, client_names, sessions, kinds, failed_mail, cancelled_by, next_numbers: Default::default() })
    }

    fn provisional(&self, ctx: &Ctx, date: &str) -> Result<Option<i64>> {
        let Some(year) = year_of(date) else { return Ok(None) };
        if let Some(n) = self.next_numbers.borrow().get(&year) {
            return Ok(Some(*n));
        }
        // A full number range must not break listing the drafts.
        let next = next_number(ctx, year).unwrap_or(year * 1000 + 999);
        self.next_numbers.borrow_mut().insert(year, next);
        Ok(Some(next))
    }

    pub(crate) fn out(&self, ctx: &Ctx, id: &str, invoice: &Invoice) -> Result<Map<String, Value>> {
        let mut map = out(id, invoice)?;
        map.remove("pdf");
        let session = invoice.session_id.as_ref().filter(|s| self.sessions.contains_key(*s));
        map.insert("session_id".into(), json!(session));
        let locked = invoice.locked();
        // The session's kind, shown instead of the invoice kind; a draft also takes its kind from it (see
        // `effective_kind`), a final invoice keeps the kind it was finalised with.
        let session_kind = session.and_then(|s| self.sessions.get(s)).map(|kind_id| kind_id.as_ref().and_then(|k| self.kinds.get(k)));
        map.insert("session_kind_label".into(), json!(session_kind.flatten().map(|k| &k.0)));
        // What lists show as the service: the first line of the invoice's own text (since 0.2.2), else the label of
        // its session's kind as before (None: the UI shows the built-in name of `kind`).
        let service_label = match &invoice.service {
            Some(text) => text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string),
            None => session_kind.flatten().map(|k| k.0.clone()),
        };
        map.insert("service_label".into(), json!(service_label));
        if let (false, false, Some(kind)) = (locked, invoice.self_contained(), session_kind) {
            map.insert("kind".into(), json!(kind.map(|k| k.1.as_str()).unwrap_or("T")));
        }
        let cancelled_by_id = self.cancelled_by.get(id).cloned();
        let is_storno = invoice.is_storno();
        let is_cancelled = cancelled_by_id.is_some();
        let is_open = invoice.is_open() && !is_cancelled;
        let overdue = is_open && invoice.is_overdue(&self.practice);
        if !locked {
            map.insert("provisional_number".into(), json!(self.provisional(ctx, &invoice.date)?));
        }
        // "überfällig" is not a status of its own (Stefan 2026-12-08): an overdue invoice is open, `is_overdue` on top.
        let status = if is_storno {
            "storno"
        } else if is_cancelled {
            "storniert"
        } else if !locked {
            "entwurf"
        } else if invoice.cash() {
            "bar"
        } else if invoice.paid_on.is_some() {
            "bezahlt"
        } else {
            "offen"
        };
        let (net, vat) = invoice.net_and_vat();
        map.insert("net".into(), json!(net));
        map.insert("vat".into(), json!(vat));
        map.insert("cancelled_by".into(), json!(cancelled_by_id));
        map.insert("locked".into(), json!(locked));
        map.insert("imported".into(), json!(invoice.imported()));
        map.insert("cash".into(), json!(invoice.cash()));
        map.insert("is_open".into(), json!(is_open));
        map.insert("is_overdue".into(), json!(overdue));
        map.insert("status".into(), json!(status));
        map.insert("not_sent".into(), json!(locked && invoice.sent_at.is_none() && self.failed_mail.contains(id)));
        let name = if invoice.anonymized { ANONYMOUS.to_string() } else { self.client_names.get(&invoice.client_id).cloned().unwrap_or_default() };
        map.insert("client_name".into(), json!(name));
        map.insert("anonymized".into(), json!(invoice.anonymized));
        map.insert("edited_at".into(), json!(invoice.edited_at));
        let versions: Vec<Value> = invoice
            .versions
            .iter()
            .map(|v| json!({ "id": v["pdf"]["id"], "at": v["at"], "current": v["current"], "late": v["late"], "sent": v["sent"] }))
            .collect();
        map.insert("versions".into(), json!(versions));
        Ok(map)
    }
}

pub(crate) fn get(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    InvoiceView::load(ctx)?.out(ctx, id, &load_invoice(ctx, id)?)
}

/// Drafts first (newest date first), then final invoices by number, highest first.
pub(crate) fn list(ctx: &Ctx, client_id: Option<&str>, filter: &str) -> Result<Vec<Map<String, Value>>> {
    let view = InvoiceView::load(ctx)?;
    let rows = match client_id {
        Some(client) => ctx.store.list_of_client(INVOICE, client)?,
        None => ctx.store.list(INVOICE)?,
    };
    let mut all = Vec::new();
    for (id, f) in rows {
        let invoice: Invoice = load(f)?;
        let is_open = invoice.is_open() && !view.cancelled_by.contains_key(&id);
        let keep = match filter {
            "draft" => !invoice.locked(),
            "open" => is_open,
            "overdue" => is_open && invoice.is_overdue(&view.practice),
            _ => true,
        };
        if keep {
            all.push((id, invoice));
        }
    }
    all.sort_by(|a, b| match (a.1.number, b.1.number) {
        (None, None) => (&b.1.date, &b.0).cmp(&(&a.1.date, &a.0)),
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some(x), Some(y)) => y.cmp(&x),
    });
    all.iter().map(|(id, i)| view.out(ctx, id, i)).collect()
}

/// Shown instead of the client's name on the invoices of a destroyed record.
pub(crate) const ANONYMOUS: &str = "anonymisiert";

pub(crate) fn anonymized_error() -> crate::CoreError {
    crate::error::err("anonymized", "Diese Rechnung ist anonymisiert: Die Daten der Person wurden vernichtet. Es gibt kein PDF mehr, und sie lässt sich nicht ändern oder verschicken.")
}

/// Whether the invoice has left the house as a mail, so its content is fixed: sent by easyPrax or handed to the
/// mail program (`sent_at`, set together with an `ok` entry in the mail log; either of them counts). A failed
/// sending doesn't count, nor does a printed or saved PDF: the app can't know where that went, so the UI asks.
pub(crate) fn was_sent(ctx: &Ctx, id: &str, invoice: &Invoice) -> Result<bool> {
    let logged = |f: &crate::store::Fields| f.get("invoice_id").and_then(Value::as_str) == Some(id) && f.get("ok") == Some(&json!(true));
    Ok(invoice.sent_at.is_some() || ctx.store.list(MAIL_LOG)?.iter().any(|(_, f)| logged(f)))
}

/// Fields the core alone sets.
const CORE_OWNED: [&str; 10] = ["number", "finalized_at", "sent_at", "sent_to", "paid_on", "last_paid_on", "created_at", "pdf", "cancels_id", "cancel_reason"];

/// Trims the own texts and checks the variables of the extra text (as the session kind's text is checked).
fn check_texts(i: &mut Invoice) -> Result<()> {
    if let Some(service) = &mut i.service {
        *service = service.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string();
        if service.chars().count() > 500 {
            return invalid("Dienstleistung auf Rechnung: höchstens 500 Zeichen.");
        }
    }
    if let Some(text) = &mut i.extra_text {
        *text = text.trim().to_string();
        if text.chars().count() > 2000 {
            return invalid("Zusatztext auf Rechnung: höchstens 2000 Zeichen.");
        }
        super::check_variables(&[text.as_str()], &crate::texts::NAMES, false)?;
    }
    Ok(())
}

pub(crate) fn locked_error() -> crate::CoreError {
    crate::error::err(
        "invoice_locked",
        "Die Rechnung ist abgeschlossen und lässt sich nicht mehr ändern; nur „bezahlt“ lässt sich noch ändern.",
    )
}

/// Creates or changes a draft.
pub(crate) fn save(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(INVOICE, id)?.ok_or_else(missing)?),
        None => None,
    };
    let practice = load_practice(ctx)?;
    let text = |name: &str| patch.get(name).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let base: Invoice = match &stored {
        Some(f) => {
            let invoice: Invoice = load(f.clone())?;
            if invoice.imported() {
                // Old invoices from an import stay editable (Stefan 2026-12-07); number and final state stay.
                return reimport(ctx, id.unwrap_or_default(), patch);
            }
            if invoice.locked() {
                return Err(if invoice.anonymized { anonymized_error() } else { locked_error() });
            }
            invoice
        }
        None => {
            let client_id = text("client_id").unwrap_or_default();
            if ctx.store.get(CLIENT, &client_id)?.is_none() {
                return invalid("Bitte eine Klientin / einen Klienten wählen.");
            }
            let d = defaults(
                ctx,
                &DefaultsArgs { client_id: client_id.clone(), session_id: text("session_id"), kind: text("kind"), units: patch.get("units").cloned() },
            )?;
            Invoice {
                client_id,
                date: d.date,
                kind: d.kind.clone(),
                units: d.units,
                amount: d.amount,
                payment_method: d.payment_method,
                created_at: now_iso(),
                vat_rate: d.vat_rate,
                service: Some(d.service),
                extra_text: Some(d.extra_text),
                print_diagnosis: Some(d.print_diagnosis),
                print_svnr: Some(d.print_svnr),
                print_address: Some(d.print_address),
                ..Invoice::default()
            }
        }
    };
    // A draft linked to another session takes that session's kind over again (Stefan 2026-12-08): kind, texts and
    // print switches; what the same save sets explicitly wins.
    let mut base = base;
    // The kind came from a session just now: it is not taken from the patch.
    let mut kind_from_session = stored.is_none() && text("session_id").is_some();
    if stored.is_some() {
        let new_session = patch.get("session_id").and_then(Value::as_str).filter(|s| Some(*s) != base.session_id.as_deref());
        if let Some(session) = new_session {
            let client_id = text("client_id").unwrap_or_else(|| base.client_id.clone());
            if ctx.store.get(SESSION, session)?.is_some() && ctx.store.get(CLIENT, &client_id)?.is_some() {
                base.take(prefill(ctx, &load_client(ctx, &client_id)?, &practice, Some(session), None)?);
                kind_from_session = true;
            }
        }
    }
    let mut i: Invoice = patched(&base, patch, &CORE_OWNED)?;
    if kind_from_session {
        i.kind = base.kind.clone();
    }
    if ctx.store.get(CLIENT, &i.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if !is_date(&i.date) {
        return invalid("Datum: bitte ein Datum eingeben.");
    }
    check_kind(&i.kind)?;
    if !matches!(i.payment_method.as_str(), "U" | "B" | "K") {
        return invalid("Unbekannte Zahlungsart.");
    }
    if !i.units.within(1, 99999) {
        return invalid("Einheiten: bitte eine Zahl von 0,01 bis 999,99 eingeben.");
    }
    if i.amount.0 < 0 {
        return invalid("Betrag: bitte einen Betrag ab 0 eingeben.");
    }
    if i.vat_rate > 990 {
        return invalid("USt-Satz: 0 bis 99 %.");
    }
    if !matches!(i.show_diagnosis.as_str(), "" | "J" | "N") {
        return invalid("Diagnose angeben: ja, nein oder wie eingestellt.");
    }
    i.remarks = i.remarks.trim().to_string();
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    if let Some(session) = i.session_id.clone() {
        let found = ctx.store.get(SESSION, &session)?;
        if found.is_none() {
            i.session_id = None;
        } else if found.as_ref().and_then(|f| f.get("client_id")).and_then(Value::as_str) != Some(i.client_id.as_str()) {
            return invalid("Die Sitzung gehört zu einer anderen Person.");
        } else if ctx.store.list(INVOICE)?.iter().any(|(other, f)| *other != id && f.get("session_id").and_then(Value::as_str) == Some(&session)) {
            return invalid("Zu dieser Sitzung gibt es schon eine Rechnung.");
        }
    }
    if !i.self_contained() {
        // Older drafts (before 0.2.2) keep the old rule: the kind comes from the linked session; one that loses
        // its session goes back to psychotherapy. Without a session (by hand, or from an import) the kind stays.
        match i.session_id.as_deref() {
            Some(session) => i.kind = kind_of_session(ctx, session)?.unwrap_or_else(|| "T".into()),
            None if base.session_id.is_some() => i.kind = "T".into(),
            None => {}
        }
    }
    check_texts(&mut i)?;
    if i.cash() {
        i.due_on = None;
    } else if stored.is_none() && !patch.contains_key("due_on") && practice.payment_term_days > 0 {
        i.due_on = add_days(&i.date, i64::from(practice.payment_term_days));
    }
    if i.due_on.as_deref().is_some_and(|d| !is_date(d)) {
        return invalid("Fällig am: bitte ein Datum eingeben.");
    }
    store_diff(ctx, INVOICE, &id, stored.as_ref(), &i)?;
    InvoiceView::load(ctx)?.out(ctx, &id, &i)
}

/// A later import overwrites an invoice that came in by an import (final, no stored PDF): the same checks as a
/// draft, written as one `reimport` change (store schema 2). Number, final state and PDF stay.
pub(crate) fn reimport(ctx: &Ctx, id: &str, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = ctx.store.get(INVOICE, id)?.ok_or_else(missing)?;
    let old: Invoice = load(stored.clone())?;
    if !old.imported() {
        return Err(if old.anonymized { anonymized_error() } else { locked_error() });
    }
    let i = patched_final(ctx, &old, patch, &CORE_OWNED)?;
    let changed = super::diff(Some(&stored), &super::to_fields(&i)?);
    if !changed.is_empty() {
        ctx.store.write_reimport(id, changed)?;
    }
    InvoiceView::load(ctx)?.out(ctx, id, &i)
}

/// The next version of a final invoice made in the app, checked but not stored (`invoices::invoice_edit` adds the
/// PDF). Client, session and number stay, and with the number its year.
pub(crate) fn revised(ctx: &Ctx, id: &str, patch: &Map<String, Value>) -> Result<Invoice> {
    let old = load_invoice(ctx, id)?;
    if old.anonymized {
        return Err(anonymized_error());
    }
    if !old.locked() || old.imported() {
        return invalid("Diese Rechnung lässt sich direkt bearbeiten.");
    }
    if old.is_storno() {
        return invalid("Eine Stornorechnung lässt sich nicht bearbeiten.");
    }
    if cancelled_by(ctx, id)?.is_some() {
        return invalid("Eine stornierte Rechnung lässt sich nicht bearbeiten.");
    }
    if was_sent(ctx, id, &old)? {
        return fail("already_sent", "Diese Rechnung wurde schon verschickt und lässt sich nicht mehr bearbeiten.");
    }
    let skip: Vec<&str> = CORE_OWNED.iter().copied().chain(["session_id"]).collect();
    let i = patched_final(ctx, &old, patch, &skip)?;
    if i.client_id != old.client_id {
        return invalid("Zu welcher Person die Rechnung gehört, lässt sich nach dem Abschließen nicht mehr ändern.");
    }
    if year_of(&i.date) != year_of(&old.date) {
        return invalid("Datum: Das Jahr muss gleich bleiben, weil es in der Rechnungsnummer steckt.");
    }
    Ok(i)
}

/// `old` (a final invoice) with the patch laid over it, by the rules of a draft.
fn patched_final(ctx: &Ctx, old: &Invoice, patch: &Map<String, Value>, skip: &[&str]) -> Result<Invoice> {
    let mut i: Invoice = patched(old, patch, skip)?;
    if ctx.store.get(CLIENT, &i.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if !is_date(&i.date) {
        return invalid("Datum: bitte ein Datum eingeben.");
    }
    check_kind(&i.kind)?;
    if !matches!(i.payment_method.as_str(), "U" | "B" | "K") {
        return invalid("Unbekannte Zahlungsart.");
    }
    if !i.units.within(1, 99999) {
        return invalid("Einheiten: bitte eine Zahl von 0,01 bis 999,99 eingeben.");
    }
    if i.amount.0 < 0 {
        return invalid("Betrag: bitte einen Betrag ab 0 eingeben.");
    }
    if i.vat_rate > 990 {
        return invalid("USt-Satz: 0 bis 99 %.");
    }
    if !matches!(i.show_diagnosis.as_str(), "" | "J" | "N") {
        return invalid("Diagnose angeben: ja, nein oder wie eingestellt.");
    }
    i.remarks = i.remarks.trim().to_string();
    check_texts(&mut i)?;
    if i.cash() {
        i.due_on = None;
    }
    if i.due_on.as_deref().is_some_and(|d| !is_date(d)) {
        return invalid("Fällig am: bitte ein Datum eingeben.");
    }
    Ok(i)
}

pub(crate) fn remove(ctx: &Ctx, id: &str) -> Result<()> {
    if load_invoice(ctx, id)?.locked() {
        return fail("invoice_locked", "Eine abgeschlossene Rechnung lässt sich nicht löschen.");
    }
    ctx.store.delete(INVOICE, id)
}

#[derive(Debug, Deserialize)]
pub(crate) struct PaidArgs {
    pub(crate) id: String,
    pub(crate) paid_on: Option<String>,
}

/// Marks a final transfer invoice paid or open again; the last date entered is kept for the next suggestion.
pub(crate) fn set_paid(ctx: &Ctx, args: &PaidArgs) -> Result<Map<String, Value>> {
    let mut invoice = load_invoice(ctx, &args.id)?;
    if !invoice.locked() {
        return invalid("Ein Entwurf kann nicht bezahlt sein: zuerst abschließen.");
    }
    if invoice.is_storno() {
        return invalid("Eine Stornorechnung kann nicht als bezahlt markiert werden.");
    }
    if cancelled_by(ctx, &args.id)?.is_some() {
        return invalid("Eine stornierte Rechnung kann nicht mehr geändert werden.");
    }
    if invoice.cash() {
        return invalid("Bar- und Kartenrechnungen sind mit dem Ausstellen bezahlt.");
    }
    let mut changed = BTreeMap::new();
    if let Some(day) = &args.paid_on {
        if !is_date(day) {
            return invalid("Bezahlt am: bitte ein Datum eingeben.");
        }
        if *day > today() {
            return invalid("Das Zahlungsdatum darf nicht in der Zukunft liegen.");
        }
        invoice.last_paid_on = Some(day.clone());
        changed.insert("last_paid_on".to_string(), json!(day));
    }
    invoice.paid_on = args.paid_on.clone();
    changed.insert("paid_on".to_string(), json!(args.paid_on));
    ctx.store.write(INVOICE, &args.id, changed)?;
    InvoiceView::load(ctx)?.out(ctx, &args.id, &invoice)
}
