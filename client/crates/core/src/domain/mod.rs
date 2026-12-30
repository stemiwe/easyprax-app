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
pub(crate) mod finance;
pub(crate) mod invoice;
pub(crate) mod practice;
pub(crate) mod reminder;
pub(crate) mod reports;
pub(crate) mod roadmap;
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
pub(crate) const REMINDER: &str = "reminder";
pub(crate) const APPOINTMENT: &str = "appointment";
pub(crate) const MEET_ROOM: &str = "meet_room";
pub(crate) const MAIL_LOG: &str = "mail_log";
pub(crate) const SUPERVISION: &str = "supervision";
pub(crate) const TRAINING: &str = "training";
pub(crate) const BOOKING_CATEGORY: &str = "booking_category";
pub(crate) const BOOKING: &str = "booking";
pub(crate) const RECURRING_BOOKING: &str = "recurring_booking";
pub(crate) const MILEAGE_RATE: &str = "mileage_rate";
pub(crate) const TRIP: &str = "trip";
pub(crate) const REPORT_TEMPLATE: &str = "report_template";
pub(crate) const REPORT: &str = crate::store::REPORT;
pub(crate) const STATUS_CATEGORY: &str = "status_category";
pub(crate) const STATUS_FINDING: &str = "status_finding";
pub(crate) const TEST_CATALOG_ENTRY: &str = "test_catalog_entry";
pub(crate) const TEST_RESULT: &str = "test_result";
pub(crate) const INSURANCE_APPLICATION: &str = "insurance_application";
pub(crate) const APPROVED_QUOTA: &str = "approved_quota";
pub(crate) const INSURER_FORM: &str = "insurer_form";
pub(crate) const WAITLIST_ENTRY: &str = "waitlist_entry";
pub(crate) const CLIENT_GROUP: &str = "client_group";
pub(crate) const CLIENT_FIELD: &str = "client_field";
pub(crate) const CLIENT_EVENT: &str = "client_event";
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

/// A light check like Django's EmailField: one @, no spaces or unsafe metacharacters, a dot in the domain.
pub(crate) fn looks_like_email(text: &str) -> bool {
    if text.starts_with('-') {
        return false;
    }
    if text.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, ':' | '?' | '&' | '%' | ';' | ',' | '\'' | '"' | '<' | '>' | '(' | ')' | '\\' | '/')
    }) {
        return false;
    }
    let Some((local, domain)) = text.split_once('@') else { return false };
    !local.is_empty()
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

