//! End-to-end tests for server-side compaction (GDPR Art. 17) across 3 devices + recovery:
//! - Device A creates 2 clients (with attachments + finalized invoice PDFs) and syncs
//! - Device B (caught up) and Device C (later offline/lagging) pair & sync
//! - Device A destroys client 1 and calls `sync_compact`
//! - Caught-up Device B syncs seamlessly and pushes a post-compaction edit
//! - Offline lagging Device C wakes up, resets via admin-signed compacted snapshot, sees client 1 gone & client 2 intact
//! - Brand-new Device D recovers with recovery key and sees client 2 + its PDF intact and zero trace of client 1.

mod common;

use std::sync::atomic::Ordering;

use common::{contains, files, pair, Device, PASSPHRASE};
use easyprax_sync::spawn_test_server;
use serde_json::{json, Value};

fn get(d: &Device, rtype: &str, id: &str) -> Value {
    d.call("get", json!({"type": rtype, "id": id}))
}

fn save_id(d: &Device, rtype: &str, fields: Value) -> String {
    d.save(rtype, None, fields)["id"].as_str().unwrap().to_string()
}

#[test]
fn compaction_erases_destroyed_client_across_caught_up_lagging_and_recovered_devices() {
    let server = spawn_test_server();

    // ---- Device A: setup, sync, 2 clients (each with attachment + finalized invoice PDF) ----
    let a = Device::new();
    let recovery_key = a.setup("Praxis Muster", "Laptop Praxis");
    a.smtp();
    a.call("sync_configure", json!({"server_url": server.url}));

    let c1 = a.client("Nina", "Vernichtbar", json!({"email": "nina@example.at", "svnr": "1111"}));
    let c2 = a.client("Paul", "Bleibend", json!({"email": "paul@example.at", "svnr": "2222"}));

    let att1 = a.call("blob_put", json!({"name": "nina.txt", "mime": "text/plain", "data": "TmluYSBHZWhlaW0=", "purpose": "file"}));
    let att2 = a.call("blob_put", json!({"name": "paul.txt", "mime": "text/plain", "data": "UGF1bCBBa3Rpdg==", "purpose": "file"}));
    a.save("client", Some(&c1), json!({"files": [att1]}));
    a.save("client", Some(&c2), json!({"files": [att2]}));

    let s1 = save_id(&a, "session", json!({"client_id": c1, "date": "2011-05-05", "minutes": 50}));
    let s2 = save_id(&a, "session", json!({"client_id": c2, "date": "2026-06-01", "minutes": 50}));

    let inv1 = save_id(&a, "invoice", json!({"client_id": c1, "session_id": s1}));
    a.call("invoice_finalize", json!({"id": inv1}));
    let inv2 = save_id(&a, "invoice", json!({"client_id": c2, "session_id": s2}));
    a.call("invoice_finalize", json!({"id": inv2}));
    a.sync();

    // ---- Device B (stays caught up) and Device C (goes offline before destroy & compact) ----
    let b = pair(&server, &a);
    let c = pair(&server, &a);
    // Have B and C fetch both PDFs so they are cached locally before compaction.
    assert!(b.call("invoice_pdf", json!({"id": inv1}))["pdf"].as_str().unwrap().len() > 500);
    assert!(b.call("invoice_pdf", json!({"id": inv2}))["pdf"].as_str().unwrap().len() > 500);
    assert!(c.call("invoice_pdf", json!({"id": inv1}))["pdf"].as_str().unwrap().len() > 500);
    assert!(c.call("invoice_pdf", json!({"id": inv2}))["pdf"].as_str().unwrap().len() > 500);
    a.sync();
    b.sync();
    c.sync();

    // Device C goes offline now (lagging behind what follows).
    c.wire.offline.store(true, Ordering::SeqCst);

    // ---- Device A destroys client 1 and syncs -> Device B catches up to pre-compact head ----
    a.call("client_destroy", json!({"client_id": c1, "confirm": "VERNICHTEN"}));
    a.sync();
    b.sync();
    assert_eq!(b.list("client").len(), 1);
    assert_eq!(b.list("client")[0]["id"], json!(c2));

    // ---- Device A runs server-side compaction (GDPR Art. 17) ----
    let compact = a.call("sync_compact", json!({}));
    assert!(compact["dropped_envelopes"].as_u64().unwrap() >= 1, "expected dropped envelopes: {compact}");
    assert!(compact["dropped_blobs"].as_u64().unwrap() >= 2, "expected client 1 PDF + attachment dropped: {compact}");
    assert!(compact["seq"].as_u64().unwrap() >= 2);

    // ---- Caught-up Device B syncs seamlessly and pushes a post-compaction edit ----
    b.sync();
    b.save("client", Some(&c2), json!({"phone": "+43 660 123456"}));
    b.sync();
    a.sync();
    assert_eq!(get(&a, "client", &c2)["phone"], json!("+43 660 123456"));
    assert!(b.call("invoice_pdf", json!({"id": inv2}))["pdf"].as_str().unwrap().len() > 500);

    // ---- Offline lagging Device C wakes up and syncs via compacted snapshot ----
    c.wire.offline.store(false, Ordering::SeqCst);
    c.sync();

    assert_eq!(c.list("client").len(), 1);
    assert_eq!(c.list("client")[0]["id"], json!(c2));
    assert_eq!(get(&c, "client", &c2)["phone"], json!("+43 660 123456"));
    assert_eq!(c.code("get", json!({"type": "client", "id": c1})), "not_found");
    assert_eq!(c.list("session").len(), 1);
    assert_eq!(c.list("session")[0]["id"], json!(s2));

    // Client 1's invoice is anonymized; Client 2's invoice + PDF + attachment remain intact.
    let c_inv1 = get(&c, "invoice", &inv1);
    assert_eq!(c_inv1["anonymized"], json!(true));
    assert_eq!(c_inv1["client_id"], json!(""));
    assert_eq!(c.code("invoice_pdf", json!({"id": inv1})), "anonymized");
    assert!(c.call("invoice_pdf", json!({"id": inv2}))["pdf"].as_str().unwrap().len() > 500);
    let att2_id = att2["id"].as_str().unwrap();
    assert_eq!(c.call("blob_get", json!({"id": att2_id}))["data"], json!("UGF1bCBBa3Rpdg=="));
    // Client 1's old local blob file was cleaned up from C's disk too (only Paul's PDF + Paul's attachment remain).
    assert_eq!(files(&c.data_dir().join("blobs")).len(), 2);

    // ---- Brand-new Device D recovers with recovery key ----
    let d = Device::new();
    let recovered = d.call(
        "recover",
        json!({
            "server_url": server.url,
            "recovery_key": recovery_key,
            "passphrase": PASSPHRASE,
            "device_label": "Wiederhergestellt",
        }),
    );
    assert_eq!(recovered["stage"], "unlocked");
    d.sync();

    assert_eq!(d.list("client").len(), 1);
    assert_eq!(d.list("client")[0]["id"], json!(c2));
    assert_eq!(get(&d, "client", &c2)["phone"], json!("+43 660 123456"));
    assert_eq!(d.list("session").len(), 1);
    assert_eq!(d.list("session")[0]["id"], json!(s2));
    assert_eq!(d.code("get", json!({"type": "client", "id": c1})), "not_found");

    let d_inv1 = get(&d, "invoice", &inv1);
    assert_eq!(d_inv1["anonymized"], json!(true));
    assert_eq!(d_inv1["client_id"], json!(""));
    assert!(d.call("invoice_pdf", json!({"id": inv2}))["pdf"].as_str().unwrap().len() > 500);
    assert_eq!(d.call("blob_get", json!({"id": att2_id}))["data"], json!("UGF1bCBBa3Rpdg=="));

    // Zero trace of client 1's plaintext name on Device D's disk.
    for (path, bytes) in files(&d.data_dir()) {
        assert!(!contains(&bytes, b"Vernichtbar"), "unexpected client 1 trace in {}", path.display());
    }
}
