//! Invoices and sessions (Stefan 2026-12-08): the invoice kind comes from the session's kind ("Abrechnung als") once,
//! when the invoice is made or its session changes (0.2.2: self-contained invoices), a session can be linked to a
//! draft afterwards, an overdue invoice is open, "Als Mail öffnen".
//! All names and data are made up.

mod common;

use common::{assert_shape, Device};
use serde_json::{json, Value};

fn unb64(text: &str) -> Vec<u8> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| *c != b'=') {
        acc = (acc << 6) | T.iter().position(|t| *t == c).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn pdf_text(pdf: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(pdf).expect("readable PDF");
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn kind_id(d: &Device, key: &str) -> String {
    d.list("session_kind").into_iter().find(|k| k["key"] == key).unwrap()["id"].as_str().unwrap().to_string()
}

#[test]
fn invoice_kind_follows_the_session_kind() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00"}));
    let kinds = d.list("session_kind");
    for k in &kinds {
        assert_shape("SessionKind", k);
    }
    let by_key: Vec<(String, String)> = kinds.iter().map(|k| (k["key"].as_str().unwrap().into(), k["invoice_kind"].as_str().unwrap().into())).collect();
    assert_eq!(by_key, [("P".into(), "T".into()), ("E".into(), "E".into()), ("A".into(), "A".into()), ("T".into(), "T".into())]);
    let client = d.client("Nina", "Muster", json!({}));
    let phone = kind_id(&d, "T");
    let session = d.save("session", None, json!({"client_id": client, "date": "2026-11-20", "minutes": 50, "kind_id": phone}))["id"].as_str().unwrap().to_string();

    // "Abrechnung als" set on the kind wins over the name; the defaults ignore a kind passed along.
    let changed = d.save("session_kind", Some(&phone), json!({"invoice_kind": "A"}));
    assert_eq!(changed["invoice_kind"], "A");
    assert_eq!(d.code("save", json!({"type": "session_kind", "id": phone, "fields": {"invoice_kind": "X"}})), "invalid");
    let defaults = d.call("invoice_defaults", json!({"client_id": client, "session_id": session, "kind": "T"}));
    assert_eq!(defaults["kind"], "A");
    let draft = d.save("invoice", None, json!({"client_id": client, "session_id": session, "kind": "T"}));
    assert_shape("Invoice", &draft);
    assert_eq!((draft["kind"].as_str(), draft["session_kind_label"].as_str()), (Some("A"), Some("Telefonat")));
    let id = draft["id"].as_str().unwrap().to_string();

    // Since 0.2.2 a later change of the kind leaves the draft alone; finalising keeps it.
    d.save("session_kind", Some(&phone), json!({"invoice_kind": "E", "name": "Telefonat neu"}));
    let got = d.call("get", json!({"type": "invoice", "id": id}));
    assert_eq!((got["kind"].as_str(), got["service"].as_str(), got["service_label"].as_str()), (Some("A"), Some("Telefonat / Sonstiges"), Some("Telefonat / Sonstiges")));
    let fin = d.call("invoice_finalize", json!({"id": id}));
    assert_eq!(fin["kind"], "A");

    // A draft without a session keeps its kind (an import may set one).
    let loose = d.save("invoice", None, json!({"client_id": client, "kind": "A"}));
    assert_eq!((loose["kind"].as_str(), &loose["session_kind_label"]), (Some("A"), &Value::Null));
}

#[test]
fn a_session_is_linked_to_a_draft_afterwards() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00"}));
    let client = d.client("Nina", "Muster", json!({}));
    let other = d.client("Paul", "Beispiel", json!({}));
    let first = kind_id(&d, "E");
    let session = d.save("session", None, json!({"client_id": client, "date": "2026-11-20", "minutes": 50, "kind_id": first}))["id"].as_str().unwrap().to_string();
    let theirs = d.save("session", None, json!({"client_id": other, "date": "2026-11-20", "minutes": 50}))["id"].as_str().unwrap().to_string();

    let draft = d.save("invoice", None, json!({"client_id": client}));
    let id = draft["id"].as_str().unwrap().to_string();
    assert_eq!((draft["kind"].as_str(), &draft["session_id"]), (Some("T"), &Value::Null));
    let linked = d.save("invoice", Some(&id), json!({"session_id": session}));
    assert_eq!((linked["session_id"].as_str(), linked["kind"].as_str(), linked["session_kind_label"].as_str()), (Some(session.as_str()), Some("E"), Some("Erstgespräch")));
    assert_eq!(d.call("get", json!({"type": "session", "id": session}))["invoice_id"].as_str(), Some(id.as_str()));
    // One live invoice per session.
    let second = d.save("invoice", None, json!({"client_id": client}))["id"].as_str().unwrap().to_string();
    assert_eq!(d.code("save", json!({"type": "invoice", "id": second, "fields": {"session_id": session}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "invoice", "id": second, "fields": {"session_id": theirs}})), "invalid", "another client's session");
    assert_eq!(linked["service"].as_str(), Some("Erstgespräch"));
    // Unlinked again: the invoice keeps what it has (self-contained).
    let unlinked = d.save("invoice", Some(&id), json!({"session_id": null}));
    assert_eq!((unlinked["kind"].as_str(), &unlinked["session_id"]), (Some("E"), &Value::Null));
    // A final invoice keeps its link.
    d.save("invoice", Some(&id), json!({"session_id": session}));
    d.call("invoice_finalize", json!({"id": id}));
    assert_eq!(d.code("save", json!({"type": "invoice", "id": id, "fields": {"session_id": null}})), "invoice_locked");
}

