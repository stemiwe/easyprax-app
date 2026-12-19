//! The optional modules "Supervisionen" and "Ausbildungen" (Stefan 2026-12-17): settings in the practice record,
//! the two record types with their rules, sync between two devices, deletion of a session, "Daten löschen".
//! All names and data are made up.

mod common;

use common::{assert_shape, Device, PASSPHRASE};
use easyprax_sync::spawn_test_server;
use serde_json::{json, Value};

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

fn paired(server: &easyprax_sync::TestServer, a: &Device) -> Device {
    let offer = a.call("pairing_start", json!({}));
    let b = Device::new();
    let code = offer["code"].as_str().unwrap().to_lowercase().replace('-', " ");
    b.call("pairing_join", json!({"server_url": server.url, "code": code, "passphrase": PASSPHRASE, "device_label": "Tablet"}));
    assert_eq!(a.call("pairing_state", json!({}))["state"], "confirm");
    a.call("pairing_confirm", json!({"accept": true}));
    assert_eq!(b.call("pairing_state", json!({}))["state"], "done");
    b
}

#[test]
fn module_settings_default_off_and_are_checked() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let p = d.call("get", json!({"type": "practice"}));
    assert_shape("Practice", &p);
    assert_eq!((&p["supervision_active"], &p["training_active"], &p["supervision_period"]), (&json!(false), &json!(false), &json!("year")));
    assert_eq!((&p["supervision_hours"], &p["trainings_needed"], &p["trainings_until"]), (&Value::Null, &Value::Null, &Value::Null));

    let p = d.save("practice", None, json!({"supervision_active": true, "supervision_hours": 150, "supervision_period": "training",
        "training_active": true, "trainings_needed": 4, "trainings_until": "2027-06-30", "trainings_from": "2026-01-01"}));
    assert_shape("Practice", &p);
    assert_eq!((&p["supervision_hours"], &p["supervision_period"], &p["trainings_needed"], &p["trainings_from"]), (&json!(150), &json!("training"), &json!(4), &json!("2026-01-01")));
    // Decimal hours as a text with comma are fine; empty = no counter.
    assert_eq!(d.save("practice", None, json!({"supervision_hours": "37,5"}))["supervision_hours"], json!(37.5));
    assert_eq!(d.save("practice", None, json!({"supervision_hours": null}))["supervision_hours"], Value::Null);

    for bad in [json!({"supervision_period": "monat"}), json!({"supervision_hours": 0}), json!({"trainings_needed": 0}), json!({"trainings_until": "morgen"}),
        json!({"trainings_needed": 3, "trainings_until": null}), json!({"trainings_from": "2028-01-01", "trainings_until": "2027-01-01"})] {
        assert_eq!(d.code("save", json!({"type": "practice", "fields": bad})), "invalid", "{bad}");
    }
    // Switching off keeps the numbers (hides, never deletes).
    let off = d.save("practice", None, json!({"supervision_active": false, "training_active": false}));
    assert_eq!((&off["trainings_needed"], &off["supervision_active"]), (&json!(4), &json!(false)));
}

