//! One device, driven through `dispatch` with JSON only, as the UI does it.

mod common;

use std::sync::atomic::Ordering;

use common::{api_fields, assert_shape, contains, files, Device, PASSPHRASE};
use serde_json::{json, Value};

fn b64(bytes: &[u8]) -> String {
    use std::fmt::Write;
    // tiny encoder, so the tests do not depend on the core's helpers
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.write_char(T[((n >> (18 - 6 * i)) & 63) as usize] as char).unwrap();
            } else {
                out.push('=');
            }
        }
    }
    out
}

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

/// A valid 2×1 PNG.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
    0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x7b, 0x40, 0xe8, 0xdd, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf,
    0x00, 0x04, 0xff, 0x01, 0x07, 0x00, 0x01, 0xff, 0xe2, 0x23, 0x9e, 0x59, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60,
    0x82,
];

#[test]
fn the_whole_ui_story_through_dispatch() {
    let mut d = Device::new();
    let state = d.call("app_state", json!({}));
    assert_shape("AppState", &state);
    assert_eq!(state["stage"], "new");
    assert_eq!(state["auto_lock_minutes"], 15);
    assert_eq!(d.code("list", json!({"type": "client"})), "locked");
    assert_eq!(d.code("unlock", json!({"passphrase": PASSPHRASE})), "not_set_up");
    assert_eq!(d.code("gibt_es_nicht", json!({})), "invalid");

    // ---- setup ----
    let strength = d.call("passphrase_strength", json!({"passphrase": PASSPHRASE}));
    assert_eq!((strength["ok"].clone(), strength["score"].clone()), (json!(true), json!(4)));
    assert_eq!(d.code("setup_begin", json!({"practice_name": "Praxis Muster", "passphrase": "zu kurz", "device_label": "Laptop"})), "weak_passphrase");
    assert_eq!(d.code("setup_begin", json!({"practice_name": " ", "passphrase": PASSPHRASE, "device_label": "Laptop"})), "invalid");
    let info = d.call("setup_begin", json!({"practice_name": "Praxis Muster", "passphrase": PASSPHRASE, "device_label": "Laptop Praxis"}));
    assert_shape("RecoveryInfo", &info);
    let groups: Vec<String> = info["groups"].as_array().unwrap().iter().map(|g| g.as_str().unwrap().to_string()).collect();
    assert_eq!(groups.len(), 14);
    assert!(groups.iter().all(|g| g.len() == 4));
    let confirm: Vec<usize> = info["confirm"].as_array().unwrap().iter().map(|i| i.as_u64().unwrap() as usize).collect();
    assert!(confirm.len() == 2 && confirm[0] < confirm[1] && confirm[1] < 14);
    assert_eq!(d.call("app_state", json!({}))["stage"], "setup_pending");
    assert_eq!(d.code("list", json!({"type": "client"})), "locked", "no data commands before the setup is confirmed");
    assert_eq!(d.code("setup_begin", json!({"practice_name": "X", "passphrase": PASSPHRASE, "device_label": "L"})), "already_set_up");
    assert_eq!(d.call("setup_info", json!({})), info);
    let key = groups.join("-");
    assert_eq!(d.call("recovery_key_check", json!({"recovery_key": key})), json!({"ok": true, "bad_group": null}));
    assert_eq!(d.call("recovery_key_check", json!({"recovery_key": groups[..3].join("-")})), json!({"ok": false, "bad_group": 3}));
    assert_eq!(d.call("recovery_key_check", json!({"recovery_key": format!("{}-AB!D", groups[0])})), json!({"ok": false, "bad_group": 1}));
    let mut swapped = groups.clone();
    swapped.swap(0, 1);
    if swapped != groups {
        assert_eq!(d.call("recovery_key_check", json!({"recovery_key": swapped.join("-")})), json!({"ok": false, "bad_group": null}));
    }
    let sheet = unb64(d.call("setup_recovery_sheet", json!({}))["pdf"].as_str().unwrap());
    assert!(sheet.starts_with(b"%PDF"));
    assert!(pdf_text(&sheet).contains(&groups[0]));

    // The app is closed in the middle of the setup: the recovery key is still there after unlocking.
    d.restart();
    assert_eq!(d.call("app_state", json!({}))["stage"], "locked");
    assert_eq!(d.code("setup_info", json!({})), "no_setup");
    assert_eq!(d.code("unlock", json!({"passphrase": "eine falsche passphrase"})), "wrong_passphrase");
    assert_eq!(d.call("unlock", json!({"passphrase": PASSPHRASE}))["stage"], "setup_pending");
    assert_eq!(d.call("setup_info", json!({})), info);

    let wrong = json!({"answers": {confirm[0].to_string(): "ZZZZ", confirm[1].to_string(): groups[confirm[1]]}});
    assert_eq!(d.code("setup_confirm", wrong), "recovery_mismatch");
    let right = json!({"answers": {confirm[0].to_string(): groups[confirm[0]].to_lowercase(), confirm[1].to_string(): format!(" {} ", groups[confirm[1]])}});
    let state = d.call("setup_confirm", right);
    assert_shape("AppState", &state);
    assert_eq!((state["stage"].as_str(), state["practice_name"].as_str(), state["device_label"].as_str()), (Some("unlocked"), Some("Praxis Muster"), Some("Laptop Praxis")));
    assert_eq!(d.code("setup_info", json!({})), "no_setup");

    // ---- what a new practice starts with ----
    let practice = d.call("get", json!({"type": "practice"}));
    assert_shape("Practice", &practice);
    assert_eq!(practice["minutes_per_unit"], 50);
    assert_eq!(practice["default_fee"], "0.00");
    assert_eq!(practice["payment_term_days"], 14);
    assert_eq!(practice["text_cash"], "Betrag dankend erhalten.");
    assert_eq!((practice["smtp_password"].clone(), practice["smtp_password_set"].clone()), (json!(""), json!(false)));
    assert_eq!(d.list("practice").len(), 1);
    let templates = d.list("mail_template");
    let inv_templates: Vec<_> = templates.iter().filter(|t| t["kind"] == "invoice").collect();
    assert_eq!(inv_templates.iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Sie", "Du"]);
    assert_eq!(inv_templates.iter().map(|t| t["is_default"].as_bool().unwrap()).collect::<Vec<_>>(), [true, false]);
    assert_eq!(templates.len(), 8);
    assert!(templates[0]["body"].as_str().unwrap().starts_with("{anrede},\n\nanbei erhalten Sie die Honorarnote"));
    templates.iter().for_each(|t| assert_shape("MailTemplate", t));
    let fields = d.list("session_field");
    assert_eq!(fields.iter().map(|f| f["label"].as_str().unwrap()).collect::<Vec<_>>(), ["Thema / Anliegen", "Verlauf", "Interventionen", "Vereinbarungen / nächste Schritte"]);
    fields.iter().for_each(|f| assert_shape("SessionField", f));
    let kinds = d.list("session_kind");
    assert_eq!(kinds.len(), 4);
    kinds.iter().for_each(|k| assert_shape("SessionKind", k));
    let devices = d.call("devices", json!({}));
    assert_shape("Device", &devices[0]);
    assert_eq!((devices[0]["label"].as_str(), devices[0]["this_device"].as_bool(), devices[0]["role"].as_str()), (Some("Laptop Praxis"), Some(true), Some("admin")));
    let sync = d.call("sync_status", json!({}));
    assert_shape("SyncStatus", &sync);
    assert_eq!((sync["state"].as_str(), sync["devices"].as_u64(), sync["server_url"].as_str()), (Some("off"), Some(1), Some("")));
    assert_eq!(d.code("sync_now", json!({})), "sync_off");
    assert_eq!(d.code("pairing_start", json!({})), "sync_off");
    assert_eq!(d.code("sync_configure", json!({"server_url": "http://sync.example.at"})), "invalid");

    // ---- settings ----
    let practice = d.save("practice", None, json!({"default_fee": "90", "smtp_password": "geheim", "letterhead": "Praxis Muster\nMag.a Maria Muster", "iban": "AT00 0000"}));
    assert_eq!((practice["default_fee"].as_str(), practice["smtp_password"].as_str(), practice["smtp_password_set"].as_bool()), (Some("90.00"), Some(""), Some(true)));
    let practice = d.save("practice", None, json!({"smtp_password": "", "uid": "ATU123"}));
    assert_eq!(practice["smtp_password_set"], true, "an empty password keeps the stored one");
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"text_cash": "${gibtsnicht}"}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"name": ""}})), "invalid");
    let du = templates[1]["id"].as_str().unwrap().to_string();
    let saved = d.save("mail_template", Some(&du), json!({"is_default": true}));
    assert_eq!(saved["is_default"], true);
    let defaults: Vec<bool> = d
        .list("mail_template")
        .iter()
        .filter(|t| t["kind"] == "invoice")
        .map(|t| t["is_default"].as_bool().unwrap())
        .collect();
    assert_eq!(defaults, [true, false], "exactly one default per kind, listed first");
    assert_eq!(d.list("mail_template")[0]["name"], "Du");
    d.save("mail_template", Some(templates[0]["id"].as_str().unwrap()), json!({"is_default": true}));
    assert_eq!(d.code("save", json!({"type": "mail_template", "fields": {"name": "sie", "body": "x", "body_cash": "y"}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "mail_template", "fields": {"name": "Neu", "body": "{unbekannt}", "body_cash": "y"}})), "invalid");

    // ---- client ----
    assert_eq!(d.code("save", json!({"type": "client", "fields": {"first_name": "Nina"}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "client", "fields": {"first_name": "Nina", "last_name": "Muster", "started_on": "2026-01-10", "diagnosis": "XYZ"}})), "invalid");
    let client = d.save(
        "client",
        None,
        json!({"first_name": "Nina", "last_name": "Muster", "title_pre": "Mag.", "gender": "F", "email": "nina@example.at", "started_on": "2026-01-10",
               "diagnosis": "f32.1; F41.1, f32.1", "svnr": "1234 050390", "street": "Beispielgasse 3", "zip_code": "1070", "city": "Wien"}),
    );
    assert_shape("Client", &client);
    let client_id = client["id"].as_str().unwrap().to_string();
    assert_eq!(client["diagnosis"], "F32.1, F41.1");
    assert_eq!(client["full_name"], "Mag. Nina Muster");
    assert_eq!(client["unit_fee"], "90.00");
    assert_eq!(client["fee"], Value::Null);
    assert_eq!(client["salutation_text"], "Sehr geehrte Frau Mag. Muster");
    assert_eq!(client["session_count"], 0);
    let password = client["invoice_password"].as_str().unwrap().to_string();
    assert!(password.len() == 14 && password.split('-').all(|p| p.len() == 4), "{password}");
    let again = d.save("client", Some(&client_id), json!({"phone": "+43 1 000"}));
    assert_eq!(again["invoice_password"].as_str(), Some(password.as_str()));
    assert_eq!(d.save("client", Some(&client_id), json!({"mail_template_id": du}))["salutation_text"], "Liebe Nina");
    d.save("client", Some(&client_id), json!({"mail_template_id": null}));
    d.save("practice", None, json!({"invoice_password_pattern": "${initialen}${beginnjahr}"}));
    let other = d.save("client", None, json!({"first_name": "Paul", "last_name": "Beispiel", "started_on": "2025-03-01", "fee": "110", "pays_cash": true, "closed": true}));
    assert_eq!((other["invoice_password"].as_str(), other["unit_fee"].as_str()), (Some("PB2025"), Some("110.00")));
    let other_id = other["id"].as_str().unwrap().to_string();
    let names = |filter: &str| -> Vec<String> {
        d.call("list", json!({"type": "client", "filter": filter})).as_array().unwrap().iter().map(|c| c["last_name"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!((names("active"), names("ended"), names("")), (vec!["Muster".to_string()], vec!["Beispiel".to_string()], vec!["Beispiel".to_string(), "Muster".to_string()]));
    d.call("copy_invoice_password", json!({"client_id": client_id}));
    assert_eq!(d.host.clipboard.lock().unwrap().as_deref(), Some(password.as_str()));

    // ---- session ----
    let therapy = kinds[0]["id"].as_str().unwrap();
    let cancel = kinds[2]["id"].as_str().unwrap();
    let (f1, f2) = (fields[0]["id"].as_str().unwrap(), fields[1]["id"].as_str().unwrap());
    let session = d.save(
        "session",
        None,
        json!({"client_id": client_id, "date": "2026-11-20", "minutes": 100, "kind_id": therapy, "entries": {f1: {"label": "egal", "text": "Schlaf unruhig"}, "kein-feld": {"text": "x"}}}),
    );
    assert_shape("Session", &session);
    let session_id = session["id"].as_str().unwrap().to_string();
    assert_eq!(session["entries"], json!({f1: {"label": "Thema / Anliegen", "text": "Schlaf unruhig"}}));
    assert_eq!(session["texts"][0], json!({"label": "Thema / Anliegen", "text": "Schlaf unruhig"}));
    assert_eq!(session["texts"].as_array().unwrap().len(), 4);
    assert_eq!(session["invoice_id"], Value::Null);
    d.save("session", Some(&session_id), json!({"entries": {f2: {"text": "Ressourcenarbeit"}}}));
    d.save("session", None, json!({"client_id": client_id, "date": "2026-11-13", "minutes": 50, "kind_id": cancel}));
    assert_eq!(d.call("get", json!({"type": "client", "id": client_id}))["session_count"], 1, "a cancelled session is no treatment");
    assert_eq!(d.code("save", json!({"type": "session", "id": session_id, "fields": {"client_id": other_id}})), "invalid");
    assert_eq!(d.code("remove", json!({"type": "session_kind", "id": therapy})), "in_use");
    // Deleting a field keeps the text under the heading it was saved with.
    d.call("remove", json!({"type": "session_field", "id": f2}));
    let session = d.call("get", json!({"type": "session", "id": session_id}));
    let texts: Vec<(String, String)> = session["texts"].as_array().unwrap().iter().map(|t| (t["label"].as_str().unwrap().into(), t["text"].as_str().unwrap().into())).collect();
    assert_eq!(texts.len(), 4);
    assert_eq!(texts[0], ("Thema / Anliegen".into(), "Schlaf unruhig".into()));
    assert_eq!(texts[3], ("Verlauf".into(), "Ressourcenarbeit".into()));
    let listed = d.call("list", json!({"type": "session", "client_id": client_id}));
    assert_eq!(listed.as_array().unwrap().iter().map(|s| s["date"].as_str().unwrap()).collect::<Vec<_>>(), ["2026-11-20", "2026-11-13"]);

    // ---- invoice draft ----
    let defaults = d.call("invoice_defaults", json!({"client_id": client_id, "session_id": session_id}));
    assert_shape("InvoiceDefaults", &defaults);
    assert_eq!((defaults["kind"].as_str(), defaults["units"].as_u64(), defaults["amount"].as_str(), defaults["payment_method"].as_str()), (Some("T"), Some(2), Some("180.00"), Some("U")));
    let invoice = d.save("invoice", None, json!({"client_id": client_id, "session_id": session_id}));
    assert_shape("Invoice", &invoice);
    let invoice_id = invoice["id"].as_str().unwrap().to_string();
    let year: i64 = invoice["date"].as_str().unwrap()[..4].parse().unwrap();
    assert_eq!(invoice["number"], Value::Null);
    assert_eq!(invoice["provisional_number"], year * 1000 + 1);
    assert_eq!((invoice["status"].as_str(), invoice["locked"].as_bool(), invoice["amount"].as_str(), invoice["units"].as_u64()), (Some("entwurf"), Some(false), Some("180.00"), Some(2)));
    assert_eq!(invoice["client_name"], "Muster Nina");
    assert_eq!(invoice["due_on"].as_str().map(str::len), Some(10));
    assert_eq!(d.call("get", json!({"type": "session", "id": session_id}))["invoice_id"].as_str(), Some(invoice_id.as_str()));
    assert_eq!(d.code("save", json!({"type": "invoice", "fields": {"client_id": client_id, "session_id": session_id}})), "invalid", "one invoice per session");
    assert_eq!(d.code("remove", json!({"type": "client", "id": client_id})), "has_invoices");
    assert_eq!(d.code("invoice_set_paid", json!({"id": invoice_id, "paid_on": "2026-11-21"})), "invalid");
    let edited = d.save("invoice", Some(&invoice_id), json!({"amount": "170.5", "remarks": "Sondertarif", "number": 5, "finalized_at": "x"}));
    assert_eq!((edited["amount"].as_str(), edited["number"].clone(), edited["finalized_at"].clone()), (Some("170.50"), Value::Null, Value::Null));
    let pdf = d.call("invoice_pdf", json!({"id": invoice_id}));
    assert_eq!(pdf["filename"], "Entwurf.pdf");
    let text = pdf_text(&unb64(pdf["pdf"].as_str().unwrap()));
    assert!(text.contains(&(year * 1000 + 1).to_string()) && text.contains("Mag. Nina Muster") && text.contains("170,50") && text.contains("F32.1"), "{text}");
    let preview = d.call("invoice_mail_preview", json!({"id": invoice_id}));
    assert_shape("MailPreview", &preview);
    assert_eq!(preview["to"], "nina@example.at");
    assert_eq!(preview["attachment"], format!("{}.pdf", year * 1000 + 1));
    assert!(preview["subject"].as_str().unwrap().starts_with(&format!("Rechnung {} vom ", year * 1000 + 1)));
    assert!(preview["body"].as_str().unwrap().starts_with("Sehr geehrte Frau Mag. Muster,\n\nanbei erhalten Sie"));
    assert_eq!(d.code("invoice_export", json!({"id": invoice_id, "path": d.dir.path().join("x.pdf"), "encrypted": false})), "invalid");

    // ---- finalise (sync off, one device: locally) ----
    let fin = d.call("invoice_finalize", json!({"id": invoice_id}));
    assert_shape("Invoice", &fin);
    assert_eq!(fin["number"], year * 1000 + 1);
    assert_eq!((fin["status"].as_str(), fin["locked"].as_bool(), fin["is_open"].as_bool(), fin["not_sent"].as_bool()), (Some("offen"), Some(true), Some(true), Some(false)));
    assert!(fin["finalized_at"].as_str().unwrap().ends_with('Z'));
    assert!(fin.get("provisional_number").is_none());
    assert_eq!(d.code("invoice_finalize", json!({"id": invoice_id})), "invoice_locked");
    assert_eq!(d.code("save", json!({"type": "invoice", "id": invoice_id, "fields": {"amount": "1.00"}})), "invoice_locked");
    assert_eq!(d.code("remove", json!({"type": "invoice", "id": invoice_id})), "invoice_locked");
    let stored = d.call("invoice_pdf", json!({"id": invoice_id}));
    assert_eq!(stored["filename"], format!("{}.pdf", year * 1000 + 1));
    // Settings changed afterwards do not touch the stored PDF.
    d.save("practice", None, json!({"letterhead": "Ganz anderer Briefkopf"}));
    assert_eq!(d.call("invoice_pdf", json!({"id": invoice_id}))["pdf"], stored["pdf"]);
    // The next draft in the same year gets the next number.
    let second = d.save("invoice", None, json!({"client_id": other_id, "kind": "A", "date": format!("{year}-11-21")}));
    assert_eq!((second["provisional_number"].as_i64(), second["amount"].as_str(), second["payment_method"].as_str(), second["due_on"].clone()), (Some(year * 1000 + 2), Some("110.00"), Some("B"), Value::Null));
    let drafts = d.call("list", json!({"type": "invoice", "filter": "draft"}));
    assert_eq!(drafts.as_array().unwrap().len(), 1);
    assert_eq!(d.call("list", json!({"type": "invoice", "filter": "open"})).as_array().unwrap().len(), 1);
    assert_eq!(d.list("invoice").iter().map(|i| i["status"].as_str().unwrap()).collect::<Vec<_>>(), ["entwurf", "offen"]);

    // ---- export, paid ----
    let plain = d.dir.path().join("rechnung.pdf");
    let locked = d.dir.path().join("rechnung-geschuetzt.pdf");
    d.call("invoice_export", json!({"id": invoice_id, "path": plain, "encrypted": false}));
    d.call("invoice_export", json!({"id": invoice_id, "path": locked, "encrypted": true}));
    assert!(pdf_text(&std::fs::read(&plain).unwrap()).contains("170,50"));
    let encrypted = std::fs::read(&locked).unwrap();
    assert!(lopdf::Document::load_mem(&encrypted).unwrap().authenticate_user_password(&password).is_ok());
    assert!(lopdf::Document::load_mem(&encrypted).unwrap().authenticate_user_password("falsch").is_err());

    // Not into the app's own data directory, not through a symlink, readable by the user alone.
    assert_eq!(d.code("invoice_export", json!({"id": invoice_id, "path": d.data_dir().join("blobs").join("x.pdf"), "encrypted": false})), "invalid");
    assert_eq!(d.code("invoice_export", json!({"id": invoice_id, "path": d.data_dir().join("vault.json"), "encrypted": false})), "invalid");
    assert_eq!(d.code("invoice_export", json!({"id": invoice_id, "path": "rechnung.pdf", "encrypted": false})), "invalid");
    assert_eq!(d.code("invoice_export", json!({"id": invoice_id, "path": d.dir.path().join("gibt-es-nicht").join("x.pdf"), "encrypted": false})), "invalid");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&plain).unwrap().permissions().mode() & 0o777, 0o600);
        let victim = d.dir.path().join("andere-datei.txt");
        std::fs::write(&victim, "bleibt").unwrap();
        let link = d.dir.path().join("verknuepfung.pdf");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        assert_eq!(d.code("invoice_export", json!({"id": invoice_id, "path": link, "encrypted": false})), "invalid");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "bleibt");
        // A symlinked directory that leads into the data directory is seen through.
        let door = d.dir.path().join("tuer");
        std::os::unix::fs::symlink(d.data_dir(), &door).unwrap();
        assert_eq!(d.code("invoice_export", json!({"id": invoice_id, "path": door.join("x.pdf"), "encrypted": false})), "invalid");
        // Saving over an earlier export works.
        d.call("invoice_export", json!({"id": invoice_id, "path": plain, "encrypted": true}));
        assert_eq!(std::fs::metadata(&plain).unwrap().permissions().mode() & 0o777, 0o600);
    }

    assert_eq!(d.code("invoice_set_paid", json!({"id": invoice_id, "paid_on": "2999-01-01"})), "invalid");
    let paid = d.call("invoice_set_paid", json!({"id": invoice_id, "paid_on": "2026-11-21"}));
    assert_eq!((paid["status"].as_str(), paid["paid_on"].as_str(), paid["is_open"].as_bool()), (Some("bezahlt"), Some("2026-11-21"), Some(false)));
    let open = d.call("invoice_set_paid", json!({"id": invoice_id, "paid_on": null}));
    assert_eq!((open["paid_on"].clone(), open["last_paid_on"].as_str()), (Value::Null, Some("2026-11-21")));
    d.call("invoice_set_paid", json!({"id": invoice_id, "paid_on": "2026-11-22"}));

    // ---- auto-lock setting, lock, unlock ----
    assert_eq!(d.code("set_auto_lock", json!({"minutes": 0})), "invalid");
    assert_eq!(d.call("set_auto_lock", json!({"minutes": 5}))["auto_lock_minutes"], 5);
    d.call("touch", json!({}));
    assert_eq!(d.code("change_passphrase", json!({"old": "nicht die alte passphrase", "new": "eine neue passphrase 9"})), "wrong_passphrase");
    assert_eq!(d.code("change_passphrase", json!({"old": PASSPHRASE, "new": "kurz"})), "weak_passphrase");
    d.call("change_passphrase", json!({"old": PASSPHRASE, "new": "eine neue passphrase 9"}));
    let state = d.call("lock", json!({}));
    assert_eq!((state["stage"].as_str(), state["practice_name"].as_str(), state["device_label"].as_str()), (Some("locked"), Some(""), Some("Laptop Praxis")));
    for (cmd, args) in [("list", json!({"type": "invoice"})), ("get", json!({"type": "practice"})), ("sync_status", json!({})), ("touch", json!({})), ("devices", json!({})), ("invoice_pdf", json!({"id": invoice_id}))] {
        assert_eq!(d.code(cmd, args), "locked", "{cmd}");
    }
    assert_shape("DiskCheck", &d.call("disk_check", json!({})));
    assert_eq!(d.code("unlock", json!({"passphrase": PASSPHRASE})), "wrong_passphrase", "the old passphrase no longer opens the vault");
    d.restart();
    let state = d.call("unlock", json!({"passphrase": "eine neue passphrase 9"}));
    assert_eq!((state["stage"].as_str(), state["practice_name"].as_str(), state["auto_lock_minutes"].as_u64()), (Some("unlocked"), Some("Praxis Muster"), Some(5)));
    let invoice = d.call("get", json!({"type": "invoice", "id": invoice_id}));
    assert_eq!((invoice["status"].as_str(), invoice["paid_on"].as_str(), invoice["number"].as_i64()), (Some("bezahlt"), Some("2026-11-22"), Some(year * 1000 + 1)));
    let check = d.call("disk_check_ack", json!({}));
    assert_eq!(check["acknowledged"], true);
    for warning in check["warnings"].as_array().unwrap() {
        assert_shape("DiskWarning", warning);
    }
    // Every command of api.ts is known to dispatch (none answers "Unbekannter Befehl").
    let (commands, _) = api_fields("Commands");
    assert!(commands.len() >= 40, "{commands:?}");
    for cmd in commands {
        if matches!(cmd.as_str(), "lock" | "setup_cancel" | "pairing_cancel") {
            continue;
        }
        // update_*, dictation_*, open_website, open_support, open_meet and open_release_notes are answered by the Tauri shell, never by the core
        if cmd.starts_with("update_") || cmd.starts_with("dictation_") || matches!(cmd.as_str(), "open_website" | "open_support" | "open_meet" | "open_release_notes") {
            continue;
        }
        if let Err(e) = d.try_call(&cmd, json!({})) {
            assert!(!e.message.starts_with("Unbekannter Befehl"), "{cmd} is not implemented");
        }
    }
}