/// The file list the UI sends (`[{id, label?, …}]`, from `blob_put`) as stored references: files already attached keep
/// their reference, new ones must be blobs this device stored. Optional per-file labels are validated and stored.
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
        let mut entry = match current.iter().find(|f| f.get("id").and_then(Value::as_str) == Some(id)) {
            Some(known) => known.clone(),
            None => crate::blobs::stored_ref(ctx.conn(), id)?,
        };
        if let Some(obj) = entry.as_object_mut() {
            if let Some(raw_label) = item.get("label") {
                let label = match raw_label {
                    Value::Null => "",
                    Value::String(s) => s.trim(),
                    _ => return invalid("Datei-Label: bitte nur Text angeben."),
                };
                if label.chars().count() > 120 {
                    return invalid("Datei-Label: höchstens 120 Zeichen.");
                }
                if label.is_empty() {
                    obj.remove("label");
                } else {
                    obj.insert("label".into(), json!(label));
                }
            }
        }
        out.push(entry);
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
        REMINDER => objects(reminder::list(ctx, client)?),
        APPOINTMENT => objects(appointment::list(ctx, client)?),
        MEET_ROOM => objects(crate::video::list_rooms(ctx)?),
        MAIL_LOG => objects(settings::list_mail_log(ctx)?),
        SUPERVISION => objects(supervision::list(ctx)?),
        TRAINING => objects(training::list(ctx)?),
        BOOKING_CATEGORY => objects(finance::list_categories(ctx)?),
        BOOKING => objects(finance::list_bookings(ctx)?),
        RECURRING_BOOKING => objects(finance::list_recurring(ctx)?),
        MILEAGE_RATE => objects(finance::list_mileage_rates(ctx)?),
        TRIP => objects(finance::list_trips(ctx)?),
        REPORT_TEMPLATE => objects(reports::list_templates(ctx)?),
        REPORT => objects(reports::list_reports(ctx, client)?),
        STATUS_CATEGORY => objects(reports::list_status_categories(ctx)?),
        STATUS_FINDING => objects(reports::list_status_findings(ctx, client)?),
        TEST_CATALOG_ENTRY => objects(reports::list_test_catalogue(ctx)?),
        TEST_RESULT => objects(reports::list_test_results(ctx, client)?),
        INSURANCE_APPLICATION => objects(reports::list_applications(ctx, client)?),
        APPROVED_QUOTA => objects(reports::list_quotas(ctx, client)?),
        INSURER_FORM => objects(reports::list_insurer_forms(ctx)?),
        WAITLIST_ENTRY => objects(roadmap::list_waitlist(ctx)?),
        CLIENT_GROUP => objects(roadmap::list_groups(ctx)?),
        CLIENT_FIELD => objects(roadmap::list_client_fields(ctx)?),
        CLIENT_EVENT => objects(roadmap::list_events(ctx, client)?),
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
        REMINDER => reminder::get(ctx, id)?,
        APPOINTMENT => appointment::get(ctx, id)?,
        MEET_ROOM => crate::video::list_rooms(ctx)?.into_iter().find(|r| r["id"] == id).ok_or_else(missing)?,
        SUPERVISION => supervision::get(ctx, id)?,
        TRAINING => training::get(ctx, id)?,
        BOOKING_CATEGORY => finance::get_category(ctx, id)?,
        BOOKING => finance::get_booking(ctx, id)?,
        RECURRING_BOOKING => finance::get_recurring(ctx, id)?,
        MILEAGE_RATE => finance::get_mileage_rate(ctx, id)?,
        TRIP => finance::get_trip(ctx, id)?,
        REPORT_TEMPLATE => reports::get_template(ctx, id)?,
        REPORT => reports::get_report(ctx, id)?,
        STATUS_CATEGORY => reports::get_status_category(ctx, id)?,
        STATUS_FINDING => reports::get_status_finding(ctx, id)?,
        TEST_CATALOG_ENTRY => reports::get_test_catalog_entry(ctx, id)?,
        TEST_RESULT => reports::get_test_result(ctx, id)?,
        INSURANCE_APPLICATION => reports::get_application(ctx, id)?,
        APPROVED_QUOTA => reports::get_quota(ctx, id)?,
        INSURER_FORM => reports::get_insurer_form(ctx, id)?,
        WAITLIST_ENTRY => roadmap::get_waitlist_entry(ctx, id)?,
        CLIENT_GROUP => roadmap::get_group(ctx, id)?,
        CLIENT_FIELD => roadmap::get_client_field(ctx, id)?,
        CLIENT_EVENT => roadmap::get_event(ctx, id)?,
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
        BOOKING_CATEGORY => Value::Object(finance::save_category(ctx, id, fields)?),
        BOOKING => Value::Object(finance::save_booking(ctx, id, fields)?),
        RECURRING_BOOKING => Value::Object(finance::save_recurring(ctx, id, fields)?),
        MILEAGE_RATE => Value::Object(finance::save_mileage_rate(ctx, id, fields)?),
        TRIP => Value::Object(finance::save_trip(ctx, id, fields)?),
        REPORT_TEMPLATE => Value::Object(reports::save_template(ctx, id, fields)?),
        REPORT => Value::Object(reports::save_report(ctx, id, fields)?),
        STATUS_CATEGORY => Value::Object(reports::save_status_category(ctx, id, fields)?),
        STATUS_FINDING => Value::Object(reports::save_status_finding(ctx, id, fields)?),
        TEST_CATALOG_ENTRY => Value::Object(reports::save_test_catalog_entry(ctx, id, fields)?),
        TEST_RESULT => Value::Object(reports::save_test_result(ctx, id, fields)?),
        INSURANCE_APPLICATION => Value::Object(reports::save_application(ctx, id, fields)?),
        APPROVED_QUOTA => Value::Object(reports::save_quota(ctx, id, fields)?),
        INSURER_FORM => Value::Object(reports::save_insurer_form(ctx, id, fields)?),
        WAITLIST_ENTRY => Value::Object(roadmap::save_waitlist_entry(ctx, id, fields)?),
        CLIENT_GROUP => Value::Object(roadmap::save_group(ctx, id, fields)?),
        CLIENT_FIELD => Value::Object(roadmap::save_client_field(ctx, id, fields)?),
        CLIENT_EVENT => Value::Object(roadmap::save_event(ctx, id, fields)?),
        MAIL_LOG | MEET_ROOM | REMINDER => return fail("read_only", "Das lässt sich so nicht ändern."),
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
        REMINDER => reminder::remove(ctx, id)?,
        APPOINTMENT => appointment::remove(ctx, id)?,
        MEET_ROOM => ctx.store.delete(MEET_ROOM, id)?,
        SUPERVISION => supervision::remove(ctx, id)?,
        TRAINING => training::remove(ctx, id)?,
        BOOKING_CATEGORY => finance::remove_category(ctx, id)?,
        BOOKING => finance::remove_booking(ctx, id)?,
        RECURRING_BOOKING => finance::remove_recurring(ctx, id)?,
        MILEAGE_RATE => finance::remove_mileage_rate(ctx, id)?,
        TRIP => finance::remove_trip(ctx, id)?,
        REPORT_TEMPLATE => reports::remove_template(ctx, id)?,
        REPORT => reports::remove_report(ctx, id)?,
        STATUS_CATEGORY => reports::remove_status_category(ctx, id)?,
        STATUS_FINDING => reports::remove_status_finding(ctx, id)?,
        TEST_CATALOG_ENTRY => reports::remove_test_catalog_entry(ctx, id)?,
        TEST_RESULT => reports::remove_test_result(ctx, id)?,
        INSURANCE_APPLICATION => reports::remove_application(ctx, id)?,
        APPROVED_QUOTA => reports::remove_quota(ctx, id)?,
        INSURER_FORM => reports::remove_insurer_form(ctx, id)?,
        WAITLIST_ENTRY => roadmap::remove_waitlist_entry(ctx, id)?,
        CLIENT_GROUP => roadmap::remove_group(ctx, id)?,
        CLIENT_FIELD => roadmap::remove_client_field(ctx, id)?,
        CLIENT_EVENT => roadmap::remove_event(ctx, id)?,
        PRACTICE | MAIL_LOG => return fail("read_only", "Das lässt sich nicht löschen."),
        _ => return unknown_type(),
    }
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::looks_like_email;

    #[test]
    fn looks_like_email_rejects_unsafe_chars() {
        for good in ["nina@example.at", "a.b+tag@sub.example.co.at", "user-1_2@praxis-wien.at"] {
            assert!(looks_like_email(good), "expected valid: {good}");
        }
        for bad in [
            "-opt@example.at",
            "a:b@example.at",
            "a?subject=x@example.at",
            "a&b@example.at",
            "a%20b@example.at",
            "a;b@example.at",
            "a,b@example.at",
            "a'b@example.at",
            "a\"b@example.at",
            "<a>@example.at",
            "a(b)@example.at",
            "a\\b@example.at",
            "a/b@example.at",
            "a b@example.at",
            "a\nb@example.at",
            "a@b",
            "@example.at",
            "a@b@c.at",
        ] {
            assert!(!looks_like_email(bad), "expected invalid: {bad}");
        }
    }
}