#[test]
fn overdue_invoices_are_open() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00"}));
    let client = d.client("Nina", "Muster", json!({}));
    let old = d.save("invoice", None, json!({"client_id": client, "date": "2026-01-05", "due_on": "2026-01-19"}))["id"].as_str().unwrap().to_string();
    let fin = d.call("invoice_finalize", json!({"id": old}));
    assert_eq!((fin["status"].as_str(), fin["is_open"].as_bool(), fin["is_overdue"].as_bool()), (Some("offen"), Some(true), Some(true)));
    let open = d.call("list", json!({"type": "invoice", "filter": "open"}));
    assert_eq!(open.as_array().unwrap().len(), 1);
    assert_eq!(d.call("list", json!({"type": "invoice", "filter": "overdue"})).as_array().unwrap().len(), 1);
    let paid = d.call("invoice_set_paid", json!({"id": old, "paid_on": "2026-02-01"}));
    assert_eq!((paid["status"].as_str(), paid["is_open"].as_bool(), paid["is_overdue"].as_bool()), (Some("bezahlt"), Some(false), Some(false)));
}

#[test]
fn mail_open_finalises_and_counts_as_sent() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00"}));
    let client = d.client("Nina", "Muster", json!({"email": "nina.muster@example.at"}));
    let id = d.save("invoice", None, json!({"client_id": client}))["id"].as_str().unwrap().to_string();
    // Without a mail program (the test host has none, like the dev bridge): refused, nothing changes.
    assert_eq!(d.code("invoice_mail_open", json!({"id": id})), "unsupported");
    assert_eq!(d.call("get", json!({"type": "invoice", "id": id}))["locked"], false);

    d.save("practice", None, json!({"sender_email": "rechnungen@example.at", "mail_signature": "Praxis Muster\nTel. 01 234"}));
    d.host.mail_program.store(true, std::sync::atomic::Ordering::SeqCst);
    let sent = d.call("invoice_mail_open", json!({"id": id}));
    assert_eq!((sent["locked"].as_bool(), sent["sent_to"].as_str()), (Some(true), Some("nina.muster@example.at")));
    assert!(sent["sent_at"].is_string());
    let opened = d.host.opened.lock().unwrap().clone();
    assert_eq!(opened.len(), 1);
    let mail = &opened[0];
    assert_eq!((mail.to.as_str(), mail.from.as_str()), ("nina.muster@example.at", "rechnungen@example.at"));
    assert!(mail.subject.contains(&sent["number"].to_string()), "{}", mail.subject);
    assert!(mail.body.ends_with("\n\n-- \nPraxis Muster\nTel. 01 234"), "{}", mail.body);
    assert_eq!(mail.attachment_name, format!("{}.pdf", sent["number"]));
    // nothing was written next to the data (the old Downloads/easyPrax copy is gone)
    assert!(!d.dir.path().join("Downloads").exists());
    let password = d.call("get", json!({"type": "client", "id": client}))["invoice_password"].as_str().unwrap().to_string();
    assert!(lopdf::Document::load_mem(&mail.attachment).unwrap().authenticate_user_password(&password).is_ok());
    assert!(lopdf::Document::load_mem(&mail.attachment).unwrap().authenticate_user_password("falsch").is_err(), "encrypted, as the mail would carry it");
    let log = d.list("mail_log");
    assert_eq!((log[0]["via"].as_str(), log[0]["ok"].as_bool(), log[0]["kind"].as_str()), (Some("program"), Some(true), Some("rechnung")));
    assert_shape("MailLog", &log[0]);
    assert_eq!(d.code("invoice_mail_open", json!({"id": id})), "already_sent");
    // "again" (after the UI's confirm): handed over once more, logged again, same number
    let again = d.call("invoice_mail_open", json!({"id": id, "again": true}));
    assert_eq!(again["number"], sent["number"]);
    assert_eq!(d.host.opened.lock().unwrap().len(), 2);
    assert_eq!(d.list("mail_log").len(), 2);
}

