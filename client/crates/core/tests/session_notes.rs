//! Session numbers, required and public session fields, the client comment and the notes PDF
//! (Stefan 2026-12-08). All names and data are made up.

mod common;

use common::{assert_shape, Device};
use serde_json::{json, Value};

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

#[test]
fn sessions_are_numbered_per_client_and_required_fields_are_checked() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let fields = d.list("session_field");
    for f in &fields {
        assert_shape("SessionField", f);
        assert_eq!((f["public"].as_bool(), f["required"].as_bool()), (Some(false), Some(false)), "older/new fields start off");
    }
    let topic = id(&fields[0]);
    let course = id(&fields[1]);
    d.save("session_field", Some(&course), json!({"required": true, "public": true}));

    let nina = d.client("Nina", "Muster", json!({}));
    let paul = d.client("Paul", "Beispiel", json!({}));
    let late = d.save("session", None, json!({"client_id": nina, "date": "2026-11-20", "minutes": 50}));
    let other = d.save("session", None, json!({"client_id": paul, "date": "2026-11-01", "minutes": 50}));
    let early = d.save("session", None, json!({"client_id": nina, "date": "2026-11-05", "minutes": 50,
        "entries": {course.clone(): {"text": "Erstes Gespräch"}, topic.clone(): {"text": "Thema"}}}));
    assert_shape("Session", &early);
    // A session entered later but dated earlier takes number 1; the other client counts on its own.
    assert_eq!(early["nr"], 1);
    assert_eq!(d.call("get", json!({"type": "session", "id": id(&late)}))["nr"], 2);
    assert_eq!(other["nr"], 1);
    // The running number over all sessions ("Lfd. Nr."): oldest = 1, whatever the client.
    let total = |v: &Value| d.call("get", json!({"type": "session", "id": id(v)}))["total_nr"].clone();
    assert_eq!((total(&other), total(&early), total(&late)), (json!(1), json!(2), json!(3)));

    assert_eq!(early["missing_fields"], json!([]));
    assert_eq!(d.call("get", json!({"type": "session", "id": id(&late)}))["missing_fields"], json!([course]));
    // Whitespace counts as empty; filling it in completes the session.
    let filled = d.save("session", Some(&id(&late)), json!({"entries": {course.clone(): {"text": "  "}}}));
    assert_eq!(filled["missing_fields"], json!([course]));
    let filled = d.save("session", Some(&id(&late)), json!({"entries": {course.clone(): {"text": "Verlauf"}}}));
    assert_eq!(filled["missing_fields"], json!([]));
    // nr and missing_fields are computed: sent back by the UI they change nothing.
    let same = d.save("session", Some(&id(&late)), json!({"nr": 9, "total_nr": 9, "missing_fields": ["x"]}));
    assert_eq!(same["nr"], 2);
    assert_eq!(same["total_nr"], 3);
}

#[test]
fn client_comment_is_kept_and_checked() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let c = d.save("client", None, json!({"first_name": "Nina", "last_name": "Muster", "comment": "  Termine vormittags  "}));
    assert_shape("Client", &c);
    assert_eq!(c["comment"], "Termine vormittags");
    let long = "x".repeat(2001);
    assert_eq!(d.code("save", json!({"type": "client", "id": id(&c), "fields": {"comment": long}})), "invalid");
}

#[test]
fn notes_pdf_has_all_or_only_public_fields() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let fields = d.list("session_field");
    let open = id(&fields[0]);
    let secret = id(&fields[1]);
    d.save("session_field", Some(&open), json!({"public": true}));
    let nina = d.client("Nina", "Muster", json!({}));
    d.save("session", None, json!({"client_id": nina, "date": "2026-11-05", "minutes": 50,
        "entries": {open.clone(): {"text": "OEFFENTLICHTEXT"}, secret.clone(): {"text": "VERTRAULICHTEXT"}}}));

    let all = d.call("client_notes_pdf", json!({"client_id": nina, "public_only": false}));
    let public = d.call("client_notes_pdf", json!({"client_id": nina, "public_only": true}));
    assert!(all["filename"].as_str().unwrap().starts_with("Sitzungsprotokolle-"));
    let text = |v: &Value| {
        let bytes = easyprax_core_test_b64(v["pdf"].as_str().unwrap());
        let doc = lopdf::Document::load_mem(&bytes).unwrap();
        let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
        doc.extract_text(&pages).unwrap()
    };
    let (all, public) = (text(&all), text(&public));
    assert!(all.contains("OEFFENTLICHTEXT") && all.contains("VERTRAULICHTEXT"), "{all}");
    assert!(public.contains("OEFFENTLICHTEXT") && !public.contains("VERTRAULICHTEXT"), "{public}");
    assert_eq!(d.code("client_notes_pdf", json!({"client_id": "nope", "public_only": false})), "not_found");
    // Saving needs a real path chosen by the shell's dialog.
    assert_eq!(d.code("client_notes_export", json!({"client_id": nina, "public_only": false, "path": ""})), "invalid");
}

fn easyprax_core_test_b64(text: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(text).unwrap()
}
