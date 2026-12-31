//! Devices and sync settings, device security (disk check, auto-lock, clipboard) and the background tick.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use easyprax_platform::FindingKind;
use easyprax_proto::api::{CreatePracticeRequest, ErrorCode, RegistryAppendRequest};
use easyprax_proto::recovery::{self, RecoveryAuthKey};
use easyprax_proto::registry::Action;
use easyprax_proto::{sha256_bytes, wrap, DeviceId, PracticeKey, RecoveryKey, Registry, Role, SCHEMA_VERSION};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::db::{meta_get, meta_set, meta_u64};
use crate::domain::client::load_client;
use crate::domain::{Ctx, DEVICE};
use crate::error::{err, fail, internal, invalid, locked, not_found, Result};
use crate::state::{load_keyring, registry_entries, save_keyring, save_registry, Mode};
use crate::store::Fields;
use crate::sync::{net_error, seen_seq, server_url, SyncFail};
use crate::transport::{check_server_url, TransportError};
use crate::util::{b64, ms_to_iso, now_ms, unb64};
use crate::Core;

const UNNAMED: &str = "Unbenanntes Gerät";
const CLIPBOARD_SECONDS: u64 = 60;
const DISK_ACK_DAYS: u64 = 30;
/// Background sync: this long after the last attempt when local changes wait, …
const SYNC_AFTER_CHANGE: Duration = Duration::from_secs(4);
/// … and this often otherwise.
const SYNC_INTERVAL: Duration = Duration::from_secs(45);

/// A device's label is a record like any other (type `device`, id = device id), so every device shows it.
pub(crate) fn write_label(ctx: &Ctx, device_id: &str, label: &str) -> Result<()> {
    ctx.store.write(DEVICE, device_id, [("label".to_string(), json!(label))].into())
}

/// Which app this device runs, in its own record: the other devices show who still has to update.
pub(crate) fn write_version(ctx: &Ctx) -> Result<()> {
    let id = ctx.store.device_id.to_string();
    let wanted = [("app_version", json!(env!("CARGO_PKG_VERSION"))), ("app_schema", json!(SCHEMA_VERSION))];
    let have = ctx.store.get(DEVICE, &id)?.unwrap_or_default();
    if wanted.iter().all(|(name, value)| have.get(*name) == Some(value)) {
        return Ok(());
    }
    ctx.store.write(DEVICE, &id, wanted.map(|(name, value)| (name.to_string(), value)).into())
}

/// An app before 0.3 (no record of it) or with an older schema: the sync server refuses it.
fn is_outdated(record: Option<&Fields>) -> bool {
    record.and_then(|f| f.get("app_schema")).and_then(Value::as_u64).unwrap_or(0) < u64::from(SCHEMA_VERSION)
}

/// Labels of the other devices that still have to update (only known, and only needed, with sync).
fn outdated(ctx: &Ctx) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for device in ctx.registry()?.active().filter(|d| d.public.device_id != ctx.store.device_id) {
        let record = ctx.store.get(DEVICE, &device.public.device_id.to_string())?;
        if is_outdated(record.as_ref()) {
            let label = record.as_ref().and_then(|f| f.get("label")).and_then(Value::as_str).filter(|l| !l.is_empty());
            out.push(label.unwrap_or(UNNAMED).to_string());
        }
    }
    Ok(out)
}

fn status(core: &Core) -> Result<Value> {
    let state = core.state();
    let session = state.ready()?;
    let ctx = session.ctx(core.data_dir());
    let url = server_url(session)?;
    let (name, error) = if url.is_empty() {
        ("off", String::new())
    } else if core.syncing.load(Ordering::SeqCst) {
        ("syncing", String::new())
    } else {
        match &state.sync.problem {
            Some(problem) if problem.fatal => ("error", problem.message.clone()),
            Some(problem) => ("offline", problem.message.clone()),
            None => ("idle", String::new()),
        }
    };
    Ok(json!({
        "server_url": url,
        "state": name,
        "error": error,
        "last_sync": meta_get(ctx.conn(), "last_sync")?,
        "pending": ctx.store.pending()?,
        "devices": ctx.registry()?.active().count(),
        "epoch": load_keyring(ctx.conn())?.current().epoch(),
        "update_needed": ctx.store.unapplied()? > 0,
        "outdated": if url.is_empty() { Vec::new() } else { outdated(&ctx)? },
    }))
}

