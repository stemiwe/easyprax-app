//! "Daten vernichten" through `dispatch`: who is due, what goes and what stays, on this device's disk and on another
//! device that was offline. All names and data are made up.

mod common;

use std::sync::atomic::Ordering;

use common::{assert_shape, files, pair, Device, PASSPHRASE};
use easyprax_sync::spawn_test_server;
use serde_json::{json, Value};

fn get(d: &Device, rtype: &str, id: &str) -> Value {
    d.call("get", json!({"type": rtype, "id": id}))
}

fn save_id(d: &Device, rtype: &str, fields: Value) -> String {
    d.save(rtype, None, fields)["id"].as_str().unwrap().to_string()
}

fn destroy(d: &Device, client: &str) -> Value {
    d.call("client_destroy", json!({"client_id": client, "confirm": "VERNICHTEN"}))
}

fn today() -> String {
    Device::today()
}

fn years_ago(years: i64) -> String {
    let today = today();
    let day = if &today[5..] == "02-29" { "02-28" } else { &today[5..] };
    format!("{:04}-{day}", today[..4].parse::<i64>().unwrap() - years)
}

#[test]
fn due_ten_years_after_the_last_session() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let over = |id: &str| {
        let client = get(&d, "client", id);
        assert_shape("Client", &client);
        (client["retention_over"].as_bool().unwrap(), client["last_date"].clone())
    };
    let nina = d.client("Nina", "Muster", json!({"started_on": "2001-01-01"}));
    assert_eq!(over(&nina), (false, Value::Null), "no session, no invoice: no date to count from");
    d.save("invoice", None, json!({"client_id": nina, "date": "2010-01-01"}));
    assert_eq!(over(&nina), (true, json!("2010-01-01")), "without sessions the last invoice counts");
    let old = save_id(&d, "session", json!({"client_id": nina, "date": years_ago(10)}));
    assert_eq!(over(&nina), (true, json!(years_ago(10))));
    let young = save_id(&d, "session", json!({"client_id": nina, "date": years_ago(9)}));
    assert_eq!(over(&nina), (false, json!(years_ago(9))));
    let args = json!({"client_id": nina, "confirm": "VERNICHTEN"});
    assert_eq!(d.code("client_destroy", args.clone()), "retention");
    d.call("remove", json!({"type": "session", "id": young}));
    assert_eq!(d.code("client_destroy", json!({"client_id": nina, "confirm": "ja"})), "invalid");
    assert_eq!(get(&d, "session", &old)["client_id"], json!(nina));
    let newer = save_id(&d, "invoice", json!({"client_id": nina, "date": years_ago(9)}));
    assert_eq!(over(&nina), (false, json!(years_ago(10))), "a newer invoice keeps the record");
    assert_eq!(d.code("client_destroy", args.clone()), "retention");
    d.call("remove", json!({"type": "invoice", "id": newer}));
    assert_shape("DestroyResult", &d.call("client_destroy", args.clone()));
    assert_eq!(d.code("client_destroy", args), "not_found");
}

