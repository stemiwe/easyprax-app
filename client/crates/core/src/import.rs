//! Data import (Einstellungen → Datenimport), after the Django app's `tabular_import.py`: clients, sessions or old
//! invoices from a CSV file or rows pasted from Excel (tab-separated). Columns are mapped by their headers (adjustable in the
//! UI); every row is checked by the same rules as the forms, by really saving it inside a transaction that is
//! then rolled back (preview) or committed (import). Every row comes in (Stefan 2026-12-06): a value that does not
//! fit is left out with a warning, a record the forms refuse is saved again with its required fields alone. Only
//! a row that cannot become a record at all (required value missing, client not found, already there) is skipped.
//! With `overwrite` (Stefan 2026-12-07, so columns can be added after a partial import) an existing record is
//! updated instead: filled cells replace what is stored, empty cells change nothing. Only the identifying column is
//! required then (Stefan 2026-12-08): clients by Kürzel (by name without a Kürzel column, or as a fallback), invoices
//! by number, sessions by client + "Nr." (running number per client, as before the import; without a Nr. column
//! or cell: client + day). A row that finds nothing becomes a new record if it has the usual required values,
//! otherwise it is skipped with "nicht gefunden". Invoices: only ones that came in by an earlier import (no stored
//! PDF) are overwritten, invoices finalised in the app never.
//! What is written goes out through the normal sync like any other change.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::domain::client::{self, Client};
use crate::domain::invoice::{self as invoice_rec, kind_of_session_kind, Invoice};
use crate::domain::{self, session, settings, Ctx, CLIENT, INVOICE, SESSION};
use crate::error::{invalid, Result};
use crate::util::{parse_date, sort_key, today, Money, Units};
use crate::Core;

/// More rows than this are cut off (the preview says so).
pub(crate) const MAX_ROWS: usize = 5000;

#[derive(Debug, Deserialize)]
pub(crate) struct ImportArgs {
    #[serde(default)]
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) text: String,
    /// Per column of the header: the field it goes into, or null to leave it out. Missing = guessed.
    #[serde(default)]
    pub(crate) mapping: Option<Vec<Option<String>>>,
    /// Sessions and invoices: how the client column finds the record: "kuerzel" (default), "name" or "email".
    #[serde(default)]
    pub(crate) match_by: String,
    /// Update existing records (clients by Kürzel or name, sessions by client + Nr. or day, imported invoices by
    /// number) instead of skipping them; only the identifying column is required then.
    #[serde(default)]
    pub(crate) overwrite: bool,
}

/// How the client column of sessions and invoices is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatchBy {
    Kuerzel,
    Name,
    Email,
}

impl MatchBy {
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "name" => Self::Name,
            "email" => Self::Email,
            _ => Self::Kuerzel,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Kuerzel => "Klient:in (Kürzel)",
            Self::Name => "Klient:in (Name)",
            Self::Email => "Klient:in (E-Mail)",
        }
    }

    fn aliases(self) -> Vec<&'static str> {
        let mut a = vec!["klient", "klientin", "klientinnen", "patient", "patientin", "kunde"];
        a.extend(match self {
            Self::Kuerzel => ["kurzel", "kuerzel", "klientinkurzel", "klientkurzel", "klientinnenkurzel", "kurz", "code", "kennung"].as_slice(),
            Self::Name => ["name", "klientinname", "klientname", "vollername"].as_slice(),
            Self::Email => ["email", "mail", "emailadresse"].as_slice(),
        });
        a
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Date,
    Money,
    Bool,
    /// "Abgeschlossen": yes/no, or an old end date (= yes).
    Closed,
    Int,
    /// Units with up to two decimals: "1,5", "1.25", "2".
    Units,
    Email,
    Gender,
    Icd,
}

#[derive(Debug, Clone)]
struct FieldDef {
    name: String,
    label: String,
    aliases: Vec<String>,
    required: bool,
    kind: Kind,
}

fn def(name: &str, label: &str, aliases: &[&str], required: bool, kind: Kind) -> FieldDef {
    FieldDef { name: name.into(), label: label.into(), aliases: aliases.iter().map(|a| a.to_string()).collect(), required, kind }
}

fn client_fields() -> Vec<FieldDef> {
    use Kind::*;
    vec![
        def("last_name", "Nachname", &["nachname", "familienname", "name", "zuname"], true, Text),
        def("first_name", "Vorname", &["vorname"], true, Text),
        def("kuerzel", "Kürzel", &["kurzel", "kuerzel", "klientinkurzel", "klientkurzel", "kurz", "code", "kennung"], false, Text),
        def("title_pre", "Titel (vorne)", &["titel", "titelvorne", "titelvor"], false, Text),
        def("title_post", "Titel (hinten)", &["titelhinten", "titelnach"], false, Text),
        def("gender", "Anrede (Frau / Herr / neutral)", &["anrede", "geschlecht", "frauherr"], false, Gender),
        def("salutation", "Eigener Anrede-Text", &["anredetext", "eigeneranredetext", "briefanrede", "anredefuremail", "anredeemail"], false, Text),
        def("email", "E-Mail", &["email", "mail", "emailadresse"], false, Email),
        def("street", "Adresse", &["adresse", "strasse", "str", "anschrift"], false, Text),
        def("zip_code", "PLZ", &["plz", "postleitzahl"], false, Text),
        def("city", "Ort", &["ort", "stadt", "wohnort"], false, Text),
        def("phone", "Telefon", &["telefon", "tel", "handy", "mobil", "telefonnummer"], false, Text),
        def("occupation", "Beruf", &["beruf"], false, Text),
        def("birth_date", "Geburtsdatum", &["geburtsdatum", "gebdat", "geboren", "geburtstag"], false, Date),
        def("svnr", "SVNR", &["svnr", "sozialversicherungsnummer", "versicherungsnummer", "svnummer"], false, Text),
        def("insurer", "Krankenkasse", &["krankenkasse", "kasse", "versicherung", "kk"], false, Text),
        def("diagnosis", "ICD-10 Diagnose(n)", &["diagnose", "diagnosen", "icd", "icd10", "icd10diagnosen"], false, Icd),
        def("fee", "Honorar pro Einheit", &["honorar", "satz", "honorarproeinheit", "preis", "tarif"], false, Money),
        def("pays_cash", "zahlt bar", &["bar", "zahltbar", "barzahlung"], false, Bool),
        def("started_on", "Beginn", &["beginn", "start", "therapiebeginn", "seit"], false, Date),
        def("closed", "Abgeschlossen", &["abgeschlossen", "abschluss", "ende", "therapieende", "beendet", "abschlussdatum"], false, Closed),
        def("invoice_password", "Passwort für Rechnungen", &["passwort", "pw", "rechnungspasswort", "kennwort"], false, Text),
        def("mail_template", "E-Mail-Vorlage", &["vorlage", "emailvorlage", "mailvorlage"], false, Text),
    ]
}

