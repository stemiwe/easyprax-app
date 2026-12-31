//! Invoices beyond the record: the PDF, finalisation with number allocation, mail (design sections 6 and 9).
//!
//! **Finalising** fixes the number and the PDF. With a sync server: sync to head, pick the next free number,
//! build the PDF, and push one change (all invoice fields, number, `finalized_at`, the PDF's blob reference)
//! as an *exclusive* push with `base_seq` = head. Only when the server accepted it is the change applied
//! locally; on `conflict` nothing was applied, so the invoice is still a draft: pull, renumber, try again.
//! Without a server, or offline, the invoice is finalised locally only if this is the only active device.

use std::collections::BTreeMap;

use easyprax_docs::{
    encrypt_pdf, invoice_pdf_ext, reminder_title, render_reminder, Attachment, InvoiceDoc, InvoiceExtras, InvoiceKind, Mail, MailError, Payment,
    PracticeHeader, Recipient, ReminderData, SmtpConfig, SmtpSecurity,
};
use easyprax_proto::{envelope, Change, ChangeBatch, Op};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::blobs::{self, Local};
use crate::db::{meta_set, meta_u64};
use crate::domain::client::{load_client, Client};
use crate::domain::invoice::{anonymized_error, cancelled_by, effective_kind, load_invoice, next_number, Invoice};
use crate::domain::practice::{load_practice, Practice};
use crate::domain::reminder::{self, load_reminder, Reminder};
use crate::domain::settings::{self, MailLog, MailTemplate};
use crate::domain::{new_id, to_fields, Ctx, INVOICE, REMINDER};
use crate::error::{err, fail, internal, invalid, CoreError, Result};
use crate::state::load_keyring;
use crate::sync::{registered, Settled, SyncFail};
use crate::texts::{fill, tidy};
use crate::util::{add_days, b64, german_date, is_date, now_iso, split_vat, today, year_of, Money};
use crate::Core;

const FINALIZE_ATTEMPTS: usize = 6;

/// `invoice_cancel`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct CancelArgs {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) reason: String,
}

/// `reminder_create`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ReminderCreateArgs {
    pub(crate) invoice_id: String,
    #[serde(default)]
    pub(crate) fee: Option<Value>,
    #[serde(default)]
    pub(crate) due_on: Option<String>,
    #[serde(default)]
    pub(crate) body: Option<String>,
}

/// `reminder_send`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ReminderSendArgs {
    pub(crate) id: String,
    /// `"smtp"` (default) or `"program"` (mail program handover).
    #[serde(default)]
    pub(crate) mode: String,
    /// Optional edited subject/body from the send preview dialog (this mail only; template stays unchanged).
    #[serde(default)]
    pub(crate) subject: Option<String>,
    #[serde(default)]
    pub(crate) body: Option<String>,
}

/// `reminder_export`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ReminderExportArgs {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) path: String,
}

/// Shared letterhead header for Typst PDF generators (`render_reminder`, `render_statement`, etc.).
pub(crate) fn practice_header(ctx: &Ctx, practice: &Practice, with_signature: bool) -> Result<PracticeHeader> {
    Ok(PracticeHeader {
        show_head: !practice.letterhead_hide_head,
        margin_top_mm: practice.letterhead_top_mm,
        margin_bottom_mm: practice.letterhead_bottom_mm,
        letterhead: practice.letterhead.lines().map(str::to_string).collect(),
        registration_note: practice.printed_note(),
        logo: image(ctx, &practice.logo)?,
        signature: if with_signature { image(ctx, &practice.signature)? } else { None },
        signature_align: practice.signature_align.clone(),
        font: practice.invoice_font.clone(),
    })
}

/// Full-page letterhead background image `(bytes, ext)` if configured on the practice.
pub(crate) fn letterhead_image(ctx: &Ctx, practice: &Practice) -> Result<Option<(Vec<u8>, String)>> {
    let Some(bytes) = image(ctx, &practice.letterhead_file)? else {
        return Ok(None);
    };
    let ext = match practice.letterhead_file.get("mime").and_then(Value::as_str) {
        Some("image/jpeg") => "jpg",
        _ => "png",
    };
    Ok(Some((bytes, ext.to_string())))
}

/// `invoice_send` / `invoice_mail_open`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct SendArgs {
    pub(crate) id: String,
    /// Send an invoice that was already sent once more (the UI asks first); without it: "already_sent".
    #[serde(default)]
    pub(crate) again: bool,
    /// `invoice_send` only: subject and text as edited in the send dialog, for this one mail (the template stays).
    /// The text is taken as it is: the preview already carried the signature.
    #[serde(default)]
    pub(crate) subject: Option<String>,
    #[serde(default)]
    pub(crate) body: Option<String>,
}

/// The edited subject and text, checked; None = the template's.
fn edited(args: &SendArgs) -> Result<Option<(String, String)>> {
    let (Some(subject), Some(body)) = (&args.subject, &args.body) else { return Ok(None) };
    let subject = subject.split(['\r', '\n']).map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    if subject.is_empty() {
        return invalid("Der Betreff fehlt.");
    }
    if subject.chars().count() > 300 || body.chars().count() > 20_000 {
        return invalid("Betreff oder Text sind zu lang.");
    }
    Ok(Some((subject, body.replace("\r\n", "\n").trim_end().to_string())))
}