#[test]
fn resend_with_edited_text_and_signature() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00", "sender_email": "rechnungen@example.at", "smtp_host": "mail.example.at", "smtp_password": "x",
        "mail_signature": "Mag. Erika Muster\r\nPsychotherapeutin\n\n"}));
    assert_eq!(d.call("get", json!({"type": "practice"}))["mail_signature"], "Mag. Erika Muster\nPsychotherapeutin");
    let client = d.client("Nina", "Muster", json!({"email": "nina.muster@example.at"}));
    let id = d.save("invoice", None, json!({"client_id": client}))["id"].as_str().unwrap().to_string();

    // the preview carries the signature once; that text is what the dialog shows and may edit
    let preview = d.call("invoice_mail_preview", json!({"id": id}));
    let body = preview["body"].as_str().unwrap();
    assert!(body.ends_with("\n\n-- \nMag. Erika Muster\nPsychotherapeutin"), "{body}");
    assert_eq!(body.matches("-- \n").count(), 1);

    let edited = format!("Liebe Nina,\nanbei die Rechnung.\n\n-- \nMag. Erika Muster");
    let sent = d.call("invoice_send", json!({"id": id, "subject": "Ihre Rechnung\r\nBcc: x@y.at", "body": edited}));
    assert!(sent["sent_at"].is_string());
    {
        let mails = d.mailer.sent.lock().unwrap();
        assert_eq!(mails[0].1.subject, "Ihre Rechnung Bcc: x@y.at", "one line, no header injection");
        assert_eq!(mails[0].1.body, edited, "taken as edited, no second signature");
    }
    // the template is unchanged: the next preview is the template's text again
    assert_eq!(d.call("invoice_mail_preview", json!({"id": id}))["body"], preview["body"]);
    assert_eq!(d.code("invoice_send", json!({"id": id, "subject": " ", "body": "x", "again": true})), "invalid");

    // a second send only with "again"; logged each time, sent_at/sent_to follow the latest
    assert_eq!(d.code("invoice_send", json!({"id": id})), "already_sent");
    d.save("client", Some(&client), json!({"email": "nina.neu@example.at"}));
    let again = d.call("invoice_send", json!({"id": id, "again": true}));
    assert_eq!((again["number"].as_i64(), again["sent_to"].as_str()), (sent["number"].as_i64(), Some("nina.neu@example.at")));
    let mails = d.mailer.sent.lock().unwrap().clone();
    assert_eq!(mails.len(), 2);
    assert!(mails[1].1.body.ends_with("-- \nMag. Erika Muster\nPsychotherapeutin"), "template text with signature");
    let log = d.list("mail_log");
    assert_eq!(log.len(), 2);
    assert!(log.iter().all(|l| l["ok"] == true && l["kind"] == "rechnung"));

    // the test mail carries the signature as well; without one nothing is appended
    d.call("smtp_test", json!({"to": "ich@example.at"}));
    assert!(d.mailer.sent.lock().unwrap()[2].1.body.ends_with("Psychotherapeutin"));
    d.save("practice", None, json!({"mail_signature": ""}));
    d.call("smtp_test", json!({"to": "ich@example.at"}));
    assert!(!d.mailer.sent.lock().unwrap()[3].1.body.contains("-- "));
}

