//! End-to-end integration tests for easyPrax 0.5 Stage 2B:
//! - Report templates (6 seeded defaults, validation rejecting unknown vars & clinical vars in ZB)
//! - Two-pass injection-safe template engine (client name containing `${svnr}` stays literal), `${g:m|f|n}`,
//!   ZB appointment time auto-fill, finalize lock + PDF blob + export + multi-device merge lock
//! - Status Psychicus (14 seeded AMDP categories, `status_compose`, auto-compose on save)
//! - Test catalogue (38 seeded procedures) & `test_result` formatting inside reports
//! - Insurance applications (ÖGK Bundesland requirement, mutually exclusive approved/rejected, Datenblatt PDF),
//!   auto-synced `approved_quota` feeding client quota summary (`quota_approved`, `quota_covered`, `quota_left`,
//!   `quota_over`), blank `insurer_form` PDF magic validation, and all 4 `reports_reminders` rules
//! - Waitlist (create, reorder, convert to client), `client_group` linked to session & appointment,
//!   `client_field` & `Client.custom_fields`, `client_chronology` merging all event types, `client_notes_text`,
//!   appointment `no_show` status, `client_destroy` (unlinks group + removes finalized report PDF blob),
//!   `wipe`, and GDPR ZIP export covering all new types!

mod common;

use std::io::Read;

use base64::Engine;
use common::{pair, Device, PASSPHRASE};
use serde_json::{json, Value};

fn unb64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

fn pdf_text(pdf: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).unwrap_or_default()
}