impl Core {
    pub(crate) fn sync_status(&self) -> Result<Value> {
        status(self)
    }

    /// Sets (or clears) the sync server. The first time, the practice that was set up offline is created on
    /// the server: founding registry entry, the practice key wrapped for this device and for the recovery
    /// key; then everything made so far is pushed. `access_code`: the server's one-time code for a new
    /// practice (servers that require none ignore it; empty = none).
    pub(crate) fn sync_configure(&self, url: &str, access_code: &str) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        if url.trim().is_empty() {
            let mut state = self.state();
            meta_set(&state.ready()?.conn, "server_url", "")?;
            state.sync = Default::default();
            drop(state);
            return status(self);
        }
        let url = check_server_url(url)?;
        let transport = (self.options.connect)(&url)?;
        let (generation, create, extra_append) = {
            let state = self.state();
            let session = state.ready()?;
            let conn = &session.conn;
            let (create, extra_append) = if meta_get(conn, "registered")?.as_deref() == Some("1") {
                (None, None)
            } else {
                let entries = registry_entries(conn)?;
                let founding = entries.first().cloned().ok_or_else(|| internal("Geräteliste fehlt"))?;
                let ring = load_keyring(conn)?;
                let wrap_rk = meta_get(conn, "wrap_rk")?.and_then(|t| unb64(&t)).ok_or_else(|| internal("wrap_rk fehlt"))?;
                let wrapped_key = wrap::wrap_pk_for_device(&session.keys.public(), session.practice_id, ring.current(), &session.keys)?;
                let extra = if entries.len() > 1 {
                    let sealed_ring = meta_get(conn, "key_ring")?
                        .and_then(|t| unb64(&t))
                        .unwrap_or_else(|| ring.seal(session.practice_id));
                    Some(RegistryAppendRequest {
                        entries: entries[1..].to_vec(),
                        wrapped_keys: vec![wrapped_key.clone()],
                        wrap_rk: Some(wrap_rk.clone()),
                        key_ring: Some(sealed_ring),
                        pairing_ticket: None,
                    })
                } else {
                    None
                };
                (
                    Some(CreatePracticeRequest {
                        practice_id: session.practice_id,
                        wrapped_key,
                        wrap_rk,
                        founding,
                        access_code: Some(access_code.trim()).filter(|c| !c.is_empty()).map(String::from),
                    }),
                    extra,
                )
            };
            (state.generation, create, extra_append)
        };
        if let Some(request) = &create {
            match transport.create_practice(request) {
                Ok(_) => {}
                // It exists already: an earlier attempt got through and only its answer was lost. The login
                // below shows whether it really is this practice.
                Err(e) if e.code() == Some(ErrorCode::Conflict) => {}
                Err(e) if e.code() == Some(ErrorCode::Forbidden) => {
                    return Err(if access_code.trim().is_empty() {
                        err("access_code", "Dieser Sync-Server braucht für eine neue Praxis einen Zugangscode. Den Code erhalten Sie von easyPrax.")
                    } else {
                        err("access_code", "Der Zugangscode stimmt nicht oder wurde schon verwendet.")
                    });
                }
                Err(e) if e.code() == Some(ErrorCode::RateLimited) && !access_code.trim().is_empty() => {
                    return Err(err("access_code", "Zu viele falsche Zugangscodes. Bitte später noch einmal versuchen."));
                }
                Err(e) => return Err(net_error(e)),
            }
        }
        let login = self.login_open(transport.as_ref(), generation).map_err(|e| match e {
            TransportError::Server(body) if matches!(body.code, ErrorCode::NotFound | ErrorCode::Unauthorized | ErrorCode::Forbidden) => {
                err("invalid", "Dieser Sync-Server kennt die Praxis oder dieses Gerät nicht. Eine Praxis kann nicht auf einen anderen Server umziehen.")
            }
            other => net_error(other),
        })?;
        if let Some(append) = &extra_append {
            match transport.registry_append(&login.token, append) {
                Ok(_) => {}
                // Already pushed in an earlier interrupted attempt: fetch_registry in run_sync_locked verifies head.
                Err(e) if e.code() == Some(ErrorCode::Conflict) => {}
                Err(e) => return Err(net_error(e)),
            }
        }
        {
            let mut state = self.state();
            if state.generation != generation {
                return Err(locked());
            }
            let conn = &state.ready()?.conn;
            meta_set(conn, "server_url", &url)?;
            meta_set(conn, "registered", "1")?;
            state.sync = Default::default();
            state.sync.transport = Some((url, transport));
            let ttl = Duration::from_secs(login.expires_in_secs.saturating_sub(30));
            state.sync.token = Some((Zeroizing::new(login.token), Instant::now() + ttl));
        }
        if let Err(SyncFail::Locked) = self.run_sync_locked() {
            return Err(locked());
        }
        status(self)
    }

    pub(crate) fn sync_now(&self) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        match self.run_sync_locked() {
            Err(SyncFail::Off) => fail("sync_off", "Die Synchronisierung ist nicht eingerichtet."),
            Err(SyncFail::Locked) => Err(locked()),
            // Offline and protocol errors are states, shown by the status.
            _ => status(self),
        }
    }

    /// The devices of the registry with their labels.
    pub(crate) fn devices(&self) -> Result<Value> {
        self.read(|ctx| {
            let registry = ctx.registry()?;
            let added: BTreeMap<String, u64> =
                registry_entries(ctx.conn())?.iter().filter(|e| e.action == Action::Add).map(|e| (e.device.device_id.to_string(), e.at)).collect();
            let records: BTreeMap<String, Fields> = ctx.store.list(DEVICE)?.into_iter().collect();
            let mut out: Vec<(u64, Value)> = registry
                .devices()
                .map(|device| {
                    let id = device.public.device_id.to_string();
                    let record = records.get(&id);
                    let text = |name: &str| record.and_then(|f| f.get(name)).and_then(Value::as_str).filter(|t| !t.is_empty());
                    let this_device = device.public.device_id == ctx.store.device_id;
                    let value = json!({
                        "id": id,
                        "label": text("label").unwrap_or(UNNAMED),
                        "role": if device.role == Role::Admin { "admin" } else { "member" },
                        "this_device": this_device,
                        "version": if this_device { env!("CARGO_PKG_VERSION") } else { text("app_version").unwrap_or("") },
                        "outdated": !this_device && device.is_active() && is_outdated(record),
                        "added_at": ms_to_iso(added.get(&id).copied().unwrap_or(0)),
                        "revoked": !device.is_active(),
                    });
                    (device.added_seq, value)
                })
                .collect();
            out.sort_by_key(|d| d.0);
            Ok(Value::Array(out.into_iter().map(|d| d.1).collect()))
        })
    }

    pub(crate) fn device_rename(&self, id: &str, label: &str) -> Result<Value> {
        let label = label.trim().to_string();
        if label.is_empty() {
            return invalid("Der Name des Geräts fehlt.");
        }
        let mut state = self.state();
        let session = state.ready()?;
        let own = session.keys.device_id().to_string() == id;
        crate::state::in_tx(session, &self.data_dir, |ctx| {
            if !ctx.registry()?.devices().any(|d| d.public.device_id.to_string() == id) {
                return Err(not_found("Dieses Gerät gibt es nicht (mehr)."));
            }
            write_label(ctx, id, &label)
        })?;
        if own {
            state.settings.device_label = label;
            state.settings.save(&self.data_dir)?;
        }
        Ok(json!({}))
    }

    /// Parses and checks that `recovery_key` belongs to this practice (matches the founding recovery key).
    fn check_recovery_key(&self, recovery_key: &str) -> Result<RecoveryKey> {
        let bad = || err("bad_recovery_key", "Der Wiederherstellungsschlüssel stimmt nicht. Bitte alle Gruppen mit dem Blatt vergleichen.");
        let rk = RecoveryKey::from_text(recovery_key).map_err(|_| bad())?;
        let auth = RecoveryAuthKey::derive(&rk);
        let expected = self.read(|ctx| Ok(ctx.registry()?.recovery_public()))?;
        if auth.public() != expected {
            return Err(bad());
        }
        Ok(rk)
    }

    /// Revokes another active device and rotates the practice key to `epoch + 1` in one atomic registry append
    /// (design §4 & §13). Requires the printed recovery key so `wrap_rk` is updated for the new epoch.
    pub(crate) fn device_revoke(&self, id: &str, recovery_key: &str) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let target_id: DeviceId = id.parse().map_err(|_| not_found("Dieses Gerät gibt es nicht (mehr)."))?;
        let rk = self.check_recovery_key(recovery_key)?;
        self.read(|ctx| {
            if target_id == ctx.store.device_id {
                return fail("invalid", "Dieses Gerät kann sich nicht selbst entfernen. Bitte ein anderes Gerät verwenden.");
            }
            let reg = ctx.registry()?;
            if !reg.is_admin(ctx.store.device_id) {
                return fail("forbidden", "Nur ein Verwaltungsgerät darf Geräte entfernen.");
            }
            if !reg.is_active(target_id) {
                return Err(not_found("Dieses Gerät ist nicht mehr aktiv."));
            }
            Ok(())
        })?;

        let net = self.net().map_err(|f| match f {
            SyncFail::Off => err("sync_off", "Zum Entfernen eines Geräts ist eine Verbindung zum Sync-Server nötig."),
            other => other.into_error(),
        })?;
        // Sync first so we have the latest registry head and know the revoked device's last valid device_seq.
        self.run_sync_with(&net).map_err(|f| f.into_error())?;

        let mut attempt = 0;
        let (new_epoch, next_ring, wrap_rk) = loop {
            self.fetch_registry(&net).map_err(|f| f.into_error())?;
            self.refresh_keys(&net).map_err(|f| f.into_error())?;
            let (request, new_epoch, next_ring, wrap_rk) = self.read(|ctx| {
                let reg = ctx.registry()?;
                if !reg.is_active(target_id) {
                    return Err(not_found("Dieses Gerät wurde schon entfernt."));
                }
                let mut ring = load_keyring(ctx.conn())?;
                let new_epoch = reg.current_epoch().max(ring.current().epoch()) + 1;
                let pk_next = PracticeKey::generate(new_epoch);
                ring.insert(pk_next.clone());
                let wrap_rk = recovery::wrap_rk(&rk, net.practice_id, &pk_next);
                let key_ring = ring.seal(net.practice_id);
                let last_seq = seen_seq(ctx, &target_id.to_string())?;
                let entry = Registry::revoke_and_rotate(
                    &reg,
                    ctx.keys,
                    target_id,
                    last_seq,
                    new_epoch,
                    sha256_bytes(&wrap_rk),
                    sha256_bytes(&key_ring),
                    now_ms(),
                )
                .map_err(|e| err("invalid", format!("Gerät lässt sich nicht entfernen ({e}).")))?;
                let mut wrapped_keys = Vec::new();
                for dev in reg.active().filter(|d| d.public.device_id != target_id) {
                    wrapped_keys.push(wrap::wrap_pk_for_device(&dev.public, net.practice_id, &pk_next, ctx.keys)?);
                }
                let req = RegistryAppendRequest {
                    entries: vec![entry],
                    wrapped_keys,
                    wrap_rk: Some(wrap_rk.clone()),
                    key_ring: Some(key_ring),
                    pairing_ticket: None,
                };
                Ok((req, new_epoch, ring, wrap_rk))
            })?;
            match self.authed(&net, |token| net.transport.registry_append(token, &request)) {
                Ok(_) => break (new_epoch, next_ring, wrap_rk),
                Err(e) if e.code() == Some(ErrorCode::Conflict) && attempt < 2 => {
                    attempt += 1;
                    self.run_sync_with(&net).map_err(|f| f.into_error())?;
                }
                Err(e) => return Err(net_error(e)),
            }
        };

        self.write_at(net.generation, |ctx| {
            save_keyring(ctx.conn(), &next_ring)?;
            meta_set(ctx.conn(), "wrap_rk", &b64(&wrap_rk))
        })?;
        self.fetch_registry(&net).map_err(|f| f.into_error())?;
        Ok(json!({ "epoch": new_epoch }))
    }

    /// Rotates the practice key to `epoch + 1` without removing a device ("Praxisschlüssel erneuern").
    /// Works both with a sync server (atomic registry append) and offline for single-device practices.
    pub(crate) fn rotate_key(&self, recovery_key: &str) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let rk = self.check_recovery_key(recovery_key)?;
        let net = match self.net() {
            Ok(net) => Some(net),
            Err(SyncFail::Off) => None,
            Err(other) => return Err(other.into_error()),
        };

        if let Some(net) = net {
            self.run_sync_with(&net).map_err(|f| f.into_error())?;
            let mut attempt = 0;
            let (new_epoch, next_ring, wrap_rk) = loop {
                self.fetch_registry(&net).map_err(|f| f.into_error())?;
                self.refresh_keys(&net).map_err(|f| f.into_error())?;
                let (request, new_epoch, next_ring, wrap_rk) = self.read(|ctx| {
                    let reg = ctx.registry()?;
                    if !reg.is_admin(ctx.store.device_id) {
                        return fail("forbidden", "Nur ein Verwaltungsgerät darf den Praxisschlüssel erneuern.");
                    }
                    let mut ring = load_keyring(ctx.conn())?;
                    let new_epoch = reg.current_epoch().max(ring.current().epoch()) + 1;
                    let pk_next = PracticeKey::generate(new_epoch);
                    ring.insert(pk_next.clone());
                    let wrap_rk = recovery::wrap_rk(&rk, net.practice_id, &pk_next);
                    let key_ring = ring.seal(net.practice_id);
                    let entry = Registry::rotate_key(
                        &reg,
                        ctx.keys,
                        new_epoch,
                        sha256_bytes(&wrap_rk),
                        sha256_bytes(&key_ring),
                        now_ms(),
                    )
                    .map_err(|e| err("invalid", format!("Schlüsselwechsel fehlgeschlagen ({e}).")))?;
                    let mut wrapped_keys = Vec::new();
                    for dev in reg.active() {
                        wrapped_keys.push(wrap::wrap_pk_for_device(&dev.public, net.practice_id, &pk_next, ctx.keys)?);
                    }
                    let req = RegistryAppendRequest {
                        entries: vec![entry],
                        wrapped_keys,
                        wrap_rk: Some(wrap_rk.clone()),
                        key_ring: Some(key_ring),
                        pairing_ticket: None,
                    };
                    Ok((req, new_epoch, ring, wrap_rk))
                })?;
                match self.authed(&net, |token| net.transport.registry_append(token, &request)) {
                    Ok(_) => break (new_epoch, next_ring, wrap_rk),
                    Err(e) if e.code() == Some(ErrorCode::Conflict) && attempt < 2 => attempt += 1,
                    Err(e) => return Err(net_error(e)),
                }
            };
            self.write_at(net.generation, |ctx| {
                save_keyring(ctx.conn(), &next_ring)?;
                meta_set(ctx.conn(), "wrap_rk", &b64(&wrap_rk))
            })?;
            self.fetch_registry(&net).map_err(|f| f.into_error())?;
            return Ok(json!({ "epoch": new_epoch }));
        }

        // Offline / single-device practice: advance registry & keyring locally.
        let new_epoch = self.write(|ctx| {
            let mut entries = registry_entries(ctx.conn())?;
            let mut reg = ctx.registry()?;
            let mut ring = load_keyring(ctx.conn())?;
            let new_epoch = reg.current_epoch().max(ring.current().epoch()) + 1;
            let pk_next = PracticeKey::generate(new_epoch);
            ring.insert(pk_next.clone());
            let wrap_rk = recovery::wrap_rk(&rk, ctx.practice_id, &pk_next);
            let key_ring = ring.seal(ctx.practice_id);
            let entry = Registry::rotate_key(
                &reg,
                ctx.keys,
                new_epoch,
                sha256_bytes(&wrap_rk),
                sha256_bytes(&key_ring),
                now_ms(),
            )
            .map_err(|e| err("invalid", format!("Schlüsselwechsel fehlgeschlagen ({e}).")))?;
            reg.apply(&entry).map_err(|e| internal(format!("Geräteliste ({e})")))?;
            entries.push(entry);
            save_registry(ctx.conn(), &entries, &reg)?;
            save_keyring(ctx.conn(), &ring)?;
            meta_set(ctx.conn(), "wrap_rk", &b64(&wrap_rk))?;
            meta_set(ctx.conn(), "key_ring", &b64(&key_ring))?;
            Ok(new_epoch)
        })?;
        Ok(json!({ "epoch": new_epoch }))
    }

    // ---- device security ---------------------------------------------------------------------------------------

    /// Is the storage under the app encrypted? Works while locked too.
    pub(crate) fn disk_check(&self, acknowledge: bool) -> Result<Value> {
        let report = easyprax_platform::disk_check(&self.data_dir);
        let warnings: Vec<Value> = report
            .findings
            .iter()
            .map(|finding| {
                let (kind, title, advice) = match finding.kind {
                    FindingKind::Root => (
                        "root",
                        "Die Systemfestplatte ist nicht verschlüsselt",
                        "Wer das Gerät in die Hand bekommt, kann die Festplatte auslesen. Abhilfe: das System mit Festplattenverschlüsselung (LUKS) neu einrichten.",
                    ),
                    FindingKind::Home => (
                        "home",
                        "Der Benutzerordner (/home) ist nicht verschlüsselt",
                        "Abhilfe: /home auf ein verschlüsseltes Laufwerk (LUKS) legen.",
                    ),
                    FindingKind::Data => (
                        "data",
                        "Der Speicherort der easyPrax-Daten ist nicht verschlüsselt",
                        "Die Daten von easyPrax sind selbst verschlüsselt, ein verschlüsseltes Laufwerk schützt zusätzlich. Abhilfe: den Datenordner auf ein verschlüsseltes Laufwerk legen.",
                    ),
                    FindingKind::Swap => (
                        "swap",
                        "Die Auslagerungsdatei (Swap) ist nicht verschlüsselt",
                        "Teile des Arbeitsspeichers können unverschlüsselt auf der Festplatte landen. Abhilfe: Swap auf ein verschlüsseltes Laufwerk legen oder zram verwenden.",
                    ),
                    FindingKind::Hibernation => (
                        "hibernation",
                        "Der Ruhezustand schreibt den Arbeitsspeicher unverschlüsselt auf die Festplatte",
                        "Abhilfe: den Ruhezustand (Hibernate) abschalten oder ein verschlüsseltes Swap-Laufwerk dafür einrichten. Bereitschaft (Standby) ist davon nicht betroffen.",
                    ),
                };
                // Windows: the same findings come from BitLocker; the way out is another one.
                let (title, advice) = if cfg!(windows) { windows_advice(finding.kind) } else { (title, advice) };
                json!({ "kind": kind, "title": title, "detail": format!("{} {advice}", finding.detail.trim()).trim() })
            })
            .collect();
        let mut state = self.state();
        if acknowledge {
            state.ready()?;
            state.settings.disk_ack_at = Some(now_ms());
            state.settings.save(&self.data_dir)?;
        }
        let fresh = |at: u64| now_ms().saturating_sub(at) < DISK_ACK_DAYS * 24 * 3600 * 1000;
        Ok(json!({ "warnings": warnings, "acknowledged": state.settings.disk_ack_at.is_some_and(fresh), "supported": report.supported }))
    }

    pub(crate) fn set_auto_lock(&self, minutes: i64) -> Result<Value> {
        let mut state = self.state();
        state.ready()?;
        if !(1..=240).contains(&minutes) {
            return invalid("Automatisch sperren: 1 bis 240 Minuten.");
        }
        state.settings.auto_lock_minutes = minutes as u32;
        state.settings.save(&self.data_dir)?;
        state.last_touch = Instant::now();
        Ok(state.app_state())
    }

    pub(crate) fn touch(&self) -> Result<Value> {
        let mut state = self.state();
        state.ready()?;
        state.last_touch = Instant::now();
        Ok(json!({}))
    }

    /// The stage now; locks first when the device was idle for too long.
    pub(crate) fn app_state(&self) -> Value {
        let mut state = self.state();
        auto_lock(&mut state);
        // This device may have been renamed from another one: the label record is the truth.
        let synced = state.ready().ok().and_then(|session| {
            let ctx = session.ctx(&self.data_dir);
            let label = ctx.store.get(DEVICE, &ctx.store.device_id.to_string()).ok().flatten()?.get("label")?.as_str()?.to_string();
            (!label.is_empty()).then_some(label)
        });
        if let Some(label) = synced.filter(|l| *l != state.settings.device_label) {
            state.settings.device_label = label;
            let _ = state.settings.save(&self.data_dir);
        }
        state.app_state()
    }

    pub(crate) fn copy_invoice_password(&self, client_id: &str) -> Result<Value> {
        let password = Zeroizing::new(self.read(|ctx| Ok(load_client(ctx, client_id)?.invoice_password))?);
        self.host.clipboard_set(&password).map_err(|e| err("clipboard", format!("Die Zwischenablage ist nicht verfügbar ({e}).")))?;
        self.state().clipboard = Some((password, Instant::now()));
        Ok(json!({}))
    }
}

