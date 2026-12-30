//! Zeitbestätigung of a session, the medical confirmation of a client and the "Informationen für Klient:in" mail
//! (Stefan 2026-12-08). All names and data are made up.

mod common;

use std::io::{Cursor, Read};

use base64::Engine;
use common::{assert_shape, Device, PASSPHRASE};
use easyprax_sync::spawn_test_server;
use serde_json::{json, Value};

const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAADUlEQVR4nGP4zwAE/wEHAAH/4iOeWQAAAABJRU5ErkJggg==";

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

fn unb64(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(text).unwrap()
}

fn pdf_text(pdf: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn upload(d: &Device, name: &str) -> Value {
    d.call("blob_put", json!({"name": name, "mime": "application/pdf", "data": base64::engine::general_purpose::STANDARD.encode(b"%PDF-1.4 Befund"), "purpose": "file"}))
}

#[test]
fn time_confirmation_is_a_pdf_attached_to_the_session() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let logo = d.call("blob_put", json!({"name": "logo.png", "mime": "image/png", "data": TINY_PNG_B64}));
    d.save("practice", None, json!({"letterhead": "Mag. Maria Muster\nPsychotherapeutin", "signature": {"id": logo["id"]}, "logo": {"id": logo["id"]}}));
    let nina = d.client("Nina", "Muster", json!({"diagnosis": "F32.1"}));
    let s = d.save("session", None, json!({"client_id": nina, "date": "2026-11-12", "minutes": 50}));
    let old = upload(&d, "alt.pdf");
    d.save("session", Some(&id(&s)), json!({"files": [{"id": old["id"]}]}));

    assert_eq!(d.code("session_time_confirmation", json!({"session_id": id(&s), "start": "25:00"})), "invalid");
    let made = d.call("session_time_confirmation", json!({"session_id": id(&s), "start": "10:00"}));
    assert_shape("Session", &made["session"]);
    assert_shape("BlobRef", &made["file"]);
    let files = made["session"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "the old file stays");
    assert_eq!(files[1]["name"], "Zeitbestätigung-2026-11-12.pdf");
    assert_eq!(files[1]["mime"], "application/pdf");

    let stored = d.call("blob_get", json!({"id": files[1]["id"]}));
    let pdf = unb64(stored["data"].as_str().unwrap());
    assert_eq!(unb64(made["pdf"].as_str().unwrap()), pdf);
    let text = pdf_text(&pdf);
    for part in ["Mag. Maria Muster", "Zeitbestätigung", "Frau Nina Muster am 12.11.2026 von 10:00 bis 10:50 Uhr einen Termin"] {
        assert!(text.contains(part), "missing {part:?} in {text}");
    }
    assert!(!text.contains("F32"), "never a diagnosis: {text}");

    // without a start: the length
    let again = d.call("session_time_confirmation", json!({"session_id": id(&s)}));
    assert_eq!(again["session"]["files"].as_array().unwrap().len(), 3);
    assert!(pdf_text(&unb64(again["pdf"].as_str().unwrap())).contains("am 12.11.2026 einen Termin (Dauer: 50 Minuten)"));
    assert_eq!(d.code("session_time_confirmation", json!({"session_id": "0190a0a0-0000-7000-8000-000000000000"})), "not_found");
}

#[test]
fn medical_confirmation_uploaded_or_seen() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let nina = d.client("Nina", "Muster", json!({}));
    let c = d.call("get", json!({"type": "client", "id": nina}));
    assert_shape("Client", &c);
    assert_eq!((c["medical"].as_bool(), c["medical_seen"].as_bool(), c["medical_files"].clone()), (Some(false), Some(false), json!([])));

    let seen = d.save("client", Some(&nina), json!({"medical_seen": true}));
    assert_eq!(seen["medical"], true);
    let file = upload(&d, "Bestätigung.pdf");
    let both = d.save("client", Some(&nina), json!({"medical_seen": false, "medical_files": [{"id": file["id"]}]}));
    assert_eq!(both["medical"], true);
    assert_eq!(both["medical_uploaded"], true);
    assert_eq!(both["medical_files"][0]["name"], "Bestätigung.pdf");
    assert!(both["medical_files"][0].get("key").is_none(), "the UI never sees the key");
    assert_eq!(both["files"][0]["name"], "Bestätigung.pdf", "legacy medical_files are mapped into files");
    assert_eq!(both["files"][0]["label"], "Ärztliche Bestätigung");
    // Saving unified files migrates and clears legacy medical_files; relabeling toggles medical status
    let relabeled = d.save("client", Some(&nina), json!({"files": [{"id": file["id"], "label": "Befund"}]}));
    assert_eq!(relabeled["medical"], false);
    assert_eq!(relabeled["medical_uploaded"], false);
    assert_eq!(relabeled["files"][0]["label"], "Befund");
    let as_med = d.save("client", Some(&nina), json!({"files": [{"id": file["id"], "label": "Ärztliche Bestätigung"}]}));
    assert_eq!(as_med["medical"], true);
    assert_eq!(as_med["medical_uploaded"], true);
    // computed: sending it back changes nothing
    let none = d.save("client", Some(&nina), json!({"files": [], "medical": true}));
    assert_eq!(none["medical"], false);
    assert_eq!(d.list("client")[0]["medical"], false);
}

