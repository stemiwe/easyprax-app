//! Setting up, unlocking and locking a device; passphrase change; recovery with the printed key.

use std::path::Path;
use std::time::Instant;

use easyprax_docs::{recovery_sheet_pdf, RecoverySheet};
use easyprax_proto::api::{ChallengeRequest, ErrorCode, RecoveryLoginRequest, RegistryAppendRequest};
use easyprax_proto::codes::{self, GroupStatus};
use easyprax_proto::recovery::{self, RecoveryAuthKey};
use easyprax_proto::registry::FoundingPin;
use easyprax_proto::{wrap, DeviceKeys, KeyRing, PracticeId, PracticeKey, RecoveryKey, Registry, FIRST_EPOCH};
use serde::Deserialize;
use zeroize::Zeroize;
use serde_json::{json, Map, Value};

use crate::db::meta_set;
use crate::domain::{self, practice};
use crate::error::{err, fail, internal, invalid, Result};
use crate::state::{in_tx, save_keyring, save_registry, Mode, Session, Settings, State};
use crate::sync::net_error;
use crate::transport::check_server_url;
use crate::util::{b64, german_date, now_ms, random, today};
use crate::vault::{self, check_passphrase, PendingSetup, VaultFile, VaultPayload, VaultState};
use crate::Core;

/// Removes everything of an installation from the data directory.
pub(crate) fn wipe_files(dir: &Path) -> Result<()> {
    vault::delete(dir)?;
    crate::db::delete(dir);
    let _ = std::fs::remove_dir_all(crate::blobs::dir(dir));
    Settings::delete(dir);
    Ok(())
}

/// Moves what an earlier, unfinished installation left behind into `abandoned-<time>/` instead of deleting
/// it: whether those files matter cannot be told without their passphrase.
pub(crate) fn set_aside(dir: &Path) -> Result<()> {
    let names = ["vault.json", crate::db::FILE, "practice.db-journal", "blobs", "device.json"];
    if !names.iter().any(|n| dir.join(n).exists()) {
        return Ok(());
    }
    let target = dir.join(format!("abandoned-{}", now_ms()));
    std::fs::create_dir_all(&target)?;
    for name in names {
        if dir.join(name).exists() {
            std::fs::rename(dir.join(name), target.join(name))?;
        }
    }
    Ok(())
}

fn no_setup() -> crate::CoreError {
    err("no_setup", "Es läuft keine Einrichtung.")
}

fn already_set_up<T>() -> Result<T> {
    fail("already_set_up", "Auf diesem Gerät ist schon eine Praxis eingerichtet.")
}

/// Typed text reduced to the characters of a code, as the UI does it (O → 0, I and L → 1).
fn normalize_group(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect()
}

fn recovery_info(practice_id: &str, setup: &PendingSetup) -> Value {
    let groups: Vec<&str> = setup.recovery_key.split('-').collect();
    json!({ "practice_id": practice_id, "groups": groups, "confirm": setup.confirm })
}

#[derive(Deserialize)]
pub(crate) struct SetupArgs {
    #[serde(default)]
    practice_name: String,
    #[serde(default)]
    passphrase: String,
    #[serde(default)]
    device_label: String,
}

#[derive(Deserialize)]
pub(crate) struct RecoverArgs {
    #[serde(default)]
    server_url: String,
    #[serde(default)]
    practice_id: Option<String>,
    #[serde(default)]
    recovery_key: String,
    #[serde(default)]
    passphrase: String,
    #[serde(default)]
    device_label: String,
}

impl Core {
    /// Makes vault file, database and session for a new installation. Slow (Argon2id): call without the
    /// state mutex. Nothing is in `State` yet.
    pub(crate) fn install(
        &self,
        passphrase: &str,
        vault_state: VaultState,
        practice_id: PracticeId,
        keys: &DeviceKeys,
        pin: [u8; 32],
        setup: Option<PendingSetup>,
    ) -> Result<(VaultFile, Session)> {
        let payload = VaultPayload {
            db_key: b64(&random::<32>()?),
            device_keys: b64(&keys.to_vault_bytes()),
            practice_id: practice_id.to_string(),
            founding_pin: b64(&pin),
            setup,
        };
        let (file, key) = vault::create(passphrase, self.options.kdf, vault_state, &payload)?;
        set_aside(&self.data_dir)?;
        vault::write(&self.data_dir, &file)?;
        let session = Session::open(&self.data_dir, &file, key, payload)?;
        Ok((file, session))
    }