#[test]
fn invoices_are_self_contained() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00", "show_diagnosis": false}));
    let client = d.client("Nina", "Muster", json!({"diagnosis": "F32.1", "svnr": "1234 050390", "street": "Beispielgasse 7/3", "zip_code": "1020", "city": "Wien"}));
    let therapy = kind_id(&d, "P");
    let first = kind_id(&d, "E");
    d.save("session_kind", Some(&therapy), json!({"name": "Psychotherapie\n(Einzelsetting)", "invoice_text": "Danke, ${anrede}.", "invoice_diagnosis": true}));
    let s1 = d.save("session", None, json!({"client_id": client, "date": "2026-11-20", "minutes": 50, "kind_id": therapy}))["id"].as_str().unwrap().to_string();
    let s2 = d.save("session", None, json!({"client_id": client, "date": "2026-11-27", "minutes": 50, "kind_id": first}))["id"].as_str().unwrap().to_string();

    // The defaults carry the prefill from the session's kind.
    let defaults = d.call("invoice_defaults", json!({"client_id": client, "session_id": s1}));
    assert_eq!(
        (defaults["service"].as_str(), defaults["extra_text"].as_str(), defaults["print_diagnosis"].as_bool(), defaults["print_svnr"].as_bool(), defaults["print_address"].as_bool()),
        (Some("Psychotherapie\n(Einzelsetting)"), Some("Danke, ${anrede}."), Some(true), Some(true), Some(true))
    );
    // Without a session: built-in wording of the kind, no extra text; diagnosis as the practice says.
    let loose = d.call("invoice_defaults", json!({"client_id": client, "kind": "A"}));
    assert_eq!((loose["service"].as_str(), loose["extra_text"].as_str(), loose["print_diagnosis"].as_bool()), (Some("Ausfallhonorar"), Some(""), Some(false)));

    let inv = d.save("invoice", None, json!({"client_id": client, "session_id": s1}));
    assert_shape("Invoice", &inv);
    let id = inv["id"].as_str().unwrap().to_string();
    assert_eq!((inv["service"].as_str(), inv["print_diagnosis"].as_bool()), (Some("Psychotherapie\n(Einzelsetting)"), Some(true)));

    // Changing the kind afterwards changes nothing on the invoice.
    d.save("session_kind", Some(&therapy), json!({"name": "Ganz anders", "invoice_text": "Neu", "invoice_diagnosis": false, "invoice_kind": "A"}));
    let pdf = |id: &str| pdf_text(&unb64(d.call("invoice_pdf", json!({"id": id}))["pdf"].as_str().unwrap()));
    let text = pdf(&id);
    for part in ["(Einzelsetting)", "Danke, Frau", "F32.1", "SVNR: 1234 050390", "Beispielgasse 7/3", "1020 Wien", "Einheit(en)"] {
        assert!(text.contains(part) || (part == "Danke, Frau" && text.contains("Danke,")), "missing {part:?} in {text}");
    }
    assert!(!text.contains("Ganz anders") && !text.contains("Neu"), "{text}");

    // Own texts and print switches: only these count.
    let edited = d.save("invoice", Some(&id), json!({"service": "Paartherapie  \n(Doppel)\n", "extra_text": " Mit <b>Dank</b>. ", "print_diagnosis": false, "print_svnr": false, "print_address": false}));
    assert_eq!((edited["service"].as_str(), edited["extra_text"].as_str(), edited["service_label"].as_str()), (Some("Paartherapie\n(Doppel)"), Some("Mit <b>Dank</b>."), Some("Paartherapie")));
    let text = pdf(&id);
    assert!(text.contains("Paartherapie") && text.contains("(Doppel)") && text.contains("Mit Dank"), "{text}");
    for absent in ["F32.1", "SVNR", "Beispielgasse", "1020 Wien", "Einzelsetting"] {
        assert!(!text.contains(absent), "unexpected {absent:?} in {text}");
    }
    assert!(text.contains("Nina Muster"), "the name always prints");
    assert_eq!(d.code("save", json!({"type": "invoice", "id": id, "fields": {"extra_text": "${unbekannt}"}})), "invalid");

    // Another session on the draft: prefilled again from that session's kind (what the same save sets wins).
    let moved = d.save("invoice", Some(&id), json!({"session_id": s2}));
    assert_eq!(
        (moved["kind"].as_str(), moved["service"].as_str(), moved["extra_text"].as_str(), moved["print_svnr"].as_bool(), moved["print_address"].as_bool()),
        (Some("E"), Some("Erstgespräch"), Some(""), Some(false), Some(true))
    );
    let back = d.save("invoice", Some(&id), json!({"session_id": s1, "service": "Eigener Text"}));
    assert_eq!((back["kind"].as_str(), back["service"].as_str(), back["extra_text"].as_str()), (Some("A"), Some("Eigener Text"), Some("Neu")));
    // A kind passed along never beats the session's.
    let other = d.save("invoice", None, json!({"client_id": client, "session_id": s2, "kind": "T"}));
    assert_eq!(other["kind"], "E");
}

