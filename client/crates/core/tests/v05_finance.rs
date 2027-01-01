//! End-to-end integration tests for easyPrax 0.5 Stage 2A (Finance #6 + Invoicing Extensions):
//! - Practice extensions (letterhead background, margins, Taggeld, reminder defaults, thresholds)
//! - VAT math & PDF rendering on SessionKind + Invoice + Storno (including multi-device exclusive push & Zufluss-Abfluss)
//! - Mahnungen (levels 1-3, PDF, export, SMTP & program mail handover)
//! - Leistungsnachweis (client & insurer variants, no prices/amounts)
//! - Finance records (categories, bookings, recurring determinism + tombstones, mileage rates, trips + Austrian Taggeld)
//! - Finance summary, 30,000 km limit, VAT Ist/Soll overview, 5-sheet XLSX validity + formula escaping + zero client names
//! - Bank paste expense preview (invoice match, duplicates, category suggestion) & atomic import
//! - Cross-cutting: client_destroy preserves trips (nulls client_id) & erases reminders, GDPR ZIP tables

mod common;

use std::io::Read;
use std::sync::atomic::Ordering;

use base64::Engine;
use common::{pair, Device, PASSPHRASE};
use serde_json::json;

/// Minimal valid 1x1 PNG bytes for logo/signature/letterhead tests.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn unb64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

fn pdf_text(pdf: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).unwrap_or_default()
}

