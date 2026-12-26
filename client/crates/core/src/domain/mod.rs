//! The typed layer over the record store: one struct per record type of `api.ts`, validation with German
//! messages (code `invalid`), computed fields, and the rules of the Django app.

use std::collections::BTreeMap;
use std::path::Path;

use easyprax_proto::{PracticeId, RecordId};
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::error::{fail, internal, invalid, not_found, Result};
use crate::store::{Fields, Store};

pub(crate) mod appointment;
pub(crate) mod client;
pub(crate) mod invoice;
pub(crate) mod practice;
pub(crate) mod session;
pub(crate) mod settings;
pub(crate) mod supervision;
pub(crate) mod training;

pub(crate) const PRACTICE: &str = "practice";
pub(crate) const SESSION_FIELD: &str = "session_field";
pub(crate) const SESSION_KIND: &str = "session_kind";
pub(crate) const SESSION_DURATION: &str = "session_duration";
pub(crate) const MAIL_TEMPLATE: &str = "mail_template";
pub(crate) const CLIENT: &str = "client";
pub(crate) const SESSION: &str = "session";
pub(crate) const INVOICE: &str = crate::store::INVOICE;
pub(crate) const APPOINTMENT: &str = "appointment";
pub(crate) const MEET_ROOM: &str = "meet_room";
pub(crate) const MAIL_LOG: &str = "mail_log";
pub(crate) const SUPERVISION: &str = "supervision";
pub(crate) const TRAINING: &str = "training";
/// Device labels, keyed by device id (not a type of `api.ts`; read through the `devices` command).
pub(crate) const DEVICE: &str = "device";

/// What a domain function works with: the open database of an unlocked practice.
pub(crate) struct Ctx<'a> {
    pub(crate) store: Store<'a>,
    pub(crate) practice_id: PracticeId,
    pub(crate) data_dir: &'a Path,
    /// Hash of the founding registry entry (from the vault).
    pub(crate) pin: [u8; 32],
    /// This device's keys; they never leave the unlocked session.
    pub(crate) keys: &'a easyprax_proto::DeviceKeys,
}

impl Ctx<'_> {
    pub(crate) fn conn(&self) -> &Connection {
        self.store.conn
    }

    pub(crate) fn practice_key(&self) -> String {
        self.practice_id.to_string()
    }

    /// The devices of the practice as last verified (the stored chain, checked again against the pin).
    pub(crate) fn registry(&self) -> Result<easyprax_proto::RegistryState> {
        crate::state::registry_state(self.conn(), self.practice_id, &self.pin)
    }
}

pub(crate) fn new_id() -> String {
    RecordId::new().to_string()
}

/// A stored record as its struct. Missing fields take their defaults, so records written by an older version
/// (or only partly arrived) still load.
pub(crate) fn load<T: DeserializeOwned>(fields: Fields) -> Result<T> {
    serde_json::from_value(Value::Object(fields)).map_err(|e| internal(format!("gespeicherter Datensatz ({e})")))
}

pub(crate) fn to_fields<T: Serialize>(record: &T) -> Result<Fields> {
    match serde_json::to_value(record)? {
        Value::Object(map) => Ok(map),
        _ => Err(internal("record is not an object")),
    }
}

/// `base` with the UI's fields laid over it. Unknown names and `skip` (computed and core-owned fields) are
/// ignored; a value of the wrong type is `invalid`.
pub(crate) fn patched<T: Serialize + DeserializeOwned>(base: &T, patch: &Map<String, Value>, skip: &[&str]) -> Result<T> {
    let mut map = to_fields(base)?;
    for (name, value) in patch {
        if map.contains_key(name) && !skip.contains(&name.as_str()) {
            map.insert(name.clone(), value.clone());
        }
    }
    serde_json::from_value(Value::Object(map)).or_else(|e| invalid(format!("Ungültige Eingabe ({})", german_serde(&e))))
}

fn german_serde(e: &serde_json::Error) -> String {
    let text = e.to_string();
    // serde names the offending value and the expected type; keep it short and free of line/column noise.
    text.split(" at line ").next().unwrap_or(&text).to_string()
}