fn auto_lock(state: &mut crate::state::State) {
    let limit = Duration::from_secs(u64::from(state.settings.auto_lock_minutes.max(1)) * 60);
    if state.session.as_ref().is_some_and(|s| s.mode != Mode::Joining) && state.last_touch.elapsed() > limit {
        state.lock();
    }
}

/// The shell calls this every few seconds. Nothing here waits on the network while holding the state mutex.
pub(crate) fn tick(core: &Core) {
    // 1. Auto-lock, and what the clipboard needs.
    let (clear, due) = {
        let mut state = core.state();
        auto_lock(&mut state);
        let clear = match &state.clipboard {
            Some((_, since)) if since.elapsed() >= Duration::from_secs(CLIPBOARD_SECONDS) => state.clipboard.take().map(|c| c.0),
            _ => None,
        };
        (clear, sync_due(&state))
    };
    // 2. Clear a copied invoice password, unless the user has copied something else since.
    if let Some(password) = clear {
        if core.host.clipboard_get().as_deref() == Some(password.as_str()) {
            let _ = core.host.clipboard_set("");
        }
    }
    // 3. Background sync, unless a long operation is running anyway.
    //    After syncing (once per day on startup), Sync-enabled practices automatically create & upload an encrypted backup.
    if due {
        if let Ok(_op) = core.op_lock.try_lock() {
            let _ = core.run_sync_locked();
            let _ = core.run_auto_backup_locked(false);
        }
    }
}

