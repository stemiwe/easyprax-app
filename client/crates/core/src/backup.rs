//! Encrypted local backup file (`.easyprax`) and offline restore with the recovery key
//! (`docs/e2e-design.md` §4, `docs/plan-promised-features.md` §1).
//!
//! The backup contains every record (live and tombstones), invoice history, encrypted blobs,
//! and the logical clock, all compressed and encrypted under the current practice key.
//! `wrap_rk` inside the file lets the printed recovery key unwrap the practice key without
//! any server, closing the single-device backup gap.

use std::fs;
use std::io::Read;
use std::path::Path;

use easyprax_proto::api::ErrorCode;
use easyprax_proto::backup::{is_valid_backup_date, open_backup, prune_backup_dates, seal_backup};
use easyprax_proto::recovery::RecoveryAuthKey;
use easyprax_proto::registry::FoundingPin;
use easyprax_proto::{DeviceKeys, RecoveryKey, Registry};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::blobs;
use crate::db::{meta_get, meta_set};
use crate::error::{err, fail, internal, invalid, Result};
use crate::invoices::{export_target, write_export};
use crate::state::{in_tx, load_keyring, save_keyring, save_registry, Mode};
use crate::sync::registered;
use crate::util::{b64, hex, now_iso, now_ms, random, today, unb64};
use crate::vault::{check_passphrase, VaultState};
use crate::Core;

/// Cap on `.easyprax` backup file size read during restore (512 MiB).
const MAX_BACKUP_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Subdirectory under `data_dir` where daily Sync auto-backups are stored (0700).
const AUTO_DIR: &str = "auto-backups";

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BackupDownloadArgs {
    pub(crate) date: String,
    #[serde(default)]
    pub(crate) path: String,
}

fn auto_dir(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join(AUTO_DIR)
}