#[test]
fn vat_invoices_storno_and_letterhead_pdf() {
    let d = Device::new();
    d.setup("Praxis Finanzen", "Laptop");
    d.smtp();

    // Upload letterhead PNG and configure practice extensions (UID, address, letterhead margins, thresholds).
    let lh_blob = d.call("blob_put", json!({
        "name": "briefpapier.png",
        "mime": "image/png",
        "data": base64::engine::general_purpose::STANDARD.encode(TINY_PNG),
    }));
    let prac = d.save("practice", None, json!({
        "uid": "ATU12345678",
        "address": "Musterstraße 1\n1010 Wien",
        "letterhead_file": lh_blob,
        "letterhead_hide_head": false,
        "letterhead_top_mm": 25,
        "letterhead_bottom_mm": 20,
        "per_diem_rate": "30.00",
        "per_diem_min_hours": 30,
        "per_diem_parts": 12,
        "reminder_term_days": 14,
        "reminder_fee": "5.00",
        "approval_warn_sessions": 3,
        "free_sessions": 10,
    }));
    assert_eq!(prac["uid"], "ATU12345678");
    assert_eq!(prac["address"], "Musterstraße 1\n1010 Wien");
    assert_eq!(prac["letterhead_top_mm"], 25);
    assert_eq!(prac["letterhead_file"]["name"], "briefpapier.png");
    assert!(prac["letterhead_file"].get("key").is_none());

    // Invalid ranges rejected.
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"per_diem_parts": 0}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"reminder_term_days": 91}})), "invalid");
    assert_eq!(d.code("save", json!({"type": "practice", "fields": {"letterhead_top_mm": 4}})), "invalid");

    // Create a SessionKind with 20.0% VAT (200 tenths).
    let kind = d.save("session_kind", None, json!({
        "name": "Coaching (20 % USt)",
        "label": "Coaching",
        "counts": false,
        "counts_session": true,
        "key": "C",
        "invoice_kind": "T",
        "vat_rate": 200,
    }));
    assert_eq!(kind["vat_rate"], 200);
    assert_eq!(d.code("save", json!({"type": "session_kind", "id": kind["id"], "fields": {"vat_rate": 991}})), "invalid");

    let cid = d.client("Elena", "Vogel", json!({"email": "elena@example.at", "street": "Ring 2", "zip_code": "1010", "city": "Wien"}));
    let sid = d.save("session", None, json!({"client_id": cid, "date": "2026-03-10", "minutes": 50, "kind_id": kind["id"]}))["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Defaults pick up vat_rate = 200 from session kind.
    let defs = d.call("invoice_defaults", json!({"client_id": cid, "session_id": sid}));
    assert_eq!(defs["vat_rate"], 200);

    // Create invoice for €120.00 gross -> net €100.00, vat €20.00.
    let draft = d.save("invoice", None, json!({"client_id": cid, "session_id": sid, "date": "2026-03-10", "amount": "120.00"}));
    assert_eq!(draft["vat_rate"], 200);
    assert_eq!(draft["net"], "100.00");
    assert_eq!(draft["vat"], "20.00");
    assert!(draft["cancelled_by"].is_null());

    // Exact half-up check with €100.00 @ 20% -> net €83.33, vat €16.67 (sum = €100.00).
    let draft2 = d.save("invoice", Some(draft["id"].as_str().unwrap()), json!({"amount": "100.00"}));
    assert_eq!(draft2["net"], "83.33");
    assert_eq!(draft2["vat"], "16.67");

    // Restore to €120.00 and finalize.
    d.save("invoice", Some(draft["id"].as_str().unwrap()), json!({"amount": "120.00"}));
    let iid = draft["id"].as_str().unwrap().to_string();
    let fin = d.call("invoice_finalize", json!({"id": iid}));
    let orig_num = fin["number"].as_i64().unwrap();
    assert_eq!(fin["status"], "offen");
    assert_eq!(fin["net"], "100.00");
    assert_eq!(fin["vat"], "20.00");

    // Verify VAT + UID appear in invoice PDF.
    let pdf = unb64(d.call("invoice_pdf", json!({"id": iid}))["pdf"].as_str().unwrap());
    assert!(pdf.starts_with(b"%PDF-"));
    let text = pdf_text(&pdf);
    assert!(text.contains("ATU12345678"), "UID missing in VAT PDF: {text}");
    assert!(text.contains("100,00") && text.contains("20,00") && text.contains("120,00"), "VAT breakdown missing: {text}");

    // Unsent final invoice can still edit vat_rate via invoice_edit.
    let edited = d.call("invoice_edit", json!({"id": iid, "fields": {"vat_rate": 100, "amount": "110.00"}}));
    assert_eq!(edited["vat_rate"], 100);
    assert_eq!(edited["net"], "100.00");
    assert_eq!(edited["vat"], "10.00");

    // Mark original paid so Storno affects Zufluss-Abfluss!
    d.call("invoice_set_paid", json!({"id": iid, "paid_on": "2026-03-15"}));

    // Cancel the invoice -> creates finalized Storno with negative amount and next number in the Storno's year.
    let storno = d.call("invoice_cancel", json!({"id": iid, "reason": "Irrtümlich verrechnet"}));
    let storno_id = storno["id"].as_str().unwrap().to_string();
    let storno_num = storno["number"].as_i64().unwrap();
    let storno_year: i64 = storno["date"].as_str().unwrap()[..4].parse().unwrap();
    let expected_storno_num = if storno_year == orig_num / 1000 { orig_num + 1 } else { storno_year * 1000 + 1 };
    assert_eq!(storno_num, expected_storno_num);
    assert_eq!(storno["amount"], "-110.00");
    assert_eq!(storno["net"], "-100.00");
    assert_eq!(storno["vat"], "-10.00");
    assert_eq!(storno["vat_rate"], 100);
    assert_eq!(storno["cancels_id"], iid);
    assert_eq!(storno["cancel_reason"], "Irrtümlich verrechnet");
    assert_eq!(storno["status"], "storno");
    assert_eq!(storno["is_open"], false);

    // Original invoice now shows status "storniert", cancelled_by = storno_id, and is not open.
    let orig_after = d.call("get", json!({"type": "invoice", "id": iid}));
    assert_eq!(orig_after["status"], "storniert");
    assert_eq!(orig_after["cancelled_by"], storno_id);
    assert_eq!(orig_after["is_open"], false);

    // Cannot cancel again, cannot cancel a Storno, cannot cancel a draft.
    assert_eq!(d.code("invoice_cancel", json!({"id": iid})), "already_cancelled");
    assert_eq!(d.code("invoice_cancel", json!({"id": storno_id})), "invalid");
    let draft_only = d.save("invoice", None, json!({"client_id": cid, "date": "2026-03-20", "amount": "90.00"}));
    assert_eq!(d.code("invoice_cancel", json!({"id": draft_only["id"]})), "invalid");

    // Verify Storno PDF contains heading, reference, reason and negative amount.
    let spdf = unb64(d.call("invoice_pdf", json!({"id": storno_id}))["pdf"].as_str().unwrap());
    let stext = pdf_text(&spdf);
    assert!(stext.contains("Stornorechnung"), "Storno title missing: {stext}");
    assert!(stext.contains(&orig_num.to_string()), "Original number missing: {stext}");
    assert!(stext.contains("Irrtümlich verrechnet"), "Cancel reason missing: {stext}");
    assert!(stext.contains("-110,00"), "Negative amount missing: {stext}");

    // Zufluss-Abfluss check: paid +110.00 and Storno -110.00 net to 0.00!
    // Also add an UNPAID finalized invoice and cancel it -> should contribute 0.00 (no inflow, no outflow).
    let unpaid = d.save("invoice", None, json!({"client_id": cid, "date": "2026-04-01", "amount": "200.00"}));
    let unpaid_id = unpaid["id"].as_str().unwrap().to_string();
    d.call("invoice_finalize", json!({"id": unpaid_id}));
    d.call("invoice_cancel", json!({"id": unpaid_id, "reason": "Unbezahlt storniert"}));

    let current_year: i64 = Device::today()[0..4].parse().unwrap();
    let summary = d.call("finance_summary", json!({"year": current_year}));
    // If today's year == 2026, paid (+110) + storno (-110) = 0.00, and unpaid storno adds nothing!
    if current_year == 2026 {
        assert_eq!(summary["total"]["invoices"], "0.00");
    }
}