#[test]
fn nothing_is_readable_on_disk_without_the_key() {
    let d = Device::new();
    let key = d.setup("Praxis Sonnenblume", "Laptop");
    let logo = d.call("blob_put", json!({"name": "logo.png", "mime": "image/png", "data": b64(TINY_PNG)}));
    assert_shape("BlobRef", &logo);
    assert_eq!(d.code("blob_put", json!({"name": "leer.png", "mime": "image/png", "data": ""})), "invalid");
    let practice = d.save("practice", None, json!({"logo": logo, "default_fee": "95.00"}));
    assert_eq!(practice["logo"], logo, "the UI never sees the blob key");
    let got = d.call("blob_get", json!({"id": logo["id"]}));
    assert_eq!((unb64(got["data"].as_str().unwrap()), got["mime"].as_str(), got["name"].as_str()), (TINY_PNG.to_vec(), Some("image/png"), Some("logo.png")));
    assert_eq!(d.code("blob_get", json!({"id": "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b"})), "not_found");

    let client = d.client("Zacharias", "Unverwechselbar", json!({"email": "zach@example.at", "diagnosis": "F43.2"}));
    let session = d.save("session", None, json!({"client_id": client, "date": "2026-11-20", "minutes": 50}));
    let field = d.list("session_field")[0]["id"].as_str().unwrap().to_string();
    d.save("session", Some(session["id"].as_str().unwrap()), json!({"entries": {field: {"text": "Hochvertrauliche Notiz Quittenmarmelade"}}}));
    let invoice = d.save("invoice", None, json!({"client_id": client}));
    let fin = d.call("invoice_finalize", json!({"id": invoice["id"]}));
    let pdf = unb64(d.call("invoice_pdf", json!({"id": fin["id"]}))["pdf"].as_str().unwrap());
    assert!(pdf_text(&pdf).contains("Zacharias Unverwechselbar"));
    let password = d.call("get", json!({"type": "client", "id": client}))["invoice_password"].as_str().unwrap().to_string();
    d.call("lock", json!({}));

    let all = files(&d.data_dir());
    let names: Vec<String> = all.iter().map(|(p, _)| p.strip_prefix(d.data_dir()).unwrap().to_string_lossy().into_owned()).collect();
    assert!(names.contains(&"vault.json".to_string()) && names.contains(&"practice.db".to_string()), "{names:?}");
    assert!(names.iter().filter(|n| n.starts_with("blobs/")).count() >= 2, "logo and invoice PDF are blobs: {names:?}");
    let key_text = key.replace('-', "");
    for (path, bytes) in &all {
        for secret in ["Zacharias", "Unverwechselbar", "Quittenmarmelade", "Sonnenblume", "zach@example.at", "F43.2", password.as_str(), key.as_str(), key_text.as_str(), &key[..9], "SQLite format 3", "%PDF", "geheim"] {
            assert!(!contains(bytes, secret.as_bytes()), "{secret:?} is readable in {}", path.display());
        }
        assert!(!contains(bytes, &TINY_PNG[..16]), "the logo is readable in {}", path.display());
    }
    let db = all.iter().find(|(p, _)| p.ends_with("practice.db")).unwrap();
    assert!(db.1.len() >= 4096 && !db.1.starts_with(b"SQLite format 3"));
    // The device's own name is the only thing kept in clear (shown on the unlock screen).
    let settings = all.iter().find(|(p, _)| p.ends_with("device.json")).unwrap();
    assert!(contains(&settings.1, b"Laptop"));
}