fn local_auto_backups(data_dir: &Path) -> Vec<(String, u64)> {
    let Ok(entries) = fs::read_dir(auto_dir(data_dir)) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        let Some(date) = s.strip_prefix("auto-").and_then(|x| x.strip_suffix(".easyprax")) else { continue };
        if !is_valid_backup_date(date) {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                out.push((date.to_string(), meta.len()));
            }
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

fn prune_local_auto_backups(data_dir: &Path) -> Vec<String> {
    let all = local_auto_backups(data_dir);
    let dates: Vec<String> = all.into_iter().map(|(d, _)| d).collect();
    let pruned = prune_backup_dates(&dates);
    for d in &pruned {
        let _ = fs::remove_file(auto_dir(data_dir).join(format!("auto-{d}.easyprax")));
    }
    pruned
}

fn wrap_rk_matches_epoch(wrap_rk: &[u8], expected_epoch: u32) -> bool {
    wrap_rk.len() == easyprax_proto::recovery::WRAP_RK_LEN
        && wrap_rk[0] == 1
        && u32::from_be_bytes([wrap_rk[1], wrap_rk[2], wrap_rk[3], wrap_rk[4]]) == expected_epoch
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BackupCreateArgs {
    /// Target `.easyprax` path picked by the Tauri shell's save dialog.
    #[serde(default)]
    pub(crate) path: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BackupRestoreArgs {
    /// Path to `.easyprax` file picked by the Tauri shell's open dialog.
    #[serde(default)]
    pub(crate) path: String,
    /// Alternative base64 payload (used by browser/bridge tests when no native dialog exists).
    #[serde(default)]
    pub(crate) data: String,
    #[serde(default)]
    pub(crate) recovery_key: String,
    #[serde(default)]
    pub(crate) passphrase: String,
    #[serde(default)]
    pub(crate) device_label: String,
}

#[derive(Serialize, Deserialize)]
struct RecordRow {
    rtype: String,
    id: String,
    fields: String,
    hlcs: String,
    deleted_hlc: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct HistoryRow {
    rtype: String,
    id: String,
    hlc: String,
    change: String,
}

#[derive(Serialize, Deserialize)]
struct BlobRow {
    id: String,
    key: String,
    /// Raw encrypted blob bytes (base64), None if not present locally at backup time.
    data: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct BackupPayload {
    version: u32,
    clock: Option<String>,
    records: Vec<RecordRow>,
    history: Vec<HistoryRow>,
    blobs: Vec<BlobRow>,
}

fn is_due(last_backup: Option<&str>, warn_days: u32) -> bool {
    if warn_days == 0 {
        return false;
    }
    last_backup
        .filter(|s| !s.is_empty())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .is_none_or(|dt| (chrono::Utc::now() - dt.with_timezone(&chrono::Utc)).num_days() >= i64::from(warn_days))
}

impl Core {
    /// When the last encrypted backup was made, whether a local backup reminder is due, and Sync auto-backup status.
    pub(crate) fn backup_status(&self) -> Result<Value> {
        self.read(|ctx| {
            let last = meta_get(ctx.conn(), "last_backup")?;
            let last_auto = meta_get(ctx.conn(), "last_auto_backup_at")?;
            let last_cloud = meta_get(ctx.conn(), "last_cloud_backup_date")?;
            let sync_active = registered(ctx)?;
            let warn_days = crate::domain::practice::load_practice(ctx)?.backup_warn_days;
            let local_count = local_auto_backups(&self.data_dir).len();
            Ok(json!({
                "last_backup": last,
                "due": is_due(last.as_deref(), warn_days),
                "warn_days": warn_days,
                "sync_active": sync_active,
                "auto_backup_enabled": sync_active,
                "last_auto_backup": last_auto,
                "last_cloud_backup": last_cloud,
                "local_count": local_count,
                "retention": "7 täglich · 4 wöchentlich · 12 monatlich",
            }))
        })
    }

    /// Seals the current vault into an encrypted `.easyprax` snapshot (caller holds `op_lock`).
    fn seal_snapshot_locked(&self) -> Result<(Vec<u8>, String, usize, usize, usize)> {
        // Ensure we have the up-to-date `wrap_rk` (a paired device from before 0.4 can fetch it from the server).
        let need_wrap = self.read(|ctx| {
            let ring = load_keyring(ctx.conn())?;
            let have = meta_get(ctx.conn(), "wrap_rk")?.and_then(|s| unb64(&s));
            Ok(!have.as_deref().is_some_and(|w| wrap_rk_matches_epoch(w, ring.current().epoch())))
        })?;
        if need_wrap {
            if let Ok(net) = self.net() {
                if let Ok(keys) = self.authed(&net, |token| net.transport.keys(token)) {
                    if let Some(wrap_rk) = keys.wrap_rk {
                        let _ = self.write_at(net.generation, |ctx| meta_set(ctx.conn(), "wrap_rk", &b64(&wrap_rk)));
                    }
                }
            }
        }

        // First try to fetch any remote blobs we don't have locally yet (best-effort if online).
        let remote_blobs: Vec<Value> = self.read(|ctx| {
            let mut stmt = ctx.conn().prepare("SELECT key FROM blobs WHERE file IS NULL")?;
            let rows: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            Ok(rows.into_iter().filter_map(|s| serde_json::from_str::<Value>(&s).ok()).collect())
        })?;
        for reference in &remote_blobs {
            let _ = self.fetch_blob(reference);
        }

        // Snapshot everything inside a single read.
        let (practice_id, ring, wrap_rk, payload, record_count, blob_count, missing_blobs) = self.read(|ctx| {
            let conn = ctx.conn();
            let ring = load_keyring(conn)?;
            let wrap_rk = meta_get(conn, "wrap_rk")?
                .and_then(|s| unb64(&s))
                .filter(|w| wrap_rk_matches_epoch(w, ring.current().epoch()))
                .ok_or_else(|| err("no_wrap_rk", "Für dieses Gerät fehlt der aktuelle Wiederherstellungs-Umschlag (wrap_rk). Bitte einmal synchronisieren oder die Sicherung am Hauptgerät erstellen."))?;
            let clock = meta_get(conn, "clock")?;

            let records: Vec<RecordRow> = {
                let mut stmt = conn.prepare("SELECT type, id, fields, hlcs, deleted_hlc FROM records ORDER BY type, id")?;
                let rows = stmt.query_map([], |r| {
                    Ok(RecordRow { rtype: r.get(0)?, id: r.get(1)?, fields: r.get(2)?, hlcs: r.get(3)?, deleted_hlc: r.get(4)? })
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let history: Vec<HistoryRow> = {
                let mut stmt = conn.prepare("SELECT type, id, hlc, change FROM history ORDER BY type, id, hlc")?;
                let rows = stmt.query_map([], |r| {
                    Ok(HistoryRow { rtype: r.get(0)?, id: r.get(1)?, hlc: r.get(2)?, change: r.get(3)? })
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let blob_rows: Vec<(String, String, Option<String>)> = {
                let mut stmt = conn.prepare("SELECT id, key, file FROM blobs ORDER BY id")?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut blobs_out = Vec::with_capacity(blob_rows.len());
            let mut missing = 0usize;
            for (id, key, file) in blob_rows {
                let data = file
                    .and_then(|f| fs::read(blobs::dir(ctx.data_dir).join(f)).ok())
                    .map(|bytes| b64(&bytes));
                if data.is_none() {
                    missing += 1;
                }
                blobs_out.push(BlobRow { id, key, data });
            }
            let rcount = records.iter().filter(|r| r.deleted_hlc.is_none()).count();
            let bcount = blobs_out.len() - missing;
            let payload = BackupPayload { version: 1, clock, records, history, blobs: blobs_out };
            Ok((ctx.practice_id, ring, wrap_rk, payload, rcount, bcount, missing))
        })?;

        let raw_payload = serde_json::to_vec(&payload)?;
        let now = now_iso();
        let sealed = seal_backup(practice_id, now.clone(), &ring, wrap_rk, &raw_payload)
            .map_err(|e| internal(format!("Sicherung ({e})")))?;
        Ok((sealed, now, record_count, blob_count, missing_blobs))
    }

    /// Creates an encrypted `.easyprax` backup file that only the printed recovery key can open.
    pub(crate) fn backup_create(&self, args: &BackupCreateArgs) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let target = export_target(&self.data_dir, &args.path)?;
        let (sealed, now, record_count, blob_count, missing_blobs) = self.seal_snapshot_locked()?;
        write_export(&target, &sealed).map_err(|e| err("invalid", format!("Die Sicherung lässt sich dort nicht speichern ({e}).")))?;
        self.write(|ctx| meta_set(ctx.conn(), "last_backup", &now))?;
        Ok(json!({
            "size": sealed.len(),
            "records": record_count,
            "blobs": blob_count,
            "missing_blobs": missing_blobs,
            "last_backup": now,
        }))
    }

    /// Runs the daily automatic encrypted backup for Sync subscribers (caller holds `op_lock`).
    /// Writes locally into `<data_dir>/auto-backups/`, prunes via GFS (7d/4w/12m), and uploads to Sync cloud
    /// (gracefully ignoring 404 if the server has not yet been updated with `/v1/backups`).
    pub(crate) fn run_auto_backup_locked(&self, force: bool) -> Result<Option<Value>> {
        let date = today();
        let (sync_active, already_done) = self.read(|ctx| {
            let reg = registered(ctx)?;
            let last_date = meta_get(ctx.conn(), "last_auto_backup_date")?;
            Ok((reg, last_date.as_deref() == Some(date.as_str())))
        })?;
        if !sync_active || (!force && already_done) {
            return Ok(None);
        }
        let (sealed, now, record_count, blob_count, missing_blobs) = self.seal_snapshot_locked()?;
        let dir = auto_dir(&self.data_dir);
        crate::util::create_private_dir(&dir)?;
        let final_path = dir.join(format!("auto-{date}.easyprax"));
        let tmp_path = dir.join(format!("auto-{date}.tmp"));
        crate::util::write_private_file(&tmp_path, &sealed)?;
        fs::rename(&tmp_path, &final_path)?;
        let local_pruned = prune_local_auto_backups(&self.data_dir);

        let mut cloud_uploaded = false;
        let mut cloud_pruned = Vec::new();
        if sealed.len() <= easyprax_proto::backup::MAX_AUTO_BACKUP_BYTES {
            if let Ok(net) = self.net() {
                match self.authed(&net, |token| net.transport.backup_put(token, &date, &sealed)) {
                    Ok(resp) => {
                        cloud_uploaded = true;
                        cloud_pruned = resp.pruned;
                    }
                    Err(e) if e.code() == Some(ErrorCode::NotFound) => {
                        // Older sync server without `/v1/backups`: keep local auto-backup silently.
                    }
                    Err(_) => {
                        // Offline or transient failure: local auto-backup is saved; next sync/day retries cloud.
                    }
                }
            }
        }
        self.write(|ctx| {
            meta_set(ctx.conn(), "last_backup", &now)?;
            meta_set(ctx.conn(), "last_auto_backup_date", &date)?;
            meta_set(ctx.conn(), "last_auto_backup_at", &now)?;
            if cloud_uploaded {
                meta_set(ctx.conn(), "last_cloud_backup_date", &date)?;
            }
            Ok(())
        })?;
        Ok(Some(json!({
            "date": date,
            "size": sealed.len(),
            "records": record_count,
            "blobs": blob_count,
            "missing_blobs": missing_blobs,
            "last_backup": now,
            "cloud_uploaded": cloud_uploaded,
            "local_pruned": local_pruned,
            "cloud_pruned": cloud_pruned,
        })))
    }

    /// Manually triggers an immediate daily auto-backup + cloud upload + GFS prune (for Sync practices).
    pub(crate) fn backup_auto_run(&self) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        match self.run_auto_backup_locked(true)? {
            Some(v) => Ok(v),
            None => fail("sync_required", "Automatische Cloud-Sicherungen sind nur mit aktivierter Synchronisierung verfügbar."),
        }
    }

    /// Lists available encrypted auto-backup snapshots (local + Sync cloud merged by date, newest first).
    pub(crate) fn backup_list(&self) -> Result<Value> {
        let sync_active = self.read(registered)?;
        let mut by_date: std::collections::BTreeMap<String, (u64, bool, bool)> = std::collections::BTreeMap::new();
        for (date, size) in local_auto_backups(&self.data_dir) {
            by_date.insert(date, (size, true, false));
        }
        let mut cloud_available = false;
        if sync_active {
            if let Ok(net) = self.net() {
                if let Ok(resp) = self.authed(&net, |token| net.transport.backup_list(token)) {
                    cloud_available = true;
                    for b in resp.backups {
                        by_date
                            .entry(b.date)
                            .and_modify(|e| {
                                e.2 = true;
                                if e.0 == 0 {
                                    e.0 = b.size;
                                }
                            })
                            .or_insert((b.size, false, true));
                    }
                }
            }
        }
        let backups: Vec<Value> = by_date
            .into_iter()
            .rev()
            .map(|(date, (size, local, cloud))| json!({ "date": date, "size": size, "local": local, "cloud": cloud }))
            .collect();
        Ok(json!({ "backups": backups, "sync_active": sync_active, "cloud_available": cloud_available }))
    }

    /// Exports one historical encrypted auto-backup (from local cache or Sync cloud) to a user-chosen path.
    pub(crate) fn backup_download(&self, args: &BackupDownloadArgs) -> Result<Value> {
        if !is_valid_backup_date(&args.date) {
            return invalid("Ungültiges Sicherungsdatum.");
        }
        let target = export_target(&self.data_dir, &args.path)?;
        let local_path = auto_dir(&self.data_dir).join(format!("auto-{}.easyprax", args.date));
        let bytes = if local_path.is_file() {
            fs::read(&local_path).map_err(|e| internal(format!("Sicherung lesen ({e})")))?
        } else {
            let net = self.net().map_err(|e| e.into_error())?;
            self.authed(&net, |token| net.transport.backup_get(token, &args.date))
                .map_err(|_| err("not_found", "Diese Sicherung konnte nicht vom Sync-Server geladen werden."))?
        };
        write_export(&target, &bytes).map_err(|e| err("invalid", format!("Die Sicherung lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({ "date": args.date, "size": bytes.len() }))
    }

    /// Restores a practice completely offline from an encrypted `.easyprax` backup file and the recovery key.
    pub(crate) fn backup_restore(&self, args: &BackupRestoreArgs) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.state().occupied() {
            return fail("already_set_up", "Auf diesem Gerät ist schon eine Praxis eingerichtet.");
        }
        let device_label = args.device_label.trim().to_string();
        if device_label.is_empty() {
            return invalid("Der Name des Geräts fehlt.");
        }
        let bad_key = || err("bad_recovery_key", "Der Wiederherstellungsschlüssel stimmt nicht. Bitte alle Gruppen mit dem Blatt vergleichen.");
        let rk = RecoveryKey::from_text(&args.recovery_key).map_err(|_| bad_key())?;
        check_passphrase(&args.passphrase)?;

        let bytes = if !args.path.trim().is_empty() {
            let file = fs::File::open(Path::new(&args.path))
                .map_err(|e| err("invalid", format!("Die Sicherungsdatei ließ sich nicht lesen ({e}).")))?;
            let meta = file
                .metadata()
                .map_err(|e| err("invalid", format!("Die Sicherungsdatei ließ sich nicht lesen ({e}).")))?;
            if meta.len() > MAX_BACKUP_FILE_BYTES {
                return fail("invalid", "Die Sicherungsdatei ist zu groß (höchstens 512 MB).");
            }
            let mut buf = Vec::new();
            file.take(MAX_BACKUP_FILE_BYTES + 1)
                .read_to_end(&mut buf)
                .map_err(|e| err("invalid", format!("Die Sicherungsdatei ließ sich nicht lesen ({e}).")))?;
            if buf.len() as u64 > MAX_BACKUP_FILE_BYTES {
                return fail("invalid", "Die Sicherungsdatei ist zu groß (höchstens 512 MB).");
            }
            buf
        } else if !args.data.trim().is_empty() {
            let buf = unb64(&args.data).ok_or_else(|| err("invalid", "Die Sicherungsdatei ließ sich nicht lesen."))?;
            if buf.len() as u64 > MAX_BACKUP_FILE_BYTES {
                return fail("invalid", "Die Sicherungsdatei ist zu groß (höchstens 512 MB).");
            }
            buf
        } else {
            return invalid("Es wurde keine Sicherungsdatei gewählt.");
        };

        let opened = open_backup(&rk, &bytes).map_err(|e| match e {
            easyprax_proto::Error::Decrypt => err("bad_recovery_key", "Die Sicherung ließ sich mit diesem Wiederherstellungsschlüssel nicht öffnen."),
            easyprax_proto::Error::UnsupportedVersion(_) => err("update_needed", "Die Sicherungsdatei stammt von einer neueren Version von easyPrax."),
            _ => err("invalid", "Die Datei ist keine gültige easyPrax-Sicherungsdatei."),
        })?;
        let payload: BackupPayload = serde_json::from_slice(&opened.payload)
            .map_err(|_| err("invalid", "Der Inhalt der Sicherungsdatei ist beschädigt."))?;

        let practice_id = opened.practice_id;
        let keys = DeviceKeys::generate();
        let founding = Registry::founding(practice_id, &keys, &RecoveryAuthKey::derive(&rk), now_ms());
        let pin = founding.hash(practice_id);
        let registry = Registry::verify(std::slice::from_ref(&founding), practice_id, &FoundingPin::Hash(pin), None)
            .map_err(|e| internal(format!("Geräteliste ({e})")))?;

        let (file, mut session) = self.install(&args.passphrase, VaultState::Recovering, practice_id, &keys, pin, None)?;
        let restored = (|| -> Result<crate::vault::VaultFile> {
            save_keyring(&session.conn, &opened.ring)?;
            save_registry(&session.conn, std::slice::from_ref(&founding), &registry)?;
            meta_set(&session.conn, "wrap_rk", &b64(&opened.wrap_rk))?;
            meta_set(&session.conn, "last_backup", &opened.created_at)?;
            if let Some(clock) = &payload.clock {
                meta_set(&session.conn, "clock", clock)?;
            }

            // Restore all records, invoice history and encrypted blobs in one transaction.
            let blob_dir = blobs::dir(&self.data_dir);
            crate::util::create_private_dir(&blob_dir)?;
            in_tx(&session, &self.data_dir, |ctx| {
                let conn = ctx.conn();
                for r in &payload.records {
                    conn.execute(
                        "INSERT INTO records (type, id, fields, hlcs, deleted_hlc) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![r.rtype, r.id, r.fields, r.hlcs, r.deleted_hlc],
                    )?;
                }
                for h in &payload.history {
                    conn.execute(
                        "INSERT INTO history (type, id, hlc, change) VALUES (?1, ?2, ?3, ?4)",
                        params![h.rtype, h.id, h.hlc, h.change],
                    )?;
                }
                for b in &payload.blobs {
                    let file_name = if let Some(b64_data) = &b.data {
                        let stored = unb64(b64_data).ok_or_else(|| err("invalid", "Beschädigte Datei in der Sicherung."))?;
                        let name = hex(&random::<16>()?);
                        crate::util::write_private_file(&blob_dir.join(&name), &stored)?;
                        Some(name)
                    } else {
                        None
                    };
                    conn.execute(
                        "INSERT OR REPLACE INTO blobs (id, key, file, uploaded) VALUES (?1, ?2, ?3, 0)",
                        params![b.id, b.key, file_name],
                    )?;
                }
                crate::devices::write_label(ctx, &ctx.store.device_id.to_string(), &device_label)?;
                Ok(())
            })?;
            let ready = file.with_payload(VaultState::Ready, &session.vault_key, &session.payload)?;
            crate::vault::write(&self.data_dir, &ready)?;
            Ok(ready)
        })();
        let file = match restored {
            Ok(file) => file,
            Err(e) => {
                drop(session);
                let _ = crate::setup::wipe_files(&self.data_dir);
                return Err(e);
            }
        };

        session.mode = Mode::Ready;
        let mut state = self.state();
        self.adopt(&mut state, file, session, &device_label)?;
        Ok(state.app_state())
    }
}
