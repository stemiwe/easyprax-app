//! What the core holds in memory, and the helpers every command uses to get at an unlocked practice.
//!
//! One mutex guards [`State`]. Commands hold it only for local work (database, PDF); everything that waits
//! on the network or on Argon2 runs without it and re-checks [`State::generation`] afterwards, so a lock in
//! the middle is noticed. Long operations are serialised among themselves by `Core::op_lock`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard};
use std::time::Instant;

use easyprax_proto::registry::{FoundingPin, RegistryHead};
use easyprax_proto::{DeviceKeys, KeyRing, PracticeId, PracticeKey, Registry, RegistryEntry, RegistryState};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::db::{meta_get, meta_set};
use crate::domain::Ctx;
use crate::error::{internal, locked, Result};
use crate::pairing::Pairing;
use crate::store::Store;
use crate::transport::Transport;
use crate::util::{b64, unb64};
use crate::vault::{VaultFile, VaultKey, VaultPayload, VaultState};
use crate::Core;

const SETTINGS_FILE: &str = "device.json";

/// Settings of this installation that are needed before the vault is open. Nothing about clients or the
/// practice; the device label is the user's own name for this device and shown on the unlock screen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) device_label: String,
    pub(crate) auto_lock_minutes: u32,
    /// When the disk-encryption warning was acknowledged (Unix ms).
    pub(crate) disk_ack_at: Option<u64>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { device_label: String::new(), auto_lock_minutes: 15, disk_ack_at: None }
    }
}

