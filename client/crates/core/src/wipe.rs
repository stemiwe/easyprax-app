//! "Daten löschen" (Einstellungen → Daten löschen, Stefan 2026-12-08): removes the practice's working data in one
//! go, through the normal store deletes, so the tombstones reach every synced device and nothing revives there.
//! Final invoices stay: the merge rules never delete one (§ 132 BAO, and every device must agree on it), so they
//! and the clients they belong to are kept and counted. With `settings` the practice settings go back to what a
//! new practice gets (`practice::seed`), the practice name kept. Vault, keys, devices and sync settings are never
//! touched. Attached files of what was deleted are removed from this device after the commit.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::practice::Practice;
use crate::domain::{
    finance, load, reports, settings, store_diff, Ctx, APPOINTMENT, APPROVED_QUOTA, BOOKING, BOOKING_CATEGORY, CLIENT, CLIENT_EVENT,
    CLIENT_FIELD, CLIENT_GROUP, INSURANCE_APPLICATION, INSURER_FORM, INVOICE, MAIL_LOG, MAIL_TEMPLATE, MEET_ROOM, MILEAGE_RATE, PRACTICE,
    RECURRING_BOOKING, REMINDER, REPORT, REPORT_TEMPLATE, SESSION, SESSION_DURATION, SESSION_FIELD, SESSION_KIND, STATUS_CATEGORY,
    STATUS_FINDING, SUPERVISION, TEST_CATALOG_ENTRY, TEST_RESULT, TRAINING, TRIP, WAITLIST_ENTRY,
};
use crate::error::{internal, invalid, Result};
use crate::store::{Fields, ERASED};
use crate::db::{meta_get, meta_set};
use crate::Core;

/// What the user has to type (and the UI sends) before anything goes.
pub(crate) const CONFIRM: &str = "ALLES LÖSCHEN";

#[derive(Debug, Deserialize)]
pub(crate) struct DeleteAllArgs {
    #[serde(default)]
    confirm: String,
    /// Also reset the practice settings.
    #[serde(default)]
    settings: bool,
}

/// Ids of the blobs a record refers to, anywhere in its fields (logo, `files` lists, the PDF).
fn blob_ids(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let (Some(id), Some(_), Some(_)) = (map.get("id").and_then(Value::as_str), map.get("key"), map.get("size")) {
                out.insert(id.to_string());
            }
            map.values().for_each(|v| blob_ids(v, out));
        }
        Value::Array(items) => items.iter().for_each(|v| blob_ids(v, out)),
        _ => {}
    }
}

fn record_blobs(fields: &Fields, out: &mut BTreeSet<String>) {
    fields.values().for_each(|v| blob_ids(v, out));
}

fn is_final(fields: &Fields) -> bool {
    fields.get("finalized_at").is_some_and(|v| !v.is_null())
}

const LATER: &str = "later";

/// [`clean_up`] at unlock: also looks again at files that were too new the last time.
pub(crate) fn clean_up_at_unlock(ctx: &Ctx) -> Result<()> {
    if meta_get(ctx.conn(), ERASED)?.as_deref() == Some(LATER) {
        meta_set(ctx.conn(), ERASED, "1")?;
    }
    clean_up(ctx)
}