#[test]
fn client_info_goes_out_as_an_aes_zip_with_the_invoice_password() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let nina = d.client("Nina", "Muster", json!({"email": "nina@example.at", "invoice_password": "k7mp-x3qa-9hzt"}));
    assert_eq!(d.code("client_info_send", json!({"client_id": nina})), "invalid", "no text yet");
    let saved = d.save("client", Some(&nina), json!({"client_info": "Termine bitte 24 Stunden vorher absagen.\n\nNotfallnummer: 142  "}));
    assert_eq!(saved["client_info"], "Termine bitte 24 Stunden vorher absagen.\n\nNotfallnummer: 142");
    assert_eq!(d.code("client_info_send", json!({"client_id": nina})), "smtp_not_configured");
    d.smtp();

    let preview = d.call("client_info_pdf", json!({"client_id": nina}));
    assert!(pdf_text(&unb64(preview["pdf"].as_str().unwrap())).contains("Notfallnummer: 142"));

    assert_eq!(d.call("client_info_send", json!({"client_id": nina}))["to"], "nina@example.at");
    let sent = d.mailer.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let mail = &sent[0].1;
    assert_eq!(mail.to, "nina@example.at");
    assert!(mail.subject.contains("Informationen"), "{}", mail.subject);
    assert!(mail.body.starts_with("Sehr geehrte Frau Muster,"), "{}", mail.body);
    let attachment = mail.attachment.as_ref().unwrap();
    assert_eq!((attachment.filename.as_str(), attachment.mime.as_str()), ("Informationen.zip", "application/zip"));
    assert!(!common::contains(&attachment.data, b"Notfallnummer"));
    assert_eq!(u16::from_le_bytes([attachment.data[8], attachment.data[9]]), 99, "WinZip AES, not ZipCrypto");
    let mut archive = zip::ZipArchive::new(Cursor::new(attachment.data.clone())).unwrap();
    assert!(archive.by_index_decrypt(0, b"falsch").is_err());
    let mut entry = archive.by_index_decrypt(0, b"k7mp-x3qa-9hzt").unwrap();
    let mut pdf = Vec::new();
    entry.read_to_end(&mut pdf).unwrap();
    let text = pdf_text(&pdf);
    assert!(text.contains("Informationen für Nina Muster") && text.contains("24 Stunden vorher absagen"), "{text}");

    let log = d.list("mail_log");
    assert_shape("MailLog", &log[0]);
    assert_eq!((log[0]["kind"].as_str(), log[0]["ok"].as_bool(), log[0]["client_id"].as_str()), (Some("info"), Some(true), Some(nina.as_str())));

    // a refused login is logged and reported
    d.mailer.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(d.code("client_info_send", json!({"client_id": nina})), "smtp_failed");
    assert_eq!(d.list("mail_log")[0]["ok"], false);
}

#[test]
fn client_info_opens_in_the_mail_program() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let nina = d.client("Nina", "Muster", json!({"email": "nina@example.at", "client_info": "Hallo", "kuerzel": "NiMu"}));
    assert_eq!(d.code("client_info_mail_open", json!({"client_id": nina})), "unsupported");
    d.save("practice", None, json!({"mail_signature": "Praxis Muster"}));
    d.host.mail_program.store(true, std::sync::atomic::Ordering::SeqCst);
    let opened = d.call("client_info_mail_open", json!({"client_id": nina}));
    assert_eq!(opened["to"], "nina@example.at");
    let handed = d.host.opened.lock().unwrap().clone();
    let mail = &handed[0];
    assert_eq!((mail.to.as_str(), mail.attachment_name.as_str()), ("nina@example.at", "Informationen-NiMu.zip"));
    assert!(mail.body.ends_with("\n\n-- \nPraxis Muster"), "{}", mail.body);
    assert!(!d.dir.path().join("Downloads").exists(), "no file written");
    let password = d.call("get", json!({"type": "client", "id": nina}))["invoice_password"].as_str().unwrap().to_string();
    let mut archive = zip::ZipArchive::new(Cursor::new(mail.attachment.clone())).unwrap();
    assert!(archive.by_index_decrypt(0, password.as_bytes()).is_ok());
    assert_eq!(d.list("mail_log")[0]["via"], "program");
}

#[test]
fn attached_files_reach_the_other_device() {
    let server = spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Muster", "Laptop");
    a.call("sync_configure", json!({"server_url": server.url}));
    let nina = a.client("Nina", "Muster", json!({}));
    let file = upload(&a, "Bestätigung.pdf");
    a.save("client", Some(&nina), json!({"medical_files": [{"id": file["id"]}]}));
    let s = a.save("session", None, json!({"client_id": nina, "date": "2026-11-12", "minutes": 50}));
    let made = a.call("session_time_confirmation", json!({"session_id": id(&s), "start": "09:00"}));
    a.sync();

    let offer = a.call("pairing_start", json!({}));
    let b = Device::new();
    let code = offer["code"].as_str().unwrap().to_lowercase().replace('-', " ");
    b.call("pairing_join", json!({"server_url": server.url, "code": code, "passphrase": PASSPHRASE, "device_label": "Tablet"}));
    assert_eq!(a.call("pairing_state", json!({}))["state"], "confirm");
    assert_eq!(a.call("pairing_confirm", json!({"accept": true}))["state"], "done");
    assert_eq!(b.call("pairing_state", json!({}))["state"], "done");
    b.sync();

    let c = b.call("get", json!({"type": "client", "id": nina}));
    assert_eq!(c["medical"], true);
    let got = b.call("blob_get", json!({"id": c["medical_files"][0]["id"]}));
    assert_eq!(unb64(got["data"].as_str().unwrap()), b"%PDF-1.4 Befund");
    let pdf = b.call("blob_get", json!({"id": made["file"]["id"]}));
    assert!(pdf_text(&unb64(pdf["data"].as_str().unwrap())).contains("von 09:00 bis 09:50 Uhr"));
}
