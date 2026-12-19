//! "Zeilen" of a session field: a field made without rows can get them later (the patch used to be dropped
//! silently because the record had no `rows` key), and values outside 3 to 60 are refused.

mod common;

use common::Device;
use serde_json::json;

#[test]
fn rows_of_a_field_can_be_set_changed_and_reset() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let id = d.save("session_field", None, json!({"label": "Notiz"}))["id"].as_str().unwrap().to_string();
    let rows = |d: &Device| d.list("session_field").into_iter().find(|f| f["id"] == id.as_str()).unwrap()["rows"].clone();
    assert!(rows(&d).is_null());

    d.save("session_field", Some(&id), json!({"rows": 20}));
    assert_eq!(rows(&d), json!(20));
    d.save("session_field", Some(&id), json!({"rows": 8}));
    assert_eq!(rows(&d), json!(8));

    assert_eq!(d.code("save", json!({"type": "session_field", "id": id, "fields": {"rows": 2}})), "invalid");
    d.save("session_field", Some(&id), json!({"rows": null}));
    assert_eq!(rows(&d), json!(12));
}