#[test]
fn everything_about_the_person_goes_and_the_accounts_stay() {
    let mut d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.smtp();
    let nina = d.client("Nina", "Geheim", json!({"email": "nina@example.at", "svnr": "1234", "diagnosis": "F32.1"}));
    let paul = d.client("Paul", "Beispiel", json!({}));
    let put = |name: &str| d.call("blob_put", json!({"name": name, "mime": "text/plain", "data": "aGFsbG8=", "purpose": "file"}));
    let (taken_off, kept, pauls) = (put("alt.txt"), put("neu.txt"), put("paul.txt"));
    d.save("client", Some(&nina), json!({"files": [taken_off]}));
    d.save("client", Some(&nina), json!({"files": [kept]}));
    d.save("client", Some(&paul), json!({"files": [pauls]}));
    let session = save_id(&d, "session", json!({"client_id": nina, "date": "2011-05-05", "minutes": 50}));
    let _appt = save_id(&d, "appointment", json!({"client_id": nina, "date": "2011-05-05", "start_time": "10:00", "minutes": 50}));
    let (one, two) = (
        save_id(&d, "invoice", json!({"client_id": nina, "session_id": session, "remarks": "privat", "extra_text": "für Nina"})),
        save_id(&d, "invoice", json!({"client_id": nina, "date": "2011-05-06", "payment_method": "U"})),
    );
    d.call("invoice_finalize", json!({"id": one}));
    d.call("invoice_edit", json!({"id": one, "fields": {"amount": "80.00"}}));
    d.call("invoice_send", json!({"id": one}));
    d.call("invoice_finalize", json!({"id": two}));
    d.call("invoice_set_paid", json!({"id": two, "paid_on": "2011-06-01"}));
    let draft = save_id(&d, "invoice", json!({"client_id": nina, "date": "2011-05-07"}));
    let pauls_invoice = save_id(&d, "invoice", json!({"client_id": paul}));
    d.call("invoice_finalize", json!({"id": pauls_invoice}));
    let supervision = save_id(&d, "supervision", json!({"supervisor": "Ada Vorlage", "date": "2011-05-08", "session_id": session}));
    let before = (get(&d, "invoice", &one), get(&d, "invoice", &two));
    let on_disk = |d: &Device| files(&d.data_dir().join("blobs")).len();
    assert_eq!(on_disk(&d), 3 + 4, "attachments, and the PDFs of three invoices, one in two versions");

    let done = destroy(&d, &nina);
    assert_eq!(done, json!({"sessions": 1, "invoices": 2, "drafts": 1, "mail_log": 1}));
    assert_eq!(d.list("client").iter().map(|c| c["id"].clone()).collect::<Vec<_>>(), [json!(paul)]);
    assert!(d.list("session").is_empty() && d.list("mail_log").is_empty() && d.list("appointment").is_empty());
    assert_eq!(d.code("get", json!({"type": "invoice", "id": draft})), "not_found");
    let s = get(&d, "supervision", &supervision);
    assert_eq!((s["supervisor"].as_str(), s["session_id"].clone(), s["client_name"].clone()), (Some("Ada Vorlage"), Value::Null, Value::Null));

    for (id, old) in [(&one, &before.0), (&two, &before.1)] {
        let new = get(&d, "invoice", id);
        assert_shape("Invoice", &new);
        for same in ["number", "date", "kind", "units", "amount", "payment_method", "due_on", "paid_on", "last_paid_on", "finalized_at", "sent_at", "service", "status"] {
            assert_eq!(new[same], old[same], "{same}");
        }
        assert_eq!((new["anonymized"].clone(), new["client_name"].as_str(), new["client_id"].as_str()), (json!(true), Some("anonymisiert"), Some("")));
        assert_eq!((new["remarks"].as_str(), new["sent_to"].as_str(), new["session_id"].clone(), new["extra_text"].clone(), new["versions"].clone()), (Some(""), Some(""), Value::Null, Value::Null, json!([])));
        for (cmd, args) in [
            ("invoice_pdf", json!({"id": id})),
            ("invoice_mail_preview", json!({"id": id})),
            ("invoice_send", json!({"id": id, "again": true})),
            ("invoice_edit", json!({"id": id, "fields": {}})),
            ("save", json!({"type": "invoice", "id": id, "fields": {"remarks": "x"}})),
            ("invoice_export", json!({"id": id, "path": "/tmp/x.pdf", "encrypted": false})),
        ] {
            assert_eq!(d.code(cmd, args), "anonymized", "{cmd}");
        }
    }
    let next = save_id(&d, "invoice", json!({"client_id": paul, "date": "2011-07-01"}));
    assert_eq!(get(&d, "invoice", &next)["provisional_number"], 2011003, "the numbers stay taken");
    // The PDFs of the person and the attachment are gone from the disk, also after a restart. The attachment taken
    // off before was uploaded just now, so it stays until it is a day old.
    assert_eq!(on_disk(&d), 2 + 1);
    d.restart();
    d.call("unlock", json!({"passphrase": PASSPHRASE}));
    assert_eq!(on_disk(&d), 2 + 1);
    assert!(d.call("invoice_pdf", json!({"id": pauls_invoice}))["pdf"].as_str().unwrap().len() > 1000);
    // Sync set up later sends nothing of the person either (the outbox held everything until now).
    let server = spawn_test_server();
    d.call("sync_configure", json!({"server_url": server.url}));
    let b = pair(&server, &d);
    assert_eq!(b.list("client").len(), 1);
    assert_eq!(b.list("invoice"), d.list("invoice"));
}

#[test]
fn another_device_that_was_offline_brings_nothing_back() {
    let server = spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Muster", "Laptop");
    a.smtp();
    a.call("sync_configure", json!({"server_url": server.url}));
    let nina = a.client("Nina", "Geheim", json!({"email": "nina@example.at"}));
    let session = save_id(&a, "session", json!({"client_id": nina, "date": "2011-05-05"}));
    let inv = save_id(&a, "invoice", json!({"client_id": nina, "session_id": session}));
    a.call("invoice_finalize", json!({"id": inv}));
    let b = pair(&server, &a);
    b.call("invoice_pdf", json!({"id": inv}));
    let offline = |d: &Device, off: bool| d.wire.offline.store(off, Ordering::SeqCst);

    // Not without the state of all devices.
    offline(&a, true);
    assert_eq!(a.code("client_destroy", json!({"client_id": nina, "confirm": "VERNICHTEN"})), "offline");
    assert_eq!(a.list("client").len(), 1);
    offline(&a, false);

    offline(&b, true);
    destroy(&a, &nina);
    b.save("client", Some(&nina), json!({"phone": "+43 1 111"}));
    b.save("session", Some(&session), json!({"minutes": 50}));
    b.save("session", None, json!({"client_id": nina, "date": "2026-01-01"}));
    b.save("appointment", None, json!({"client_id": nina, "date": "2026-01-02", "start_time": "10:00", "minutes": 50}));
    b.call("invoice_edit", json!({"id": inv, "fields": {"remarks": "spät"}}));
    b.call("invoice_send", json!({"id": inv}));
    b.call("invoice_set_paid", json!({"id": inv, "paid_on": "2026-01-02"}));
    b.save("invoice", None, json!({"client_id": nina}));
    offline(&b, false);
    for _ in 0..2 {
        b.sync();
        a.sync();
    }
    for d in [&a, &b] {
        assert!(d.list("client").is_empty() && d.list("session").is_empty() && d.list("mail_log").is_empty() && d.list("appointment").is_empty());
        assert_eq!(d.list("invoice").len(), 1);
        assert!(files(&d.data_dir().join("blobs")).is_empty());
    }
    let kept = get(&a, "invoice", &inv);
    assert_eq!(kept, get(&b, "invoice", &inv));
    assert_eq!((kept["anonymized"].clone(), kept["paid_on"].as_str(), kept["remarks"].as_str()), (json!(true), Some("2026-01-02"), Some("")));
    // A device that joins later replays the whole log and ends up with the same.
    let c = pair(&server, &a);
    assert_eq!((c.list("client").len(), c.list("invoice")), (0, a.list("invoice")));
}