#[test]
fn storno_syncs_with_exclusive_push_between_two_devices() {
    let server = easyprax_sync::spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Storno Sync", "A");
    a.call("sync_configure", json!({"server_url": server.url}));
    let b = pair(&server, &a);

    let cid = a.client("Lukas", "Berg", json!({}));
    let inv = a.save("invoice", None, json!({"client_id": cid, "date": "2026-05-01", "amount": "90.00"}));
    let iid = inv["id"].as_str().unwrap().to_string();
    a.call("invoice_finalize", json!({"id": iid}));
    b.sync();

    let storno = b.call("invoice_cancel", json!({"id": iid, "reason": "Doppelt"}));
    assert_eq!(storno["status"], "storno");
    a.sync();

    let orig_on_a = a.call("get", json!({"type": "invoice", "id": iid}));
    assert_eq!(orig_on_a["status"], "storniert");
    assert_eq!(orig_on_a["cancelled_by"], storno["id"]);
}

#[test]
fn reminders_levels_pdf_export_and_send() {
    let d = Device::new();
    d.setup("Praxis Mahnung", "Laptop");
    d.smtp();
    d.save("practice", None, json!({
        "account_holder": "Mag. Maria Muster",
        "iban": "AT61 1904 3002 3457 3201",
        "bic": "BKAUATWW",
        "reminder_term_days": 10,
        "reminder_fee": "5.00",
    }));

    let cid = d.client("Paul", "Steiner", json!({"email": "paul@example.at", "gender": "M"}));
    let inv = d.save("invoice", None, json!({"client_id": cid, "date": "2026-01-10", "amount": "120.00"}));
    let iid = inv["id"].as_str().unwrap().to_string();

    // Draft cannot be reminded.
    assert_eq!(d.code("reminder_create", json!({"invoice_id": iid})), "invalid");

    let fin = d.call("invoice_finalize", json!({"id": iid}));
    let inv_num = fin["number"].as_i64().unwrap();

    // Level 1: Zahlungserinnerung (override fee to 0.00)
    let r1 = d.call("reminder_create", json!({"invoice_id": iid, "fee": "0.00"}));
    assert_eq!(r1["level"], 1);
    assert_eq!(r1["title"], "Zahlungserinnerung");
    assert_eq!(r1["total"], "120.00");
    assert!(r1["sent_at"].is_null());

    // Level 2: 1. Mahnung (uses default fee 5.00)
    let r2 = d.call("reminder_create", json!({"invoice_id": iid}));
    assert_eq!(r2["level"], 2);
    assert_eq!(r2["title"], "1. Mahnung");
    assert_eq!(r2["fee"], "5.00");
    assert_eq!(r2["total"], "125.00");

    // Level 3: 2. Mahnung (custom body & fee)
    let r3 = d.call("reminder_create", json!({"invoice_id": iid, "fee": "10.00", "body": "Letzte Aufforderung."}));
    assert_eq!(r3["level"], 3);
    assert_eq!(r3["title"], "2. Mahnung");
    assert_eq!(r3["total"], "130.00");

    // Level 4 rejected.
    assert_eq!(d.code("reminder_create", json!({"invoice_id": iid})), "invalid");

    // Check PDF content for level 2 & export to disk.
    let r2_id = r2["id"].as_str().unwrap().to_string();
    let pdf = unb64(d.call("reminder_pdf", json!({"id": r2_id}))["pdf"].as_str().unwrap());
    let text = pdf_text(&pdf);
    assert!(text.contains("1. Mahnung") && text.contains(&inv_num.to_string()) && text.contains("125,00"), "{text}");

    let tmp = tempfile::tempdir().unwrap();
    let exp_path = tmp.path().join("mahnung.pdf");
    d.call("reminder_export", json!({"id": r2_id, "path": exp_path.to_string_lossy()}));
    assert!(std::fs::read(&exp_path).unwrap().starts_with(b"%PDF-"));

    // Send level 1 via SMTP -> marks sent_at and logs mail_log kind = "reminder".
    let r1_id = r1["id"].as_str().unwrap().to_string();
    let sent1 = d.call("reminder_send", json!({"id": r1_id}));
    assert!(sent1["sent_at"].is_string());
    assert_eq!(d.mailer.sent.lock().unwrap().len(), 1);
    let logs = d.list("mail_log");
    assert!(logs.iter().any(|l| l["kind"] == "reminder" && l["invoice_id"] == iid && l["ok"] == true));
    // Sent reminder cannot be deleted.
    assert_eq!(d.code("remove", json!({"type": "reminder", "id": r1_id})), "already_sent");

    // Send level 2 via mail program handover (`mode: "program"`).
    d.host.mail_program.store(true, Ordering::SeqCst);
    let sent2 = d.call("reminder_send", json!({"id": r2_id, "mode": "program"}));
    assert!(sent2["sent_at"].is_string());
    assert_eq!(d.host.opened.lock().unwrap().len(), 1);
    assert!(d.host.opened.lock().unwrap()[0].attachment_name.ends_with(".pdf"));
}

