//! 0.5.3 feature tests:
//! - Zahlungserinnerung filename (`Zahlungserinnerung-<nr>.pdf`), per-kind Du/Sie mail templates,
//!   `reminder_attachment` (`reminder_pdf` vs `invoice_pdf`), `reminder_mail_preview`, editable `reminder_text_1`
//! - Client `medical_seen_note`
//! - Offline `de_AT` `spellcheck_check`
//! - Sync daily auto-backup (local + cloud upload, `backup_list`, `backup_download`, offline restore)

mod common;

use common::Device;
use easyprax_sync::spawn_test_server;
use serde_json::json;

#[test]
fn zahlungserinnerungen_templates_filenames_and_invoice_attachment_mode() {
    let d = Device::new();
    d.setup("Praxis Erinnerung", "Laptop");
    d.save("practice", None, json!({
        "smtp_host": "mail.example.at",
        "sender_email": "praxis@example.at",
        "reminder_text_1": "Eigener Erinnerungstext aus den Einstellungen.",
    }));

    // Default templates cover all 4 kinds (Du & Sie each = 8 templates).
    let tpls = d.list("mail_template");
    assert_eq!(tpls.len(), 8);
    for kind in ["invoice", "reminder_1", "reminder_2", "reminder_3"] {
        let of_kind: Vec<_> = tpls.iter().filter(|t| t["kind"] == kind).collect();
        assert_eq!(of_kind.len(), 2, "expected Du & Sie for {kind}");
        assert_eq!(of_kind.iter().filter(|t| t["is_default"] == true).count(), 1);
    }

    // Du client picks Du reminder template automatically.
    let du_inv_tpl = tpls.iter().find(|t| t["kind"] == "invoice" && t["informal"] == true).unwrap()["id"].as_str().unwrap().to_string();
    let cid = d.client("Nina", "Muster", json!({"email": "nina@example.at", "gender": "F", "mail_template_id": du_inv_tpl}));
    let inv = d.save("invoice", None, json!({"client_id": cid, "date": "2026-01-10", "amount": "100.00"}));
    let iid = inv["id"].as_str().unwrap().to_string();
    let fin = d.call("invoice_finalize", json!({"id": iid}));
    let num = fin["number"].as_i64().unwrap();

    // Level 1 uses configured `reminder_text_1` and filename `Zahlungserinnerung-<num>.pdf`.
    let r1 = d.call("reminder_create", json!({"invoice_id": iid}));
    assert_eq!(r1["body"], "Eigener Erinnerungstext aus den Einstellungen.");
    let r1_id = r1["id"].as_str().unwrap().to_string();
    let pdf1 = d.call("reminder_pdf", json!({"id": r1_id}));
    assert_eq!(pdf1["filename"], format!("Zahlungserinnerung-{num}.pdf"));

    // Preview uses Du reminder_1 template + Zahlungserinnerung PDF by default.
    let prev1 = d.call("reminder_mail_preview", json!({"id": r1_id}));
    assert_eq!(prev1["attachment"], format!("Zahlungserinnerung-{num}.pdf"));
    assert_eq!(prev1["uses_invoice_pdf"], false);
    assert!(prev1["body"].as_str().unwrap().contains("Liebe Nina"), "expected Du salutation: {}", prev1["body"]);

    // Switch attachment mode to `invoice_pdf`: level 1 attaches original invoice PDF.
    d.save("practice", None, json!({"reminder_attachment": "invoice_pdf"}));
    let prev1_inv = d.call("reminder_mail_preview", json!({"id": r1_id}));
    assert_eq!(prev1_inv["attachment"], format!("{num}.pdf"));
    assert_eq!(prev1_inv["uses_invoice_pdf"], true);

    d.call("reminder_send", json!({"id": r1_id, "mode": "smtp"}));
    let sent = d.mailer.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.attachment.as_ref().unwrap().filename, format!("{num}.pdf"));
    drop(sent);

    // Level 2 always uses `Mahnung-1-<num>.pdf` even when level-1 mode is `invoice_pdf`.
    let r2 = d.call("reminder_create", json!({"invoice_id": iid}));
    let r2_id = r2["id"].as_str().unwrap().to_string();
    let prev2 = d.call("reminder_mail_preview", json!({"id": r2_id}));
    assert_eq!(prev2["attachment"], format!("Mahnung-1-{num}.pdf"));
    assert_eq!(prev2["uses_invoice_pdf"], false);
}

