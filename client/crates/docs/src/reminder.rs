//! Payment reminder PDF ("Zahlungserinnerung", "1. Mahnung", "2. Mahnung").

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::header::{map_image_err, prepare_head, present, rich_paragraphs, PracticeHeader};
use crate::invoice::money;
use crate::typeset::pdf;
use crate::DocError;

const TEMPLATE: &str = include_str!("reminder.typ");

/// Input data for [`render_reminder`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReminderData {
    pub header: PracticeHeader,
    pub client_name: String,
    pub client_street: Option<String>,
    pub client_zip_city: Option<String>,
    /// Optional salutation line above the body, e.g. "Sehr geehrte Frau Beispiel,".
    pub client_salutation: String,
    pub invoice_number: String,
    /// Invoice date formatted `TT.MM.JJJJ`.
    pub invoice_date: String,
    /// Original due date formatted `TT.MM.JJJJ`.
    pub original_due_date: String,
    pub invoice_amount_cents: i64,
    /// Reminder level: `1` = Zahlungserinnerung, `2` = 1. Mahnung, `3` = 2. Mahnung.
    pub level: u8,
    /// Reminder date formatted `TT.MM.JJJJ`.
    pub date: String,
    /// New payment due date formatted `TT.MM.JJJJ`.
    pub due_on: String,
    /// Optional reminder fee in cents (0 = omitted).
    pub fee_cents: i64,
    /// Total open amount in cents (invoice + fee).
    pub total_cents: i64,
    /// Custom intro/body text (`<b>`, `<i>`, `<u>`, lists and `${name}` supported). If empty, a default
    /// German text matching `level` is used.
    pub body: String,
    /// Optional variables for `${name}` substitution in `body`.
    pub variables: BTreeMap<String, String>,
    pub account_holder: String,
    pub iban: String,
    pub bic: String,
    /// Optional full-page background letterhead image `(bytes, ext)` (PNG or JPEG).
    pub letterhead_image: Option<(Vec<u8>, String)>,
}

/// German heading for a reminder level.
pub fn reminder_title(level: u8) -> &'static str {
    match level {
        1 => "Zahlungserinnerung",
        2 => "1. Mahnung",
        3 => "2. Mahnung",
        _ => "Mahnung",
    }
}

fn default_body(level: u8) -> &'static str {
    match level {
        1 => "bei der Durchsicht unserer Buchhaltung ist uns aufgefallen, dass die unten angeführte Rechnung noch offen ist. Sollte sich Ihre Überweisung mit diesem Schreiben gekreuzt haben, betrachten Sie diese Erinnerung bitte als gegenstandslos.",
        2 => "leider konnten wir bislang keinen Zahlungseingang für die unten angeführte Rechnung feststellen. Wir ersuchen Sie höflich, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.",
        _ => "trotz unserer bisherigen Erinnerungen ist die unten angeführte Rechnung weiterhin unbeglichen. Wir ersuchen Sie dringend, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.",
    }
}

