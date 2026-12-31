//! Everything the server keeps, and every rule it enforces. All methods are synchronous and run
//! under one lock (see [`crate::State`]), so each is atomic with respect to the others.
//!
//! What is stored (design section 7): practice id and creation time, the registry chain,
//! wrapped keys, `wrap_rk` and the key-ring record (all ciphertext or public keys), envelopes,
//! blobs, token hashes, open nonces and pairing mailboxes. No names, no labels in clear, no IP
//! addresses.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use easyprax_proto::{
    api::*,
    auth, b64, blob, codes,
    pairing::{self, PairingJoin, PairingOffer},
    recovery::{self, RecoveryPublic},
    registry::{Action, FoundingPin, SignedBy},
    BlobId, DeviceId, Envelope, Error as ProtoError, PracticeId, RegistryEntry, RegistryState, WrappedKey,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{error::ApiError, Limits};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS practices (
    id BLOB PRIMARY KEY,
    created_at INTEGER NOT NULL,
    recovery_pub BLOB NOT NULL UNIQUE,
    wrap_rk BLOB NOT NULL,
    key_ring BLOB,
    head_seq INTEGER NOT NULL DEFAULT 0,
    bytes_used INTEGER NOT NULL DEFAULT 0,
    suspended_at INTEGER,
    compacted_before INTEGER NOT NULL DEFAULT 0,
    video_enabled INTEGER NOT NULL DEFAULT 1,
    label TEXT NOT NULL DEFAULT ''
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS registry (
    practice_id BLOB NOT NULL,
    seq INTEGER NOT NULL,
    entry TEXT NOT NULL,
    PRIMARY KEY (practice_id, seq)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS wrapped_keys (
    practice_id BLOB NOT NULL,
    recipient BLOB NOT NULL,
    epoch INTEGER NOT NULL,
    key TEXT NOT NULL,
    PRIMARY KEY (practice_id, recipient, epoch)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS tokens (
    hash BLOB PRIMARY KEY,
    practice_id BLOB NOT NULL,
    device_id BLOB,              -- NULL: a recovery token
    expires_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS tokens_device ON tokens (practice_id, device_id);
CREATE TABLE IF NOT EXISTS challenges (
    id INTEGER PRIMARY KEY AUTOINCREMENT,  -- issue order: the oldest are evicted first
    nonce BLOB NOT NULL UNIQUE,
    practice_id BLOB NOT NULL,
    device_id BLOB,              -- NULL: a recovery challenge
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS challenges_owner ON challenges (practice_id, device_id);
CREATE TABLE IF NOT EXISTS pairings (
    ticket TEXT PRIMARY KEY,
    practice_id BLOB NOT NULL,
    offer TEXT NOT NULL,
    joined TEXT,
    state INTEGER NOT NULL,      -- 0 open, 1 joined, 2 completed
    expires_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS changes (
    practice_id BLOB NOT NULL,
    seq INTEGER NOT NULL,
    device_id BLOB NOT NULL,
    device_seq INTEGER NOT NULL,
    envelope BLOB NOT NULL,
    PRIMARY KEY (practice_id, seq)
) WITHOUT ROWID;
CREATE UNIQUE INDEX IF NOT EXISTS changes_device ON changes (practice_id, device_id, device_seq);
-- highest device_seq ever accepted per device, preserved across compaction
CREATE TABLE IF NOT EXISTS device_seqs (
    practice_id BLOB NOT NULL,
    device_id BLOB NOT NULL,
    last_seq INTEGER NOT NULL,
    PRIMARY KEY (practice_id, device_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS blobs (
    practice_id BLOB NOT NULL,
    id BLOB NOT NULL,
    size INTEGER NOT NULL,
    sha256 BLOB NOT NULL,
    PRIMARY KEY (practice_id, id)
) WITHOUT ROWID;
-- the highest record schema any device of the practice has used: older apps are refused
CREATE TABLE IF NOT EXISTS practice_schema (
    practice_id BLOB PRIMARY KEY,
    schema INTEGER NOT NULL
) WITHOUT ROWID;
-- per-practice Ed25519 public key for v2 video links on meet.easyprax.at (since 0.4)
CREATE TABLE IF NOT EXISTS meet_keys (
    practice_id BLOB PRIMARY KEY,
    public_key BLOB NOT NULL,
    updated_at INTEGER NOT NULL
) WITHOUT ROWID;
-- daily encrypted cloud auto-backups (.easyprax, ciphertext only, GFS-pruned; since 0.5.3)
CREATE TABLE IF NOT EXISTS backups (
    practice_id BLOB NOT NULL,
    date TEXT NOT NULL,
    size INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (practice_id, date)
) WITHOUT ROWID;
";

/// One-time access codes for creating a practice: only their hash, never the text.
const ACCESS_CODES_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS access_codes (
    hash BLOB PRIMARY KEY,       -- codes::access_code_hash
    created_at INTEGER NOT NULL,
    used_at INTEGER,             -- NULL: unused
    practice_id BLOB,            -- the practice it created
    video_enabled INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
";

/// An access code as `list-codes` shows it (never its text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessCode {
    /// First 8 hex digits of the stored hash, to tell codes apart.
    pub id: String,
    /// Unix seconds.
    pub created_at: u64,
    /// Unix seconds; `None`: unused.
    pub used_at: Option<u64>,
    /// The practice the code created.
    pub practice_id: Option<PracticeId>,
    /// Whether practices created with this code start with video meetings enabled.
    pub video_enabled: bool,
}

/// One practice as `list-practices` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PracticeInfo {
    /// Practice UUID.
    pub practice_id: PracticeId,
    /// Unix seconds when created.
    pub created_at: u64,
    /// Count of active devices in the practice's registry.
    pub devices: u64,
    /// Storage accounted to the practice in bytes.
    pub used_bytes: u64,
    /// Latest server sequence number.
    pub head_seq: u64,
    /// Unix seconds when suspended; `None` if active.
    pub suspended_at: Option<u64>,
    /// Whether the practice may register/rotate video meeting keys (`PUT /v1/meet-key`).
    pub video_enabled: bool,
    /// Whether a video meeting public key is currently stored in `meet_keys`.
    pub has_meet_key: bool,
    /// Optional operator note (never sent to clients).
    pub label: String,
}

/// Idempotently adds columns introduced after initial release to `practices` and `access_codes`,
/// and creates `device_seqs`.
fn migrate_schema(conn: &Connection) -> Result<(), String> {
    let mut stmt = conn.prepare("PRAGMA table_info(practices)").map_err(|e| e.to_string())?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    if !cols.is_empty() {
        if !cols.iter().any(|c| c == "suspended_at") {
            conn.execute_batch("ALTER TABLE practices ADD COLUMN suspended_at INTEGER;").map_err(|e| e.to_string())?;
        }
        if !cols.iter().any(|c| c == "compacted_before") {
            conn.execute_batch("ALTER TABLE practices ADD COLUMN compacted_before INTEGER NOT NULL DEFAULT 0;")
                .map_err(|e| e.to_string())?;
        }
        if !cols.iter().any(|c| c == "video_enabled") {
            // Existing practices default to enabled so nothing breaks on upgrade.
            conn.execute_batch("ALTER TABLE practices ADD COLUMN video_enabled INTEGER NOT NULL DEFAULT 1;")
                .map_err(|e| e.to_string())?;
        }
        if !cols.iter().any(|c| c == "label") {
            conn.execute_batch("ALTER TABLE practices ADD COLUMN label TEXT NOT NULL DEFAULT '';")
                .map_err(|e| e.to_string())?;
        }
    }
    let mut code_stmt = conn.prepare("PRAGMA table_info(access_codes)").map_err(|e| e.to_string())?;
    let code_cols: Vec<String> = code_stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    if !code_cols.is_empty() && !code_cols.iter().any(|c| c == "video_enabled") {
        conn.execute_batch("ALTER TABLE access_codes ADD COLUMN video_enabled INTEGER NOT NULL DEFAULT 0;")
            .map_err(|e| e.to_string())?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS device_seqs (
             practice_id BLOB NOT NULL,
             device_id BLOB NOT NULL,
             last_seq INTEGER NOT NULL,
             PRIMARY KEY (practice_id, device_id)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS meet_keys (
             practice_id BLOB PRIMARY KEY,
             public_key BLOB NOT NULL,
             updated_at INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Opens `sync.db` for the admin commands: waits for a running server's write lock, adds the
/// access-code table and any missing practice columns, changes nothing else.
pub(crate) fn open_admin(dir: &Path) -> Result<Connection, String> {
    let path = dir.join("sync.db");
    if !path.exists() {
        return Err(format!("{} does not exist (EASYPRAX_SYNC_DATA wrong, or the server never ran)", path.display()));
    }
    let conn = Connection::open(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(10)).map_err(|e| e.to_string())?;
    conn.execute_batch(ACCESS_CODES_SCHEMA).map_err(|e| e.to_string())?;
    migrate_schema(&conn)?;
    Ok(conn)
}

pub(crate) fn list_practices(conn: &Connection) -> Result<Vec<PracticeInfo>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT p.id, p.created_at, p.bytes_used, p.head_seq, p.suspended_at, p.video_enabled, p.label,
                    EXISTS(SELECT 1 FROM meet_keys mk WHERE mk.practice_id = p.id)
             FROM practices p ORDER BY p.created_at, p.id",
        )
        .map_err(|e| e.to_string())?;
    type PracticeRow = (PracticeId, u64, u64, u64, Option<u64>, bool, String, bool);
    let rows: Vec<PracticeRow> = stmt
        .query_map([], |r| {
            let raw: [u8; 16] = r.get(0)?;
            Ok((
                PracticeId::from_bytes(raw),
                r.get::<_, i64>(1)?.max(0) as u64,
                r.get::<_, i64>(2)?.max(0) as u64,
                r.get::<_, i64>(3)?.max(0) as u64,
                r.get::<_, Option<i64>>(4)?.map(|t| t.max(0) as u64),
                r.get::<_, i64>(5)? != 0,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)? != 0,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let mut reg_stmt = conn
        .prepare("SELECT entry FROM registry WHERE practice_id = ?1 ORDER BY seq")
        .map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(rows.len());
    for (practice_id, created_at, used_bytes, head_seq, suspended_at, video_enabled, label, has_meet_key) in rows {
        let entries: Vec<RegistryEntry> = reg_stmt
            .query_map(params![practice_id.as_bytes()], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter_map(|s| serde_json::from_str(&s).ok())
            .collect();
        let devices = match entries.split_first() {
            Some((first, rest)) => match RegistryState::from_founding(first, practice_id, &FoundingPin::Unpinned) {
                Ok(mut state) => {
                    for e in rest {
                        let _ = state.apply(e);
                    }
                    state.active().count() as u64
                }
                Err(_) => 0,
            },
            None => 0,
        };
        out.push(PracticeInfo { practice_id, created_at, devices, used_bytes, head_seq, suspended_at, video_enabled, has_meet_key, label });
    }
    Ok(out)
}

pub(crate) fn set_video_enabled(conn: &Connection, practice_id: PracticeId, enabled: bool) -> Result<(), String> {
    let changed = conn
        .execute("UPDATE practices SET video_enabled = ?1 WHERE id = ?2", params![i64::from(enabled), practice_id.as_bytes()])
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("no such practice: {practice_id}"));
    }
    Ok(())
}

pub(crate) fn set_practice_label(conn: &Connection, practice_id: PracticeId, label: &str) -> Result<(), String> {
    let clean: String = label
        .chars()
        .map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(200)
        .collect();
    let changed = conn
        .execute("UPDATE practices SET label = ?1 WHERE id = ?2", params![clean, practice_id.as_bytes()])
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("no such practice: {practice_id}"));
    }
    Ok(())
}

pub(crate) fn suspend_practice(conn: &Connection, practice_id: PracticeId, now: u64) -> Result<(), String> {
    let changed = conn
        .execute("UPDATE practices SET suspended_at = ?1 WHERE id = ?2", params![db_int(now), practice_id.as_bytes()])
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("no such practice: {practice_id}"));
    }
    conn.execute("DELETE FROM pairings WHERE practice_id = ?1", params![practice_id.as_bytes()])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn resume_practice(conn: &Connection, practice_id: PracticeId) -> Result<(), String> {
    let changed = conn
        .execute("UPDATE practices SET suspended_at = NULL WHERE id = ?1", params![practice_id.as_bytes()])
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("no such practice: {practice_id}"));
    }
    Ok(())
}

pub(crate) fn new_access_codes(conn: &Connection, count: usize, now: u64, video_enabled: bool) -> Result<Vec<String>, String> {
    let mut codes = Vec::with_capacity(count);
    let mut stmt = conn
        .prepare("INSERT INTO access_codes (hash, created_at, video_enabled) VALUES (?1, ?2, ?3)")
        .map_err(|e| e.to_string())?;
    for _ in 0..count {
        let code = codes::new_access_code();
        let hash = codes::access_code_hash(&code).map_err(|e| e.to_string())?;
        stmt.execute(params![hash, db_int(now), i64::from(video_enabled)]).map_err(|e| e.to_string())?;
        codes.push(code.to_string());
    }
    Ok(codes)
}

pub(crate) fn list_access_codes(conn: &Connection) -> Result<Vec<AccessCode>, String> {
    let mut stmt = conn
        .prepare("SELECT hash, created_at, used_at, practice_id, video_enabled FROM access_codes ORDER BY created_at, hash")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let hash: Vec<u8> = r.get(0)?;
            let practice: Option<Vec<u8>> = r.get(3)?;
            Ok(AccessCode {
                id: hex(&hash[..4.min(hash.len())]),
                created_at: r.get::<_, i64>(1)?.max(0) as u64,
                used_at: r.get::<_, Option<i64>>(2)?.map(|t| t.max(0) as u64),
                practice_id: practice.and_then(|p| <[u8; 16]>::try_from(p.as_slice()).ok()).map(PracticeId::from_bytes),
                video_enabled: r.get::<_, i64>(4)? != 0,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Most registry entries in one append.
const MAX_APPEND_ENTRIES: usize = 16;
/// Most wrapped keys in one append (a rotation sends one per remaining device).
const MAX_APPEND_KEYS: usize = 512;
/// Largest key-ring record.
const MAX_KEY_RING_BYTES: usize = 512 * 1024;
/// Unused nonces kept per practice and device id (recovery counts as one device). Asking for
/// more evicts the oldest: nonces are handed out without authentication, so a limit that
/// refused would let anyone who knows a practice id block its logins.
const MAX_CHALLENGES_PER_DEVICE: i64 = 8;
/// Unused nonces kept per practice, over all device ids (evicts the oldest).
const MAX_CHALLENGES_PER_PRACTICE: i64 = 1024;
/// Unused nonces kept in total (evicts the oldest): bounds the table whatever happens.
const MAX_CHALLENGES_TOTAL: i64 = 65_536;
/// Most entries in a practice's registry chain.
const MAX_REGISTRY_ENTRIES: u64 = 4096;

const PAIRING_OPEN: i64 = 0;
const PAIRING_JOINED: i64 = 1;
const PAIRING_COMPLETED: i64 = 2;

/// A row of `tokens`: hash, practice, device (`None`: recovery), expiry.
type TokenRow = ([u8; 32], [u8; 16], Option<[u8; 16]>, i64);

/// Who a valid token belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Caller {
    /// An active device of the practice.
    Device(DeviceId),
    /// The holder of the recovery key, before it has registered its device.
    Recovery,
}

/// A checked bearer token.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Auth {
    pub practice_id: PracticeId,
    pub caller: Caller,
    token_hash: [u8; 32],
}

impl Auth {
    /// The calling device; a recovery token is refused.
    fn device(&self) -> Result<DeviceId, ApiError> {
        match self.caller {
            Caller::Device(id) => Ok(id),
            Caller::Recovery => Err(forbidden("a recovery token cannot do this")),
        }
    }
}

/// Where blob bytes live.
enum BlobStore {
    /// `<dir>/<practice>/<hashed name>`.
    Dir(PathBuf),
    /// In memory (tests).
    Memory(HashMap<(PracticeId, BlobId), Vec<u8>>),
}

fn sync_dir(dir: &Path) -> std::io::Result<()> {
    fs::File::open(dir)?.sync_all()
}

impl BlobStore {
    /// Whether the blob's bytes are there in full.
    fn has(&self, practice_id: PracticeId, id: BlobId, size: u64) -> bool {
        match self {
            BlobStore::Memory(map) => map.get(&(practice_id, id)).is_some_and(|b| b.len() as u64 == size),
            BlobStore::Dir(dir) => fs::metadata(blob_path(dir, practice_id, id)).is_ok_and(|m| m.is_file() && m.len() == size),
        }
    }

    /// Stores the bytes durably: written beside the final place, synced, renamed (a reader
    /// never sees half a file), then the directories are synced so the name survives a power
    /// cut.
    fn write(&mut self, practice_id: PracticeId, id: BlobId, bytes: Vec<u8>) -> Result<(), ApiError> {
        match self {
            BlobStore::Memory(map) => {
                map.insert((practice_id, id), bytes);
            }
            BlobStore::Dir(dir) => {
                let path = blob_path(dir, practice_id, id);
                let parent = path.parent().ok_or_else(|| ApiError::internal("storage error"))?;
                fs::create_dir_all(parent)?;
                let tmp = path.with_extension(format!("tmp-{}", hex(&random32()?[..8])));
                let written = fs::File::create(&tmp).and_then(|mut file| {
                    file.write_all(&bytes)?;
                    file.sync_all()
                });
                let placed = written.and_then(|()| fs::rename(&tmp, &path)).and_then(|()| sync_dir(parent)).and_then(|()| sync_dir(dir));
                if let Err(e) = placed {
                    let _ = fs::remove_file(&tmp);
                    return Err(e.into());
                }
            }
        }
        Ok(())
    }

    /// The bytes, `None` when they are missing.
    fn read(&self, practice_id: PracticeId, id: BlobId) -> Result<Option<Vec<u8>>, ApiError> {
        match self {
            BlobStore::Memory(map) => Ok(map.get(&(practice_id, id)).cloned()),
            BlobStore::Dir(dir) => match fs::read(blob_path(dir, practice_id, id)) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
        }
    }

    /// Deletes a blob's bytes; missing files are ignored.
    fn delete(&mut self, practice_id: PracticeId, id: BlobId) {
        match self {
            BlobStore::Memory(map) => {
                map.remove(&(practice_id, id));
            }
            BlobStore::Dir(dir) => {
                let _ = fs::remove_file(blob_path(dir, practice_id, id));
            }
        }
    }

    fn dir(&self) -> Option<&Path> {
        match self {
            BlobStore::Dir(dir) => Some(dir.as_path()),
            BlobStore::Memory(_) => None,
        }
    }
}

enum BackupStore {
    /// `<dir>/<practice>/<YYYY-MM-DD>.easyprax`.
    Dir(PathBuf),
    /// In memory (tests).
    Memory(HashMap<(PracticeId, String), Vec<u8>>),
}

fn backup_file_path(dir: &Path, practice_id: PracticeId, date: &str) -> PathBuf {
    dir.join(hex(practice_id.as_bytes())).join(format!("{date}.easyprax"))
}

impl BackupStore {
    fn write(&mut self, practice_id: PracticeId, date: &str, bytes: Vec<u8>) -> Result<(), ApiError> {
        match self {
            BackupStore::Memory(map) => {
                map.insert((practice_id, date.to_string()), bytes);
            }
            BackupStore::Dir(dir) => {
                let path = backup_file_path(dir, practice_id, date);
                let parent = path.parent().ok_or_else(|| ApiError::internal("storage error"))?;
                fs::create_dir_all(parent)?;
                let tmp = path.with_extension(format!("tmp-{}", hex(&random32()?[..8])));
                let written = fs::File::create(&tmp).and_then(|mut file| {
                    file.write_all(&bytes)?;
                    file.sync_all()
                });
                let placed = written.and_then(|()| fs::rename(&tmp, &path)).and_then(|()| sync_dir(parent)).and_then(|()| sync_dir(dir));
                if let Err(e) = placed {
                    let _ = fs::remove_file(&tmp);
                    return Err(e.into());
                }
            }
        }
        Ok(())
    }

    fn read(&self, practice_id: PracticeId, date: &str) -> Result<Option<Vec<u8>>, ApiError> {
        match self {
            BackupStore::Memory(map) => Ok(map.get(&(practice_id, date.to_string())).cloned()),
            BackupStore::Dir(dir) => match fs::read(backup_file_path(dir, practice_id, date)) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
        }
    }

    fn delete(&mut self, practice_id: PracticeId, date: &str) {
        match self {
            BackupStore::Memory(map) => {
                map.remove(&(practice_id, date.to_string()));
            }
            BackupStore::Dir(dir) => {
                let _ = fs::remove_file(backup_file_path(dir, practice_id, date));
            }
        }
    }
}

pub(crate) struct Store {
    conn: Connection,
    /// Verified registry state per practice, rebuilt from the stored chain when missing.
    registries: HashMap<PracticeId, RegistryState>,
    blobs: BlobStore,
    backups: BackupStore,
    limits: Limits,
    /// Cached available disk bytes on `data_dir` (refreshed at most every 5 seconds).
    disk_avail_cache: Option<(Instant, u64)>,
}

fn quota(message: &str) -> ApiError {
    ApiError::new(ErrorCode::Quota, message)
}

fn forbidden(message: &str) -> ApiError {
    ApiError::new(ErrorCode::Forbidden, message)
}

fn not_found(message: &str) -> ApiError {
    ApiError::new(ErrorCode::NotFound, message)
}

fn conflict(message: &str) -> ApiError {
    ApiError::new(ErrorCode::Conflict, message)
}

fn expired(message: &str) -> ApiError {
    ApiError::new(ErrorCode::Expired, message)
}

fn too_large(message: &str) -> ApiError {
    ApiError::new(ErrorCode::TooLarge, message)
}

fn unauthorized(message: &str) -> ApiError {
    ApiError::new(ErrorCode::Unauthorized, message)
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, ApiError> {
    serde_json::to_string(value).map_err(|_| ApiError::internal("cannot serialise"))
}

fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, ApiError> {
    serde_json::from_str(text).map_err(|_| ApiError::internal("stored data is unreadable"))
}

/// SQLite integers are signed: seqs and sizes beyond `i64::MAX` cannot occur in stored data.
fn db_int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random32() -> Result<[u8; 32], ApiError> {
    let mut out = [0u8; 32];
    getrandom::fill(&mut out).map_err(|_| ApiError::internal("no randomness"))?;
    Ok(out)
}

/// The hash a bearer token is stored and looked up by.
fn token_hash(token: &str) -> [u8; 32] {
    sha256(&[b"easyprax token v1", token.as_bytes()])
}

fn blob_path(dir: &Path, practice_id: PracticeId, id: BlobId) -> PathBuf {
    let name = sha256(&[b"easyprax blob-file v1", practice_id.as_bytes(), id.as_bytes()]);
    dir.join(hex(practice_id.as_bytes())).join(hex(&name))
}

fn sweep_blob_temps(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        let path = entry.path();
        if ft.is_dir() {
            sweep_blob_temps(&path);
        } else if ft.is_file() && entry.file_name().to_str().is_some_and(|n| n.contains(".tmp-")) {
            let _ = fs::remove_file(&path);
        }
    }
}

impl Store {
    /// Opens (and creates) the database and blob directory under `data_dir`; `None` keeps
    /// everything in memory.
    pub(crate) fn open(data_dir: Option<&Path>, limits: Limits) -> Result<Self, String> {
        let (conn, blobs, backups) = match data_dir {
            Some(dir) => {
                let blob_dir = dir.join("blobs");
                fs::create_dir_all(&blob_dir).map_err(|e| format!("cannot create {}: {e}", blob_dir.display()))?;
                sweep_blob_temps(&blob_dir);
                let backup_dir = dir.join("backups");
                fs::create_dir_all(&backup_dir).map_err(|e| format!("cannot create {}: {e}", backup_dir.display()))?;
                sweep_blob_temps(&backup_dir);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
                }
                let path = dir.join("sync.db");
                let conn = Connection::open(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
                conn.pragma_update(None, "journal_mode", "WAL").map_err(|e| e.to_string())?;
                // An acknowledged push must survive a power cut: clients never resend it.
                conn.pragma_update(None, "synchronous", "FULL").map_err(|e| e.to_string())?;
                // The admin commands (`new-code`) may hold the write lock for a moment.
                conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
                (conn, BlobStore::Dir(blob_dir), BackupStore::Dir(backup_dir))
            }
            None => (
                Connection::open_in_memory().map_err(|e| e.to_string())?,
                BlobStore::Memory(HashMap::new()),
                BackupStore::Memory(HashMap::new()),
            ),
        };
        // Nonces live two minutes and need not survive a restart (nor an older table layout).
        conn.execute_batch("DROP TABLE IF EXISTS challenges").map_err(|e| e.to_string())?;
        conn.execute_batch(SCHEMA).map_err(|e| format!("cannot create the schema: {e}"))?;
        conn.execute_batch(ACCESS_CODES_SCHEMA).map_err(|e| format!("cannot create the schema: {e}"))?;
        migrate_schema(&conn)?;
        Ok(Self { conn, registries: HashMap::new(), blobs, backups, limits, disk_avail_cache: None })
    }

    /// Queries available disk space on the blob directory (cached for 5 seconds, zero unsafe).
    fn available_disk_bytes(&mut self) -> Option<u64> {
        let dir = self.blobs.dir()?.to_path_buf();
        let now = Instant::now();
        if let Some((at, avail)) = self.disk_avail_cache {
            if now.duration_since(at) < Duration::from_secs(5) {
                return Some(avail);
            }
        }
        let avail = query_disk_avail(&dir)?;
        self.disk_avail_cache = Some((now, avail));
        Some(avail)
    }

    fn note_disk_written(&mut self, written: u64) {
        if let Some((_, avail)) = self.disk_avail_cache.as_mut() {
            *avail = avail.saturating_sub(written);
        }
    }

    fn check_not_suspended(&self, practice_id: PracticeId) -> Result<(), ApiError> {
        let suspended: Option<Option<i64>> = self
            .conn
            .query_row("SELECT suspended_at FROM practices WHERE id = ?1", params![practice_id.as_bytes()], |r| r.get(0))
            .optional()?;
        if suspended.flatten().is_some() {
            return Err(forbidden("practice suspended"));
        }
        Ok(())
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    fn tx(conn: &mut Connection) -> Result<Transaction<'_>, ApiError> {
        Ok(conn.transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    /// The verified registry of a practice ([`ErrorCode::NotFound`] if there is none).
    fn registry(&mut self, practice_id: PracticeId) -> Result<RegistryState, ApiError> {
        if let Some(state) = self.registries.get(&practice_id) {
            return Ok(state.clone());
        }
        let entries = self.registry_entries(practice_id)?;
        let (first, rest) = entries.split_first().ok_or_else(|| not_found("no such practice"))?;
        let corrupt = |_| ApiError::internal("stored registry does not verify");
        let mut state = RegistryState::from_founding(first, practice_id, &FoundingPin::Unpinned).map_err(corrupt)?;
        for entry in rest {
            state.apply(entry).map_err(corrupt)?;
        }
        self.registries.insert(practice_id, state.clone());
        Ok(state)
    }

    fn registry_entries(&self, practice_id: PracticeId) -> Result<Vec<RegistryEntry>, ApiError> {
        let mut stmt = self.conn.prepare_cached("SELECT entry FROM registry WHERE practice_id = ?1 ORDER BY seq")?;
        let rows = stmt.query_map(params![practice_id.as_bytes()], |r| r.get::<_, String>(0))?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(from_json(&row?)?);
        }
        Ok(entries)
    }

    // ---- practices ---------------------------------------------------------------------------

    /// Creates a practice. With `require_code` the request's access code must be unused (it is
    /// used up in the same transaction) or already used for this very practice (a retry whose
    /// answer was lost: `conflict`, as for any existing practice); otherwise `forbidden`, the
    /// same answer for a missing, malformed, unknown or used code.
    pub(crate) fn create_practice(&mut self, req: CreatePracticeRequest, now: u64, require_code: bool) -> Result<CreatePracticeResponse, ApiError> {
        let practice_id = req.practice_id;
        let state = RegistryState::from_founding(&req.founding, practice_id, &FoundingPin::Unpinned)
            .map_err(|e| ApiError::bad(e.to_string()))?;
        let founder = req.founding.device;
        if req.wrapped_key.recipient != founder.device_id || req.wrapped_key.by != founder.device_id {
            return Err(ApiError::bad("the wrapped key must be by and for the founding device"));
        }
        req.wrapped_key.verify(practice_id, &founder).map_err(|_| ApiError::bad("invalid wrapped key"))?;
        if req.wrap_rk.len() != recovery::WRAP_RK_LEN {
            return Err(ApiError::bad("wrap_rk has the wrong length"));
        }
        let recovery_pub = state.recovery_public().0;
        let tx = Self::tx(&mut self.conn)?;
        let (code, video_enabled) = if require_code {
            let refused = || forbidden("invalid access code");
            let hash = req.access_code.as_deref().and_then(|c| codes::access_code_hash(c).ok()).ok_or_else(refused)?;
            let row: Option<(Option<Vec<u8>>, i64)> = tx
                .query_row("SELECT practice_id, video_enabled FROM access_codes WHERE hash = ?1", params![hash], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            match row {
                None => return Err(refused()),
                Some((Some(used_for), _)) if used_for == practice_id.as_bytes() => return Err(conflict("the practice exists already")),
                Some((Some(_), _)) => return Err(refused()),
                Some((None, vid)) => (Some(hash), vid != 0),
            }
        } else {
            // Open/test mode keeps video enabled by default.
            (None, true)
        };
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM practices WHERE id = ?1 OR recovery_pub = ?2)",
            params![practice_id.as_bytes(), recovery_pub],
            |r| r.get(0),
        )?;
        if taken {
            return Err(conflict("the practice exists already"));
        }
        tx.execute(
            "INSERT INTO practices (id, created_at, recovery_pub, wrap_rk, video_enabled) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![practice_id.as_bytes(), db_int(now), recovery_pub, req.wrap_rk, i64::from(video_enabled)],
        )?;
        let founding = json(&req.founding)?;
        tx.execute(
            "INSERT INTO registry (practice_id, seq, entry) VALUES (?1, 0, ?2)",
            params![practice_id.as_bytes(), founding],
        )?;
        insert_wrapped_key(&tx, practice_id, &req.wrapped_key)?;
        let used = founding.len() as u64 + key_bytes(&tx, practice_id)?;
        tx.execute("UPDATE practices SET bytes_used = ?1 WHERE id = ?2", params![db_int(used), practice_id.as_bytes()])?;
        if let Some(hash) = code {
            let changed = tx.execute(
                "UPDATE access_codes SET used_at = ?1, practice_id = ?2 WHERE hash = ?3 AND used_at IS NULL",
                params![db_int(now), practice_id.as_bytes(), hash],
            )?;
            if changed != 1 {
                return Err(forbidden("invalid access code"));
            }
        }
        tx.commit()?;
        self.registries.insert(practice_id, state);
        Ok(CreatePracticeResponse { practice_id })
    }

    // ---- auth --------------------------------------------------------------------------------

    pub(crate) fn challenge(&mut self, req: ChallengeRequest, now: u64) -> Result<ChallengeResponse, ApiError> {
        let (practice_id, device_id) = match req {
            ChallengeRequest::Device { practice_id, device_id } => {
                // A nonce is issued for any device id: whether a device is registered shows only
                // at login, to who can sign.
                self.registry(practice_id)?;
                (practice_id, Some(device_id))
            }
            ChallengeRequest::Recovery { recovery_pub } => (self.practice_by_recovery(&recovery_pub)?, None),
        };
        let tx = Self::tx(&mut self.conn)?;
        tx.execute("DELETE FROM challenges WHERE expires_at <= ?1", params![db_int(now)])?;
        let nonce: [u8; auth::NONCE_LEN] = random32()?;
        let device = device_id.map(|d| *d.as_bytes());
        tx.execute(
            "INSERT INTO challenges (nonce, practice_id, device_id, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![nonce, practice_id.as_bytes(), device, db_int(now + CHALLENGE_TTL_SECS)],
        )?;
        // Never refuse: keep the newest nonces per device, per practice and overall.
        tx.execute(
            "DELETE FROM challenges WHERE practice_id = ?1 AND device_id IS ?2 AND id NOT IN (
                 SELECT id FROM challenges WHERE practice_id = ?1 AND device_id IS ?2 ORDER BY id DESC LIMIT ?3)",
            params![practice_id.as_bytes(), device, MAX_CHALLENGES_PER_DEVICE],
        )?;
        tx.execute(
            "DELETE FROM challenges WHERE practice_id = ?1 AND id NOT IN (
                 SELECT id FROM challenges WHERE practice_id = ?1 ORDER BY id DESC LIMIT ?2)",
            params![practice_id.as_bytes(), MAX_CHALLENGES_PER_PRACTICE],
        )?;
        tx.execute(
            "DELETE FROM challenges WHERE id <= (SELECT MAX(id) FROM challenges) - ?1",
            params![MAX_CHALLENGES_TOTAL],
        )?;
        tx.commit()?;
        Ok(ChallengeResponse { practice_id, nonce, expires_in_secs: CHALLENGE_TTL_SECS })
    }

    fn practice_by_recovery(&self, recovery_pub: &RecoveryPublic) -> Result<PracticeId, ApiError> {
        let id: Option<[u8; 16]> = self
            .conn
            .query_row("SELECT id FROM practices WHERE recovery_pub = ?1", params![recovery_pub.0], |r| r.get(0))
            .optional()?;
        id.map(PracticeId::from_bytes).ok_or_else(|| not_found("no such practice"))
    }

    /// Uses up a nonce. It must have been issued for exactly this practice and device (`None`:
    /// recovery) and not be expired; it is gone afterwards whatever the login's outcome.
    fn take_challenge(
        &mut self,
        nonce: &[u8; auth::NONCE_LEN],
        practice_id: PracticeId,
        device_id: Option<DeviceId>,
        now: u64,
    ) -> Result<(), ApiError> {
        let tx = Self::tx(&mut self.conn)?;
        let row: Option<([u8; 16], Option<[u8; 16]>, i64)> = tx
            .query_row("SELECT practice_id, device_id, expires_at FROM challenges WHERE nonce = ?1", params![nonce], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        let gone = || expired("the nonce is unknown, used or expired");
        let (for_practice, for_device, expires_at) = row.ok_or_else(gone)?;
        if for_practice != *practice_id.as_bytes() || for_device != device_id.map(|d| *d.as_bytes()) {
            return Err(gone());
        }
        tx.execute("DELETE FROM challenges WHERE nonce = ?1", params![nonce])?;
        tx.commit()?;
        if expires_at <= db_int(now) {
            return Err(gone());
        }
        Ok(())
    }

    fn issue_token(tx: &Transaction<'_>, practice_id: PracticeId, device_id: Option<DeviceId>, now: u64) -> Result<String, ApiError> {
        let token = b64::encode(random32()?);
        tx.execute("DELETE FROM tokens WHERE expires_at <= ?1", params![db_int(now)])?;
        tx.execute(
            "INSERT INTO tokens (hash, practice_id, device_id, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![token_hash(&token), practice_id.as_bytes(), device_id.map(|d| *d.as_bytes()), db_int(now + TOKEN_TTL_SECS)],
        )?;
        Ok(token)
    }

    pub(crate) fn login(&mut self, req: LoginRequest, now: u64) -> Result<LoginResponse, ApiError> {
        self.take_challenge(&req.nonce, req.practice_id, Some(req.device_id), now)?;
        let state = self.registry(req.practice_id)?;
        let failed = || unauthorized("login failed");
        let device = state.device(req.device_id).ok_or_else(failed)?;
        auth::verify_login(&device.public, req.practice_id, &req.nonce, &req.signature).map_err(|_| failed())?;
        if !device.is_active() {
            // Only the revoked device itself (it holds the key) learns this.
            return Err(forbidden("the device was revoked"));
        }
        let tx = Self::tx(&mut self.conn)?;
        let token = Self::issue_token(&tx, req.practice_id, Some(req.device_id), now)?;
        tx.commit()?;
        Ok(LoginResponse { token, expires_in_secs: TOKEN_TTL_SECS })
    }

    pub(crate) fn recovery_login(&mut self, req: RecoveryLoginRequest, now: u64) -> Result<RecoveryLoginResponse, ApiError> {
        self.take_challenge(&req.nonce, req.practice_id, None, now)?;
        let state = self.registry(req.practice_id)?;
        recovery::verify_recovery_proof(&state.recovery_public(), req.practice_id, &req.nonce, &req.proof)
            .map_err(|_| unauthorized("login failed"))?;
        let tx = Self::tx(&mut self.conn)?;
        // One recovery at a time.
        tx.execute("DELETE FROM tokens WHERE practice_id = ?1 AND device_id IS NULL", params![req.practice_id.as_bytes()])?;
        let token = Self::issue_token(&tx, req.practice_id, None, now)?;
        let (wrap_rk, key_ring) = tx.query_row(
            "SELECT wrap_rk, key_ring FROM practices WHERE id = ?1",
            params![req.practice_id.as_bytes()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        tx.commit()?;
        Ok(RecoveryLoginResponse { token, expires_in_secs: TOKEN_TTL_SECS, wrap_rk, key_ring })
    }

    /// Checks a bearer token: known, not expired, and (device tokens) the device is still active
    /// in the verified registry.
    pub(crate) fn authenticate(&mut self, token: Option<&str>, now: u64) -> Result<Auth, ApiError> {
        let token = token.ok_or_else(|| unauthorized("no bearer token"))?;
        let hash = token_hash(token);
        let row: Option<TokenRow> = self
            .conn
            .query_row("SELECT hash, practice_id, device_id, expires_at FROM tokens WHERE hash = ?1", params![hash], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()?;
        let invalid = || unauthorized("unknown or expired token");
        let (stored, practice_id, device_id, expires_at) = row.ok_or_else(invalid)?;
        if !bool::from(stored.ct_eq(&hash)) {
            return Err(invalid());
        }
        if expires_at <= db_int(now) {
            self.conn.execute("DELETE FROM tokens WHERE hash = ?1", params![hash])?;
            return Err(invalid());
        }
        let practice_id = PracticeId::from_bytes(practice_id);
        let caller = match device_id.map(DeviceId::from_bytes) {
            Some(device_id) => {
                if !self.registry(practice_id)?.is_active(device_id) {
                    self.conn.execute("DELETE FROM tokens WHERE hash = ?1", params![hash])?;
                    return Err(forbidden("the device was revoked"));
                }
                Caller::Device(device_id)
            }
            None => Caller::Recovery,
        };
        Ok(Auth { practice_id, caller, token_hash: hash })
    }

    /// Refuses an app that is older than another device of the practice: it could not read that device's changes
    /// and would work (and send mails) on old data. A newer app raises the mark.
    pub(crate) fn check_schema(&mut self, auth: &Auth, schema: u32) -> Result<(), ApiError> {
        let id = auth.practice_id;
        let known: Option<u32> = self
            .conn
            .prepare_cached("SELECT schema FROM practice_schema WHERE practice_id = ?1")?
            .query_row(params![id.as_bytes()], |r| r.get(0))
            .optional()?;
        if schema < known.unwrap_or(0) {
            return Err(ApiError::bad(UPDATE_NEEDED));
        }
        if known != Some(schema) && matches!(auth.caller, Caller::Device(_)) {
            self.conn.execute(
                "INSERT INTO practice_schema (practice_id, schema) VALUES (?1, ?2) ON CONFLICT (practice_id) DO UPDATE SET schema = ?2",
                params![id.as_bytes(), schema],
            )?;
        }
        Ok(())
    }

    // ---- registry and keys -------------------------------------------------------------------

    pub(crate) fn registry_get(&mut self, auth: &Auth) -> Result<RegistryResponse, ApiError> {
        Ok(RegistryResponse { entries: self.registry_entries(auth.practice_id)? })
    }

    pub(crate) fn registry_append(&mut self, auth: &Auth, req: RegistryAppendRequest, now: u64) -> Result<RegistryAppendResponse, ApiError> {
        let practice_id = auth.practice_id;
        self.check_not_suspended(practice_id)?;
        let mut state = self.registry(practice_id)?;
        if req.entries.len() > MAX_APPEND_ENTRIES || req.wrapped_keys.len() > MAX_APPEND_KEYS {
            return Err(too_large("too many entries or wrapped keys"));
        }
        match auth.caller {
            Caller::Device(caller) => {
                if !state.is_admin(caller) {
                    return Err(forbidden("not an admin device"));
                }
                if req.entries.iter().any(|e| e.signed_by != SignedBy::Device || e.by != caller) {
                    return Err(ApiError::bad("every entry must be signed by the calling device"));
                }
            }
            Caller::Recovery => {
                let one_device = match (req.entries.as_slice(), req.wrapped_keys.as_slice()) {
                    ([entry], [key]) => {
                        entry.signed_by == SignedBy::Recovery
                            && entry.action == Action::Add
                            && key.recipient == entry.device.device_id
                            && key.by == entry.device.device_id
                    }
                    _ => false,
                };
                if !one_device || req.wrap_rk.is_some() || req.key_ring.is_some() || req.pairing_ticket.is_some() {
                    return Err(forbidden("a recovery token adds exactly one recovery-signed device with its own wrapped key"));
                }
            }
        }

        // Entries: verified one by one on a copy of the state, never trusted.
        let chain_len = state.head().seq + 1;
        if req.entries.first().is_some_and(|first| first.seq != chain_len) {
            return Err(ApiError(ErrorBody {
                head_seq: Some(chain_len),
                ..ErrorBody::new(ErrorCode::Conflict, "the registry chain moved")
            }));
        }
        // The chain is served whole, so it has a maximum length. Revocations are exempt (there
        // are never more of them than additions): a full chain must not keep a device in.
        let capped = req.entries.iter().any(|e| matches!(e.action, Action::Add | Action::Rotate));
        if capped && chain_len + req.entries.len() as u64 > MAX_REGISTRY_ENTRIES {
            return Err(too_large("the registry chain is full"));
        }
        let (mut added, mut revoked, mut rotated) = (Vec::new(), Vec::new(), None::<(u32, Option<[u8; 32]>, Option<[u8; 32]>)>);
        for entry in &req.entries {
            state.apply(entry).map_err(|e| ApiError::bad(e.to_string()))?;
            match entry.action {
                Action::Add => added.push(entry.device.device_id),
                Action::Revoke => revoked.push((entry.device.device_id, entry.revoked_last_seq)),
                Action::Rotate => {}
            }
            if let Some(epoch) = entry.epoch {
                rotated = Some((epoch, entry.wrap_rk_hash, entry.key_ring_hash));
            }
        }

        // Wrapped keys: signed by an admin, for an active device (both after the entries).
        for key in &req.wrapped_keys {
            let signer = state
                .device(key.by)
                .filter(|d| d.is_admin())
                .ok_or_else(|| ApiError::bad("a wrapped key is not signed by an active admin device"))?;
            key.verify(practice_id, &signer.public).map_err(|_| ApiError::bad("invalid wrapped key"))?;
            if !state.is_active(key.recipient) {
                return Err(ApiError::bad("a wrapped key is for a device that is not active"));
            }
        }
        let current_epoch = state.current_epoch();
        for device_id in &added {
            if state.is_active(*device_id)
                && !req.wrapped_keys.iter().any(|k| k.recipient == *device_id && k.epoch == current_epoch)
            {
                return Err(ApiError::bad("an added device has no wrapped key for the current epoch"));
            }
        }
        if let Some((epoch, wrap_rk_hash, key_ring_hash)) = rotated {
            for active in state.active() {
                if !req.wrapped_keys.iter().any(|k| k.recipient == active.public.device_id && k.epoch == epoch) {
                    return Err(ApiError::bad("rotation must include a wrapped key for every active device"));
                }
            }
            let Some(wrap_rk) = req.wrap_rk.as_deref() else {
                return Err(ApiError::bad("rotation must include wrap_rk"));
            };
            let Some(key_ring) = req.key_ring.as_deref() else {
                return Err(ApiError::bad("rotation must include key_ring"));
            };
            if let Some(expected) = wrap_rk_hash {
                if sha256(&[wrap_rk]) != expected {
                    return Err(ApiError::bad("wrap_rk does not match the hash signed in the registry"));
                }
            }
            if let Some(expected) = key_ring_hash {
                if sha256(&[key_ring]) != expected {
                    return Err(ApiError::bad("key_ring does not match the hash signed in the registry"));
                }
            }
        }
        if req.wrap_rk.as_ref().is_some_and(|w| w.len() != recovery::WRAP_RK_LEN) {
            return Err(ApiError::bad("wrap_rk has the wrong length"));
        }
        if req.key_ring.as_ref().is_some_and(|k| k.is_empty() || k.len() > MAX_KEY_RING_BYTES) {
            return Err(too_large("key_ring is empty or too large"));
        }

        let tx = Self::tx(&mut self.conn)?;
        for &(device_id, revoked_last_seq) in &revoked {
            if let Some(limit) = revoked_last_seq {
                let max_seq = last_device_seq(&tx, practice_id, device_id)?;
                if max_seq > limit {
                    return Err(conflict("the revoked device pushed newer changes; pull and retry"));
                }
            }
        }
        if let Some(ticket) = &req.pairing_ticket {
            let row: Option<([u8; 16], Option<String>, i64, i64)> = tx
                .query_row("SELECT practice_id, joined, state, expires_at FROM pairings WHERE ticket = ?1", params![ticket], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .optional()?;
            let (owner, joined, pairing_state, expires_at) = row.ok_or_else(|| not_found("no such pairing ticket"))?;
            if owner != *practice_id.as_bytes() {
                return Err(not_found("no such pairing ticket"));
            }
            if expires_at <= db_int(now) {
                return Err(expired("the pairing ticket has expired"));
            }
            let joined: PairingJoin = match (pairing_state, joined) {
                (PAIRING_JOINED, Some(joined)) => from_json(&joined)?,
                _ => return Err(conflict("the pairing mailbox is not waiting for a confirmation")),
            };
            if !added.contains(&joined.device.device_id) || state.device(joined.device.device_id).map(|d| d.public) != Some(joined.device) {
                return Err(ApiError::bad("the entries do not add the device that joined the pairing"));
            }
            tx.execute("UPDATE pairings SET state = ?1 WHERE ticket = ?2", params![PAIRING_COMPLETED, ticket])?;
        }
        // Registry entries, wrapped keys and the key ring count against the practice's storage.
        let used: u64 = tx.query_row("SELECT bytes_used FROM practices WHERE id = ?1", params![practice_id.as_bytes()], |r| r.get(0))?;
        let keys_before = key_bytes(&tx, practice_id)?;
        let mut entry_bytes = 0u64;
        for entry in &req.entries {
            let text = json(entry)?;
            entry_bytes += text.len() as u64;
            tx.execute(
                "INSERT INTO registry (practice_id, seq, entry) VALUES (?1, ?2, ?3)",
                params![practice_id.as_bytes(), db_int(entry.seq), text],
            )?;
        }
        for &(device_id, _) in &revoked {
            // The revoked device loses its login and its keys at once.
            tx.execute("DELETE FROM tokens WHERE practice_id = ?1 AND device_id = ?2", params![practice_id.as_bytes(), device_id.as_bytes()])?;
            tx.execute("DELETE FROM wrapped_keys WHERE practice_id = ?1 AND recipient = ?2", params![practice_id.as_bytes(), device_id.as_bytes()])?;
            tx.execute("DELETE FROM challenges WHERE practice_id = ?1 AND device_id = ?2", params![practice_id.as_bytes(), device_id.as_bytes()])?;
        }
        for key in &req.wrapped_keys {
            insert_wrapped_key(&tx, practice_id, key)?;
        }
        if let Some(wrap_rk) = &req.wrap_rk {
            tx.execute("UPDATE practices SET wrap_rk = ?1 WHERE id = ?2", params![wrap_rk, practice_id.as_bytes()])?;
        }
        if let Some(key_ring) = &req.key_ring {
            tx.execute("UPDATE practices SET key_ring = ?1 WHERE id = ?2", params![key_ring, practice_id.as_bytes()])?;
        }
        // An append that grows the practice must fit. The allowance is the quota plus a reserve,
        // so that a practice whose data filled the quota can still add, revoke and rotate. An
        // append that shrinks it (a revocation drops that device's keys) always fits.
        let now_used = (used + entry_bytes + key_bytes(&tx, practice_id)?).saturating_sub(keys_before);
        if now_used > used && now_used > self.limits.quota_bytes.saturating_add(self.limits.registry_reserve_bytes) {
            return Err(too_large("the practice's storage quota is used up"));
        }
        tx.execute("UPDATE practices SET bytes_used = ?1 WHERE id = ?2", params![db_int(now_used), practice_id.as_bytes()])?;
        if auth.caller == Caller::Recovery {
            // The recovery token is good for this one append only.
            tx.execute("DELETE FROM tokens WHERE hash = ?1", params![auth.token_hash])?;
        }
        tx.commit()?;
        let head = state.head();
        self.registries.insert(practice_id, state);
        Ok(RegistryAppendResponse { head })
    }

    pub(crate) fn keys(&mut self, auth: &Auth) -> Result<KeysResponse, ApiError> {
        let device_id = auth.device()?;
        let mut stmt = self
            .conn
            .prepare_cached("SELECT key FROM wrapped_keys WHERE practice_id = ?1 AND recipient = ?2 ORDER BY epoch")?;
        let rows = stmt.query_map(params![auth.practice_id.as_bytes(), device_id.as_bytes()], |r| r.get::<_, String>(0))?;
        let mut wrapped_keys = Vec::new();
        for row in rows {
            wrapped_keys.push(from_json(&row?)?);
        }
        let (key_ring, wrap_rk): (Option<Vec<u8>>, Vec<u8>) = self.conn.query_row(
            "SELECT key_ring, wrap_rk FROM practices WHERE id = ?1",
            params![auth.practice_id.as_bytes()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(KeysResponse { wrapped_keys, key_ring, wrap_rk: Some(wrap_rk) })
    }

    // ---- meet keys ---------------------------------------------------------------------------

    pub(crate) fn meet_key_put(&mut self, auth: &Auth, req: MeetKey, now: u64) -> Result<Empty, ApiError> {
        let caller = auth.device()?;
        self.check_not_suspended(auth.practice_id)?;
        let state = self.registry(auth.practice_id)?;
        if !state.is_admin(caller) {
            return Err(forbidden("not an admin device"));
        }
        let video_enabled: i64 = self.conn.query_row(
            "SELECT video_enabled FROM practices WHERE id = ?1",
            params![auth.practice_id.as_bytes()],
            |r| r.get(0),
        )?;
        if video_enabled == 0 {
            return Err(forbidden("video meetings are not enabled for this practice"));
        }
        self.conn.execute(
            "INSERT INTO meet_keys (practice_id, public_key, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (practice_id) DO UPDATE SET public_key = ?2, updated_at = ?3",
            params![auth.practice_id.as_bytes(), req.public_key.as_slice(), db_int(now)],
        )?;
        Ok(Empty {})
    }

    /// Returns any stored meet key regardless of `video_enabled` so existing meeting links are never invalidated.
    pub(crate) fn meet_key_get(&self, practice_id: PracticeId) -> Result<MeetKey, ApiError> {
        let row: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT public_key FROM meet_keys WHERE practice_id = ?1", params![practice_id.as_bytes()], |r| r.get(0))
            .optional()?;
        let bytes = row.ok_or_else(|| not_found("no meet key for this practice"))?;
        let public_key: [u8; 32] = bytes.try_into().map_err(|_| ApiError::internal("stored meet key has wrong length"))?;
        Ok(MeetKey { public_key })
    }

    // ---- pairing -----------------------------------------------------------------------------

    /// Drops mailboxes that expired more than one lifetime ago (until then an expired ticket
    /// still answers "expired" rather than "not found").
    fn purge_pairings(conn: &Connection, now: u64) -> Result<(), ApiError> {
        conn.execute("DELETE FROM pairings WHERE expires_at <= ?1", params![db_int(now.saturating_sub(PAIRING_TTL_SECS))])?;
        // An expired mailbox keeps nothing but the fact that it existed.
        conn.execute(
            "UPDATE pairings SET joined = NULL WHERE expires_at <= ?1 AND joined IS NOT NULL",
            params![db_int(now)],
        )?;
        Ok(())
    }

    pub(crate) fn pairing_create(&mut self, auth: &Auth, req: PairingCreateRequest, now: u64) -> Result<PairingCreateResponse, ApiError> {
        let caller = auth.device()?;
        self.check_not_suspended(auth.practice_id)?;
        let state = self.registry(auth.practice_id)?;
        let admin = state.device(caller).filter(|d| d.is_admin()).ok_or_else(|| forbidden("not an admin device"))?;
        if !pairing::is_valid_ticket(&req.ticket) {
            return Err(ApiError::bad("malformed ticket"));
        }
        if req.offer.practice_id != auth.practice_id || req.offer.admin != admin.public {
            return Err(ApiError::bad("the offer does not name the calling practice and device"));
        }
        let tx = Self::tx(&mut self.conn)?;
        Self::purge_pairings(&tx, now)?;
        let open: i64 = tx.query_row(
            "SELECT COUNT(*) FROM pairings WHERE practice_id = ?1 AND expires_at > ?2 AND state != ?3",
            params![auth.practice_id.as_bytes(), db_int(now), PAIRING_COMPLETED],
            |r| r.get(0),
        )?;
        if open >= i64::from(self.limits.max_open_pairings) {
            return Err(ApiError::new(ErrorCode::RateLimited, "too many open pairings"));
        }
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO pairings (ticket, practice_id, offer, state, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![req.ticket, auth.practice_id.as_bytes(), json(&req.offer)?, PAIRING_OPEN, db_int(now + PAIRING_TTL_SECS)],
        )?;
        if inserted == 0 {
            return Err(conflict("the ticket was used already"));
        }
        tx.commit()?;
        Ok(PairingCreateResponse { expires_in_secs: PAIRING_TTL_SECS })
    }

    /// A mailbox that exists and has not expired: `(state, offer, join, expires_at)`.
    fn pairing_row(conn: &Connection, ticket: &str, now: u64) -> Result<(i64, String, Option<String>, i64), ApiError> {
        if !pairing::is_valid_ticket(ticket) {
            return Err(not_found("no such pairing ticket"));
        }
        let row: Option<(i64, String, Option<String>, i64)> = conn
            .query_row("SELECT state, offer, joined, expires_at FROM pairings WHERE ticket = ?1", params![ticket], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()?;
        let row = row.ok_or_else(|| not_found("no such pairing ticket"))?;
        if row.3 <= db_int(now) {
            return Err(expired("the pairing ticket has expired"));
        }
        Ok(row)
    }

    pub(crate) fn pairing_status(&mut self, ticket: &str, now: u64) -> Result<PairingStatusResponse, ApiError> {
        Self::purge_pairings(&self.conn, now)?;
        let (state, offer, joined, expires_at) = Self::pairing_row(&self.conn, ticket, now)?;
        let offer: PairingOffer = from_json(&offer)?;
        let join = joined.as_deref().map(from_json::<PairingJoin>).transpose()?;
        let state = match state {
            PAIRING_OPEN => PairingState::Open,
            PAIRING_JOINED => PairingState::Joined,
            _ => PairingState::Completed,
        };
        Ok(PairingStatusResponse { state, offer, join, expires_in_secs: u64::try_from(expires_at).unwrap_or(0).saturating_sub(now) })
    }

    pub(crate) fn pairing_join(&mut self, ticket: &str, req: PairingJoinRequest, now: u64) -> Result<Empty, ApiError> {
        let tx = Self::tx(&mut self.conn)?;
        Self::purge_pairings(&tx, now)?;
        let (state, ..) = Self::pairing_row(&tx, ticket, now)?;
        if state != PAIRING_OPEN {
            return Err(conflict("the pairing mailbox was joined already"));
        }
        tx.execute(
            "UPDATE pairings SET state = ?1, joined = ?2 WHERE ticket = ?3",
            params![PAIRING_JOINED, json(&req.join)?, ticket],
        )?;
        tx.commit()?;
        Ok(Empty {})
    }

    // ---- changes -----------------------------------------------------------------------------

    /// Stores a push, all or nothing.
    ///
    /// **Retry rule.** The envelopes of a request must carry consecutive `device_seq`s. Those up
    /// to the device's last stored one must be byte-identical to what is stored: they are not
    /// stored again and are answered with the server seq they already have. The rest must start
    /// at last + 1 and is appended. So a client whose answer got lost can send the same request
    /// again (also with more envelopes at its end) and gets the same seqs. An old `device_seq`
    /// with other bytes, a skipped one or a non-consecutive one is a `gap`.
    ///
    /// **Exclusive push.** With `base_seq` the request succeeds only if its envelopes end up at
    /// exactly `base_seq + 1 …`: for a fresh push that means head = `base_seq`; for a retry it
    /// means the envelopes were stored right after `base_seq`, i.e. the first attempt did win.
    ///
    /// A client may therefore re-send an unsettled exclusive push byte-identically with its
    /// original `base_seq` until it gets a definite answer: stored right after `base_seq`
    /// earlier → success with the original seqs; never stored and the head has moved →
    /// `conflict`; never stored and the head is still `base_seq` → stored now. And once
    /// `conflict` was answered for an envelope and a `base_seq`, that pair is never accepted
    /// later: at that moment the envelope was not stored and head > `base_seq` (head <
    /// `base_seq` cannot be an honest client's case: it pulled `base_seq` from this server);
    /// the head only grows (seqs are never reused or deleted), so head = `base_seq` cannot
    /// come back, and the envelope can only ever be stored at a seq > `base_seq` + 1.
    pub(crate) fn push(&mut self, auth: &Auth, req: PushRequest) -> Result<PushResponse, ApiError> {
        let device_id = auth.device()?;
        let practice_id = auth.practice_id;
        self.check_not_suspended(practice_id)?;
        if req.batches.len() > MAX_PUSH_BATCHES {
            return Err(too_large("too many batches in one push"));
        }
        let state = self.registry(practice_id)?;
        let sender = state.active_device(device_id).ok_or_else(|| forbidden("the device was revoked"))?.public;
        for envelope in &req.batches {
            if envelope.device_id() != device_id {
                return Err(ApiError::bad("an envelope is from another device"));
            }
            envelope.verify_signature(practice_id, &sender).map_err(|e| match e {
                ProtoError::TooLarge => too_large("an envelope is too large"),
                other => ApiError::bad(other.to_string()),
            })?;
        }

        let quota_limit = self.limits.quota_bytes;
        let max_total = self.limits.max_total_bytes;
        let min_free = self.limits.min_free_bytes;
        let avail = if min_free > 0 { self.available_disk_bytes() } else { None };
        let tx = Self::tx(&mut self.conn)?;
        let (head, used): (u64, u64) = tx.query_row(
            "SELECT head_seq, bytes_used FROM practices WHERE id = ?1",
            params![practice_id.as_bytes()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let last = last_device_seq(&tx, practice_id, device_id)?;
        let gap = || ApiError(ErrorBody::gap(last + 1));

        // Consecutive device seqs that start no later than the next expected one.
        let first = req.batches.first().map_or(last + 1, Envelope::device_seq);
        if first > last + 1 {
            return Err(gap());
        }
        for (i, envelope) in req.batches.iter().enumerate() {
            if envelope.device_seq() != first + i as u64 {
                return Err(gap());
            }
        }

        // The part that is stored already must be the very same bytes.
        let known = usize::try_from(last + 1 - first).unwrap_or(usize::MAX).min(req.batches.len());
        let mut seqs = Vec::with_capacity(req.batches.len());
        for envelope in &req.batches[..known] {
            let row: Option<(u64, Vec<u8>)> = tx
                .query_row(
                    "SELECT seq, envelope FROM changes WHERE practice_id = ?1 AND device_id = ?2 AND device_seq = ?3",
                    params![practice_id.as_bytes(), device_id.as_bytes(), db_int(envelope.device_seq())],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((seq, stored)) = row else {
                return Err(gap());
            };
            if stored != envelope.to_bytes() {
                return Err(gap());
            }
            seqs.push(seq);
        }
        let fresh = &req.batches[known..];

        if let Some(base) = req.base_seq {
            let in_place = seqs.iter().enumerate().all(|(i, seq)| base.checked_add(1 + i as u64) == Some(*seq));
            let only_retry = known > 0 && fresh.is_empty();
            if !in_place || (!only_retry && base.checked_add(known as u64) != Some(head)) {
                return Err(ApiError(ErrorBody::conflict(head)));
            }
        }

        let new_bytes: u64 = fresh.iter().map(|e| e.stored_size() as u64).sum();
        if used.saturating_add(new_bytes) > quota_limit {
            return Err(too_large("the practice's storage quota is used up"));
        }
        check_global_tx(&tx, max_total, min_free, avail, new_bytes)?;
        let mut next = head;
        for envelope in fresh {
            next += 1;
            tx.execute(
                "INSERT INTO changes (practice_id, seq, device_id, device_seq, envelope) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![practice_id.as_bytes(), db_int(next), device_id.as_bytes(), db_int(envelope.device_seq()), envelope.to_bytes()],
            )?;
            seqs.push(next);
        }
        if !fresh.is_empty() {
            tx.execute(
                "UPDATE practices SET head_seq = ?1, bytes_used = ?2 WHERE id = ?3",
                params![db_int(next), db_int(used + new_bytes), practice_id.as_bytes()],
            )?;
        }
        tx.commit()?;
        self.note_disk_written(new_bytes);
        Ok(PushResponse { seqs, head_seq: next })
    }

    pub(crate) fn pull(&mut self, auth: &Auth, query: PullQuery) -> Result<PullResponse, ApiError> {
        auth.device()?;
        let practice_id = auth.practice_id;
        let limit = query.limit.unwrap_or(DEFAULT_PULL_LIMIT).clamp(1, MAX_PULL_LIMIT);
        let (head_seq, compacted_before): (u64, u64) = self.conn.query_row(
            "SELECT head_seq, compacted_before FROM practices WHERE id = ?1",
            params![practice_id.as_bytes()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (fetch_after, reported_compacted) = if compacted_before > 0 && query.after + 1 < compacted_before {
            (compacted_before - 1, Some(compacted_before))
        } else {
            (query.after, None)
        };
        let mut stmt = self
            .conn
            .prepare_cached("SELECT seq, envelope FROM changes WHERE practice_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3")?;
        let mut rows = stmt.query(params![practice_id.as_bytes(), db_int(fetch_after), limit])?;
        let mut batches = Vec::new();
        let mut bytes = 0usize;
        while let Some(row) = rows.next()? {
            let (seq, stored): (u64, Vec<u8>) = (row.get(0)?, row.get(1)?);
            // The answer's size is capped, but it always makes progress.
            bytes += stored.len();
            if !batches.is_empty() && bytes > self.limits.max_pull_bytes {
                break;
            }
            let envelope = Envelope::from_bytes(&stored).map_err(|_| ApiError::internal("stored envelope is unreadable"))?;
            batches.push(SequencedEnvelope { seq, envelope });
        }
        let last = batches.last().map_or(fetch_after, |b| b.seq);
        Ok(PullResponse { batches, head_seq, has_more: last < head_seq, compacted_before: reported_compacted })
    }

    /// Atomically replaces all envelopes `<= req.up_to_seq` with admin-signed snapshot envelopes
    /// and deletes all blobs of the practice not listed in `req.keep_blobs` (GDPR Art. 17).
    pub(crate) fn compact(&mut self, auth: &Auth, req: CompactRequest) -> Result<CompactResponse, ApiError> {
        let device_id = auth.device()?;
        let practice_id = auth.practice_id;
        self.check_not_suspended(practice_id)?;
        if req.snapshots.is_empty() {
            return Err(ApiError::bad("at least one snapshot envelope is required"));
        }
        if req.snapshots.len() > MAX_PUSH_BATCHES {
            return Err(too_large("too many snapshot envelopes"));
        }
        let state = self.registry(practice_id)?;
        let sender = state
            .active_device(device_id)
            .filter(|d| d.is_admin())
            .ok_or_else(|| forbidden("not an admin device"))?
            .public;
        for envelope in &req.snapshots {
            if envelope.device_id() != device_id {
                return Err(ApiError::bad("a snapshot envelope is from another device"));
            }
            envelope.verify_signature(practice_id, &sender).map_err(|e| match e {
                ProtoError::TooLarge => too_large("an envelope is too large"),
                other => ApiError::bad(other.to_string()),
            })?;
        }

        let quota_limit = self.limits.quota_bytes;
        let max_total = self.limits.max_total_bytes;
        let min_free = self.limits.min_free_bytes;
        let avail = if min_free > 0 { self.available_disk_bytes() } else { None };
        let tx = Self::tx(&mut self.conn)?;
        let (head, used): (u64, u64) = tx.query_row(
            "SELECT head_seq, bytes_used FROM practices WHERE id = ?1",
            params![practice_id.as_bytes()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if req.up_to_seq != head {
            return Err(ApiError(ErrorBody::conflict(head)));
        }
        let last = last_device_seq(&tx, practice_id, device_id)?;
        for (i, envelope) in req.snapshots.iter().enumerate() {
            if envelope.device_seq() != last + 1 + i as u64 {
                return Err(ApiError(ErrorBody::gap(last + 1)));
            }
        }

        // Preserve highest seen device_seq per device before deleting compacted envelopes.
        tx.execute(
            "INSERT INTO device_seqs (practice_id, device_id, last_seq)
             SELECT practice_id, device_id, MAX(device_seq)
             FROM changes
             WHERE practice_id = ?1 AND seq <= ?2
             GROUP BY practice_id, device_id
             ON CONFLICT (practice_id, device_id) DO UPDATE SET last_seq = MAX(device_seqs.last_seq, excluded.last_seq)",
            params![practice_id.as_bytes(), db_int(req.up_to_seq)],
        )?;
        let dropped_envelopes = tx.execute(
            "DELETE FROM changes WHERE practice_id = ?1 AND seq <= ?2",
            params![practice_id.as_bytes(), db_int(req.up_to_seq)],
        )? as u64;

        let compacted_before = req.up_to_seq + 1;
        let mut next = req.up_to_seq;
        for envelope in &req.snapshots {
            next += 1;
            tx.execute(
                "INSERT INTO changes (practice_id, seq, device_id, device_seq, envelope) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![practice_id.as_bytes(), db_int(next), device_id.as_bytes(), db_int(envelope.device_seq()), envelope.to_bytes()],
            )?;
        }

        let keep: HashSet<BlobId> = req.keep_blobs.into_iter().collect();
        let all_blobs: Vec<BlobId> = {
            let mut stmt = tx.prepare("SELECT id FROM blobs WHERE practice_id = ?1")?;
            let rows = stmt.query_map(params![practice_id.as_bytes()], |r| {
                let raw: [u8; 16] = r.get(0)?;
                Ok(BlobId::from_bytes(raw))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let to_drop: Vec<BlobId> = all_blobs.into_iter().filter(|id| !keep.contains(id)).collect();
        for id in &to_drop {
            tx.execute("DELETE FROM blobs WHERE practice_id = ?1 AND id = ?2", params![practice_id.as_bytes(), id.as_bytes()])?;
        }
        let dropped_blobs = to_drop.len() as u64;

        let changes_bytes: u64 = tx.query_row(
            "SELECT COALESCE(SUM(LENGTH(envelope)), 0) FROM changes WHERE practice_id = ?1",
            params![practice_id.as_bytes()],
            |r| r.get(0),
        )?;
        let blobs_bytes: u64 = tx.query_row(
            "SELECT COALESCE(SUM(size), 0) FROM blobs WHERE practice_id = ?1",
            params![practice_id.as_bytes()],
            |r| r.get(0),
        )?;
        let registry_bytes: u64 = tx.query_row(
            "SELECT COALESCE(SUM(LENGTH(entry)), 0) FROM registry WHERE practice_id = ?1",
            params![practice_id.as_bytes()],
            |r| r.get(0),
        )?;
        let new_used = changes_bytes + blobs_bytes + registry_bytes + key_bytes(&tx, practice_id)?;
        if new_used > used {
            if new_used > quota_limit {
                return Err(too_large("the practice's storage quota is used up"));
            }
            check_global_tx(&tx, max_total, min_free, avail, new_used - used)?;
        }
        tx.execute(
            "UPDATE practices SET head_seq = ?1, compacted_before = ?2, bytes_used = ?3 WHERE id = ?4",
            params![db_int(next), db_int(compacted_before), db_int(new_used), practice_id.as_bytes()],
        )?;
        tx.commit()?;

        for id in to_drop {
            self.blobs.delete(practice_id, id);
        }
        if new_used > used {
            self.note_disk_written(new_used - used);
        } else {
            self.disk_avail_cache = None;
        }
        Ok(CompactResponse { seq: next, dropped_envelopes, dropped_blobs })
    }

    // ---- blobs -------------------------------------------------------------------------------

    pub(crate) fn blob_put(&mut self, auth: &Auth, id: BlobId, bytes: Vec<u8>) -> Result<BlobPutResponse, ApiError> {
        auth.device()?;
        let practice_id = auth.practice_id;
        self.check_not_suspended(practice_id)?;
        blob::check_stored_size(bytes.len()).map_err(|e| match e {
            ProtoError::TooLarge => too_large("the blob is too large"),
            _ => ApiError::bad("a blob must be a power of two of at least 4096 bytes"),
        })?;
        let size = bytes.len() as u64;
        let digest = sha256(&[&bytes]);
        let max_total = self.limits.max_total_bytes;
        let min_free = self.limits.min_free_bytes;
        let avail = if min_free > 0 { self.available_disk_bytes() } else { None };
        let tx = Self::tx(&mut self.conn)?;
        let existing: Option<[u8; 32]> = tx
            .query_row("SELECT sha256 FROM blobs WHERE practice_id = ?1 AND id = ?2", params![practice_id.as_bytes(), id.as_bytes()], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(existing) = existing {
            // Other bytes: blobs never change.
            if existing != digest {
                return Err(conflict("the blob exists with other content"));
            }
            // The same bytes again: a retry. It also heals a row whose file is gone (e.g. lost
            // with a disk; `GET` answers `not_found` for it, so the client uploads again).
            if !self.blobs.has(practice_id, id, size) {
                self.blobs.write(practice_id, id, bytes)?;
            }
            return Ok(BlobPutResponse { id, size });
        }
        let used: u64 = tx.query_row("SELECT bytes_used FROM practices WHERE id = ?1", params![practice_id.as_bytes()], |r| r.get(0))?;
        if used.saturating_add(size) > self.limits.quota_bytes {
            return Err(too_large("the practice's storage quota is used up"));
        }
        check_global_tx(&tx, max_total, min_free, avail, size)?;
        tx.execute(
            "INSERT INTO blobs (practice_id, id, size, sha256) VALUES (?1, ?2, ?3, ?4)",
            params![practice_id.as_bytes(), id.as_bytes(), db_int(size), digest],
        )?;
        tx.execute("UPDATE practices SET bytes_used = ?1 WHERE id = ?2", params![db_int(used + size), practice_id.as_bytes()])?;
        // The file is durable (file and directory synced) before the row that promises it.
        self.blobs.write(practice_id, id, bytes)?;
        tx.commit()?;
        self.note_disk_written(size);
        Ok(BlobPutResponse { id, size })
    }

    pub(crate) fn blob_get(&mut self, auth: &Auth, id: BlobId) -> Result<Vec<u8>, ApiError> {
        auth.device()?;
        let practice_id = auth.practice_id;
        let known: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM blobs WHERE practice_id = ?1 AND id = ?2)",
            params![practice_id.as_bytes(), id.as_bytes()],
            |r| r.get(0),
        )?;
        if !known {
            return Err(not_found("no such blob"));
        }
        // A row without its file is answered like an unknown blob: uploading it again heals it.
        self.blobs.read(practice_id, id)?.ok_or_else(|| not_found("no such blob"))
    }

    // ---- cloud auto-backups ------------------------------------------------------------------

    pub(crate) fn backup_list(&mut self, auth: &Auth) -> Result<BackupListResponse, ApiError> {
        auth.device()?;
        let practice_id = auth.practice_id;
        let mut stmt = self.conn.prepare(
            "SELECT date, size, created_at FROM backups WHERE practice_id = ?1 ORDER BY date DESC",
        )?;
        let rows = stmt
            .query_map(params![practice_id.as_bytes()], |r| {
                Ok(BackupMeta { date: r.get(0)?, size: r.get::<_, i64>(1)? as u64, created_at: r.get::<_, i64>(2)? as u64 })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(BackupListResponse { backups: rows })
    }

    pub(crate) fn backup_put(&mut self, auth: &Auth, date: String, bytes: Vec<u8>, now: u64) -> Result<BackupPutResponse, ApiError> {
        auth.device()?;
        let practice_id = auth.practice_id;
        self.check_not_suspended(practice_id)?;
        if !easyprax_proto::backup::is_valid_backup_date(&date) {
            return Err(ApiError::bad("invalid backup date (expected YYYY-MM-DD)"));
        }
        if bytes.len() > easyprax_proto::backup::MAX_AUTO_BACKUP_BYTES {
            return Err(too_large("the backup file is too large"));
        }
        if !bytes.starts_with(b"EPRXBK\x00\x01") {
            return Err(ApiError::bad("not an encrypted easyPrax backup file"));
        }
        let size = bytes.len() as u64;
        let max_total = self.limits.max_total_bytes;
        let min_free = self.limits.min_free_bytes;
        let avail = if min_free > 0 { self.available_disk_bytes() } else { None };
        let tx = Self::tx(&mut self.conn)?;
        check_global_tx(&tx, max_total, min_free, avail, size)?;
        self.backups.write(practice_id, &date, bytes)?;
        tx.execute(
            "INSERT OR REPLACE INTO backups (practice_id, date, size, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![practice_id.as_bytes(), &date, db_int(size), db_int(now)],
        )?;
        let all_dates: Vec<String> = {
            let mut stmt = tx.prepare("SELECT date FROM backups WHERE practice_id = ?1 ORDER BY date")?;
            let rows = stmt.query_map(params![practice_id.as_bytes()], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let pruned = easyprax_proto::backup::prune_backup_dates(&all_dates);
        for old_date in &pruned {
            tx.execute(
                "DELETE FROM backups WHERE practice_id = ?1 AND date = ?2",
                params![practice_id.as_bytes(), old_date],
            )?;
            self.backups.delete(practice_id, old_date);
        }
        tx.commit()?;
        self.note_disk_written(size);
        Ok(BackupPutResponse { date, size, pruned })
    }

    pub(crate) fn backup_get(&mut self, auth: &Auth, date: &str) -> Result<Vec<u8>, ApiError> {
        auth.device()?;
        if !easyprax_proto::backup::is_valid_backup_date(date) {
            return Err(ApiError::bad("invalid backup date"));
        }
        let practice_id = auth.practice_id;
        let known: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM backups WHERE practice_id = ?1 AND date = ?2)",
            params![practice_id.as_bytes(), date],
            |r| r.get(0),
        )?;
        if !known {
            return Err(not_found("no such backup"));
        }
        self.backups.read(practice_id, date)?.ok_or_else(|| not_found("no such backup"))
    }

    pub(crate) fn backup_delete(&mut self, auth: &Auth, date: &str) -> Result<Empty, ApiError> {
        auth.device()?;
        if !easyprax_proto::backup::is_valid_backup_date(date) {
            return Err(ApiError::bad("invalid backup date"));
        }
        let practice_id = auth.practice_id;
        self.check_not_suspended(practice_id)?;
        self.conn.execute(
            "DELETE FROM backups WHERE practice_id = ?1 AND date = ?2",
            params![practice_id.as_bytes(), date],
        )?;
        self.backups.delete(practice_id, date);
        Ok(Empty {})
    }

    // ---- housekeeping ------------------------------------------------------------------------

    /// Drops what has expired: tokens, nonces, pairing mailboxes.
    pub(crate) fn purge(&mut self, now: u64) -> Result<(), ApiError> {
        self.conn.execute("DELETE FROM tokens WHERE expires_at <= ?1", params![db_int(now)])?;
        self.conn.execute("DELETE FROM challenges WHERE expires_at <= ?1", params![db_int(now)])?;
        Self::purge_pairings(&self.conn, now)
    }

    /// Row counts of the short-lived tables `(tokens, challenges, pairings)`, for tests.
    pub(crate) fn transient_counts(&self) -> Result<(u64, u64, u64), ApiError> {
        let count = |table: &str| self.conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get::<_, u64>(0));
        Ok((count("tokens")?, count("challenges")?, count("pairings")?))
    }
}

/// Highest `device_seq` ever stored for `(practice_id, device_id)` (including compacted history).
fn last_device_seq(tx: &Transaction<'_>, practice_id: PracticeId, device_id: DeviceId) -> Result<u64, ApiError> {
    let from_changes: u64 = tx.query_row(
        "SELECT COALESCE(MAX(device_seq), 0) FROM changes WHERE practice_id = ?1 AND device_id = ?2",
        params![practice_id.as_bytes(), device_id.as_bytes()],
        |r| r.get(0),
    )?;
    let from_history: u64 = tx
        .query_row(
            "SELECT last_seq FROM device_seqs WHERE practice_id = ?1 AND device_id = ?2",
            params![practice_id.as_bytes(), device_id.as_bytes()],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    Ok(from_changes.max(from_history))
}

fn check_global_tx(
    tx: &Transaction<'_>,
    max_total_bytes: u64,
    min_free_bytes: u64,
    avail_bytes: Option<u64>,
    incoming: u64,
) -> Result<(), ApiError> {
    if incoming == 0 {
        return Ok(());
    }
    if max_total_bytes > 0 {
        let total: u64 = tx.query_row("SELECT COALESCE(SUM(bytes_used), 0) FROM practices", [], |r| r.get(0))?;
        if total.saturating_add(incoming) > max_total_bytes {
            return Err(quota("server storage full"));
        }
    }
    if min_free_bytes > 0 {
        if let Some(avail) = avail_bytes {
            if avail < min_free_bytes.saturating_add(incoming) {
                return Err(quota("server storage full"));
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn query_disk_avail(path: &Path) -> Option<u64> {
    use std::process::Command;
    if let Ok(out) = Command::new("df").args(["-B1", "--output=avail"]).arg(path).output() {
        if out.status.success() {
            if let Some(val) = String::from_utf8_lossy(&out.stdout)
                .lines()
                .rev()
                .find_map(|line| line.trim().parse::<u64>().ok())
            {
                return Some(val);
            }
        }
    }
    let out = Command::new("df").args(["-Pk"]).arg(path).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1)?;
    let kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
    Some(kb.saturating_mul(1024))
}

#[cfg(not(unix))]
fn query_disk_avail(_path: &Path) -> Option<u64> {
    None
}

/// Bytes of a practice's wrapped keys (one per device and epoch) and key-ring record.
fn key_bytes(conn: &Connection, practice_id: PracticeId) -> Result<u64, ApiError> {
    Ok(conn.query_row(
        "SELECT (SELECT COALESCE(SUM(LENGTH(key)), 0) FROM wrapped_keys WHERE practice_id = ?1)
              + (SELECT COALESCE(LENGTH(key_ring), 0) FROM practices WHERE id = ?1)",
        params![practice_id.as_bytes()],
        |r| r.get(0),
    )?)
}

fn insert_wrapped_key(tx: &Transaction<'_>, practice_id: PracticeId, key: &WrappedKey) -> Result<(), ApiError> {
    tx.execute(
        "INSERT OR REPLACE INTO wrapped_keys (practice_id, recipient, epoch, key) VALUES (?1, ?2, ?3, ?4)",
        params![practice_id.as_bytes(), key.recipient.as_bytes(), key.epoch, json(key)?],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_sweeps_leftover_blob_temp_files() {
        let dir = std::env::temp_dir().join(format!("easyprax-sync-sweep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let practice_dir = dir.join("blobs").join("01900000000070008000000000000001");
        fs::create_dir_all(&practice_dir).unwrap();
        let keep = practice_dir.join("abcdef0123456789");
        let stale = practice_dir.join("abcdef0123456789.tmp-0011223344556677");
        fs::write(&keep, b"real").unwrap();
        fs::write(&stale, b"partial").unwrap();

        let _store = Store::open(Some(&dir), Limits::default()).unwrap();
        assert!(keep.exists(), "real blob file must remain");
        assert!(!stale.exists(), "leftover .tmp-* file must be swept on open");
        let _ = fs::remove_dir_all(&dir);
    }
}