/// The value of every text variable for this invoice (`texts.values` of the Django app).
fn values(invoice: &Invoice, number: i64, client: &Client, practice: &Practice, template: Option<&MailTemplate>) -> BTreeMap<String, String> {
    let due = if invoice.cash() { String::new() } else { german_date(&invoice.effective_due(practice)) };
    let pairs = [
        ("anrede", client.anrede(template)),
        ("name", client.full_name()),
        ("vorname", client.first_name.clone()),
        ("nachname", client.last_name.clone()),
        ("rechnungsnummer", number.to_string()),
        ("nummer", number.to_string()),
        ("datum", german_date(&invoice.date)),
        ("betrag", invoice.amount.german()),
        ("zahlungsmittel", invoice.method_label().to_string()),
        ("faellig", due),
        ("praxis", practice.name.clone()),
    ];
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

pub(crate) fn template_of(ctx: &Ctx, client: &Client) -> Result<Option<MailTemplate>> {
    let all = settings::templates(ctx)?;
    Ok(settings::template_for(&all, client.mail_template_id.as_deref()).cloned())
}

/// The number an invoice carries, or the one a draft would get now.
fn number_of(ctx: &Ctx, invoice: &Invoice) -> Result<i64> {
    match invoice.number {
        Some(number) => Ok(number),
        None => next_number(ctx, year_of(&invoice.date).ok_or_else(|| internal("Rechnungsdatum"))?),
    }
}

pub(crate) fn image(ctx: &Ctx, reference: &Value) -> Result<Option<Vec<u8>>> {
    let Some(id) = reference.get("id").and_then(Value::as_str) else { return Ok(None) };
    match blobs::read(ctx.conn(), ctx.data_dir, id)? {
        Local::Here(bytes, _) => Ok(Some(bytes)),
        Local::Elsewhere(_) => fail("offline", "Logo oder Unterschrift liegen noch nicht auf diesem Gerät, und der Sync-Server ist nicht erreichbar."),
    }
}

fn some(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The parts of an invoice that came from the session's kind and the print switches.
struct Printed {
    service: Vec<String>,
    kind_text: String,
    diagnosis: Option<String>,
    diagnosis_paragraph: Option<String>,
    svnr: bool,
    address: bool,
}

/// Since 0.2.2: only the invoice's own texts and switches count (Stefan 2026-12-08). The diagnosis prints in the
/// line under the method.
fn own_texts(invoice: &Invoice, client: &Client) -> Printed {
    Printed {
        service: invoice.service.as_deref().unwrap_or_default().lines().map(str::to_string).collect(),
        kind_text: invoice.extra_text.clone().unwrap_or_default(),
        diagnosis: if invoice.print_diagnosis == Some(true) { some(&client.diagnosis) } else { None },
        diagnosis_paragraph: None,
        svnr: invoice.print_svnr != Some(false),
        address: invoice.print_address != Some(false),
    }
}

/// Invoices from before 0.2.2: texts from the session's kind as it is now, exactly as they always printed.
fn derived_texts(ctx: &Ctx, invoice: &Invoice, client: &Client, practice: &Practice) -> Result<Printed> {
    let therapy_like = invoice.kind == "T";
    // The text of the session's kind (Einstellungen → Sitzungen → Sitzungsarten), for invoices made from a session.
    let session_kind = match invoice.session_id.as_deref().map(|s| crate::domain::session::load_session(ctx, s)) {
        Some(Ok(session)) => session.kind_id,
        _ => None,
    };
    let kind = match session_kind {
        Some(kind) => settings::kinds(ctx)?.into_iter().find(|(id, _)| *id == kind).map(|(_, k)| k),
        None => None,
    };
    // A kind with "Diagnose auf Rechnung" prints the diagnosis as its own paragraph (unless this invoice says no);
    // otherwise the practice / client / invoice setting decides, as before, in the line under the method.
    let own_paragraph = kind.as_ref().is_some_and(|k| k.invoice_diagnosis) && invoice.show_diagnosis != "N";
    Ok(Printed {
        // The kind's name is the "Dienstleistung" on the invoice (Stefan 2026-12-07); one line per line.
        service: kind.as_ref().map(|k| k.name.lines().map(str::to_string).collect()).unwrap_or_default(),
        kind_text: kind.as_ref().map(|k| k.invoice_text.clone()).unwrap_or_default(),
        diagnosis: if !own_paragraph && therapy_like && invoice.prints_diagnosis(client, practice) { some(&client.diagnosis) } else { None },
        diagnosis_paragraph: if own_paragraph { some(&client.diagnosis) } else { None },
        svnr: therapy_like,
        address: true,
    })
}

/// The invoice as an unencrypted PDF, filled like `invoicing.render_pdf` fills its template.
fn render(ctx: &Ctx, invoice: &Invoice, number: i64) -> Result<Vec<u8>> {
    // A draft prints with the kind of its session as it is now.
    let mut invoice = invoice.clone();
    invoice.kind = effective_kind(ctx, &invoice)?;
    let invoice = &invoice;
    let practice = load_practice(ctx)?;
    let client = load_client(ctx, &invoice.client_id)?;
    let template = template_of(ctx, &client)?;
    let therapy_like = invoice.kind == "T";
    let transfer = !invoice.cash();
    let minutes = match settings::duration_of(ctx, invoice.units)? {
        Some(d) if therapy_like => d.minutes,
        _ => invoice.minutes(&practice),
    };
    let printed = if invoice.self_contained() { own_texts(invoice, &client) } else { derived_texts(ctx, invoice, &client, &practice)? };
    let (net_cents, vat_cents) = split_vat(invoice.amount.0, invoice.vat_rate);
    let (cancels_number, cancels_date) = match invoice.cancels_id.as_deref() {
        Some(orig_id) => match load_invoice(ctx, orig_id) {
            Ok(orig) => (orig.number, Some(german_date(&orig.date))),
            Err(_) => (None, None),
        },
        None => (None, None),
    };
    let doc = InvoiceDoc {
        show_head: !practice.letterhead_hide_head,
        margin_top_mm: practice.letterhead_top_mm,
        margin_bottom_mm: practice.letterhead_bottom_mm,
        letterhead: practice.letterhead.lines().map(str::to_string).collect(),
        registration_note: practice.printed_note(),
        logo: image(ctx, &practice.logo)?,
        signature: image(ctx, &practice.signature)?,
        signature_align: practice.signature_align.clone(),
        font: practice.invoice_font.clone(),
        kind_text: printed.kind_text,
        title: if invoice.is_storno() { "Stornorechnung / Gutschrift".into() } else { "Rechnung".into() },
        number: number.to_string(),
        date: german_date(&invoice.date),
        recipient: Recipient {
            name: client.full_name(),
            street: if printed.address { some(&client.street) } else { None },
            zip_city: if printed.address { some(&format!("{} {}", client.zip_code, client.city)) } else { None },
            svnr: if printed.svnr && !invoice.is_storno() { some(&client.svnr_full()) } else { None },
        },
        kind: match invoice.kind.as_str() {
            "E" => InvoiceKind::FirstTalk,
            "A" => InvoiceKind::Cancellation,
            _ => InvoiceKind::Therapy,
        },
        units_hundredths: invoice.units.0,
        minutes,
        amount_cents: invoice.amount.0,
        therapy_method: some(&practice.therapy_method),
        diagnosis: if invoice.is_storno() { None } else { printed.diagnosis },
        diagnosis_paragraph: if invoice.is_storno() { None } else { printed.diagnosis_paragraph },
        service: printed.service,
        vat_note: practice.vat_note.clone(),
        payment: match invoice.payment_method.as_str() {
            "B" => Payment::Cash,
            "K" => Payment::Card,
            _ => Payment::Transfer,
        },
        show_method: true,
        text_transfer: practice.text_transfer.clone(),
        text_cash: practice.text_cash.clone(),
        account_holder: practice.account_holder.clone(),
        iban: practice.iban.clone(),
        bic: practice.bic.clone(),
        due_on: if transfer && practice.effective_due_date_mode() == "date" { invoice.due_on.as_deref().map(german_date) } else { None },
        paid_on: if transfer { invoice.paid_on.as_deref().map(german_date) } else { None },
        qr: practice.invoice_qr,
        invoice_text: practice.invoice_text.clone(),
        variables: values(invoice, number, &client, &practice, template.as_ref()),
    };
    let extras = InvoiceExtras {
        vat_rate_tenths: invoice.vat_rate,
        net_cents,
        vat_cents,
        uid: some(&practice.uid),
        is_storno: invoice.is_storno(),
        cancels_number,
        cancels_date,
        cancel_reason: invoice.cancel_reason.clone(),
        letterhead_image: letterhead_image(ctx, &practice)?,
        due_date_text: if transfer && practice.effective_due_date_mode() == "text" { some(&practice.due_date_text) } else { None },
    };
    invoice_pdf_ext(&doc, &extras).map_err(|e| match e {
        easyprax_docs::DocError::Image(_) => err("invalid", "Logo, Unterschrift oder Briefpapier lassen sich nicht einfügen: bitte ein PNG- oder JPEG-Bild hochladen (Einstellungen → Praxis)."),
        other => internal(format!("Rechnungs-PDF ({other})")),
    })
}

/// Subject, body and attachment name of the invoice mail: the client's template, the cash text for cash and
/// card, variables filled in.
fn mail_texts(ctx: &Ctx, invoice: &Invoice, client: &Client, practice: &Practice) -> Result<(String, String, String)> {
    let number = number_of(ctx, invoice)?;
    let template = template_of(ctx, client)?;
    if invoice.is_storno() {
        let anrede = client.anrede(template.as_ref());
        let subject = format!("Stornorechnung {number} vom {}", german_date(&invoice.date));
        let body = format!(
            "{anrede},\n\nanbei erhalten Sie die Stornorechnung Nr. {number} vom {}. Es ist keine Zahlung zu leisten.",
            german_date(&invoice.date)
        );
        return Ok((subject, practice.signed(&body), format!("{number}.pdf")));
    }
    let vals = values(invoice, number, client, practice, template.as_ref());
    let (subject, body) = match &template {
        Some(t) => (t.subject.as_str(), if invoice.cash() { t.body_cash.as_str() } else { t.body.as_str() }),
        None => ("Rechnung ${nummer} vom ${datum}", ""),
    };
    Ok((tidy(&fill(subject, &vals, true)), practice.signed(&tidy(&fill(body, &vals, true))), format!("{number}.pdf")))
}

/// PDF file name for a payment reminder: level 1 uses "Zahlungserinnerung", levels 2/3 use "Mahnung-1"/"Mahnung-2".
pub(crate) fn reminder_filename(number: &str, level: u8) -> String {
    match level {
        1 => format!("Zahlungserinnerung-{number}.pdf"),
        2 => format!("Mahnung-1-{number}.pdf"),
        3 => format!("Mahnung-2-{number}.pdf"),
        other => format!("Mahnung-{other}-{number}.pdf"),
    }
}

/// Subject, body, attachment filename, and whether the original invoice PDF is attached for a payment reminder.
fn reminder_mail_texts(
    ctx: &Ctx,
    rem: &Reminder,
    invoice: &Invoice,
    client: &Client,
    practice: &Practice,
) -> Result<(String, String, String, bool)> {
    let number = invoice.number.unwrap_or(0);
    let num_str = if number > 0 { number.to_string() } else { "Rechnung".into() };
    let all = settings::templates(ctx)?;
    let inv_tpl = settings::template_for(&all, client.mail_template_id.as_deref());
    let informal = inv_tpl.is_some_and(|t| t.informal);
    let rem_tpl = settings::reminder_template_for(&all, rem.level, informal);
    let mut vals = values(invoice, number, client, practice, rem_tpl.or(inv_tpl));
    let title = reminder_title(rem.level);
    let total = Money(invoice.amount.0 + rem.fee.0);
    vals.insert("mahngebuehr".into(), rem.fee.german());
    vals.insert("gesamtbetrag".into(), total.german());
    vals.insert("neue_frist".into(), german_date(&rem.due_on));
    vals.insert("mahnstufe".into(), title.to_string());
    let (subject, body) = match rem_tpl {
        Some(t) => (tidy(&fill(&t.subject, &vals, true)), practice.signed(&tidy(&fill(&t.body, &vals, true)))),
        None => (
            format!("{title} – Rechnung Nr. {num_str}"),
            practice.signed(&format!(
                "{},\n\nim Anhang erhalten Sie eine {title} zu Rechnung Nr. {num_str} vom {} (neue Zahlungsfrist: {}).",
                client.anrede(inv_tpl),
                german_date(&invoice.date),
                german_date(&rem.due_on),
            )),
        ),
    };
    let uses_invoice_pdf = rem.level == 1 && practice.reminder_attachment == "invoice_pdf";
    let attachment = if uses_invoice_pdf { format!("{num_str}.pdf") } else { reminder_filename(&num_str, rem.level) };
    Ok((subject, body, attachment, uses_invoice_pdf))
}

pub(crate) fn smtp_config(practice: &Practice) -> Result<SmtpConfig> {
    if practice.smtp_host.is_empty() || practice.sender_email.is_empty() {
        return fail("smtp_not_configured", "Der E-Mail-Versand ist noch nicht eingerichtet (Einstellungen → E-Mail).");
    }
    Ok(SmtpConfig {
        host: practice.smtp_host.clone(),
        port: practice.smtp_port as u16,
        security: if practice.smtp_security == "tls" { SmtpSecurity::Tls } else { SmtpSecurity::StartTls },
        user: if practice.smtp_user.is_empty() { practice.sender_email.clone() } else { practice.smtp_user.clone() },
        password: practice.smtp_password.clone(),
    })
}

pub(crate) fn mail_failure(prefix: &str, e: &MailError) -> CoreError {
    err("smtp_failed", format!("{prefix} {} ({})", e.user_message(), e.detail()))
}

pub(crate) fn log_text(e: &MailError) -> String {
    e.to_string()
}

/// An invoice that still has its person (an anonymised one has no PDF and no mail).
fn load_named(ctx: &Ctx, id: &str) -> Result<Invoice> {
    let invoice = load_invoice(ctx, id)?;
    if invoice.anonymized {
        return Err(anonymized_error());
    }
    Ok(invoice)
}

pub(crate) fn mail_preview(ctx: &Ctx, id: &str) -> Result<Value> {
    let invoice = load_named(ctx, id)?;
    let client = load_client(ctx, &invoice.client_id)?;
    let (subject, body, attachment) = mail_texts(ctx, &invoice, &client, &load_practice(ctx)?)?;
    Ok(json!({ "to": client.email, "subject": subject, "body": body, "attachment": attachment }))
}

fn pdf_id(invoice: &Invoice) -> String {
    invoice.pdf.get("id").and_then(Value::as_str).unwrap_or_default().to_string()
}

/// The invoice changed between reading its PDF and making the mail (edited in another window or by a sync).
fn same_version(invoice: &Invoice, sending: &str) -> Result<()> {
    if pdf_id(invoice) == sending {
        Ok(())
    } else {
        fail("busy", "Die Rechnung hat sich gerade geändert. Bitte noch einmal versuchen.")
    }
}

/// What a successful sending writes; allowed on a final invoice (`store::FINAL_OPEN_FIELDS`). `sent_pdf` names the
/// version that went out: it is the one that counts from now on, also against an edit made meanwhile elsewhere.
fn sent_fields(to: &str, pdf_id: &str) -> BTreeMap<String, Value> {
    [("sent_at", json!(now_iso())), ("sent_to", json!(to)), ("sent_pdf", json!(pdf_id))].into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// The finalising change: every field of the invoice as it is now, the number, the time and the PDF.
fn finalising_change(ctx: &Ctx, id: &str) -> Result<Option<(Change, String)>> {
    let mut invoice = load_invoice(ctx, id)?;
    if invoice.locked() {
        return Ok(None);
    }
    let number = number_of(ctx, &invoice)?;
    // From here on the kind is fixed: the one of the session at the moment of finalising.
    invoice.kind = effective_kind(ctx, &invoice)?;
    invoice.number = Some(number);
    invoice.finalized_at = Some(now_iso());
    let pdf = render(ctx, &invoice, number)?;
    let reference = blobs::put(ctx.conn(), ctx.data_dir, &format!("{number}.pdf"), "application/pdf", &pdf)?;
    let blob_id = reference.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    invoice.pdf = reference;
    let fields = to_fields(&invoice)?.into_iter().collect();
    Ok(Some((ctx.store.change(INVOICE, id, Op::Upsert, fields)?, blob_id)))
}

/// The Storno invoice creation change for `orig_id`: checks preconditions, allocates next number, renders and
/// stores the Storno PDF blob, and returns `(Change, blob_id)`.
fn storno_change(ctx: &Ctx, orig_id: &str, storno_id: &str, reason: &str) -> Result<(Change, String)> {
    let orig = load_named(ctx, orig_id)?;
    if !orig.locked() {
        return invalid("Nur abgeschlossene Rechnungen können storniert werden.");
    }
    if orig.is_storno() {
        return invalid("Eine Stornorechnung kann nicht storniert werden.");
    }
    if cancelled_by(ctx, orig_id)?.is_some() {
        return fail("already_cancelled", "Diese Rechnung wurde schon storniert.");
    }
    let date = today();
    let year = year_of(&date).ok_or_else(|| internal("Stornodatum"))?;
    let number = next_number(ctx, year)?;
    let now = now_iso();
    let mut storno = Invoice {
        client_id: orig.client_id.clone(),
        number: Some(number),
        date,
        kind: orig.kind.clone(),
        units: orig.units,
        amount: Money(-orig.amount.0),
        payment_method: orig.payment_method.clone(),
        due_on: None,
        show_diagnosis: "N".into(),
        remarks: String::new(),
        session_id: None,
        paid_on: None,
        last_paid_on: None,
        finalized_at: Some(now.clone()),
        sent_at: None,
        sent_to: String::new(),
        created_at: now,
        pdf: Value::Null,
        vat_rate: orig.vat_rate,
        cancels_id: Some(orig_id.to_string()),
        cancel_reason: reason.to_string(),
        service: orig.service.clone(),
        extra_text: Some(String::new()),
        print_diagnosis: Some(false),
        print_svnr: Some(false),
        print_address: orig.print_address,
        ..Invoice::default()
    };
    let pdf = render(ctx, &storno, number)?;
    let reference = blobs::put(ctx.conn(), ctx.data_dir, &format!("{number}.pdf"), "application/pdf", &pdf)?;
    let blob_id = reference.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    storno.pdf = reference;
    let fields = to_fields(&storno)?.into_iter().collect();
    Ok((ctx.store.change(INVOICE, storno_id, Op::Upsert, fields)?, blob_id))
}

impl Core {
    /// Makes sure logo, signature and letterhead background are on this device before a PDF is built under the mutex.
    pub(crate) fn ensure_images(&self) -> Result<()> {
        let wanted: Vec<Value> = self.read(|ctx| {
            let practice = load_practice(ctx)?;
            let mut wanted = Vec::new();
            for reference in [&practice.logo, &practice.signature, &practice.letterhead_file] {
                if let Some(id) = reference.get("id").and_then(Value::as_str) {
                    if let Local::Elsewhere(stored) = blobs::read(ctx.conn(), ctx.data_dir, id)? {
                        wanted.push(stored);
                    }
                }
            }
            Ok(wanted)
        })?;
        for reference in wanted {
            self.fetch_blob(&reference)?;
        }
        Ok(())
    }

    /// The content of a blob, fetched from the server when this device does not have it yet.
    pub(crate) fn blob_bytes(&self, id: &str) -> Result<(Vec<u8>, Value)> {
        match self.read(|ctx| blobs::read(ctx.conn(), ctx.data_dir, id))? {
            Local::Here(bytes, reference) => Ok((bytes, reference)),
            Local::Elsewhere(reference) => Ok((self.fetch_blob(&reference)?, reference)),
        }
    }

    /// The PDF of a final invoice that is about to be sent, with the id of its version ("" = imported, no version).
    fn stored_pdf(&self, id: &str) -> Result<(Vec<u8>, String)> {
        let pdf_id = self.read(|ctx| Ok(pdf_id(&load_invoice(ctx, id)?)))?;
        let pdf = if pdf_id.is_empty() { self.pdf_bytes(id)?.0 } else { self.blob_bytes(&pdf_id)?.0 };
        Ok((pdf, pdf_id))
    }

    /// The unencrypted PDF: a draft is built fresh with its provisional number, a final invoice is the stored file.
    fn pdf_bytes(&self, id: &str) -> Result<(Vec<u8>, Option<i64>)> {
        let invoice = self.read(|ctx| load_named(ctx, id))?;
        if let Some(blob) = invoice.pdf.get("id").and_then(Value::as_str).filter(|_| invoice.locked()) {
            return Ok((self.blob_bytes(blob)?.0, invoice.number));
        }
        self.ensure_images()?;
        self.read(|ctx| {
            let invoice = load_invoice(ctx, id)?;
            let number = number_of(ctx, &invoice)?;
            Ok((render(ctx, &invoice, number)?, invoice.number))
        })
    }

    pub(crate) fn invoice_pdf(&self, id: &str) -> Result<Value> {
        let (pdf, number) = self.pdf_bytes(id)?;
        let filename = match number {
            Some(number) => format!("{number}.pdf"),
            None => "Entwurf.pdf".to_string(),
        };
        Ok(json!({ "pdf": b64(&pdf), "filename": filename }))
    }

    /// "Bearbeiten" on a final invoice that was not sent: a new version with its own PDF; all earlier PDFs stay
    /// (§ 131 BAO). Imported invoices (no PDF) go through `save` as before.
    pub(crate) fn invoice_edit(&self, id: &str, patch: &Map<String, Value>) -> Result<Value> {
        self.refresh();
        self.ensure_images()?;
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        self.write(|ctx| {
            let invoice = crate::domain::invoice::revised(ctx, id, patch)?;
            let number = invoice.number.ok_or_else(|| internal("Rechnungsnummer"))?;
            let pdf = render(ctx, &invoice, number)?;
            let mut fields: BTreeMap<String, Value> = to_fields(&invoice)?.into_iter().collect();
            fields.insert("pdf".into(), blobs::put(ctx.conn(), ctx.data_dir, &format!("{number}.pdf"), "application/pdf", &pdf)?);
            fields.insert("edited_at".into(), json!(now_iso()));
            ctx.store.write_revision(id, fields)
        })?;
        self.invoice_get(id)
    }

    /// The latest state from the other devices, if the server can be reached: makes it unlikely that an invoice is
    /// edited here while it was sent elsewhere, or sent in an old version. The merge rules settle the rest.
    pub(crate) fn refresh(&self) {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.read(registered).unwrap_or(false) {
            let _ = self.run_sync_locked();
        }
    }

    /// [`Core::refresh`] before a final invoice goes out (finalising a draft syncs by itself).
    fn refresh_final(&self, id: &str) -> Result<()> {
        if self.read(|ctx| load_invoice(ctx, id))?.locked() {
            self.refresh();
        }
        Ok(())
    }

    pub(crate) fn invoice_get(&self, id: &str) -> Result<Value> {
        self.read(|ctx| Ok(Value::Object(crate::domain::invoice::get(ctx, id)?)))
    }

    /// "Ohne E-Mail abschließen".
    pub(crate) fn invoice_finalize(&self, id: &str) -> Result<Value> {
        if self.read(|ctx| load_invoice(ctx, id))?.locked() {
            return fail("invoice_locked", "Die Rechnung ist schon abgeschlossen.");
        }
        {
            let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
            self.finalize_locked(id)?;
        }
        self.invoice_get(id)
    }

    /// Finalises a draft (see the module text). The caller holds `op_lock`.
    fn finalize_locked(&self, id: &str) -> Result<()> {
        self.ensure_images()?;
        // A practice that no server knows has exactly one device (pairing and recovery both need the
        // server): it numbers its invoices itself. From the moment it is registered, a number is only ever
        // given out through an exclusive push, because other devices may exist that this one has not heard of.
        if !self.read(registered)? {
            return self.write(|ctx| {
                if let Some((change, _)) = finalising_change(ctx, id)? {
                    ctx.store.commit_local(&change)?;
                }
                Ok(())
            });
        }
        let need_server = || err("offline_multi_device", "Zum Abschließen ist eine Verbindung zum Sync-Server nötig.");
        for _ in 0..FINALIZE_ATTEMPTS {
            let net = match self.net() {
                Ok(net) => net,
                Err(SyncFail::Off) => return Err(need_server()),
                Err(other) => return Err(other.into_error()),
            };
            // To the head: afterwards every number in use is known, the outbox is empty and no earlier
            // finalisation is waiting to be settled.
            let head = match self.run_sync_with(&net) {
                Ok(head) => head,
                Err(SyncFail::Offline) => return Err(need_server()),
                Err(other) => return Err(other.into_error()),
            };
            let prepared = self.write_at(net.generation, |ctx| {
                let Some((change, blob_id)) = finalising_change(ctx, id)? else { return Ok(false) };
                // Sealed and stored before it is sent, like every envelope; not applied yet: until the
                // server has accepted it the invoice is a draft.
                let device_seq = meta_u64(ctx.conn(), "device_seq")? + 1;
                let ring = load_keyring(ctx.conn())?;
                let batch = ChangeBatch { changes: vec![change], seen: crate::sync::all_seen(ctx)?, snapshot: false };
                let envelope = envelope::seal(&batch, net.practice_id, ctx.keys, device_seq, ring.current())?;
                ctx.conn().execute(
                    "INSERT INTO sealed (device_seq, envelope, changes, base_seq, payload, blob) VALUES (?1, ?2, 1, ?3, ?4, ?5)",
                    params![device_seq as i64, serde_json::to_string(&envelope)?, head as i64, serde_json::to_string(&batch.changes)?, blob_id],
                )?;
                meta_set(ctx.conn(), "device_seq", &device_seq.to_string())?;
                Ok(true)
            })?;
            if !prepared {
                return Ok(()); // another device finalised this very invoice meanwhile
            }
            match self.settle_exclusive(&net) {
                Ok(Settled::Accepted) => return Ok(()),
                // The head moved: the attempt is undone (number, envelope, PDF). Pull, renumber, again.
                Ok(Settled::Refused) => continue,
                Ok(Settled::Nothing) => return Err(internal("Abschluss")),
                Err(SyncFail::Offline) => {
                    // Unknown whether the server took it. The sealed envelope stays and is sent again, byte
                    // for byte, with the next sync: accepted, the invoice becomes final; refused, it stays a draft.
                    return fail("offline", "Die Verbindung zum Sync-Server ist beim Abschließen abgebrochen. Bitte die Rechnung nach der nächsten Synchronisierung prüfen und, falls sie noch ein Entwurf ist, erneut abschließen.");
                }
                Err(other) => return Err(other.into_error()),
            }
        }
        fail("busy", "Die Rechnung konnte nicht abgeschlossen werden, weil andere Geräte gleichzeitig Rechnungen abschließen. Bitte noch einmal versuchen.")
    }

    /// Creates a finalized Storno invoice (Gutschrift) cancelling a finalized non-Storno invoice.
    /// Allocates the next consecutive invoice number using the same exclusive push mechanism when synced.
    pub(crate) fn invoice_cancel(&self, args: &CancelArgs) -> Result<Value> {
        let reason = args.reason.trim().to_string();
        if reason.chars().count() > 500 {
            return invalid("Stornogrund: höchstens 500 Zeichen.");
        }
        self.read(|ctx| {
            let orig = load_named(ctx, &args.id)?;
            if !orig.locked() {
                return invalid("Nur abgeschlossene Rechnungen können storniert werden.");
            }
            if orig.is_storno() {
                return invalid("Eine Stornorechnung kann nicht storniert werden.");
            }
            if cancelled_by(ctx, &args.id)?.is_some() {
                return fail("already_cancelled", "Diese Rechnung wurde schon storniert.");
            }
            Ok(())
        })?;
        let storno_id = new_id();
        {
            let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
            self.ensure_images()?;
            if !self.read(registered)? {
                self.write(|ctx| {
                    let (change, _) = storno_change(ctx, &args.id, &storno_id, &reason)?;
                    ctx.store.commit_local(&change)
                })?;
            } else {
                let need_server = || err("offline_multi_device", "Zum Stornieren ist eine Verbindung zum Sync-Server nötig.");
                let mut accepted = false;
                for _ in 0..FINALIZE_ATTEMPTS {
                    let net = match self.net() {
                        Ok(net) => net,
                        Err(SyncFail::Off) => return Err(need_server()),
                        Err(other) => return Err(other.into_error()),
                    };
                    let head = match self.run_sync_with(&net) {
                        Ok(head) => head,
                        Err(SyncFail::Offline) => return Err(need_server()),
                        Err(other) => return Err(other.into_error()),
                    };
                    self.write_at(net.generation, |ctx| {
                        let (change, blob_id) = storno_change(ctx, &args.id, &storno_id, &reason)?;
                        let device_seq = meta_u64(ctx.conn(), "device_seq")? + 1;
                        let ring = load_keyring(ctx.conn())?;
                        let batch = ChangeBatch { changes: vec![change], seen: crate::sync::all_seen(ctx)?, snapshot: false };
                        let envelope = envelope::seal(&batch, net.practice_id, ctx.keys, device_seq, ring.current())?;
                        ctx.conn().execute(
                            "INSERT INTO sealed (device_seq, envelope, changes, base_seq, payload, blob) VALUES (?1, ?2, 1, ?3, ?4, ?5)",
                            params![device_seq as i64, serde_json::to_string(&envelope)?, head as i64, serde_json::to_string(&batch.changes)?, blob_id],
                        )?;
                        meta_set(ctx.conn(), "device_seq", &device_seq.to_string())?;
                        Ok(())
                    })?;
                    match self.settle_exclusive(&net) {
                        Ok(Settled::Accepted) => {
                            accepted = true;
                            break;
                        }
                        Ok(Settled::Refused) => continue,
                        Ok(Settled::Nothing) => return Err(internal("Storno")),
                        Err(SyncFail::Offline) => {
                            return fail("offline", "Die Verbindung zum Sync-Server ist beim Stornieren abgebrochen. Bitte nach der nächsten Synchronisierung prüfen.");
                        }
                        Err(other) => return Err(other.into_error()),
                    }
                }
                if !accepted {
                    return fail("busy", "Die Rechnung konnte nicht storniert werden, weil andere Geräte gleichzeitig Rechnungen abschließen. Bitte noch einmal versuchen.");
                }
            }
        }
        self.invoice_get(&storno_id)
    }

    // ---- Mahnungen (payment reminders) ----------------------------------------------------------------------

    /// Creates a new payment reminder (level 1..=3) for an open, finalized, non-Storno, non-cancelled invoice.
    pub(crate) fn reminder_create(&self, args: &ReminderCreateArgs) -> Result<Value> {
        self.ensure_images()?;
        let id = self.write(|ctx| {
            let invoice = load_named(ctx, &args.invoice_id)?;
            if !invoice.locked() {
                return invalid("Für einen Entwurf kann keine Mahnung erstellt werden.");
            }
            if invoice.is_storno() {
                return invalid("Für eine Stornorechnung kann keine Mahnung erstellt werden.");
            }
            if cancelled_by(ctx, &args.invoice_id)?.is_some() {
                return invalid("Für eine stornierte Rechnung kann keine Mahnung erstellt werden.");
            }
            if !invoice.is_open() {
                return invalid("Die Rechnung ist bereits bezahlt.");
            }
            let existing = reminder::for_invoice(ctx, &args.invoice_id)?;
            let level = existing.iter().map(|(_, r)| r.level).max().unwrap_or(0) + 1;
            if level > 3 {
                return invalid("Es wurden bereits alle 3 Mahnstufen erstellt.");
            }
            let practice = load_practice(ctx)?;
            let client = load_client(ctx, &invoice.client_id)?;
            let template = template_of(ctx, &client)?;
            let number = invoice.number.ok_or_else(|| internal("Rechnungsnummer"))?;
            let date = today();
            let due_on = match args.due_on.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(d) => {
                    if !is_date(d) {
                        return invalid("Fällig am: bitte ein gültiges Datum eingeben.");
                    }
                    d.to_string()
                }
                None => add_days(&date, i64::from(practice.reminder_term_days)).unwrap_or_else(|| date.clone()),
            };
            let fee = match &args.fee {
                Some(v) if !v.is_null() => Money::from_value(v).ok_or_else(|| err("invalid", "Mahnspesen: bitte einen Betrag ab 0 eingeben."))?,
                _ => practice.reminder_fee,
            };
            let body = match args.body.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(b) => {
                    if b.chars().count() > 10_000 {
                        return invalid("Text: höchstens 10000 Zeichen.");
                    }
                    b.to_string()
                }
                None => {
                    let configured = match level {
                        1 => practice.reminder_text_1.trim(),
                        2 => practice.reminder_text_2.trim(),
                        _ => practice.reminder_text_3.trim(),
                    };
                    if configured.is_empty() { reminder::default_body(level).to_string() } else { configured.to_string() }
                }
            };
            let data = ReminderData {
                header: practice_header(ctx, &practice, true)?,
                client_name: client.full_name(),
                client_street: some(&client.street),
                client_zip_city: some(&format!("{} {}", client.zip_code, client.city)),
                client_salutation: format!("{},", client.anrede(template.as_ref())),
                invoice_number: number.to_string(),
                invoice_date: german_date(&invoice.date),
                original_due_date: german_date(&invoice.effective_due(&practice)),
                invoice_amount_cents: invoice.amount.0,
                level,
                date: german_date(&date),
                due_on: german_date(&due_on),
                fee_cents: fee.0,
                total_cents: invoice.amount.0 + fee.0,
                body: body.clone(),
                variables: values(&invoice, number, &client, &practice, template.as_ref()),
                account_holder: practice.account_holder.clone(),
                iban: practice.iban.clone(),
                bic: practice.bic.clone(),
                letterhead_image: letterhead_image(ctx, &practice)?,
            };
            let pdf = render_reminder(&data).map_err(|e| match e {
                easyprax_docs::DocError::Image(_) => err("invalid", "Logo, Unterschrift oder Briefpapier lassen sich nicht einfügen."),
                other => internal(format!("Mahnungs-PDF ({other})")),
            })?;
            let filename = reminder_filename(&number.to_string(), level);
            let pdf_ref = blobs::put(ctx.conn(), ctx.data_dir, &filename, "application/pdf", &pdf)?;
            let rem_id = new_id();
            let rem = Reminder {
                client_id: invoice.client_id.clone(),
                invoice_id: args.invoice_id.clone(),
                level,
                date,
                due_on,
                fee,
                body,
                sent_at: None,
                pdf: pdf_ref,
                created_at: now_iso(),
            };
            let fields = to_fields(&rem)?.into_iter().collect();
            ctx.store.write(REMINDER, &rem_id, fields)?;
            Ok(rem_id)
        })?;
        self.read(|ctx| Ok(Value::Object(reminder::get(ctx, &id)?)))
    }

    fn reminder_pdf_bytes(&self, id: &str) -> Result<(Vec<u8>, String)> {
        let (blob_id, filename) = self.read(|ctx| {
            let rem = load_reminder(ctx, id)?;
            let inv = load_invoice(ctx, &rem.invoice_id).ok();
            let num = inv.and_then(|i| i.number).map(|n| n.to_string()).unwrap_or_else(|| "Rechnung".into());
            let blob = rem.pdf.get("id").and_then(Value::as_str).ok_or_else(|| internal("Mahnungs-PDF fehlt"))?.to_string();
            Ok((blob, reminder_filename(&num, rem.level)))
        })?;
        Ok((self.blob_bytes(&blob_id)?.0, filename))
    }

    /// Attachment for sending a payment reminder: when `practice.reminder_attachment == "invoice_pdf"` and
    /// `rem.level == 1`, re-attaches the original invoice PDF; otherwise attaches the reminder PDF.
    fn reminder_attachment_bytes(&self, id: &str) -> Result<(Vec<u8>, String, bool)> {
        let (use_invoice, invoice_id, inv_num) = self.read(|ctx| {
            let rem = load_reminder(ctx, id)?;
            let practice = load_practice(ctx)?;
            let inv = load_invoice(ctx, &rem.invoice_id)?;
            let use_invoice = rem.level == 1 && practice.reminder_attachment == "invoice_pdf";
            let num = inv.number.map(|n| n.to_string()).unwrap_or_else(|| "Rechnung".into());
            Ok((use_invoice, rem.invoice_id, num))
        })?;
        if use_invoice {
            let (pdf, _) = self.stored_pdf(&invoice_id)?;
            Ok((pdf, format!("{inv_num}.pdf"), true))
        } else {
            let (pdf, filename) = self.reminder_pdf_bytes(id)?;
            Ok((pdf, filename, false))
        }
    }

    pub(crate) fn reminder_pdf(&self, id: &str) -> Result<Value> {
        let (pdf, filename) = self.reminder_pdf_bytes(id)?;
        Ok(json!({ "pdf": b64(&pdf), "filename": filename }))
    }

    pub(crate) fn reminder_export(&self, args: &ReminderExportArgs) -> Result<Value> {
        let target = export_target(&self.data_dir, &args.path)?;
        let (pdf, _) = self.reminder_pdf_bytes(&args.id)?;
        write_export(&target, &pdf).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({}))
    }

    pub(crate) fn reminder_mail_preview(&self, id: &str) -> Result<Value> {
        self.read(|ctx| {
            let rem = load_reminder(ctx, id)?;
            let invoice = load_named(ctx, &rem.invoice_id)?;
            let client = load_client(ctx, &rem.client_id)?;
            let practice = load_practice(ctx)?;
            let (subject, body, attachment, uses_invoice_pdf) = reminder_mail_texts(ctx, &rem, &invoice, &client, &practice)?;
            Ok(json!({
                "to": client.email,
                "subject": subject,
                "body": body,
                "attachment": attachment,
                "uses_invoice_pdf": uses_invoice_pdf,
            }))
        })
    }

    pub(crate) fn reminder_send(&self, args: &ReminderSendArgs) -> Result<Value> {
        if args.mode.trim() == "program" {
            return self.reminder_mail_open(&args.id);
        }
        let edit = match (&args.subject, &args.body) {
            (Some(s), Some(b)) => {
                let s = s.split(['\r', '\n']).map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
                if s.is_empty() {
                    return invalid("Der Betreff fehlt.");
                }
                if s.chars().count() > 300 || b.chars().count() > 20_000 {
                    return invalid("Betreff oder Text sind zu lang.");
                }
                Some((s, b.replace("\r\n", "\n").trim_end().to_string()))
            }
            _ => None,
        };
        let (pdf, filename, _) = self.reminder_attachment_bytes(&args.id)?;
        let (config, mail, client_id, invoice_id, copy, generation) = {
            let mut state = self.state();
            state.last_touch = std::time::Instant::now();
            let generation = state.generation;
            let ctx = state.ready()?.ctx(&self.data_dir);
            let rem = load_reminder(&ctx, &args.id)?;
            let invoice = load_named(&ctx, &rem.invoice_id)?;
            let client = load_client(&ctx, &rem.client_id)?;
            if client.email.is_empty() {
                return fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
            }
            if client.invoice_password.is_empty() {
                return invalid("Bei dieser Person fehlt das Passwort für Rechnungen.");
            }
            let practice = load_practice(&ctx)?;
            let (mut subject, mut body, _, _) = reminder_mail_texts(&ctx, &rem, &invoice, &client, &practice)?;
            if let Some((s, b)) = &edit {
                (subject, body) = (s.clone(), b.clone());
            }
            let encrypted = encrypt_pdf(&pdf, &client.invoice_password)
                .map_err(|_| err("invalid", "Das Passwort für Rechnungen enthält Zeichen, mit denen sich ein PDF nicht schützen lässt."))?;
            let copy = practice.mail_copy && !practice.sender_email.is_empty();
            let mail = Mail {
                from_name: practice.sender_name.clone(),
                from_email: practice.sender_email.clone(),
                to: client.email.clone(),
                bcc: copy.then(|| practice.sender_email.clone()),
                subject,
                body,
                attachment: Some(Attachment { filename, mime: "application/pdf".into(), data: encrypted }),
            };
            (smtp_config(&practice)?, mail, rem.client_id.clone(), rem.invoice_id.clone(), copy, generation)
        };
        let sent = self.options.mailer.send(&config, &mail);
        let entry = MailLog {
            client_id: Some(client_id),
            invoice_id: Some(invoice_id),
            recipient: mail.to.clone(),
            kind: "reminder".into(),
            subject: mail.subject.clone(),
            ok: sent.is_ok(),
            error: sent.as_ref().err().map(log_text).unwrap_or_default(),
            copy,
            ..MailLog::default()
        };
        self.write_at(generation, |ctx| {
            settings::add_mail_log(ctx, entry)?;
            if sent.is_ok() {
                ctx.store.write(REMINDER, &args.id, [("sent_at".to_string(), json!(now_iso()))].into())?;
            }
            Ok(())
        })?;
        match sent {
            Ok(()) => self.read(|ctx| Ok(Value::Object(reminder::get(ctx, &args.id)?))),
            Err(e) => Err(mail_failure("Die Zahlungserinnerung wurde nicht verschickt:", &e)),
        }
    }

    /// Hands a payment reminder's encrypted PDF to the user's own mail program ("Als Mail öffnen").
    pub(crate) fn reminder_mail_open(&self, id: &str) -> Result<Value> {
        self.host.mail_program().map_err(|message| err("unsupported", message))?;
        let (pdf, filename, _) = self.reminder_attachment_bytes(id)?;
        let (draft, client_id, invoice_id, generation) = {
            let mut state = self.state();
            state.last_touch = std::time::Instant::now();
            let generation = state.generation;
            let ctx = state.ready()?.ctx(&self.data_dir);
            let rem = load_reminder(&ctx, id)?;
            let invoice = load_named(&ctx, &rem.invoice_id)?;
            let client = load_client(&ctx, &rem.client_id)?;
            if client.invoice_password.is_empty() {
                return invalid("Bei dieser Person fehlt das Passwort für Rechnungen.");
            }
            let practice = load_practice(&ctx)?;
            let (subject, body, _, _) = reminder_mail_texts(&ctx, &rem, &invoice, &client, &practice)?;
            let encrypted = encrypt_pdf(&pdf, &client.invoice_password)
                .map_err(|_| err("invalid", "Das Passwort für Rechnungen enthält Zeichen, mit denen sich ein PDF nicht schützen lässt."))?;
            let draft = crate::MailDraft {
                from: practice.sender_email.clone(),
                to: client.email.clone(),
                subject,
                body,
                attachment_name: filename,
                attachment: encrypted,
            };
            (draft, rem.client_id.clone(), rem.invoice_id.clone(), generation)
        };
        let opened = self.host.open_mail(&draft);
        let entry = MailLog {
            client_id: Some(client_id),
            invoice_id: Some(invoice_id),
            recipient: draft.to.clone(),
            kind: "reminder".into(),
            subject: draft.subject.clone(),
            ok: opened.is_ok(),
            error: opened.as_ref().err().map(|e| format!("Mailprogramm: {e}")).unwrap_or_default(),
            via: "program".into(),
            ..MailLog::default()
        };
        self.write_at(generation, |ctx| {
            settings::add_mail_log(ctx, entry)?;
            if opened.is_ok() {
                ctx.store.write(REMINDER, id, [("sent_at".to_string(), json!(now_iso()))].into())?;
            }
            Ok(())
        })?;
        match opened {
            Ok(()) => self.read(|ctx| Ok(Value::Object(reminder::get(ctx, id)?))),
            Err(e) => fail("mail_program", format!("Das Mailprogramm ließ sich nicht öffnen ({e}).")),
        }
    }

    /// Finalises if still a draft, then mails the encrypted PDF; also "Erneut senden" and, with `again`, a
    /// second mail of an invoice already sent (every send is logged; `sent_at`/`sent_to` name the latest).
    pub(crate) fn invoice_send(&self, args: &SendArgs) -> Result<Value> {
        let id = args.id.as_str();
        let edit = edited(args)?;
        self.refresh_final(id)?;
        // Everything that would make the mail impossible is checked before anything becomes final.
        let draft = self.read(|ctx| {
            let invoice = load_named(ctx, id)?;
            if invoice.sent_at.is_some() && !args.again {
                return fail("already_sent", "Diese Rechnung wurde schon verschickt.");
            }
            let client = load_client(ctx, &invoice.client_id)?;
            if client.email.is_empty() {
                return fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
            }
            smtp_config(&load_practice(ctx)?)?;
            if client.invoice_password.is_empty() {
                return invalid("Bei dieser Person fehlt das Passwort für Rechnungen.");
            }
            Ok(!invoice.locked())
        })?;
        if draft {
            let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
            self.finalize_locked(id)?;
        }
        let (pdf, pdf_id) = self.stored_pdf(id)?;

        let (config, mail, client_id, copy, generation) = {
            let mut state = self.state();
            state.last_touch = std::time::Instant::now(); // sending is activity: no auto-lock in the middle
            let generation = state.generation;
            let session = state.ready()?;
            let ctx = session.ctx(&self.data_dir);
            let invoice = load_invoice(&ctx, id)?;
            if !invoice.locked() {
                return fail("invalid", "Die Rechnung ist noch ein Entwurf und kann so nicht verschickt werden.");
            }
            same_version(&invoice, &pdf_id)?;
            let client = load_client(&ctx, &invoice.client_id)?;
            let practice = load_practice(&ctx)?;
            let (mut subject, mut body, filename) = mail_texts(&ctx, &invoice, &client, &practice)?;
            if let Some((s, b)) = &edit {
                (subject, body) = (s.clone(), b.clone());
            }
            let encrypted = encrypt_pdf(&pdf, &client.invoice_password)
                .map_err(|_| err("invalid", "Das Passwort für Rechnungen enthält Zeichen, mit denen sich ein PDF nicht schützen lässt."))?;
            let copy = practice.mail_copy && !practice.sender_email.is_empty();
            let mail = Mail {
                from_name: practice.sender_name.clone(),
                from_email: practice.sender_email.clone(),
                to: client.email.clone(),
                bcc: copy.then(|| practice.sender_email.clone()),
                subject,
                body,
                attachment: Some(Attachment { filename, mime: "application/pdf".into(), data: encrypted }),
            };
            (smtp_config(&practice)?, mail, invoice.client_id.clone(), copy, generation)
        };

        let sent = self.options.mailer.send(&config, &mail);
        let entry = MailLog {
            client_id: Some(client_id),
            invoice_id: Some(id.to_string()),
            recipient: mail.to.clone(),
            kind: "rechnung".into(),
            subject: mail.subject.clone(),
            ok: sent.is_ok(),
            error: sent.as_ref().err().map(log_text).unwrap_or_default(),
            copy,
            ..MailLog::default()
        };
        self.write_at(generation, |ctx| {
            settings::add_mail_log(ctx, entry)?;
            if sent.is_ok() {
                ctx.store.write(INVOICE, id, sent_fields(&mail.to, &pdf_id))?;
            }
            Ok(())
        })?;
        match sent {
            Ok(()) => self.invoice_get(id),
            Err(e) => Err(mail_failure("Die Rechnung ist abgeschlossen, aber die E-Mail wurde nicht verschickt:", &e)),
        }
    }

    /// "Als Mail öffnen": finalises a draft like "Ohne E-Mail abschließen" and hands the mail to the user's own
    /// mail program: recipient, sender (the practice's `sender_email`), subject, text with signature and the
    /// encrypted PDF as attachment. The core never writes a file for it: the host gets the encrypted bytes and
    /// keeps them only where the mail program can read them and nobody else (see the shell's `mail_program`).
    /// The user may still edit the mail and sends it there; the invoice counts as sent (the mail log notes that
    /// it went to the mail program). `again`: an invoice already sent is handed over once more.
    pub(crate) fn invoice_mail_open(&self, args: &SendArgs) -> Result<Value> {
        let id = args.id.as_str();
        self.host.mail_program().map_err(|message| err("unsupported", message))?;
        self.refresh_final(id)?;
        self.read(|ctx| {
            let invoice = load_named(ctx, id)?;
            if invoice.sent_at.is_some() && !args.again {
                return fail("already_sent", "Diese Rechnung wurde schon verschickt.");
            }
            if load_client(ctx, &invoice.client_id)?.invoice_password.is_empty() {
                return invalid("Bei dieser Person fehlt das Passwort für Rechnungen.");
            }
            Ok(())
        })?;
        if !self.read(|ctx| load_invoice(ctx, id))?.locked() {
            let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
            self.finalize_locked(id)?;
        }
        let (pdf, pdf_id) = self.stored_pdf(id)?;
        let (draft, client_id, generation) = {
            let mut state = self.state();
            state.last_touch = std::time::Instant::now();
            let generation = state.generation;
            let ctx = state.ready()?.ctx(&self.data_dir);
            let invoice = load_invoice(&ctx, id)?;
            same_version(&invoice, &pdf_id)?;
            let client = load_client(&ctx, &invoice.client_id)?;
            let practice = load_practice(&ctx)?;
            let (subject, body, filename) = mail_texts(&ctx, &invoice, &client, &practice)?;
            let encrypted = encrypt_pdf(&pdf, &client.invoice_password)
                .map_err(|_| err("invalid", "Das Passwort für Rechnungen enthält Zeichen, mit denen sich ein PDF nicht schützen lässt."))?;
            let draft = crate::MailDraft { from: practice.sender_email.clone(), to: client.email.clone(), subject, body, attachment_name: filename, attachment: encrypted };
            (draft, invoice.client_id.clone(), generation)
        };
        let opened = self.host.open_mail(&draft);
        let entry = MailLog {
            client_id: Some(client_id),
            invoice_id: Some(id.to_string()),
            recipient: draft.to.clone(),
            kind: "rechnung".into(),
            subject: draft.subject.clone(),
            ok: opened.is_ok(),
            error: opened.as_ref().err().map(|e| format!("Mailprogramm: {e}")).unwrap_or_default(),
            via: "program".into(),
            ..MailLog::default()
        };
        self.write_at(generation, |ctx| {
            settings::add_mail_log(ctx, entry)?;
            if opened.is_ok() {
                ctx.store.write(INVOICE, id, sent_fields(&draft.to, &pdf_id))?;
            }
            Ok(())
        })?;
        match opened {
            Ok(()) => self.invoice_get(id),
            Err(e) => fail("mail_program", format!("Die Rechnung ist abgeschlossen, aber das Mailprogramm ließ sich nicht öffnen ({e}).")),
        }
    }

    /// Writes the PDF where the user chose (the shell's save dialog); an explicit user action, the only way
    /// a PDF reaches the disk in clear. Never into the app's own data directory, never through a symlink,
    /// and readable by the user alone.
    pub(crate) fn invoice_export(&self, id: &str, path: &str, encrypted: bool) -> Result<Value> {
        let invoice = self.read(|ctx| load_named(ctx, id))?;
        if !invoice.locked() {
            return invalid("Nur abgeschlossene Rechnungen lassen sich speichern.");
        }
        let target = export_target(&self.data_dir, path)?;
        let (mut pdf, _) = self.pdf_bytes(id)?;
        if encrypted {
            let password = self.read(|ctx| Ok(load_client(ctx, &invoice.client_id)?.invoice_password))?;
            if password.is_empty() {
                return invalid("Bei dieser Person fehlt das Passwort für Rechnungen.");
            }
            pdf = encrypt_pdf(&pdf, &password).map_err(|e| internal(format!("PDF-Verschlüsselung ({e})")))?;
        }
        write_export(&target, &pdf).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({}))
    }

    /// Saves an attached file where the user chose (the shell's save dialog), same rules as `invoice_export`.
    pub(crate) fn file_export(&self, id: &str, path: &str) -> Result<Value> {
        let target = export_target(&self.data_dir, path)?;
        let (bytes, _) = self.blob_bytes(id)?;
        write_export(&target, &bytes).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({}))
    }

    pub(crate) fn smtp_test(&self, to: &str) -> Result<Value> {
        let to = to.trim().to_string();
        let (config, mail, generation) = {
            let state = self.state();
            let generation = state.generation;
            let practice = load_practice(&state.ready()?.ctx(&self.data_dir))?;
            let config = smtp_config(&practice)?;
            if !crate::domain::looks_like_email(&to) {
                return invalid("Bitte eine gültige E-Mail-Adresse eingeben.");
            }
            let mail = Mail {
                from_name: practice.sender_name.clone(),
                from_email: practice.sender_email.clone(),
                to: to.clone(),
                bcc: None,
                subject: "easyPrax: Testmail".into(),
                body: practice.signed("Diese Testmail bestätigt, dass der E-Mail-Versand aus easyPrax funktioniert."),
                attachment: None,
            };
            (config, mail, generation)
        };
        let sent = self.options.mailer.send(&config, &mail);
        let entry = MailLog {
            recipient: to,
            kind: "test".into(),
            subject: mail.subject.clone(),
            ok: sent.is_ok(),
            error: sent.as_ref().err().map(log_text).unwrap_or_default(),
            ..MailLog::default()
        };
        self.write_at(generation, |ctx| settings::add_mail_log(ctx, entry))?;
        match sent {
            Ok(()) => Ok(json!({})),
            Err(e) => Err(mail_failure("Die Testmail wurde nicht verschickt:", &e)),
        }
    }
}

