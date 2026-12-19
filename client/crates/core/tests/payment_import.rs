//! Payment import (Rechnungen → Zahlungen importieren): numbers inside longer texts, the QR reference, several numbers,
//! already paid, amount mismatch, all-or-nothing. All names and data are made up.

mod common;

use common::{assert_shape, Device};
use serde_json::{json, Value};

/// A final transfer invoice for `client`; its number.
fn final_invoice(d: &Device, client: &str, amount: &str) -> (String, i64) {
    let draft = d.save("invoice", None, json!({"client_id": client, "amount": amount, "payment_method": "U"}));
    let id = draft["id"].as_str().unwrap().to_string();
    let fin = d.call("invoice_finalize", json!({"id": id}));
    (id, fin["number"].as_i64().unwrap())
}

fn statuses(p: &Value) -> Vec<String> {
    p["rows"].as_array().unwrap().iter().map(|r| r["status"].as_str().unwrap().to_string()).collect()
}

#[test]
fn lines_are_matched_to_open_invoices_and_imported_all_or_nothing() {
    let d = Device::new();
    d.setup("Praxis Muster", "Laptop");
    let ada = d.client("Ada", "Vorlage", json!({}));
    let (a, na) = final_invoice(&d, &ada, "90.00");
    let (b, nb) = final_invoice(&d, &ada, "80.50");
    let (c, nc) = final_invoice(&d, &ada, "70.00");
    let (e, ne) = final_invoice(&d, &ada, "60.00");
    let draft = d.save("invoice", None, json!({"client_id": ada, "amount": "50.00"}));
    assert!(draft["number"].is_null());
    // c is already paid
    d.call("invoice_set_paid", json!({"id": c, "paid_on": "2026-01-02"}));

    let text = format!(
        "Rechnung {na}\n\
         Honorar RE{nb}, vielen Dank\n\
         Rechnung {nc}\n\
         Rechnung {na} {nb}\n\
         Rechnung {na}\n\
         IBAN AT611904300234573201 Miete\n\
         Zahlung {ne}9\n"
    );
    let p = d.call("payment_preview", json!({"text": text}));
    assert_shape("PaymentPreview", &p);
    assert_shape("PaymentRow", &p["rows"][0]);
    assert_eq!(statuses(&p), ["match", "match", "paid", "several", "double", "not_found", "not_found"]);
    assert_eq!(p["ok"], 2);
    assert_eq!(p["rows"][0]["invoice_id"], a.as_str());
    assert_eq!(p["rows"][0]["client"], "Vorlage Ada");
    assert_eq!(p["rows"][0]["amount"], "90.00");
    assert_eq!(d.call("get", json!({"type": "invoice", "id": a}))["paid_on"], Value::Null, "the preview writes nothing");

    // a table with amount and date, found by header; the QR text "Rechnung <Nr>" matches; amount mismatch is unchecked
    let table = format!(
        "Buchungsdatum;Verwendungszweck;Betrag\n03.12.2026;Rechnung {na};90,00\n04.12.2026;Rechnung {nb};+80,00\n01.01.2099;Rechnung {ne};60,00\n"
    );
    let p = d.call("payment_preview", json!({"text": table}));
    assert_eq!((p["column"].clone(), p["amount_column"].clone(), p["date_column"].clone()), (json!(1), json!(2), json!(0)));
    assert_eq!(statuses(&p), ["match", "differs", "match"]);
    assert_eq!(p["rows"][0]["paid_on"], "2026-12-03");
    assert_eq!(p["rows"][1]["checked"], false);
    assert_eq!(p["rows"][1]["importable"], true);
    assert_ne!(p["rows"][2]["paid_on"], "2099-01-01", "no date in the future");
    assert_eq!(p["ok"], 2);

    // headerless columns, reference column chosen by hand
    let p = d.call("payment_preview", json!({"text": format!("05.12.2026\tRechnung {na}\t90,00\n"), "column": 1}));
    assert_eq!((statuses(&p), p["rows"][0]["paid_on"].clone()), (vec!["match".to_string()], json!("2026-12-05")));
    let p = d.call("payment_preview", json!({"text": format!("05.12.2026\tRechnung {na}\t90,00\n")}));
    assert_eq!((p["column"].clone(), p["amount_column"].clone(), p["date_column"].clone()), (json!(1), json!(2), json!(0)), "guessed by content");

    // all-or-nothing: one invoice no longer open → nothing is changed
    let bad = d.try_call("payment_run", json!({"rows": [{"id": a, "paid_on": "2026-12-03"}, {"id": c, "paid_on": "2026-12-03"}]}));
    assert!(bad.is_err());
    assert_eq!(d.call("get", json!({"type": "invoice", "id": a}))["paid_on"], Value::Null);
    let bad = d.try_call("payment_run", json!({"rows": [{"id": a, "paid_on": "2026-12-03"}, {"id": a, "paid_on": "2026-12-03"}]}));
    assert!(bad.is_err());
    let bad = d.try_call("payment_run", json!({"rows": [{"id": a, "paid_on": "2026-12-03"}, {"id": draft["id"], "paid_on": "2026-12-03"}]}));
    assert!(bad.is_err());
    assert_eq!(d.code("payment_run", json!({"rows": []})), "invalid");

    let r = d.call("payment_run", json!({"rows": [{"id": a, "paid_on": "2026-12-03"}, {"id": b, "paid_on": "2026-12-04"}]}));
    assert_eq!(r["paid"], 2);
    let got = d.call("get", json!({"type": "invoice", "id": a}));
    assert_eq!((got["paid_on"].clone(), got["status"].clone()), (json!("2026-12-03"), json!("bezahlt")));
    assert_eq!(d.call("get", json!({"type": "invoice", "id": b}))["paid_on"], "2026-12-04");
    assert_eq!(d.call("get", json!({"type": "invoice", "id": e}))["paid_on"], Value::Null);
    // now they count as already paid
    let p = d.call("payment_preview", json!({"text": format!("Rechnung {na}\n")}));
    assert_eq!(statuses(&p), ["paid"]);
    let _ = nb;
}
