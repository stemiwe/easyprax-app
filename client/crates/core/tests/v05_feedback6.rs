//! Integration tests for feedback6 backend & PDF changes:
//! 1. SessionField select2 (`field_type`, `options` trimming/dedup/validation)
//! 2. SessionKind default `fee` overriding `invoice_defaults` amount
//! 3. Non-sitting sessions do not increment `nr` / `total_nr` and expose `kind_key`
//! 4. Configurable `Practice.backup_warn_days` in `backup_status`
//! 5. Invoice PDF suppresses built-in `kind_note` when custom `extra_text` is present

mod common;

use common::Device;
use serde_json::{json, Value};

fn unb64(text: &str) -> Vec<u8> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| *c != b'=') {
        acc = (acc << 6) | T.iter().position(|t| *t == c).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn pdf_text(pdf: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(pdf).expect("readable PDF");
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn kind_id(d: &Device, key: &str) -> String {
    d.list("session_kind").into_iter().find(|k| k["key"] == key).unwrap()["id"].as_str().unwrap().to_string()
}

#[test]
fn session_field_select_type_and_options_validation() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");

    // Seeded fields default to field_type = "text" and options = [].
    let seeded = d.list("session_field");
    for f in &seeded {
        assert_eq!(f["field_type"], "text");
        assert_eq!(f["options"], json!([]));
    }

    // Create a select field with whitespace, empty entries and duplicates.
    let created = d.save(
        "session_field",
        None,
        json!({
            "label": "Methode",
            "field_type": "select",
            "options": ["  Systemisch ", "", "   ", "VT", "Systemisch", "EMDR", "VT"]
        }),
    );
    let fid = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["field_type"], "select");
    assert_eq!(created["options"], json!(["Systemisch", "VT", "EMDR"]));

    // Empty field_type normalizes to "text" and clears options.
    let as_text = d.save("session_field", Some(&fid), json!({"field_type": ""}));
    assert_eq!(as_text["field_type"], "text");
    assert_eq!(as_text["options"], json!([]));

    // Invalid field_type is rejected.
    assert_eq!(d.code("save", json!({"type": "session_field", "id": fid, "fields": {"field_type": "radio"}})), "invalid");

    // Option > 100 chars is rejected.
    let too_long = "x".repeat(101);
    assert_eq!(
        d.code(
            "save",
            json!({"type": "session_field", "id": fid, "fields": {"field_type": "select", "options": [too_long]}})
        ),
        "invalid"
    );

    // More than 200 unique options is rejected; exactly 200 succeeds.
    let ok_200: Vec<String> = (1..=200).map(|i| format!("Option {i}")).collect();
    let saved_200 = d.save("session_field", Some(&fid), json!({"field_type": "select", "options": ok_200}));
    assert_eq!(saved_200["options"].as_array().unwrap().len(), 200);

    let too_many: Vec<String> = (1..=201).map(|i| format!("Option {i}")).collect();
    assert_eq!(
        d.code(
            "save",
            json!({"type": "session_field", "id": fid, "fields": {"field_type": "select", "options": too_many}})
        ),
        "invalid"
    );
}

