//! The invoice PDF.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::header::{head_lines, map_image_err, present, push_image, push_letterhead_image, resolve_align, resolve_font, tenths_text, validate_margins};
use crate::rich::rich;
use crate::typeset::pdf_paged;
use crate::DocError;

const TEMPLATE: &str = include_str!("invoice.typ");

/// What is invoiced; decides the wording of the service line and the note below the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InvoiceKind {
    /// "T": Psychotherapie (Einzelpsychotherapie), shown with units and minutes.
    #[default]
    Therapy,
    /// "E": Psychotherapeutisches Informations- und Orientierungsgespräch (Erstgespräch), shown with minutes.
    FirstTalk,
    /// "A": Ausfallhonorar, no duration.
    Cancellation,
}

/// How the invoice is paid; decides the payment block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Payment {
    /// Überweisung: payment text, account, payment reference, due date.
    #[default]
    Transfer,
    /// Bar: paid on the spot; prints "Kein Registrierkassenbeleg."
    Cash,
    /// Karte: paid on the spot like cash; prints "Kein Registrierkassenbeleg."
    Card,
}

/// Who the invoice goes to. Empty or `None` lines are left out.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipient {
    /// Full name with titles, e.g. "Mag. Nina Muster".
    pub name: String,
    /// Street and number.
    pub street: Option<String>,
    /// Postcode and town in one line, e.g. "1020 Wien".
    pub zip_city: Option<String>,
    /// Social security number; printed as "SVNR: …" when `Some`. The core passes it only for therapy-like
    /// invoices of clients that have one (today's `show_svnr`).
    pub svnr: Option<String>,
}

/// Everything on an invoice, as plain values the core fills from its records.
///
/// Dates are already formatted (`TT.MM.JJJJ`), money is in cents, images are raw PNG or JPEG bytes. Free
/// texts are the practice's settings as typed: this crate applies the `<b>`/`<i>`/`<u>` rule and fills the
/// `${…}` variables from `variables`. Nothing in any field can change the layout or run code.
///
/// The struct has `Default` and `#[serde(default)]`, so later fields (cancellation document, VAT lines,
/// letterhead file) can be added without breaking callers that use `..Default::default()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InvoiceDoc {
    // --- page head ---
    /// Print the text letterhead (lines left, registration note and logo right). `false` is for a later
    /// letterhead file that already carries them.
    pub show_head: bool,
    /// Top page margin in mm (20 without a letterhead file).
    pub margin_top_mm: u32,
    /// Bottom page margin in mm (18 without a letterhead file).
    pub margin_bottom_mm: u32,
    /// Letterhead lines, one per line (name, title, address, e-mail); the first is printed larger. Free text
    /// with `<b>`/`<i>`/`<u>` (the editor in Einstellungen → Allgemein → Praxis); a letterhead without any formatting prints
    /// its first line bold, as before.
    pub letterhead: Vec<String>,
    /// "Eintragungsvermerk", small and grey at the top right; may have several lines (`\n`) and `<b>`/`<i>`/`<u>`.
    pub registration_note: String,
    /// Logo above the registration note (PNG or JPEG bytes), 26 mm wide.
    pub logo: Option<Vec<u8>>,
    /// Stamp / signature at the end (PNG or JPEG bytes), 60 mm wide.
    pub signature: Option<Vec<u8>>,
    /// Where the stamp / signature sits: "left" (default), "center" or "right".
    pub signature_align: String,
    /// Font family, one of [`crate::INVOICE_FONTS`]; anything else prints in the default (DejaVu Sans).
    pub font: String,

    // --- the invoice ---
    /// Heading word before "Nr."; "Rechnung" (a later cancellation document says "Stornorechnung").
    pub title: String,
    /// Invoice number as printed, e.g. "2026017"; also the payment reference.
    pub number: String,
    /// Invoice date, formatted `TT.MM.JJJJ`; also the date in the service line.
    pub date: String,
    pub recipient: Recipient,
    pub kind: InvoiceKind,
    /// Number of units in hundredths (kind Therapy: 200 → "2 Einheit(en)", 150 → "1,5 Einheit(en)").
    pub units_hundredths: u32,
    /// Minutes in total (kinds Therapy and FirstTalk: "100 Minuten").
    pub minutes: u32,
    /// Gross amount in cents; printed as "€ 160,00".
    pub amount_cents: i64,
    /// The "Dienstleistung" cell, one entry per line (the session kind's text, Stefan 2026-12-07); empty = the
    /// built-in wording of `kind`.
    pub service: Vec<String>,

    // --- notes below the table ---
    /// "Psychotherapiemethode:" line when `Some` and not empty.
    pub therapy_method: Option<String>,
    /// "ICD-10 Diagnose(n):" line when `Some`. The core passes it only when the diagnosis is to be printed
    /// (today's `show_diagnosis`: therapy-like, client has one, practice/client/invoice setting says yes).
    pub diagnosis: Option<String>,
    /// Text of the session kind (Einstellungen → Sitzungen → Sitzungsarten), its own paragraph under the method and
    /// diagnosis (free text, see above).
    pub kind_text: String,
    /// "ICD-10 Diagnose(n): …" as its own paragraph after the kind text (session kinds with "Diagnose auf
    /// Rechnung"); the core then passes `diagnosis` as `None`.
    pub diagnosis_paragraph: Option<String>,
    /// VAT exemption note (free text, see above), e.g. "Diese Leistung ist gemäß § 6 Abs. 1 Z 19 UStG steuerbefreit."
    pub vat_note: String,

    // --- payment ---
    pub payment: Payment,
    /// Print the "Zahlungsart:" line. `false` for invoices from before payment methods existed (they print
    /// exactly as they always did).
    pub show_method: bool,
    /// Payment text for transfers, e.g. "Bitte überweisen Sie den Betrag …" (free text).
    pub text_transfer: String,
    /// Payment text for cash and card, e.g. "Betrag dankend erhalten." (free text).
    pub text_cash: String,
    /// Account holder, printed as "Name:" (transfer only).
    pub account_holder: String,
    /// IBAN as printed (transfer only).
    pub iban: String,
    /// BIC (transfer only).
    pub bic: String,
    /// "Zahlbar bis:" date, formatted (transfer only); `None` for old invoices without a due date.
    pub due_on: Option<String>,
    /// "Überwiesen am:" date, formatted (transfer only); `Some` once the invoice is paid.
    pub paid_on: Option<String>,
    /// Print an EPC QR code ("GiroCode") for the transfer next to the payment block (transfer only, needs an IBAN,
    /// left out once paid or for amounts of 0 or less; Stefan 2026-12-08).
    pub qr: bool,
    /// Closing text of the practice (free text), after the payment block.
    pub invoice_text: String,
    /// Values for `${name}` variables in the free texts (anrede, name, betrag, datum, …; the list is
    /// `texts.VARIABLES` of the Django app). Unknown names stay as written.
    pub variables: BTreeMap<String, String>,
}

