//! The practice (a singleton record whose id is the practice id) and what a new practice starts with.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{check_variables, load, looks_like_email, out, patched, settings, store_diff, Ctx, PRACTICE};
use crate::blobs;
use crate::error::{internal, invalid, Result};
use crate::texts::{NAMES, PASSWORD_NAMES};
use crate::util::{is_date, Money, Units};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Practice {
    pub(crate) name: String,
    pub(crate) letterhead: String,
    pub(crate) registration_note: String,
    /// "Status" (Einstellungen → Praxis, Stefan 2026-12-17): "registered" (Eingetragen, default) or "training" (In
    /// Ausbildung unter Supervision: printed instead of the note, no SVNR on new invoices by default).
    pub(crate) status: String,
    pub(crate) therapy_method: String,
    pub(crate) vat_note: String,
    pub(crate) account_holder: String,
    pub(crate) iban: String,
    pub(crate) bic: String,
    pub(crate) minutes_per_unit: u32,
    pub(crate) default_fee: Money,
    pub(crate) terminology: String,
    /// Stored blob reference (with key) or null.
    pub(crate) logo: Value,
    pub(crate) signature: Value,
    /// "left", "center" or "right" (Stefan 2026-12-07).
    pub(crate) signature_align: String,
    /// Font of the invoice PDF, one of `easyprax_docs::INVOICE_FONTS`.
    pub(crate) invoice_font: String,
    /// What the session list shows per session: "units" (Einheiten, default) or "minutes".
    pub(crate) session_measure: String,
    /// Rows per page in the lists (Klient:innen, Sitzungen, Rechnungen); 0 = all on one page.
    pub(crate) page_size_clients: u32,
    pub(crate) page_size_sessions: u32,
    pub(crate) page_size_invoices: u32,
    pub(crate) text_transfer: String,
    pub(crate) text_cash: String,
    pub(crate) invoice_text: String,
    pub(crate) invoice_password_pattern: String,
    pub(crate) payment_term_days: u32,
    pub(crate) show_diagnosis: bool,
    /// Print an EPC QR code for the transfer on invoices paid by transfer (Rechnungseinstellungen, Stefan 2026-12-08).
    pub(crate) invoice_qr: bool,
    /// Print "Zahlbar bis" on invoices; off = the due date only drives "überfällig" (Stefan 2026-12-08, default on = as before).
    pub(crate) show_due_date: bool,
    pub(crate) uid: String,
    pub(crate) sender_name: String,
    pub(crate) sender_email: String,
    pub(crate) mail_copy: bool,
    pub(crate) smtp_host: String,
    pub(crate) smtp_port: u32,
    pub(crate) smtp_security: String,
    pub(crate) smtp_user: String,
    pub(crate) smtp_password: String,
    /// "Signatur" (Einstellungen → E-Mail, Stefan 2026-12-08): plain text appended to every mail the app sends or
    /// hands to the mail program, see [`Practice::signed`]. Empty = none.
    pub(crate) mail_signature: String,
    /// Optional module "Supervisionen" (Einstellungen → Supervisionen, Stefan 2026-12-17): switched on = own main tab
    /// and dashboard counter. Switching off hides, never deletes.
    pub(crate) supervision_active: bool,
    /// Needed supervision hours (counter on the dashboard); none = no counter.
    pub(crate) supervision_hours: Option<Units>,
    /// What the hours are counted over: "year" (calendar year) or "training" (all recorded hours).
    pub(crate) supervision_period: String,
    /// Optional module "Ausbildungen".
    pub(crate) training_active: bool,
    /// How many trainings are needed until `trainings_until`; none = no counter.
    pub(crate) trainings_needed: Option<u32>,
    pub(crate) trainings_until: Option<String>,
    /// Only trainings from this date on count; none = all.
    pub(crate) trainings_from: Option<String>,
    /// Per-practice Ed25519 signing key for v2 video links on meet.easyprax.at (base64, E2E synced, never sent to UI).
    pub(crate) meet_key_secret: String,
    /// Public half of `meet_key_secret` (base64, registered on the sync server via `PUT /v1/meet-key`).
    pub(crate) meet_key_pub: String,
}

