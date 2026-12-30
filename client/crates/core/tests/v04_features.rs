//! End-to-end integration tests for easyPrax 0.4 features:
//! 1. GDPR ZIP export (practice + single client) & encrypted `.easyprax` backup + offline restore
//! 2. Device removal + key rotation + automatic key refresh on remaining devices + withheld-data detection
//! 3. Calendar (appointments, recurring series, overlaps, ICS export, appointment mails, reminders)
//! 4. Video links (per-practice Ed25519 keys, v2 tokens, sync server key registration, rotation)

mod common;

use std::io::Read;

use common::{assert_shape, contains, pair, Device, PASSPHRASE};
use easyprax_proto::api::{paths, MeetKey};
use easyprax_proto::meet::verify_v2;
use serde_json::json;

#[test]
fn export_zip_and_encrypted_backup_restore() {
    let a = Device::new();
    let rk = a.setup("Praxis Export", "Laptop");
    a.smtp();
    let cid = a.client("Nina", "Muster", json!({"email": "nina@example.at", "diagnosis": "F32.1", "comment": "Wichtiger Hinweis"}));
    let fields = a.list("session_field");
    let fid = fields[0]["id"].as_str().unwrap().to_string();
    let sid = a.save("session", None, json!({
        "client_id": cid, "date": "2026-06-10", "minutes": 50,
        "entries": { &fid: "<b>Erste</b> Sitzung" }
    }))["id"].as_str().unwrap().to_string();
    let inv = a.save("invoice", None, json!({"client_id": cid, "session_id": sid, "date": "2026-06-10", "amount": "90.00"}));
    let iid = inv["id"].as_str().unwrap().to_string();
    a.call("invoice_finalize", json!({"id": iid}));
    let aid = a.save("appointment", None, json!({
        "client_id": cid, "date": "2026-06-17", "start_time": "10:00", "minutes": 50, "location": "praxis"
    }))["id"].as_str().unwrap().to_string();
    assert!(!aid.is_empty());

    // Wrong passphrase is rejected for GDPR export.
    let export_dir = tempfile::tempdir().unwrap();
    let zip_path = export_dir.path().join("praxis.zip");
    assert_eq!(
        a.code("export_data", json!({"passphrase": "falsch", "path": zip_path.to_string_lossy()})),
        "wrong_passphrase"
    );

    // Full practice export succeeds and contains expected files without secrets.
    let res = a.call("export_data", json!({"passphrase": PASSPHRASE, "path": zip_path.to_string_lossy()}));
    assert!(res["files"].as_u64().unwrap() >= 10);
    let raw_zip = std::fs::read(&zip_path).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(raw_zip)).unwrap();
    let names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect();
    assert!(names.iter().any(|n| n == "LIESMICH.txt"));
    assert!(names.iter().any(|n| n.ends_with("/klient.docx")));
    assert!(names.iter().any(|n| n == "tabellen/klienten.csv"));
    assert!(names.iter().any(|n| n == "tabellen/termine.json"));
    assert!(names.iter().any(|n| n.contains("/rechnungen/") && n.ends_with(".pdf")));
    // Verify SMTP password is NOT in praxis/praxis.json and invoice_password is NOT in client export.
    let mut praxis_json = String::new();
    z.by_name("praxis/praxis.json").unwrap().read_to_string(&mut praxis_json).unwrap();
    assert!(!praxis_json.contains("geheim-smtp"));
    let mut clients_json = String::new();
    z.by_name("tabellen/klienten.json").unwrap().read_to_string(&mut clients_json).unwrap();
    assert!(!clients_json.contains("invoice_password"));

    // Single-client export works too.
    let client_zip = export_dir.path().join("nina.zip");
    let res = a.call("export_data", json!({"client_id": cid, "passphrase": PASSPHRASE, "path": client_zip.to_string_lossy()}));
    assert!(res["files"].as_u64().unwrap() >= 5);

    // Backup status is initially due, then not due after creating an encrypted backup.
    assert_eq!(a.call("backup_status", json!({}))["due"], true);
    let bk_path = export_dir.path().join("praxis.easyprax");
    let bk = a.call("backup_create", json!({"path": bk_path.to_string_lossy()}));
    assert!(bk["records"].as_u64().unwrap() >= 4);
    assert_eq!(bk["missing_blobs"], 0);
    assert_eq!(a.call("backup_status", json!({}))["due"], false);

    // Backup file contains no plaintext client data.
    let bk_bytes = std::fs::read(&bk_path).unwrap();
    assert!(!contains(&bk_bytes, b"Muster"));
    assert!(!contains(&bk_bytes, b"F32.1"));

    // Offline restore onto a brand-new device with wrong RK fails; right RK restores everything.
    let restored = Device::new();
    assert_eq!(
        restored.code("backup_restore", json!({
            "path": bk_path.to_string_lossy(),
            "recovery_key": "0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000",
            "passphrase": PASSPHRASE,
            "device_label": "Neu"
        })),
        "bad_recovery_key"
    );
    let st = restored.call("backup_restore", json!({
        "path": bk_path.to_string_lossy(),
        "recovery_key": rk,
        "passphrase": PASSPHRASE,
        "device_label": "Neu"
    }));
    assert_eq!(st["stage"], "unlocked");
    assert_eq!(restored.list("client").len(), 1);
    assert_eq!(restored.list("session").len(), 1);
    assert_eq!(restored.list("invoice").len(), 1);
    assert_eq!(restored.list("appointment").len(), 1);
    // Stored invoice PDF is also restored!
    let pdf = restored.call("invoice_pdf", json!({"id": iid}));
    assert!(!pdf["pdf"].as_str().unwrap().is_empty());
}