fn sync_due(state: &crate::state::State) -> bool {
    let Ok(session) = state.ready() else { return false };
    if server_url(session).map(|u| u.is_empty()).unwrap_or(true) {
        return false;
    }
    if state.sync.problem.as_ref().is_some_and(|p| p.fatal) {
        return false;
    }
    let Some(last) = state.sync.last_attempt else { return true };
    let waiting = session.ctx(std::path::Path::new("")).store.pending().unwrap_or(0) > 0;
    let offline = state.sync.problem.is_some();
    if waiting && !offline {
        // Soon after local changes, but not while the user is still typing them in one after the other.
        let quiet = now_ms().saturating_sub(meta_u64(&session.conn, "last_local_change").unwrap_or(0)) > 1500;
        return quiet && last.elapsed() >= SYNC_AFTER_CHANGE;
    }
    last.elapsed() >= SYNC_INTERVAL
}

/// Title and advice of a disk finding on Windows (BitLocker, on Home editions "Geräteverschlüsselung").
fn windows_advice(kind: FindingKind) -> (&'static str, &'static str) {
    const TURN_ON: &str = "Abhilfe: in den Windows-Einstellungen unter „Datenschutz und Sicherheit“ die Geräteverschlüsselung bzw. BitLocker einschalten und warten, bis die Verschlüsselung abgeschlossen ist.";
    match kind {
        FindingKind::Root | FindingKind::Home => (
            "Das Systemlaufwerk ist nicht mit BitLocker verschlüsselt",
            "Wer das Gerät in die Hand bekommt, kann die Festplatte auslesen. Abhilfe: in den Windows-Einstellungen unter „Datenschutz und Sicherheit“ die Geräteverschlüsselung bzw. BitLocker einschalten und warten, bis die Verschlüsselung abgeschlossen ist.",
        ),
        FindingKind::Data => (
            "Das Laufwerk mit den easyPrax-Daten ist nicht mit BitLocker verschlüsselt",
            "Die Daten von easyPrax sind selbst verschlüsselt, ein verschlüsseltes Laufwerk schützt zusätzlich. Abhilfe: BitLocker für dieses Laufwerk einschalten.",
        ),
        FindingKind::Swap => (
            "Die Auslagerungsdatei ist nicht verschlüsselt",
            "Teile des Arbeitsspeichers können unverschlüsselt auf der Festplatte landen. Abhilfe: BitLocker bzw. die Geräteverschlüsselung für dieses Laufwerk einschalten.",
        ),
        FindingKind::Hibernation => ("Der Ruhezustand schreibt den Arbeitsspeicher unverschlüsselt auf die Festplatte", TURN_ON),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use serde_json::json;

    use crate::{Core, CoreOptions, Host, KdfParams};

    #[derive(Default)]
    struct Clip(Mutex<Option<String>>);

    impl Host for Clip {
        fn clipboard_set(&self, text: &str) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(text.to_string());
            Ok(())
        }
        fn clipboard_get(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
    }

    fn ago(seconds: u64) -> Instant {
        Instant::now().checked_sub(Duration::from_secs(seconds)).expect("the machine has been up long enough")
    }

    #[test]
    fn tick_clears_the_clipboard_and_locks_after_idle() {
        let dir = tempfile::tempdir().unwrap();
        let clip = Arc::new(Clip::default());
        let options = CoreOptions { kdf: KdfParams::INSECURE_TEST, ..CoreOptions::default() };
        let core = Core::with_options(dir.path().to_path_buf(), clip.clone(), options).unwrap();
        let info = core.dispatch("setup_begin", json!({"practice_name": "Praxis", "passphrase": "korrekt pferd batterie 7", "device_label": "Laptop"})).unwrap();
        let mut answers = serde_json::Map::new();
        for index in info["confirm"].as_array().unwrap() {
            answers.insert(index.to_string(), info["groups"][index.as_u64().unwrap() as usize].clone());
        }
        core.dispatch("setup_confirm", json!({ "answers": answers })).unwrap();
        let client = core.dispatch("save", json!({"type": "client", "fields": {"first_name": "Nina", "last_name": "Muster", "started_on": "2026-01-10"}})).unwrap();
        let password = client["invoice_password"].as_str().unwrap().to_string();

        // Still there before the minute is over, gone after it.
        core.dispatch("copy_invoice_password", json!({"client_id": client["id"]})).unwrap();
        core.tick();
        assert_eq!(clip.clipboard_get().as_deref(), Some(password.as_str()));
        core.state().clipboard.as_mut().unwrap().1 = ago(61);
        core.tick();
        assert_eq!(clip.clipboard_get().as_deref(), Some(""));
        assert!(core.state().clipboard.is_none());

        // Something else was copied meanwhile: it is left alone.
        core.dispatch("copy_invoice_password", json!({"client_id": client["id"]})).unwrap();
        clip.clipboard_set("etwas anderes").unwrap();
        core.state().clipboard.as_mut().unwrap().1 = ago(61);
        core.tick();
        assert_eq!(clip.clipboard_get().as_deref(), Some("etwas anderes"));

        // Idle for longer than the setting: locked, by the tick and also when the UI asks first.
        core.state().last_touch = ago(14 * 60);
        core.tick();
        assert_eq!(core.dispatch("app_state", json!({})).unwrap()["stage"], "unlocked");
        core.dispatch("touch", json!({})).unwrap();
        core.state().last_touch = ago(16 * 60);
        core.tick();
        assert_eq!(core.dispatch("list", json!({"type": "client"})).unwrap_err().code, "locked");
        assert_eq!(core.dispatch("app_state", json!({})).unwrap()["stage"], "locked");
        core.dispatch("unlock", json!({"passphrase": "korrekt pferd batterie 7"})).unwrap();
        core.dispatch("set_auto_lock", json!({"minutes": 1})).unwrap();
        core.state().last_touch = ago(61);
        assert_eq!(core.dispatch("app_state", json!({})).unwrap()["stage"], "locked");

        // The acknowledgement of the disk warning runs out after 30 days.
        core.dispatch("unlock", json!({"passphrase": "korrekt pferd batterie 7"})).unwrap();
        assert_eq!(core.dispatch("disk_check_ack", json!({})).unwrap()["acknowledged"], true);
        let old = crate::util::now_ms() - 31 * 24 * 3600 * 1000;
        core.state().settings.disk_ack_at = Some(old);
        assert_eq!(core.dispatch("disk_check", json!({})).unwrap()["acknowledged"], false);
    }
}