#[test]
fn leistungsnachweis_client_and_insurer_variants_have_no_prices() {
    let d = Device::new();
    d.setup("Praxis Nachweis", "Laptop");
    d.save("practice", None, json!({"therapy_method": "Verhaltenstherapie"}));

    let kinds = d.list("session_kind");
    let therapy_kind = kinds.iter().find(|k| k["counts"] == true).unwrap()["id"].as_str().unwrap().to_string();
    let first_talk_kind = kinds.iter().find(|k| k["key"] == "E").unwrap()["id"].as_str().unwrap().to_string();

    let cid = d.client("Sophie", "Keller", json!({
        "birth_date": "1988-05-12",
        "svnr": "4321",
        "insurer": "ÖGK",
        "diagnosis": "F32.1, F41.1",
    }));

    // 1 Erstgespräch (counts=false) + 2 Psychotherapie (counts=true)
    d.save("session", None, json!({"client_id": cid, "date": "2026-01-05", "minutes": 50, "kind_id": first_talk_kind}));
    d.save("session", None, json!({"client_id": cid, "date": "2026-01-12", "minutes": 50, "kind_id": therapy_kind}));
    d.save("session", None, json!({"client_id": cid, "date": "2026-02-02", "minutes": 100, "kind_id": therapy_kind}));

    // Client variant: only counting sessions (2), no insurer/diagnosis, no prices!
    let res = d.call("client_statement_pdf", json!({"client_id": cid, "from": "2026-01-01", "to": "2026-03-01"}));
    assert_eq!(res["count"], 2);
    let text = pdf_text(&unb64(res["pdf"].as_str().unwrap()));
    assert!(text.contains("Leistungsnachweis") && text.contains("Sophie Keller") && text.contains("12.01.2026") && text.contains("02.02.2026"));
    for absent in ["€", "EUR", "Betrag", "ÖGK", "F32.1", "05.01.2026"] {
        assert!(!text.contains(absent), "unexpected {absent:?} in client statement: {text}");
    }

    // Insurer variant with all_sessions = true and diagnosis_titles: 3 sessions, insurer + diagnoses + summary, still zero prices!
    let res_ins = d.call("client_statement_pdf", json!({
        "client_id": cid,
        "all_sessions": true,
        "insurer": true,
        "diagnosis_titles": { "F32.1": "Mittelgradige depressive Episode" },
    }));
    assert_eq!(res_ins["count"], 3);
    let itext = pdf_text(&unb64(res_ins["pdf"].as_str().unwrap()));
    assert!(itext.contains("Leistungsnachweis für die Krankenkasse"), "{itext}");
    assert!(itext.contains("Krankenkasse: ÖGK"), "{itext}");
    assert!(itext.contains("F32.1 Mittelgradige depressive Episode"), "{itext}");
    assert!(itext.contains("F41.1"), "{itext}");
    assert!(itext.contains("05.01.2026"), "{itext}");
    assert!(itext.contains("Art der Leistung"), "{itext}");
    for absent in ["€", "EUR", "Betrag", "Kosten"] {
        assert!(!itext.contains(absent), "unexpected {absent:?} in insurer statement: {itext}");
    }

    // Export to file works too.
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("nachweis.pdf");
    let exp = d.call("client_statement_export", json!({"client_id": cid, "insurer": true, "path": path.to_string_lossy()}));
    assert_eq!(exp["count"], 2);
    assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-"));
}

