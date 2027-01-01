//! Several client cores against the real sync server (in-process, in memory, on an ephemeral port): the design's
//! end-to-end test, plus the rules that need a server (number allocation, offline rules, a misbehaving server).

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{assert_shape, Device, PASSPHRASE};
use easyprax_sync::{spawn_test_server, TestServer};
use serde_json::{json, Value};

const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAADUlEQVR4nGP4zwAE/wEHAAH/4iOeWQAAAABJRU5ErkJggg==";

/// A practice on device A, synced with the server.
fn founded(server: &TestServer) -> (Device, String) {
    let a = Device::new();
    let key = a.setup("Praxis Muster", "Laptop Praxis");
    a.save("practice", None, json!({"default_fee": "90.00"}));
    let status = a.call("sync_configure", json!({"server_url": server.url}));
    assert_shape("SyncStatus", &status);
    assert_eq!((status["state"].as_str(), status["pending"].as_u64(), status["devices"].as_u64()), (Some("idle"), Some(0), Some(1)), "{status}");
    assert!(status["last_sync"].is_string());
    (a, key)
}

/// Device B joins A's practice with the pairing code.
fn paired(server: &TestServer, a: &Device, label: &str) -> Device {
    let offer = a.call("pairing_start", json!({}));
    assert_shape("PairingOffer", &offer);
    assert!(offer["qr_svg"].as_str().unwrap().contains("<svg"));
    assert_eq!(a.call("pairing_state", json!({}))["state"], "waiting");

    let b = Device::new();
    let code = offer["code"].as_str().unwrap().to_lowercase().replace('-', " ");
    let joined = b.call("pairing_join", json!({"server_url": server.url, "code": code, "passphrase": PASSPHRASE, "device_label": label}));
    assert_shape("PairingState", &joined);
    assert_eq!(joined["state"], "confirm");
    assert_eq!(b.call("app_state", json!({}))["stage"], "new", "not usable before the admin confirmed");
    assert_eq!(b.call("pairing_state", json!({}))["state"], "confirm");

    let seen = a.call("pairing_state", json!({}));
    assert_eq!(seen["state"], "confirm");
    assert_eq!(seen["check_number"], joined["check_number"], "both screens show the same number");
    assert_eq!(seen["check_number"].as_str().unwrap().len(), 6);
    assert_eq!(a.call("pairing_confirm", json!({"accept": true}))["state"], "done");

    assert_eq!(b.call("pairing_state", json!({}))["state"], "done");
    let state = b.call("app_state", json!({}));
    assert_eq!((state["stage"].as_str(), state["practice_name"].as_str(), state["device_label"].as_str()), (Some("unlocked"), Some("Praxis Muster"), Some(label)));
    b
}