/// Checks where an export may go: an existing directory outside the data directory, and not onto a symlink.
pub(crate) fn export_target(data_dir: &std::path::Path, path: &str) -> Result<std::path::PathBuf> {
    let path = std::path::Path::new(path.trim());
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return invalid("Der Speicherort fehlt.");
    };
    if !path.is_absolute() {
        return invalid("Der Speicherort muss ein vollständiger Pfad sein.");
    }
    let parent = parent.canonicalize().or_else(|_| invalid("Den Ordner für die Datei gibt es nicht."))?;
    let data = data_dir.canonicalize().unwrap_or_else(|_| data_dir.to_path_buf());
    if parent.starts_with(&data) {
        return invalid("In den Datenordner von easyPrax lässt sich nichts speichern. Bitte einen anderen Ordner wählen.");
    }
    let target = parent.join(name);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return invalid("Der gewählte Name ist eine Verknüpfung auf eine andere Datei. Bitte einen anderen Namen wählen.");
        }
        if !meta.is_file() {
            return invalid("Unter diesem Namen liegt ein Ordner. Bitte einen anderen Namen wählen.");
        }
    }
    Ok(target)
}

/// Replaces `target` with a new file (created exclusively, so nothing is followed) that only the user can read.
pub(crate) fn write_export(target: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    match std::fs::remove_file(target) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(target)?;
    file.write_all(bytes)?;
    file.sync_all()
}