    /// Puts a fresh installation into the state.
    pub(crate) fn adopt(&self, state: &mut State, file: VaultFile, session: Session, device_label: &str) -> Result<()> {
        state.settings = Settings { device_label: device_label.to_string(), ..Settings::default() };
        state.settings.save(&self.data_dir)?;
        state.vault = Some(file);
        state.session = Some(session);
        state.sync = Default::default();
        state.generation += 1;
        state.last_touch = Instant::now();
        Ok(())
    }

    /// Back to stage "new": nothing of the installation is left.
    pub(crate) fn reset(&self, state: &mut State) -> Result<()> {
        state.lock();
        state.vault = None;
        state.settings = Settings::default();
        state.sync = Default::default();
        wipe_files(&self.data_dir)
    }

    pub(crate) fn setup_begin(&self, args: SetupArgs) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.state().occupied() {
            return already_set_up();
        }
        let practice_name = args.practice_name.trim().to_string();
        let device_label = args.device_label.trim().to_string();
        if practice_name.is_empty() {
            return invalid("Der Name der Praxis fehlt.");
        }
        if device_label.is_empty() {
            return invalid("Der Name des Geräts fehlt.");
        }
        check_passphrase(&args.passphrase)?;

        let practice_id = PracticeId::new();
        let keys = DeviceKeys::generate();
        let rk = RecoveryKey::generate();
        let pk = PracticeKey::generate(FIRST_EPOCH);
        let founding = Registry::founding(practice_id, &keys, &RecoveryAuthKey::derive(&rk), now_ms());
        let pin = founding.hash(practice_id);
        let registry = Registry::verify(std::slice::from_ref(&founding), practice_id, &FoundingPin::Hash(pin), None)
            .map_err(|e| internal(format!("Geräteliste ({e})")))?;

        // Two different random groups to re-type.
        let pick = random::<2>()?;
        let first = usize::from(pick[0]) % codes::RECOVERY_GROUPS;
        let second = (first + 1 + usize::from(pick[1]) % (codes::RECOVERY_GROUPS - 1)) % codes::RECOVERY_GROUPS;
        let setup = PendingSetup { recovery_key: rk.to_text().to_string(), confirm: [first.min(second), first.max(second)], practice_name };

        let (file, session) = self.install(&args.passphrase, VaultState::Setup, practice_id, &keys, pin, Some(setup.clone()))?;
        save_keyring(&session.conn, &KeyRing::new(pk.clone()))?;
        save_registry(&session.conn, std::slice::from_ref(&founding), &registry)?;
        // The recovery key itself is dropped after the setup; what the server needs from it is made now.
        meta_set(&session.conn, "wrap_rk", &b64(&recovery::wrap_rk(&rk, practice_id, &pk)))?;