/// Sessions: the fixed columns plus one text column per session field of the practice (`field:<id>`).
fn client_column(by: MatchBy) -> FieldDef {
    def("client", by.label(), &by.aliases(), true, Kind::Text)
}

fn session_fields(ctx: &Ctx, by: MatchBy) -> Result<Vec<FieldDef>> {
    use Kind::*;
    let mut fields = vec![
        client_column(by),
        // Running number within the client (computed, `session::numbers`): identifies the session with `overwrite`.
        def("nr", "Nr.", &["nr", "nummer", "sitzungsnr", "sitzungsnummer", "lfdnr", "laufendenr", "laufendenummer"], false, Int),
        def("date", "Datum", &["datum", "sitzungsdatum", "termin", "sitzung"], true, Date),
        def("minutes", "Dauer (Minuten)", &["dauer", "minuten", "min", "dauerminuten"], false, Int),
        def("units", "Einheiten", &["einheiten", "einheit", "eh"], false, Units),
        def("kind", "Dienstleistung (Name oder Kürzel)", &["dienstleistung", "sitzungsart", "art", "typ", "kuerzelart"], false, Text),
    ];
    for (n, (id, field)) in settings::fields(ctx)?.into_iter().enumerate() {
        let mut aliases = vec![norm(&field.label)];
        if n == 0 {
            aliases.extend(["notiz", "notizen", "text", "inhalt", "protokoll"].map(String::from));
        }
        fields.push(FieldDef { name: format!("field:{id}"), label: field.label, aliases, required: false, kind: Text });
    }
    Ok(fields)
}

/// Old invoices, taken over as final (numbered, sent, locked); no PDF is stored for them.
fn invoice_fields(by: MatchBy) -> Vec<FieldDef> {
    use Kind::*;
    vec![
        client_column(by),
        def("number", "Rechnungsnummer", &["rechnungsnummer", "rechnungsnr", "nummer", "nr", "rnr", "renr"], true, Int),
        def("date", "Rechnungsdatum", &["datum", "rechnungsdatum", "redatum"], true, Date),
        def("amount", "Betrag", &["betrag", "summe", "gesamt", "brutto", "rechnungsbetrag", "honorar"], true, Money),
        def("kind", "Art (Therapie / Erstgespräch / Ausfall)", &["art", "rechnungsart", "leistung", "typ"], false, Text),
        def("units", "Einheiten", &["einheiten", "anzahl", "eh"], false, Units),
        def("payment_method", "Zahlungsart (Überweisung / Bar / Karte)", &["zahlungsart", "zahlung", "bezahlart"], false, Text),
        def("due_on", "Fällig am", &["falligam", "fallig", "falligkeit", "zahlungsziel"], false, Date),
        def("paid_on", "Bezahlt am", &["bezahltam", "bezahlt", "zahlungseingang", "eingang"], false, Text),
        def("remarks", "Bemerkung", &["bemerkung", "bemerkungen", "anmerkung", "kommentar"], false, Text),
    ]
}

fn as_invoice_kind(value: &str) -> &'static str {
    match norm(value).as_str() {
        "t" => "T",
        "e" => "E",
        "a" => "A",
        _ => kind_of_session_kind(value),
    }
}

fn as_payment_method(value: &str) -> Option<&'static str> {
    match norm(value).as_str() {
        "u" | "uberweisung" | "ueberweisung" | "bank" | "uberwiesen" => Some("U"),
        "b" | "bar" | "barzahlung" => Some("B"),
        "k" | "karte" | "bankomat" | "bankomatkarte" | "kreditkarte" | "kartenzahlung" => Some("K"),
        _ => None,
    }
}

fn fields_for(ctx: &Ctx, kind: &str, by: MatchBy) -> Result<Vec<FieldDef>> {
    match kind {
        "clients" => Ok(client_fields()),
        "sessions" => session_fields(ctx, by),
        "invoices" => Ok(invoice_fields(by)),
        _ => invalid("Unbekannte Importart."),
    }
}

/// Lower case, umlauts folded, only letters and digits: "E-Mail-Adresse" → "emailadresse".
pub(crate) fn norm(text: &str) -> String {
    sort_key(text.trim()).chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Header and rows from CSV (separated by tab, ; or , whichever the first line has most of; quotes as in
/// RFC 4180) or rows pasted from Excel. Empty lines are dropped, short rows padded. Each row comes with the
/// line it starts on (header = 1; a quoted cell may span lines). Third value: cut off.
pub(crate) fn parse_table(text: &str) -> (Vec<String>, Vec<(usize, Vec<String>)>, bool) {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim_matches('\n');
    if text.trim().is_empty() {
        return (Vec::new(), Vec::new(), false);
    }
    let first = text.split('\n').next().unwrap_or("");
    let delimiter = ['\t', ';', ','].into_iter().max_by_key(|d| (first.matches(*d).count(), [',', ';', '\t'].iter().position(|x| x == d))).unwrap_or('\t');

    let mut rows: Vec<(usize, Vec<String>)> = Vec::new();
    let (mut row, mut cell, mut quoted, mut chars) = (Vec::new(), String::new(), false, text.chars().peekable());
    let (mut line, mut start) = (1, 1);
    while let Some(c) = chars.next() {
        if c == '\n' {
            line += 1;
        }
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            c if c == delimiter && !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push((start, std::mem::take(&mut row)));
                start = line;
            }
            c => cell.push(c),
        }
    }
    row.push(cell);
    rows.push((start, row));

    let mut rows = rows.into_iter().filter(|(_, r)| r.iter().any(|c| !c.trim().is_empty())).map(|(n, r)| (n, r.into_iter().map(|c| c.trim().to_string()).collect::<Vec<_>>()));
    let header: Vec<String> = rows.next().map(|(_, r)| r).unwrap_or_default();
    let mut body: Vec<(usize, Vec<String>)> = Vec::new();
    let mut cut = false;
    for (n, mut r) in rows {
        if body.len() == MAX_ROWS {
            cut = true;
            break;
        }
        if r.len() < header.len() {
            r.resize(header.len(), String::new());
        }
        body.push((n, r));
    }
    (header, body, cut)
}