#[test]
fn recurring_bookings_are_deterministic_across_devices_and_respect_tombstones() {
    let server = easyprax_sync::spawn_test_server();
    let a = Device::new();
    a.setup("Praxis Dauerauftrag", "A");
    a.call("sync_configure", json!({"server_url": server.url}));
    let b = pair(&server, &a);

    // Seeded categories exist on A and B.
    let cats = a.list("booking_category");
    assert_eq!(cats.len(), 7);
    let rent_cat = cats.iter().find(|c| c["name"] == "Miete").unwrap()["id"].as_str().unwrap().to_string();

    // Monthly recurring starting Jan 31 -> tests month-end clamping (Jan 31, Feb 28, Mar 31).
    let rec = a.save("recurring_booking", None, json!({
        "kind": "A",
        "amount": "850.00",
        "text": "Praxismiete",
        "category_id": rent_cat,
        "payment_method": "U",
        "vat_rate": 200,
        "interval": "M",
        "start": "2026-01-31",
    }));
    // Referenced category cannot be deleted.
    assert_eq!(a.code("remove", json!({"type": "booking_category", "id": rent_cat})), "in_use");

    a.sync();
    b.sync();

    // Both devices go offline and independently book up to 2026-03-31!
    a.wire.offline.store(true, Ordering::SeqCst);
    b.wire.offline.store(true, Ordering::SeqCst);
    assert_eq!(a.call("finance_book_recurring", json!({"until": "2026-03-31"}))["created"], 3);
    assert_eq!(b.call("finance_book_recurring", json!({"until": "2026-03-31"}))["created"], 3);

    // Reconnect and sync -> deterministic IDs mean STILL exactly 3 bookings (zero duplicates)!
    a.wire.offline.store(false, Ordering::SeqCst);
    b.wire.offline.store(false, Ordering::SeqCst);
    a.sync();
    b.sync();
    a.sync();

    let bookings = a.list("booking");
    assert_eq!(bookings.len(), 3);
    let mut dates: Vec<&str> = bookings.iter().map(|b| b["date"].as_str().unwrap()).collect();
    dates.sort();
    assert_eq!(dates, vec!["2026-01-31", "2026-02-28", "2026-03-31"]);

    // Delete the February occurrence -> tombstone prevents re-creation even if booked_until were earlier!
    let feb_id = bookings.iter().find(|b| b["date"] == "2026-02-28").unwrap()["id"].as_str().unwrap().to_string();
    a.call("remove", json!({"type": "booking", "id": feb_id}));
    // Re-running through April creates ONLY April (not February!).
    assert_eq!(a.call("finance_book_recurring", json!({"until": "2026-04-30"}))["created"], 1);
    let dates_after: Vec<String> = a.list("booking").iter().map(|b| b["date"].as_str().unwrap().to_string()).collect();
    assert!(!dates_after.contains(&"2026-02-28".to_string()));
    assert!(dates_after.contains(&"2026-04-30".to_string()));

    // Also delete recurring booking -> existing bookings remain.
    a.call("remove", json!({"type": "recurring_booking", "id": rec["id"]}));
    assert_eq!(a.list("booking").len(), 3);
}