#[test]
fn device_revoke_and_key_rotation_across_three_devices() {
    let server = easyprax_sync::spawn_test_server();
    let a = Device::new();
    let rk = a.setup("Praxis Rotation", "Laptop A");
    a.call("sync_configure", json!({"server_url": server.url}));
    let b = pair(&server, &a);
    let c = pair(&server, &a);

    // C writes a client while active; A and B sync and see it.
    let c_client = c.client("Clara", "Vorher", json!({}));
    c.sync();
    a.sync();
    b.sync();
    assert_eq!(a.list("client").len(), 1);
    assert_eq!(b.list("client").len(), 1);

    // Find C's device id from A's device list.
    let devs = a.call("devices", json!({}));
    let devs = devs.as_array().unwrap();
    assert_eq!(devs.len(), 3);
    let c_id = devs[2]["id"].as_str().unwrap().to_string();

    // A revokes C → rotates practice key to epoch 2.
    let rot = a.call("device_revoke", json!({"id": c_id, "recovery_key": rk}));
    assert_eq!(rot["epoch"], 2);
    assert_eq!(a.sync()["epoch"], 2);

    // A writes a secret client under epoch 2.
    let secret = a.client("Geheim", "Nachher", json!({}));
    a.sync();

    // C is rejected by the sync server.
    let c_status = c.call("sync_now", json!({}));
    assert_eq!(c_status["state"], "error");

    // B syncs: fetches epoch 2 key automatically, verifies registry hashes, reads A's new client, and writes back.
    let b_status = b.sync();
    assert_eq!(b_status["epoch"], 2);
    assert_shape("SyncStatus", &b_status);
    let b_clients = b.list("client");
    assert_eq!(b_clients.len(), 2);
    assert!(b_clients.iter().any(|x| x["id"] == secret && x["last_name"] == "Nachher"));
    assert!(b_clients.iter().any(|x| x["id"] == c_client));

    let from_b = b.client("Bernd", "Epoche2", json!({}));
    b.sync();
    a.sync();
    assert!(a.list("client").iter().any(|x| x["id"] == from_b));

    // Standalone key rotation advances to epoch 3 across both remaining devices.
    let rot3 = b.call("rotate_key", json!({"recovery_key": rk}));
    assert_eq!(rot3["epoch"], 3);
    b.save("client", Some(&from_b), json!({"city": "Wien"}));
    b.sync();
    let a_status = a.sync();
    assert_eq!(a_status["epoch"], 3);
    assert_eq!(a.call("get", json!({"type": "client", "id": from_b}))["city"], "Wien");

    // Offline single-device rotation also works and syncs cleanly when sync is configured later.
    let solo = Device::new();
    let solo_rk = solo.setup("Solo", "PC");
    assert_eq!(solo.call("rotate_key", json!({"recovery_key": solo_rk}))["epoch"], 2);
    let solo_server = easyprax_sync::spawn_test_server();
    let solo_sync = solo.call("sync_configure", json!({"server_url": solo_server.url}));
    assert_eq!(solo_sync["state"], "idle");
    assert_eq!(solo_sync["epoch"], 2);
}

