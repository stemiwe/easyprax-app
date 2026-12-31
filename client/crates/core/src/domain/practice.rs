//! The practice (a singleton record whose id is the practice id) and what a new practice starts with.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{check_variables, load, looks_like_email, out, patched, settings, store_diff, Ctx, PRACTICE};
use crate::blobs;
use crate::error::{internal, invalid, Result};
use crate::texts::{NAMES, PASSWORD_NAMES};
use crate::util::{is_date, Money, Units};

fn default_backup_warn_days() -> u32 {
    7
}

fn default_reminder_attachment() -> String {
    "reminder_pdf".into()
}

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
    /// Show "Zahlbar bis: TT.MM.JJJJ" on transfer invoices (synced with `due_date_mode == "date"` for older devices).
    pub(crate) show_due_date: bool,
    /// Payment-term display mode on transfer invoices: `"date"` (default when `show_due_date`), `"text"`, or `"none"`.
    pub(crate) due_date_mode: String,
    /// Custom payment-term text shown on transfer invoices when `due_date_mode == "text"` (variables + rich text allowed).
    pub(crate) due_date_text: String,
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
    /// What the hours are counted over: "year" (calendar year), "years" (X years), "custom" (date range), or "training" (all recorded hours).
    pub(crate) supervision_period: String,
    /// Number of years when `supervision_period == "years"` (1..=20, default 5).
    pub(crate) supervision_years: Option<u32>,
    /// Start date (YYYY-MM-DD) for `supervision_period == "custom"` (and optional start for `"years"`).
    pub(crate) supervision_from: Option<String>,
    /// End date (YYYY-MM-DD) for `supervision_period == "custom"`.
    pub(crate) supervision_until: Option<String>,
    /// Optional module "Ausbildungen".
    pub(crate) training_active: bool,
    /// How many ECTS are needed until `trainings_until`; none = no counter (accepts integer or decimal ECTS).
    pub(crate) trainings_needed: Option<Units>,
    pub(crate) trainings_until: Option<String>,
    /// Only trainings from this date on count; none = all.
    pub(crate) trainings_from: Option<String>,
    /// Optional module "Finanzen" (default off).
    pub(crate) finance_active: bool,
    /// Optional module "Kalender" (default off).
    pub(crate) calendar_active: bool,
    /// Per-practice Ed25519 signing key for v2 video links on meet.easyprax.at (base64, E2E synced, never sent to UI).
    pub(crate) meet_key_secret: String,
    /// Public half of `meet_key_secret` (base64, registered on the sync server via `PUT /v1/meet-key`).
    pub(crate) meet_key_pub: String,
    /// Practice address (free text).
    pub(crate) address: String,
    /// Per-diem (Taggeld) full daily rate in cents (default €30.00; 0 disables).
    pub(crate) per_diem_rate: Money,
    /// Minimum trip duration in tenths of an hour before per-diem starts (default 30 = 3.0 h).
    pub(crate) per_diem_min_hours: u32,
    /// Number of parts per 24 hours for Austrian per-diem calculation (default 12, range 1..=24).
    pub(crate) per_diem_parts: u32,
    /// Default payment term in days for payment reminders (Zahlungserinnerungen, default 14, range 1..=90).
    pub(crate) reminder_term_days: u32,
    /// Default reminder fee (Mahnspesen, default €0.00).
    pub(crate) reminder_fee: Money,
    /// What PDF to attach when sending a level-1 payment reminder (Zahlungserinnerung):
    /// `"reminder_pdf"` (default: the reminder PDF) or `"invoice_pdf"` (re-attach the original invoice PDF).
    #[serde(default = "default_reminder_attachment")]
    pub(crate) reminder_attachment: String,
    /// Editable default PDF letter texts for level 1 (Zahlungserinnerung), level 2 (1. Mahnung), level 3 (2. Mahnung).
    /// Empty = built-in defaults (`reminder::default_body`).
    #[serde(default)]
    pub(crate) reminder_text_1: String,
    #[serde(default)]
    pub(crate) reminder_text_2: String,
    #[serde(default)]
    pub(crate) reminder_text_3: String,
    /// Optional PNG/JPEG full-page letterhead background (Briefpapier); stored blob ref or null.
    pub(crate) letterhead_file: Value,
    /// Hide the built-in text letterhead/logo when printing on letterhead paper / background.
    pub(crate) letterhead_hide_head: bool,
    /// Top margin in mm for documents (default 20, range 5..=100).
    pub(crate) letterhead_top_mm: u32,
    /// Bottom margin in mm for documents (default 18, range 5..=100).
    pub(crate) letterhead_bottom_mm: u32,
    /// Report / insurer application thresholds (used in Stage 2B).
    pub(crate) approval_warn_sessions: u32,
    pub(crate) approval_warn_days: u32,
    pub(crate) application_first_sessions: u32,
    pub(crate) free_sessions: u32,
    pub(crate) application_open_days: u32,
    /// Days between local encrypted backup reminders on the dashboard (default 7, 0 = disabled, max 365).
    #[serde(default = "default_backup_warn_days")]
    pub(crate) backup_warn_days: u32,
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
            due_date_mode: "date".into(),
            due_date_text: String::new(),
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
            supervision_years: None,
            supervision_from: None,
            supervision_until: None,
            training_active: false,
            trainings_needed: None,
            trainings_until: None,
            trainings_from: None,
            finance_active: false,
            calendar_active: false,
            meet_key_secret: String::new(),
            meet_key_pub: String::new(),
            address: String::new(),
            per_diem_rate: Money(3000),
            per_diem_min_hours: 30,
            per_diem_parts: 12,
            reminder_term_days: 14,
            reminder_fee: Money(0),
            reminder_attachment: default_reminder_attachment(),
            reminder_text_1: String::new(),
            reminder_text_2: String::new(),
            reminder_text_3: String::new(),
            letterhead_file: Value::Null,
            letterhead_hide_head: false,
            letterhead_top_mm: 20,
            letterhead_bottom_mm: 18,
            approval_warn_sessions: 2,
            approval_warn_days: 30,
            application_first_sessions: 7,
            free_sessions: 10,
            application_open_days: 28,
            backup_warn_days: default_backup_warn_days(),
        }
    }
}