#[test]
fn client_medical_seen_note_persists_and_clears_when_unchecked() {
    let d = Device::new();
    d.setup("Praxis Notiz", "Laptop");
    let cid = d.client("Anna", "Berger", json!({
        "medical_seen": true,
        "medical_seen_note": "15.01.2026 in der Praxis vorgelegt",
    }));
    let loaded = d.call("get", json!({"type": "client", "id": cid}));
    assert_eq!(loaded["medical_seen"], true);
    assert_eq!(loaded["medical_seen_note"], "15.01.2026 in der Praxis vorgelegt");

    let unchecked = d.save("client", Some(&cid), json!({"medical_seen": false}));
    assert_eq!(unchecked["medical_seen"], false);
    assert_eq!(unchecked["medical_seen_note"], "");
}

#[test]
fn spellcheck_check_command_works_offline() {
    let d = Device::new();
    d.setup("Praxis Sprache", "Laptop");
    let ok = d.call("spellcheck_check", json!({"text": "Die Klient:in kam im Jänner zur Psychotherapie."}));
    assert_eq!(ok["errors"].as_array().unwrap().len(), 0);
    let bad = d.call("spellcheck_check", json!({"text": "Die Sitzung war erfogreich."}));
    let errs = bad["errors"].as_array().unwrap();
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0]["word"], "erfogreich");
    assert!(errs[0]["suggestions"].as_array().unwrap().iter().any(|s| s == "erfolgreich"));

    assert_eq!(d.call("spellcheck_autocorrect", json!({"word": "udn"}))["replacement"], "und");
    assert_eq!(d.call("spellcheck_autocorrect", json!({"word": "THerapie"}))["replacement"], "Therapie");
    assert_eq!(d.call("spellcheck_autocorrect", json!({"word": "Psychoterapie"}))["replacement"], "Psychotherapie");
    assert!(d.call("spellcheck_autocorrect", json!({"word": "Psychotherapie"}))["replacement"].is_null());
}

#[test]
fn sync_daily_auto_backup_uploads_to_cloud_and_restores_offline() {
    let server = spawn_test_server();
    let d = Device::new();
    let rk = d.setup("Praxis Cloud Backup", "Laptop");
    d.call("sync_configure", json!({"server_url": server.url}));
    d.sync();

    let cid = d.client("Lukas", "Weber", json!({"email": "lukas@example.at"}));
    d.sync();

    // Run auto-backup -> writes locally and uploads encrypted .easyprax to sync server.
    let res = d.call("backup_auto_run", json!({}));
    assert_eq!(res["cloud_uploaded"], true);
    let date = res["date"].as_str().unwrap().to_string();

    let status = d.call("backup_status", json!({}));
    assert_eq!(status["sync_active"], true);
    assert_eq!(status["due"], false);
    assert_eq!(status["last_cloud_backup"], date);

    let list = d.call("backup_list", json!({}));
    let backups = list["backups"].as_array().unwrap();
    assert_eq!(backups.len(), 1);
    assert_eq!(backups[0]["date"], date);
    assert_eq!(backups[0]["local"], true);
    assert_eq!(backups[0]["cloud"], true);

    // Delete local cache so `backup_download` must fetch from Sync cloud, then restore offline on a fresh device!
    let _ = std::fs::remove_dir_all(d.data_dir().join("auto-backups"));
    let tmp = tempfile::tempdir().unwrap();
    let dl_path = tmp.path().join("from-cloud.easyprax");
    d.call("backup_download", json!({"date": date, "path": dl_path.to_string_lossy()}));
    assert!(dl_path.is_file());

    let fresh = Device::new();
    fresh.call("backup_restore", json!({
        "path": dl_path.to_string_lossy(),
        "recovery_key": rk,
        "passphrase": "neues langes passwort 456",
        "device_label": "Neuer PC",
    }));
    let restored = fresh.call("get", json!({"type": "client", "id": cid}));
    assert_eq!(restored["first_name"], "Lukas");
    assert_eq!(restored["last_name"], "Weber");
}