#[test]
fn invoice_amount_defaults() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00", "minutes_per_unit": 50, "payment_term_days": 0}));
    let nina = d.client("Nina", "Muster", json!({}));
    let paul = d.client("Paul", "Beispiel", json!({"fee": "110.50", "pays_cash": true}));
    let kinds = d.list("session_kind");
    let kind = |name: &str| kinds.iter().find(|k| k["name"] == name).unwrap()["id"].clone();
    let defaults = |args: Value| d.call("invoice_defaults", args);
    let pick = |v: &Value| (v["kind"].as_str().unwrap().to_string(), v["units"].as_u64().unwrap(), v["amount"].as_str().unwrap().to_string(), v["payment_method"].as_str().unwrap().to_string());

    assert_eq!(pick(&defaults(json!({"client_id": nina}))), ("T".into(), 1, "90.00".into(), "U".into()));
    assert_eq!(defaults(json!({"client_id": nina}))["due_on"], Value::Null, "payment term 0 = no due date");
    assert_eq!(pick(&defaults(json!({"client_id": nina, "units": 3}))), ("T".into(), 3, "270.00".into(), "U".into()));
    assert_eq!(pick(&defaults(json!({"client_id": nina, "kind": "E", "units": 3}))), ("E".into(), 3, "90.00".into(), "U".into()), "first talk: the plain fee");
    assert_eq!(pick(&defaults(json!({"client_id": paul, "kind": "A"}))), ("A".into(), 1, "110.50".into(), "B".into()));
    assert_eq!(pick(&defaults(json!({"client_id": paul, "units": 2}))), ("T".into(), 2, "221.00".into(), "B".into()));
    assert_eq!(d.code("invoice_defaults", json!({"client_id": nina, "kind": "X"})), "invalid");
    assert_eq!(d.code("invoice_defaults", json!({"client_id": "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b"})), "not_found");

    // From a session: kind by the session kind's name, units from the minutes.
    let session = |minutes: Value, kind_id: Value| d.save("session", None, json!({"client_id": nina, "date": "2026-11-02", "minutes": minutes, "kind_id": kind_id}))["id"].clone();
    for (minutes, kind_name, expected) in [
        (json!(100), "Psychotherapie", ("T", 2, "180.00")),
        (json!(70), "Psychotherapie", ("T", 1, "90.00")),
        (json!(75), "Psychotherapie", ("T", 2, "180.00")),
        (json!(20), "Psychotherapie", ("T", 1, "90.00")),
        (json!(null), "Psychotherapie", ("T", 1, "90.00")),
        (json!(100), "Erstgespräch", ("E", 2, "90.00")),
        (json!(50), "Ausfall / Absage", ("A", 1, "90.00")),
        (json!(50), "Telefonat / Sonstiges", ("T", 1, "90.00")),
    ] {
        let got = defaults(json!({"client_id": nina, "session_id": session(minutes.clone(), kind(kind_name))}));
        assert_eq!((got["kind"].as_str().unwrap(), got["units"].as_u64().unwrap(), got["amount"].as_str().unwrap()), expected, "{minutes} {kind_name}");
    }
    // The practice default moves everyone without an own fee; a draft keeps the amount it was saved with.
    let draft = d.save("invoice", None, json!({"client_id": nina, "units": 2}));
    assert_eq!(draft["amount"], "180.00");
    d.save("practice", None, json!({"default_fee": "100"}));
    assert_eq!(defaults(json!({"client_id": nina}))["amount"], "100.00");
    assert_eq!(d.call("get", json!({"type": "invoice", "id": draft["id"]}))["amount"], "180.00");
    assert_eq!(d.call("get", json!({"type": "client", "id": nina}))["unit_fee"], "100.00");
    // With a payment term the due date follows the invoice date.
    d.save("practice", None, json!({"payment_term_days": 14}));
    let dated = d.save("invoice", None, json!({"client_id": nina, "date": "2026-12-25"}));
    assert_eq!(dated["due_on"], "2027-01-08");
    assert_eq!(d.save("invoice", Some(dated["id"].as_str().unwrap()), json!({"payment_method": "K"}))["due_on"], Value::Null);
}