impl Default for InvoiceDoc {
    fn default() -> Self {
        Self {
            show_head: true,
            margin_top_mm: 20,
            margin_bottom_mm: 18,
            letterhead: Vec::new(),
            registration_note: String::new(),
            logo: None,
            signature: None,
            signature_align: "left".into(),
            font: String::new(),
            title: "Rechnung".into(),
            number: String::new(),
            date: String::new(),
            recipient: Recipient::default(),
            kind: InvoiceKind::Therapy,
            units_hundredths: 100,
            minutes: 50,
            amount_cents: 0,
            service: Vec::new(),
            therapy_method: None,
            diagnosis: None,
            kind_text: String::new(),
            diagnosis_paragraph: None,
            vat_note: String::new(),
            payment: Payment::Transfer,
            show_method: true,
            text_transfer: String::new(),
            text_cash: String::new(),
            account_holder: String::new(),
            iban: String::new(),
            bic: String::new(),
            qr: false,
            due_on: None,
            paid_on: None,
            invoice_text: String::new(),
            variables: BTreeMap::new(),
        }
    }
}

/// Cents as "160,00" (comma, two decimals, no thousands separator: Django's `floatformat:2` in `de-at`).
pub(crate) fn money(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    format!("{sign}{},{:02}", abs / 100, abs % 100)
}

/// Hundredths of a unit as "2", "1,5", "1,25": German comma, no trailing zeros.
pub fn units_text(hundredths: u32) -> String {
    let (whole, frac) = (hundredths / 100, hundredths % 100);
    match frac {
        0 => whole.to_string(),
        f if f % 10 == 0 => format!("{whole},{}", f / 10),
        f => format!("{whole},{f:02}"),
    }
}

/// The built-in "Dienstleistung" wording of a kind, one entry per line: printed when `service` is empty, and what
/// the core prefills an invoice's own service text with when no session kind supplies one.
pub fn default_service(kind: InvoiceKind) -> &'static [&'static str] {
    match kind {
        InvoiceKind::Therapy => &["Psychotherapie", "(Einzelpsychotherapie)"],
        InvoiceKind::FirstTalk => &["Psychotherapeutisches Informations- und Orientierungsgespräch"],
        InvoiceKind::Cancellation => &["Ausfallhonorar"],
    }
}

/// Additional invoice options for [`invoice_pdf_ext`]: VAT breakdown, cancellation invoice (Storno),
/// and full-page letterhead background image.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InvoiceExtras {
    /// VAT rate in tenths of a percent (e.g. 200 = 20 %, 100 = 10 %, 135 = 13,5 %); 0 = VAT-exempt.
    pub vat_rate_tenths: u32,
    /// Net amount in cents (used when `vat_rate_tenths > 0`).
    pub net_cents: i64,
    /// VAT amount in cents (used when `vat_rate_tenths > 0`).
    pub vat_cents: i64,
    /// Optional practice UID number (printed when `vat_rate_tenths > 0` and non-empty).
    pub uid: Option<String>,
    /// True for a cancellation invoice ("Stornorechnung / Gutschrift").
    pub is_storno: bool,
    /// Original invoice number being cancelled.
    pub cancels_number: Option<i64>,
    /// Optional original invoice date (`TT.MM.JJJJ`).
    pub cancels_date: Option<String>,
    /// Optional reason for cancellation.
    pub cancel_reason: String,
    /// Optional full-page background letterhead image `(bytes, ext)` (PNG or JPEG).
    pub letterhead_image: Option<(Vec<u8>, String)>,
    /// Optional custom payment-term text printed instead of "Zahlbar bis: TT.MM.JJJJ" (`due_date_mode == "text"`).
    pub due_date_text: Option<String>,
}

fn format_invoice_amount(cents: i64, is_storno: bool) -> String {
    if is_storno {
        let neg = if cents > 0 { -cents } else { cents };
        format!("{} €", money(neg))
    } else {
        format!("€ {}", money(cents))
    }
}