/// Renders a payment reminder as an unencrypted A4 PDF.
pub fn render_reminder(data: &ReminderData) -> Result<Vec<u8>, DocError> {
    if data.invoice_number.trim().is_empty() {
        return Err(DocError::Input("invoice number is empty".into()));
    }
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let head = prepare_head(&data.header, &data.letterhead_image, &mut files)?;

    let mut recipient: Vec<String> = Vec::new();
    if !data.client_name.trim().is_empty() {
        recipient.push(data.client_name.trim().to_string());
    }
    if let Some(s) = present(&data.client_street) {
        recipient.push(s.to_string());
    }
    if let Some(z) = present(&data.client_zip_city) {
        recipient.push(z.to_string());
    }

    let title = reminder_title(data.level);
    let subject = format!("{title} – Rechnung Nr. {}", data.invoice_number.trim());
    let body_src = if data.body.trim().is_empty() { default_body(data.level) } else { data.body.as_str() };
    let body = rich_paragraphs(body_src, &data.variables);

    let mut pay_rows: Vec<[&str; 2]> = Vec::new();
    if !data.due_on.trim().is_empty() {
        pay_rows.push(["Zahlbar bis:", data.due_on.trim()]);
    }
    if !data.account_holder.trim().is_empty() {
        pay_rows.push(["Name:", data.account_holder.trim()]);
    }
    if !data.iban.trim().is_empty() {
        pay_rows.push(["IBAN:", data.iban.trim()]);
    }
    if !data.bic.trim().is_empty() {
        pay_rows.push(["BIC:", data.bic.trim()]);
    }
    pay_rows.push(["Zahlungsreferenz:", data.invoice_number.trim()]);

    let payload = json!({
        "doc_title": subject,
        "head": head,
        "recipient": recipient,
        "subject": subject,
        "date": data.date.trim(),
        "salutation": data.client_salutation.trim(),
        "body": body,
        "invoice_number": data.invoice_number.trim(),
        "invoice_date": data.invoice_date.trim(),
        "original_due_date": data.original_due_date.trim(),
        "invoice_amount": money(data.invoice_amount_cents),
        "has_fee": data.fee_cents > 0,
        "fee_amount": money(data.fee_cents),
        "total_amount": money(data.total_cents),
        "pay_rows": pay_rows,
    });
    files.push(("data.json".into(), serde_json::to_vec(&payload).map_err(|e| DocError::Input(e.to_string()))?));
    pdf(TEMPLATE, files).map_err(map_image_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample, TINY_PNG};

    fn sample_reminder(level: u8) -> ReminderData {
        ReminderData {
            header: PracticeHeader {
                letterhead: vec!["Mag. Maria Muster".into(), "Psychotherapeutin".into(), "Musterstraße 1, 1020 Wien".into()],
                registration_note: "Eingetragen in die Psychotherapeut:innenliste".into(),
                signature: Some(TINY_PNG.to_vec()),
                ..Default::default()
            },
            client_name: "Mag. Nina Beispiel".into(),
            client_street: Some("Beispielgasse 7/3".into()),
            client_zip_city: Some("1020 Wien".into()),
            client_salutation: "Sehr geehrte Frau Beispiel,".into(),
            invoice_number: "2026017".into(),
            invoice_date: "05.11.2026".into(),
            original_due_date: "19.11.2026".into(),
            invoice_amount_cents: 16000,
            level,
            date: "01.12.2026".into(),
            due_on: "15.12.2026".into(),
            fee_cents: if level >= 2 { 500 } else { 0 },
            total_cents: if level >= 2 { 16500 } else { 16000 },
            body: "bitte überweisen Sie den <b>offenen Betrag</b> fristgerecht.".into(),
            account_holder: "Mag. Maria Muster".into(),
            iban: "AT61 1904 3002 3457 3201".into(),
            bic: "BKAUATWW".into(),
            ..Default::default()
        }
    }

    #[test]
    fn reminder_levels_and_fees_render_properly() {
        for (level, label) in [(1, "Zahlungserinnerung"), (2, "1. Mahnung"), (3, "2. Mahnung")] {
            let pdf = render_reminder(&sample_reminder(level)).unwrap();
            assert!(pdf.starts_with(b"%PDF-"));
            sample(&format!("reminder_level_{level}.pdf"), &pdf);
            let text = pdf_text(&pdf);
            for part in [
                "Mag. Maria Muster",
                label,
                "Rechnung Nr. 2026017",
                "01.12.2026",
                "Sehr geehrte Frau Beispiel,",
                "offenen Betrag",
                "05.11.2026",
                "19.11.2026",
                "€ 160,00",
                "Zahlbar bis:",
                "15.12.2026",
                "AT61 1904 3002 3457 3201",
                "BKAUATWW",
                "Zahlungsreferenz:",
            ] {
                assert!(text.contains(part), "level {level} missing {part:?} in: {text}");
            }
            if level >= 2 {
                assert!(text.contains("Mahnspesen") && text.contains("€ 5,00") && text.contains("€ 165,00"), "{text}");
            } else {
                assert!(!text.contains("Mahnspesen"), "{text}");
            }
            assert!(!text.contains("<b>"));
        }
    }

    #[test]
    fn reminder_rejects_empty_invoice_number_and_supports_letterhead_image() {
        assert!(matches!(render_reminder(&ReminderData::default()), Err(DocError::Input(_))));
        let mut d = sample_reminder(1);
        d.body.clear();
        d.letterhead_image = Some((TINY_PNG.to_vec(), "png".into()));
        let pdf = render_reminder(&d).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf_text(&pdf).contains("Buchhaltung"));
    }
}