#[test]
fn seeded_defaults_and_template_validation_and_injection_safe_prefill() {
    let d = Device::new();
    d.setup("Praxis Berichte", "Laptop");
    d.save("practice", None, json!({
        "address": "Musterstraße 1/2, 1020 Wien",
        "letterhead": "Mag. Anna Muster\nPsychotherapeutin",
        "therapy_method": "Verhaltenstherapie",
    }));

    // Verify all 3 default seed sets: 6 templates, 14 AMDP categories, 38 test procedures.
    let templates = d.list("report_template");
    assert_eq!(templates.len(), 6);
    assert_eq!(templates[0]["kind"], "ZB");
    assert_eq!(templates[2]["kind"], "BF");
    assert_eq!(templates[4]["kind"], "TB");

    let cats = d.list("status_category");
    assert_eq!(cats.len(), 14);
    assert_eq!(cats[0]["name"], "Äußeres Erscheinungsbild und Kontakt");
    assert_eq!(cats[13]["name"], "Suizidalität");

    let tests = d.list("test_catalog_entry");
    assert_eq!(tests.len(), 38);
    assert_eq!(tests[0]["name"], "BDI-II (Beck-Depressions-Inventar)");
    assert_eq!(tests[37]["name"], "ADOS-2");

    // Template validation: reject unknown variable and clinical variable in ZB.
    assert_eq!(
        d.code("save", json!({"type": "report_template", "fields": {"kind": "BR", "name": "Bad", "body": "Hallo ${gibtsnicht}"}})),
        "invalid"
    );
    assert_eq!(
        d.code("save", json!({"type": "report_template", "fields": {"kind": "ZB", "name": "BadZB", "body": "Diagnose ${diagnosen}"}})),
        "invalid"
    );
    assert_eq!(
        d.code("save", json!({"type": "report_template", "fields": {"kind": "ZB", "name": "BadZB2", "body": "SVNR ${svnr}"}})),
        "invalid"
    );
    // Valid ZB template passes.
    let ok_zb = d.save("report_template", None, json!({
        "kind": "ZB",
        "name": "Kurz-ZB",
        "title": "Bestätigung",
        "body": "${anredename} war am ${termin_datum} von ${termin_von} bis ${termin_bis} da. ${g:Er|Sie|Die Person} kam pünktlich."
    }));
    assert_eq!(ok_zb["kind"], "ZB");

    // Create a client whose name contains hostile template syntax `${svnr}` and `${g:X|Y}`!
    let cid = d.client("Nina ${svnr}", "Muster ${g:X|Y}", json!({
        "gender": "F",
        "title_pre": "Mag.",
        "birth_date": "1988-03-14",
        "svnr": "1234",
        "insurer": "ÖGK",
        "occupation": "Lehrerin",
        "street": "Beispielgasse 3",
        "zip_code": "1020",
        "city": "Wien",
        "diagnosis": "F32.1, F41.1",
        "started_on": "2026-01-05",
    }));

    // Add sessions, a Status Psychicus finding, a TestResult, and a single active appointment on 2026-06-15.
    d.save("session", None, json!({"client_id": cid, "date": "2026-02-01", "minutes": 50}));
    d.save("session", None, json!({"client_id": cid, "date": "2026-05-10", "minutes": 50}));

    let composed = d.call("status_compose", json!({
        "selections": {
            "Bewusstsein": ["wach und bewusstseinsklar."],
            "Affektivität": ["Stimmung gedrückt", "ängstlich"],
            "Zusatz": ["ruhig"]
        }
    }));
    let composed_text = composed["text"].as_str().unwrap();
    assert_eq!(
        composed_text,
        "Bewusstsein: wach und bewusstseinsklar.\nAffektivität: Stimmung gedrückt, ängstlich.\nZusatz: ruhig."
    );
    // Saving StatusFinding with empty text auto-composes from selections!
    let sf = d.save("status_finding", None, json!({
        "client_id": cid,
        "date": "2026-05-10",
        "selections": {
            "Bewusstsein": ["wach und bewusstseinsklar"],
            "Orientierung": ["zeitlich, örtlich, situativ und zur Person voll orientiert"]
        },
        "text": ""
    }));
    assert!(sf["text"].as_str().unwrap().contains("Bewusstsein: wach und bewusstseinsklar."));
    assert!(sf["text"].as_str().unwrap().contains("Orientierung: zeitlich"));

    d.save("test_result", None, json!({
        "client_id": cid,
        "name": "BDI-II (Beck-Depressions-Inventar)",
        "date": "2026-05-10",
        "scores": "Rohwert: 23\nSchweregrad: mittelgradig",
        "interpretation": "Hinweise auf mittelgradige depressive Symptomatik."
    }));

    // Single active appointment + one cancelled appointment on the same day -> ZB auto-fills from the single active one!
    d.save("appointment", None, json!({"client_id": cid, "date": "2026-06-15", "start_time": "14:00", "minutes": 50, "status": "done"}));
    d.save("appointment", None, json!({"client_id": cid, "date": "2026-06-15", "start_time": "16:00", "minutes": 50, "status": "cancelled"}));

    // Prefill ZB with only `day` -> auto-fills 14:00 to 14:50!
    let zb_pre = d.call("report_prefill", json!({
        "client_id": cid,
        "template_id": templates[0]["id"],
        "date": "2026-06-15",
        "day": "2026-06-15",
    }));
    let zb_body = zb_pre["body"].as_str().unwrap();
    assert!(zb_body.contains("15.06.2026"), "ZB date missing: {zb_body}");
    assert!(zb_body.contains("14:00"), "ZB start time auto-fill missing: {zb_body}");
    assert!(zb_body.contains("14:50"), "ZB end time auto-fill missing: {zb_body}");
    assert!(zb_body.contains("Wien, am 15.06.2026"), "ort_datum missing: {zb_body}");
    // Hostile `${g:X|Y}` in client last_name stays literal (NOT expanded to Y)!
    assert!(zb_body.contains("Frau Mag. Muster ${g:X|Y}"), "injection leaked: {zb_body}");

    // Prefill BF (Befundbericht) with ICD-10 diagnosis titles -> checks injection safety, gender, status, diagnoses.
    let bf_pre = d.call("report_prefill", json!({
        "client_id": cid,
        "template_id": templates[2]["id"],
        "date": "2026-06-15",
        "diagnosis_titles": {"F32.1": "Mittelgradige depressive Episode", "F41.1": "Generalisierte Angststörung"},
    }));
    let bf_body = bf_pre["body"].as_str().unwrap();
    assert!(bf_body.contains("Nina ${svnr}"), "client first_name `${{svnr}}` was expanded instead of literal! {bf_body}");
    assert!(bf_body.contains("Frau Muster ${g:X|Y} steht seit 05.01.2026"), "gender expansion wrong: {bf_body}");
    assert!(bf_body.contains("F32.1 Mittelgradige depressive Episode"), "diagnosis title missing: {bf_body}");
    assert!(bf_body.contains("Bewusstsein: wach und bewusstseinsklar."), "status missing: {bf_body}");
    assert!(bf_body.contains("Verhaltenstherapie"), "methode missing: {bf_body}");

    // Prefill TB (Testbericht) -> checks testliste & testergebnisse formatting.
    let tb_pre = d.call("report_prefill", json!({
        "client_id": cid,
        "template_id": templates[4]["id"],
        "date": "2026-06-15",
    }));
    let tb_body = tb_pre["body"].as_str().unwrap();
    assert!(tb_body.contains("BDI-II (Beck-Depressions-Inventar) (10.05.2026)"), "testliste missing: {tb_body}");
    assert!(tb_body.contains("Rohwert: 23"), "scores missing: {tb_body}");
    assert!(tb_body.contains("mittelgradige depressive Symptomatik"), "interpretation missing: {tb_body}");

    // Save draft report, preview PDF, finalize, verify immutability + stored PDF + export.
    let draft = d.save("report", None, json!({
        "client_id": cid,
        "template_id": templates[2]["id"],
        "kind": "BF",
        "title": bf_pre["title"],
        "date": "2026-06-15",
        "recipient": "Dr. med. Hans Arzt\nOrdinationsgasse 5\n1030 Wien",
        "body": bf_body,
    }));
    let rid = draft["id"].as_str().unwrap().to_string();
    assert_eq!(draft["locked"], false);
    assert!(draft.get("pdf").is_none());

    let draft_pdf = unb64(d.call("report_pdf", json!({"id": rid}))["pdf"].as_str().unwrap());
    assert!(draft_pdf.starts_with(b"%PDF-"));
    let draft_text = pdf_text(&draft_pdf);
    assert!(draft_text.contains("Psychotherapeutischer Befundbericht"), "{draft_text}");

    let finalized = d.call("report_finalize", json!({"id": rid}));
    assert_eq!(finalized["locked"], true);
    assert_eq!(finalized["has_pdf"], true);
    assert!(finalized["finalized_at"].as_str().is_some());
    assert!(finalized.get("pdf").is_none());

    // Finalized report refuses edits, deletes, and double-finalize.
    assert_eq!(d.code("save", json!({"type": "report", "id": rid, "fields": {"title": "Neu"}})), "finalized");
    assert_eq!(d.code("remove", json!({"type": "report", "id": rid})), "finalized");
    assert_eq!(d.code("report_finalize", json!({"id": rid})), "finalized");

    // Export finalized report PDF to disk.
    let out_dir = tempfile::tempdir().unwrap();
    let pdf_path = out_dir.path().join("befund.pdf");
    d.call("report_export", json!({"id": rid, "path": pdf_path.to_string_lossy()}));
    let written = std::fs::read(&pdf_path).unwrap();
    assert!(written.starts_with(b"%PDF-"));
    assert_eq!(written, unb64(d.call("report_pdf", json!({"id": rid}))["pdf"].as_str().unwrap()));
}

