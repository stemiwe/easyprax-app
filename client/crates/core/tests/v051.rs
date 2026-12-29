//! Integration tests for 0.5.1 backend changes:
//! 1. `due_date_mode` ("date" | "text" | "none") + `due_date_text` on invoice PDF
//! 2. `trainings_needed` decimal ECTS support + legacy integer compatibility
//! 3. `supervision_period` ("year" | "years" | "custom" | "training") + `supervision_years`/`from`/`until`
//! 4. `finance_active` and `calendar_active` defaults (false) and persistence
//! 5. `smtp_detect` offline provider detection and validation

mod common;

use common::Device;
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

#[test]
fn due_date_mode_controls_invoice_pdf_payment_term() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    d.save("practice", None, json!({"default_fee": "90.00", "payment_term_days": 14}));
    let client = d.client("Nina", "Muster", json!({}));
    let inv = d.save("invoice", None, json!({"client_id": client, "date": "2026-12-01"}))["id"].as_str().unwrap().to_string();
    let render = || pdf_text(&unb64(d.call("invoice_pdf", json!({"id": inv}))["pdf"].as_str().unwrap()));

    // Default: "date" -> prints "Zahlbar bis: 15.12.2026"
    let p = d.call("get", json!({"type": "practice"}));
    assert_eq!((p["due_date_mode"].clone(), p["show_due_date"].clone()), (json!("date"), json!(true)));
    assert!(render().contains("Zahlbar bis:"));

    // Custom text mode -> prints custom text, suppresses "Zahlbar bis:"
    let p = d.save("practice", None, json!({"due_date_mode": "text", "due_date_text": "Zahlbar prompt nach Erhalt ohne Abzug."}));
    assert_eq!((p["due_date_mode"].clone(), p["show_due_date"].clone()), (json!("text"), json!(false)));
    let txt = render();
    assert!(txt.contains("Zahlbar prompt nach Erhalt ohne Abzug."), "{txt}");
    assert!(!txt.contains("Zahlbar bis:"), "{txt}");

    // None mode -> prints neither
    let p = d.save("practice", None, json!({"due_date_mode": "none"}));
    assert_eq!((p["due_date_mode"].clone(), p["show_due_date"].clone()), (json!("none"), json!(false)));
    let txt = render();
    assert!(!txt.contains("Zahlbar bis:"), "{txt}");
    assert!(!txt.contains("Zahlbar prompt nach Erhalt ohne Abzug."), "{txt}");

    // Legacy show_due_date=true switches back to "date"
    let p = d.save("practice", None, json!({"show_due_date": true}));
    assert_eq!((p["due_date_mode"].clone(), p["show_due_date"].clone()), (json!("date"), json!(true)));
}

#[test]
fn modules_defaults_ects_goal_and_supervision_periods() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");

    let p = d.call("get", json!({"type": "practice"}));
    assert_eq!((p["finance_active"].clone(), p["calendar_active"].clone()), (json!(false), json!(false)));

    // Enable optional modules + decimal ECTS + custom/years supervision periods
    let p = d.save(
        "practice",
        None,
        json!({
            "finance_active": true,
            "calendar_active": true,
            "training_active": true,
            "trainings_needed": "30,5",
            "trainings_until": "2028-12-31",
            "supervision_active": true,
            "supervision_period": "years",
            "supervision_years": 5,
            "supervision_from": "2025-01-01"
        }),
    );
    assert_eq!(p["finance_active"], true);
    assert_eq!(p["calendar_active"], true);
    assert_eq!(p["trainings_needed"], 30.5);
    assert_eq!(p["supervision_period"], "years");
    assert_eq!(p["supervision_years"], 5);
    assert_eq!(p["supervision_from"], "2025-01-01");

    let p = d.save(
        "practice",
        None,
        json!({"supervision_period": "custom", "supervision_from": "2026-01-01", "supervision_until": "2026-12-31"}),
    );
    assert_eq!((p["supervision_period"].clone(), p["supervision_until"].clone()), (json!("custom"), json!("2026-12-31")));

    // Reversed dates rejected
    assert_eq!(
        d.code("save", json!({"type": "practice", "fields": {"supervision_from": "2026-12-31", "supervision_until": "2026-01-01"}})),
        "invalid"
    );
    // Out of range years rejected
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"supervision_years": 25}})), "invalid");

    // Integer ECTS still accepted
    let p = d.save("practice", None, json!({"trainings_needed": 15}));
    assert_eq!(p["trainings_needed"], 15);
    let p = d.save("practice", None, json!({"trainings_needed": Value::Null}));
    assert_eq!(p["trainings_needed"], Value::Null);
}

#[test]
fn smtp_detect_recognises_known_providers_and_rejects_bad_email() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");

    let mb = d.call("smtp_detect", json!({"email": "rechnungen@mailbox.org"}));
    assert_eq!((mb["found"].clone(), mb["host"].clone(), mb["port"].clone(), mb["security"].clone()), (json!(true), json!("smtp.mailbox.org"), json!(465), json!("tls")));

    assert_eq!(d.code("smtp_detect", json!({"email": "not-an-email"})), "invalid");
}