#[test]
fn mail_carries_the_pdf_locked_with_the_clients_password() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let nina = d.client("Nina", "Muster", json!({"email": "nina@example.at"}));
    let kim = d.client("Kim", "Probe", json!({"gender": "N"}));
    let password = d.call("get", json!({"type": "client", "id": nina}))["invoice_password"].as_str().unwrap().to_string();

    // Nothing is finalised when the mail cannot even be tried.
    let draft = d.save("invoice", None, json!({"client_id": nina}))["id"].as_str().unwrap().to_string();
    assert_eq!(d.code("invoice_send", json!({"id": draft})), "smtp_not_configured");
    assert_eq!(d.code("smtp_test", json!({"to": "ich@example.at"})), "smtp_not_configured");
    d.smtp();
    let no_mail = d.save("invoice", None, json!({"client_id": kim}))["id"].as_str().unwrap().to_string();
    assert_eq!(d.code("invoice_send", json!({"id": no_mail})), "no_email");
    for id in [&draft, &no_mail] {
        assert_eq!(d.call("get", json!({"type": "invoice", "id": id}))["status"], "entwurf");
    }
    assert!(d.list("mail_log").is_empty());

    // The server refuses the login: the invoice is final, not sent, and the log says why.
    d.mailer.fail.store(true, Ordering::SeqCst);
    let error = d.try_call("invoice_send", json!({"id": draft})).unwrap_err();
    assert_eq!(error.code, "smtp_failed");
    assert!(error.message.contains("abgeschlossen") && error.message.contains("535"), "{}", error.message);
    let failed = d.call("get", json!({"type": "invoice", "id": draft}));
    assert_eq!((failed["locked"].as_bool(), failed["not_sent"].as_bool(), failed["sent_at"].clone(), failed["status"].as_str()), (Some(true), Some(true), Value::Null, Some("offen")));
    let number = failed["number"].as_i64().unwrap();
    let log = d.list("mail_log");
    assert_eq!(log.len(), 1);
    assert_shape("MailLog", &log[0]);
    assert_eq!((log[0]["ok"].as_bool(), log[0]["kind"].as_str(), log[0]["recipient"].as_str(), log[0]["invoice_id"].as_str()), (Some(false), Some("rechnung"), Some("nina@example.at"), Some(draft.as_str())));
    assert!(log[0]["error"].as_str().unwrap().contains("535"));
    assert_eq!(d.code("smtp_test", json!({"to": "ich@example.at"})), "smtp_failed");
    assert_eq!(d.code("smtp_test", json!({"to": "keine adresse"})), "invalid");

    // "Erneut senden": same number, same PDF.
    d.mailer.fail.store(false, Ordering::SeqCst);
    d.save("practice", None, json!({"mail_copy": true}));
    let sent = d.call("invoice_send", json!({"id": draft}));
    assert_shape("Invoice", &sent);
    assert_eq!((sent["number"].as_i64(), sent["not_sent"].as_bool(), sent["sent_to"].as_str()), (Some(number), Some(false), Some("nina@example.at")));
    assert!(sent["sent_at"].is_string());
    assert_eq!(d.code("invoice_send", json!({"id": draft})), "already_sent");
    let mails = d.mailer.sent.lock().unwrap().clone();
    assert_eq!(mails.len(), 1);
    let (config, mail) = &mails[0];
    assert_eq!((config.host.as_str(), config.port, config.user.as_str(), config.password.as_str()), ("mail.example.at", 587, "rechnungen@example.at", "geheim-smtp"));
    assert_eq!((mail.to.as_str(), mail.from_email.as_str(), mail.bcc.as_deref()), ("nina@example.at", "rechnungen@example.at", Some("rechnungen@example.at")));
    assert!(mail.subject.starts_with(&format!("Rechnung {number} vom ")));
    assert!(mail.body.starts_with("Sehr geehrte Frau Muster,\n\nanbei erhalten Sie die Honorarnote"), "{}", mail.body);
    assert!(!mail.body.contains('{'));
    let attachment = mail.attachment.as_ref().unwrap();
    assert_eq!((attachment.filename.clone(), attachment.mime.as_str()), (format!("{number}.pdf"), "application/pdf"));
    // The attachment opens only with the client's password …
    let locked = lopdf::Document::load_mem(&attachment.data).unwrap();
    assert!(locked.authenticate_user_password(&password).is_ok());
    for wrong in ["", "falsch", &password.to_uppercase()] {
        assert!(lopdf::Document::load_mem(&attachment.data).unwrap().authenticate_user_password(wrong).is_err(), "{wrong:?}");
    }
    assert!(!contains(&attachment.data, b"Nina Muster"));
    // … and is the stored invoice.
    let opened = lopdf::Document::load_mem_with_options(&attachment.data, lopdf::LoadOptions::with_password(&password)).unwrap();
    let pages: Vec<u32> = opened.get_pages().keys().copied().collect();
    assert!(opened.extract_text(&pages).unwrap().contains(&number.to_string()));
    let log = d.list("mail_log");
    assert_eq!(log.len(), 3, "failed invoice mail, failed test mail, sent invoice mail");
    assert_eq!((log[0]["ok"].as_bool(), log[0]["copy"].as_bool()), (Some(true), Some(true)));

    // Cash: the other text; a test mail has no attachment.
    let cash = d.save("invoice", None, json!({"client_id": nina, "payment_method": "B"}))["id"].as_str().unwrap().to_string();
    let sent = d.call("invoice_send", json!({"id": cash}));
    assert_eq!((sent["status"].as_str(), sent["number"].as_i64()), (Some("bar"), Some(number + 1)));
    d.call("smtp_test", json!({"to": "ich@example.at"}));
    let mails = d.mailer.sent.lock().unwrap().clone();
    assert!(mails[1].1.body.contains("im Anhang finden Sie die Rechnung"));
    assert!(mails[2].1.attachment.is_none() && mails[2].1.bcc.is_none());
    assert_eq!(d.list("mail_log")[0]["kind"], "test");
}

