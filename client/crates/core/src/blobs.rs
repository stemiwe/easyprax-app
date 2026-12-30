//! Encrypted files (logo, signature, invoice PDFs): each one a proto blob under `blobs/` with a random file
//! name, never in clear on disk. The key travels inside the record field that references the blob; the UI only
//! ever sees `{id, size, mime, name}`.

use std::fs;
use std::path::{Path, PathBuf};

use easyprax_proto::blob::{self, BlobKey};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::error::{err, internal, invalid, not_found, Result};
use crate::util::{hex, random};

/// Largest file the UI may upload (logo, signature).
pub(crate) const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
/// Largest attachment of a client or session.
pub(crate) const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;

pub(crate) fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("blobs")
}

fn missing() -> crate::CoreError {
    not_found("Diese Datei ist nicht (mehr) vorhanden.")
}

/// What the UI gets for a stored reference: no key.
pub(crate) fn public_ref(stored: &Value) -> Value {
    if !stored.is_object() {
        return Value::Null;
    }
    let mut obj = json!({
        "id": stored.get("id").cloned().unwrap_or(Value::Null),
        "size": stored.get("size").cloned().unwrap_or(json!(0)),
        "mime": stored.get("mime").cloned().unwrap_or(json!("")),
        "name": stored.get("name").cloned().unwrap_or(json!("")),
    });
    if let Some(label) = stored.get("label").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        obj["label"] = json!(label);
    }
    obj
}

/// The reference with its key for a blob this device knows (the value to put into a record field).
pub(crate) fn stored_ref(conn: &Connection, id: &str) -> Result<Value> {
    let key: Option<String> = conn.query_row("SELECT key FROM blobs WHERE id = ?1", [id], |r| r.get(0)).optional()?;
    Ok(serde_json::from_str(&key.ok_or_else(missing)?)?)
}

fn write_file(data_dir: &Path, stored: &[u8]) -> Result<String> {
    let dir = dir(data_dir);
    crate::util::create_private_dir(&dir)?;
    let name = hex(&random::<16>()?);
    let tmp = dir.join(format!("{name}.tmp"));
    crate::util::write_private_file(&tmp, stored)?;
    fs::rename(&tmp, dir.join(&name))?;
    Ok(name)
}

/// Encrypts and stores a new blob; returns the stored reference (with key).
pub(crate) fn put(conn: &Connection, data_dir: &Path, name: &str, mime: &str, data: &[u8]) -> Result<Value> {
    let (key, stored) = blob::encrypt_blob(data).map_err(|_| err("invalid", "Die Datei ist zu groß."))?;
    let mut reference = serde_json::to_value(&key)?;
    reference["mime"] = json!(mime);
    reference["name"] = json!(name);
    let file = write_file(data_dir, &stored)?;
    conn.execute(
        "INSERT INTO blobs (id, key, file, uploaded) VALUES (?1, ?2, ?3, 0)",
        params![key.id.to_string(), serde_json::to_string(&reference)?, file],
    )?;
    Ok(reference)
}

/// A blob the UI uploads (size-limited).
pub(crate) fn put_upload(conn: &Connection, data_dir: &Path, name: &str, mime: &str, data: &[u8], max: usize) -> Result<Value> {
    if data.is_empty() {
        return invalid("Die Datei ist leer.");
    }
    if data.len() > max {
        return invalid(format!("Die Datei ist zu groß (höchstens {} MB).", max / (1024 * 1024)));
    }
    put(conn, data_dir, name, mime, data)
}

pub(crate) enum Local {
    /// Content and stored reference.
    Here(Vec<u8>, Value),
    /// Known, but the file is not on this device yet: fetch it from the server with this reference.
    Elsewhere(Value),
}

fn key_of(reference: &Value) -> Result<BlobKey> {
    serde_json::from_value(reference.clone()).map_err(|_| internal("Dateischlüssel"))
}

/// The decrypted content, if the file is on this device.
pub(crate) fn read(conn: &Connection, data_dir: &Path, id: &str) -> Result<Local> {
    let row: Option<(String, Option<String>)> =
        conn.query_row("SELECT key, file FROM blobs WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (key, file) = row.ok_or_else(missing)?;
    let reference: Value = serde_json::from_str(&key)?;
    let Some(file) = file else { return Ok(Local::Elsewhere(reference)) };
    let stored = match fs::read(dir(data_dir).join(&file)) {
        Ok(stored) => stored,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Local::Elsewhere(reference)),
        Err(e) => return Err(e.into()),
    };
    let plain = blob::decrypt_blob(&key_of(&reference)?, &stored).map_err(|_| internal("Die Datei ist beschädigt"))?;
    Ok(Local::Here(plain, reference))
}

