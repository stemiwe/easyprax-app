//! Editing a final invoice through `dispatch`: a new PDF each time, every earlier one kept, refused once it was sent,
//! and the same outcome on two devices that edit or send at the same time. All names and data are made up.

mod common;

use std::sync::atomic::Ordering;

use common::{assert_shape, pair, Device};
use easyprax_sync::spawn_test_server;
use serde_json::{json, Value};

fn invoice(d: &Device, id: &str) -> Value {
    d.call("get", json!({"type": "invoice", "id": id}))
}

fn pdf(d: &Device, id: &str) -> Value {
    d.call("invoice_pdf", json!({"id": id}))["pdf"].clone()
}

fn final_invoice(d: &Device, client: &str) -> String {
    let id = d.save("invoice", None, json!({"client_id": client, "date": "2026-03-05"}))["id"].as_str().unwrap().to_string();
    d.call("invoice_finalize", json!({"id": id}));
    id
}

#[test]
fn every_version_keeps_its_pdf_and_number() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.smtp();
    let nina = d.client("Nina", "Muster", json!({"email": "nina@example.at"}));
    let paul = d.client("Paul", "Beispiel", json!({}));
    let id = final_invoice(&d, &nina);
    let before = invoice(&d, &id);
    assert_eq!((before["versions"].clone(), before["edited_at"].clone()), (json!([]), Value::Null));
    let first_pdf = pdf(&d, &id);
    assert_eq!(d.code("save", json!({"type": "invoice", "id": id, "fields": {"amount": "80.00"}})), "invoice_locked", "only the command that keeps the PDF");

    let edited = d.call("invoice_edit", json!({"id": id, "fields": {"amount": "80.00", "remarks": "Tippfehler", "number": 5, "paid_on": "2026-03-06"}}));
    assert_shape("Invoice", &edited);
    assert_eq!((edited["amount"].as_str(), edited["remarks"].as_str(), &edited["number"], &edited["finalized_at"]), (Some("80.00"), Some("Tippfehler"), &before["number"], &before["finalized_at"]));
    assert!(edited["paid_on"].is_null() && edited["edited_at"].is_string());
    let second_pdf = pdf(&d, &id);
    assert_ne!(first_pdf, second_pdf);
    // The client's data may have been the mistake: an edit without changed fields makes a new PDF too.
    d.save("client", Some(&nina), json!({"last_name": "Musterfrau"}));
    let edited = d.call("invoice_edit", json!({"id": id, "fields": {}}));
    let versions = edited["versions"].as_array().unwrap();
    versions.iter().for_each(|v| assert_shape("InvoiceVersion", v));
    assert_eq!(versions.iter().map(|v| v["current"].as_bool().unwrap()).collect::<Vec<_>>(), [false, false, true]);
    for (version, expected) in versions.iter().zip([first_pdf, second_pdf, pdf(&d, &id)]) {
        assert_eq!(d.call("blob_get", json!({"id": version["id"]}))["data"], expected);
    }

    // What an edit may not do.
    for fields in [json!({"client_id": paul}), json!({"date": "2025-12-31"}), json!({"date": "x"}), json!({"units": 0})] {
        assert_eq!(d.code("invoice_edit", json!({"id": id, "fields": fields})), "invalid", "{fields}");
    }
    let draft = d.save("invoice", None, json!({"client_id": nina}))["id"].clone();
    assert_eq!(d.code("invoice_edit", json!({"id": draft, "fields": {}})), "invalid");
    assert_eq!(invoice(&d, &id)["versions"].as_array().unwrap().len(), 3);

    // Paid and open again as before; a failed sending doesn't lock it, a sent one does.
    assert_eq!(d.call("invoice_set_paid", json!({"id": id, "paid_on": "2026-03-07"}))["status"], "bezahlt");
    d.mailer.fail.store(true, Ordering::SeqCst);
    assert_eq!(d.code("invoice_send", json!({"id": id})), "smtp_failed");
    assert_eq!(invoice(&d, &id)["not_sent"], true);
    let edited = d.call("invoice_edit", json!({"id": id, "fields": {"amount": "85.00"}}));
    assert_eq!((edited["paid_on"].as_str(), edited["versions"].as_array().unwrap().len()), (Some("2026-03-07"), 4));
    d.mailer.fail.store(false, Ordering::SeqCst);
    let sent = d.call("invoice_send", json!({"id": id}));
    assert_eq!(sent["versions"].as_array().unwrap().iter().map(|v| v["sent"].as_bool().unwrap()).collect::<Vec<_>>(), [false, false, false, true]);
    assert_eq!(d.code("invoice_edit", json!({"id": id, "fields": {"amount": "1.00"}})), "already_sent");

    // Handed to the mail program counts as sent as well.
    d.host.mail_program.store(true, Ordering::SeqCst);
    let other = final_invoice(&d, &nina);
    d.call("invoice_mail_open", json!({"id": other}));
    assert_eq!(d.code("invoice_edit", json!({"id": other, "fields": {}})), "already_sent");
}

