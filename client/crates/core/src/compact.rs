//! Server-side compaction (`POST /v1/compact`, GDPR Art. 17): replaces historical envelopes up to
//! `head_seq` with admin-signed snapshot envelopes of the current live state and deletes unreferenced
//! blobs from the sync server.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use easyprax_proto::api::{CompactRequest, ErrorCode, MAX_PUSH_BATCHES};
use easyprax_proto::change::{seen_overhead, split_into_batches_with_overhead};
use easyprax_proto::{envelope, BlobId, Change, ChangeBatch, DeviceId, Hlc, Op, RecordId, SCHEMA_VERSION};
use rusqlite::params;
use serde_json::{json, Value};

use crate::db::{meta_set, meta_u64};
use crate::domain::Ctx;
use crate::error::{err, internal, Result};
use crate::state::load_keyring;
use crate::store::INVOICE;
use crate::sync::{all_seen, net_error, SyncFail};
use crate::transport::TransportError;
use crate::util::{now_iso, now_ms};
use crate::Core;

/// Recursively collects every valid [`BlobId`] referenced by a JSON value (any object carrying `"id"`
/// with `"key"` or `"nonce"`, covering `logo`, `signature`, `letterhead_file`, `files`, `medical_files`,
/// `client_info`, `pdf`, `earlier_pdfs`, `receipt`, `file`, and future blob refs).
fn collect_blob_ids(value: &Value, out: &mut BTreeSet<BlobId>) {
    match value {
        Value::Object(map) => {
            if map.contains_key("key") || map.contains_key("nonce") {
                if let Some(id) = map.get("id").and_then(Value::as_str).and_then(|s| s.parse::<BlobId>().ok()) {
                    out.insert(id);
                }
            }
            for v in map.values() {
                collect_blob_ids(v, out);
            }
        }
        Value::Array(items) => {
            for v in items {
                collect_blob_ids(v, out);
            }
        }
        _ => {}
    }
}

/// Every blob id referenced by any live (non-deleted) record in the local database.
pub(crate) fn collect_live_blobs(ctx: &Ctx) -> Result<BTreeSet<BlobId>> {
    let mut out = BTreeSet::new();
    let mut stmt = ctx.conn().prepare("SELECT fields FROM records WHERE deleted_hlc IS NULL")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    for row in rows {
        let value: Value = serde_json::from_str(&row?)?;
        collect_blob_ids(&value, &mut out);
    }
    Ok(out)
}

/// Exports every live record as an `Op::Upsert` change stamped with this device's HLC and splits
/// them into normal-sized [`ChangeBatch`]es with `snapshot = true` (`batches[0]` carries `seen_map`).
pub(crate) fn build_snapshot_batches(ctx: &Ctx, seen_map: &BTreeMap<DeviceId, u64>) -> Result<Vec<ChangeBatch>> {
    let mut stmt = ctx
        .conn()
        .prepare("SELECT type, id, fields FROM records WHERE deleted_hlc IS NULL ORDER BY type, id")?;
    let rows: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;

    let own = ctx.keys.device_id();
    let now = now_ms();
    let mut hlc = ctx.store.next_hlc()?;
    let mut changes = Vec::with_capacity(rows.len());

    for (rtype, id, fields_json) in rows {
        let record_id = RecordId::from_str(&id).map_err(|_| internal("record id"))?;
        let mut fields: BTreeMap<String, Value> = serde_json::from_str(&fields_json)?;
        if rtype == INVOICE {
            // Computed / revision-only markers are recomputed by `fold_invoice`.
            for computed in ["versions", "edited_at", "sent_pdf"] {
                fields.remove(computed);
            }
        }
        hlc = Hlc::now(Some(&hlc), now, own);
        changes.push(Change {
            record_type: rtype,
            record_id,
            op: Op::Upsert,
            fields,
            hlc,
            schema: SCHEMA_VERSION,
        });
    }
    meta_set(ctx.conn(), "clock", &hlc.to_string())?;

    let mut batches = split_into_batches_with_overhead(changes, seen_overhead(seen_map))
        .map_err(|_| err("too_large", "Ein Datensatz ist zu groß für die Server-Bereinigung."))?;
    if batches.is_empty() {
        batches.push(ChangeBatch { changes: Vec::new(), seen: seen_map.clone(), snapshot: true });
    } else {
        for batch in &mut batches {
            batch.snapshot = true;
        }
        batches[0].seen = seen_map.clone();
    }
    Ok(batches)
}