#[test]
fn clipboard_is_cleared_only_if_it_still_holds_the_password() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let nina = d.client("Nina", "Muster", json!({}));
    d.call("copy_invoice_password", json!({"client_id": nina}));
    d.core.tick();
    assert!(d.host.clipboard.lock().unwrap().as_deref().is_some_and(|c| !c.is_empty()), "not cleared before the minute is over");
}

#[test]
fn session_durations_kind_keys_and_invoice_settings() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00", "minutes_per_unit": 50}));
    // A new practice starts with two durations and a key per kind; the list shows units by default.
    let durations = d.list("session_duration");
    durations.iter().for_each(|x| assert_shape("SessionDuration", x));
    assert_eq!(durations.iter().map(|x| (x["units"].as_u64().unwrap(), x["minutes"].as_u64().unwrap())).collect::<Vec<_>>(), [(1, 50), (2, 100)]);
    let kinds = d.list("session_kind");
    assert_eq!(kinds.iter().map(|k| k["key"].as_str().unwrap()).collect::<Vec<_>>(), ["P", "E", "A", "T"]);
    let practice = d.call("get", json!({"type": "practice"}));
    assert_eq!((practice["session_measure"].clone(), practice["invoice_font"].clone(), practice["signature_align"].clone()), (json!("units"), json!("DejaVu Sans"), json!("left")));
    assert_eq!(practice["fonts"].as_array().unwrap().len(), 6);
    for bad in [json!({"session_measure": "hours"}), json!({"invoice_font": "Comic Sans"}), json!({"signature_align": "top"})] {
        assert_eq!(d.code("save", json!({"type": "practice", "fields": bad})), "invalid");
    }
    d.save("practice", None, json!({"invoice_font": "Libertinus Serif", "signature_align": "right", "session_measure": "minutes"}));

    // Durations: units unique, fee optional; a 90-minute double session with its own fee.
    assert_eq!(d.code("save", json!({"type": "session_duration", "fields": {"units": 2, "minutes": 90}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "session_duration", "fields": {"units": 0, "minutes": 90}})), "invalid");
    let three = d.save("session_duration", None, json!({"units": 3, "minutes": 150, "fee": "250.00"}));
    assert_shape("SessionDuration", &three);
    // Kind keys: one letter, unique, stored upper case; an invoice text with variables.
    assert_eq!(d.code("save", json!({"type": "session_kind", "fields": {"name": "Gruppe", "key": "p"}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "session_kind", "fields": {"name": "Gruppe", "key": "GR"}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "session_kind", "fields": {"name": "Gruppe", "key": "g", "invoice_text": "${unbekannt}"}})), "invalid");
    let therapy = kinds[0]["id"].as_str().unwrap();
    let k = d.save("session_kind", Some(therapy), json!({"invoice_text": "Einzelsetting, <b>${betrag}</b>"}));
    assert_eq!(k["key"], "P");

    // A session takes units; without minutes they come from the duration; units drive the invoice.
    let nina = d.client("Nina", "Muster", json!({}));
    let s = d.save("session", None, json!({"client_id": nina, "date": "2026-11-02", "units": 3, "kind_id": therapy}));
    assert_shape("Session", &s);
    assert_eq!((s["units"].clone(), s["minutes"].clone(), s["invoice_id"].clone()), (json!(3), json!(150), Value::Null));
    let old = d.save("session", None, json!({"client_id": nina, "date": "2026-11-03", "minutes": 100}));
    assert_eq!(old["units"], 2, "older sessions: units from the minutes");
    let got = d.call("invoice_defaults", json!({"client_id": nina, "session_id": s["id"]}));
    assert_eq!((got["units"].clone(), got["amount"].clone()), (json!(3), json!("250.00")), "the duration's fee");
    let two = d.call("invoice_defaults", json!({"client_id": nina, "session_id": old["id"]}));
    assert_eq!(two["amount"], "180.00", "no fee on the duration: fee per unit × units");
    let paul = d.client("Paul", "Beispiel", json!({"fee": "110.00"}));
    assert_eq!(d.call("invoice_defaults", json!({"client_id": paul, "units": 3}))["amount"], "330.00", "an own fee goes first");

    // The invoice from the session prints the kind's text and the duration's minutes, in the chosen font.
    let inv = d.save("invoice", None, json!({"client_id": nina, "session_id": s["id"]}));
    let pdf = d.call("invoice_pdf", json!({"id": inv["id"]}));
    let bytes = unb64(pdf["pdf"].as_str().unwrap());
    let text = pdf_text(&bytes);
    assert!(text.contains("Einzelsetting, 250,00 €") && text.contains("150 Minuten"), "{text}");
    assert!(String::from_utf8_lossy(&bytes).contains("LibertinusSerif"));
    // An invoice without a session link (imported) belongs to the session of that client and day.
    let loose = d.save("invoice", None, json!({"client_id": nina, "date": "2026-11-03"}));
    assert_eq!(d.call("get", json!({"type": "session", "id": old["id"]}))["invoice_id"], loose["id"]);
    assert_eq!(d.call("get", json!({"type": "session", "id": s["id"]}))["invoice_id"], inv["id"]);
}

