//! Two devices syncing through a deployed sync server (made-up data). Ignored by default; run with
//!   EASYPRAX_REMOTE_SYNC=https://sync.easyprax.at EASYPRAX_REMOTE_ACCESS_CODE=<code from new-code> cargo test -p easyprax-core --test remote_server -- --ignored --nocapture
//! It prints the test practice's id: delete it afterwards on the server with
//!   ssh meet /opt/easyprax-sync/server/purge-practice <id>

mod common;

use common::{Device, PASSPHRASE};
use serde_json::{json, Value};

const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAADUlEQVR4nGP4zwAE/wEHAAH/4iOeWQAAAABJRU5ErkJggg==";

fn settle(devices: &[&Device]) {
    for _ in 0..2 {
        for d in devices {
            d.sync();
        }
    }
}

fn clients(d: &Device) -> Vec<Value> {
    let mut all: Vec<Value> = d.list("client").into_iter().map(|c| json!([c["id"], c["first_name"], c["last_name"], c["city"]])).collect();
    all.sort_by_key(|c| c.to_string());
    all
}

#[test]
#[ignore = "needs a deployed server: EASYPRAX_REMOTE_SYNC=<url>"]
fn two_devices_sync_through_the_deployed_server() {
    let url = std::env::var("EASYPRAX_REMOTE_SYNC").expect("set EASYPRAX_REMOTE_SYNC");

    // ---- A: new practice, connected to the server ----
    let a = Device::new();
    let info = a.call("setup_begin", json!({"practice_name": "Testpraxis Fernserver", "passphrase": PASSPHRASE, "device_label": "Test A"}));
    let practice_id = info["practice_id"].as_str().unwrap().to_string();
    println!("test practice id: {practice_id}");
    let groups: Vec<String> = info["groups"].as_array().unwrap().iter().map(|g| g.as_str().unwrap().to_string()).collect();
    let mut answers = serde_json::Map::new();
    for index in info["confirm"].as_array().unwrap() {
        let index = index.as_u64().unwrap() as usize;
        answers.insert(index.to_string(), json!(groups[index]));
    }
    assert_eq!(a.call("setup_confirm", json!({ "answers": answers }))["stage"], "unlocked");
    let nina = a.client("Erika", "Testfrau", json!({"city": "Wien"}));
    let logo = a.call("blob_put", json!({"name": "logo.png", "mime": "image/png", "data": TINY_PNG_B64}));
    a.save("practice", None, json!({"logo": logo, "default_fee": "90.00"}));
    let code = std::env::var("EASYPRAX_REMOTE_ACCESS_CODE").unwrap_or_default();
    let status = a.call("sync_configure", json!({"server_url": url, "access_code": code}));
    assert_eq!(status["state"], "idle", "{status}");

    // an invoice number needs the server (exclusive push)
    let draft = a.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    let first = a.call("invoice_finalize", json!({"id": draft}));
    assert!(first["number"].as_i64().unwrap() > 0);
    a.sync();

    // ---- B joins with the pairing code ----
    let offer = a.call("pairing_start", json!({}));
    let b = Device::new();
    let joined = b.call("pairing_join", json!({"server_url": url, "code": offer["code"], "passphrase": PASSPHRASE, "device_label": "Test B"}));
    assert_eq!(joined["state"], "confirm");
    assert_eq!(a.call("pairing_state", json!({}))["check_number"], joined["check_number"]);
    assert_eq!(a.call("pairing_confirm", json!({"accept": true}))["state"], "done");
    assert_eq!(b.call("pairing_state", json!({}))["state"], "done");
    settle(&[&a, &b]);
    assert_eq!(clients(&a), clients(&b));
    let on_b = b.call("blob_get", json!({"id": logo["id"]}));
    assert_eq!(on_b["data"].as_str().unwrap().trim_end_matches('='), TINY_PNG_B64.trim_end_matches('='));
    assert_eq!(b.call("invoice_pdf", json!({"id": first["id"]})), a.call("invoice_pdf", json!({"id": first["id"]})));

    // ---- both edit, both see both ----
    b.client("Max", "Testmann", json!({"gender": "M"}));
    a.save("client", Some(&nina), json!({"city": "Graz"}));
    settle(&[&a, &b]);
    assert_eq!(clients(&a), clients(&b));
    assert_eq!(clients(&a).len(), 2);
    assert_eq!(a.call("get", json!({"type": "client", "id": nina}))["city"], "Graz");
    assert_eq!(b.call("sync_status", json!({}))["devices"], 2);
    println!("ok: two devices in sync through {url}; delete practice {practice_id} on the server");
}