/// After something was erased (`store::ERASED`): removes waiting changes of deleted records, the keys and files of
/// blobs nothing refers to any more, and rewrites the database file. `secure_delete` overwrites freed cells, but
/// SQLite may leave older copies of moved ones in the pages; VACUUM builds every page anew. Not inside a transaction.
pub(crate) fn clean_up(ctx: &Ctx) -> Result<()> {
    let conn = ctx.conn();
    if meta_get(conn, ERASED)?.as_deref() != Some("1") {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    ctx.store.scrub_queues()?;
    let waiting = crate::blobs::forget_unused(conn, ctx.data_dir)?;
    tx.commit()?;
    crate::blobs::sweep(conn, ctx.data_dir)?;
    // A full disk must not lock the user out: the mark stays, and the next unlock or sync tries again.
    if conn.execute_batch("VACUUM").is_ok() {
        // Files too new to judge: looked at again after the next unlock, not with every sync.
        meta_set(conn, ERASED, if waiting { LATER } else { "0" })?;
    }
    Ok(())
}

/// Deletes inside the caller's transaction; returns the counts and the blobs no live record refers to any more.
fn delete_all(ctx: &Ctx, reset_settings: bool) -> Result<(Value, BTreeSet<String>)> {
    let mut dropped = BTreeSet::new();
    let (mut invoices, mut kept_invoices) = (0, 0);
    let mut keep_clients = BTreeSet::new();
    for (id, fields) in ctx.store.list(INVOICE)? {
        if is_final(&fields) {
            kept_invoices += 1;
            keep_clients.insert(fields.get("client_id").and_then(Value::as_str).unwrap_or("").to_string());
        } else {
            record_blobs(&fields, &mut dropped);
            ctx.store.delete(INVOICE, &id)?;
            invoices += 1;
        }
    }
    let mut sessions = 0;
    for (id, fields) in ctx.store.list(SESSION)? {
        record_blobs(&fields, &mut dropped);
        ctx.store.delete(SESSION, &id)?;
        sessions += 1;
    }
    let (mut clients, mut kept_clients) = (0, 0);
    for (id, fields) in ctx.store.list(CLIENT)? {
        if keep_clients.contains(&id) {
            kept_clients += 1;
            continue;
        }
        record_blobs(&fields, &mut dropped);
        ctx.store.delete(CLIENT, &id)?;
        clients += 1;
    }
    // The optional modules' records (kept even while a module is switched off); trainings carry files.
    let mut supervisions = 0;
    for (id, _) in ctx.store.list(SUPERVISION)? {
        ctx.store.delete(SUPERVISION, &id)?;
        supervisions += 1;
    }
    let mut trainings = 0;
    for (id, fields) in ctx.store.list(TRAINING)? {
        record_blobs(&fields, &mut dropped);
        ctx.store.delete(TRAINING, &id)?;
        trainings += 1;
    }
    let mut mail_log = 0;
    for (id, _) in ctx.store.list(MAIL_LOG)? {
        ctx.store.delete(MAIL_LOG, &id)?;
        mail_log += 1;
    }
    for (id, _) in ctx.store.list(APPOINTMENT)? {
        ctx.store.delete(APPOINTMENT, &id)?;
    }
    for (id, _) in ctx.store.list(MEET_ROOM)? {
        ctx.store.delete(MEET_ROOM, &id)?;
    }
    for (id, fields) in ctx.store.list(REMINDER)? {
        record_blobs(&fields, &mut dropped);
        ctx.store.delete(REMINDER, &id)?;
    }
    for (id, fields) in ctx.store.list(BOOKING)? {
        record_blobs(&fields, &mut dropped);
        ctx.store.delete(BOOKING, &id)?;
    }
    for (id, _) in ctx.store.list(RECURRING_BOOKING)? {
        ctx.store.delete(RECURRING_BOOKING, &id)?;
    }
    for (id, _) in ctx.store.list(TRIP)? {
        ctx.store.delete(TRIP, &id)?;
    }
    for (id, fields) in ctx.store.list(REPORT)? {
        record_blobs(&fields, &mut dropped);
        ctx.store.destroy_report(&id)?;
    }
    for rtype in [STATUS_FINDING, TEST_RESULT, INSURANCE_APPLICATION, APPROVED_QUOTA, WAITLIST_ENTRY, CLIENT_GROUP, CLIENT_EVENT] {
        for (id, _) in ctx.store.list(rtype)? {
            ctx.store.delete(rtype, &id)?;
        }
    }

    if reset_settings {
        for (id, fields) in ctx.store.list(INSURER_FORM)? {
            record_blobs(&fields, &mut dropped);
            ctx.store.delete(INSURER_FORM, &id)?;
        }
        for rtype in [
            SESSION_FIELD,
            SESSION_KIND,
            SESSION_DURATION,
            MAIL_TEMPLATE,
            BOOKING_CATEGORY,
            MILEAGE_RATE,
            REPORT_TEMPLATE,
            STATUS_CATEGORY,
            TEST_CATALOG_ENTRY,
            CLIENT_FIELD,
        ] {
            for (id, _) in ctx.store.list(rtype)? {
                ctx.store.delete(rtype, &id)?;
            }
        }
        settings::seed(ctx)?;
        finance::seed(ctx)?;
        reports::seed(ctx)?;
        let stored = ctx.store.get(PRACTICE, &ctx.practice_key())?.ok_or_else(|| internal("Die Praxisdaten fehlen"))?;
        record_blobs(&stored, &mut dropped);
        let old: Practice = load(stored.clone())?;
        // As `practice::seed` makes it, under the name the practice has now.
        let name = old.name;
        let fresh = Practice { letterhead: name.clone(), sender_name: name.clone(), name, ..Practice::default() };
        store_diff(ctx, PRACTICE, &ctx.practice_key(), Some(&stored), &fresh)?;
    }

    // A blob still referenced by a kept record (a kept client's files, a final invoice's PDF) stays.
    let mut live = BTreeSet::new();
    for rtype in [PRACTICE, CLIENT, SESSION, INVOICE, TRAINING, BOOKING, REMINDER, REPORT, INSURER_FORM] {
        for (_, fields) in ctx.store.list(rtype)? {
            record_blobs(&fields, &mut live);
        }
    }
    dropped.retain(|id| !live.contains(id));
    let counts = json!({
        "clients": clients, "sessions": sessions, "invoices": invoices, "mail_log": mail_log, "supervisions": supervisions, "trainings": trainings,
        "kept_clients": kept_clients, "kept_invoices": kept_invoices, "settings": reset_settings,
    });
    Ok((counts, dropped))
}

impl Core {
    pub(crate) fn delete_all_data(&self, args: &DeleteAllArgs) -> Result<Value> {
        if args.confirm.trim() != CONFIRM {
            return invalid(format!("Zur Bestätigung bitte „{CONFIRM}“ eingeben."));
        }
        let (counts, dropped) = self.write(|ctx| delete_all(ctx, args.settings))?;
        // After the commit: a rollback must never leave a record without its file.
        self.read(|ctx| {
            for id in &dropped {
                crate::blobs::discard(ctx.conn(), ctx.data_dir, id)?;
            }
            clean_up(ctx)
        })?;
        Ok(counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_blob_references_at_any_depth() {
        let mut out = BTreeSet::new();
        let fields: Fields = serde_json::from_value(json!({
            "logo": {"id": "a", "key": "k", "size": 1},
            "files": [{"id": "b", "key": "k", "size": 2, "name": "x"}],
            "client_id": "not-a-blob",
            "other": {"id": "c"},
        }))
        .unwrap();
        record_blobs(&fields, &mut out);
        assert_eq!(out.into_iter().collect::<Vec<_>>(), ["a", "b"]);
    }
}