/// Column → field, guessed from the header text; each field at most once.
fn auto_mapping(header: &[String], fields: &[FieldDef]) -> Vec<Option<String>> {
    let mut used = BTreeSet::new();
    header
        .iter()
        .map(|h| {
            let n = norm(h);
            let found = fields.iter().find(|f| !used.contains(&f.name) && !n.is_empty() && (n == norm(&f.label) || f.aliases.contains(&n)))?;
            used.insert(found.name.clone());
            Some(found.name.clone())
        })
        .collect()
}

/// "05.03.1983", "5.3.83", "1983-03-05", "05/03/1983", also with a time after it → "1983-03-05".
pub(crate) fn as_date(value: &str) -> Option<String> {
    let v = value.trim();
    let v = v.split([' ', 'T']).next().unwrap_or(v);
    if parse_date(v).is_some() {
        return Some(v.to_string());
    }
    let parts: Vec<&str> = v.split(['.', '/']).collect();
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let (d, m) = (parts[0].parse::<u32>().ok()?, parts[1].parse::<u32>().ok()?);
    let mut y: i32 = parts[2].parse().ok()?;
    match parts[2].len() {
        2 => {
            let now: i32 = today()[2..4].parse().unwrap_or(0);
            y += if y > now { 1900 } else { 2000 };
        }
        4 => {}
        _ => return None,
    }
    let iso = format!("{y:04}-{m:02}-{d:02}");
    parse_date(&iso).map(|_| iso)
}

/// "90", "90,5", "1.234,56", "€ 90,00", "90.50 EUR" → cents.
pub(crate) fn as_money(value: &str) -> Option<Money> {
    let mut v: String = value.replace('€', "").replace("EUR", "").chars().filter(|c| !c.is_whitespace()).collect();
    if v.contains(',') {
        v = v.replace('.', "");
    }
    Money::parse(&v)
}

fn as_bool(value: &str) -> bool {
    matches!(norm(value).as_str(), "x" | "ja" | "j" | "yes" | "y" | "1" | "true" | "wahr" | "bar")
}

fn as_gender(value: &str) -> Option<&'static str> {
    match norm(value).as_str() {
        "f" | "w" | "frau" | "weiblich" => Some("F"),
        "m" | "h" | "herr" | "mannlich" | "maennlich" => Some("M"),
        "n" | "d" | "neutral" | "divers" => Some("N"),
        _ => None,
    }
}

/// The field a refusal of the forms names by its first word ("Geburtsdatum: bitte …").
fn refused_field(message: &str) -> Option<&'static str> {
    let head = norm(message.split(':').next()?);
    Some(match head.as_str() {
        "geburtsdatum" => "birth_date",
        "anrede" => "gender",
        "email" => "email",
        "kurzel" => "kuerzel",
        "beginn" => "started_on",
        "dauer" => "minutes",
        "einheiten" => "units",
        "falligam" => "due_on",
        _ => return None,
    })
}

/// One cell as the value the record takes; `Ok(None)` = empty.
fn convert(f: &FieldDef, value: &str) -> std::result::Result<Option<Value>, String> {
    if value.is_empty() {
        return Ok(None);
    }
    Ok(Some(match f.kind {
        Kind::Text => json!(value),
        Kind::Date => json!(as_date(value).ok_or_else(|| format!("„{value}“ ist kein Datum (TT.MM.JJJJ)"))?),
        Kind::Money => json!(as_money(value).ok_or_else(|| format!("„{value}“ ist kein Betrag"))?),
        Kind::Bool => json!(as_bool(value)),
        // a yes or an end date (old workbooks) both mean closed
        Kind::Closed => json!(as_bool(value) || as_date(value).is_some()),
        Kind::Int => {
            let n = as_money(value).filter(|m| m.0 % 100 == 0).ok_or_else(|| format!("„{value}“ ist keine ganze Zahl"))?;
            json!(n.0 / 100)
        }
        Kind::Units => {
            let clean: String = value.chars().filter(|c| !c.is_whitespace()).collect();
            json!(Units::parse(&clean).ok_or_else(|| format!("„{value}“ ist keine Anzahl Einheiten (z. B. 1 oder 1,5)"))?)
        }
        Kind::Email => {
            if !domain::looks_like_email(value) {
                return Err(format!("„{value}“ ist keine E-Mail-Adresse"));
            }
            json!(value)
        }
        Kind::Gender => json!(as_gender(value).ok_or_else(|| format!("„{value}“: bitte Frau, Herr oder neutral"))?),
        Kind::Icd => json!(client::clean_icd(value).map_err(|e| e.message.trim_end_matches('.').to_string())?),
    }))
}