/// The fields of `new` that differ from what is stored: exactly what goes into the change.
pub(crate) fn diff(old: Option<&Fields>, new: &Fields) -> BTreeMap<String, Value> {
    new.iter().filter(|(name, value)| old.and_then(|o| o.get(*name)) != Some(*value)).map(|(n, v)| (n.clone(), v.clone())).collect()
}

/// Writes what changed between the stored fields and `record`.
pub(crate) fn store_diff<T: Serialize>(ctx: &Ctx, rtype: &str, id: &str, old: Option<&Fields>, record: &T) -> Result<()> {
    ctx.store.write(rtype, id, diff(old, &to_fields(record)?))
}

/// Output: the record's fields plus its id (and whatever the caller adds).
pub(crate) fn out<T: Serialize>(id: &str, record: &T) -> Result<Map<String, Value>> {
    let mut map = to_fields(record)?;
    map.insert("id".into(), json!(id));
    Ok(map)
}

/// A light check like Django's EmailField: one @, no spaces, a dot in the domain.
pub(crate) fn looks_like_email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else { return false };
    !local.is_empty()
        && !text.chars().any(char::is_whitespace)
        && !domain.contains('@')
        && domain.split('.').count() >= 2
        && domain.split('.').all(|part| !part.is_empty())
}

pub(crate) fn check_variables(texts: &[&str], known: &[&str], old_form: bool) -> Result<()> {
    for text in texts {
        let bad = crate::texts::unknown(text, known, old_form);
        if !bad.is_empty() {
            let names: Vec<String> = bad.iter().map(|b| format!("${{{b}}}")).collect();
            return invalid(format!("Unbekannte Variable: {}", names.join(", ")));
        }
    }
    Ok(())
}

/// Attached files as the UI sees them: `{id, size, mime, name}` each.
pub(crate) fn files_out(stored: &[Value]) -> Value {
    Value::Array(stored.iter().map(crate::blobs::public_ref).filter(|v| !v.is_null()).collect())
}

/// The file list the UI sends (`[{id, …}]`, from `blob_put`) as stored references: files already attached keep
/// their reference, new ones must be blobs this device stored.
pub(crate) fn files_in(ctx: &Ctx, current: &[Value], wanted: &Value) -> Result<Vec<Value>> {
    let Value::Array(items) = wanted else {
        return if wanted.is_null() { Ok(Vec::new()) } else { invalid("Ungültige Datei-Angabe.") };
    };
    if items.len() > 200 {
        return invalid("Höchstens 200 Dateien.");
    }
    let mut out: Vec<Value> = Vec::new();
    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str) else { return invalid("Ungültige Datei-Angabe.") };
        if out.iter().any(|f| f.get("id").and_then(Value::as_str) == Some(id)) {
            continue;
        }
        match current.iter().find(|f| f.get("id").and_then(Value::as_str) == Some(id)) {
            Some(known) => out.push(known.clone()),
            None => out.push(crate::blobs::stored_ref(ctx.conn(), id)?),
        }
    }
    Ok(out)
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListArgs {
    #[serde(rename = "type")]
    pub(crate) rtype: String,
    #[serde(default)]
    pub(crate) client_id: Option<String>,
    #[serde(default)]
    pub(crate) filter: Option<String>,
}

fn unknown_type<T>() -> Result<T> {
    invalid("Unbekannte Datensatzart.")
}

fn objects(items: Vec<Map<String, Value>>) -> Value {
    Value::Array(items.into_iter().map(Value::Object).collect())
}

pub(crate) fn list(ctx: &Ctx, args: &ListArgs) -> Result<Value> {
    let client = args.client_id.as_deref().filter(|c| !c.is_empty());
    let filter = args.filter.as_deref().unwrap_or("");
    Ok(match args.rtype.as_str() {
        PRACTICE => json!([practice::get(ctx)?]),
        SESSION_FIELD => objects(settings::list_fields(ctx)?),
        SESSION_KIND => objects(settings::list_kinds(ctx)?),
        SESSION_DURATION => objects(settings::list_durations(ctx)?),
        MAIL_TEMPLATE => objects(settings::list_templates(ctx)?),
        CLIENT => objects(client::list(ctx, filter)?),
        SESSION => objects(session::list(ctx, client)?),
        INVOICE => objects(invoice::list(ctx, client, filter)?),
        APPOINTMENT => objects(appointment::list(ctx, client)?),
        MEET_ROOM => objects(crate::video::list_rooms(ctx)?),
        MAIL_LOG => objects(settings::list_mail_log(ctx)?),
        SUPERVISION => objects(supervision::list(ctx)?),
        TRAINING => objects(training::list(ctx)?),
        _ => return unknown_type(),
    })
}