#[test]
fn supervisions_are_validated_and_survive_the_deletion_of_their_session() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let nina = d.client("Nina", "Muster", json!({}));
    let session = d.save("session", None, json!({"client_id": nina, "date": "2026-11-20", "minutes": 50}));

    let free = d.save("supervision", None, json!({"supervisor": "  Dr. Beispiel ", "date": "2026-11-18"}));
    assert_shape("Supervision", &free);
    assert_eq!((&free["supervisor"], &free["hours"], &free["session_id"], &free["client_name"]), (&json!("Dr. Beispiel"), &json!(1), &Value::Null, &Value::Null));
    let linked = d.save("supervision", None, json!({"supervisor": "Mag. Muster", "date": "2026-11-25", "hours": 1.5, "session_id": id(&session)}));
    assert_shape("Supervision", &linked);
    assert_eq!((&linked["hours"], &linked["session_id"], &linked["session_date"], &linked["client_name"]), (&json!(1.5), &json!(id(&session)), &json!("2026-11-20"), &json!("Muster Nina")));
    // Newest first.
    assert_eq!(d.list("supervision").iter().map(id).collect::<Vec<_>>(), [id(&linked), id(&free)]);

    for bad in [json!({"supervisor": " "}), json!({"hours": 0}), json!({"hours": 25}), json!({"hours": 1.255}), json!({"date": "gestern"}), json!({"session_id": "gibts-nicht"})] {
        let mut fields = json!({"supervisor": "X", "date": "2026-11-01"});
        fields.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert_eq!(d.code("save", json!({"type": "supervision", "fields": fields})), "invalid", "{bad}");
    }
    // Computed fields sent back change nothing.
    let same = d.save("supervision", Some(&id(&linked)), json!({"client_name": "Anders", "session_date": "1999-01-01", "hours": 2}));
    assert_eq!((&same["hours"], &same["client_name"], &same["session_date"]), (&json!(2), &json!("Muster Nina"), &json!("2026-11-20")));

    // The session goes: the supervision stays, with no session, hours intact, still editable.
    d.call("remove", json!({"type": "session", "id": id(&session)}));
    let kept = d.call("get", json!({"type": "supervision", "id": id(&linked)}));
    assert_shape("Supervision", &kept);
    assert_eq!((&kept["session_id"], &kept["session_date"], &kept["hours"]), (&Value::Null, &Value::Null, &json!(2)));
    let edited = d.save("supervision", Some(&id(&linked)), json!({"supervisor": "Mag. Muster-Neu"}));
    assert_eq!(edited["supervisor"], "Mag. Muster-Neu");

    d.call("remove", json!({"type": "supervision", "id": id(&free)}));
    assert_eq!(d.list("supervision").len(), 1);
    assert_eq!(d.code("remove", json!({"type": "supervision", "id": id(&free)})), "not_found");
}

#[test]
fn trainings_keep_files_and_are_validated() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let file = d.call("blob_put", json!({"name": "zeugnis.pdf", "mime": "application/pdf", "data": "aGFsbG8=", "purpose": "file"}));
    let t = d.save("training", None, json!({"title": " Traumatherapie Teil 1 ", "date": "2026-10-03", "remarks": "Wochenende", "ects": "2,5", "files": [file.clone()]}));
    assert_shape("Training", &t);
    assert_eq!((&t["title"], &t["ects"], &t["files"][0]["name"]), (&json!("Traumatherapie Teil 1"), &json!(2.5), &json!("zeugnis.pdf")));
    assert!(t["files"][0].get("key").is_none(), "the UI never sees the key");
    assert_eq!(d.call("blob_get", json!({"id": file["id"]}))["data"], "aGFsbG8=");

    let later = d.save("training", None, json!({"title": "Ethik", "date": "2026-12-01"}));
    assert_eq!((&later["ects"], &later["files"]), (&Value::Null, &json!([])));
    assert_eq!(d.list("training").iter().map(id).collect::<Vec<_>>(), [id(&later), id(&t)]);

    for bad in [json!({"title": ""}), json!({"date": "x"}), json!({"ects": 0}), json!({"ects": -1}), json!({"files": [{"id": "gibts-nicht"}]})] {
        let mut fields = json!({"title": "X", "date": "2026-01-01"});
        fields.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert_ne!(d.code("save", json!({"type": "training", "fields": fields})), "", "{bad}");
        assert!(d.try_call("save", json!({"type": "training", "fields": fields})).is_err(), "{bad}");
    }
    // Removing the file from the list keeps the record.
    let none = d.save("training", Some(&id(&t)), json!({"files": []}));
    assert_eq!(none["files"], json!([]));
    d.call("remove", json!({"type": "training", "id": id(&t)}));
    assert_eq!(d.list("training").len(), 1);
}