#[derive(Debug, Serialize)]
pub(crate) struct FieldOut {
    name: String,
    label: String,
    required: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct RowOut {
    /// Line in the source (header = 1).
    line: usize,
    /// Field name → value as it will be stored (a matched client: its name).
    values: BTreeMap<String, String>,
    /// Errors: the row is skipped. Warnings: it comes in, the named value left out or changed.
    errors: Vec<String>,
    warnings: Vec<String>,
    /// Fields (columns) of this row with an error or warning: the preview shows only those columns at first.
    fields: Vec<String>,
    /// An existing record is overwritten (only with `overwrite`).
    update: bool,
}

impl RowOut {
    fn flag(&mut self, field: &str) {
        let name = if field == "client_id" { "client" } else { field };
        if !self.fields.iter().any(|f| f == name) {
            self.fields.push(name.to_string());
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Preview {
    kind: String,
    header: Vec<String>,
    mapping: Vec<Option<String>>,
    fields: Vec<FieldOut>,
    rows: Vec<RowOut>,
    /// Problems with the whole table (no rows, a required column missing).
    problems: Vec<String>,
    ok: usize,
    /// Of `ok`: rows that overwrite an existing record.
    updated: usize,
    failed: usize,
    truncated: bool,
}

impl Preview {
    fn importable(&self) -> bool {
        self.problems.is_empty() && self.ok > 0
    }
}

/// Existing clients by short code (Kürzel), by e-mail, or by "Nachname Vorname" / "Vorname Nachname"
/// (also "Nachname, Vorname"); keys normalised.
pub(crate) fn client_index(ctx: &Ctx, by: MatchBy) -> Result<BTreeMap<String, Vec<(String, Client)>>> {
    let mut index: BTreeMap<String, Vec<(String, Client)>> = BTreeMap::new();
    for (id, f) in ctx.store.list(CLIENT)? {
        let c: Client = domain::load(f)?;
        let keys: Vec<String> = match by {
            MatchBy::Kuerzel => vec![c.short()],
            MatchBy::Email => vec![c.email.clone()],
            MatchBy::Name => vec![format!("{} {}", c.last_name, c.first_name), format!("{} {}", c.first_name, c.last_name)],
        };
        let keys: BTreeSet<String> = keys.iter().map(|k| norm(k)).filter(|k| !k.is_empty()).collect();
        for key in keys {
            index.entry(key).or_default().push((id.clone(), c.clone()));
        }
    }
    Ok(index)
}

/// Checks every row and saves it through the domain rules, inside the caller's transaction.
fn check(ctx: &Ctx, args: &ImportArgs) -> Result<Preview> {
    let by = MatchBy::parse(&args.match_by);
    let fields = fields_for(ctx, &args.kind, by)?;
    let (header, body, truncated) = parse_table(&args.text);
    let mut mapping = match &args.mapping {
        Some(m) => {
            let known: BTreeSet<&str> = fields.iter().map(|f| f.name.as_str()).collect();
            let mut seen = BTreeSet::new();
            let mut m: Vec<Option<String>> = m.iter().map(|x| x.clone().filter(|n| known.contains(n.as_str()) && seen.insert(n.clone()))).collect();
            m.resize(header.len(), None);
            m
        }
        None => auto_mapping(&header, &fields),
    };
    mapping.truncate(header.len());
    let ow = args.overwrite;
    let mapped = |name: &str| mapping.iter().any(|m| m.as_deref() == Some(name));
    // Columns the table must have. With `overwrite` only the identifying ones (Stefan 2026-12-08).
    let keys: Vec<&str> = match (ow, args.kind.as_str()) {
        (false, _) => fields.iter().filter(|f| f.required).map(|f| f.name.as_str()).collect(),
        (true, "clients") if mapped("kuerzel") || !(mapped("last_name") && mapped("first_name")) => vec!["kuerzel"],
        (true, "clients") => vec!["last_name", "first_name"],
        (true, "invoices") => vec!["number"],
        (true, _) if mapped("nr") => vec!["client", "nr"],
        (true, _) => vec!["client", "date"],
    };
    let kuerzel_key = ow && args.kind == "clients" && mapped("kuerzel");
    let mut preview = Preview {
        kind: args.kind.clone(),
        header,
        mapping: mapping.clone(),
        fields: fields.iter().map(|f| FieldOut { name: f.name.clone(), label: f.label.clone(), required: keys.contains(&f.name.as_str()) }).collect(),
        rows: Vec::new(),
        problems: Vec::new(),
        ok: 0,
        updated: 0,
        failed: 0,
        truncated,
    };
    if body.is_empty() {
        preview.problems.push("Keine Daten: Die erste Zeile muss die Spaltenüberschriften enthalten, darunter mindestens eine Zeile.".into());
        return Ok(preview);
    }
    let missing: Vec<&str> = fields.iter().filter(|f| keys.contains(&f.name.as_str()) && !mapped(&f.name)).map(|f| f.label.as_str()).collect();
    if !missing.is_empty() {
        let or = match (ow, args.kind.as_str()) {
            (true, "clients") => " (oder Nachname und Vorname)",
            (true, "sessions") if missing.contains(&"Datum") => " (oder Nr.)",
            _ => "",
        };
        preview.problems.push(format!("Pflichtspalte fehlt: {}{or}", missing.join(", ")));
        return Ok(preview);
    }
    // Per row, before a record is found: with `overwrite` only the identifying value (the rest is needed only
    // for a new record, checked once it is clear that the row finds nothing).
    let row_required: Vec<&str> = match (ow, args.kind.as_str()) {
        (false, _) => fields.iter().filter(|f| f.required).map(|f| f.name.as_str()).collect(),
        (true, "invoices") => vec!["number"],
        (true, "sessions") => vec!["client"],
        (true, _) => vec![],
    };
    let by_name: BTreeMap<&str, &FieldDef> = fields.iter().map(|f| (f.name.as_str(), f)).collect();

    // Lookups read once, before anything is written.
    let templates: BTreeMap<String, String> = settings::templates(ctx)?.into_iter().map(|(id, t)| (norm(&t.name), id)).collect();
    // Session kinds by name and by their one-letter key.
    let mut kinds: BTreeMap<String, String> = BTreeMap::new();
    for (id, k) in settings::kinds(ctx)? {
        if !k.key.is_empty() {
            kinds.entry(norm(&k.key)).or_insert_with(|| id.clone());
        }
        if !k.label.is_empty() {
            kinds.entry(norm(&k.label)).or_insert_with(|| id.clone());
        }
        kinds.insert(norm(&k.name), id);
    }
    let clients = if args.kind != "clients" { client_index(ctx, by)? } else { BTreeMap::new() };
    // number → (invoice id, came in by an import: final without a stored PDF)
    let numbers: BTreeMap<i64, (String, bool)> = if args.kind == "invoices" {
        ctx.store
            .list(INVOICE)?
            .into_iter()
            .filter_map(|(id, f)| {
                let imported = f.get("pdf").is_none_or(Value::is_null) && !f.contains_key("anonymized") && f.get("finalized_at").is_some_and(|v| !v.is_null());
                f.get("number").and_then(Value::as_i64).map(|n| (n, (id, imported)))
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    let mut seen_numbers: BTreeSet<i64> = BTreeSet::new();
    // Old invoices: what is written after the draft is saved (number, final, sent, paid).
    let mut finals: Vec<Option<BTreeMap<String, Value>>> = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    // Existing clients by name, existing sessions by client and day: skipped, or overwritten with `overwrite`.
    let mut existing: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    if args.kind == "clients" {
        for (id, f) in ctx.store.list(CLIENT)? {
            if let Ok(c) = domain::load::<Client>(f) {
                existing.entry((norm(&c.last_name), norm(&c.first_name))).or_default().push(id);
            }
        }
    } else if args.kind == "sessions" {
        for (id, f) in ctx.store.list(SESSION)? {
            let get = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            existing.entry((get("client_id"), get("date"))).or_default().push(id);
        }
    }
    let mut touched: BTreeSet<String> = BTreeSet::new();
    // Clients by Kürzel; sessions by (client, Nr.) as numbered before the import.
    let mut by_kuerzel: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if kuerzel_key {
        for (id, f) in ctx.store.list(CLIENT)? {
            if let Ok(c) = domain::load::<Client>(f) {
                by_kuerzel.entry(norm(&c.short())).or_default().push(id);
            }
        }
    }
    let mut by_nr: BTreeMap<(String, i64), String> = BTreeMap::new();
    if ow && args.kind == "sessions" && mapped("nr") {
        let clients_of: BTreeMap<String, String> =
            ctx.store.list(SESSION)?.into_iter().map(|(id, f)| (id, f.get("client_id").and_then(Value::as_str).unwrap_or("").to_string())).collect();
        for (id, n) in session::numbers(ctx)? {
            if let Some(client) = clients_of.get(&id) {
                by_nr.insert((client.clone(), i64::from(n)), id);
            }
        }
    }

    for (line, cells) in &body {
        let mut row = RowOut { line: *line, values: BTreeMap::new(), errors: Vec::new(), warnings: Vec::new(), fields: Vec::new(), update: false };
        // The record this row overwrites (only with `overwrite`).
        let mut target: Option<String> = None;
        let mut v: BTreeMap<String, Value> = BTreeMap::new();
        for (i, name) in mapping.iter().enumerate() {
            let Some(name) = name else { continue };
            let f = by_name[name.as_str()];
            let required = row_required.contains(&name.as_str());
            match convert(f, cells.get(i).map(String::as_str).unwrap_or("")) {
                Ok(Some(value)) => {
                    let shown = match &value {
                        Value::String(text) => text.clone(),
                        Value::Bool(yes) => if *yes { "ja" } else { "nein" }.to_string(),
                        other => other.to_string(),
                    };
                    row.values.insert(name.clone(), shown);
                    v.insert(name.clone(), value);
                }
                Ok(None) => {}
                // A value that does not fit is left out; only a required one stops the row.
                Err(e) if required => {
                    row.errors.push(format!("{}: {e}", f.label));
                    row.flag(name);
                }
                Err(e) => {
                    row.warnings.push(format!("{}: {e} – weggelassen", f.label));
                    row.values.insert(name.clone(), cells.get(i).cloned().unwrap_or_default());
                    row.flag(name);
                }
            }
        }
        for f in fields.iter().filter(|f| row_required.contains(&f.name.as_str())) {
            if !v.contains_key(&f.name) && !row.errors.iter().any(|e| e.starts_with(&f.label)) {
                row.errors.push(format!("{} fehlt", f.label));
                row.flag(&f.name);
            }
        }
        // What the row has, before the values are taken apart: a row that finds nothing needs the usual required ones.
        let present: BTreeSet<String> = v.keys().cloned().collect();
        // The value that identified the row ("Kürzel „NiMu“"), for the message when it finds nothing.
        let mut ident: Option<String> = None;
        // The column that found the existing record (flagged on the row).
        let mut key_field = match args.kind.as_str() {
            "clients" => "last_name",
            "invoices" => "number",
            _ => "date",
        };
        let nr = v.remove("nr").and_then(|n| n.as_i64());
        if nr.is_some() && !ow {
            row.warnings.push("Nr.: zählt nur mit „Bestehende Daten überschreiben“ – ignoriert".into());
            row.flag("nr");
        }

        let mut patch = Map::new();
        // What is kept if the full record is refused: the required fields alone.
        let mut minimal: Vec<&str> = Vec::new();
        if args.kind == "clients" {
            minimal.extend(["last_name", "first_name"]);
            let key = (norm(v.get("last_name").and_then(Value::as_str).unwrap_or("")), norm(v.get("first_name").and_then(Value::as_str).unwrap_or("")));
            let kuerzel = v.get("kuerzel").and_then(Value::as_str).map(str::to_string).filter(|_| kuerzel_key);
            if let Some(k) = &kuerzel {
                ident = Some(format!("Kürzel „{k}“"));
                match by_kuerzel.get(&norm(k)).map(Vec::as_slice) {
                    Some([id]) => {
                        target = Some(id.clone());
                        key_field = "kuerzel";
                    }
                    Some([_, _, ..]) => {
                        row.errors.push(format!("Kürzel „{k}“ haben mehrere Akten (Kürzel in den Akten eindeutig machen): übersprungen"));
                        row.flag("kuerzel");
                    }
                    // Not found: the name may still find the record (and the row then sets its Kürzel).
                    _ => {}
                }
            }
            if target.is_some() || !row.errors.is_empty() {
                // found by Kürzel (or refused): the name is not checked
            } else if let Some(ids) = existing.get(&key).filter(|_| !key.0.is_empty()) {
                match (args.overwrite, ids.as_slice()) {
                    (true, [id]) => {
                        target = Some(id.clone());
                        if let Some(k) = &kuerzel {
                            row.warnings.push(format!("Kürzel „{k}“ nicht gefunden: Akte über den Namen erkannt, das Kürzel wird übernommen"));
                            row.flag("kuerzel");
                        }
                    }
                    (true, _) => row.errors.push("mehrere Akten mit diesem Namen: übersprungen".into()),
                    (false, _) => row.errors.push("gibt es schon (gleicher Vor- und Nachname): übersprungen".into()),
                }
                if target.is_none() {
                    row.flag("last_name");
                }
            } else if !key.0.is_empty() && !seen.insert(key) {
                row.warnings.push("Name kommt in der Liste mehrfach vor".into());
                row.flag("last_name");
            }
            if let Some(name) = v.remove("mail_template") {
                match templates.get(&norm(name.as_str().unwrap_or(""))) {
                    Some(id) => {
                        patch.insert("mail_template_id".into(), json!(id));
                    }
                    None => {
                        row.warnings.push(format!("E-Mail-Vorlage „{}“ gibt es nicht – weggelassen", name.as_str().unwrap_or("")));
                        row.flag("mail_template");
                    }
                }
            }
            // A whole SVNR: the first 4 digits, the birth date from the rest (Stefan 2026-12-17), unless the row or the
            // record has another birth date: then both stay as they are.
            if let Some(svnr) = v.get("svnr").and_then(Value::as_str).map(str::to_string) {
                let given = v.get("birth_date").and_then(Value::as_str).map(str::to_string);
                let known = match (&given, &target) {
                    (Some(_), _) => given.clone(),
                    (None, Some(id)) => client::load_client(ctx, id)?.birth_date,
                    _ => None,
                }
                .filter(|d| !d.is_empty());
                let mut split = Client { svnr, birth_date: known.clone(), ..Client::default() };
                split.split_svnr();
                if !split.svnr.is_empty() && !(split.svnr.len() == 4 && split.svnr.bytes().all(|b| b.is_ascii_digit())) {
                    row.warnings.push("SVNR: nicht 4 Stellen mit passendem Geburtsdatum – sie wird unverändert übernommen".into());
                    row.flag("svnr");
                }
                if let (Some(born), None) = (&split.birth_date, &known) {
                    row.values.insert("birth_date".into(), born.clone());
                    v.insert("birth_date".into(), json!(born));
                }
                row.values.insert("svnr".into(), split.svnr.clone());
                v.insert("svnr".into(), json!(split.svnr));
            }
            patch.extend(v);
        } else {
            if let Some(name) = v.remove("client") {
                let name = name.as_str().unwrap_or("").to_string();
                match clients.get(&norm(&name)).map(Vec::as_slice) {
                    Some([(id, c)]) => {
                        row.values.insert("client".into(), c.full_name());
                        patch.insert("client_id".into(), json!(id));
                    }
                    Some([_, _, ..]) => row.errors.push(match by {
                        MatchBy::Kuerzel => format!("Kürzel „{name}“ haben mehrere Klient:innen (Kürzel in den Akten eindeutig machen)"),
                        _ => format!("Klient:in „{name}“ ist mehrdeutig"),
                    }),
                    _ => row.errors.push(format!("Klient:in „{name}“ nicht gefunden (zuerst die Klient:innen importieren)")),
                }
                if !patch.contains_key("client_id") {
                    row.flag("client");
                }
            }
            if args.kind == "invoices" {
                minimal.extend(["client_id", "date", "amount", "payment_method"]);
                let number = v.remove("number").and_then(|n| n.as_i64());
                if let Some(n) = number {
                    ident = Some(format!("Rechnungsnummer {n}"));
                    if n <= 0 {
                        row.errors.push("Rechnungsnummer: bitte eine Zahl über 0".into());
                        row.flag("number");
                    } else if let Some((id, imported)) = numbers.get(&n) {
                        match (args.overwrite, imported) {
                            (true, true) => target = Some(id.clone()),
                            (true, false) => row.errors.push(format!(
                                "Rechnungsnummer {n} wurde in easyPrax abgeschlossen: übersprungen (nur importierte Rechnungen werden überschrieben)"
                            )),
                            (false, _) => row.errors.push(format!("Rechnungsnummer {n} gibt es schon: übersprungen")),
                        }
                        if target.is_none() {
                            row.flag("number");
                        }
                        seen_numbers.insert(n);
                    } else if !seen_numbers.insert(n) {
                        row.warnings.push(format!("Rechnungsnummer {n} kommt in der Liste mehrfach vor"));
                        row.flag("number");
                    }
                }
                if let Some(kind) = v.remove("kind") {
                    let k = as_invoice_kind(kind.as_str().unwrap_or(""));
                    row.values.insert("kind".into(), match k { "E" => "Erstgespräch", "A" => "Ausfall", _ => "Therapie" }.into());
                    patch.insert("kind".into(), json!(k));
                }
                // Overwriting an imported invoice: what the row leaves out stays as it was.
                let old: Option<Invoice> = match &target {
                    Some(id) => Some(invoice_rec::load_invoice(ctx, id)?),
                    None => None,
                };
                let method_given = v.contains_key("payment_method");
                let method = match v.remove("payment_method") {
                    Some(m) => {
                        let text = m.as_str().unwrap_or("").to_string();
                        as_payment_method(&text).unwrap_or_else(|| {
                            row.warnings.push(format!("Zahlungsart „{text}“ unbekannt – Überweisung angenommen"));
                            row.flag("payment_method");
                            "U"
                        })
                    }
                    None => match &old {
                        Some(o) if o.payment_method == "B" => "B",
                        Some(o) if o.payment_method == "K" => "K",
                        _ => "U",
                    },
                };
                if method_given || old.is_none() {
                    patch.insert("payment_method".into(), json!(method));
                }
                let date = v.get("date").and_then(Value::as_str).map(str::to_string).or_else(|| old.as_ref().map(|o| o.date.clone())).unwrap_or_default();
                let paid_given = v.contains_key("paid_on");
                let paid = v.remove("paid_on").map(|p| p.as_str().unwrap_or("").to_string());
                row.values.remove("paid_on");
                let paid_on = match paid {
                    _ if method != "U" => None,
                    Some(text) => {
                        let day = if let Some(day) = as_date(&text) {
                            Some(day)
                        } else if as_bool(&text) {
                            row.warnings.push("bezahlt ohne Datum: Rechnungsdatum eingetragen".into());
                            row.flag("paid_on");
                            Some(date.clone())
                        } else {
                            if !matches!(norm(&text).as_str(), "nein" | "n" | "no" | "0" | "offen") {
                                row.warnings.push(format!("Bezahlt am: „{text}“ ist kein Datum – weggelassen"));
                                row.flag("paid_on");
                            }
                            None
                        };
                        match day {
                            Some(d) if d > today() => {
                                row.warnings.push("Bezahlt am liegt in der Zukunft – weggelassen".into());
                                row.flag("paid_on");
                                None
                            }
                            other => other,
                        }
                    }
                    None => None,
                };
                if let Some(day) = &paid_on {
                    row.values.insert("paid_on".into(), day.clone());
                }
                patch.extend(v);
                let at = format!("{date}T12:00:00.000Z");
                let mut fin = BTreeMap::new();
                fin.insert("number".to_string(), json!(number));
                fin.insert("finalized_at".to_string(), json!(at));
                fin.insert("sent_at".to_string(), json!(at));
                if paid_given || old.is_none() || method != "U" {
                    fin.insert("paid_on".to_string(), json!(paid_on));
                    if paid_on.is_some() {
                        fin.insert("last_paid_on".to_string(), json!(paid_on));
                    }
                }
                finals.push(Some(fin));
            } else {
                minimal.extend(["client_id", "date", "entries"]);
                if let Some(name) = v.remove("kind") {
                    let name = name.as_str().unwrap_or("").to_string();
                    match kinds.get(&norm(&name)) {
                        Some(id) => {
                            patch.insert("kind_id".into(), json!(id));
                        }
                        None => {
                            row.warnings.push(format!("Dienstleistung „{name}“ gibt es nicht (Einstellungen → Sitzungen → Dienstleistungen) – weggelassen"));
                            row.flag("kind");
                        }
                    }
                }
                let mut entries = Map::new();
                for (name, value) in std::mem::take(&mut v) {
                    match name.strip_prefix("field:") {
                        Some(id) => {
                            entries.insert(id.to_string(), json!({"text": value}));
                        }
                        None => {
                            patch.insert(name, value);
                        }
                    }
                }
                patch.insert("entries".into(), Value::Object(entries));
                let client_id = patch.get("client_id").and_then(Value::as_str).unwrap_or("").to_string();
                let date = patch.get("date").and_then(Value::as_str).unwrap_or("").to_string();
                if let Some(n) = nr.filter(|_| ow && row.errors.is_empty()) {
                    ident = Some(format!("Sitzung Nr. {n} von {}", row.values.get("client").cloned().unwrap_or_default()));
                    match by_nr.get(&(client_id.clone(), n)) {
                        Some(id) => {
                            target = Some(id.clone());
                            key_field = "nr";
                        }
                        // Not found: the day may still find it (fallback as without a Nr. column).
                        None if !date.is_empty() => {
                            row.warnings.push(format!("Nr. {n} gibt es bei dieser Akte nicht: Sitzung über das Datum gesucht"));
                            row.flag("nr");
                        }
                        None => {}
                    }
                }
                if let Some(ids) = existing.get(&(client_id, date)).filter(|_| row.errors.is_empty() && target.is_none()) {
                    match (args.overwrite, ids.as_slice()) {
                        (true, [id]) => target = Some(id.clone()),
                        (true, _) => row.errors.push("an diesem Tag gibt es mehrere Sitzungen: übersprungen".into()),
                        (false, _) => row.errors.push("an diesem Tag gibt es schon eine Sitzung: übersprungen".into()),
                    }
                    if target.is_none() {
                        row.flag("date");
                    }
                }
            }
        }
        // Overwrite, nothing found: a new record, if the row has what a new one needs.
        if ow && target.is_none() && row.errors.is_empty() {
            let lacking: Vec<&FieldDef> = fields.iter().filter(|f| f.required && !present.contains(&f.name)).collect();
            let what = match &ident {
                Some(i) => format!("{i} nicht gefunden"),
                None => "kein bestehender Eintrag gefunden".into(),
            };
            if lacking.is_empty() {
                row.warnings.push(format!("{what}: wird neu angelegt"));
            } else {
                let labels: Vec<&str> = lacking.iter().map(|f| f.label.as_str()).collect();
                row.errors.push(format!("{what}; für einen neuen Eintrag fehlt: {}", labels.join(", ")));
                for f in lacking {
                    row.flag(&f.name);
                }
            }
        }
        if let Some(id) = &target {
            if !touched.insert(id.clone()) {
                row.errors.push("überschreibt denselben Eintrag wie eine Zeile davor: übersprungen".into());
                target = None;
            } else {
                row.update = true;
                row.warnings.push("gibt es schon: wird überschrieben (leere Zellen ändern nichts)".into());
                row.flag(key_field);
            }
        }

        // The same rules as the forms: save it (the transaction decides whether it stays). Refused: again with
        // the required fields alone, so the row still comes in.
        if row.errors.is_empty() {
            let save = |patch: &Map<String, Value>| match args.kind.as_str() {
                "clients" => client::save(ctx, target.as_deref(), patch),
                "invoices" => match target.as_deref() {
                    // An invoice from an earlier import takes the new values (store schema 2, `reimport`).
                    Some(id) => invoice_rec::reimport(ctx, id, patch),
                    None => invoice_rec::save(ctx, None, patch),
                },
                _ => session::save(ctx, target.as_deref(), patch),
            };
            // A refusal that names a column ("Geburtsdatum: …"): that value is left out and the rest tried again.
            let mut saved = save(&patch);
            for _ in 0..patch.len() {
                let Err(e) = &saved else { break };
                let Some(name) = refused_field(&e.message).filter(|n| patch.contains_key(*n) && !minimal.contains(n)) else { break };
                row.warnings.push(format!("{} – weggelassen", e.message.trim_end_matches('.')));
                row.flag(name);
                patch.remove(name);
                saved = save(&patch);
            }
            let saved = match saved {
                Ok(record) => Ok(record),
                Err(full) if target.is_some() => Err(full),
                Err(full) => {
                    let reduced: Map<String, Value> = patch.iter().filter(|(k, _)| minimal.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
                    match save(&reduced) {
                        Ok(record) => {
                            row.warnings.push(format!("{} – nur die Pflichtfelder übernommen", full.message));
                            for name in patch.keys().filter(|k| !minimal.contains(&k.as_str())) {
                                row.flag(name);
                            }
                            Ok(record)
                        }
                        Err(_) => Err(full),
                    }
                }
            };
            match saved {
                Err(e) => row.errors.push(e.message),
                Ok(record) => {
                    if let Some(fin) = finals.pop().flatten() {
                        // Final like "Ohne E-Mail abschließen", but with the old number and no stored PDF.
                        let id = record.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                        let _: Invoice = invoice_rec::load_invoice(ctx, &id)?;
                        ctx.store.write(INVOICE, &id, fin)?;
                    }
                }
            }
        }
        finals.clear();
        if row.errors.is_empty() {
            preview.ok += 1;
            preview.updated += usize::from(row.update);
        } else {
            preview.failed += 1;
        }
        preview.rows.push(row);
    }
    Ok(preview)
}

impl Core {
    /// Parses and checks, writes nothing.
    pub(crate) fn import_preview(&self, args: &ImportArgs) -> Result<Value> {
        Ok(serde_json::to_value(self.dry_run(|ctx| check(ctx, args))?)?)
    }

    /// Checks again and imports every row that can be taken over, in one transaction.
    pub(crate) fn import_run(&self, args: &ImportArgs) -> Result<Value> {
        self.write(|ctx| {
            let preview = check(ctx, args)?;
            if let Some(problem) = preview.problems.first() {
                return invalid(problem.clone());
            }
            if !preview.importable() {
                return invalid("Nichts zu importieren: keine Zeile lässt sich übernehmen. Bitte die Vorschau prüfen.");
            }
            Ok(json!({"created": preview.ok - preview.updated, "updated": preview.updated, "skipped": preview.failed, "truncated": preview.truncated}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_from_csv_and_excel_paste() {
        let (h, rows, cut) = parse_table("\u{feff}Nachname;Vorname;Notiz\r\nMuster;Nina;\"Zeile 1\nZeile 2; mit \"\"Zitat\"\"\"\r\n\r\nBeispiel;Paul\r\n");
        assert_eq!(h, ["Nachname", "Vorname", "Notiz"]);
        let rows: Vec<(usize, Vec<&str>)> = rows.iter().map(|(n, r)| (*n, r.iter().map(String::as_str).collect())).collect();
        assert_eq!(rows, vec![(2, vec!["Muster", "Nina", "Zeile 1\nZeile 2; mit \"Zitat\""]), (5, vec!["Beispiel", "Paul", ""])]);
        assert!(!cut);
        let (h, rows, _) = parse_table("Nachname\tVorname\tE-Mail\nProbe\tKim\tkim@example.at\n");
        assert_eq!((h.len(), rows[0].1[2].as_str()), (3, "kim@example.at"));
        let (h, rows, _) = parse_table("a,b\n1,\"2,5\"\n");
        assert_eq!((h, rows), (vec!["a".to_string(), "b".to_string()], vec![(2, vec!["1".to_string(), "2,5".to_string()])]));
        assert_eq!(parse_table("  \n \n"), (vec![], vec![], false));
        let many = format!("x\n{}", "1\n".repeat(MAX_ROWS + 3));
        let (_, rows, cut) = parse_table(&many);
        assert_eq!((rows.len(), cut), (MAX_ROWS, true));
    }

    #[test]
    fn headers_are_mapped_by_name_and_alias() {
        let fields = client_fields();
        let header: Vec<String> = ["Familienname", "Vorname", "E-Mail-Adresse", "Geb.dat.", "Honorar", "Unbekannt", "Name"].map(String::from).to_vec();
        assert_eq!(
            auto_mapping(&header, &fields),
            vec![Some("last_name".into()), Some("first_name".into()), Some("email".into()), Some("birth_date".into()), Some("fee".into()), None, None],
            "each field once: the second name column stays unmapped"
        );
        assert_eq!(norm(" Straße/Ort "), "strasseort");
    }

    #[test]
    fn values_are_converted() {
        assert_eq!(as_date("05.03.1983").as_deref(), Some("1983-03-05"));
        assert_eq!(as_date("5.3.83").as_deref(), Some("1983-03-05"));
        assert_eq!(as_date("1.2.05").as_deref(), Some("2005-02-01"));
        assert_eq!(as_date("1983-03-05 00:00:00").as_deref(), Some("1983-03-05"));
        assert_eq!(as_date("05/03/1983").as_deref(), Some("1983-03-05"));
        assert_eq!(as_date("31.02.2026"), None);
        assert_eq!(as_date("März 2026"), None);
        assert_eq!(as_money("1.234,56 €"), Some(Money(123_456)));
        assert_eq!(as_money("€ 90"), Some(Money(9000)));
        assert_eq!(as_money("90.5"), Some(Money(9050)));
        assert_eq!(as_money("zehn"), None);
        assert!(as_bool("X") && as_bool("ja") && !as_bool("nein") && !as_bool(""));
        assert_eq!((as_gender("Frau"), as_gender("m"), as_gender("divers"), as_gender("Dr.")), (Some("F"), Some("M"), Some("N"), None));
        let minutes = def("minutes", "Dauer", &[], false, Kind::Int);
        assert_eq!(convert(&minutes, "50"), Ok(Some(json!(50))));
        assert!(convert(&minutes, "50,5").is_err());
        assert_eq!(convert(&minutes, ""), Ok(None));
        let units = def("units", "Einheiten", &[], false, Kind::Units);
        assert_eq!(convert(&units, "1,5"), Ok(Some(json!(1.5))));
        assert_eq!(convert(&units, "1.5"), Ok(Some(json!(1.5))));
        assert_eq!(convert(&units, "1,25"), Ok(Some(json!(1.25))));
        assert_eq!(convert(&units, "2"), Ok(Some(json!(2))));
        assert!(convert(&units, "1,255").is_err() && convert(&units, "zwei").is_err());
    }
}