impl Settings {
    pub(crate) fn load(dir: &Path) -> Settings {
        std::fs::read_to_string(dir.join(SETTINGS_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub(crate) fn save(&self, dir: &Path) -> Result<()> {
        crate::util::create_private_dir(dir)?;
        let tmp = dir.join(format!("{SETTINGS_FILE}.tmp"));
        crate::util::write_private_file(&tmp, serde_json::to_string_pretty(self)?.as_bytes())?;
        std::fs::rename(tmp, dir.join(SETTINGS_FILE))?;
        Ok(())
    }

    pub(crate) fn delete(dir: &Path) {
        let _ = std::fs::remove_file(dir.join(SETTINGS_FILE));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// A usable practice.
    Ready,
    /// Waiting for `setup_confirm`.
    Setup,
    /// Waiting for the admin device to confirm the pairing; no practice key yet.
    Joining,
}

/// An open vault: database connection and keys. Dropping it closes the database and wipes the keys.
pub(crate) struct Session {
    pub(crate) conn: Connection,
    /// Owned by the session alone: locking drops (and wipes) them at once, whatever else is running.
    pub(crate) keys: DeviceKeys,
    pub(crate) practice_id: PracticeId,
    pub(crate) pin: [u8; 32],
    pub(crate) vault_key: VaultKey,
    pub(crate) payload: VaultPayload,
    pub(crate) mode: Mode,
}

impl Session {
    pub(crate) fn open(dir: &Path, vault: &VaultFile, vault_key: VaultKey, payload: VaultPayload) -> Result<Session> {
        let db_key: Zeroizing<[u8; 32]> =
            Zeroizing::new(unb64(&payload.db_key).and_then(|k| k.try_into().ok()).ok_or_else(|| internal("Datenbankschlüssel"))?);
        let device_bytes = Zeroizing::new(unb64(&payload.device_keys).ok_or_else(|| internal("Geräteschlüssel"))?);
        let keys = DeviceKeys::from_vault_bytes(&device_bytes)?;
        let practice_id: PracticeId = payload.practice_id.parse().map_err(|_| internal("Praxis-Kennung"))?;
        let pin: [u8; 32] = unb64(&payload.founding_pin).and_then(|p| p.try_into().ok()).ok_or_else(|| internal("Registry-Anker"))?;
        let conn = crate::db::open(dir, &db_key)?;
        let mode = match vault.state {
            VaultState::Ready => Mode::Ready,
            VaultState::Setup => Mode::Setup,
            VaultState::Joining | VaultState::Recovering => Mode::Joining,
        };
        Ok(Session { conn, keys, practice_id, pin, vault_key, payload, mode })
    }

    pub(crate) fn ctx<'a>(&'a self, data_dir: &'a Path) -> Ctx<'a> {
        Ctx { store: Store::new(&self.conn, self.keys.device_id()), practice_id: self.practice_id, data_dir, pin: self.pin, keys: &self.keys }
    }
}

/// Why the last sync did not work.
#[derive(Debug, Clone)]
pub(crate) struct Problem {
    /// `true`: the server or the data broke a rule; background sync stops until the user asks again.
    pub(crate) fatal: bool,
    pub(crate) message: String,
}

#[derive(Default)]
pub(crate) struct SyncMem {
    pub(crate) transport: Option<(String, Arc<dyn Transport>)>,
    pub(crate) token: Option<(Zeroizing<String>, Instant)>,
    pub(crate) problem: Option<Problem>,
    pub(crate) last_attempt: Option<Instant>,
}

pub(crate) struct State {
    pub(crate) vault: Option<VaultFile>,
    pub(crate) settings: Settings,
    pub(crate) session: Option<Session>,
    /// Counts every lock, unlock and reset: work that left the mutex compares it before it writes.
    pub(crate) generation: u64,
    pub(crate) last_touch: Instant,
    pub(crate) clipboard: Option<(Zeroizing<String>, Instant)>,
    pub(crate) pairing: Option<Pairing>,
    pub(crate) sync: SyncMem,
    /// Word import: the folder chosen in the shell's dialog, until the vault locks.
    pub(crate) word_dir: Option<std::path::PathBuf>,
}

impl State {
    pub(crate) fn stage(&self) -> &'static str {
        match (&self.vault, &self.session) {
            (None, _) => "new",
            // An unfinished join or recovery from an earlier run: nothing usable, start again.
            (Some(vault), None) if !vault.state.established() => "new",
            (Some(_), None) => "locked",
            (Some(_), Some(s)) => match s.mode {
                Mode::Ready => "unlocked",
                Mode::Setup => "setup_pending",
                Mode::Joining => "new",
            },
        }
    }

    /// A practice is set up here (or being set up in this run): no second setup, join or recovery.
    pub(crate) fn occupied(&self) -> bool {
        self.session.is_some() || self.vault.as_ref().is_some_and(|v| v.state.established())
    }

    /// The open practice, or `locked`.
    pub(crate) fn ready(&self) -> Result<&Session> {
        self.session.as_ref().filter(|s| s.mode == Mode::Ready).ok_or_else(locked)
    }

    /// Closes the database and drops every key.
    pub(crate) fn lock(&mut self) {
        self.session = None;
        self.sync.token = None;
        self.pairing = None;
        self.word_dir = None;
        self.generation += 1;
    }

    pub(crate) fn app_state(&self) -> Value {
        let practice_name = match self.ready() {
            Ok(session) => session
                .conn
                .query_row(
                    "SELECT json_extract(fields, '$.name') FROM records WHERE type = 'practice' AND id = ?1",
                    [session.practice_id.to_string()],
                    |r| r.get::<_, Option<String>>(0),
                )
                .ok()
                .flatten()
                .unwrap_or_default(),
            Err(_) => String::new(),
        };
        json!({
            "stage": self.stage(),
            "practice_name": practice_name,
            "device_label": self.settings.device_label,
            "version": env!("CARGO_PKG_VERSION"),
            "auto_lock_minutes": self.settings.auto_lock_minutes,
        })
    }
}

// ---- what the database keeps about keys and the registry ------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct StoredKey {
    epoch: u32,
    key: String,
}

pub(crate) fn save_keyring(conn: &Connection, ring: &KeyRing) -> Result<()> {
    let keys: Vec<StoredKey> =
        ring.epochs().filter_map(|e| ring.get(e)).map(|pk| StoredKey { epoch: pk.epoch(), key: b64(pk.expose()) }).collect();
    meta_set(conn, "keyring", &Zeroizing::new(serde_json::to_string(&keys)?))
}

pub(crate) fn load_keyring(conn: &Connection) -> Result<KeyRing> {
    let text = Zeroizing::new(meta_get(conn, "keyring")?.ok_or_else(|| internal("Praxisschlüssel fehlt"))?);
    let keys: Vec<StoredKey> = serde_json::from_str(&text)?;
    let mut ring: Option<KeyRing> = None;
    for stored in keys {
        let bytes: [u8; 32] = unb64(&stored.key).and_then(|k| k.try_into().ok()).ok_or_else(|| internal("Praxisschlüssel"))?;
        let pk = PracticeKey::from_bytes(stored.epoch, bytes);
        match &mut ring {
            Some(ring) => ring.insert(pk),
            None => ring = Some(KeyRing::new(pk)),
        }
    }
    ring.ok_or_else(|| internal("Praxisschlüssel fehlt"))
}

/// Stores a registry chain that was just verified, with its head as the rollback guard for the next one.
pub(crate) fn save_registry(conn: &Connection, entries: &[RegistryEntry], state: &RegistryState) -> Result<()> {
    meta_set(conn, "registry", &serde_json::to_string(entries)?)?;
    meta_set(conn, "registry_head", &serde_json::to_string(&state.head())?)
}

pub(crate) fn registry_entries(conn: &Connection) -> Result<Vec<RegistryEntry>> {
    Ok(serde_json::from_str(&meta_get(conn, "registry")?.ok_or_else(|| internal("Geräteliste fehlt"))?)?)
}

pub(crate) fn registry_head(conn: &Connection) -> Result<Option<RegistryHead>> {
    Ok(match meta_get(conn, "registry_head")? {
        Some(text) => Some(serde_json::from_str(&text)?),
        None => None,
    })
}

/// The devices of the practice as last verified (offline: from the stored chain, checked again).
pub(crate) fn registry_state(conn: &Connection, practice_id: PracticeId, pin: &[u8; 32]) -> Result<RegistryState> {
    let entries = registry_entries(conn)?;
    Registry::verify(&entries, practice_id, &FoundingPin::Hash(*pin), None)
        .map_err(|e| internal(format!("gespeicherte Geräteliste ({e})")))
}

// ---- access helpers on the core -------------------------------------------------------------------------------

impl Core {
    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    /// Runs `f` on the unlocked practice without changing anything.
    pub(crate) fn read<R>(&self, f: impl FnOnce(&Ctx) -> Result<R>) -> Result<R> {
        let state = self.state();
        let session = state.ready()?;
        f(&session.ctx(&self.data_dir))
    }

    /// Runs `f` on the unlocked practice inside one database transaction: all of it or nothing.
    pub(crate) fn write<R>(&self, f: impl FnOnce(&Ctx) -> Result<R>) -> Result<R> {
        let state = self.state();
        let session = state.ready()?;
        in_tx(session, &self.data_dir, f)
    }

    /// Runs `f` like [`Core::write`] but always rolls back: for checks that reuse the saving rules (import preview).
    pub(crate) fn dry_run<R>(&self, f: impl FnOnce(&Ctx) -> Result<R>) -> Result<R> {
        let state = self.state();
        let session = state.ready()?;
        let tx = session.conn.unchecked_transaction()?;
        let out = f(&session.ctx(&self.data_dir));
        tx.rollback()?;
        out
    }

    /// Like [`Core::write`], for work that left the mutex: fails with `locked` when the vault was locked (or
    /// another practice opened) since `generation` was read.
    pub(crate) fn write_at<R>(&self, generation: u64, f: impl FnOnce(&Ctx) -> Result<R>) -> Result<R> {
        let state = self.state();
        if state.generation != generation {
            return Err(locked());
        }
        let session = state.ready()?;
        in_tx(session, &self.data_dir, f)
    }
}

pub(crate) fn in_tx<R>(session: &Session, data_dir: &Path, f: impl FnOnce(&Ctx) -> Result<R>) -> Result<R> {
    let tx = session.conn.unchecked_transaction()?;
    let out = f(&session.ctx(data_dir))?;
    tx.commit()?;
    Ok(out)
}