impl Default for Practice {
    /// The defaults of the Django model.
    fn default() -> Self {
        Self {
            name: String::new(),
            letterhead: String::new(),
            registration_note: String::new(),
            status: "registered".into(),
            therapy_method: String::new(),
            vat_note: "Diese Leistung ist gemäß § 6 Abs. 1 Z 19 UStG steuerbefreit.".into(),
            account_holder: String::new(),
            iban: String::new(),
            bic: String::new(),
            minutes_per_unit: 50,
            default_fee: Money(0),
            terminology: "K".into(),
            logo: Value::Null,
            signature: Value::Null,
            signature_align: "left".into(),
            invoice_font: easyprax_docs::INVOICE_FONTS[0].into(),
            session_measure: "units".into(),
            page_size_clients: 100,
            page_size_sessions: 100,
            page_size_invoices: 100,
            text_transfer: "Bitte überweisen Sie den Betrag nach Erhalt der Rechnung auf folgendes Konto:".into(),
            text_cash: "Betrag dankend erhalten.".into(),
            invoice_text: String::new(),
            invoice_password_pattern: String::new(),
            payment_term_days: 14,
            show_diagnosis: true,
            invoice_qr: false,
            show_due_date: true,
            uid: String::new(),
            sender_name: String::new(),
            sender_email: String::new(),
            mail_copy: false,
            smtp_host: String::new(),
            smtp_port: 587,
            smtp_security: "starttls".into(),
            smtp_user: String::new(),
            smtp_password: String::new(),
            mail_signature: String::new(),
            supervision_active: false,
            supervision_hours: None,
            supervision_period: "year".into(),
            training_active: false,
            trainings_needed: None,
            trainings_until: None,
            trainings_from: None,
            meet_key_secret: String::new(),
            meet_key_pub: String::new(),
        }
    }
}

/// Printed on documents in place of the "Eintragungsvermerk" while in training.
const TRAINING_NOTE: &str = "In Ausbildung unter Supervision";

impl Practice {
    pub(crate) fn in_training(&self) -> bool {
        self.status == "training"
    }

    /// The small text at the top right of invoices and letters.
    pub(crate) fn printed_note(&self) -> String {
        if self.in_training() { TRAINING_NOTE.into() } else { self.registration_note.clone() }
    }

    /// The mail body with the signature below it, after the usual "-- " separator line (mail programs recognise
    /// it and leave the signature out of quotes). Applied once, where a mail's text is made: a text the user edited
    /// in the send dialog already contains it.
    pub(crate) fn signed(&self, body: &str) -> String {
        let signature = self.mail_signature.trim_end();
        let signature = signature.trim_start_matches(['\r', '\n']);
        if signature.trim().is_empty() {
            return body.to_string();
        }
        let body = body.trim_end();
        if body.is_empty() {
            format!("-- \n{signature}")
        } else {
            format!("{body}\n\n-- \n{signature}")
        }
    }
}

pub(crate) fn load_practice(ctx: &Ctx) -> Result<Practice> {
    let fields = ctx.store.get(PRACTICE, &ctx.practice_key())?.ok_or_else(|| internal("Die Praxisdaten fehlen"))?;
    load(fields)
}

fn view(ctx: &Ctx, practice: &Practice) -> Result<Value> {
    let mut map = out(&ctx.practice_key(), practice)?;
    map.insert("logo".into(), blobs::public_ref(&practice.logo));
    map.insert("signature".into(), blobs::public_ref(&practice.signature));
    map.insert("smtp_password".into(), json!(""));
    map.insert("fonts".into(), json!(easyprax_docs::INVOICE_FONTS));
    map.insert("smtp_password_set".into(), json!(!practice.smtp_password.is_empty()));
    map.remove("meet_key_secret");
    map.remove("meet_key_pub");
    Ok(Value::Object(map))
}

pub(crate) fn get(ctx: &Ctx) -> Result<Value> {
    view(ctx, &load_practice(ctx)?)
}

/// The UI sends `{id, size, mime, name}` (from `blob_put`) or null; the record keeps the key as well.
fn image_ref(ctx: &Ctx, current: &Value, wanted: &Value) -> Result<Value> {
    if wanted.is_null() {
        return Ok(Value::Null);
    }
    let Some(id) = wanted.get("id").and_then(Value::as_str) else {
        return invalid("Ungültige Datei-Angabe.");
    };
    if current.get("id").and_then(Value::as_str) == Some(id) {
        return Ok(current.clone());
    }
    let stored = blobs::stored_ref(ctx.conn(), id)?;
    let mime = stored.get("mime").and_then(Value::as_str).unwrap_or("");
    if !matches!(mime, "image/png" | "image/jpeg") {
        return invalid("Bitte ein PNG- oder JPEG-Bild wählen.");
    }
    Ok(stored)
}