#[test]
fn older_drafts_print_as_before() {
    // A draft from before 0.2.2 (no own texts, as an older app wrote it) still follows its session's kind.
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00"}));
    let client = d.client("Nina", "Muster", json!({"svnr": "1234 050390"}));
    let phone = kind_id(&d, "T");
    let session = d.save("session", None, json!({"client_id": client, "date": "2026-11-20", "minutes": 50, "kind_id": phone}))["id"].as_str().unwrap().to_string();
    let inv = d.save("invoice", None, json!({"client_id": client, "session_id": session}));
    let id = inv["id"].as_str().unwrap().to_string();
    d.save("invoice", Some(&id), json!({"service": null, "extra_text": null, "print_diagnosis": null, "print_svnr": null, "print_address": null}));
    d.save("session_kind", Some(&phone), json!({"invoice_kind": "A", "name": "Telefonat kurz"}));
    let got = d.call("get", json!({"type": "invoice", "id": id}));
    assert_eq!((got["kind"].as_str(), &got["service"], got["service_label"].as_str()), (Some("A"), &Value::Null, Some("Telefonat")));
    let text = pdf_text(&unb64(d.call("invoice_pdf", json!({"id": id}))["pdf"].as_str().unwrap()));
    assert!(text.contains("Telefonat kurz") && !text.contains("SVNR"), "{text}");
}

#[test]
fn due_date_prints_unless_switched_off() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00"}));
    assert_eq!(d.call("get", json!({"type": "practice"}))["show_due_date"], true);
    let client = d.client("Nina", "Muster", json!({}));
    let inv = d.save("invoice", None, json!({"client_id": client, "date": "2026-12-01"}));
    let id = inv["id"].as_str().unwrap().to_string();
    assert_eq!(inv["due_on"], "2026-12-15");
    let text = |id: &str| pdf_text(&unb64(d.call("invoice_pdf", json!({"id": id}))["pdf"].as_str().unwrap()));
    assert!(text(&id).contains("Zahlbar bis"), "default as before");
    d.save("practice", None, json!({"show_due_date": false}));
    assert!(!text(&id).contains("Zahlbar bis"));
    assert_eq!(d.call("get", json!({"type": "invoice", "id": id}))["due_on"], "2026-12-15", "still stored for overdue");
}