/// Everything the UI can list, as one comparable value.
fn everything(d: &Device) -> Value {
    let mut all = serde_json::Map::new();
    for rtype in ["practice", "session_field", "session_kind", "mail_template", "client", "session", "invoice", "mail_log"] {
        all.insert(rtype.into(), Value::Array(d.list(rtype)));
    }
    let devices: Vec<Value> = d
        .call("devices", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .map(|dev| json!({"id": dev["id"], "label": dev["label"], "role": dev["role"], "revoked": dev["revoked"], "added_at": dev["added_at"]}))
        .collect();
    all.insert("devices".into(), Value::Array(devices));
    Value::Object(all)
}

#[test]
fn devices_tell_each_other_their_version() {
    let server = spawn_test_server();
    let (a, _) = founded(&server);
    let b = paired(&server, &a, "Standgerät");
    settle(&[&a, &b]);
    for d in [&a, &b] {
        assert_eq!(d.call("sync_status", json!({}))["outdated"], json!([]));
        for dev in d.call("devices", json!({})).as_array().unwrap() {
            assert_shape("Device", dev);
            assert_eq!((dev["version"].as_str(), dev["outdated"].as_bool()), (Some(env!("CARGO_PKG_VERSION")), Some(false)));
        }
    }
    // Nothing is written again once it is there.
    assert_eq!(a.sync()["pending"], 0);
}

fn settle(devices: &[&Device]) {
    for _ in 0..2 {
        for d in devices {
            d.sync();
        }
    }
}

#[test]
fn two_devices_pair_edit_converge_finalise_and_a_third_recovers() {
    let server = spawn_test_server();
    let (a, recovery_key) = founded(&server);

    // ---- A makes data, with a logo ----
    let logo = a.call("blob_put", json!({"name": "logo.png", "mime": "image/png", "data": TINY_PNG_B64}));
    a.save("practice", None, json!({"logo": logo, "letterhead": "Praxis Muster\nMag.a Maria Muster"}));
    let nina = a.client("Nina", "Muster", json!({"email": "nina@example.at", "city": "Wien"}));
    let field_ids: Vec<String> = a.list("session_field").iter().map(|f| f["id"].as_str().unwrap().to_string()).collect();
    let session = a.save("session", None, json!({"client_id": nina, "date": "2026-11-20", "minutes": 50, "entries": {&field_ids[0]: {"text": "von A"}}}))["id"].as_str().unwrap().to_string();
    let first = a.save("invoice", None, json!({"client_id": nina, "session_id": session}))["id"].as_str().unwrap().to_string();
    let first = a.call("invoice_finalize", json!({"id": first}));
    let year = first["number"].as_i64().unwrap() / 1000;
    assert_eq!(first["number"], year * 1000 + 1);
    assert!(a.wire.exclusive_pushes.load(Ordering::SeqCst) >= 1, "with a server the finalisation is an exclusive push");
    a.sync();
    assert_eq!(a.call("sync_status", json!({}))["pending"], 0);

    // ---- B joins by pairing code and gets everything ----
    let b = paired(&server, &a, "Handy");
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    let devices = b.call("devices", json!({}));
    assert_eq!(devices.as_array().unwrap().len(), 2);
    assert_eq!(devices.as_array().unwrap().iter().map(|d| (d["label"].as_str().unwrap(), d["this_device"].as_bool().unwrap())).collect::<Vec<_>>(), [("Laptop Praxis", false), ("Handy", true)]);
    assert_eq!(b.call("sync_status", json!({}))["devices"], 2);
    // The logo and the invoice PDF made on A are readable on B (fetched on demand).
    let on_b = b.call("blob_get", json!({"id": logo["id"]}));
    assert_eq!(on_b["data"].as_str().unwrap().trim_end_matches('='), TINY_PNG_B64.trim_end_matches('='));
    assert_eq!(b.call("invoice_pdf", json!({"id": first["id"]})), a.call("invoice_pdf", json!({"id": first["id"]})));
    assert_eq!(b.code("save", json!({"type": "invoice", "id": first["id"], "fields": {"amount": "1.00"}})), "invoice_locked");

    // ---- both edit: different records, different fields of one record, the same field ----
    let paul = b.client("Paul", "Beispiel", json!({"gender": "M"}));
    a.save("client", Some(&nina), json!({"phone": "+43 1 111"}));
    b.save("client", Some(&nina), json!({"occupation": "Lehrerin"}));
    a.save("session", Some(&session), json!({"entries": {&field_ids[1]: {"text": "Verlauf von A"}}}));
    b.save("session", Some(&session), json!({"entries": {&field_ids[2]: {"text": "Intervention von B"}}}));
    a.save("client", Some(&nina), json!({"city": "Graz"}));
    std::thread::sleep(Duration::from_millis(5));
    b.save("client", Some(&nina), json!({"city": "Linz"})); // later: wins
    b.call("device_rename", json!({"id": devices[0]["id"], "label": "Laptop in der Praxis"}));
    b.call("invoice_set_paid", json!({"id": first["id"], "paid_on": "2026-11-21"}));
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    let merged = a.call("get", json!({"type": "client", "id": nina}));
    assert_eq!((merged["phone"].as_str(), merged["occupation"].as_str(), merged["city"].as_str()), (Some("+43 1 111"), Some("Lehrerin"), Some("Linz")));
    let texts = a.call("get", json!({"type": "session", "id": session}))["texts"].clone();
    assert_eq!(texts.as_array().unwrap().iter().take(3).map(|t| t["text"].as_str().unwrap()).collect::<Vec<_>>(), ["von A", "Verlauf von A", "Intervention von B"]);
    assert_eq!(a.call("get", json!({"type": "invoice", "id": first["id"]}))["status"], "bezahlt");
    assert_eq!(a.call("app_state", json!({}))["device_label"], "Laptop in der Praxis", "a rename made on another device arrives");
    assert!(a.list("client").iter().any(|c| c["id"] == paul.as_str()));

    // ---- both finalise at the same moment: distinct, consecutive numbers ----
    let draft_a = a.save("invoice", None, json!({"client_id": nina, "date": format!("{year}-11-22")}))["id"].as_str().unwrap().to_string();
    let draft_b = b.save("invoice", None, json!({"client_id": paul, "date": format!("{year}-11-22")}))["id"].as_str().unwrap().to_string();
    assert_eq!(a.call("get", json!({"type": "invoice", "id": draft_a}))["provisional_number"], year * 1000 + 2);
    assert_eq!(b.call("get", json!({"type": "invoice", "id": draft_b}))["provisional_number"], year * 1000 + 2);
    let (core_a, core_b) = (a.core.clone(), b.core.clone());
    let (id_a, id_b) = (draft_a.clone(), draft_b.clone());
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let (wait_a, wait_b) = (barrier.clone(), barrier);
    let thread_a = std::thread::spawn(move || {
        wait_a.wait();
        core_a.dispatch("invoice_finalize", json!({"id": id_a}))
    });
    let thread_b = std::thread::spawn(move || {
        wait_b.wait();
        core_b.dispatch("invoice_finalize", json!({"id": id_b}))
    });
    let (fin_a, fin_b) = (thread_a.join().unwrap().unwrap(), thread_b.join().unwrap().unwrap());
    let mut numbers = [fin_a["number"].as_i64().unwrap(), fin_b["number"].as_i64().unwrap()];
    numbers.sort();
    assert_eq!(numbers, [year * 1000 + 2, year * 1000 + 3]);
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    assert_eq!(a.list("invoice").iter().map(|i| i["number"].as_i64().unwrap()).collect::<Vec<_>>(), [year * 1000 + 3, year * 1000 + 2, year * 1000 + 1]);
    // Each device shows the other's PDF.
    assert!(a.call("invoice_pdf", json!({"id": draft_b}))["pdf"].as_str().unwrap().len() > 1000);
    assert!(b.call("invoice_pdf", json!({"id": draft_a}))["pdf"].as_str().unwrap().len() > 1000);

    // ---- a third device recovers with the printed key and gets everything ----
    let c = Device::new();
    let wrong_key = {
        let mut groups: Vec<&str> = recovery_key.split('-').collect();
        groups.swap(0, 13);
        groups.join("-")
    };
    if wrong_key != recovery_key {
        assert_eq!(c.code("recover", json!({"server_url": server.url, "recovery_key": wrong_key, "passphrase": PASSPHRASE, "device_label": "Tablet"})), "bad_recovery_key");
    }
    assert_eq!(
        c.code("recover", json!({"server_url": server.url, "practice_id": "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b", "recovery_key": recovery_key, "passphrase": PASSPHRASE, "device_label": "Tablet"})),
        "invalid",
        "a practice id that does not match is refused"
    );
    assert_eq!(c.call("app_state", json!({}))["stage"], "new");
    let state = c.call("recover", json!({"server_url": server.url, "practice_id": "", "recovery_key": recovery_key.to_lowercase(), "passphrase": PASSPHRASE, "device_label": "Tablet"}));
    assert_shape("AppState", &state);
    assert_eq!((state["stage"].as_str(), state["practice_name"].as_str(), state["device_label"].as_str()), (Some("unlocked"), Some("Praxis Muster"), Some("Tablet")));
    settle(&[&a, &b, &c]);
    assert_eq!(everything(&c), everything(&a));
    assert_eq!(everything(&c), everything(&b));
    assert_eq!(c.call("devices", json!({})).as_array().unwrap().iter().map(|d| d["label"].as_str().unwrap()).collect::<Vec<_>>(), ["Laptop in der Praxis", "Handy", "Tablet"]);
    assert_eq!(c.call("sync_status", json!({}))["devices"], 3);
    assert_eq!(c.call("invoice_pdf", json!({"id": first["id"]})), a.call("invoice_pdf", json!({"id": first["id"]})));
    // The recovered device works like any other: its data reaches the others, after a restart too.
    let mut c = c;
    c.restart();
    c.call("unlock", json!({"passphrase": PASSPHRASE}));
    c.client("Ada", "Vorlage", json!({}));
    settle(&[&c, &a, &b]);
    assert_eq!(everything(&c), everything(&a));
    assert_eq!(everything(&a), everything(&b));
    assert_eq!(a.list("client").len(), 3);
}

#[test]
fn a_conflict_takes_the_number_back_and_the_retry_gets_the_next_free_one() {
    let server = spawn_test_server();
    let (a, _) = founded(&server);
    let nina = a.client("Nina", "Muster", json!({}));
    let draft = a.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    let other = a.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    let year = a.call("get", json!({"type": "invoice", "id": draft}))["provisional_number"].as_i64().unwrap() / 1000;

    // The server answers the first exclusive push with 409.
    a.wire.conflicts.store(1, Ordering::SeqCst);
    let fin = a.call("invoice_finalize", json!({"id": draft}));
    assert_eq!(fin["number"], year * 1000 + 1);
    assert_eq!(a.wire.exclusive_pushes.load(Ordering::SeqCst), 2, "one refused, one accepted");
    assert_eq!(a.call("sync_status", json!({}))["pending"], 0);

    // A server that keeps refusing: the invoice stays a draft, nothing of the attempts is left behind.
    let blob_files = || std::fs::read_dir(a.data_dir().join("blobs")).unwrap().count();
    let before = blob_files();
    a.wire.conflicts.store(100, Ordering::SeqCst);
    assert_eq!(a.code("invoice_finalize", json!({"id": other})), "busy");
    assert_eq!(blob_files(), before, "the PDFs of the refused attempts are gone");
    let still = a.call("get", json!({"type": "invoice", "id": other}));
    assert_eq!((still["status"].as_str(), still["number"].clone(), still["provisional_number"].as_i64()), (Some("entwurf"), Value::Null, Some(year * 1000 + 2)));
    a.wire.conflicts.store(0, Ordering::SeqCst);
    assert_eq!(a.sync()["pending"], 0);
    assert_eq!(a.call("invoice_finalize", json!({"id": other}))["number"], year * 1000 + 2);

    // A second device sees exactly these two numbers; its own next one continues the range.
    let b = paired(&server, &a, "Handy");
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    let paul = b.client("Paul", "Beispiel", json!({}));
    let third = b.save("invoice", None, json!({"client_id": paul}))["id"].as_str().unwrap().to_string();
    assert_eq!(b.call("invoice_finalize", json!({"id": third}))["number"], year * 1000 + 3);
    // A lost invoice number race for one and the same draft: the second device finds it final already.
    let shared = a.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    settle(&[&a, &b]);
    assert_eq!(a.call("invoice_finalize", json!({"id": shared}))["number"], year * 1000 + 4);
    let same = b.try_call("invoice_finalize", json!({"id": shared}));
    b.sync();
    assert_eq!(b.call("get", json!({"type": "invoice", "id": shared}))["number"], year * 1000 + 4, "{same:?}");
}

#[test]
fn without_the_server_nobody_finalises_once_the_practice_is_registered() {
    let server = spawn_test_server();
    let (a, _) = founded(&server);
    let nina = a.client("Nina", "Muster", json!({}));
    a.sync();

    // Once the practice lives on a server, a number is only given out through the server, also on a device
    // that believes it is the only one (a device added by recovery would be unknown to it).
    a.wire.offline.store(true, Ordering::SeqCst);
    let draft = a.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    let error = a.try_call("invoice_finalize", json!({"id": draft})).unwrap_err();
    assert_eq!((error.code.as_str(), error.message.as_str()), ("offline_multi_device", "Zum Abschließen ist eine Verbindung zum Sync-Server nötig."));
    assert_eq!(a.call("get", json!({"type": "invoice", "id": draft}))["status"], "entwurf");
    let status = a.call("sync_now", json!({}));
    assert_eq!(status["state"], "offline");
    assert!(status["error"].as_str().unwrap().contains("nicht erreichbar"));
    assert!(status["pending"].as_u64().unwrap() >= 1);
    assert_eq!(a.code("pairing_start", json!({})), "offline");
    a.wire.offline.store(false, Ordering::SeqCst);
    assert_eq!(a.sync()["pending"], 0);
    // Switching the sync off does not bring the local numbering back.
    let url = a.call("sync_status", json!({}))["server_url"].clone();
    assert_eq!(a.call("sync_configure", json!({"server_url": ""}))["state"], "off");
    assert_eq!(a.code("invoice_finalize", json!({"id": draft})), "offline_multi_device");
    assert_eq!(a.call("sync_configure", json!({"server_url": url}))["state"], "idle");
    let fin = a.call("invoice_finalize", json!({"id": draft}));
    let year = fin["number"].as_i64().unwrap() / 1000;
    assert_eq!((fin["number"].as_i64(), fin["locked"].as_bool()), (Some(year * 1000 + 1), Some(true)));

    // Two devices: without the server nobody finalises.
    let b = paired(&server, &a, "Handy");
    settle(&[&a, &b]);
    assert_eq!(b.list("invoice")[0]["number"], year * 1000 + 1);
    for d in [&a, &b] {
        d.wire.offline.store(true, Ordering::SeqCst);
        let draft = d.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
        let error = d.try_call("invoice_finalize", json!({"id": draft})).unwrap_err();
        assert_eq!((error.code.as_str(), error.message.as_str()), ("offline_multi_device", "Zum Abschließen ist eine Verbindung zum Sync-Server nötig."));
        let still = d.call("get", json!({"type": "invoice", "id": draft}));
        assert_eq!((still["status"].as_str(), still["number"].clone()), (Some("entwurf"), Value::Null));
        // Sending is refused the same way and writes no mail log.
        d.smtp();
        d.save("client", Some(&nina), json!({"email": "nina@example.at"}));
        assert_eq!(d.code("invoice_send", json!({"id": draft})), "offline_multi_device");
        assert!(d.list("mail_log").is_empty() && d.mailer.sent.lock().unwrap().is_empty());
        // Sync switched off does not help either.
        d.wire.offline.store(false, Ordering::SeqCst);
    }
    settle(&[&a, &b]);
    let url = a.call("sync_status", json!({}))["server_url"].clone();
    assert_eq!(a.call("sync_configure", json!({"server_url": ""}))["state"], "off");
    let draft = a.list("invoice")[0]["id"].as_str().unwrap().to_string();
    assert_eq!(a.code("invoice_finalize", json!({"id": draft})), "offline_multi_device");
    assert_eq!(a.call("sync_configure", json!({"server_url": url}))["state"], "idle");
    assert_eq!(a.call("invoice_finalize", json!({"id": draft}))["number"], year * 1000 + 2);
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
}

#[test]
fn tokens_are_reused_and_renewed_and_a_dropped_change_stops_the_sync() {
    let server = spawn_test_server();
    let (a, _) = founded(&server);
    let b = paired(&server, &a, "Handy");
    settle(&[&a, &b]);

    // Token reuse: several rounds, no new login; after the token expired on the server, exactly one more.
    let logins = a.wire.logins.load(Ordering::SeqCst);
    for _ in 0..3 {
        a.client("Kim", "Probe", json!({}));
        a.sync();
    }
    assert_eq!(a.wire.logins.load(Ordering::SeqCst), logins, "the bearer token is reused");
    server.state.advance_clock(Duration::from_secs(3600));
    a.sync();
    assert_eq!(a.wire.logins.load(Ordering::SeqCst), logins + 1, "expired on the server: one new login");

    // The app was closed with changes in the outbox: they go out after the restart.
    let mut a = a;
    a.client("Vor", "Neustart", json!({}));
    assert!(a.call("sync_status", json!({}))["pending"].as_u64().unwrap() > 0);
    a.restart();
    a.call("unlock", json!({"passphrase": PASSPHRASE}));
    assert_eq!(a.sync()["pending"], 0);
    b.sync();
    assert_eq!(everything(&a), everything(&b));

    // A server that leaves out one envelope is caught by the sequence checks: error state, nothing applied.
    a.client("Wird", "Unterschlagen", json!({}));
    a.sync();
    a.client("Kommt", "Danach", json!({}));
    a.sync();
    let before = everything(&b);
    b.wire.drop_next.store(true, Ordering::SeqCst);
    let status = b.call("sync_now", json!({}));
    assert_eq!(status["state"], "error", "{status}");
    assert!(status["error"].as_str().unwrap().contains("ausgelassen"), "{status}");
    assert_eq!(everything(&b), before);
    // Background sync stays stopped; an explicit sync against the honest server recovers.
    b.core.tick();
    assert_eq!(b.call("sync_status", json!({}))["state"], "error");
    b.sync();
    assert_eq!(everything(&a), everything(&b));
}

#[test]
fn pairing_can_be_refused_cancelled_and_does_not_accept_wrong_codes() {
    let server = spawn_test_server();
    let (a, _) = founded(&server);
    assert_eq!(a.code("pairing_state", json!({})), "no_pairing");
    assert_eq!(a.code("pairing_confirm", json!({"accept": true})), "no_pairing");

    // A code with a typo, and a well-formed code nobody offered.
    let offer = a.call("pairing_start", json!({}));
    let code = offer["code"].as_str().unwrap().to_string();
    let b = Device::new();
    let mut typo = code.clone().into_bytes();
    typo[0] = if typo[0] == b'A' { b'B' } else { b'A' };
    let join = |d: &Device, code: &str| d.try_call("pairing_join", json!({"server_url": server.url, "code": code, "passphrase": PASSPHRASE, "device_label": "Handy"}));
    assert_eq!(join(&b, &String::from_utf8(typo).unwrap()).unwrap_err().code, "bad_pairing_code");
    assert_eq!(join(&b, &code[..20]).unwrap_err().code, "bad_pairing_code");
    assert_eq!(b.call("app_state", json!({}))["stage"], "new");

    // The joining device gives up: back to "new", nothing left on disk.
    assert_eq!(join(&b, &code).unwrap()["state"], "confirm");
    assert!(b.data_dir().join("vault.json").exists());
    assert_eq!(b.call("pairing_cancel", json!({})), json!({}));
    assert_eq!(b.call("app_state", json!({}))["stage"], "new");
    assert!(!b.data_dir().join("vault.json").exists() && !b.data_dir().join("practice.db").exists());
    assert_eq!(b.call("pairing_cancel", json!({})), json!({}), "never an error");

    // The admin refuses (the numbers did not match): the device is not added; the used code is dead.
    assert_eq!(a.call("pairing_state", json!({}))["state"], "confirm");
    assert_eq!(a.call("pairing_confirm", json!({"accept": false}))["state"], "expired");
    assert_eq!(a.code("pairing_confirm", json!({"accept": true})), "pairing_expired");
    assert_eq!(join(&b, &code).unwrap_err().code, "pairing_expired");
    assert_eq!(a.call("devices", json!({})).as_array().unwrap().len(), 1);
    a.call("pairing_cancel", json!({}));
    assert_eq!(a.code("pairing_state", json!({})), "no_pairing");

    // A mailbox that ran out on the server.
    let offer = a.call("pairing_start", json!({}));
    server.state.advance_clock(Duration::from_secs(11 * 60));
    assert_eq!(join(&b, offer["code"].as_str().unwrap()).unwrap_err().code, "pairing_expired");
    assert_eq!(a.call("pairing_state", json!({}))["state"], "expired");

    // A joining device that is restarted in the middle starts again at "new".
    let offer = a.call("pairing_start", json!({}));
    let mut b = b;
    join(&b, offer["code"].as_str().unwrap()).unwrap();
    b.restart();
    assert_eq!(b.call("app_state", json!({}))["stage"], "new");
    assert_eq!(b.code("unlock", json!({"passphrase": PASSPHRASE})), "not_set_up");
    // Nothing is deleted at start on the word of a file; a new join sets the leftovers aside and works.
    assert!(b.data_dir().join("vault.json").exists());
    let offer = a.call("pairing_start", json!({}));
    join(&b, offer["code"].as_str().unwrap()).unwrap();
    a.call("pairing_state", json!({}));
    assert_eq!(a.call("pairing_confirm", json!({"accept": true}))["state"], "done");
    assert_eq!(b.call("pairing_state", json!({}))["state"], "done");
    assert_eq!(b.call("app_state", json!({}))["stage"], "unlocked");
    assert!(std::fs::read_dir(b.data_dir()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("abandoned-")));
    // And a practice that is set up cannot join another one or be recovered over.
    assert_eq!(a.code("pairing_join", json!({"server_url": server.url, "code": code, "passphrase": PASSPHRASE, "device_label": "x"})), "already_set_up");
}

#[test]
fn a_lost_answer_neither_loses_nor_doubles_anything() {
    let server = spawn_test_server();
    let (a, _) = founded(&server);
    let b = paired(&server, &a, "Handy");
    settle(&[&a, &b]);

    // An ordinary push whose answer is lost: the very same envelope goes out again and is accepted once.
    let nina = a.client("Nina", "Muster", json!({}));
    a.wire.lose_push_answer.store(true, Ordering::SeqCst);
    let status = a.call("sync_now", json!({}));
    assert_eq!(status["state"], "offline");
    assert!(status["pending"].as_u64().unwrap() > 0, "not confirmed, so still pending: {status}");
    let pushes = a.wire.pushes.load(Ordering::SeqCst);
    a.client("Paul", "Beispiel", json!({}));
    assert_eq!(a.sync()["pending"], 0);
    // The first envelope is found in the log by the pull (same bytes: settled); only the new change is pushed.
    assert_eq!(a.wire.pushes.load(Ordering::SeqCst), pushes + 1);
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    assert_eq!(b.list("client").len(), 2);

    // A finalisation whose answer is lost: the device does not know, so the invoice is still a draft for it;
    // the next sync finds the envelope in the log and the invoice is final, with the number it was given.
    let draft = a.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    a.sync();
    a.wire.lose_push_answer.store(true, Ordering::SeqCst);
    assert_eq!(a.code("invoice_finalize", json!({"id": draft})), "offline");
    assert_eq!(a.call("get", json!({"type": "invoice", "id": draft}))["status"], "entwurf");
    a.sync();
    let fin = a.call("get", json!({"type": "invoice", "id": draft}));
    let number = fin["number"].as_i64().expect("final after the sync");
    assert_eq!(fin["status"], "offen");
    assert!(a.call("invoice_pdf", json!({"id": draft}))["pdf"].as_str().unwrap().len() > 1000);
    // Numbers and device sequence go on without a gap.
    let next = a.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    assert_eq!(a.call("invoice_finalize", json!({"id": next}))["number"], number + 1);
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    assert_eq!(b.call("invoice_pdf", json!({"id": draft})), a.call("invoice_pdf", json!({"id": draft})));
    assert_eq!(a.call("sync_status", json!({}))["pending"], 0);
}

#[test]
fn an_exclusive_push_that_arrives_late_never_costs_a_change() {
    let server = spawn_test_server();
    let (a, _) = founded(&server);
    let nina = a.client("Nina", "Muster", json!({}));
    let b = paired(&server, &a, "Handy");
    settle(&[&a, &b]);
    let draft = |d: &Device| d.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    let status = |d: &Device, id: &str| d.call("get", json!({"type": "invoice", "id": id}))["status"].as_str().unwrap().to_string();

    // 1. The request times out for the client but lands on the server before the next sync (the reviewed
    //    scenario): the device finds its own envelope in the log, and its next edits get the next number.
    let first = draft(&a);
    a.sync();
    a.wire.hold_exclusive.store(true, Ordering::SeqCst);
    assert_eq!(a.code("invoice_finalize", json!({"id": first})), "offline");
    assert_eq!(status(&a, &first), "entwurf");
    a.wire.deliver_held().expect("the server accepts the late request");
    a.save("client", Some(&nina), json!({"phone": "Änderung nach dem Timeout 1"}));
    assert_eq!(a.sync()["pending"], 0);
    assert_eq!(status(&a, &first), "offen");
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    assert_eq!(b.call("get", json!({"type": "client", "id": nina}))["phone"], "Änderung nach dem Timeout 1");
    let number = a.call("get", json!({"type": "invoice", "id": first}))["number"].as_i64().unwrap();

    // 2. Still on its way while the device syncs again: the same bytes go out a second time and are
    //    accepted; the late copy is then an exact repeat.
    let second = draft(&a);
    a.sync();
    a.wire.hold_exclusive.store(true, Ordering::SeqCst);
    assert_eq!(a.code("invoice_finalize", json!({"id": second})), "offline");
    a.save("client", Some(&nina), json!({"phone": "Änderung nach dem Timeout 2"}));
    assert_eq!(a.sync()["pending"], 0);
    assert_eq!(a.call("get", json!({"type": "invoice", "id": second}))["number"], number + 1);
    a.wire.deliver_held().expect("an exact repeat is answered like the first time");
    a.save("client", Some(&nina), json!({"occupation": "nach der Wiederholung"}));
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    assert_eq!(b.call("get", json!({"type": "client", "id": nina}))["phone"], "Änderung nach dem Timeout 2");

    // 3. Still on its way while another device moves the head: the re-send gets a definite conflict, the
    //    draft and its number are free again, the device's edits take that envelope number, and the late
    //    copy, arriving after all that, is refused by the server (so the number never means two envelopes).
    let third = draft(&a);
    a.sync();
    a.wire.hold_exclusive.store(true, Ordering::SeqCst);
    assert_eq!(a.code("invoice_finalize", json!({"id": third})), "offline");
    b.client("Paul", "Beispiel", json!({}));
    b.sync();
    a.save("client", Some(&nina), json!({"phone": "Änderung nach dem Timeout 3"}));
    assert_eq!(a.sync()["pending"], 0);
    assert_eq!(status(&a, &third), "entwurf");
    assert!(a.wire.deliver_held().is_err(), "the head has moved: the late request can no longer land");
    a.save("client", Some(&nina), json!({"city": "Salzburg"}));
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    let on_b = b.call("get", json!({"type": "client", "id": nina}));
    assert_eq!((on_b["phone"].as_str(), on_b["city"].as_str(), on_b["occupation"].as_str()), (Some("Änderung nach dem Timeout 3"), Some("Salzburg"), Some("nach der Wiederholung")));
    assert_eq!(status(&b, &third), "entwurf");
    assert_eq!(a.call("invoice_finalize", json!({"id": third}))["number"], number + 2);
    settle(&[&a, &b]);
    assert_eq!(everything(&a), everything(&b));
    for d in [&a, &b] {
        assert_eq!(d.call("sync_status", json!({}))["pending"], 0);
    }
}

#[test]
fn a_page_with_a_device_added_after_the_registry_fetch_is_retried_as_a_whole() {
    let server = spawn_test_server();
    let (a, key) = founded(&server);
    let b = paired(&server, &a, "Handy");
    settle(&[&a, &b]);
    b.sync(); // B has now seen the registry with two devices at least twice

    // A third device joins and writes, right after A wrote: B's next pull page holds a known sender first,
    // then one its registry (fetched a moment too early) does not list.
    a.client("Von", "Bekannt", json!({}));
    a.sync();
    let c = Device::new();
    c.call("recover", json!({"server_url": server.url, "recovery_key": key, "passphrase": PASSPHRASE, "device_label": "Tablet"}));
    c.client("Von", "Unbekannt", json!({}));
    c.sync();

    b.wire.stale_registry.store(true, Ordering::SeqCst);
    let status = b.call("sync_now", json!({}));
    assert_eq!(status["state"], "idle", "the round recovers by itself: {status}");
    assert!(!b.wire.stale_registry.load(Ordering::SeqCst), "the stale answer was really used");
    b.sync();
    settle(&[&a, &b, &c]);
    assert_eq!(everything(&a), everything(&b));
    assert_eq!(everything(&b), everything(&c));
    assert_eq!(b.list("client").len(), 2);
}

#[test]
fn a_server_that_went_back_in_time_is_a_sync_error() {
    let server = spawn_test_server();
    let (a, _) = founded(&server);
    a.client("Nina", "Muster", json!({}));
    a.sync();
    let before = everything(&a);
    a.wire.rewind.store(true, Ordering::SeqCst);
    let status = a.call("sync_now", json!({}));
    assert_eq!(status["state"], "error", "{status}");
    assert!(status["error"].as_str().unwrap().contains("älteren Stand"), "{status}");
    assert_eq!(everything(&a), before);
    a.wire.rewind.store(false, Ordering::SeqCst);
    a.sync();
}

#[test]
fn a_recovery_that_was_cut_off_continues_with_the_same_device() {
    let server = spawn_test_server();
    let (a, key) = founded(&server);
    a.client("Nina", "Muster", json!({}));
    a.sync();
    let recover = |d: &Device, passphrase: &str| d.try_call("recover", json!({"server_url": server.url, "recovery_key": key, "passphrase": passphrase, "device_label": "Tablet"}));

    // The server registered the device, but the answer never arrived (or the app crashed right there).
    let mut c = Device::new();
    c.wire.lose_append_answer.store(true, Ordering::SeqCst);
    assert_eq!(recover(&c, PASSPHRASE).unwrap_err().code, "offline");
    assert_eq!(c.call("app_state", json!({}))["stage"], "new");
    assert!(c.data_dir().join("vault.json").exists(), "the device keys were stored before the server heard of them");
    c.restart();
    assert_eq!(c.call("app_state", json!({}))["stage"], "new");
    let state = recover(&c, PASSPHRASE).unwrap();
    assert_eq!((state["stage"].as_str(), state["practice_name"].as_str()), (Some("unlocked"), Some("Praxis Muster")));
    settle(&[&a, &c]);
    assert_eq!(a.call("devices", json!({})).as_array().unwrap().len(), 2, "one device for the recovery, not one per attempt");
    assert_eq!(everything(&a), everything(&c));

    // Cut off before the server was reached: the retry also ends with exactly one more device.
    let d = Device::new();
    d.wire.offline.store(true, Ordering::SeqCst);
    assert_eq!(recover(&d, PASSPHRASE).unwrap_err().code, "offline");
    d.wire.offline.store(false, Ordering::SeqCst);
    recover(&d, PASSPHRASE).unwrap();
    settle(&[&a, &c, &d]);
    assert_eq!(a.call("devices", json!({})).as_array().unwrap().len(), 3);
    assert_eq!(everything(&a), everything(&d));
}

#[test]
fn a_new_practice_needs_an_access_code_but_joining_devices_do_not() {
    let server = easyprax_sync::spawn_test_server_with(easyprax_sync::Config { access_codes: true, ..easyprax_sync::Config::in_memory() });
    let code = server.state.new_access_codes(1).unwrap().remove(0);
    let a = Device::new();
    let recovery_key = a.setup("Praxis Muster", "Laptop Praxis");
    a.client("Nina", "Muster", json!({}));
    // without a code, or a wrong one: a clear message, the practice stays local and usable
    assert_eq!(a.code("sync_configure", json!({"server_url": server.url})), "access_code");
    let wrong = easyprax_proto::codes::new_access_code();
    assert_eq!(a.code("sync_configure", json!({"server_url": server.url, "access_code": wrong.as_str()})), "access_code");
    assert_eq!(a.call("sync_status", json!({}))["state"], "off");
    assert_eq!(a.list("client").len(), 1);
    // the right one (as typed: lower case, spaces)
    let typed = code.to_lowercase().replace('-', " ");
    assert_eq!(a.call("sync_configure", json!({"server_url": server.url, "access_code": typed}))["state"], "idle");
    // once registered, switching sync off and on again needs no code
    assert_eq!(a.call("sync_configure", json!({"server_url": ""}))["state"], "off");
    assert_eq!(a.call("sync_configure", json!({"server_url": server.url}))["state"], "idle");
    // the code is used up: another new practice cannot take it
    let other = Device::new();
    other.setup("Andere Praxis", "Laptop");
    assert_eq!(other.code("sync_configure", json!({"server_url": server.url, "access_code": code})), "access_code");
    // pairing and recovery need none
    let b = paired(&server, &a, "Handy");
    settle(&[&a, &b]);
    assert_eq!(b.list("client").len(), 1);
    let c = Device::new();
    let state = c.call("recover", json!({"server_url": server.url, "recovery_key": recovery_key, "passphrase": PASSPHRASE, "device_label": "Tablet"}));
    assert_eq!(state["stage"], "unlocked");
}