/// The invoice as an unencrypted PDF (A4, usually one page).
pub fn invoice_pdf(doc: &InvoiceDoc) -> Result<Vec<u8>, DocError> {
    invoice_pdf_ext(doc, &InvoiceExtras::default())
}

/// Like [`invoice_pdf`], with optional VAT lines, Storno layout, and full-page letterhead image.
pub fn invoice_pdf_ext(doc: &InvoiceDoc, extras: &InvoiceExtras) -> Result<Vec<u8>, DocError> {
    if doc.number.trim().is_empty() {
        return Err(DocError::Input("invoice number is empty".into()));
    }
    validate_margins(doc.margin_top_mm, doc.margin_bottom_mm)?;

    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let logo = if doc.show_head { push_image(&mut files, "logo", &doc.logo)? } else { None };
    let signature = push_image(&mut files, "signature", &doc.signature)?;
    let letterhead_image = push_letterhead_image(&mut files, &extras.letterhead_image)?;

    let is_storno = extras.is_storno;
    let has_vat = extras.vat_rate_tenths > 0;

    let has_kind_text = !doc.kind_text.trim().is_empty();
    let service = default_service(doc.kind).to_vec();
    let (duration, kind_note): (Vec<String>, Option<&str>) = match doc.kind {
        InvoiceKind::Therapy => (vec![format!("{} Einheit(en)", units_text(doc.units_hundredths)), format!("{} Minuten", doc.minutes)], None),
        InvoiceKind::FirstTalk => (
            vec![format!("{} Minuten", doc.minutes)],
            (!is_storno && !has_kind_text).then_some(
                "Das Informations- und Orientierungsgespräch ist keine psychotherapeutische Behandlung und kann \
                 daher nicht bei der gesetzlichen Krankenversicherung zur Kostenrückerstattung eingereicht werden.",
            ),
        ),
        InvoiceKind::Cancellation => (
            vec!["–".to_string()],
            (!is_storno && !has_kind_text).then_some(
                "Dieses Ausfallhonorar stellt keine psychotherapeutische Leistung dar und ist nicht bei der \
                 gesetzlichen Krankenversicherung einreichbar.",
            ),
        ),
    };

    let own_service: Vec<&str> = doc.service.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    let service = if own_service.is_empty() { service } else { own_service };
    let mut recipient = vec![doc.recipient.name.clone()];
    recipient.extend(present(&doc.recipient.street).map(String::from));
    recipient.extend(present(&doc.recipient.zip_city).map(String::from));
    recipient.extend(present(&doc.recipient.svnr).map(|s| format!("SVNR: {s}")));

    let mut notes: Vec<[&str; 2]> = Vec::new();
    if let Some(method) = present(&doc.therapy_method) {
        notes.push(["Psychotherapiemethode:", method]);
    }
    if let Some(diagnosis) = present(&doc.diagnosis) {
        notes.push(["ICD-10 Diagnose(n):", diagnosis]);
    }
    if has_vat {
        if let Some(uid) = present(&extras.uid) {
            notes.push(["UID-Nummer:", uid]);
        }
    }

    let cash = doc.payment != Payment::Transfer;
    let method_label = match doc.payment {
        Payment::Transfer => "Überweisung",
        Payment::Cash => "Bar",
        Payment::Card => "Karte",
    };
    let mut pay_rows: Vec<[&str; 2]> = Vec::new();
    if !is_storno {
        if !cash {
            pay_rows.push(["Name:", &doc.account_holder]);
            pay_rows.push(["IBAN:", &doc.iban]);
            pay_rows.push(["BIC:", &doc.bic]);
            pay_rows.push(["Zahlungsreferenz:", &doc.number]);
        }
        if doc.show_method {
            pay_rows.push(["Zahlungsart:", method_label]);
        }
        if !cash {
            if let Some(due) = present(&doc.due_on) {
                pay_rows.push(["Zahlbar bis:", due]);
            }
            if let Some(paid) = present(&doc.paid_on) {
                pay_rows.push(["Überwiesen am:", paid]);
            }
        }
    }

    let qr = if is_storno {
        None
    } else {
        match epc_payload(doc) {
            Some(payload) => {
                files.push(("epc.svg".into(), crate::qr::try_qr_svg(&payload)?.into_bytes()));
                Some("epc.svg")
            }
            None => None,
        }
    };

    let title = if is_storno { "Stornorechnung / Gutschrift" } else { doc.title.as_str() };
    let storno_ref = if is_storno {
        extras.cancels_number.map(|n| match present(&extras.cancels_date) {
            Some(d) => format!("Storno zu Rechnung Nr. {n} vom {d}"),
            None => format!("Storno zu Rechnung Nr. {n}"),
        })
    } else {
        None
    };
    let cancel_reason = if is_storno {
        let r = extras.cancel_reason.trim();
        (!r.is_empty()).then(|| r.to_string())
    } else {
        None
    };
    let storno_notice = if is_storno {
        Some(match extras.cancels_number {
            Some(n) => format!("Diese Stornorechnung hebt die Rechnung Nr. {n} zur Gänze auf. Es ist keine Zahlung zu leisten."),
            None => "Es ist keine Zahlung zu leisten.".into(),
        })
    } else {
        None
    };

    let vars = &doc.variables;
    let font = resolve_font(&doc.font);
    let align = resolve_align(&doc.signature_align);
    let data = json!({
        "doc_title": format!("{title} Nr. {}", doc.number),
        "show_head": doc.show_head,
        "margin_top": doc.margin_top_mm,
        "margin_bottom": doc.margin_bottom_mm,
        "font": font,
        "letterhead": head_lines(&doc.letterhead),
        "registration_note": rich(&doc.registration_note, &BTreeMap::new()),
        "letterhead_image": letterhead_image,
        "signature_align": align,
        "kind_text": rich(&doc.kind_text, vars),
        "diagnosis_paragraph": present(&doc.diagnosis_paragraph),
        "logo": logo,
        "signature": signature,
        "title": title,
        "number": doc.number,
        "date": doc.date,
        "storno_ref": storno_ref,
        "cancel_reason": cancel_reason,
        "storno_notice": storno_notice,
        "recipient": recipient,
        "service_date": doc.date,
        "duration": duration,
        "service": service,
        "has_vat": has_vat,
        "vat_rate_label": tenths_text(extras.vat_rate_tenths),
        "net_amount": format_invoice_amount(extras.net_cents, is_storno),
        "vat_amount": format_invoice_amount(extras.vat_cents, is_storno),
        "amount": format_invoice_amount(doc.amount_cents, is_storno),
        "notes": notes,
        "kind_note": kind_note,
        "vat_note": if has_vat { Vec::new() } else { rich(&doc.vat_note, vars) },
        "pay_text": if is_storno { Vec::new() } else { rich(if cash { &doc.text_cash } else { &doc.text_transfer }, vars) },
        "pay_rows": pay_rows,
        "due_date_text": if !is_storno && !cash {
            extras.due_date_text.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| rich(s, vars))
        } else {
            None
        },
        "qr": qr,
        "no_cash_register_receipt": !is_storno && cash,
        "invoice_text": if is_storno { Vec::new() } else { rich(&doc.invoice_text, vars) },
    });
    // An invoice is always one page (Stefan 2026-12-07): when the content runs over, it is set again smaller
    // (fonts, gaps, images), step by step, until it fits.
    let mut data = data;
    let mut last = None;
    for scale in FIT_SCALES {
        data["scale"] = json!(scale);
        let bytes = serde_json::to_vec(&data).map_err(|e| DocError::Input(e.to_string()))?;
        let mut with_data = files.clone();
        with_data.push(("data.json".into(), bytes));
        let (pdf, pages) = pdf_paged(TEMPLATE, with_data).map_err(map_image_err)?;
        if pages <= 1 {
            return Ok(pdf);
        }
        last = Some(pdf);
    }
    // Even the smallest setting runs over (pages of free text): better two pages than none.
    last.ok_or_else(|| DocError::Input("no scale tried".into()))
}