/// Stores what the server sent for a blob after checking that it decrypts with the key from the record.
pub(crate) fn store_fetched(conn: &Connection, data_dir: &Path, reference: &Value, stored: &[u8]) -> Result<Vec<u8>> {
    let key = key_of(reference)?;
    blob::check_stored_size(stored.len()).map_err(|_| internal("Die Datei vom Server hat eine ungültige Größe"))?;
    let plain = blob::decrypt_blob(&key, stored).map_err(|_| internal("Die Datei vom Server lässt sich nicht entschlüsseln"))?;
    let file = write_file(data_dir, stored)?;
    conn.execute("UPDATE blobs SET file = ?2, uploaded = 1 WHERE id = ?1", params![key.id.to_string(), file])?;
    Ok(plain)
}

/// Blobs the server does not have yet: (id, encrypted bytes).
pub(crate) fn pending_uploads(conn: &Connection, data_dir: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut stmt = conn.prepare("SELECT id, file FROM blobs WHERE uploaded = 0 AND file IS NOT NULL ORDER BY id")?;
    let rows: Vec<(String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for (id, file) in rows {
        out.push((id, fs::read(dir(data_dir).join(file))?));
    }
    Ok(out)
}

pub(crate) fn mark_uploaded(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("UPDATE blobs SET uploaded = 1 WHERE id = ?1", [id])?;
    Ok(())
}

/// Removes a blob that no record ended up referencing (a finalisation that lost its number).
pub(crate) fn discard(conn: &Connection, data_dir: &Path, id: &str) -> Result<()> {
    let file: Option<Option<String>> = conn.query_row("SELECT file FROM blobs WHERE id = ?1", [id], |r| r.get(0)).optional()?;
    if let Some(Some(file)) = file {
        let _ = fs::remove_file(dir(data_dir).join(file));
    }
    conn.execute("DELETE FROM blobs WHERE id = ?1", [id])?;
    Ok(())
}

/// How long an uploaded file may wait for the record it belongs to (the form is still open).
const UNUSED_GRACE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Drops the key of every blob that nothing in the database refers to: attachments taken off a record long ago, or
/// files whose record was erased. Returns whether some were left because they are too new to tell.
pub(crate) fn forget_unused(conn: &Connection, data_dir: &Path) -> Result<bool> {
    let mut used = std::collections::BTreeSet::new();
    for sql in [
        "SELECT fields FROM records WHERE deleted_hlc IS NULL",
        "SELECT change FROM history",
        "SELECT change FROM outbox",
        "SELECT change FROM unapplied",
        "SELECT payload FROM sealed WHERE payload IS NOT NULL",
    ] {
        let mut stmt = conn.prepare(sql)?;
        for text in stmt.query_map([], |r| r.get::<_, String>(0))? {
            let value: Value = serde_json::from_str(&text?)?;
            let mut refs = Vec::new();
            crate::store::blob_refs(&value, &mut refs);
            used.extend(refs.into_iter().map(|(id, _)| id.to_string()));
        }
    }
    let known: Vec<(String, Option<String>)> =
        conn.prepare("SELECT id, file FROM blobs")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut waiting = false;
    for (id, file) in known.into_iter().filter(|(id, _)| !used.contains(id)) {
        let age = file.and_then(|f| fs::metadata(dir(data_dir).join(f)).ok()).and_then(|m| m.modified().ok()).map(|t| t.elapsed().unwrap_or_default());
        if age.is_some_and(|a| a < UNUSED_GRACE) {
            waiting = true;
        } else {
            conn.execute("DELETE FROM blobs WHERE id = ?1", [&id])?;
        }
    }
    Ok(waiting)
}

/// Removes files under `blobs/` that no row knows: left behind when a transaction that stored a blob was
/// rolled back or the app was closed in the middle of a finalisation.
pub(crate) fn sweep(conn: &Connection, data_dir: &Path) -> Result<()> {
    let mut stmt = conn.prepare("SELECT file FROM blobs WHERE file IS NOT NULL")?;
    let known: std::collections::BTreeSet<String> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let Ok(entries) = fs::read_dir(dir(data_dir)) else { return Ok(()) };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !known.contains(&name) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}