pub(crate) fn save(ctx: &Ctx, patch: &Map<String, Value>) -> Result<Value> {
    let stored = ctx.store.get(PRACTICE, &ctx.practice_key())?.ok_or_else(|| internal("Die Praxisdaten fehlen"))?;
    let old: Practice = load(stored.clone())?;
    let mut p: Practice = patched(&old, patch, &["logo", "signature", "smtp_password", "meet_key_secret", "meet_key_pub"])?;

    p.name = p.name.trim().to_string();
    if p.name.is_empty() {
        return invalid("Der Name der Praxis fehlt.");
    }
    if p.minutes_per_unit == 0 || p.minutes_per_unit > 600 {
        return invalid("Minuten pro Einheit: bitte eine Zahl über 0 eingeben.");
    }
    if p.payment_term_days > 365 {
        return invalid("Zahlungsziel: 0 bis 365 Tage.");
    }
    if !matches!(p.terminology.as_str(), "K" | "P") {
        return invalid("Bezeichnung: Klient:in oder Patient:in.");
    }
    if !matches!(p.status.as_str(), "registered" | "training") {
        return invalid("Status: Eingetragen oder In Ausbildung unter Supervision.");
    }
    if !matches!(p.signature_align.as_str(), "left" | "center" | "right") {
        return invalid("Ausrichtung: links, mittig oder rechts.");
    }
    if !easyprax_docs::INVOICE_FONTS.contains(&p.invoice_font.as_str()) {
        return invalid("Schrift: bitte eine Schrift aus der Liste wählen.");
    }
    if !matches!(p.session_measure.as_str(), "units" | "minutes") {
        return invalid("Dauer anzeigen in: Einheiten oder Minuten.");
    }
    if [p.page_size_clients, p.page_size_sessions, p.page_size_invoices].iter().any(|n| *n > 10_000) {
        return invalid("Zeilen pro Seite: 0 (alle) bis 10000.");
    }
    if !matches!(p.smtp_security.as_str(), "starttls" | "tls") {
        return invalid("Verschlüsselung: STARTTLS oder TLS.");
    }
    if p.smtp_port == 0 || p.smtp_port > 65535 {
        return invalid("Port: 1 bis 65535.");
    }
    p.sender_email = p.sender_email.trim().to_string();
    if !p.sender_email.is_empty() && !looks_like_email(&p.sender_email) {
        return invalid("Absender-Adresse: bitte eine gültige E-Mail-Adresse eingeben.");
    }
    p.smtp_host = p.smtp_host.trim().to_string();
    p.mail_signature = p.mail_signature.replace("\r\n", "\n").trim_end().to_string();
    if p.mail_signature.chars().count() > 2000 {
        return invalid("Signatur: höchstens 2000 Zeichen.");
    }
    if !matches!(p.supervision_period.as_str(), "year" | "training") {
        return invalid("Zeitraum: pro Jahr oder während der Ausbildung unter Supervision.");
    }
    if p.supervision_hours.is_some_and(|h| !h.within(1, 1_000_000)) {
        return invalid("Benötigte Supervisionsstunden: bitte eine Zahl über 0 eingeben (oder leer lassen).");
    }
    if p.trainings_needed.is_some_and(|n| n == 0 || n > 10_000) {
        return invalid("Benötigte Ausbildungen: bitte eine ganze Zahl über 0 eingeben (oder leer lassen).");
    }
    p.trainings_until = p.trainings_until.take().filter(|d| !d.is_empty());
    p.trainings_from = p.trainings_from.take().filter(|d| !d.is_empty());
    if p.trainings_until.as_deref().is_some_and(|d| !is_date(d)) || p.trainings_from.as_deref().is_some_and(|d| !is_date(d)) {
        return invalid("Datum: bitte ein gültiges Datum eingeben (oder leer lassen).");
    }
    if p.trainings_needed.is_some() && p.trainings_until.is_none() {
        return invalid("Ausbildungen: bitte auch das Datum eingeben, bis wann sie nötig sind.");
    }
    if let (Some(from), Some(until)) = (&p.trainings_from, &p.trainings_until) {
        if from > until {
            return invalid("Zählen ab: das Datum liegt nach dem Fälligkeitsdatum.");
        }
    }
    p.invoice_password_pattern = p.invoice_password_pattern.trim().to_string();
    check_variables(&[&p.vat_note, &p.text_transfer, &p.text_cash, &p.invoice_text], &NAMES, false)?;
    check_variables(&[&p.invoice_password_pattern], &PASSWORD_NAMES, false)?;

    if let Some(wanted) = patch.get("logo") {
        p.logo = image_ref(ctx, &old.logo, wanted)?;
    }
    if let Some(wanted) = patch.get("signature") {
        p.signature = image_ref(ctx, &old.signature, wanted)?;
    }
    // Write-only for the UI: an empty value keeps the stored password.
    if let Some(password) = patch.get("smtp_password").and_then(Value::as_str).filter(|p| !p.is_empty()) {
        p.smtp_password = password.to_string();
    }

    store_diff(ctx, PRACTICE, &ctx.practice_key(), Some(&stored), &p)?;
    if p.in_training() && !old.in_training() {
        settings::ensure_training_kind(ctx)?;
    }
    view(ctx, &p)
}

/// The first records of a new practice: the practice itself and the defaults the Django app creates with it.
pub(crate) fn seed(ctx: &Ctx, name: &str) -> Result<()> {
    let practice = Practice { name: name.to_string(), letterhead: name.to_string(), sender_name: name.to_string(), ..Practice::default() };
    store_diff(ctx, PRACTICE, &ctx.practice_key(), None, &practice)?;
    settings::seed(ctx)
}
