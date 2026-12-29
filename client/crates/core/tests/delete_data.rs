//! "Daten löschen" through `dispatch`: everything goes except final invoices (and their clients), the deletions
//! reach the other device as tombstones, and the settings flag gives back a fresh practice's settings.
//! All names and data are made up.

mod common;

use common::{assert_shape, Device};
use easyprax_sync::spawn_test_server;
use serde_json::json;

const CONFIRM: &str = "ALLES LÖSCHEN";

#[test]
fn deletes_everything_but_final_invoices_and_syncs_the_deletions() {
    let server = spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Muster", "Laptop");
    a.save("practice", None, json!({"default_fee": "90.00", "iban": "AT00 0000 0000 0000 0000", "therapy_method": "Systemisch"}));
    a.call("sync_configure", json!({"server_url": server.url}));

    let nina = a.client("Nina", "Muster", json!({}));
    let paul = a.client("Paul", "Beispiel", json!({}));
    let file = a.call("blob_put", json!({"name": "notiz.txt", "mime": "text/plain", "data": "aGFsbG8=", "purpose": "file"}));
    a.save("client", Some(&paul), json!({"files": [file.clone()]}));
    a.save("session", None, json!({"client_id": nina, "date": "2026-11-20", "minutes": 50}));
    a.save("session", None, json!({"client_id": paul, "date": "2026-11-21", "minutes": 50}));
    a.save("appointment", None, json!({"client_id": paul, "date": "2026-11-25", "start_time": "10:00", "minutes": 50}));
    a.call("video_room_create", json!({"title": "Gast", "days": 7}));
    let fin = a.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    a.call("invoice_finalize", json!({"id": fin}));
    a.save("invoice", None, json!({"client_id": paul}));
    a.save("session_field", None, json!({"label": "Eigenes Feld", "position": 9}));
    a.sync();

    // A second device that has all of it (pairing as in sync_e2e, short).
    let offer = a.call("pairing_start", json!({}));
    let b = Device::new();
    let code = offer["code"].as_str().unwrap().to_lowercase().replace('-', " ");
    b.call("pairing_join", json!({"server_url": server.url, "code": code, "passphrase": common::PASSPHRASE, "device_label": "Tablet"}));
    assert_eq!(a.call("pairing_state", json!({}))["state"], "confirm");
    a.call("pairing_confirm", json!({"accept": true}));
    assert_eq!(b.call("pairing_state", json!({}))["state"], "done");
    b.sync();
    assert_eq!((b.list("client").len(), b.list("session").len(), b.list("invoice").len()), (2, 2, 2));

    // Without the typed confirmation nothing happens.
    assert_eq!(a.code("delete_all_data", json!({})), "invalid");
    assert_eq!(a.code("delete_all_data", json!({"confirm": "alles"})), "invalid");
    assert_eq!(a.list("session").len(), 2);

    let done = a.call("delete_all_data", json!({"confirm": CONFIRM}));
    assert_shape("DeleteAllResult", &done);
    assert_eq!(done, json!({"clients": 1, "sessions": 2, "invoices": 1, "mail_log": 0, "supervisions": 0, "trainings": 0, "kept_clients": 1, "kept_invoices": 1, "settings": false}));
    let left: Vec<String> = a.list("client").iter().map(|c| c["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(left, [nina.clone()], "the client of the final invoice stays");
    assert_eq!(a.list("invoice").iter().map(|i| i["id"].as_str().unwrap()).collect::<Vec<_>>(), [fin.as_str()]);
    assert!(a.list("session").is_empty());
    assert!(a.list("appointment").is_empty(), "appointments are deleted by wipe");
    assert!(a.list("meet_room").is_empty(), "meet rooms are deleted by wipe");
    assert_eq!(a.code("blob_get", json!({"id": file["id"]})), "not_found", "the deleted client's file is gone here");
    assert!(a.list("session_field").iter().any(|f| f["label"] == "Eigenes Feld"), "settings stay without the flag");
    assert_eq!(a.call("get", json!({"type": "practice"}))["iban"], "AT00 0000 0000 0000 0000");

    // The deletions are ordinary changes: they reach the other device.
    assert!(a.call("sync_status", json!({}))["pending"].as_u64().unwrap() >= 4);
    a.sync();
    b.sync();
    assert_eq!((b.list("client").len(), b.list("session").len(), b.list("invoice").len()), (1, 0, 1));
    assert!(b.list("appointment").is_empty());
    assert!(b.list("meet_room").is_empty());
    assert_eq!(b.call("app_state", json!({}))["stage"], "unlocked", "devices and keys untouched");
    assert_eq!(a.call("devices", json!({})).as_array().unwrap().len(), 2);

    // With the settings flag: a new practice's settings, the name kept.
    a.save("practice", None, json!({"name": "Praxis Neu"}));
    let fresh = Device::new();
    fresh.setup("Praxis Neu", "Vergleich");
    let again = a.call("delete_all_data", json!({"confirm": CONFIRM, "settings": true}));
    assert_eq!((again["clients"].clone(), again["kept_invoices"].clone(), again["settings"].clone()), (json!(0), json!(1), json!(true)));
    let practice = a.call("get", json!({"type": "practice"}));
    let expected = fresh.call("get", json!({"type": "practice"}));
    for field in ["name", "letterhead", "sender_name", "iban", "therapy_method", "default_fee", "vat_note", "minutes_per_unit"] {
        assert_eq!(practice[field], expected[field], "practice.{field}");
    }
    let labels = |d: &Device, rtype: &str, field: &str| d.list(rtype).iter().map(|r| r[field].clone()).collect::<Vec<_>>();
    for (rtype, field) in [("session_field", "label"), ("session_kind", "name"), ("session_duration", "units"), ("mail_template", "name")] {
        assert_eq!(labels(&a, rtype, field), labels(&fresh, rtype, field), "{rtype}");
    }
    a.sync();
    b.sync();
    assert_eq!(labels(&b, "session_field", "label"), labels(&fresh, "session_field", "label"));
    assert_eq!(b.call("get", json!({"type": "practice"}))["iban"], "");
}