#[test]
fn calendar_series_overlaps_ics_and_mails() {
    let a = Device::new();
    a.setup("Praxis Kalender", "Laptop");
    a.smtp();
    let cid = a.client("Anna", "Termin", json!({"email": "anna@example.at"}));

    // Create a 4-week recurring series
    let series = a.call("appointment_save_series", json!({
        "fields": {
            "client_id": cid, "date": "2026-07-06", "start_time": "10:00", "minutes": 50,
            "location": "praxis", "note": "Interne Notiz"
        },
        "repeat": { "interval_weeks": 1, "count": 4 }
    }));
    let list = series.as_array().unwrap();
    assert_eq!(list.len(), 4);
    assert_shape("Appointment", &list[0]);
    assert_eq!(list[0]["date"], "2026-07-06");
    assert_eq!(list[1]["date"], "2026-07-13");
    assert_eq!(list[3]["date"], "2026-07-27");
    assert_eq!(list[0]["end_time"], "10:50");

    // Overlapping appointment triggers overlap warning
    let overlap = a.save("appointment", None, json!({
        "title": "Supervision", "date": "2026-07-13", "start_time": "10:30", "minutes": 50, "location": "other", "location_text": "Café"
    }));
    assert_eq!(overlap["overlaps"].as_array().unwrap().len(), 1);
    assert_eq!(overlap["overlaps"][0], list[1]["id"]);

    // Shift second and all following by +1 day and change time to 11:00
    let second_id = list[1]["id"].as_str().unwrap();
    let shifted = a.call("appointment_save_series", json!({
        "id": second_id,
        "scope": "following",
        "fields": { "date": "2026-07-14", "start_time": "11:00" }
    }));
    assert_eq!(shifted.as_array().unwrap().len(), 3);
    assert_eq!(a.call("get", json!({"type": "appointment", "id": list[0]["id"]}))["date"], "2026-07-06");
    assert_eq!(a.call("get", json!({"type": "appointment", "id": list[2]["id"]}))["date"], "2026-07-21");
    assert_eq!(a.call("get", json!({"type": "appointment", "id": list[2]["id"]}))["start_time"], "11:00");

    // ICS export respects privacy ("none" hides client name; internal note never exported)
    let ics = a.call("calendar_ics", json!({"names": "none"}));
    let ics_text = ics["ics"].as_str().unwrap();
    assert_eq!(ics["count"], 5);
    assert!(ics_text.contains("SUMMARY:Termin"));
    assert!(ics_text.contains("SUMMARY:Supervision"));
    assert!(!ics_text.contains("Anna"));
    assert!(!ics_text.contains("Interne Notiz"));

    // Send invite mail with .ics attachment
    a.call("appointment_mail_send", json!({"id": list[0]["id"], "kind": "invite"}));
    {
        let sent = a.mailer.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1.to, "anna@example.at");
        assert_eq!(sent[0].1.attachment.as_ref().unwrap().filename, "termin.ics");
    }

    // Remove third and following (2 appointments deleted)
    let rem = a.call("appointment_remove_series", json!({"id": list[2]["id"], "scope": "following"}));
    assert_eq!(rem["removed"], 2);
    assert_eq!(a.list("appointment").len(), 3);

    // Removing a client without invoices also removes its appointments.
    a.call("remove", json!({"type": "client", "id": cid}));
    assert_eq!(a.list("appointment").len(), 1, "only non-client appointment remains");
}