#[test]
fn trips_taggeld_mileage_rates_limit_and_pdf() {
    let d = Device::new();
    d.setup("Praxis Fahrten", "Laptop");

    // Seeded Austrian mileage rates: 2008-07-01 = 0.42, 2025-01-01 = 0.50.
    let rates = d.list("mileage_rate");
    assert_eq!(rates.len(), 2);

    // Historical trip in 2024 uses 0.42 €/km; 12.5 km (125 tenths) * 42c / 10 = 525c = €5.25.
    let t_old = d.save("trip", None, json!({
        "date": "2024-06-15",
        "origin": "Wien",
        "destination": "Baden",
        "purpose": "Supervision",
        "km": 125,
    }));
    assert_eq!(t_old["rate"], "0.42");
    assert_eq!(t_old["km_money"], "5.25");
    assert_eq!(t_old["per_diem"], "0.00");

    // Austrian Taggeld edge cases (default €30.00, min 3.0 h = 30 tenths, 12 parts):
    // 1) <= 3h (08:00-11:00 = 3h00m) -> €0.00
    let t1 = d.save("trip", None, json!({
        "date": "2026-05-01", "start_time": "08:00", "end_time": "11:00",
        "origin": "Wien", "destination": "St. Pölten", "purpose": "Fortbildung", "km": 1300,
    }));
    assert_eq!(t1["per_diem"], "0.00");
    assert_eq!(t1["rate"], "0.50");
    assert_eq!(t1["km_money"], "65.00");
    assert_eq!(t1["hours"], 3.0);

    // 2) 3h01m (08:00-11:01 -> 4 started hours -> 4/12 of €30.00 = €10.00)
    let t2 = d.save("trip", None, json!({
        "date": "2026-05-02", "start_time": "08:00", "end_time": "11:01",
        "origin": "Wien", "destination": "Linz", "purpose": "Tagung", "km": 0,
    }));
    assert_eq!(t2["per_diem"], "10.00");

    // 3) 14h (06:00-20:00 -> capped at 12/12 = €30.00)
    let t3 = d.save("trip", None, json!({
        "date": "2026-05-03", "start_time": "06:00", "end_time": "20:00",
        "origin": "Wien", "destination": "Graz", "purpose": "Kongress", "km": 4000,
    }));
    assert_eq!(t3["per_diem"], "30.00");

    // 4) 28h (day 1 08:00 -> day 2 12:00 -> 1*12 + 4 = 16/12 of €30.00 = €40.00)
    let cid = d.client("Geheim", "Klientname", json!({}));
    let t4 = d.save("trip", None, json!({
        "date": "2026-05-10", "start_time": "08:00", "end_date": "2026-05-11", "end_time": "12:00",
        "origin": "Wien", "destination": "Salzburg", "purpose": "Hausbesuch", "km": 6000,
        "client_id": cid,
    }));
    assert_eq!(t4["per_diem"], "40.00");
    assert_eq!(t4["hours"], 28.0);
    assert_eq!(t4["client_name"], "Klientname Geheim");

    // Summary in 2026: under 30,000 km limit.
    let s26 = d.call("finance_summary", json!({"year": 2026}));
    assert_eq!(s26["trips"]["over_limit"], false);
    assert_eq!(s26["trips"]["km_tenths"], 11300);
    assert_eq!(s26["trips"]["per_diem"], "80.00");

    // Fahrtenbuch PDF must NOT contain any client name!
    let tpdf = unb64(d.call("finance_trips_pdf", json!({"year": 2026}))["pdf"].as_str().unwrap());
    let ttext = pdf_text(&tpdf);
    assert!(ttext.contains("Fahrtenbuch 2026") && ttext.contains("Salzburg") && ttext.contains("80,00"), "{ttext}");
    assert!(!ttext.contains("Geheim") && !ttext.contains("Klientname"), "client name leaked into trips PDF: {ttext}");

    // Exceed 30,000 km limit (300,000 tenths): add 288,701 tenths -> total 300,001 > 300,000.
    d.save("trip", None, json!({
        "date": "2026-06-01", "origin": "A", "destination": "B", "purpose": "Langstrecke", "km": 288701,
    }));
    let s26_over = d.call("finance_summary", json!({"year": 2026}));
    assert_eq!(s26_over["trips"]["km_tenths"], 300001);
    assert_eq!(s26_over["trips"]["over_limit"], true);
}