#[test]
fn insurance_applications_quotas_forms_and_all_four_reminders() {
    let d = Device::new();
    d.setup("Praxis Kassen", "Laptop");
    d.save("practice", None, json!({
        "therapy_method": "Systemische Therapie",
        "free_sessions": 10,
        "application_first_sessions": 7,
        "approval_warn_sessions": 2,
        "approval_warn_days": 30,
        "application_open_days": 28,
    }));

    // Client 1: ÖGK application validation, Datenblatt PDF, auto-sync approved_quota, quota summary + low quota reminder.
    let c1 = d.client("Anna", "Alpha", json!({"insurer": "ÖGK", "diagnosis": "F32.1", "birth_date": "1990-03-05", "svnr": "1234"}));

    // ÖGK without Bundesland rejected!
    assert_eq!(
        d.code("save", json!({"type": "insurance_application", "fields": {"client_id": c1, "insurer": "OEGK", "kind": "E"}})),
        "invalid"
    );
    // Approved AND rejected mutually exclusive!
    assert_eq!(
        d.code("save", json!({"type": "insurance_application", "fields": {
            "client_id": c1, "insurer": "SVS", "kind": "E",
            "approved_on": "2026-05-01", "rejected_on": "2026-05-02"
        }})),
        "invalid"
    );
    // approved_sessions without approved_on rejected!
    assert_eq!(
        d.code("save", json!({"type": "insurance_application", "fields": {
            "client_id": c1, "insurer": "SVS", "kind": "E", "approved_sessions": 40
        }})),
        "invalid"
    );
    // period_to < period_from rejected!
    assert_eq!(
        d.code("save", json!({"type": "insurance_application", "fields": {
            "client_id": c1, "insurer": "SVS", "kind": "E", "period_from": "2026-06-01", "period_to": "2026-05-01"
        }})),
        "invalid"
    );

    // Valid ÖGK Wien approved application -> auto-creates linked approved_quota!
    let app1 = d.save("insurance_application", None, json!({
        "client_id": c1,
        "insurer": "OEGK",
        "land": "W",
        "kind": "E",
        "requested": 20,
        "period_from": "2026-01-01",
        "period_to": "2026-12-31",
        "diagnosis": "f32.1",
        "submitted_on": "2026-01-10",
        "approved_on": "2026-01-20",
        "approved_sessions": 15,
        "approved_until": "2026-06-20",
    }));
    let app1_id = app1["id"].as_str().unwrap().to_string();
    assert_eq!(app1["status"], "bewilligt");
    assert_eq!(app1["is_pending"], false);
    assert_eq!(app1["insurer_label"], "ÖGK Wien");
    assert_eq!(app1["diagnosis"], "F32.1");

    // Check auto-synced quota and client quota summary (10 free + 15 approved = 25 covered).
    let quotas = d.call("list", json!({"type": "approved_quota", "client_id": c1}));
    assert_eq!(quotas.as_array().unwrap().len(), 1);
    assert_eq!(quotas[0]["sessions"], 15);
    assert_eq!(quotas[0]["application_id"], app1_id);

    // Add 24 counting treatment sessions -> covered 25, left 1, over 0!
    for i in 1..=24 {
        let day = format!("2026-02-{:02}", (i % 28) + 1);
        d.save("session", None, json!({"client_id": c1, "date": day, "minutes": 50}));
    }
    let c1_view = d.call("get", json!({"type": "client", "id": c1}));
    assert_eq!(c1_view["session_count"], 24);
    assert_eq!(c1_view["quota_approved"], 15);
    assert_eq!(c1_view["quota_covered"], 25);
    assert_eq!(c1_view["quota_left"], 1);
    assert_eq!(c1_view["quota_over"], 0);

    // Render Datenblatt PDF & export.
    let app_pdf = unb64(d.call("application_pdf", json!({
        "id": app1_id,
        "diagnosis_titles": {"F32.1": "Mittelgradige depressive Episode"}
    }))["pdf"].as_str().unwrap());
    assert!(app_pdf.starts_with(b"%PDF-"));
    let app_text = pdf_text(&app_pdf);
    assert!(app_text.contains("Datenblatt zum Erstantrag"), "{app_text}");
    assert!(app_text.contains("ÖGK Wien"), "{app_text}");
    assert!(app_text.contains("F32.1 Mittelgradige depressive Episode"), "{app_text}");
    assert!(app_text.contains("Entscheidung"), "{app_text}");

    let out_dir = tempfile::tempdir().unwrap();
    let app_path = out_dir.path().join("antrag.pdf");
    d.call("application_export", json!({"id": app1_id, "path": app_path.to_string_lossy()}));
    assert!(std::fs::read(&app_path).unwrap().starts_with(b"%PDF-"));

    // Client 2: pending application open >= 28 days (Rule 1).
    let c2 = d.client("Berta", "Beta", json!({"insurer": "SVS"}));
    d.save("insurance_application", None, json!({
        "client_id": c2, "insurer": "SVS", "kind": "E", "submitted_on": "2026-05-01"
    }));

    // Client 3: Erstantrag due (7 sessions >= 7, insurer set, no application yet; Rule 4).
    let c3 = d.client("Clara", "Gamma", json!({"insurer": "BVAEB"}));
    for i in 1..=8 {
        d.save("session", None, json!({"client_id": c3, "date": format!("2026-03-{i:02}"), "minutes": 50}));
    }

    // Client 4: closed client with 10 sessions -> must NOT produce any reminder!
    let c4 = d.client("Dora", "Delta", json!({"insurer": "ÖGK", "closed": true}));
    for i in 1..=10 {
        d.save("session", None, json!({"client_id": c4, "date": format!("2026-03-{i:02}"), "minutes": 50}));
    }

    // Check all 4 reminder rules on today = 2026-06-15!
    // c1 triggers BOTH Rule 2 (expires in 5 days, urgent=true) AND Rule 3 (1 session left <= 2, urgent=true).
    // c2 triggers Rule 1 (submitted 2026-05-01 -> 45 days open >= 28, urgent=false).
    // c3 triggers Rule 4 (session 8 >= 7, urgent=false since < 10).
    let rem = d.call("reports_reminders", json!({"today": "2026-06-15"}));
    let items = rem["items"].as_array().unwrap();
    let kinds: Vec<&str> = items.iter().map(|i| i["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"pending"), "missing pending reminder: {items:?}");
    assert!(kinds.contains(&"expiring"), "missing expiring reminder: {items:?}");
    assert!(kinds.contains(&"quota"), "missing quota reminder: {items:?}");
    assert!(kinds.contains(&"first"), "missing first reminder: {items:?}");
    assert!(items.iter().all(|i| i["client_id"] != c4), "closed client appeared in reminders!");
    // Urgent items come before non-urgent items!
    let first_non_urgent = items.iter().position(|i| i["urgent"] == false).unwrap();
    assert!(items[..first_non_urgent].iter().all(|i| i["urgent"] == true));

    // Add 2 more sessions to c1 -> total 26, covered 25, over 1!
    d.save("session", None, json!({"client_id": c1, "date": "2026-06-10", "minutes": 50}));
    d.save("session", None, json!({"client_id": c1, "date": "2026-06-11", "minutes": 50}));
    let c1_over = d.call("get", json!({"type": "client", "id": c1}));
    assert_eq!(c1_over["quota_left"], 0);
    assert_eq!(c1_over["quota_over"], 1);

    // Deleting app1 removes its linked approved_quota!
    d.call("remove", json!({"type": "insurance_application", "id": app1_id}));
    assert!(d.call("list", json!({"type": "approved_quota", "client_id": c1})).as_array().unwrap().is_empty());
    let c1_after = d.call("get", json!({"type": "client", "id": c1}));
    assert_eq!(c1_after["quota_approved"], 0);
    assert!(c1_after["quota_covered"].is_null());

    // Blank insurer_form PDF validation: reject non-PDF, accept valid %PDF- blob.
    let bad_blob = d.call("blob_put", json!({
        "name": "not.pdf", "mime": "application/pdf", "purpose": "file",
        "data": base64::engine::general_purpose::STANDARD.encode(b"NOT A PDF FILE"),
    }));
    assert_eq!(d.code("save", json!({"type": "insurer_form", "fields": {"title": "Bad", "file": bad_blob}})), "invalid");

    let good_blob = d.call("blob_put", json!({
        "name": "oegk.pdf", "mime": "application/pdf", "purpose": "file",
        "data": base64::engine::general_purpose::STANDARD.encode(b"%PDF-1.4\n%blank"),
    }));
    let form = d.save("insurer_form", None, json!({"title": "ÖGK Antragsformular", "file": good_blob}));
    assert_eq!(form["file"]["name"], "oegk.pdf");
    assert!(form["file"].get("key").is_none());
}

#[test]
fn waitlist_groups_custom_fields_chronology_notes_text_no_show_destroy_and_export() {
    let d = Device::new();
    d.setup("Praxis Roadmap", "Laptop");
    d.smtp();

    // 1. Waitlist: create, reorder, convert to client.
    let w1 = d.save("waitlist_entry", None, json!({"first_name": "Max", "last_name": "Wartend", "email": "max@example.at", "insurer": "ÖGK", "note": "Dienstags"}));
    let w2 = d.save("waitlist_entry", None, json!({"first_name": "Eva", "last_name": "Eilig", "phone": "0664 123"}));
    assert_eq!(w1["priority"], 1);
    assert_eq!(w2["priority"], 2);
    let reordered = d.call("waitlist_reorder", json!({"ids": [w2["id"], w1["id"]]}));
    assert_eq!(reordered[0]["id"], w2["id"]);
    assert_eq!(reordered[0]["priority"], 1);
    assert_eq!(reordered[1]["id"], w1["id"]);
    assert_eq!(reordered[1]["priority"], 2);

    let converted = d.call("waitlist_convert", json!({"id": w1["id"]}));
    let c1 = converted["id"].as_str().unwrap().to_string();
    assert_eq!(converted["first_name"], "Max");
    assert_eq!(converted["last_name"], "Wartend");
    assert_eq!(converted["comment"], "Dienstags");
    assert_eq!(d.list("waitlist_entry").len(), 1);

    let c2 = d.client("Lisa", "Partner", json!({}));

    // 2. Client group linked to session & appointment.
    let grp = d.save("client_group", None, json!({
        "name": "Paar Wartend/Partner",
        "kind": "paar",
        "member_ids": [c1, c2],
        "note": "Paartherapie"
    }));
    let gid = grp["id"].as_str().unwrap().to_string();
    assert_eq!(grp["member_names"].as_array().unwrap().len(), 2);

    let fields = d.list("session_field");
    let fid_verlauf = fields[0]["id"].as_str().unwrap().to_string();
    let sess = d.save("session", None, json!({
        "client_id": c1,
        "date": "2015-01-10",
        "minutes": 50,
        "group_id": gid,
        "entries": { fid_verlauf.clone(): {"text": "<b>Wichtige</b> Erkenntnis.\n<ul><li>Punkt 1</li><li><i>Punkt 2</i></li></ul>"} }
    }));
    assert_eq!(sess["group_id"], gid);
    assert_eq!(sess["group_name"], "Paar Wartend/Partner");

    // 3. Appointment with group_id + `no_show` status (excluded from overlap checks!).
    let a_ok = d.save("appointment", None, json!({
        "client_id": c1, "group_id": gid, "date": "2015-01-10", "start_time": "10:00", "minutes": 50, "status": "done"
    }));
    assert_eq!(a_ok["group_name"], "Paar Wartend/Partner");
    let a_noshow = d.save("appointment", None, json!({
        "client_id": c2, "date": "2015-01-10", "start_time": "10:00", "minutes": 50, "status": "no_show"
    }));
    assert_eq!(a_noshow["status"], "no_show");
    assert!(a_noshow["overlaps"].as_array().unwrap().is_empty());
    let a_ok_re = d.call("get", json!({"type": "appointment", "id": a_ok["id"]}));
    assert!(a_ok_re["overlaps"].as_array().unwrap().is_empty(), "no_show must not trigger overlap on active appointment");

    // 4. Custom client fields & Client.custom_fields.
    let cf = d.save("client_field", None, json!({"label": "Zuweiser:in", "multiline": false}));
    let cf_id = cf["id"].as_str().unwrap().to_string();
    let c1_updated = d.save("client", Some(&c1), json!({"custom_fields": { cf_id.clone(): "Dr. Hausarzt" }}));
    assert_eq!(c1_updated["custom_fields"][&cf_id], "Dr. Hausarzt");

    // 5. Add report (finalized), status_finding, test_result, insurance_application, client_event, invoice & reminder -> test chronology & notes text & GDPR export!
    let rep = d.save("report", None, json!({
        "client_id": c1, "kind": "BF", "title": "Befund 2015", "date": "2015-01-12", "body": "Befundtext"
    }));
    let rep_id = rep["id"].as_str().unwrap().to_string();
    d.call("report_finalize", json!({"id": rep_id}));

    d.save("status_finding", None, json!({"client_id": c1, "date": "2015-01-11", "text": "Bewusstsein: wach."}));
    d.save("test_result", None, json!({"client_id": c1, "name": "BDI-II", "date": "2015-01-11", "scores": "Rohwert: 18"}));
    d.save("insurance_application", None, json!({"client_id": c1, "insurer": "SVS", "kind": "E", "submitted_on": "2015-01-13", "approved_on": "2015-01-14", "approved_sessions": 20}));
    d.save("client_event", None, json!({"client_id": c1, "date": "2015-01-15", "kind": "telefonat", "title": "Rückruf", "note": "Termin verschoben"}));

    let inv = d.save("invoice", None, json!({"client_id": c1, "date": "2015-01-10", "amount": "90.00"}));
    let iid = inv["id"].as_str().unwrap().to_string();
    d.call("invoice_finalize", json!({"id": iid}));
    d.call("reminder_create", json!({"invoice_id": iid}));

    // Verify client_chronology merges all types in reverse-chronological order!
    let chron = d.call("client_chronology", json!({"client_id": c1}));
    let citems = chron["items"].as_array().unwrap();
    let ref_types: Vec<&str> = citems.iter().map(|i| i["ref_type"].as_str().unwrap()).collect();
    for expected in ["session", "invoice", "reminder", "appointment", "report", "status_finding", "test_result", "insurance_application", "client_event"] {
        assert!(ref_types.contains(&expected), "missing {expected} in chronology: {ref_types:?}");
    }
    // Check reverse chronological order
    for win in citems.windows(2) {
        assert!(win[0]["date"].as_str().unwrap() >= win[1]["date"].as_str().unwrap(), "chronology not reverse sorted");
    }

    // Verify client_notes_text strips HTML tags cleanly!
    let ntext = d.call("client_notes_text", json!({"client_id": c1}))["text"].as_str().unwrap().to_string();
    assert!(ntext.contains("10.01.2015"), "{ntext}");
    assert!(ntext.contains("50 Min."), "{ntext}");
    assert!(ntext.contains("Wichtige Erkenntnis."), "{ntext}");
    assert!(ntext.contains("• Punkt 1"), "{ntext}");
    assert!(ntext.contains("• Punkt 2"), "{ntext}");
    assert!(!ntext.contains("<b>") && !ntext.contains("<li>") && !ntext.contains("<i>"), "HTML leaked: {ntext}");

    // 6. GDPR ZIP export includes all new JSON files, finalized report PDF in berichte/, custom_fields, and tables!
    let tmp = tempfile::tempdir().unwrap();
    let zip_path = tmp.path().join("gdpr-single.zip");
    d.call("export_data", json!({"client_id": c1, "passphrase": PASSPHRASE, "path": zip_path.to_string_lossy()}));
    let f = std::fs::File::open(&zip_path).unwrap();
    let mut zip = zip::ZipArchive::new(f).unwrap();
    let names: Vec<String> = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().unwrap().into_owned()).collect();
    assert!(names.iter().any(|n| n.ends_with("/berichte.json")), "missing berichte.json: {names:?}");
    assert!(names.iter().any(|n| n.contains("/berichte/") && n.ends_with(".pdf")), "missing report PDF: {names:?}");
    assert!(names.iter().any(|n| n.ends_with("/status_psychicus.json")), "missing status_psychicus.json: {names:?}");
    assert!(names.iter().any(|n| n.ends_with("/testergebnisse.json")), "missing testergebnisse.json: {names:?}");
    assert!(names.iter().any(|n| n.ends_with("/kassenantraege.json")), "missing kassenantraege.json: {names:?}");
    assert!(names.iter().any(|n| n.ends_with("/kontingente.json")), "missing kontingente.json: {names:?}");
    assert!(names.iter().any(|n| n.ends_with("/ereignisse.json")), "missing ereignisse.json: {names:?}");
    assert!(names.iter().any(|n| n == "tabellen/berichte.csv"), "missing tabellen/berichte.csv");

    // Check custom_fields is inside stammdaten.json
    let stamm_name = names.iter().find(|n| n.ends_with("/stammdaten.json")).unwrap().clone();
    let mut stamm_str = String::new();
    zip.by_name(&stamm_name).unwrap().read_to_string(&mut stamm_str).unwrap();
    let stamm: Value = serde_json::from_str(&stamm_str).unwrap();
    assert_eq!(stamm["custom_fields"][&cf_id], "Dr. Hausarzt");

    // 7. client_destroy (sessions & invoice are from 2015 -> >10 years ago!) unlinks c1 from client_group,
    //    destroys finalized report + wipes its PDF blob from blobs/!
    let blobs_before: usize = std::fs::read_dir(d.data_dir().join("blobs")).map(|r| r.count()).unwrap_or(0);
    assert!(blobs_before >= 3, "expected finalized report + invoice + reminder PDF blobs on disk, got {blobs_before}");

    d.call("client_destroy", json!({"client_id": c1, "confirm": "VERNICHTEN"}));
    // Group still exists, now only has c2!
    let grp_after = d.call("get", json!({"type": "client_group", "id": gid}));
    assert_eq!(grp_after["member_ids"], json!([c2]));
    // All client-owned records (including finalized report!) are gone.
    assert!(d.list("report").is_empty());
    assert!(d.list("status_finding").is_empty());
    assert!(d.list("test_result").is_empty());
    assert!(d.list("insurance_application").is_empty());
    assert!(d.list("approved_quota").is_empty());
    assert!(d.list("client_event").is_empty());
    // All blobs for c1 (invoice PDF, reminder PDF, finalized report PDF) were swept from disk!
    let blobs_after: usize = std::fs::read_dir(d.data_dir().join("blobs")).map(|r| r.count()).unwrap_or(0);
    assert_eq!(blobs_after, 0, "expected finalized report PDF blob to be swept after client_destroy");

    // 8. delete_all_data with settings:true clears waitlist, groups, custom fields, and re-seeds defaults.
    d.call("delete_all_data", json!({"confirm": "ALLES LÖSCHEN", "settings": true}));
    assert!(d.list("waitlist_entry").is_empty());
    assert!(d.list("client_group").is_empty());
    assert!(d.list("client_field").is_empty());
    assert_eq!(d.list("report_template").len(), 6);
    assert_eq!(d.list("status_category").len(), 14);
    assert_eq!(d.list("test_catalog_entry").len(), 38);
}

#[test]
fn finalized_report_merge_lock_holds_across_two_synced_devices() {
    let server = easyprax_sync::spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Sync Bericht", "A");
    a.call("sync_configure", json!({"server_url": server.url}));
    let b = pair(&server, &a);

    let cid = a.client("Paul", "Sync", json!({}));
    let rep = a.save("report", None, json!({"client_id": cid, "kind": "BR", "title": "Original", "date": "2026-06-01", "body": "Text A"}));
    let rid = rep["id"].as_str().unwrap().to_string();
    a.sync();
    b.sync();

    // A finalizes the report offline; B edits the draft offline; both sync!
    a.call("report_finalize", json!({"id": rid}));
    b.save("report", Some(&rid), json!({"title": "Spätere Änderung B", "body": "Text B"}));

    a.sync();
    b.sync();
    a.sync();

    // Both devices must agree on the finalized snapshot ("Original" / "Text A"), locked!
    for dev in [&a, &b] {
        let got = dev.call("get", json!({"type": "report", "id": rid}));
        assert_eq!(got["locked"], true);
        assert_eq!(got["title"], "Original");
        assert_eq!(got["body"], "Text A");
        // And B can fetch the finalized PDF blob synced from A!
        let pdf = unb64(dev.call("report_pdf", json!({"id": rid}))["pdf"].as_str().unwrap());
        assert!(pdf.starts_with(b"%PDF-"));
    }
}