#[test]
fn video_v2_keys_registration_links_and_rotation() {
    let server = easyprax_sync::spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Video", "Laptop");
    a.smtp();
    a.call("sync_configure", json!({"server_url": server.url}));
    let practice_id = a.call("get", json!({"type": "practice"}))["id"].as_str().unwrap().to_string();
    let cid = a.client("Lukas", "Online", json!({"email": "lukas@example.at"}));

    // Create client video link → auto-generates key & registers public key on sync server.
    let links = a.call("video_client_create", json!({"client_id": cid}));
    assert_eq!(links["key_registered"], true);
    let t_url = links["therapist"].as_str().unwrap().to_string();
    let c_url = links["client"].as_str().unwrap().to_string();
    assert!(t_url.starts_with("https://meet.easyprax.at/#"));
    let t_tok = t_url.split('#').nth(1).unwrap();
    let c_tok = c_url.split('#').nth(1).unwrap();

    // Fetch public key from sync server just like meet/signaling.py does and verify v2 tokens!
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = reqwest::blocking::Client::new();
    let pid: easyprax_proto::PracticeId = practice_id.parse().unwrap();
    let body: MeetKey = http.get(format!("{}{}", server.url, paths::meet_key(pid))).send().unwrap().json().unwrap();
    let now = chrono::Utc::now().timestamp() as u64;
    let verified_t = verify_v2(t_tok, &body.public_key, now).expect("valid therapist v2 token");
    let verified_c = verify_v2(c_tok, &body.public_key, now).expect("valid client v2 token");
    assert_eq!((verified_t.0, verified_t.2), (pid, 't'));
    assert_eq!((verified_c.0, verified_c.1, verified_c.2), (pid, verified_t.1, 'c'));

    // Client record exposes `video_links` and matches api.ts shape.
    let client_rec = a.call("get", json!({"type": "client", "id": cid}));
    assert_shape("Client", &client_rec);
    assert_eq!(client_rec["video_links"]["client"], c_url);

    // Send video link email.
    a.call("video_client_send", json!({"client_id": cid}));
    assert_eq!(a.mailer.sent.lock().unwrap().len(), 1);
    assert!(a.mailer.sent.lock().unwrap()[0].1.body.contains(&c_url));

    // Non-client video room (7 days).
    let room = a.call("video_room_create", json!({"title": "Erstgespräch Gast", "days": 7}));
    assert_shape("MeetRoom", &room);
    assert_eq!(room["valid_days"], 7);
    assert!(room["client_link"].as_str().unwrap().starts_with("https://meet.easyprax.at/#"));

    // Rotate video key → server gets new public key, old token no longer verifies!
    let rot = a.call("video_rotate_key", json!({}));
    assert_eq!(rot["key_registered"], true);
    let body2: MeetKey = http.get(format!("{}{}", server.url, paths::meet_key(pid))).send().unwrap().json().unwrap();
    assert_ne!(body.public_key, body2.public_key);
    assert!(verify_v2(t_tok, &body2.public_key, now).is_none());
    // Client's newly computed link signs with the new key and verifies!
    let updated_t = a.call("get", json!({"type": "client", "id": cid}))["video_links"]["therapist"].as_str().unwrap().to_string();
    assert!(verify_v2(updated_t.split('#').nth(1).unwrap(), &body2.public_key, now).is_some());

    // Practice record never leaks meet_key_secret to UI.
    let prac = a.call("get", json!({"type": "practice"}));
    assert_shape("Practice", &prac);
    assert!(prac.get("meet_key_secret").is_none());
}