#[test]
fn vat_ist_soll_and_five_sheet_xlsx_export() {
    let d = Device::new();
    d.setup("Praxis Steuer", "Laptop");
    let cid = d.client("Vertraulich", "Privatperson", json!({}));

    // Invoice 1: Q1 date, Q2 paid, 20% VAT, €120.00 (net €100, vat €20)
    let inv1 = d.save("invoice", None, json!({"client_id": cid, "date": "2026-02-15", "amount": "120.00", "vat_rate": 200}));
    let inv1_id = inv1["id"].as_str().unwrap().to_string();
    let inv1_fin = d.call("invoice_finalize", json!({"id": inv1_id}));
    let inv1_num = inv1_fin["number"].as_i64().unwrap();
    d.call("invoice_set_paid", json!({"id": inv1_id, "paid_on": "2026-04-10"}));

    // Invoice 2: Q1 date, UNPAID transfer, 10% VAT, €110.00 (net €100, vat €10)
    let inv2 = d.save("invoice", None, json!({"client_id": cid, "date": "2026-03-01", "amount": "110.00", "vat_rate": 100}));
    let inv2_id = inv2["id"].as_str().unwrap().to_string();
    d.call("invoice_finalize", json!({"id": inv2_id}));

    // Additional income with next free invoice number from shared range + formula-injection text!
    let next_nr = d.call("finance_next_income_number", json!({"year": 2026}))["number"].as_i64().unwrap();
    assert_eq!(next_nr, inv1_num + 2);
    // Reusing inv1_num on a booking is forbidden.
    assert_eq!(
        d.code("save", json!({"type": "booking", "fields": {"kind": "E", "date": "2026-05-01", "amount": "240.00", "text": "Vortrag", "number": inv1_num}})),
        "invalid"
    );
    d.save("booking", None, json!({
        "kind": "E", "date": "2026-05-01", "amount": "240.00", "text": "=CMD|' /C calc'!A0", "vat_rate": 200, "number": next_nr,
    }));
    // Next free invoice number now advances past the booking's number!
    assert_eq!(d.call("finance_next_income_number", json!({"year": 2026}))["number"], next_nr + 1);

    // Expense in Q2: €60.00 @ 20% VAT -> Vorsteuer €10.00.
    let cats = d.list("booking_category");
    let office_cat = cats.iter().find(|c| c["name"] == "Büromaterial").unwrap()["id"].as_str().unwrap().to_string();
    d.save("booking", None, json!({
        "kind": "A", "date": "2026-05-15", "amount": "60.00", "text": "Druckerpapier", "category_id": office_cat, "vat_rate": 200,
    }));

    // Trip linked to client (client name MUST NOT appear in XLSX!).
    d.save("trip", None, json!({
        "date": "2026-05-20", "start_time": "08:00", "end_time": "14:00",
        "origin": "Wien", "destination": "Krems", "purpose": "Fortbildung", "km": 1500, "client_id": cid,
    }));

    // VAT Ist-Besteuerung (`by_payment: true`):
    // Q1 = 0, Q2 income VAT = 20 (inv1 paid Apr) + 40 (extra May) = 60, Vorsteuer = 10 -> payable = 50.00!
    let ist = d.call("finance_vat", json!({"year": 2026, "by_payment": true}));
    assert_eq!(ist["quarters"][0]["vat_sum"], "0.00");
    assert_eq!(ist["quarters"][1]["vat_sum"], "60.00");
    assert_eq!(ist["quarters"][1]["expense_vat_sum"], "10.00");
    assert_eq!(ist["quarters"][1]["payable_vat"], "50.00");
    assert_eq!(ist["vat_sum"], "60.00");
    assert_eq!(ist["payable_vat"], "50.00");

    // VAT Soll-Besteuerung (`by_payment: false`):
    // Q1 includes inv1 (20) + unpaid inv2 (10) = 30; Q2 has extra (40) - Vorsteuer (10) = 30; year VAT = 70, payable = 60.00!
    let soll = d.call("finance_vat", json!({"year": 2026, "by_payment": false}));
    assert_eq!(soll["quarters"][0]["vat_sum"], "30.00");
    assert_eq!(soll["quarters"][1]["vat_sum"], "40.00");
    assert_eq!(soll["vat_sum"], "70.00");
    assert_eq!(soll["payable_vat"], "60.00");

    // 5-sheet XLSX export: valid OOXML, formula escaped, ZERO client names!
    let tmp = tempfile::tempdir().unwrap();
    let xlsx_path = tmp.path().join("finanzen-2026.xlsx");
    d.call("finance_export_xlsx", json!({"year": 2026, "path": xlsx_path.to_string_lossy()}));
    let bytes = std::fs::read(&xlsx_path).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();

    let mut wb_xml = String::new();
    z.by_name("xl/workbook.xml").unwrap().read_to_string(&mut wb_xml).unwrap();
    roxmltree::Document::parse(&wb_xml).unwrap();
    for sheet_name in ["Übersicht", "Einnahmen", "Zusatzeinnahmen", "Ausgaben", "Fahrtenbuch"] {
        assert!(wb_xml.contains(sheet_name), "missing sheet {sheet_name} in {wb_xml}");
    }

    let mut all_sheets_xml = String::new();
    for idx in 1..=5 {
        let mut xml = String::new();
        z.by_name(&format!("xl/worksheets/sheet{idx}.xml")).unwrap().read_to_string(&mut xml).unwrap();
        roxmltree::Document::parse(&xml).unwrap_or_else(|e| panic!("invalid XML in sheet{idx}: {e}"));
        all_sheets_xml.push_str(&xml);
    }
    assert!(all_sheets_xml.contains("&apos;=CMD|"), "formula injection not neutralized!");
    assert!(!all_sheets_xml.contains("Vertraulich") && !all_sheets_xml.contains("Privatperson"), "client name leaked into XLSX!");
}