/// Printed on documents in place of the "Eintragungsvermerk" while in training.
const TRAINING_NOTE: &str = "In Ausbildung unter Supervision";

impl Practice {
    pub(crate) fn in_training(&self) -> bool {
        self.status == "training"
    }

    /// Resolved payment-term display mode on transfer invoices (`"date"`, `"text"`, or `"none"`).
    pub(crate) fn effective_due_date_mode(&self) -> &str {
        match self.due_date_mode.as_str() {
            "date" | "text" | "none" => &self.due_date_mode,
            _ => if self.show_due_date { "date" } else { "none" },
        }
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
    map.insert("letterhead_file".into(), blobs::public_ref(&practice.letterhead_file));
    map.insert("smtp_password".into(), json!(""));
    map.insert("fonts".into(), json!(easyprax_docs::INVOICE_FONTS));
    map.insert("smtp_password_set".into(), json!(!practice.smtp_password.is_empty()));
    map.insert("due_date_mode".into(), json!(practice.effective_due_date_mode()));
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
    let mut p: Practice = patched(&old, patch, &["logo", "signature", "letterhead_file", "smtp_password", "meet_key_secret", "meet_key_pub"])?;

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
    if !matches!(p.supervision_period.as_str(), "year" | "years" | "custom" | "training") {
        return invalid("Zeitraum: pro Jahr, X Jahre, eigener Zeitraum oder während der Ausbildung unter Supervision.");
    }
    if p.supervision_hours.is_some_and(|h| !h.within(1, 1_000_000)) {
        return invalid("Benötigte Supervisionsstunden: bitte eine Zahl über 0 eingeben (oder leer lassen).");
    }
    if p.supervision_years.is_some_and(|y| !(1..=20).contains(&y)) {
        return invalid("Supervisionen (Jahre): bitte eine ganze Zahl zwischen 1 und 20 eingeben.");
    }
    if p.supervision_period == "years" && p.supervision_years.is_none() {
        p.supervision_years = Some(5);
    }
    p.supervision_from = p.supervision_from.take().filter(|d| !d.is_empty());
    p.supervision_until = p.supervision_until.take().filter(|d| !d.is_empty());
    if p.supervision_from.as_deref().is_some_and(|d| !is_date(d)) || p.supervision_until.as_deref().is_some_and(|d| !is_date(d)) {
        return invalid("Datum (Supervisionen): bitte ein gültiges Datum eingeben (oder leer lassen).");
    }
    if let (Some(from), Some(until)) = (&p.supervision_from, &p.supervision_until) {
        if from > until {
            return invalid("Supervisionen (Zeitraum): das Startdatum liegt nach dem Enddatum.");
        }
    }
    if p.trainings_needed.is_some_and(|n| !n.within(1, 1_000_000)) {
        return invalid("Benötigte ECTS: bitte eine Zahl über 0 eingeben (oder leer lassen).");
    }
    // Keep show_due_date and due_date_mode in sync for backward compatibility.
    if patch.contains_key("due_date_mode") {
        p.due_date_mode = p.due_date_mode.trim().to_string();
        if !matches!(p.due_date_mode.as_str(), "date" | "text" | "none") {
            return invalid("Zahlungsziel-Anzeige: Datum, eigener Text oder nichts.");
        }
        p.show_due_date = p.due_date_mode == "date";
    } else if patch.contains_key("show_due_date") {
        p.due_date_mode = if p.show_due_date { "date" } else { "none" }.into();
    } else if p.due_date_mode.is_empty() {
        p.due_date_mode = if p.show_due_date { "date" } else { "none" }.into();
    }
    p.due_date_text = p.due_date_text.trim().to_string();
    if p.due_date_text.chars().count() > 300 {
        return invalid("Eigener Text zum Zahlungsziel: höchstens 300 Zeichen.");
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
    p.address = p.address.replace("\r\n", "\n").trim().to_string();
    if p.address.chars().count() > 500 {
        return invalid("Adresse: höchstens 500 Zeichen.");
    }
    if p.per_diem_min_hours > 240 {
        return invalid("Taggeld-Mindestdauer: 0 bis 24 Stunden.");
    }
    if !(1..=24).contains(&p.per_diem_parts) {
        return invalid("Taggeld-Teile: 1 bis 24.");
    }
    if !(1..=90).contains(&p.reminder_term_days) {
        return invalid("Zahlungsfrist: 1 bis 90 Tage.");
    }
    if !matches!(p.reminder_attachment.as_str(), "reminder_pdf" | "invoice_pdf") {
        return invalid("Anhang bei Zahlungserinnerungen: Zahlungserinnerungs-PDF oder Originalrechnung.");
    }
    for text in [&mut p.reminder_text_1, &mut p.reminder_text_2, &mut p.reminder_text_3] {
        *text = text.replace("\r\n", "\n").trim().to_string();
        if text.chars().count() > 10_000 {
            return invalid("Standardtext für Zahlungserinnerungen: höchstens 10000 Zeichen.");
        }
    }
    if !(5..=100).contains(&p.letterhead_top_mm) {
        return invalid("Briefpapier oberer Rand: 5 bis 100 mm.");
    }
    if !(5..=100).contains(&p.letterhead_bottom_mm) {
        return invalid("Briefpapier unterer Rand: 5 bis 100 mm.");
    }
    if p.approval_warn_sessions > 100 || p.application_first_sessions > 100 || p.free_sessions > 100 {
        return invalid("Sitzungsgrenzen: 0 bis 100.");
    }
    if p.approval_warn_days > 365 || p.application_open_days > 365 {
        return invalid("Tagesgrenzen: 0 bis 365 Tage.");
    }
    if p.backup_warn_days > 365 {
        return invalid("Sicherungserinnerung: 0 (aus) bis 365 Tage.");
    }
    p.invoice_password_pattern = p.invoice_password_pattern.trim().to_string();
    check_variables(&[&p.vat_note, &p.text_transfer, &p.text_cash, &p.invoice_text, &p.due_date_text], &NAMES, false)?;
    check_variables(&[&p.invoice_password_pattern], &PASSWORD_NAMES, false)?;

    if let Some(wanted) = patch.get("logo") {
        p.logo = image_ref(ctx, &old.logo, wanted)?;
    }
    if let Some(wanted) = patch.get("signature") {
        p.signature = image_ref(ctx, &old.signature, wanted)?;
    }
    if let Some(wanted) = patch.get("letterhead_file") {
        p.letterhead_file = image_ref(ctx, &old.letterhead_file, wanted)?;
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
    settings::seed(ctx)?;
    super::finance::seed(ctx)?;
    super::reports::seed(ctx)
}