#[test]
fn session_kind_fee_overrides_invoice_defaults() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00", "minutes_per_unit": 50}));
    let client = d.client("Nina", "Muster", json!({"fee": "110.00"}));
    let first_kind = kind_id(&d, "E");
    let therapy_kind = kind_id(&d, "P");

    // Default fee is null.
    let kind_rec = d.call("get", json!({"type": "session_kind", "id": first_kind}));
    assert_eq!(kind_rec["fee"], Value::Null);

    // Negative / invalid fee is rejected.
    assert_eq!(d.code("save", json!({"type": "session_kind", "id": first_kind, "fields": {"fee": "-10"}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "session_kind", "id": first_kind, "fields": {"fee": "abc"}})), "invalid");

    // Set kind fee on Erstgespräch (overrides client's 110.00 and practice's 90.00).
    let updated = d.save("session_kind", Some(&first_kind), json!({"fee": "65,50"}));
    assert_eq!(updated["fee"], "65.50");

    let s_first = d.save("session", None, json!({"client_id": client, "date": "2026-11-10", "minutes": 50, "kind_id": first_kind}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let s_therapy = d.save("session", None, json!({"client_id": client, "date": "2026-11-17", "minutes": 100, "kind_id": therapy_kind}))["id"]
        .as_str()
        .unwrap()
        .to_string();

    let defs_first = d.call("invoice_defaults", json!({"client_id": client, "session_id": s_first}));
    assert_eq!(defs_first["amount"], "65.50");
    let draft_first = d.save("invoice", None, json!({"client_id": client, "session_id": s_first}));
    assert_eq!(draft_first["amount"], "65.50");

    // Therapy kind without own fee falls back to client fee × units (110 × 2 = 220).
    let defs_therapy = d.call("invoice_defaults", json!({"client_id": client, "session_id": s_therapy}));
    assert_eq!(defs_therapy["amount"], "220.00");

    // Clearing fee via empty string falls back to client fee (110.00 for FirstTalk).
    let cleared = d.save("session_kind", Some(&first_kind), json!({"fee": ""}));
    assert_eq!(cleared["fee"], Value::Null);
    let defs_fallback = d.call("invoice_defaults", json!({"client_id": client, "session_id": s_first}));
    assert_eq!(defs_fallback["amount"], "110.00");

    // Setting fee via null also stays null.
    let cleared_null = d.save("session_kind", Some(&first_kind), json!({"fee": null}));
    assert_eq!(cleared_null["fee"], Value::Null);
}

#[test]
fn non_sitting_sessions_do_not_increment_nr_and_expose_kind_key() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let therapy = kind_id(&d, "P"); // counts_session = true, key = "P"
    let cancel = kind_id(&d, "A"); // counts_session = false, key = "A"
    let first = kind_id(&d, "E"); // counts_session = true, key = "E"

    let nina = d.client("Nina", "Muster", json!({}));
    let paul = d.client("Paul", "Beispiel", json!({}));

    // Day 1: Nina Erstgespräch (sitting -> nr=1, total_nr=1, kind_key="E")
    let s1 = d.save("session", None, json!({"client_id": nina, "date": "2026-11-01", "kind_id": first}))["id"].as_str().unwrap().to_string();
    // Day 2: Nina Ausfall (non-sitting via kind -> nr=null, total_nr=null, kind_key="A")
    let s2 = d.save("session", None, json!({"client_id": nina, "date": "2026-11-02", "kind_id": cancel}))["id"].as_str().unwrap().to_string();
    // Day 3: Paul Psychotherapie (sitting -> nr=1, total_nr=2, kind_key="P")
    let s3 = d.save("session", None, json!({"client_id": paul, "date": "2026-11-03", "kind_id": therapy}))["id"].as_str().unwrap().to_string();
    // Day 4: Nina Psychotherapie with per-session counts_session=false -> nr=null, total_nr=null, kind_key="P"
    let s4 = d.save("session", None, json!({"client_id": nina, "date": "2026-11-04", "kind_id": therapy, "counts_session": false}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Day 5: Nina Psychotherapie (sitting -> nr=2, total_nr=3, kind_key="P")
    let s5 = d.save("session", None, json!({"client_id": nina, "date": "2026-11-05", "kind_id": therapy}))["id"].as_str().unwrap().to_string();
    // Day 6: Nina without kind (counts_session=true -> nr=3, total_nr=4, kind_key=null)
    let s6 = d.save("session", None, json!({"client_id": nina, "date": "2026-11-06"}))["id"].as_str().unwrap().to_string();

    let get = |id: &str| d.call("get", json!({"type": "session", "id": id}));

    let r1 = get(&s1);
    assert_eq!((r1["nr"].clone(), r1["total_nr"].clone(), r1["kind_key"].clone()), (json!(1), json!(1), json!("E")));
    let r2 = get(&s2);
    assert_eq!((r2["nr"].clone(), r2["total_nr"].clone(), r2["kind_key"].clone()), (Value::Null, Value::Null, json!("A")));
    let r3 = get(&s3);
    assert_eq!((r3["nr"].clone(), r3["total_nr"].clone(), r3["kind_key"].clone()), (json!(1), json!(2), json!("P")));
    let r4 = get(&s4);
    assert_eq!((r4["nr"].clone(), r4["total_nr"].clone(), r4["kind_key"].clone()), (Value::Null, Value::Null, json!("P")));
    let r5 = get(&s5);
    assert_eq!((r5["nr"].clone(), r5["total_nr"].clone(), r5["kind_key"].clone()), (json!(2), json!(3), json!("P")));
    let r6 = get(&s6);
    assert_eq!((r6["nr"].clone(), r6["total_nr"].clone(), r6["kind_key"].clone()), (json!(3), json!(4), Value::Null));

    // Flipping s2 to counts_session=true inserts it into the numbering.
    d.save("session", Some(&s2), json!({"counts_session": true}));
    assert_eq!((get(&s2)["nr"].clone(), get(&s2)["total_nr"].clone()), (json!(2), json!(2)));
    assert_eq!((get(&s5)["nr"].clone(), get(&s5)["total_nr"].clone()), (json!(3), json!(4)));
}

#[test]
fn backup_warn_days_is_configurable() {
    let d = Device::new();
    d.setup("Praxis Backup", "Laptop");

    // Default is 7 days; with no backup yet, due = true.
    let p = d.call("get", json!({"type": "practice"}));
    assert_eq!(p["backup_warn_days"], 7);
    let st = d.call("backup_status", json!({}));
    assert_eq!((st["due"].clone(), st["warn_days"].clone()), (json!(true), json!(7)));

    // 0 disables reminders even without any backup.
    d.save("practice", None, json!({"backup_warn_days": 0}));
    let st = d.call("backup_status", json!({}));
    assert_eq!((st["due"].clone(), st["warn_days"].clone()), (json!(false), json!(0)));

    // Custom 30 days: still due when no backup exists yet.
    d.save("practice", None, json!({"backup_warn_days": 30}));
    let st = d.call("backup_status", json!({}));
    assert_eq!((st["due"].clone(), st["warn_days"].clone()), (json!(true), json!(30)));

    // After creating a backup, due becomes false for 30 days.
    let dir = tempfile::tempdir().unwrap();
    let bk_path = dir.path().join("praxis.easyprax");
    d.call("backup_create", json!({"path": bk_path.to_string_lossy()}));
    let st = d.call("backup_status", json!({}));
    assert_eq!((st["due"].clone(), st["warn_days"].clone()), (json!(false), json!(30)));

    // Validation: > 365 rejected.
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"backup_warn_days": 366}})), "invalid");
}