#[test]
fn bank_paste_preview_and_import_and_cross_cutting() {
    let d = Device::new();
    d.setup("Praxis Bank", "Laptop");
    let cid = d.client("Anna", "Alt", json!({"started_on": "2010-01-01"}));

    // Create a finalized invoice so bank preview detects positive payment matching invoice number.
    let inv = d.save("invoice", None, json!({"client_id": cid, "date": "2010-05-01", "amount": "90.00"}));
    let iid = inv["id"].as_str().unwrap().to_string();
    let fin = d.call("invoice_finalize", json!({"id": iid}));
    let inv_num = fin["number"].as_i64().unwrap();

    let cats = d.list("booking_category");
    let rent_cat = cats.iter().find(|c| c["name"] == "Miete").unwrap()["id"].as_str().unwrap().to_string();
    // Seed a past booking so category suggestion & duplicate detection fire.
    d.save("booking", None, json!({
        "kind": "A", "date": "2026-04-01", "amount": "800.00", "text": "Hausverwaltung GmbH: Miete Praxis April", "category_id": rent_cat,
    }));

    let paste = format!(
        "Buchungsdatum;Partner;Verwendungszweck;Betrag\n\
         01.04.2026;Hausverwaltung GmbH;Miete Praxis April;-800,00\n\
         01.05.2026;Hausverwaltung GmbH;Miete Praxis Mai;-800,00\n\
         05.05.2026;Anna Alt;Rechnung {inv_num};+90,00\n\
         10.05.2026;Universität Wien;Vortragshonorar;+250,00\n"
    );
    let prev = d.call("finance_bank_preview", json!({"text": paste}));
    let rows = prev["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);

    // Row 0: exact duplicate -> duplicate=true, checked=false
    assert_eq!(rows[0]["duplicate"], true);
    assert_eq!(rows[0]["checked"], false);
    assert_eq!(rows[0]["kind"], "A");

    // Row 1: new expense -> checked=true, kind="A", suggested category = Miete!
    assert_eq!(rows[1]["duplicate"], false);
    assert_eq!(rows[1]["checked"], true);
    assert_eq!(rows[1]["kind"], "A");
    assert_eq!(rows[1]["amount"], "800.00");
    assert_eq!(rows[1]["category_id"], rent_cat);

    // Row 2: positive amount matching invoice -> checked=false, kind="E", invoice_match=inv_num
    assert_eq!(rows[2]["kind"], "E");
    assert_eq!(rows[2]["checked"], false);
    assert_eq!(rows[2]["invoice_match"], inv_num);

    // Row 3: positive non-invoice -> checked=false, kind="E", invoice_match=null
    assert_eq!(rows[3]["kind"], "E");
    assert_eq!(rows[3]["checked"], false);
    assert!(rows[3]["invoice_match"].is_null());

    // Import selected rows in one transaction.
    let imp = d.call("finance_bank_import", json!({
        "rows": [
            {"kind": "A", "date": "2026-05-01", "amount": "800.00", "text": rows[1]["text"], "category_id": rent_cat},
            {"kind": "E", "date": "2026-05-10", "amount": "250.00", "text": rows[3]["text"]},
        ]
    }));
    assert_eq!(imp["imported"], 2);
    assert_eq!(d.list("booking").len(), 3);

    // Add a reminder and a trip linked to old client (retention over: last invoice 2010-05-01 > 10 years ago).
    let rem = d.call("reminder_create", json!({"invoice_id": iid}));
    let rem_id = rem["id"].as_str().unwrap().to_string();
    let trip = d.save("trip", None, json!({
        "date": "2010-05-01", "origin": "Wien", "destination": "Graz", "purpose": "Hausbesuch", "km": 1000, "client_id": cid,
    }));
    let trip_id = trip["id"].as_str().unwrap().to_string();

    // GDPR full-practice ZIP export includes tabellen/buchungen.{json,csv} and tabellen/fahrtenbuch.{json,csv}.
    let tmp = tempfile::tempdir().unwrap();
    let zip_path = tmp.path().join("gdpr.zip");
    d.call("export_data", json!({"passphrase": PASSPHRASE, "path": zip_path.to_string_lossy()}));
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(&zip_path).unwrap())).unwrap();
    for expected in [
        "tabellen/buchungen.json",
        "tabellen/buchungen.csv",
        "tabellen/fahrtenbuch.json",
        "tabellen/fahrtenbuch.csv",
    ] {
        assert!(z.by_name(expected).is_ok(), "missing {expected} in GDPR ZIP");
    }

    // client_destroy: erases reminder + client, anonymizes invoice, keeps trip with client_id = null!
    d.call("client_destroy", json!({"client_id": cid, "confirm": "VERNICHTEN"}));
    assert_eq!(d.code("get", json!({"type": "reminder", "id": rem_id})), "not_found");
    let trip_after = d.call("get", json!({"type": "trip", "id": trip_id}));
    assert!(trip_after["client_id"].is_null());
    assert_eq!(trip_after["purpose"], "Hausbesuch");
    assert_eq!(trip_after["km"], 1000);
}