#[test]
fn closed_files_imported_invoices_and_diagnosis_paragraph() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    // "Abgeschlossen" is a plain checkbox; an old end date in an import also counts as closed.
    d.call("import_run", json!({"kind": "clients", "text": "Nachname;Vorname;Abschluss;Diagnose\nMuster;Nina;01.02.2026;F32.1\nBeispiel;Paul;;\n"}));
    let clients = d.list("client");
    clients.iter().for_each(|c| assert_shape("Client", c));
    let nina = clients.iter().find(|c| c["first_name"] == "Nina").unwrap();
    let paul = clients.iter().find(|c| c["first_name"] == "Paul").unwrap();
    assert_eq!((nina["closed"].clone(), paul["closed"].clone()), (json!(true), json!(false)));
    let nina_id = nina["id"].as_str().unwrap().to_string();
    assert_eq!(d.save("client", Some(&nina_id), json!({"closed": false}))["closed"], false);
    let active = d.call("list", json!({"type": "client", "filter": "active"}));
    assert_eq!(active.as_array().unwrap().len(), 2);

    // Files on clients and sessions: up to 20 MB as an attachment, an image upload stays at 5 MB.
    let big = vec![7u8; 6 * 1024 * 1024];
    assert_eq!(d.code("blob_put", json!({"name": "scan.pdf", "mime": "application/pdf", "data": b64(&big)})), "invalid");
    let file = d.call("blob_put", json!({"name": "scan.pdf", "mime": "application/pdf", "data": b64(&big), "purpose": "file"}));
    let c = d.save("client", Some(&nina_id), json!({"files": [file.clone()]}));
    assert_eq!(c["files"], json!([file.clone()]));
    let note = d.call("blob_put", json!({"name": "notiz.txt", "mime": "text/plain", "data": b64(b"hallo"), "purpose": "file"}));
    let s = d.save("session", None, json!({"client_id": nina_id, "date": "2026-11-02", "files": [note.clone()]}));
    assert_shape("Session", &s);
    assert_eq!(s["files"][0]["name"], "notiz.txt");
    assert_eq!(d.code("save", json!({"type": "session", "id": s["id"], "fields": {"files": [{"id": "nope"}]}})), "not_found");
    let out = d.data_dir().parent().unwrap().join("export-notiz.txt");
    d.call("file_export", json!({"id": note["id"], "filename": "notiz.txt", "path": out.to_string_lossy()}));
    assert_eq!(std::fs::read(&out).unwrap(), b"hallo");
    let s = d.save("session", Some(s["id"].as_str().unwrap()), json!({"files": []}));
    assert_eq!(s["files"], json!([]));

    // A kind with "Diagnose auf Rechnung" prefills the invoice's "Diagnose" switch.
    let kinds = d.list("session_kind");
    kinds.iter().for_each(|k| assert_shape("SessionKind", k));
    let therapy = kinds[0]["id"].as_str().unwrap();
    d.save("session_kind", Some(therapy), json!({"invoice_diagnosis": true}));
    d.save("practice", None, json!({"show_diagnosis": false}));
    let s2 = d.save("session", None, json!({"client_id": nina_id, "date": "2026-11-09", "kind_id": therapy}));
    let inv = d.save("invoice", None, json!({"client_id": nina_id, "session_id": s2["id"]}));
    let text = pdf_text(&unb64(d.call("invoice_pdf", json!({"id": inv["id"]}))["pdf"].as_str().unwrap()));
    assert!(text.contains("ICD-10 Diagnose(n): F32.1"), "{text}");
    let inv = d.save("invoice", Some(inv["id"].as_str().unwrap()), json!({"print_diagnosis": false}));
    let text = pdf_text(&unb64(d.call("invoice_pdf", json!({"id": inv["id"]}))["pdf"].as_str().unwrap()));
    assert!(!text.contains("F32.1"), "the invoice's own no wins: {text}");
    // The kind's name is the "Dienstleistung" of new invoices, several lines allowed; existing ones keep theirs.
    let k = d.save("session_kind", Some(therapy), json!({"name": "Psychotherapie  \n(Paarsetting)\n"}));
    assert_eq!(k["name"], "Psychotherapie\n(Paarsetting)");
    let text = pdf_text(&unb64(d.call("invoice_pdf", json!({"id": inv["id"]}))["pdf"].as_str().unwrap()));
    assert!(!text.contains("(Paarsetting)"), "{text}");
    let s3 = d.save("session", None, json!({"client_id": nina_id, "date": "2026-11-16", "kind_id": therapy}));
    let inv3 = d.save("invoice", None, json!({"client_id": nina_id, "session_id": s3["id"]}));
    let text = pdf_text(&unb64(d.call("invoice_pdf", json!({"id": inv3["id"]}))["pdf"].as_str().unwrap()));
    assert!(text.contains("(Paarsetting)") && !text.contains("Einzelpsychotherapie"), "{text}");
    assert_eq!(d.code("save", json!({"type": "session_kind", "id": therapy, "fields": {"name": " \n "}})), "invalid");

    // Imported invoices stay editable (number and final state stay); app-finalised ones stay locked.
    d.call("import_run", json!({"kind": "invoices", "text": "Kürzel;Rechnungsnummer;Rechnungsdatum;Betrag\nNiMu;2025001;03.02.2025;90,00\n"}));
    let old = d.list("invoice").into_iter().find(|i| i["number"] == 2025001).unwrap();
    assert_shape("Invoice", &old);
    assert_eq!((old["imported"].clone(), old["locked"].clone()), (json!(true), json!(true)));
    let edited = d.save("invoice", Some(old["id"].as_str().unwrap()), json!({"amount": "95.00", "remarks": "korrigiert"}));
    assert_eq!((edited["amount"].clone(), edited["number"].clone(), edited["locked"].clone()), (json!("95.00"), json!(2025001), json!(true)));
    d.call("invoice_finalize", json!({"id": inv["id"]}));
    assert_eq!(d.code("save", json!({"type": "invoice", "id": inv["id"], "fields": {"amount": "1.00"}})), "invoice_locked");

    // Page sizes of the lists: 0 = all, at most 10000.
    let p = d.save("practice", None, json!({"page_size_clients": 25, "page_size_sessions": 0}));
    assert_eq!((p["page_size_clients"].clone(), p["page_size_sessions"].clone(), p["page_size_invoices"].clone()), (json!(25), json!(0), json!(100)));
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"page_size_invoices": 20000}})), "invalid");
}