impl Core {
    /// Compacts server history up to the current head into admin-signed snapshot envelopes and
    /// deletes unreferenced server blobs (GDPR Art. 17).
    pub(crate) fn sync_compact(&self) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let net = self.net().map_err(SyncFail::into_error)?;

        for attempt in 0..3 {
            let up_to_seq = self.run_sync_with(&net).map_err(SyncFail::into_error)?;
            let (envelopes, keep_blobs, new_device_seq) = self.write_at(net.generation, |ctx| {
                if !ctx.registry()?.is_admin(net.device.device_id) {
                    return Err(err("forbidden", "Nur ein Verwaltungsgerät kann den Sync-Server bereinigen."));
                }
                if ctx.store.pending()? > 0 {
                    return Err(err("sync_error", "Es warten noch ungesendete Änderungen. Bitte zuerst synchronisieren."));
                }
                let keep_blobs: Vec<BlobId> = collect_live_blobs(ctx)?.into_iter().collect();
                let seen_map = all_seen(ctx)?;
                let batches = build_snapshot_batches(ctx, &seen_map)?;
                if batches.len() > MAX_PUSH_BATCHES {
                    return Err(err("too_large", "Die Praxisdaten überschreiten die maximale Größe für eine Bereinigung."));
                }
                let ring = load_keyring(ctx.conn())?;
                let base_device_seq = meta_u64(ctx.conn(), "device_seq")?;
                let mut envelopes = Vec::with_capacity(batches.len());
                for (i, batch) in batches.iter().enumerate() {
                    let dseq = base_device_seq + 1 + i as u64;
                    envelopes.push(envelope::seal(batch, net.practice_id, ctx.keys, dseq, ring.current())?);
                }
                Ok((envelopes, keep_blobs, base_device_seq + batches.len() as u64))
            })?;

            let req = CompactRequest { up_to_seq, snapshots: envelopes, keep_blobs };
            match self.authed(&net, |token| net.transport.compact(token, &req)) {
                Ok(resp) => {
                    self.write_at(net.generation, |ctx| {
                        meta_set(ctx.conn(), "device_seq", &new_device_seq.to_string())?;
                        meta_set(ctx.conn(), "last_seq", &resp.seq.to_string())?;
                        ctx.conn().execute(
                            "INSERT INTO seen (device_id, device_seq) VALUES (?1, ?2) ON CONFLICT (device_id) DO UPDATE SET device_seq = ?2",
                            params![net.device.device_id.to_string(), new_device_seq as i64],
                        )?;
                        meta_set(ctx.conn(), "last_sync", &now_iso())?;
                        Ok(())
                    })?;
                    return Ok(json!({
                        "seq": resp.seq,
                        "dropped_envelopes": resp.dropped_envelopes,
                        "dropped_blobs": resp.dropped_blobs,
                    }));
                }
                Err(TransportError::Server(body)) if body.code == ErrorCode::NotFound => {
                    return Err(err(
                        "unsupported",
                        "Der Sync-Server unterstützt die Bereinigung noch nicht (Server-Update nötig).",
                    ));
                }
                Err(TransportError::Server(body)) if body.code == ErrorCode::Conflict && attempt < 2 => {
                    continue;
                }
                Err(e) => return Err(net_error(e)),
            }
        }
        Err(err(
            "conflict",
            "Während der Bereinigung hat ein anderes Gerät synchronisiert. Bitte noch einmal versuchen.",
        ))
    }
}
