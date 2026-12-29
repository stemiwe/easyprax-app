//! Payment reminder records (Mahnungen, levels 1..=3). Creation, PDF rendering and sending live in `crate::invoices`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::invoice::load_invoice;
use super::{load, out, Ctx, CLIENT, INVOICE, REMINDER};
use crate::error::{fail, not_found, Result};
use crate::util::Money;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Reminder {
    pub(crate) client_id: String,
    pub(crate) invoice_id: String,
    /// 1 = Zahlungserinnerung, 2 = 1. Mahnung, 3 = 2. Mahnung.
    pub(crate) level: u8,
    pub(crate) date: String,
    pub(crate) due_on: String,
    pub(crate) fee: Money,
    pub(crate) body: String,
    pub(crate) sent_at: Option<String>,
    /// Stored blob reference (with key) of the reminder PDF; never shown to the UI.
    pub(crate) pdf: Value,
    pub(crate) created_at: String,
}

pub(crate) fn missing() -> crate::CoreError {
    not_found("Diese Mahnung gibt es nicht (mehr).")
}

pub(crate) fn load_reminder(ctx: &Ctx, id: &str) -> Result<Reminder> {
    load(ctx.store.get(REMINDER, id)?.ok_or_else(missing)?)
}

pub(crate) fn default_body(level: u8) -> &'static str {
    match level {
        1 => "bei der Durchsicht meiner Buchhaltung ist mir aufgefallen, dass die unten angeführte Rechnung noch offen ist. Sollte sich Ihre Überweisung mit diesem Schreiben gekreuzt haben, betrachten Sie diese Erinnerung bitte als gegenstandslos.",
        2 => "leider konnte ich bislang keinen Zahlungseingang für die unten angeführte Rechnung feststellen. Ich ersuche Sie höflich, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.",
        _ => "trotz meiner bisherigen Erinnerungen ist die unten angeführte Rechnung weiterhin unbeglichen. Ich ersuche Sie dringend, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.",
    }
}

pub(crate) fn for_invoice(ctx: &Ctx, invoice_id: &str) -> Result<Vec<(String, Reminder)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(REMINDER)? {
        if f.get("invoice_id").and_then(Value::as_str) == Some(invoice_id) {
            all.push((id, load::<Reminder>(f)?));
        }
    }
    all.sort_by(|a, b| (a.1.level, &a.0).cmp(&(b.1.level, &b.0)));
    Ok(all)
}

struct ReminderView {
    clients: BTreeMap<String, String>,
    invoices: BTreeMap<String, (Option<i64>, Money)>,
}

impl ReminderView {
    fn load(ctx: &Ctx) -> Result<Self> {
        let mut clients = BTreeMap::new();
        for (id, f) in ctx.store.list(CLIENT)? {
            let last = f.get("last_name").and_then(Value::as_str).unwrap_or("");
            let first = f.get("first_name").and_then(Value::as_str).unwrap_or("");
            clients.insert(id, format!("{last} {first}").trim().to_string());
        }
        let mut invoices = BTreeMap::new();
        for (id, f) in ctx.store.list(INVOICE)? {
            let number = f.get("number").and_then(Value::as_i64);
            let amount = f.get("amount").and_then(Money::from_value_signed).unwrap_or_default();
            invoices.insert(id, (number, amount));
        }
        Ok(Self { clients, invoices })
    }

    fn out(&self, id: &str, r: &Reminder) -> Result<Map<String, Value>> {
        let mut map = out(id, r)?;
        map.remove("pdf");
        let (inv_num, inv_amount) = self.invoices.get(&r.invoice_id).copied().unwrap_or((None, Money(0)));
        map.insert("title".into(), json!(easyprax_docs::reminder_title(r.level)));
        map.insert("invoice_number".into(), json!(inv_num));
        map.insert("total".into(), json!(Money(inv_amount.0 + r.fee.0)));
        map.insert("client_name".into(), json!(self.clients.get(&r.client_id).cloned().unwrap_or_default()));
        Ok(map)
    }
}

pub(crate) fn get(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    ReminderView::load(ctx)?.out(id, &load_reminder(ctx, id)?)
}

pub(crate) fn list(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let view = ReminderView::load(ctx)?;
    let rows = match client_id {
        Some(cid) => ctx.store.list_of_client(REMINDER, cid)?,
        None => ctx.store.list(REMINDER)?,
    };
    let mut all = Vec::new();
    for (id, f) in rows {
        all.push((id, load::<Reminder>(f)?));
    }
    all.sort_by(|a, b| (&b.1.date, b.1.level, &b.0).cmp(&(&a.1.date, a.1.level, &a.0)));
    all.iter().map(|(id, r)| view.out(id, r)).collect()
}

pub(crate) fn remove(ctx: &Ctx, id: &str) -> Result<()> {
    let rem = load_reminder(ctx, id)?;
    if rem.sent_at.is_some() {
        return fail("already_sent", "Eine verschickte Mahnung lässt sich nicht löschen.");
    }
    // Verify invoice still exists or just allow deleting unsent reminder.
    let _ = load_invoice(ctx, &rem.invoice_id);
    ctx.store.delete(REMINDER, id)
}