#[test]
fn invoice_date_is_the_sessions_date() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00"}));
    let client = d.client("Nina", "Muster", json!({}));
    let session = d.save("session", None, json!({"client_id": client, "date": "2026-11-20", "minutes": 50}))["id"].as_str().unwrap().to_string();
    let defaults = d.call("invoice_defaults", json!({"client_id": client, "session_id": session}));
    assert_eq!((defaults["date"].as_str(), defaults["due_on"].as_str()), (Some("2026-11-20"), Some("2026-12-04")));
    let draft = d.save("invoice", None, json!({"client_id": client, "session_id": session}));
    assert_eq!(draft["date"], "2026-11-20");
    // Without a session: today.
    let loose = d.call("invoice_defaults", json!({"client_id": client}));
    assert_ne!(loose["date"], "2026-11-20");
}

/// Status "In Ausbildung unter Supervision" (Stefan 2026-12-17): own service, no SVNR by default, printed on the invoice.
#[test]
fn practice_in_training() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"registration_note": "Vermerk Muster"}));
    assert_eq!(d.call("get", json!({"type": "practice"}))["status"], "registered");
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"status": "x"}})), "invalid");
    let before = d.list("session_kind").len();
    // "4 Stellen": the whole number fills the birth date; the invoice prints both
    let client = d.client("Nina", "Muster", json!({"svnr": "1234 050390"}));
    let c = d.call("get", json!({"type": "client", "id": client}));
    assert_eq!((c["svnr"].as_str(), c["birth_date"].as_str(), c["svnr_full"].as_str()), (Some("1234"), Some("1990-03-05"), Some("1234 050390")));

    assert_eq!(d.call("invoice_defaults", json!({"client_id": client}))["print_svnr"], true);
    for _ in 0..2 {
        d.save("practice", None, json!({"status": "training"}));
        d.save("practice", None, json!({"status": "registered"}));
    }
    d.save("practice", None, json!({"status": "training"}));
    let kinds = d.list("session_kind");
    assert_eq!(kinds.len(), before + 1, "added once");
    let own = kinds.last().unwrap();
    assert_eq!(
        (own["label"].as_str(), own["name"].as_str(), own["counts"].as_bool(), own["counts_session"].as_bool(), own["key"].as_str(), own["invoice_kind"].as_str()),
        (Some("Psychotherapie in Ausbildung unter Supervision"), Some("Psychotherapie in Ausbildung unter Supervision"), Some(false), Some(true), Some("S"), Some("T"))
    );
    assert_eq!(d.call("invoice_defaults", json!({"client_id": client}))["print_svnr"], false);
    let id = d.save("invoice", None, json!({"client_id": client, "print_svnr": true}))["id"].as_str().unwrap().to_string();
    let text = pdf_text(&unb64(d.call("invoice_pdf", json!({"id": id}))["pdf"].as_str().unwrap()));
    assert!(text.contains("In Ausbildung unter Supervision") && !text.contains("Vermerk Muster") && text.contains("SVNR: 1234 050390"), "{text}");
}

#[test]
fn services_get_a_default_key_and_label() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let k = d.save("session_kind", None, json!({"name": "Paartherapie\n(Doppel)"}));
    assert_eq!((k["key"].as_str(), k["label"].as_str()), (Some("R"), Some("Paartherapie (Doppel)")), "P, A are taken");
    let k = d.save("session_kind", None, json!({"name": "Coaching", "label": "Kurz"}));
    assert_eq!((k["key"].as_str(), k["label"].as_str()), (Some("C"), Some("Kurz")));
}