#[test]
fn decimal_units_kind_labels_and_sittings() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00", "minutes_per_unit": 50, "payment_term_days": 0}));
    // Default kinds carry a label and "zählt als Sitzung" (Ausfall does not).
    let kinds = d.list("session_kind");
    kinds.iter().for_each(|k| assert_shape("SessionKind", k));
    let pick = |k: &Value| (k["label"].as_str().unwrap().to_string(), k["counts_session"].as_bool().unwrap());
    assert_eq!(
        kinds.iter().map(pick).collect::<Vec<_>>(),
        [("Psychotherapie".into(), true), ("Erstgespräch".into(), true), ("Ausfall".into(), false), ("Telefonat".into(), true)]
    );
    let (therapy, cancel) = (kinds[0]["id"].as_str().unwrap(), kinds[2]["id"].as_str().unwrap());
    assert_eq!(d.code("save", json!({"type": "session_kind", "id": therapy, "fields": {"label": "x".repeat(61)}})), "invalid");
    let k = d.save("session_kind", Some(therapy), json!({"label": "  Einzel   PT "}));
    assert_eq!(k["label"], "Einzel PT");

    // Durations: 1,25 allowed and unique; whole units stay JSON integers.
    let quarter = d.save("session_duration", None, json!({"units": 1.25, "minutes": 60}));
    assert_eq!(quarter["units"], json!(1.25));
    assert!(d.list("session_duration")[0]["units"].is_u64(), "whole units stay an integer");
    assert_eq!(d.code("save", json!({"type": "session_duration", "fields": {"units": 1.25, "minutes": 70}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "session_duration", "fields": {"units": "1,25", "minutes": 70}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "session_duration", "fields": {"units": 1.255, "minutes": 70}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "session_duration", "fields": {"units": 100, "minutes": 70}})), "invalid");

    // Amount = fee × units rounded to cents; the duration's minutes for 1,25.
    let nina = d.client("Nina", "Muster", json!({}));
    assert_eq!(d.call("invoice_defaults", json!({"client_id": nina, "units": 1.5}))["amount"], "135.00");
    assert_eq!(d.call("invoice_defaults", json!({"client_id": nina, "units": 1.25}))["amount"], "112.50");
    let odd = d.client("Otto", "Ungerade", json!({"fee": "85.50"}));
    assert_eq!(d.call("invoice_defaults", json!({"client_id": odd, "units": 1.25}))["amount"], "106.88", "106,875 rounds half up");
    let s = d.save("session", None, json!({"client_id": nina, "date": "2026-11-02", "units": 1.25, "kind_id": therapy}));
    assert_eq!((s["units"].clone(), s["minutes"].clone()), (json!(1.25), json!(60)));
    let s2 = d.save("session", None, json!({"client_id": nina, "date": "2026-11-03", "units": 1.5}));
    assert_eq!((s2["units"].clone(), s2["minutes"].clone()), (json!(1.5), json!(75)), "no duration: units × minutes per unit");
    d.save("session", None, json!({"client_id": nina, "date": "2026-11-04", "units": 1, "kind_id": cancel}));
    d.save("session", None, json!({"client_id": nina, "date": "2026-11-05", "minutes": 100, "kind_id": kinds[1]["id"]}));
    let c = d.call("get", json!({"type": "client", "id": nina}));
    assert_shape("Client", &c);
    assert_eq!((c["sitting_count"].clone(), c["unit_total"].clone()), (json!(3), json!(4.75)), "Ausfall does not count; 1,25 + 1,5 + 2");
    assert_eq!(c["session_count"], 2, "treatment: Psychotherapie and the session without kind (Erstgespräch, Ausfall do not count)");

    // The invoice keeps 1,25 units and prints them with a comma.
    let inv = d.save("invoice", None, json!({"client_id": nina, "session_id": s["id"]}));
    assert_eq!((inv["units"].clone(), inv["amount"].clone()), (json!(1.25), json!("112.50")));
    assert_eq!(d.code("save", json!({"type": "invoice", "id": inv["id"], "fields": {"units": 0}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "invoice", "id": inv["id"], "fields": {"units": 1000}})), "invalid");
    let wide = d.save("invoice", Some(inv["id"].as_str().unwrap()), json!({"units": 999.99}));
    assert_eq!(wide["units"], json!(999.99));
    d.save("invoice", Some(inv["id"].as_str().unwrap()), json!({"units": 1.25}));
    let pdf = d.call("invoice_pdf", json!({"id": inv["id"]}));
    let text = pdf_text(&unb64(pdf["pdf"].as_str().unwrap()));
    assert!(text.contains("1,25 Einheit(en)") && text.contains("60 Minuten"), "{text}");

    // Import: "1,5" and "1.5" both read as 1,5 units.
    let csv = "Klient;Datum;Einheiten\nMuster Nina;01.10.2026;1,5\nMuster Nina;02.10.2026;1.5\n";
    let p = d.call("import_preview", json!({"kind": "sessions", "text": csv, "match_by": "name"}));
    assert_eq!(p["rows"].as_array().unwrap().iter().map(|r| r["values"]["units"].clone()).collect::<Vec<_>>(), [json!("1.5"), json!("1.5")], "{p}");
    d.call("import_run", json!({"kind": "sessions", "text": csv, "match_by": "name"}));
    let imported: Vec<Value> = d.list("session").into_iter().filter(|x| x["date"].as_str().unwrap().starts_with("2026-10")).collect();
    assert_eq!(imported.iter().map(|x| x["units"].clone()).collect::<Vec<_>>(), [json!(1.5), json!(1.5)]);
}
