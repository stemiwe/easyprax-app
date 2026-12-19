//! Trainings (optional module "Ausbildungen", Stefan 2026-12-17): title, date, remarks, ECTS and attached files
//! (certificates). The dashboard counts them against the number the practice has to reach by a date.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{files_in, files_out, load, new_id, out, patched, store_diff, Ctx, TRAINING};
use crate::error::{invalid, not_found, Result};
use crate::util::{is_date, now_iso, today, Units};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Training {
    pub(crate) title: String,
    pub(crate) date: String,
    pub(crate) remarks: String,
    /// ECTS credits with up to two decimals; none = not given.
    pub(crate) ects: Option<Units>,
    /// Attached files (stored blob references with key); the UI sees `{id, size, mime, name}`.
    pub(crate) files: Vec<Value>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

fn load_one(ctx: &Ctx, id: &str) -> Result<Training> {
    load(ctx.store.get(TRAINING, id)?.ok_or_else(|| not_found("Diese Ausbildung gibt es nicht (mehr)."))?)
}

fn view(id: &str, t: &Training) -> Result<Map<String, Value>> {
    let mut map = out(id, t)?;
    map.insert("files".into(), files_out(&t.files));
    Ok(map)
}

pub(crate) fn get(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    view(id, &load_one(ctx, id)?)
}

/// Newest first.
pub(crate) fn list(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(TRAINING)? {
        all.push((id, load::<Training>(f)?));
    }
    all.sort_by(|a, b| (&b.1.date, &b.0).cmp(&(&a.1.date, &a.0)));
    all.iter().map(|(id, t)| view(id, t)).collect()
}

pub(crate) fn save(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(TRAINING, id)?.ok_or_else(|| not_found("Diese Ausbildung gibt es nicht (mehr)."))?),
        None => None,
    };
    let now = now_iso();
    let base: Training = match &stored {
        Some(f) => load(f.clone())?,
        None => Training { date: today(), created_at: now.clone(), ..Training::default() },
    };
    let mut t: Training = patched(&base, patch, &["created_at", "updated_at", "files"])?;
    if let Some(wanted) = patch.get("files") {
        t.files = files_in(ctx, &base.files, wanted)?;
    }
    t.title = t.title.trim().to_string();
    if t.title.is_empty() {
        return invalid("Titel: bitte eine Bezeichnung eingeben.");
    }
    if t.title.chars().count() > 300 {
        return invalid("Titel: höchstens 300 Zeichen.");
    }
    if !is_date(&t.date) {
        return invalid("Datum: bitte ein Datum eingeben.");
    }
    t.remarks = t.remarks.replace("\r\n", "\n").trim_end().to_string();
    if t.remarks.chars().count() > 5000 {
        return invalid("Bemerkungen: höchstens 5000 Zeichen.");
    }
    if t.ects.is_some_and(|e| !e.within(1, 100_000)) {
        return invalid("ECTS: bitte eine Zahl von 0,01 bis 1000 eingeben (oder leer lassen).");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    if stored.is_none() || !super::diff(stored.as_ref(), &super::to_fields(&t)?).is_empty() {
        t.updated_at = now;
    }
    store_diff(ctx, TRAINING, &id, stored.as_ref(), &t)?;
    view(&id, &t)
}

pub(crate) fn remove(ctx: &Ctx, id: &str) -> Result<()> {
    load_one(ctx, id)?;
    ctx.store.delete(TRAINING, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use easyprax_proto::{Change, DeviceId, Hlc, Op, RecordId, SCHEMA_VERSION};
    use serde_json::json;

    /// An older app meets records of a type it does not know, or fields it does not know: nothing breaks, the
    /// records are kept and travel on, and its own types read as before.
    #[test]
    fn unknown_record_types_and_fields_do_no_harm() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(dir.path(), &[9; 32]).unwrap();
        let device = DeviceId::new();
        let store = Store::new(&conn, device);
        let up = |rtype: &str, id: RecordId, wall: u64, fields: Value| Change {
            record_type: rtype.into(),
            record_id: id,
            op: Op::Upsert,
            fields: fields.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            hlc: Hlc { wall_ms: wall, counter: 0, device_id: device },
            schema: SCHEMA_VERSION,
        };
        let future = RecordId::new();
        store.apply(&up("hobby_from_the_future", future, 10, json!({"x": 1}))).unwrap();
        assert!(store.get("hobby_from_the_future", &future.to_string()).unwrap().is_some());
        // A record of ours with a field a later version added, and one with only some fields.
        let id = RecordId::new();
        store.apply(&up(TRAINING, id, 20, json!({"title": "Kurs", "added_later": [1, 2]}))).unwrap();
        let t: Training = load(store.get(TRAINING, &id.to_string()).unwrap().unwrap()).unwrap();
        assert_eq!((t.title.as_str(), t.date.as_str(), t.ects, t.files.len()), ("Kurs", "", None, 0));
    }
}
