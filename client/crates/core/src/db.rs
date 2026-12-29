//! The local database: one SQLCipher file, opened with the raw key from the vault (design section 8).

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use zeroize::Zeroizing;

use crate::error::{internal, Result};

pub(crate) const FILE: &str = "practice.db";

/// Version of the local table layout (`PRAGMA user_version`); see [`migrate`].
const LAYOUT: i64 = 3;

pub(crate) fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Opens (or creates) the database. A wrong key shows as an error on the first read.
pub(crate) fn open(dir: &Path, key: &[u8; 32]) -> Result<Connection> {
    crate::util::create_private_dir(dir)?;
    let conn = Connection::open(path(dir))?;
    // Raw key: SQLCipher skips its own key derivation, the vault has done that work with Argon2id.
    // The key text is built in place in a buffer that is wiped (no intermediate hex string).
    let mut pragma = Zeroizing::new(String::with_capacity(96));
    pragma.push_str("PRAGMA key = \"x'");
    for byte in key {
        pragma.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        pragma.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
    }
    pragma.push_str("'\";");
    conn.execute_batch(&pragma)?;
    conn.execute_batch(
        "PRAGMA cipher_memory_security = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA secure_delete = ON;
         PRAGMA journal_mode = DELETE;",
    )?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
        .map_err(|_| internal("Die Datenbank lässt sich mit diesem Schlüssel nicht öffnen"))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    migrate(&conn)?;
    Ok(conn)
}

/// Brings the tables to [`LAYOUT`]. Each step runs once, in order; add new steps at the end.
fn migrate(conn: &Connection) -> Result<()> {
    let have: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if have > LAYOUT {
        return Err(crate::error::err(
            "update_needed",
            "Die Daten auf diesem Gerät stammen von einer neueren Version von easyPrax. Bitte easyPrax aktualisieren.",
        ));
    }
    if have < 1 {
        conn.execute_batch(
            "BEGIN;
             -- every synced record: fields as JSON, one hlc per field, tombstone
             CREATE TABLE records (
                 type TEXT NOT NULL,
                 id TEXT NOT NULL,
                 fields TEXT NOT NULL,
                 hlcs TEXT NOT NULL,
                 deleted_hlc TEXT,
                 PRIMARY KEY (type, id)
             ) WITHOUT ROWID;
             CREATE INDEX records_client ON records (type, json_extract(fields, '$.client_id'));
             -- all changes of record types whose state depends on more than the newest value per field (invoices)
             CREATE TABLE history (
                 type TEXT NOT NULL,
                 id TEXT NOT NULL,
                 hlc TEXT NOT NULL,
                 change TEXT NOT NULL,
                 PRIMARY KEY (type, id, hlc)
             ) WITHOUT ROWID;
             -- local changes not yet sealed into an envelope
             CREATE TABLE outbox (n INTEGER PRIMARY KEY AUTOINCREMENT, change TEXT NOT NULL);
             -- sealed envelopes not yet acknowledged by the server; re-sent byte for byte after a lost answer
             CREATE TABLE sealed (
                 device_seq INTEGER PRIMARY KEY,
                 envelope TEXT NOT NULL,
                 changes INTEGER NOT NULL,
                 base_seq INTEGER
             );
             -- last device_seq seen per device (continuity check on pull)
             CREATE TABLE seen (device_id TEXT PRIMARY KEY, device_seq INTEGER NOT NULL) WITHOUT ROWID;
             -- changes from a newer schema, kept until the app is updated
             CREATE TABLE unapplied (n INTEGER PRIMARY KEY AUTOINCREMENT, change TEXT NOT NULL);
             -- encrypted files under blobs/: key, local file name, whether the server has it
             CREATE TABLE blobs (
                 id TEXT PRIMARY KEY,
                 key TEXT NOT NULL,
                 file TEXT,
                 uploaded INTEGER NOT NULL DEFAULT 0
             ) WITHOUT ROWID;
             CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
             PRAGMA user_version = 1;
             COMMIT;",
        )?;
    }
    if have < 2 {
        // With every sealed envelope: its changes (to queue them again should the server hold other bytes
        // under that number) and, for a finalisation, the blob that belongs to it.
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE sealed ADD COLUMN payload TEXT;
             ALTER TABLE sealed ADD COLUMN blob TEXT;
             PRAGMA user_version = 2;
             COMMIT;",
        )?;
    }
    if have < 3 {
        // Deleted records used to keep their fields under the tombstone. Invoices stay: a deleted draft may still
        // turn out to be final. `erased` makes the next unlock remove the files nothing refers to.
        conn.execute_batch(
            "BEGIN;
             UPDATE records SET fields = '{}', hlcs = '{}' WHERE deleted_hlc IS NOT NULL AND type <> 'invoice';
             INSERT INTO meta (key, value) VALUES ('erased', '1') ON CONFLICT (key) DO UPDATE SET value = '1';
             PRAGMA user_version = 3;
             COMMIT;",
        )?;
    }
    Ok(())
}

pub(crate) fn meta_get(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
}

pub(crate) fn meta_set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2", params![key, value])?;
    Ok(())
}

pub(crate) fn meta_u64(conn: &Connection, key: &str) -> Result<u64> {
    Ok(meta_get(conn, key)?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// Removes the database file and what SQLite may have left beside it.
pub(crate) fn delete(dir: &Path) {
    for name in [FILE.to_string(), format!("{FILE}-journal"), format!("{FILE}-wal"), format!("{FILE}-shm")] {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_3_empties_old_tombstones() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path(), &[7; 32]).unwrap();
        assert_eq!(conn.query_row("PRAGMA secure_delete", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        // As 0.2.x left it: deleted records with their fields still underneath.
        conn.execute_batch(
            "INSERT INTO records (type, id, fields, hlcs, deleted_hlc) VALUES
                 ('client', 'a', '{\"first_name\":\"Nina\"}', '{\"first_name\":\"h\"}', 'h'),
                 ('client', 'b', '{\"first_name\":\"Paul\"}', '{}', NULL),
                 ('invoice', 'c', '{\"amount\":\"1.00\"}', '{}', 'h');
             UPDATE meta SET value = '0' WHERE key = 'erased';
             PRAGMA user_version = 2;",
        )
        .unwrap();
        drop(conn);
        let conn = open(dir.path(), &[7; 32]).unwrap();
        let fields = |id: &str| conn.query_row("SELECT fields FROM records WHERE id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!((fields("a").as_str(), fields("b").as_str(), fields("c").as_str()), ("{}", "{\"first_name\":\"Paul\"}", "{\"amount\":\"1.00\"}"));
        assert_eq!(meta_get(&conn, "erased").unwrap().as_deref(), Some("1"));
    }
}