#[test]
fn invoice_pdf_suppresses_built_in_kind_note_when_extra_text_present() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00"}));
    let client = d.client("Nina", "Muster", json!({}));

    let render = |id: &str| pdf_text(&unb64(d.call("invoice_pdf", json!({"id": id}))["pdf"].as_str().unwrap()));

    // FirstTalk with custom extra_text -> ONLY extra_text, NOT built-in kind_note.
    let inv_e_custom = d.save("invoice", None, json!({"client_id": client, "kind": "E", "extra_text": "Individueller Erstgespräch-Hinweis."}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let text = render(&inv_e_custom);
    assert!(text.contains("Individueller Erstgespräch-Hinweis."), "{text}");
    assert!(!text.contains("keine psychotherapeutische Behandlung"), "built-in FirstTalk note must not appear: {text}");

    // FirstTalk with empty extra_text -> built-in kind_note appears.
    let inv_e_empty = d.save("invoice", None, json!({"client_id": client, "kind": "E", "extra_text": ""}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let text = render(&inv_e_empty);
    assert!(text.contains("keine psychotherapeutische Behandlung"), "built-in FirstTalk note missing: {text}");

    // Cancellation with custom extra_text -> ONLY extra_text, NOT built-in kind_note.
    let inv_a_custom = d.save("invoice", None, json!({"client_id": client, "kind": "A", "extra_text": "Individueller Ausfall-Hinweis."}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let text = render(&inv_a_custom);
    assert!(text.contains("Individueller Ausfall-Hinweis."), "{text}");
    assert!(!text.contains("stellt keine psychotherapeutische Leistung dar"), "built-in Cancellation note must not appear: {text}");

    // Cancellation with empty extra_text -> built-in kind_note appears.
    let inv_a_empty = d.save("invoice", None, json!({"client_id": client, "kind": "A", "extra_text": ""}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let text = render(&inv_a_empty);
    assert!(text.contains("stellt keine psychotherapeutische Leistung dar"), "built-in Cancellation note missing: {text}");
}
