//! Session fields, session kinds, mail templates and the mail log.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{
    check_variables, load, new_id, out, patched, store_diff, Ctx, CLIENT, MAIL_LOG, MAIL_TEMPLATE, SESSION, SESSION_DURATION, SESSION_FIELD,
    SESSION_KIND,
};
use crate::error::{fail, invalid, not_found, Result};
use crate::texts::NAMES;
use crate::util::{now_iso, sort_key, Money, Units};

// ---- session fields ------------------------------------------------------------------------------------------

fn default_field_type() -> String {
    "text".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SessionField {
    pub(crate) label: String,
    pub(crate) position: u32,
    /// "öffentlich": goes into the session-notes PDF also when only public fields are asked for (Stefan 2026-12-08).
    /// Older fields: not public.
    pub(crate) public: bool,
    /// "Pflichtfeld": a session with this field empty counts as not fully documented (session list, dashboard);
    /// saving still works without it.
    pub(crate) required: bool,
    /// "Zeilen": height of this field's text editor in the session form (default 12 when unset; 3 to 60).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) rows: Option<u32>,
    /// Input type: `"text"` (default) or `"select"` (Select2-like multi/tag picker).
    #[serde(default = "default_field_type")]
    pub(crate) field_type: String,
    /// Predefined choices for `field_type == "select"`.
    #[serde(default)]
    pub(crate) options: Vec<String>,
}

impl Default for SessionField {
    fn default() -> Self {
        Self {
            label: String::new(),
            position: 0,
            public: false,
            required: false,
            rows: None,
            field_type: default_field_type(),
            options: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SessionKind {
    /// The "Dienstleistung" printed on the invoice (several lines allowed).
    pub(crate) name: String,
    /// "Bezeichnung": short name for lists and selects (one line, max 60 chars); empty in older records, then the
    /// UI shows the first line of `name` (Stefan 2026-12-08).
    pub(crate) label: String,
    pub(crate) counts: bool,
    /// "zählt als Sitzung": sessions of this kind add to the client's `sitting_count` and `unit_total`.
    /// Records without the field count (default true).
    pub(crate) counts_session: bool,
    pub(crate) position: u32,
    /// One letter, unique in the practice (for import and short lists; Stefan 2026-12-07).
    pub(crate) key: String,
    /// Printed on the invoice as its own paragraph under the method (free text with variables, `<b>` etc.).
    pub(crate) invoice_text: String,
    /// "Diagnose auf Rechnung": invoices from a session of this kind print the ICD-10 diagnosis as its own
    /// paragraph (Stefan 2026-12-07).
    pub(crate) invoice_diagnosis: bool,
    /// "Abrechnung als": the invoice kind of invoices from a session of this kind (T Psychotherapie, E Erstgespräch,
    /// A Ausfallhonorar; Stefan 2026-12-08: the invoice has no own "Art" any more). Empty in older records: read
    /// through [`SessionKind::invoice_kind`], which guesses it from the name as before.
    pub(crate) invoice_kind: String,
    /// VAT rate in tenths of a percent (`0..=990`, default `0` = VAT-exempt).
    pub(crate) vat_rate: u32,
    /// Optional default fee for invoices of this session kind (`None` = use client/duration/practice fee).
    #[serde(default)]
    pub(crate) fee: Option<Money>,
}

impl SessionKind {
    /// The invoice kind of this session kind: the one set, else the old guess from the name.
    pub(crate) fn invoice_kind(&self) -> String {
        match self.invoice_kind.as_str() {
            k @ ("T" | "E" | "A") => k.to_string(),
            _ => super::invoice::kind_of_session_kind(&self.name).to_string(),
        }
    }
}

impl Default for SessionKind {
    fn default() -> Self {
        Self {
            name: String::new(),
            label: String::new(),
            counts: true,
            counts_session: true,
            position: 0,
            key: String::new(),
            invoice_text: String::new(),
            invoice_diagnosis: false,
            invoice_kind: String::new(),
            vat_rate: 0,
            fee: None,
        }
    }
}

/// A session length to choose from (Einstellungen → Sitzungsdauer): units, minutes and the fee for it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SessionDuration {
    /// 0,01 to 99,99, unique in the practice.
    pub(crate) units: Units,
    pub(crate) minutes: u32,
    /// Fee for this length; null = the client's / practice's fee per unit × units.
    pub(crate) fee: Option<Money>,
    pub(crate) position: u32,
}

/// (id, record) sorted by position, then id.
pub(crate) fn fields(ctx: &Ctx) -> Result<Vec<(String, SessionField)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(SESSION_FIELD)? {
        let mut field = load::<SessionField>(f)?;
        if field.field_type.trim().is_empty() {
            field.field_type = default_field_type();
        }
        all.push((id, field));
    }
    all.sort_by(|a, b| (a.1.position, &a.0).cmp(&(b.1.position, &b.0)));
    Ok(all)
}

/// The default "Kürzel": the first letter of the name, else the next one no other kind has.
fn free_key(name: &str, used: &[String]) -> String {
    name.chars()
        .filter(|c| c.is_alphabetic())
        .map(|c| c.to_uppercase().to_string())
        .chain(('A'..='Z').chain('0'..='9').map(String::from))
        .find(|k| k.chars().count() == 1 && !used.contains(k))
        .unwrap_or_default()
}

/// The default "Bezeichnung": the "Dienstleistung auf Rechnung" on one line.
fn default_label(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect::<String>().trim_end().to_string()
}

pub(crate) fn kinds(ctx: &Ctx) -> Result<Vec<(String, SessionKind)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(SESSION_KIND)? {
        all.push((id, load::<SessionKind>(f)?));
    }
    all.sort_by(|a, b| (a.1.position, &a.0).cmp(&(b.1.position, &b.0)));
    // Older kinds have no "Kürzel" / "Bezeichnung": filled on reading (Stefan 2026-12-17), stored with the next save.
    let mut used: Vec<String> = all.iter().map(|(_, k)| k.key.to_uppercase()).filter(|k| !k.is_empty()).collect();
    for (_, kind) in &mut all {
        if kind.key.is_empty() {
            kind.key = free_key(&kind.name, &used);
            used.push(kind.key.clone());
        }
        if kind.label.is_empty() {
            kind.label = default_label(&kind.name);
        }
    }
    Ok(all)
}

pub(crate) fn durations(ctx: &Ctx) -> Result<Vec<(String, SessionDuration)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(SESSION_DURATION)? {
        all.push((id, load::<SessionDuration>(f)?));
    }
    all.sort_by(|a, b| (a.1.position, a.1.units, &a.0).cmp(&(b.1.position, b.1.units, &b.0)));
    Ok(all)
}