#[test]
fn both_modules_sync_between_two_devices_files_included() {
    let server = spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Muster", "Laptop");
    a.call("sync_configure", json!({"server_url": server.url}));
    let nina = a.client("Nina", "Muster", json!({}));
    let session = a.save("session", None, json!({"client_id": nina, "date": "2026-11-20", "minutes": 50}));
    let b = paired(&server, &a);

    a.save("practice", None, json!({"supervision_active": true, "supervision_hours": 20, "training_active": true, "trainings_needed": 2, "trainings_until": "2027-01-31"}));
    let sup = a.save("supervision", None, json!({"supervisor": "Dr. Beispiel", "date": "2026-11-18", "hours": 1.25, "session_id": id(&session)}));
    let file = a.call("blob_put", json!({"name": "urkunde.txt", "mime": "text/plain", "data": "aGFsbG8gd2VsdA==", "purpose": "file"}));
    let tr = a.save("training", None, json!({"title": "Kinderschutz", "date": "2026-09-12", "ects": 3, "files": [file.clone()]}));
    a.sync();
    b.sync();

    let seen = b.call("get", json!({"type": "practice"}));
    assert_eq!((&seen["supervision_active"], &seen["supervision_hours"], &seen["trainings_until"]), (&json!(true), &json!(20), &json!("2027-01-31")));
    assert_eq!(b.list("supervision"), a.list("supervision"));
    assert_eq!(b.list("supervision")[0]["hours"], 1.25);
    assert_eq!(b.list("training").len(), 1);
    // The file arrives on the other device by the reference in the record (fetched from the server on demand).
    let got = b.call("blob_get", json!({"id": b.list("training")[0]["files"][0]["id"]}));
    assert_eq!((&got["data"], &got["name"]), (&json!("aGFsbG8gd2VsdA=="), &json!("urkunde.txt")));

    // An edit on B and a deletion of the session on A meet: the supervision stays, no session.
    b.save("supervision", Some(&id(&sup)), json!({"hours": 2}));
    a.call("remove", json!({"type": "session", "id": id(&session)}));
    b.sync();
    a.sync();
    b.sync();
    for d in [&a, &b] {
        let s = d.call("get", json!({"type": "supervision", "id": id(&sup)}));
        assert_eq!((&s["hours"], &s["session_id"]), (&json!(2), &Value::Null));
    }
    // A deleted training disappears on the other device too.
    a.call("remove", json!({"type": "training", "id": id(&tr)}));
    a.sync();
    b.sync();
    assert!(b.list("training").is_empty());
}

#[test]
fn delete_all_data_removes_both_modules_and_resets_their_settings() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"supervision_active": true, "supervision_hours": 10, "training_active": true}));
    let file = d.call("blob_put", json!({"name": "a.txt", "mime": "text/plain", "data": "aGFsbG8=", "purpose": "file"}));
    d.save("training", None, json!({"title": "Kurs", "files": [file.clone()]}));
    d.save("training", None, json!({"title": "Kurs 2"}));
    d.save("supervision", None, json!({"supervisor": "Dr. Beispiel"}));

    let done = d.call("delete_all_data", json!({"confirm": "ALLES LÖSCHEN"}));
    assert_shape("DeleteAllResult", &done);
    assert_eq!((&done["supervisions"], &done["trainings"]), (&json!(1), &json!(2)));
    assert!(d.list("supervision").is_empty() && d.list("training").is_empty());
    assert_eq!(d.code("blob_get", json!({"id": file["id"]})), "not_found");
    assert_eq!(d.call("get", json!({"type": "practice"}))["supervision_active"], true, "settings stay without the flag");
    d.call("delete_all_data", json!({"confirm": "ALLES LÖSCHEN", "settings": true}));
    let p = d.call("get", json!({"type": "practice"}));
    assert_eq!((&p["supervision_active"], &p["training_active"], &p["supervision_hours"]), (&json!(false), &json!(false), &Value::Null));
}