#[test]
fn two_devices_agree_and_a_sent_invoice_wins() {
    let server = spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Muster", "Laptop");
    a.smtp();
    a.call("sync_configure", json!({"server_url": server.url}));
    let nina = a.client("Nina", "Muster", json!({"email": "nina@example.at"}));
    let (edited, sent_there, sent_here) = (final_invoice(&a, &nina), final_invoice(&a, &nina), final_invoice(&a, &nina));
    let b = pair(&server, &a);
    let settle = || (0..2).for_each(|_| {
        a.sync();
        b.sync();
    });
    let edit = |d: &Device, id: &str, amount: &str| d.call("invoice_edit", json!({"id": id, "fields": {"amount": amount}}));
    let offline = |d: &Device, off: bool| d.wire.offline.store(off, Ordering::SeqCst);

    // A device that is online hears of the other's edit before its own one.
    edit(&a, &edited, "80.00");
    a.sync();
    assert_eq!(edit(&b, &edited, "75.00")["versions"].as_array().unwrap().len(), 3);
    b.sync();

    pdf(&b, &sent_here); // B has the file before it goes offline
    offline(&b, true);
    edit(&a, &edited, "70.00");
    edit(&b, &edited, "60.00");
    // B edits (later) while A sends the original.
    a.call("invoice_send", json!({"id": sent_there}));
    let on_b = edit(&b, &sent_there, "10.00");
    assert_eq!(on_b["amount"], "10.00", "B can't know yet");
    // B sends the original while A has a newer version B doesn't know.
    edit(&a, &sent_here, "20.00");
    b.call("invoice_send", json!({"id": sent_here}));
    offline(&b, false);
    settle();

    for id in [&edited, &sent_there, &sent_here] {
        assert_eq!(invoice(&a, id), invoice(&b, id));
        assert_eq!(pdf(&a, id), pdf(&b, id));
        for version in invoice(&a, id)["versions"].as_array().unwrap() {
            let get = |d: &Device| d.call("blob_get", json!({"id": version["id"]}));
            assert_eq!(get(&a), get(&b), "every PDF is on both devices");
        }
    }
    let count = |id: &str| invoice(&a, id)["versions"].as_array().unwrap().len();
    assert_eq!((invoice(&a, &edited)["amount"].as_str(), count(&edited)), (Some("60.00"), 5), "the later edit counts, all PDFs stay");
    let there = invoice(&b, &sent_there);
    assert_eq!((there["amount"].as_str(), count(&sent_there)), (Some("90.00"), 2), "what was sent wins over the later edit");
    assert_eq!((there["versions"][1]["late"].clone(), there["versions"][0]["sent"].clone()), (json!(true), json!(true)));
    let here = invoice(&a, &sent_here);
    assert_eq!((here["amount"].as_str(), count(&sent_here)), (Some("90.00"), 2), "also over an earlier one the sender didn't know");
    assert_eq!(a.code("invoice_edit", json!({"id": sent_there, "fields": {}})), "already_sent");
}