/// The EPC QR code text (European Payments Council, "Quick Response Code", version 002, UTF-8, SEPA credit
/// transfer) for this invoice, or `None` when none is to be printed: not asked for, no transfer, no IBAN, paid,
/// or no positive amount. Name max 70 characters, reference text max 140.
pub fn epc_payload(doc: &InvoiceDoc) -> Option<String> {
    let iban: String = doc.iban.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    if !doc.qr || doc.payment != Payment::Transfer || iban.len() < 15 || present(&doc.paid_on).is_some() || doc.amount_cents <= 0 {
        return None;
    }
    if doc.amount_cents > 99_999_999_999 {
        return None;
    }
    let clean = |s: &str, max: usize| s.replace(['\r', '\n'], " ").trim().chars().take(max).collect::<String>();
    let name = clean(&doc.account_holder, 70);
    if name.is_empty() {
        return None;
    }
    let bic: String = doc.bic.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    let amount = format!("EUR{}.{:02}", doc.amount_cents / 100, doc.amount_cents % 100);
    let text = clean(&format!("{} {}", doc.title, doc.number), 140);
    Some(["BCD", "002", "1", "SCT", &bic, &name, &iban, &amount, "", "", &text].join("\n"))
}

/// Sizes tried in turn until the invoice fits on one page.
const FIT_SCALES: [f64; 7] = [1.0, 0.92, 0.85, 0.78, 0.7, 0.62, 0.55];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample, TINY_PNG};

    pub(crate) fn transfer() -> InvoiceDoc {
        InvoiceDoc {
            letterhead: vec![
                "Mag. Maria Muster".into(),
                "Psychotherapeutin".into(),
                "Musterstraße 1/2, 1020 Wien".into(),
                "praxis@example.at · 0660 1234567".into(),
            ],
            registration_note: "Eingetragen in die Psychotherapeut:innenliste\ndes BMSGPK\nFachrichtung: Systemische Familientherapie".into(),
            number: "2026017".into(),
            date: "05.11.2026".into(),
            recipient: Recipient {
                name: "Mag. Nina Beispiel".into(),
                street: Some("Beispielgasse 7/3".into()),
                zip_city: Some("1020 Wien".into()),
                svnr: Some("1234 050390".into()),
            },
            kind: InvoiceKind::Therapy,
            units_hundredths: 200,
            minutes: 100,
            amount_cents: 16000,
            therapy_method: Some("Systemische Familientherapie".into()),
            diagnosis: Some("F32.1, F41.1".into()),
            vat_note: "Diese Leistung ist gemäß § 6 Abs. 1 Z 19 UStG steuerbefreit.".into(),
            payment: Payment::Transfer,
            text_transfer: "Bitte überweisen Sie den Betrag nach Erhalt der Rechnung auf folgendes Konto:".into(),
            text_cash: "Betrag dankend erhalten.".into(),
            account_holder: "Mag. Maria Muster".into(),
            iban: "AT61 1904 3002 3457 3201".into(),
            bic: "BKAUATWW".into(),
            due_on: Some("19.11.2026".into()),
            invoice_text: "Vielen Dank für Ihr <b>Vertrauen</b>.\nZweite <i>Zeile</i>.".into(),
            ..Default::default()
        }
    }

    #[test]
    fn transfer_invoice_has_number_name_amount_and_account() {
        let pdf = invoice_pdf(&transfer()).unwrap();
        sample("invoice_transfer.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in [
            "Mag. Maria Muster",
            "Eingetragen in die",
            "Rechnung Nr. 2026017",
            "05.11.2026",
            "Empfänger:in:",
            "Mag. Nina Beispiel",
            "Beispielgasse 7/3",
            "1020 Wien",
            "SVNR: 1234 050390",
            "Datum",
            "Dauer",
            "Dienstleistung",
            "Kosten",
            "2 Einheit(en)",
            "100 Minuten",
            "Psychotherapie",
            "(Einzelpsychotherapie)",
            "€ 160,00",
            "Gesamtbetrag",
            "Psychotherapiemethode:",
            "Systemische Familientherapie",
            "ICD-10 Diagnose(n):",
            "F32.1, F41.1",
            "§ 6 Abs. 1 Z 19 UStG steuerbefreit.",
            "Bitte überweisen Sie den Betrag",
            "Name:",
            "IBAN:",
            "AT61 1904 3002 3457 3201",
            "BIC:",
            "BKAUATWW",
            "Zahlungsreferenz:",
            "Zahlungsart:",
            "Überweisung",
            "Zahlbar bis:",
            "19.11.2026",
            "Vielen Dank für Ihr",
            "Vertrauen",
            "Zweite",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        assert_eq!(text.matches("€ 160,00").count(), 2);
        for absent in ["Registrierkassenbeleg", "Überwiesen am", "<b>", "Betrag dankend", "Storno", "Umsatzsteuer"] {
            assert!(!text.contains(absent), "unexpected {absent:?}");
        }
        assert_eq!(lopdf::Document::load_mem(&pdf).unwrap().get_pages().len(), 1);
    }

    #[test]
    fn cash_and_card_print_no_account_but_the_register_note() {
        for (payment, label) in [(Payment::Cash, "Bar"), (Payment::Card, "Karte")] {
            let doc = InvoiceDoc { payment, kind: InvoiceKind::FirstTalk, minutes: 50, amount_cents: 8000, diagnosis: None, ..transfer() };
            let pdf = invoice_pdf(&doc).unwrap();
            sample(&format!("invoice_{}.pdf", label.to_lowercase()), &pdf);
            let text = pdf_text(&pdf);
            for part in [
                "Kein Registrierkassenbeleg.",
                "Betrag dankend erhalten.",
                "€ 80,00",
                "50 Minuten",
                "Psychotherapeutisches Informations- und Orientierungsgespräch",
                "keine psychotherapeutische Behandlung",
            ] {
                assert!(text.contains(part), "missing {part:?} in: {text}");
            }
            assert!(text.contains(&format!("Zahlungsart: {label}")) || text.contains(&format!("Zahlungsart:{label}")), "{text}");
            for absent in ["IBAN", "AT61", "BIC", "Zahlungsreferenz", "Zahlbar bis", "Bitte überweisen", "Einheit(en)", "ICD-10"] {
                assert!(!text.contains(absent), "unexpected {absent:?}");
            }
        }
    }

    #[test]
    fn cancellation_fee_paid_by_transfer_and_legacy_invoice() {
        let doc = InvoiceDoc {
            kind: InvoiceKind::Cancellation,
            amount_cents: 123450,
            paid_on: Some("20.11.2026".into()),
            therapy_method: None,
            diagnosis: None,
            recipient: Recipient { name: "Nina Beispiel".into(), ..Default::default() },
            ..transfer()
        };
        let text = pdf_text(&invoice_pdf(&doc).unwrap());
        for part in ["Ausfallhonorar", "stellt keine psychotherapeutische Leistung dar", "Überwiesen am:", "20.11.2026", "€ 1234,50", "–"] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        for absent in ["Minuten", "SVNR", "Psychotherapiemethode", "ICD-10"] {
            assert!(!text.contains(absent), "unexpected {absent:?}");
        }

        // from before payment methods and due dates: neither line
        let legacy = InvoiceDoc { show_method: false, due_on: None, ..transfer() };
        let text = pdf_text(&invoice_pdf(&legacy).unwrap());
        assert!(!text.contains("Zahlungsart") && !text.contains("Zahlbar bis"));
        assert!(text.contains("Zahlungsreferenz:"));
        let legacy_cash = InvoiceDoc { show_method: false, payment: Payment::Cash, ..transfer() };
        let text = pdf_text(&invoice_pdf(&legacy_cash).unwrap());
        assert!(!text.contains("Zahlungsart") && text.contains("Kein Registrierkassenbeleg."));
    }

    #[test]
    fn hostile_text_is_printed_literally() {
        let nasty = [
            "#import \"@preview/x:1.0.0\": *",
            "#read(\"/etc/passwd\")",
            "]#panic(\"x\")[",
            "\\ back\\slash \\u{41}",
            "$ x^2 $",
            "*stern* _unter_ `code`",
            "@ref <label>",
            "#{ while true {} }",
            "\"quote\" 'single' -- --- ...",
            "= Titel",
            "- liste + plus / term: x",
            "//kommentar /* block */",
            "~tilde~ http://example.at <script>alert(1)</script>",
            "{\"json\": [1, 2]} \u{0} \u{feff}",
            "<b>offen ${name} ${nix}",
        ];
        for s in nasty {
            let doc = InvoiceDoc {
                letterhead: vec![s.into(), s.into()],
                registration_note: s.into(),
                title: "Rechnung".into(),
                number: format!("N {s}"),
                date: s.into(),
                recipient: Recipient { name: s.into(), street: Some(s.into()), zip_city: Some(s.into()), svnr: Some(s.into()) },
                therapy_method: Some(s.into()),
                diagnosis: Some(s.into()),
                vat_note: s.into(),
                text_transfer: s.into(),
                account_holder: s.into(),
                iban: s.into(),
                bic: s.into(),
                due_on: Some(s.into()),
                paid_on: Some(s.into()),
                invoice_text: s.into(),
                variables: BTreeMap::from([("name".to_string(), s.to_string())]),
                ..transfer()
            };
            let pdf = invoice_pdf(&doc).unwrap_or_else(|e| panic!("{s:?}: {e}"));
            let text = pdf_text(&pdf);
            // compare without whitespace and control characters: extraction may break lines anywhere
            let squeeze = |t: &str| t.chars().filter(|c| !c.is_whitespace() && !c.is_control() && *c != '\u{feff}').collect::<String>();
            let expected = squeeze(s);
            let got = squeeze(&text);
            assert!(got.matches(&expected).count() >= 10, "{s:?} not literal ({}×) in: {text}", got.matches(&expected).count());
        }
        let doc = InvoiceDoc { invoice_text: "#import ] \\ $ * @ <label> _ ` ~".repeat(40), ..transfer() };
        sample("invoice_hostile.pdf", &invoice_pdf(&doc).unwrap());
    }

    #[test]
    fn rich_text_and_variables() {
        let doc = InvoiceDoc {
            invoice_text: "Liebe ${anrede}, <u>bitte</u> <b>${betrag}</b> bis ${faellig}.".into(),
            variables: BTreeMap::from([
                ("anrede".to_string(), "Frau <i>Muster</i>".to_string()),
                ("betrag".to_string(), "160,00 €".to_string()),
                ("faellig".to_string(), "19.11.2026".to_string()),
            ]),
            ..transfer()
        };
        let text = pdf_text(&invoice_pdf(&doc).unwrap());
        assert!(text.contains("Liebe Frau <i>Muster</i>, bitte 160,00 € bis 19.11.2026."), "{text}");
    }

    #[test]
    fn images_are_placed_and_bad_ones_refused() {
        let with = InvoiceDoc { logo: Some(TINY_PNG.to_vec()), signature: Some(TINY_PNG.to_vec()), ..transfer() };
        let pdf = invoice_pdf(&with).unwrap();
        sample("invoice_images.pdf", &pdf);
        let plain = invoice_pdf(&transfer()).unwrap();
        let images = |bytes: &[u8]| {
            let doc = lopdf::Document::load_mem(bytes).unwrap();
            doc.objects
                .values()
                .filter(|o| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).is_ok_and(|n| n == b"Image")))
                .count()
        };
        assert_eq!(images(&plain), 0);
        assert!(images(&pdf) >= 1);

        let not_an_image = InvoiceDoc { logo: Some(b"GIF89a....".to_vec()), ..transfer() };
        assert!(matches!(invoice_pdf(&not_an_image), Err(DocError::Image(_))));
        let mut broken = TINY_PNG.to_vec();
        broken.truncate(30);
        let broken = InvoiceDoc { signature: Some(broken), ..transfer() };
        assert!(invoice_pdf(&broken).is_err());
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(matches!(invoice_pdf(&InvoiceDoc::default()), Err(DocError::Input(_))));
        assert!(matches!(invoice_pdf(&InvoiceDoc { margin_top_mm: 5000, ..transfer() }), Err(DocError::Input(_))));
    }

    #[test]
    fn without_head_and_with_wide_margins() {
        // what a letterhead file will need later
        let doc = InvoiceDoc { show_head: false, margin_top_mm: 55, margin_bottom_mm: 30, logo: Some(TINY_PNG.to_vec()), ..transfer() };
        let text = pdf_text(&invoice_pdf(&doc).unwrap());
        assert!(!text.contains("Psychotherapeutin") && !text.contains("Eingetragen"));
        assert!(text.contains("Rechnung Nr. 2026017"));
    }

    #[test]
    fn epc_qr_code_only_for_open_transfers() {
        let doc = InvoiceDoc { qr: true, amount_cents: 12345, ..transfer() };
        let payload = epc_payload(&doc).unwrap();
        let lines: Vec<&str> = payload.split('\n').collect();
        assert_eq!(&lines[..5], ["BCD", "002", "1", "SCT", "BKAUATWW"]);
        assert_eq!(lines[6], "AT611904300234573201");
        assert_eq!(lines[7], "EUR123.45");
        assert!(lines[10].contains(&doc.number));
        assert_eq!(lines.len(), 11);
        assert!(epc_payload(&InvoiceDoc { qr: false, ..doc.clone() }).is_none());
        assert!(epc_payload(&InvoiceDoc { payment: Payment::Cash, ..doc.clone() }).is_none());
        assert!(epc_payload(&InvoiceDoc { paid_on: Some("01.12.2026".into()), ..doc.clone() }).is_none());
        assert!(epc_payload(&InvoiceDoc { iban: String::new(), ..doc.clone() }).is_none());
        // printed: the PDF holds one more image than without
        let with = invoice_pdf(&doc).unwrap();
        let without = invoice_pdf(&InvoiceDoc { qr: false, ..doc.clone() }).unwrap();
        assert!(with.len() > without.len());
        assert!(!pdf_text(&with).contains("Banking-App"), "no help text under the QR code");
        sample("invoice_qr.pdf", &with);
    }

    #[test]
    fn money_format() {
        assert_eq!(money(0), "0,00");
        assert_eq!(money(5), "0,05");
        assert_eq!(money(8000), "80,00");
        assert_eq!(money(123456), "1234,56");
        assert_eq!(money(-16000), "-160,00");
    }

    #[test]
    fn decimal_units_print_with_a_comma() {
        assert_eq!((units_text(200), units_text(150), units_text(125), units_text(5)), ("2".into(), "1,5".into(), "1,25".into(), "0,05".into()));
        for (hundredths, printed) in [(150, "1,5 Einheit(en)"), (125, "1,25 Einheit(en)"), (200, "2 Einheit(en)")] {
            let text = pdf_text(&invoice_pdf(&InvoiceDoc { units_hundredths: hundredths, ..transfer() }).unwrap());
            assert!(text.contains(printed), "{printed} in {text}");
        }
    }

    #[test]
    fn doc_round_trips_through_json() {
        let doc = InvoiceDoc { logo: Some(vec![1, 2, 3]), ..transfer() };
        let json = serde_json::to_string(&doc).unwrap();
        assert_eq!(serde_json::from_str::<InvoiceDoc>(&json).unwrap(), doc);
        // missing fields take their defaults
        let small: InvoiceDoc = serde_json::from_str(r#"{"number":"1","payment":"Cash"}"#).unwrap();
        assert_eq!(small.title, "Rechnung");
        assert_eq!(small.payment, Payment::Cash);
        assert!(small.show_head);
    }

    #[test]
    fn font_kind_text_formatted_letterhead_and_signature_alignment() {
        let mut doc = transfer();
        doc.font = "Open Sans".into();
        doc.kind_text = "Einzelsetting, <b>${betrag}</b>".into();
        doc.variables.insert("betrag".into(), "160,00 €".into());
        doc.letterhead = vec!["<i>Mag. Maria Muster</i>".into(), "<b>Psychotherapeutin</b>".into()];
        doc.registration_note = "Eingetragen <u>BMSGPK</u>".into();
        doc.signature = Some(TINY_PNG.to_vec());
        doc.signature_align = "right".into();
        let pdf = invoice_pdf(&doc).unwrap();
        let raw = String::from_utf8_lossy(&pdf);
        assert!(raw.contains("OpenSans"), "font embedded");
        let text = pdf_text(&pdf);
        assert!(text.contains("Einzelsetting, 160,00 €"), "{text}");
        assert!(text.contains("Mag. Maria Muster") && text.contains("Eingetragen BMSGPK"), "{text}");
        assert!(!text.contains("<b>") && !text.contains("<i>"), "{text}");
        sample("invoice-font-open-sans.pdf", &pdf);

        // an unknown font falls back to the default
        doc.font = "Comic Sans".into();
        let raw = String::from_utf8_lossy(&invoice_pdf(&doc).unwrap()).to_string();
        assert!(raw.contains("DejaVuSans") && !raw.contains("OpenSans"));
    }

    #[test]
    fn always_one_page_and_diagnosis_paragraph() {
        let pages = |pdf: &[u8]| lopdf::Document::load_mem(pdf).unwrap().get_pages().len();
        // a long closing text and letterhead would run over at full size
        let mut doc = transfer();
        doc.invoice_text = (1..=30).map(|i| format!("Zeile {i} eines langen Schlusstextes der Praxis.")).collect::<Vec<_>>().join("\n");
        doc.letterhead = (1..=8).map(|i| format!("Briefkopfzeile {i}")).collect();
        doc.signature = Some(TINY_PNG.to_vec());
        let pdf = invoice_pdf(&doc).unwrap();
        assert_eq!(pages(&pdf), 1);
        let text = pdf_text(&pdf);
        assert!(text.contains("Zeile 30 eines langen"), "nothing cut off");
        sample("invoice-fit-one-page.pdf", &pdf);

        let doc = InvoiceDoc { diagnosis: None, diagnosis_paragraph: Some("F32.1, F41.1".into()), ..transfer() };
        let text = pdf_text(&invoice_pdf(&doc).unwrap());
        assert!(text.contains("ICD-10 Diagnose(n): F32.1, F41.1"), "{text}");
    }

    #[test]
    fn built_in_service_wording() {
        assert_eq!(default_service(InvoiceKind::Therapy), ["Psychotherapie", "(Einzelpsychotherapie)"]);
        assert_eq!(default_service(InvoiceKind::Cancellation), ["Ausfallhonorar"]);
        // a recipient with the name only (address and SVNR not printed)
        let doc = InvoiceDoc { recipient: Recipient { name: "Nina Beispiel".into(), ..Default::default() }, ..transfer() };
        let text = pdf_text(&invoice_pdf(&doc).unwrap());
        assert!(text.contains("Nina Beispiel") && !text.contains("Beispielgasse") && !text.contains("SVNR"), "{text}");
    }

    #[test]
    fn own_service_text_replaces_the_built_in_one() {
        let doc = InvoiceDoc { service: vec!["Paartherapie".into(), "(Doppeleinheit)".into(), " ".into()], ..transfer() };
        let text = pdf_text(&invoice_pdf(&doc).unwrap());
        assert!(text.contains("Paartherapie") && text.contains("(Doppeleinheit)"), "{text}");
        assert!(!text.contains("Einzelpsychotherapie"), "{text}");
    }

    #[test]
    fn vat_invoice_prints_net_vat_and_gross_without_exemption_note() {
        for (rate_tenths, label, net, vat, gross) in [
            (200, "20 %", 10000, 2000, 12000),
            (100, "10 %", 10000, 1000, 11000),
            (135, "13,5 %", 10000, 1350, 11350),
        ] {
            let doc = InvoiceDoc { amount_cents: gross, ..transfer() };
            let extras = InvoiceExtras {
                vat_rate_tenths: rate_tenths,
                net_cents: net,
                vat_cents: vat,
                uid: Some("ATU12345678".into()),
                ..Default::default()
            };
            let pdf = invoice_pdf_ext(&doc, &extras).unwrap();
            assert!(pdf.starts_with(b"%PDF-"));
            let text = pdf_text(&pdf);
            assert!(text.contains("Nettobetrag"), "{text}");
            assert!(text.contains(&format!("zuzüglich {label} USt")), "{text}");
            assert!(text.contains("Gesamtbetrag (Brutto)"), "{text}");
            assert!(text.contains("ATU12345678"), "{text}");
            assert!(!text.contains("steuerbefreit"), "VAT-exempt note should be omitted: {text}");
        }
    }

    #[test]
    fn storno_invoice_has_title_reference_negative_amount_and_no_qr() {
        let doc = InvoiceDoc { qr: true, amount_cents: -9000, number: "2026018".into(), ..transfer() };
        let extras = InvoiceExtras {
            is_storno: true,
            cancels_number: Some(2026017),
            cancels_date: Some("05.11.2026".into()),
            cancel_reason: "Irrtümlich erstellt".into(),
            ..Default::default()
        };
        let pdf = invoice_pdf_ext(&doc, &extras).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        sample("invoice_storno.pdf", &pdf);
        let text = pdf_text(&pdf);
        for part in [
            "Stornorechnung / Gutschrift Nr. 2026018",
            "Storno zu Rechnung Nr. 2026017 vom 05.11.2026",
            "Grund: Irrtümlich erstellt",
            "-90,00 €",
            "Es ist keine Zahlung zu leisten.",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        assert!(!text.contains("IBAN"), "no transfer block on Storno: {text}");
        // Verify no QR code SVG image was embedded
        let parsed = lopdf::Document::load_mem(&pdf).unwrap();
        let img_count = parsed
            .objects
            .values()
            .filter(|o| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).is_ok_and(|n| n == b"Image")))
            .count();
        assert_eq!(img_count, 0);
    }

    #[test]
    fn invoice_with_letterhead_background_image() {
        let doc = InvoiceDoc { show_head: false, margin_top_mm: 45, ..transfer() };
        let extras = InvoiceExtras { letterhead_image: Some((TINY_PNG.to_vec(), "png".into())), ..Default::default() };
        let pdf = invoice_pdf_ext(&doc, &extras).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let parsed = lopdf::Document::load_mem(&pdf).unwrap();
        let img_count = parsed
            .objects
            .values()
            .filter(|o| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).is_ok_and(|n| n == b"Image")))
            .count();
        assert!(img_count >= 1);

        let bad = InvoiceExtras { letterhead_image: Some((b"not-an-image".to_vec(), "png".into())), ..Default::default() };
        assert!(matches!(invoice_pdf_ext(&doc, &bad), Err(DocError::Image(_))));
    }

    #[test]
    fn custom_kind_text_suppresses_built_in_kind_note() {
        // FirstTalk with custom kind_text prints ONLY kind_text, not the built-in kind_note.
        let first_custom = InvoiceDoc {
            kind: InvoiceKind::FirstTalk,
            kind_text: "Eigener Hinweis zum Erstgespräch.".into(),
            ..transfer()
        };
        let text = pdf_text(&invoice_pdf(&first_custom).unwrap());
        assert!(text.contains("Eigener Hinweis zum Erstgespräch."), "{text}");
        assert!(!text.contains("keine psychotherapeutische Behandlung"), "built-in FirstTalk note must be suppressed: {text}");

        // FirstTalk with empty/whitespace kind_text still prints the built-in kind_note.
        let first_empty = InvoiceDoc { kind: InvoiceKind::FirstTalk, kind_text: "   ".into(), ..transfer() };
        let text = pdf_text(&invoice_pdf(&first_empty).unwrap());
        assert!(text.contains("keine psychotherapeutische Behandlung"), "built-in FirstTalk note missing: {text}");

        // Cancellation with custom kind_text prints ONLY kind_text, not the built-in kind_note.
        let cancel_custom = InvoiceDoc {
            kind: InvoiceKind::Cancellation,
            kind_text: "Eigener Hinweis zum Ausfallhonorar.".into(),
            ..transfer()
        };
        let text = pdf_text(&invoice_pdf(&cancel_custom).unwrap());
        assert!(text.contains("Eigener Hinweis zum Ausfallhonorar."), "{text}");
        assert!(!text.contains("stellt keine psychotherapeutische Leistung dar"), "built-in Cancellation note must be suppressed: {text}");

        // Cancellation with empty kind_text still prints the built-in kind_note.
        let cancel_empty = InvoiceDoc { kind: InvoiceKind::Cancellation, kind_text: String::new(), ..transfer() };
        let text = pdf_text(&invoice_pdf(&cancel_empty).unwrap());
        assert!(text.contains("stellt keine psychotherapeutische Leistung dar"), "built-in Cancellation note missing: {text}");
    }
}
