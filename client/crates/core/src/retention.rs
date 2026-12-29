//! "Daten vernichten" (Stefan 2026-12-14): the documentation has to be destroyed 10 years after the last session
//! (Psychotherapiegesetz). Sessions, client record, files, invoice PDFs and mail-log entries go; final invoices stay
//! for the accounts without anything that identifies the person. The merge rules (`store`, schema 3) make it
//! irreversible on every synced device, also against changes that arrive later.
//!
//! What this can't reach: the sync server has no way to delete single changes or files, so it keeps the old
//! envelopes and blobs as ciphertext under the practice key. Nor copies outside the app (mails, exports, paper).

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::client::{load_client, ClientView};
use crate::domain::roadmap::remove_client_from_groups;
use crate::domain::{
    Ctx, APPOINTMENT, APPROVED_QUOTA, CLIENT_EVENT, INSURANCE_APPLICATION, INVOICE, MAIL_LOG, REMINDER, REPORT, SESSION, STATUS_FINDING,
    SUPERVISION, TEST_RESULT, TRIP,
};
use crate::error::{err, fail, invalid, Result};
use crate::sync::{registered, SyncFail};
use crate::Core;

/// What the user has to type (and the UI sends).
const CONFIRM: &str = "VERNICHTEN";

#[derive(Debug, Deserialize)]
pub(crate) struct DestroyArgs {
    client_id: String,
    #[serde(default)]
    confirm: String,
}

/// Everything in the caller's transaction.
fn destroy(ctx: &Ctx, client_id: &str) -> Result<Value> {
    load_client(ctx, client_id)?;
    if !ClientView::load(ctx)?.retention_over(client_id) {
        return fail("retention", "Die Daten lassen sich erst 10 Jahre nach der letzten Sitzung und der letzten Rechnung vernichten.");
    }
    let (mut invoices, mut drafts) = (BTreeSet::new(), 0);
    for (id, fields) in ctx.store.list_of_client(INVOICE, client_id)? {
        ctx.store.anonymize_invoice(&id)?;
        if fields.get("finalized_at").is_some_and(|v| !v.is_null()) {
            invoices.insert(id);
        } else {
            // Apps before 0.3 park the anonymisation; the plain delete hides the draft there too.
            ctx.store.delete(INVOICE, &id)?;
            drafts += 1;
        }
    }
    let sessions: BTreeSet<String> = ctx.store.list_of_client(SESSION, client_id)?.into_iter().map(|(id, _)| id).collect();
    for (id, fields) in ctx.store.list(SUPERVISION)? {
        if fields.get("session_id").and_then(Value::as_str).is_some_and(|s| sessions.contains(s)) {
            ctx.store.write(SUPERVISION, &id, [("session_id".to_string(), Value::Null)].into())?;
        }
    }
    for id in &sessions {
        ctx.store.delete(SESSION, id)?;
    }
    for (id, _) in ctx.store.list_of_client(APPOINTMENT, client_id)? {
        ctx.store.delete(APPOINTMENT, &id)?;
    }
    for (id, _) in ctx.store.list_of_client(REMINDER, client_id)? {
        ctx.store.delete(REMINDER, &id)?;
    }
    for (id, _) in ctx.store.list_of_client(REPORT, client_id)? {
        ctx.store.destroy_report(&id)?;
    }
    for rtype in [STATUS_FINDING, TEST_RESULT, INSURANCE_APPLICATION, APPROVED_QUOTA, CLIENT_EVENT] {
        for (id, _) in ctx.store.list_of_client(rtype, client_id)? {
            ctx.store.delete(rtype, &id)?;
        }
    }
    remove_client_from_groups(ctx, client_id)?;
    for (id, _) in ctx.store.list_of_client(TRIP, client_id)? {
        // Keep the accounting trip in Fahrtenbuch, only unlink the destroyed client.
        ctx.store.write(TRIP, &id, [("client_id".to_string(), Value::Null)].into())?;
    }
    let mut mails = 0;
    for (id, fields) in ctx.store.list(MAIL_LOG)? {
        let is = |name: &str, wanted: &dyn Fn(&str) -> bool| fields.get(name).and_then(Value::as_str).is_some_and(wanted);
        if is("client_id", &|c| c == client_id) || is("invoice_id", &|i| invoices.contains(i)) {
            ctx.store.delete(MAIL_LOG, &id)?;
            mails += 1;
        }
    }
    ctx.store.destroy_client(client_id)?;
    Ok(json!({ "sessions": sessions.len(), "invoices": invoices.len(), "drafts": drafts, "mail_log": mails }))
}

impl Core {
    pub(crate) fn client_destroy(&self, args: &DestroyArgs) -> Result<Value> {
        if args.confirm.trim() != CONFIRM {
            return invalid(format!("Zur Bestätigung bitte „{CONFIRM}“ eingeben."));
        }
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        // It can't be undone, so the decision needs the state of all devices: another one may have a newer session.
        let synced = self.read(registered)?;
        if synced {
            self.run_sync_locked().map_err(|e| match e {
                SyncFail::Off | SyncFail::Offline => err("offline", "Zum Vernichten ist eine Verbindung zum Sync-Server nötig, damit der Stand aller Geräte bekannt ist."),
                other => other.into_error(),
            })?;
        }
        let counts = self.write(|ctx| destroy(ctx, &args.client_id))?;
        self.read(crate::wipe::clean_up)?;
        if synced {
            // Tell the server at once; if that fails, the next sync does it.
            let _ = self.run_sync_locked();
        }
        Ok(counts)
    }
}