        let mut state = self.state();
        self.adopt(&mut state, file, session, &device_label)?;
        Ok(recovery_info(&practice_id.to_string(), &setup))
    }

    fn pending<'a>(&self, state: &'a State) -> Result<(&'a Session, &'a PendingSetup)> {
        let session = state.session.as_ref().filter(|s| s.mode == Mode::Setup).ok_or_else(no_setup)?;
        let setup = session.payload.setup.as_ref().ok_or_else(no_setup)?;
        Ok((session, setup))
    }

    pub(crate) fn setup_info(&self) -> Result<Value> {
        let state = self.state();
        let (session, setup) = self.pending(&state)?;
        Ok(recovery_info(&session.practice_id.to_string(), setup))
    }

    pub(crate) fn setup_recovery_sheet(&self) -> Result<Value> {
        let sheet = {
            let state = self.state();
            let (session, setup) = self.pending(&state)?;
            RecoverySheet {
                practice_name: setup.practice_name.clone(),
                date: german_date(&today()),
                practice_id: session.practice_id.to_string(),
                key: setup.recovery_key.clone(),
                // What "scan the recovery key" reads: the key exactly as printed.
                qr_payload: setup.recovery_key.clone(),
            }
        };
        let mut sheet = sheet;
        let pdf = recovery_sheet_pdf(&sheet);
        sheet.key.zeroize();
        sheet.qr_payload.zeroize();
        let pdf = pdf.map_err(|e| internal(format!("Wiederherstellungsblatt ({e})")))?;
        Ok(json!({ "pdf": b64(&pdf) }))
    }

    pub(crate) fn setup_confirm(&self, answers: &Map<String, Value>) -> Result<Value> {
        let mut state = self.state();
        let (session, setup) = self.pending(&state)?;
        let groups: Vec<&str> = setup.recovery_key.split('-').collect();
        for index in setup.confirm {
            let typed = answers.get(&index.to_string()).and_then(Value::as_str).unwrap_or("");
            if groups.get(index).copied() != Some(normalize_group(typed).as_str()) {
                return fail("recovery_mismatch", format!("Gruppe {} stimmt nicht mit dem Wiederherstellungsblatt überein.", index + 1));
            }
        }
        // The practice starts to exist: its first records, then the vault without the recovery key.
        let name = setup.practice_name.clone();
        let label = state.settings.device_label.clone();
        in_tx(session, &self.data_dir, |ctx| {
            if ctx.store.get(domain::PRACTICE, &ctx.practice_key())?.is_none() {
                practice::seed(ctx, &name)?;
                crate::devices::write_label(ctx, &ctx.store.device_id.to_string(), &label)?;
            }
            Ok(())
        })?;
        let mut payload = session.payload.clone();
        payload.setup = None;
        let file = state.vault.as_ref().ok_or_else(no_setup)?.with_payload(VaultState::Ready, &session.vault_key, &payload)?;
        vault::write(&self.data_dir, &file)?;
        state.vault = Some(file);
        if let Some(session) = state.session.as_mut() {
            session.payload = payload;
            session.mode = Mode::Ready;
        }
        state.last_touch = Instant::now();
        Ok(state.app_state())
    }

    /// Drops a setup that was not confirmed, also from the unlock screen after a restart.
    pub(crate) fn setup_cancel(&self) -> Result<Value> {
        let mut state = self.state();
        if !state.vault.as_ref().is_some_and(|v| v.state == VaultState::Setup) {
            return Err(no_setup());
        }
        self.reset(&mut state)?;
        Ok(state.app_state())
    }

    pub(crate) fn unlock(&self, passphrase: &str) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let file = {
            let state = self.state();
            if state.session.is_some() && state.vault.is_some() {
                return Ok(state.app_state());
            }
            state.vault.clone().filter(|v| v.state.established()).ok_or_else(|| err("not_set_up", "Auf diesem Gerät ist noch keine Praxis eingerichtet."))?
        };
        // Argon2id and opening the database happen outside the mutex: other commands keep answering.
        let key = file.derive(passphrase)?;
        let payload = file.open(&key)?;
        let session = Session::open(&self.data_dir, &file, key, payload)?;
        if session.mode == Mode::Ready {
            crate::state::in_tx(&session, &self.data_dir, |ctx| {
                ctx.store.apply_parked()?;
                crate::domain::settings::ensure_reminder_templates(ctx)?;
                crate::domain::finance::ensure_seeded(ctx)?;
                crate::domain::reports::ensure_seeded(ctx)
            })?;
            crate::blobs::sweep(&session.conn, &self.data_dir)?;
            // Only cleaning: a full disk must not lock the user out. The mark stays, the next unlock tries again.
            let _ = crate::wipe::clean_up_at_unlock(&session.ctx(&self.data_dir));
        }
        let mut state = self.state();
        state.session = Some(session);
        state.generation += 1;
        state.last_touch = Instant::now();
        Ok(state.app_state())
    }

    pub(crate) fn lock(&self) -> Result<Value> {
        let mut state = self.state();
        if state.session.as_ref().is_some_and(|s| s.mode == Mode::Joining) {
            // A join that is locked away could never be finished: drop it.
            self.reset(&mut state)?;
        } else {
            state.lock();
        }
        Ok(state.app_state())
    }

    /// Rewraps the vault under a new passphrase; the database and all keys stay as they are.
    pub(crate) fn change_passphrase(&self, old: &str, new: &str) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let (file, generation) = {
            let state = self.state();
            state.ready()?;
            (state.vault.clone().ok_or_else(crate::error::locked)?, state.generation)
        };
        let payload = file
            .open(&file.derive(old)?)
            .map_err(|e| if e.code == "wrong_passphrase" { err("wrong_passphrase", "Das bisherige Passwort stimmt nicht.") } else { e })?;
        check_passphrase(new)?;
        let (next, key) = vault::create(new, self.options.kdf, file.state, &payload)?;
        let mut state = self.state();
        if state.generation != generation {
            return Err(crate::error::locked());
        }
        vault::write(&self.data_dir, &next)?;
        state.vault = Some(next);
        if let Some(session) = state.session.as_mut() {
            session.vault_key = key;
        }
        Ok(json!({}))
    }

    /// A new device with the recovery sheet: recovery login, practice key from `wrap_rk`, registers itself
    /// as admin, pulls everything.
    pub(crate) fn recover(&self, args: RecoverArgs) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.state().occupied() {
            return already_set_up();
        }
        let url = check_server_url(&args.server_url)?;
        let device_label = args.device_label.trim().to_string();
        if device_label.is_empty() {
            return invalid("Der Name des Geräts fehlt.");
        }
        let bad_key = || err("bad_recovery_key", "Der Wiederherstellungsschlüssel stimmt nicht. Bitte alle Gruppen mit dem Blatt vergleichen.");
        let rk = RecoveryKey::from_text(&args.recovery_key).map_err(|_| bad_key())?;
        check_passphrase(&args.passphrase)?;

        let transport = (self.options.connect)(&url)?;
        let auth = RecoveryAuthKey::derive(&rk);
        let challenge = transport.challenge(&ChallengeRequest::Recovery { recovery_pub: auth.public() }).map_err(|e| {
            if e.code() == Some(ErrorCode::NotFound) {
                err("bad_recovery_key", "Zu diesem Wiederherstellungsschlüssel gibt es auf dem Server keine Praxis.")
            } else {
                net_error(e)
            }
        })?;
        let practice_id = challenge.practice_id;
        if let Some(wanted) = args.practice_id.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            let wanted: PracticeId =
                wanted.parse().or_else(|_| invalid("Die Praxis-Kennung hat nicht die richtige Form (steht auf dem Wiederherstellungsblatt)."))?;
            if wanted != practice_id {
                return invalid("Der Wiederherstellungsschlüssel gehört zu einer anderen Praxis als die eingegebene Praxis-Kennung.");
            }
        }
        let login = transport
            .recovery_login(&RecoveryLoginRequest { practice_id, nonce: challenge.nonce, proof: auth.proof(practice_id, &challenge.nonce) })
            .map_err(net_error)?;
        let mut entries = transport.registry(&login.token).map_err(net_error)?.entries;
        // The chain must start with the founding entry that this recovery key endorsed: nothing else is trusted.
        let mut registry = Registry::verify(&entries, practice_id, &FoundingPin::Recovery(auth.public()), None)
            .map_err(|_| err("server", "Die Geräteliste vom Server passt nicht zu diesem Wiederherstellungsschlüssel."))?;
        if let Some(expected) = registry.wrap_rk_hash() {
            if easyprax_proto::sha256_bytes(&login.wrap_rk) != expected {
                return fail("server", "Der Sync-Server hat einen veralteten oder falschen Wiederherstellungs-Umschlag geliefert.");
            }
        }
        if let Some(expected) = registry.key_ring_hash() {
            if login.key_ring.as_deref().map(easyprax_proto::sha256_bytes) != Some(expected) {
                return fail("server", "Der Sync-Server hat einen veralteten oder falschen Schlüsselbund geliefert.");
            }
        }
        let pk = recovery::unwrap_rk(&rk, practice_id, &login.wrap_rk).map_err(|_| bad_key())?;
        let ring = match &login.key_ring {
            Some(sealed) => KeyRing::open(pk, practice_id, sealed)?,
            None => KeyRing::new(pk),
        };

        // Vault and device keys exist on disk before the server hears of the device. A recovery that was cut
        // off (crash, lost connection) is continued with the same keys, so it never leaves a second device behind.
        let pending = self.state().vault.clone().filter(|v| v.state == VaultState::Recovering);
        let resumed = pending.and_then(|file| {
            let key = file.derive(&args.passphrase).ok()?;
            let payload = file.open(&key).ok()?;
            if payload.practice_id != practice_id.to_string() {
                return None;
            }
            let session = Session::open(&self.data_dir, &file, key, payload).ok()?;
            Some((file, session))
        });
        let (file, mut session) = match resumed {
            Some(found) => found,
            None => {
                let keys = DeviceKeys::generate();
                let made = self.install(&args.passphrase, VaultState::Recovering, practice_id, &keys, registry.founding_hash(), None)?;
                self.state().vault = Some(made.0.clone());
                made
            }
        };
        save_keyring(&session.conn, &ring)?;
        meta_set(&session.conn, "wrap_rk", &b64(&login.wrap_rk))?;
        meta_set(&session.conn, "server_url", &url)?;
        if registry.device(session.keys.device_id()).is_none() {
            let entry = Registry::add_recovered_device(&registry, &auth, session.keys.public(), now_ms()).map_err(|e| internal(format!("Geräteliste ({e})")))?;
            // Wrapped by and for this device: the only wrapped key a recovery token may store.
            let wrapped = wrap::wrap_pk_for_device(&session.keys.public(), practice_id, ring.current(), &session.keys)?;
            transport
                .registry_append(&login.token, &RegistryAppendRequest { entries: vec![entry.clone()], wrapped_keys: vec![wrapped], ..Default::default() })
                .map_err(net_error)?;
            registry.apply(&entry).map_err(|e| internal(format!("Geräteliste ({e})")))?;
            entries.push(entry);
        }
        if !registry.is_active(session.keys.device_id()) {
            return fail("server", "Dieses Gerät wurde aus der Praxis entfernt. Bitte die Wiederherstellung neu beginnen.");
        }
        save_registry(&session.conn, &entries, &registry)?;
        meta_set(&session.conn, "registered", "1")?;
        let own = session.keys.device_id().to_string();
        in_tx(&session, &self.data_dir, |ctx| crate::devices::write_label(ctx, &own, &device_label))?;
        let file = file.with_payload(VaultState::Ready, &session.vault_key, &session.payload)?;
        vault::write(&self.data_dir, &file)?;
        session.mode = Mode::Ready;
        {
            let mut state = self.state();
            self.adopt(&mut state, file, session, &device_label)?;
        }
        // Everything from seq 0. If the connection drops now, the device is set up and catches up later.
        let _ = self.run_sync_locked();
        Ok(self.state().app_state())
    }
}

/// Typing aid for the recovery key: the first group that is invalid or missing, or `ok` when all 14 are
/// there and the checksum fits.
pub(crate) fn recovery_key_check(text: &str) -> Value {
    let statuses = codes::check_groups(text, codes::RECOVERY_GROUPS);
    let bad = statuses.iter().position(|s| *s != GroupStatus::Ok);
    match bad {
        Some(index) => json!({ "ok": false, "bad_group": index }),
        None => json!({ "ok": RecoveryKey::from_text(text).is_ok(), "bad_group": null }),
    }
}