pub(crate) fn get(ctx: &Ctx, rtype: &str, id: Option<&str>) -> Result<Value> {
    if rtype == PRACTICE {
        return practice::get(ctx);
    }
    let missing = || not_found("Dieser Eintrag ist nicht (mehr) vorhanden.");
    let id = id.filter(|i| !i.is_empty()).ok_or_else(missing)?;
    Ok(Value::Object(match rtype {
        SESSION_FIELD => settings::list_fields(ctx)?.into_iter().find(|r| r["id"] == id).ok_or_else(missing)?,
        SESSION_KIND => settings::list_kinds(ctx)?.into_iter().find(|r| r["id"] == id).ok_or_else(missing)?,
        SESSION_DURATION => settings::list_durations(ctx)?.into_iter().find(|r| r["id"] == id).ok_or_else(missing)?,
        MAIL_TEMPLATE => settings::list_templates(ctx)?.into_iter().find(|r| r["id"] == id).ok_or_else(missing)?,
        MAIL_LOG => settings::list_mail_log(ctx)?.into_iter().find(|r| r["id"] == id).ok_or_else(missing)?,
        CLIENT => client::get(ctx, id)?,
        SESSION => session::get(ctx, id)?,
        INVOICE => invoice::get(ctx, id)?,
        APPOINTMENT => appointment::get(ctx, id)?,
        MEET_ROOM => crate::video::list_rooms(ctx)?.into_iter().find(|r| r["id"] == id).ok_or_else(missing)?,
        SUPERVISION => supervision::get(ctx, id)?,
        TRAINING => training::get(ctx, id)?,
        _ => return unknown_type(),
    }))
}

pub(crate) fn save(ctx: &Ctx, rtype: &str, id: Option<&str>, fields: &Map<String, Value>) -> Result<Value> {
    let id = id.filter(|i| !i.is_empty());
    Ok(match rtype {
        PRACTICE => practice::save(ctx, fields)?,
        SESSION_FIELD => Value::Object(settings::save_field(ctx, id, fields)?),
        SESSION_KIND => Value::Object(settings::save_kind(ctx, id, fields)?),
        SESSION_DURATION => Value::Object(settings::save_duration(ctx, id, fields)?),
        MAIL_TEMPLATE => Value::Object(settings::save_template(ctx, id, fields)?),
        CLIENT => Value::Object(client::save(ctx, id, fields)?),
        SESSION => Value::Object(session::save(ctx, id, fields)?),
        INVOICE => Value::Object(invoice::save(ctx, id, fields)?),
        APPOINTMENT => Value::Object(appointment::save(ctx, id, fields)?),
        SUPERVISION => Value::Object(supervision::save(ctx, id, fields)?),
        TRAINING => Value::Object(training::save(ctx, id, fields)?),
        MAIL_LOG | MEET_ROOM => return fail("read_only", "Das lässt sich so nicht ändern."),
        _ => return unknown_type(),
    })
}

pub(crate) fn remove(ctx: &Ctx, rtype: &str, id: &str) -> Result<Value> {
    match rtype {
        SESSION_FIELD => settings::remove_field(ctx, id)?,
        SESSION_KIND => settings::remove_kind(ctx, id)?,
        SESSION_DURATION => settings::remove_duration(ctx, id)?,
        MAIL_TEMPLATE => settings::remove_template(ctx, id)?,
        CLIENT => client::remove(ctx, id)?,
        SESSION => session::remove(ctx, id)?,
        INVOICE => invoice::remove(ctx, id)?,
        APPOINTMENT => appointment::remove(ctx, id)?,
        MEET_ROOM => ctx.store.delete(MEET_ROOM, id)?,
        SUPERVISION => supervision::remove(ctx, id)?,
        TRAINING => training::remove(ctx, id)?,
        PRACTICE | MAIL_LOG => return fail("read_only", "Das lässt sich nicht löschen."),
        _ => return unknown_type(),
    }
    Ok(json!({}))
}