/// The duration with this many units, if the practice has one.
pub(crate) fn duration_of(ctx: &Ctx, units: Units) -> Result<Option<SessionDuration>> {
    Ok(durations(ctx)?.into_iter().map(|(_, d)| d).find(|d| d.units == units))
}

pub(crate) fn list_durations(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    durations(ctx)?.iter().map(|(id, d)| out(id, d)).collect()
}

pub(crate) fn save_duration(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(SESSION_DURATION, id)?.ok_or_else(|| not_found("Diese Sitzungsdauer gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = durations(ctx)?;
    let base = match &stored {
        Some(f) => load(f.clone())?,
        None => SessionDuration { position: all.len() as u32 + 1, ..SessionDuration::default() },
    };
    let next: SessionDuration = patched(&base, patch, &[])?;
    if !next.units.within(1, 9999) {
        return invalid("Einheiten: bitte eine Zahl von 0,01 bis 99,99 eingeben (höchstens zwei Nachkommastellen).");
    }
    if !(1..=1440).contains(&next.minutes) {
        return invalid("Minuten: bitte eine ganze Zahl über 0 eingeben.");
    }
    if next.fee.is_some_and(|f| f.0 < 0) {
        return invalid("Honorar: bitte einen Betrag ab 0 eingeben (oder leer lassen).");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    if all.iter().any(|(i, d)| *i != id && d.units == next.units) {
        return invalid(format!("Eine Sitzungsdauer mit {} Einheit(en) gibt es schon.", next.units.german()));
    }
    store_diff(ctx, SESSION_DURATION, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_duration(ctx: &Ctx, id: &str) -> Result<()> {
    if ctx.store.get(SESSION_DURATION, id)?.is_none() {
        return Err(not_found("Diese Sitzungsdauer gibt es nicht (mehr)."));
    }
    // Sessions keep their units and minutes; only the choice in the form goes.
    ctx.store.delete(SESSION_DURATION, id)
}

pub(crate) fn list_fields(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    fields(ctx)?.iter().map(|(id, f)| out(id, f)).collect()
}

pub(crate) fn list_kinds(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    kinds(ctx)?.iter().map(|(id, k)| out_kind(id, k)).collect()
}

/// Older kinds without "Abrechnung als" show the kind their invoices get anyway.
fn out_kind(id: &str, kind: &SessionKind) -> Result<Map<String, Value>> {
    let mut map = out(id, kind)?;
    map.insert("invoice_kind".into(), json!(kind.invoice_kind()));
    Ok(map)
}

pub(crate) fn save_field(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(SESSION_FIELD, id)?.ok_or_else(|| not_found("Dieses Feld gibt es nicht (mehr)."))?),
        None => None,
    };
    let base = match &stored {
        Some(f) => load(f.clone())?,
        None => SessionField { label: String::new(), position: fields(ctx)?.len() as u32 + 1, ..SessionField::default() },
    };
    let mut patch = patch.clone();
    if patch.get("options").is_some_and(Value::is_null) {
        patch.insert("options".into(), json!([]));
    }
    if patch.get("field_type").is_some_and(Value::is_null) {
        patch.insert("field_type".into(), json!("text"));
    }
    let mut next: SessionField = patched(&base, &patch, &[])?;
    // `rows` is skipped when unset, so `patched` (which only takes keys the record already has) never sees it.
    if let Some(v) = patch.get("rows") {
        next.rows = match v {
            Value::Null => Some(12), // back to the default (an unset value would not be stored as a change)
            v => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                Some(n) => Some(n),
                None => return invalid("Die Zeilenzahl muss zwischen 3 und 60 liegen."),
            },
        };
    }
    next.label = next.label.trim().to_string();
    if next.label.is_empty() {
        return invalid("Die Überschrift fehlt.");
    }
    if next.rows.is_some_and(|r| !(3..=60).contains(&r)) {
        return invalid("Die Zeilenzahl muss zwischen 3 und 60 liegen.");
    }
    next.field_type = next.field_type.trim().to_string();
    if next.field_type.is_empty() {
        next.field_type = default_field_type();
    }
    if !matches!(next.field_type.as_str(), "text" | "select") {
        return invalid("Feldtyp: bitte Text oder Auswahl wählen.");
    }
    let mut cleaned_options = Vec::new();
    for opt in next.options {
        let opt = opt.trim().to_string();
        if opt.is_empty() {
            continue;
        }
        if opt.chars().count() > 100 {
            return invalid("Auswahloptionen: höchstens 100 Zeichen pro Eintrag.");
        }
        if !cleaned_options.contains(&opt) {
            cleaned_options.push(opt);
        }
    }
    if cleaned_options.len() > 200 {
        return invalid("Auswahloptionen: höchstens 200 Einträge.");
    }
    next.options = if next.field_type == "text" { Vec::new() } else { cleaned_options };
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, SESSION_FIELD, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn save_kind(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(SESSION_KIND, id)?.ok_or_else(|| not_found("Diese Dienstleistung gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = kinds(ctx)?;
    let base = match id.and_then(|id| all.iter().find(|(i, _)| i == id)) {
        Some((_, k)) => k.clone(),
        None => SessionKind { position: all.len() as u32 + 1, ..SessionKind::default() },
    };
    let mut patch = patch.clone();
    if patch.get("fee").and_then(Value::as_str).is_some_and(|s| s.trim().is_empty()) {
        patch.insert("fee".into(), Value::Null);
    }
    let mut next: SessionKind = patched(&base, &patch, &[])?;
    // The name is the "Dienstleistung" printed on the invoice: several lines allowed (Stefan 2026-12-07).
    next.name = next.name.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string();
    if next.name.is_empty() {
        return invalid("Die Dienstleistung fehlt.");
    }
    if next.name.chars().count() > 300 || next.name.lines().count() > 6 {
        return invalid("Dienstleistung: höchstens 6 Zeilen und 300 Zeichen.");
    }
    next.label = next.label.split_whitespace().collect::<Vec<_>>().join(" ");
    if next.label.is_empty() {
        next.label = default_label(&next.name);
    }
    if next.label.chars().count() > 60 {
        return invalid("Bezeichnung: höchstens 60 Zeichen.");
    }
    next.key = next.key.trim().to_uppercase();
    if next.key.is_empty() {
        let used: Vec<String> = all.iter().filter(|(i, _)| Some(i.as_str()) != id).map(|(_, k)| k.key.to_uppercase()).collect();
        next.key = free_key(&next.name, &used);
    }
    if next.key.chars().count() != 1 || !next.key.chars().all(char::is_alphanumeric) {
        return invalid(format!("Kürzel von „{}“: bitte genau einen Buchstaben eingeben.", next.name.lines().next().unwrap_or("")));
    }
    check_variables(&[&next.invoice_text], &NAMES, false)?;
    if !matches!(next.invoice_kind.as_str(), "" | "T" | "E" | "A") {
        return invalid("Abrechnung als: Psychotherapie, Erstgespräch oder Ausfallhonorar.");
    }
    if next.vat_rate > 990 {
        return invalid("USt-Satz: 0 bis 99 %.");
    }
    if next.fee.is_some_and(|f| f.0 < 0) {
        return invalid("Honorar: bitte einen Betrag ab 0 eingeben (oder leer lassen).");
    }
    next.invoice_kind = next.invoice_kind();
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    if all.iter().any(|(i, k)| *i != id && k.key.to_uppercase() == next.key) {
        return invalid(format!("Das Kürzel „{}“ hat schon eine andere Dienstleistung.", next.key));
    }
    store_diff(ctx, SESSION_KIND, &id, stored.as_ref(), &next)?;
    out_kind(&id, &next)
}

const TRAINING_KIND: &str = "Psychotherapie in Ausbildung unter Supervision";

/// The service of a practice in training (Stefan 2026-12-17), added when the status is switched to it and the
/// practice has none of that name: not a treatment for the insurer.
pub(crate) fn ensure_training_kind(ctx: &Ctx) -> Result<()> {
    if kinds(ctx)?.iter().any(|(_, k)| k.label == TRAINING_KIND || default_label(&k.name) == TRAINING_KIND) {
        return Ok(());
    }
    let patch = json!({ "name": TRAINING_KIND, "label": TRAINING_KIND, "counts": false, "counts_session": true, "invoice_kind": "T" });
    save_kind(ctx, None, patch.as_object().unwrap_or(&Map::new())).map(|_| ())
}

/// Deleting a field keeps the texts already written: every entry carries the heading it was saved under.
pub(crate) fn remove_field(ctx: &Ctx, id: &str) -> Result<()> {
    let all = fields(ctx)?;
    if !all.iter().any(|(i, _)| i == id) {
        return Err(not_found("Dieses Feld gibt es nicht (mehr)."));
    }
    if all.len() <= 1 {
        return invalid("Mindestens ein Sitzungsfeld wird gebraucht.");
    }
    ctx.store.delete(SESSION_FIELD, id)
}

pub(crate) fn remove_kind(ctx: &Ctx, id: &str) -> Result<()> {
    let kind: SessionKind = load(ctx.store.get(SESSION_KIND, id)?.ok_or_else(|| not_found("Diese Dienstleistung gibt es nicht (mehr)."))?)?;
    let used: i64 = ctx.conn().query_row(
        "SELECT count(*) FROM records WHERE type = ?1 AND deleted_hlc IS NULL AND json_extract(fields, '$.kind_id') = ?2",
        [SESSION, id],
        |r| r.get(0),
    )?;
    if used > 0 {
        return fail("in_use", format!("„{}“ wird von Sitzungen verwendet und kann nicht gelöscht werden (umbenennen geht).", kind.name));
    }
    ctx.store.delete(SESSION_KIND, id)
}

// ---- mail templates ------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MailTemplate {
    pub(crate) name: String,
    pub(crate) subject: String,
    pub(crate) body: String,
    pub(crate) body_cash: String,
    pub(crate) informal: bool,
    pub(crate) is_default: bool,
}

impl Default for MailTemplate {
    fn default() -> Self {
        Self {
            name: String::new(),
            subject: "Rechnung {nummer} vom {datum}".into(),
            body: String::new(),
            body_cash: String::new(),
            informal: false,
            is_default: false,
        }
    }
}

/// All templates, the default first, then by name. Exactly one is the default in what this returns, also when
/// two devices made different ones the default at the same time (then: the first by name and id) or none is.
pub(crate) fn templates(ctx: &Ctx) -> Result<Vec<(String, MailTemplate)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(MAIL_TEMPLATE)? {
        all.push((id, load::<MailTemplate>(f)?));
    }
    all.sort_by(|a, b| (sort_key(&a.1.name), &a.0).cmp(&(sort_key(&b.1.name), &b.0)));
    let default = all.iter().position(|(_, t)| t.is_default).unwrap_or(0);
    for (i, (_, t)) in all.iter_mut().enumerate() {
        t.is_default = i == default;
    }
    if default < all.len() {
        let first = all.remove(default);
        all.insert(0, first);
    }
    Ok(all)
}

/// The template a client gets: their own, else the default.
pub(crate) fn template_for<'a>(all: &'a [(String, MailTemplate)], own: Option<&str>) -> Option<&'a MailTemplate> {
    own.and_then(|id| all.iter().find(|(i, _)| i == id)).or_else(|| all.first()).map(|(_, t)| t)
}

pub(crate) fn list_templates(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    templates(ctx)?.iter().map(|(id, t)| out(id, t)).collect()
}

pub(crate) fn save_template(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(MAIL_TEMPLATE, id)?.ok_or_else(|| not_found("Diese Vorlage gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = templates(ctx)?;
    // Start from the effective state (one default), not from the raw flag.
    let base = match id.and_then(|id| all.iter().find(|(i, _)| i == id)) {
        Some((_, t)) => t.clone(),
        None => MailTemplate::default(),
    };
    let mut next: MailTemplate = patched(&base, patch, &[])?;
    next.name = next.name.trim().to_string();
    if next.name.is_empty() {
        return invalid("Der Name der Vorlage fehlt.");
    }
    if next.subject.trim().is_empty() || next.body.trim().is_empty() || next.body_cash.trim().is_empty() {
        return invalid("Betreff und beide E-Mail-Texte werden gebraucht.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    if all.iter().any(|(i, t)| *i != id && t.name.to_lowercase() == next.name.to_lowercase()) {
        return invalid("Jede Vorlage braucht einen eigenen Namen.");
    }
    check_variables(&[&next.subject, &next.body, &next.body_cash], &NAMES, true)?;

    let others: Vec<&(String, MailTemplate)> = all.iter().filter(|(i, _)| *i != id).collect();
    if next.is_default {
        for (other, _) in &others {
            ctx.store.write(MAIL_TEMPLATE, other, [("is_default".to_string(), json!(false))].into())?;
        }
    } else if base.is_default || others.is_empty() {
        // There is always exactly one default: taking the flag away from the default is not possible,
        // another template has to be made the default instead.
        next.is_default = true;
    }
    store_diff(ctx, MAIL_TEMPLATE, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_template(ctx: &Ctx, id: &str) -> Result<()> {
    let all = templates(ctx)?;
    let Some((_, template)) = all.iter().find(|(i, _)| i == id) else {
        return Err(not_found("Diese Vorlage gibt es nicht (mehr)."));
    };
    if all.len() <= 1 {
        return invalid("Mindestens eine Vorlage wird gebraucht.");
    }
    ctx.store.delete(MAIL_TEMPLATE, id)?;
    if template.is_default {
        if let Some((next, _)) = all.iter().find(|(i, _)| i != id) {
            ctx.store.write(MAIL_TEMPLATE, next, [("is_default".to_string(), json!(true))].into())?;
        }
    }
    // Clients that used it fall back to the default.
    let mut stmt = ctx.conn().prepare(
        "SELECT id FROM records WHERE type = ?1 AND deleted_hlc IS NULL AND json_extract(fields, '$.mail_template_id') = ?2",
    )?;
    let clients: Vec<String> = stmt.query_map([CLIENT, id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for client in clients {
        ctx.store.write(CLIENT, &client, [("mail_template_id".to_string(), Value::Null)].into())?;
    }
    Ok(())
}

// ---- mail log ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MailLog {
    pub(crate) at: String,
    pub(crate) client_id: Option<String>,
    pub(crate) invoice_id: Option<String>,
    pub(crate) recipient: String,
    pub(crate) kind: String,
    pub(crate) subject: String,
    pub(crate) ok: bool,
    pub(crate) error: String,
    pub(crate) copy: bool,
    /// How it left: "" = SMTP from the app, "program" = handed to the user's mail program ("Als Mail öffnen";
    /// whether it was really sent from there is unknown).
    pub(crate) via: String,
}

/// Newest first.
pub(crate) fn list_mail_log(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(MAIL_LOG)? {
        all.push((id, load::<MailLog>(f)?));
    }
    all.sort_by(|a, b| (&b.1.at, &b.0).cmp(&(&a.1.at, &a.0)));
    all.iter().map(|(id, m)| out(id, m)).collect()
}

pub(crate) fn add_mail_log(ctx: &Ctx, mut entry: MailLog) -> Result<()> {
    entry.at = now_iso();
    entry.subject = entry.subject.chars().take(300).collect();
    entry.error = entry.error.chars().take(300).collect();
    store_diff(ctx, MAIL_LOG, &new_id(), None, &entry)
}

// ---- defaults of a new practice (DEFAULT_* in the Django app's models.py) -----------------------------------

const DEFAULT_TEMPLATES: [(&str, &str, &str); 2] = [
    (
        "Sie",
        "{anrede},\n\nanbei erhalten Sie die Honorarnote für die Therapieeinheit vom {datum}.\nIch bitte Sie, den Rechnungsbetrag nach Erhalt per Überweisung zu begleichen. Bitte geben Sie die Rechnungsnummer an, damit Ihre Zahlung eindeutig zugeordnet werden kann.\n\nHerzlichen Dank.\n\nViele Grüße",
        "{anrede},\n\nim Anhang finden Sie die Rechnung für die Einheit vom {datum}.\n\nBetrag dankend erhalten.\n\nViele Grüße",
    ),
    (
        "Du",
        "{anrede},\n\nanbei die Honorarnote für unsere Einheit vom {datum}.\nBitte überweise den Betrag nach Erhalt und gib die Rechnungsnummer an, damit ich die Zahlung zuordnen kann.\n\nDanke und liebe Grüße",
        "{anrede},\n\nim Anhang die Rechnung für unsere Einheit vom {datum}.\n\nBetrag dankend erhalten.\n\nLiebe Grüße",
    ),
];
const DEFAULT_SESSION_FIELDS: [&str; 4] = ["Thema / Anliegen", "Verlauf", "Interventionen", "Vereinbarungen / nächste Schritte"];
/// (Dienstleistung, Bezeichnung, counts, counts as a session, key) of a new practice.
const DEFAULT_SESSION_KINDS: [(&str, &str, bool, bool, &str); 4] = [
    ("Psychotherapie", "Psychotherapie", true, true, "P"),
    ("Erstgespräch", "Erstgespräch", false, true, "E"),
    ("Ausfall / Absage", "Ausfall", false, false, "A"),
    ("Telefonat / Sonstiges", "Telefonat", false, true, "T"),
];
/// (units, minutes) of a new practice; the fee follows the practice's fee per unit until set.
const DEFAULT_DURATIONS: [(u32, u32); 2] = [(1, 50), (2, 100)];

pub(crate) fn seed(ctx: &Ctx) -> Result<()> {
    for (i, (name, body, body_cash)) in DEFAULT_TEMPLATES.iter().enumerate() {
        let template = MailTemplate {
            name: (*name).into(),
            body: (*body).into(),
            body_cash: (*body_cash).into(),
            informal: *name == "Du",
            is_default: i == 0,
            ..MailTemplate::default()
        };
        store_diff(ctx, MAIL_TEMPLATE, &new_id(), None, &template)?;
    }
    for (i, label) in DEFAULT_SESSION_FIELDS.iter().enumerate() {
        store_diff(ctx, SESSION_FIELD, &new_id(), None, &SessionField { label: (*label).into(), position: i as u32 + 1, ..SessionField::default() })?;
    }
    for (i, (name, label, counts, counts_session, key)) in DEFAULT_SESSION_KINDS.iter().enumerate() {
        let kind = SessionKind {
            name: (*name).into(),
            label: (*label).into(),
            counts: *counts,
            counts_session: *counts_session,
            position: i as u32 + 1,
            key: (*key).into(),
            invoice_kind: super::invoice::kind_of_session_kind(name).into(),
            ..SessionKind::default()
        };
        store_diff(ctx, SESSION_KIND, &new_id(), None, &kind)?;
    }
    for (i, (units, minutes)) in DEFAULT_DURATIONS.iter().enumerate() {
        let duration = SessionDuration { units: Units::whole(*units), minutes: *minutes, fee: None, position: i as u32 + 1 };
        store_diff(ctx, SESSION_DURATION, &new_id(), None, &duration)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_key_and_label() {
        assert_eq!(free_key("Psychotherapie", &[]), "P");
        assert_eq!(free_key("Psychotherapie", &["P".into()]), "S");
        assert_eq!(free_key("(ß) Öl", &[]), "Ö");
        assert_eq!(free_key("1", &["A".into()]), "B");
        assert_eq!(default_label("Psychotherapie\n(Einzel)"), "Psychotherapie (Einzel)");
    }

    #[test]
    fn older_kinds_count_as_sessions_and_durations_take_decimals() {
        let old: SessionKind = serde_json::from_value(json!({"name": "Psychotherapie", "counts": false, "position": 1, "key": "P"})).unwrap();
        assert!(old.counts_session && old.label.is_empty() && !old.counts);
        // "Abrechnung als" missing: guessed from the name as before; set: wins over the name.
        assert_eq!(old.invoice_kind(), "T");
        let first: SessionKind = serde_json::from_value(json!({"name": "Erstgespräch", "key": "E"})).unwrap();
        assert_eq!(first.invoice_kind(), "E");
        let cancel: SessionKind = serde_json::from_value(json!({"name": "Absage kurzfristig", "key": "X"})).unwrap();
        assert_eq!(cancel.invoice_kind(), "A");
        let set: SessionKind = serde_json::from_value(json!({"name": "Erstgespräch", "key": "E", "invoice_kind": "T"})).unwrap();
        assert_eq!(set.invoice_kind(), "T");
        let d: SessionDuration = serde_json::from_value(json!({"units": 1.25, "minutes": 60, "fee": null, "position": 1})).unwrap();
        assert_eq!(d.units, Units(125));
        assert_eq!(serde_json::to_value(&d).unwrap()["units"], json!(1.25));
        let whole: SessionDuration = serde_json::from_value(json!({"units": 2, "minutes": 100})).unwrap();
        assert_eq!(serde_json::to_value(&whole).unwrap()["units"], json!(2));
    }
}
