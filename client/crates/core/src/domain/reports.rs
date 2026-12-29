//! Reports, templates, Status psychicus, test procedures, insurer applications, approved quotas & blank forms.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};

use super::client::clean_icd;
use super::{
    load, new_id, out, patched, store_diff, Ctx, APPROVED_QUOTA, CLIENT, INSURANCE_APPLICATION, INSURER_FORM, REPORT, REPORT_TEMPLATE,
    SESSION, STATUS_CATEGORY, STATUS_FINDING, TEST_CATALOG_ENTRY, TEST_RESULT,
};
use crate::blobs::{self, Local};
use crate::db::{meta_get, meta_set};
use crate::error::{fail, invalid, not_found, Result};
use crate::util::{is_date, now_iso, sort_key, today};

const SEEDED_KEY: &str = "seeded_reports";

fn null_as_empty<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

// ---- Default seeds (verbatim from Django app/praxis/models.py) ----------------------------------------------

pub(crate) const DEFAULT_REPORT_TEMPLATES: [(&str, &str, &str, &str); 6] = [
    (
        "ZB",
        "Zeitbestätigung",
        "Zeitbestätigung",
        "Hiermit wird bestätigt, dass ${anredename}, geboren am ${geburtsdatum}, am ${termin_datum} von ${termin_von} bis ${termin_bis} Uhr einen Termin in meiner Praxis wahrgenommen hat.\n\nDiese Bestätigung dient zur Vorlage bei Arbeitgeber:in oder Schule.\n\n${ort_datum}",
    ),
    (
        "BB",
        "Behandlungsbestätigung",
        "Behandlungsbestätigung",
        "Hiermit wird bestätigt, dass ${anredename}, geboren am ${geburtsdatum}, seit ${beginn} bei mir in psychotherapeutischer Behandlung steht.\n\nIm Zeitraum ${zeitraum} haben ${sitzungen_zeitraum} Sitzungen stattgefunden:\n${sitzungsliste}\n\nDiese Bestätigung wird auf eigenen Wunsch ausgestellt.\n\n${ort_datum}",
    ),
    (
        "BF",
        "Befundbericht",
        "Psychotherapeutischer Befundbericht",
        "<b>Betrifft:</b> ${name}, geboren am ${geburtsdatum}, SVNR ${svnr}\n\n<b>Behandlung</b>\n${g:Herr|Frau|} ${nachname} steht seit ${beginn} bei mir in Behandlung (${methode}). Bisher haben ${sitzungen} Sitzungen stattgefunden, die letzte am ${letzte_sitzung}.\n\n<b>Diagnose(n) nach ICD-10</b>\n${diagnosen}\n\n<b>Anlass und Vorgeschichte</b>\n\n\n<b>Psychopathologischer Befund</b>\n${status}\n\n<b>Verlauf</b>\n\n\n<b>Einschätzung und Empfehlung</b>\n\n\n${ort_datum}",
    ),
    (
        "SP",
        "Psychopathologischer Befund",
        "Psychopathologischer Befund (Status psychicus)",
        "<b>Betrifft:</b> ${name}, geboren am ${geburtsdatum}\n\nBefund vom ${status_datum}:\n\n${status}\n\n${ort_datum}",
    ),
    (
        "TB",
        "Testbericht",
        "Klinisch-psychologischer Befund",
        "<b>Betrifft:</b> ${name}, geboren am ${geburtsdatum}, SVNR ${svnr}\n\n<b>Fragestellung</b>\n\n\n<b>Durchgeführte Verfahren</b>\n${testliste}\n\n<b>Ergebnisse</b>\n${testergebnisse}\n\n<b>Diagnose(n) nach ICD-10</b>\n${diagnosen}\n\n<b>Zusammenfassung und Empfehlung</b>\n\n\n${ort_datum}",
    ),
    (
        "BR",
        "Brief",
        "",
        "${anrede},\n\n\n\nMit freundlichen Grüßen",
    ),
];

pub(crate) const DEFAULT_STATUS_CATEGORIES: [(&str, &[&str]); 14] = [
    (
        "Äußeres Erscheinungsbild und Kontakt",
        &[
            "gepflegt",
            "altersentsprechend",
            "ungepflegt",
            "im Kontakt freundlich und zugewandt",
            "kooperativ",
            "zurückhaltend",
            "misstrauisch",
            "distanzgemindert",
        ],
    ),
    (
        "Bewusstsein",
        &["wach und bewusstseinsklar", "benommen", "somnolent", "Bewusstseinstrübung", "Bewusstseinseinengung"],
    ),
    (
        "Orientierung",
        &[
            "zeitlich, örtlich, situativ und zur Person voll orientiert",
            "zeitlich unscharf orientiert",
            "örtlich nicht orientiert",
            "situativ nicht orientiert",
            "zur Person nicht orientiert",
        ],
    ),
    (
        "Aufmerksamkeit und Gedächtnis",
        &[
            "Aufmerksamkeit und Konzentration unauffällig",
            "Konzentration vermindert",
            "Auffassung erschwert",
            "Merkfähigkeit vermindert",
            "Gedächtnis unauffällig",
            "Gedächtnislücken",
            "Konfabulationen",
        ],
    ),
    (
        "Formales Denken",
        &[
            "geordnet und zielgerichtet",
            "verlangsamt",
            "gehemmt",
            "umständlich",
            "eingeengt",
            "Grübeln",
            "Gedankendrängen",
            "ideenflüchtig",
            "Gedankenabreißen",
            "inkohärent",
            "Perseverationen",
        ],
    ),
    (
        "Befürchtungen und Zwänge",
        &[
            "keine Phobien oder Zwänge",
            "hypochondrische Befürchtungen",
            "Phobien",
            "Zwangsgedanken",
            "Zwangsimpulse",
            "Zwangshandlungen",
        ],
    ),
    (
        "Inhaltliches Denken",
        &[
            "kein Hinweis auf wahnhaftes Erleben",
            "Wahnstimmung",
            "Wahnwahrnehmung",
            "Wahneinfall",
            "Beziehungswahn",
            "Beeinträchtigungs- oder Verfolgungswahn",
            "Schuldwahn",
            "Verarmungswahn",
            "Größenwahn",
            "überwertige Ideen",
        ],
    ),
    (
        "Wahrnehmung",
        &[
            "kein Hinweis auf Sinnestäuschungen",
            "Illusionen",
            "Stimmenhören",
            "andere akustische Halluzinationen",
            "optische Halluzinationen",
            "Körperhalluzinationen",
            "Geruchs- oder Geschmackshalluzinationen",
        ],
    ),
    (
        "Ich-Störungen",
        &[
            "keine Ich-Störungen",
            "Derealisation",
            "Depersonalisation",
            "Gedankenausbreitung",
            "Gedankenentzug",
            "Gedankeneingebung",
            "Fremdbeeinflussungserleben",
        ],
    ),
    (
        "Affektivität",
        &[
            "Stimmung ausgeglichen",
            "affektiv schwingungsfähig",
            "Stimmung gedrückt",
            "hoffnungslos",
            "ängstlich",
            "innerlich unruhig",
            "dysphorisch-gereizt",
            "euphorisch",
            "affektarm",
            "affektlabil",
            "Schwingungsfähigkeit vermindert",
            "Gefühl der Gefühllosigkeit",
            "Insuffizienzgefühle",
            "Schuldgefühle",
            "ambivalent",
        ],
    ),
    (
        "Antrieb und Psychomotorik",
        &[
            "Antrieb unauffällig",
            "antriebsarm",
            "antriebsgehemmt",
            "antriebsgesteigert",
            "motorisch unruhig",
            "psychomotorisch verlangsamt",
            "logorrhoisch",
            "mutistisch",
        ],
    ),
    (
        "Schlaf und vegetative Funktionen",
        &[
            "Schlaf unauffällig",
            "Einschlafstörungen",
            "Durchschlafstörungen",
            "Früherwachen",
            "Morgentief",
            "Appetit vermindert",
            "Appetit gesteigert",
            "Libido vermindert",
        ],
    ),
    (
        "Krankheitseinsicht und Behandlungsbereitschaft",
        &[
            "Krankheitseinsicht vorhanden",
            "Krankheitseinsicht eingeschränkt",
            "Behandlungsbereitschaft vorhanden",
            "Behandlungsbereitschaft ambivalent",
        ],
    ),
    (
        "Suizidalität",
        &[
            "kein Hinweis auf akute Suizidalität",
            "von Suizidalität glaubhaft distanziert",
            "passive Todeswünsche",
            "Suizidgedanken ohne konkrete Pläne",
            "konkrete Suizidpläne",
            "Suizidversuch in der Vorgeschichte",
            "selbstverletzendes Verhalten",
            "absprachefähig",
            "kein Hinweis auf Fremdgefährdung",
        ],
    ),
];

pub(crate) const DEFAULT_TEST_CATALOGUE: [&str; 38] = [
    "BDI-II (Beck-Depressions-Inventar)",
    "BAI (Beck-Angst-Inventar)",
    "HADS-D (Hospital Anxiety and Depression Scale)",
    "PHQ-9 (Gesundheitsfragebogen für Patienten)",
    "GAD-7 (Generalisierte Angststörung)",
    "STAI (State-Trait-Angstinventar)",
    "SCL-90-S (Symptom-Checkliste)",
    "BSI (Brief Symptom Inventory)",
    "IES-R (Impact of Event Scale)",
    "PCL-5 (PTSD Checklist)",
    "Y-BOCS (Yale-Brown Obsessive Compulsive Scale)",
    "SKID-5-CV (Strukturiertes Klinisches Interview)",
    "SKID-5-PD (Persönlichkeitsstörungen)",
    "DIPS (Diagnostisches Interview bei psychischen Störungen)",
    "MMPI-2",
    "FPI-R (Freiburger Persönlichkeitsinventar)",
    "NEO-FFI",
    "PSSI (Persönlichkeits-Stil- und Störungs-Inventar)",
    "WAIS-IV (Wechsler Adult Intelligence Scale)",
    "WISC-V (Wechsler Intelligence Scale for Children)",
    "CFT 20-R (Grundintelligenztest)",
    "SPM (Standard Progressive Matrices)",
    "WMS-IV (Wechsler Memory Scale)",
    "VLMT (Verbaler Lern- und Merkfähigkeitstest)",
    "d2-R (Aufmerksamkeits- und Konzentrationstest)",
    "TAP (Testbatterie zur Aufmerksamkeitsprüfung)",
    "TMT (Trail Making Test)",
    "CERAD-Plus",
    "MMST (Mini-Mental-Status-Test)",
    "MoCA (Montreal Cognitive Assessment)",
    "DemTect",
    "CBCL/6-18R (Child Behavior Checklist)",
    "YSR (Youth Self-Report)",
    "SDQ (Strengths and Difficulties Questionnaire)",
    "DISYPS-III",
    "CAARS (Conners Skalen für Erwachsene)",
    "HASE (Homburger ADHS-Skalen für Erwachsene)",
    "ADOS-2",
];

fn client_names(ctx: &Ctx) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for (id, f) in ctx.store.list(CLIENT)? {
        let last = f.get("last_name").and_then(Value::as_str).unwrap_or("");
        let first = f.get("first_name").and_then(Value::as_str).unwrap_or("");
        map.insert(id, format!("{last} {first}").trim().to_string());
    }
    Ok(map)
}

pub(crate) fn report_kind_label(kind: &str) -> &'static str {
    match kind {
        "ZB" => "Zeitbestätigung (Arbeitgeber:in / Schule)",
        "BB" => "Behandlungsbestätigung",
        "BF" => "Befund / Bericht",
        "SP" => "Psychopathologischer Befund",
        "TB" => "Testbericht",
        _ => "Freier Brief",
    }
}

fn valid_report_kind(kind: &str) -> bool {
    matches!(kind, "ZB" | "BB" | "BF" | "SP" | "TB" | "BR")
}

// ---- ReportTemplate -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ReportTemplate {
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) position: u32,
}

impl Default for ReportTemplate {
    fn default() -> Self {
        Self { kind: "BR".into(), name: String::new(), title: String::new(), body: String::new(), position: 1 }
    }
}

pub(crate) fn templates(ctx: &Ctx) -> Result<Vec<(String, ReportTemplate)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(REPORT_TEMPLATE)? {
        all.push((id, load::<ReportTemplate>(f)?));
    }
    all.sort_by(|a, b| (a.1.position, &a.0).cmp(&(b.1.position, &b.0)));
    Ok(all)
}

fn out_template(id: &str, t: &ReportTemplate) -> Result<Map<String, Value>> {
    let mut map = out(id, t)?;
    map.insert("kind_label".into(), json!(report_kind_label(&t.kind)));
    Ok(map)
}

pub(crate) fn list_templates(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    templates(ctx)?.iter().map(|(id, t)| out_template(id, t)).collect()
}

pub(crate) fn load_template(ctx: &Ctx, id: &str) -> Result<ReportTemplate> {
    load(ctx.store.get(REPORT_TEMPLATE, id)?.ok_or_else(|| not_found("Diese Berichtsvorlage gibt es nicht (mehr)."))?)
}

pub(crate) fn get_template(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    out_template(id, &load_template(ctx, id)?)
}

pub(crate) fn save_template(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(REPORT_TEMPLATE, id)?.ok_or_else(|| not_found("Diese Berichtsvorlage gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = templates(ctx)?;
    let base = match &stored {
        Some(f) => load(f.clone())?,
        None => ReportTemplate { position: all.len() as u32 + 1, ..ReportTemplate::default() },
    };
    let mut next: ReportTemplate = patched(&base, patch, &[])?;
    next.kind = next.kind.trim().to_string();
    next.name = next.name.trim().to_string();
    next.title = next.title.trim().to_string();
    next.body = next.body.replace("\r\n", "\n").trim_end().to_string();
    if !valid_report_kind(&next.kind) {
        return invalid("Art: bitte eine gültige Berichtsart wählen (ZB, BB, BF, SP, TB oder BR).");
    }
    if next.name.is_empty() {
        return invalid("Der Name der Vorlage fehlt.");
    }
    if next.name.chars().count() > 100 {
        return invalid("Name der Vorlage: höchstens 100 Zeichen.");
    }
    if next.title.chars().count() > 200 {
        return invalid("Titel des Dokuments: höchstens 200 Zeichen.");
    }
    if next.body.trim().is_empty() {
        return invalid("Der Text der Vorlage fehlt.");
    }
    if next.body.chars().count() > 50_000 {
        return invalid("Text: höchstens 50000 Zeichen.");
    }
    crate::reports::validate_template(&next.kind, &[&next.title, &next.body])?;

    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, REPORT_TEMPLATE, &id, stored.as_ref(), &next)?;
    out_template(&id, &next)
}

pub(crate) fn remove_template(ctx: &Ctx, id: &str) -> Result<()> {
    load_template(ctx, id)?;
    ctx.store.delete(REPORT_TEMPLATE, id)
}

// ---- Report -------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Report {
    pub(crate) client_id: String,
    pub(crate) template_id: Option<String>,
    pub(crate) kind: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) title: String,
    pub(crate) date: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) recipient: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) body: String,
    /// Stored blob reference (with key) of the finalized PDF; hidden from UI.
    pub(crate) pdf: Value,
    pub(crate) finalized_at: Option<String>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

impl Default for Report {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            template_id: None,
            kind: "BR".into(),
            title: String::new(),
            date: String::new(),
            recipient: String::new(),
            body: String::new(),
            pdf: Value::Null,
            finalized_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }
}

impl Report {
    pub(crate) fn label(&self) -> String {
        if !self.title.trim().is_empty() {
            self.title.trim().to_string()
        } else {
            report_kind_label(&self.kind).to_string()
        }
    }

    pub(crate) fn is_final(&self) -> bool {
        self.finalized_at.is_some()
    }
}

pub(crate) fn load_report(ctx: &Ctx, id: &str) -> Result<Report> {
    load(ctx.store.get(REPORT, id)?.ok_or_else(|| not_found("Dieses Dokument gibt es nicht (mehr)."))?)
}

pub(crate) fn out_report(id: &str, r: &Report, clients: &BTreeMap<String, String>) -> Result<Map<String, Value>> {
    let mut map = out(id, r)?;
    map.remove("pdf");
    map.insert("locked".into(), json!(r.is_final()));
    map.insert("has_pdf".into(), json!(!r.pdf.is_null()));
    map.insert("kind_label".into(), json!(report_kind_label(&r.kind)));
    map.insert("label".into(), json!(r.label()));
    map.insert("client_name".into(), json!(clients.get(&r.client_id).cloned().unwrap_or_default()));
    Ok(map)
}

pub(crate) fn list_reports(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let clients = client_names(ctx)?;
    let rows = match client_id {
        Some(cid) => ctx.store.list_of_client(REPORT, cid)?,
        None => ctx.store.list(REPORT)?,
    };
    let mut all: Vec<(String, Report)> = rows.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by(|a, b| (&b.1.date, &b.1.created_at, &b.0).cmp(&(&a.1.date, &a.1.created_at, &a.0)));
    all.iter().map(|(id, r)| out_report(id, r, &clients)).collect()
}

pub(crate) fn get_report(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let clients = client_names(ctx)?;
    out_report(id, &load_report(ctx, id)?, &clients)
}

pub(crate) fn save_report(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(REPORT, id)?.ok_or_else(|| not_found("Dieses Dokument gibt es nicht (mehr)."))?),
        None => None,
    };
    let now = now_iso();
    let base: Report = match &stored {
        Some(f) => {
            let r: Report = load(f.clone())?;
            if r.is_final() {
                return fail("finalized", "Ein abgeschlossenes Dokument kann nicht mehr geändert werden.");
            }
            r
        }
        None => Report { date: today(), created_at: now.clone(), updated_at: now.clone(), ..Report::default() },
    };
    let mut next: Report = patched(&base, patch, &["pdf", "finalized_at", "created_at", "updated_at"])?;
    next.kind = next.kind.trim().to_string();
    next.title = next.title.trim().to_string();
    next.date = next.date.trim().to_string();
    next.recipient = next.recipient.replace("\r\n", "\n").trim_end().to_string();
    next.body = next.body.replace("\r\n", "\n").trim_end().to_string();
    next.template_id = next.template_id.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    if stored.is_some() && next.client_id != base.client_id {
        return invalid("Das Dokument gehört zu einer anderen Person und lässt sich nicht verschieben.");
    }
    if ctx.store.get(CLIENT, &next.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if !valid_report_kind(&next.kind) {
        return invalid("Art: bitte eine gültige Berichtsart wählen.");
    }
    if !is_date(&next.date) {
        return invalid("Datum: bitte ein gültiges Datum eingeben.");
    }
    if next.title.chars().count() > 200 {
        return invalid("Titel: höchstens 200 Zeichen.");
    }
    if next.recipient.chars().count() > 2000 {
        return invalid("Empfänger:in: höchstens 2000 Zeichen.");
    }
    if next.body.chars().count() > 100_000 {
        return invalid("Text: höchstens 100000 Zeichen.");
    }
    if let Some(tid) = &next.template_id {
        if ctx.store.get(REPORT_TEMPLATE, tid)?.is_none() {
            next.template_id = None;
        }
    }
    next.updated_at = now;
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, REPORT, &id, stored.as_ref(), &next)?;
    let clients = client_names(ctx)?;
    out_report(&id, &next, &clients)
}

pub(crate) fn remove_report(ctx: &Ctx, id: &str) -> Result<()> {
    let r = load_report(ctx, id)?;
    if r.is_final() {
        return fail("finalized", "Ein abgeschlossenes Dokument kann nicht gelöscht werden.");
    }
    ctx.store.delete(REPORT, id)
}

// ---- StatusCategory & StatusFinding -------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StatusCategory {
    pub(crate) name: String,
    pub(crate) phrases: Vec<String>,
    pub(crate) position: u32,
}

pub(crate) fn status_categories(ctx: &Ctx) -> Result<Vec<(String, StatusCategory)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(STATUS_CATEGORY)? {
        all.push((id, load::<StatusCategory>(f)?));
    }
    all.sort_by(|a, b| (a.1.position, &a.0).cmp(&(b.1.position, &b.0)));
    Ok(all)
}

pub(crate) fn list_status_categories(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    status_categories(ctx)?.iter().map(|(id, c)| out(id, c)).collect()
}

pub(crate) fn get_status_category(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let cat: StatusCategory = load(ctx.store.get(STATUS_CATEGORY, id)?.ok_or_else(|| not_found("Diese Befundkategorie gibt es nicht (mehr)."))?)?;
    out(id, &cat)
}

pub(crate) fn save_status_category(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(STATUS_CATEGORY, id)?.ok_or_else(|| not_found("Diese Befundkategorie gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = status_categories(ctx)?;
    let base = match &stored {
        Some(f) => load(f.clone())?,
        None => StatusCategory { position: all.len() as u32 + 1, ..StatusCategory::default() },
    };
    let mut next: StatusCategory = patched(&base, patch, &[])?;
    next.name = next.name.trim().to_string();
    if next.name.is_empty() {
        return invalid("Der Name der Befundkategorie fehlt.");
    }
    if next.name.chars().count() > 100 {
        return invalid("Kategorie: höchstens 100 Zeichen.");
    }
    let mut cleaned = Vec::new();
    for p in next.phrases {
        let p = p.trim().to_string();
        if !p.is_empty() && !cleaned.contains(&p) {
            cleaned.push(p);
        }
    }
    next.phrases = cleaned;
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, STATUS_CATEGORY, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_status_category(ctx: &Ctx, id: &str) -> Result<()> {
    ctx.store.get(STATUS_CATEGORY, id)?.ok_or_else(|| not_found("Diese Befundkategorie gibt es nicht (mehr)."))?;
    ctx.store.delete(STATUS_CATEGORY, id)
}

/// Composes Status psychicus text from `{category: [phrases]}` in category `position` order plus extra keys.
pub(crate) fn compose_status(ctx: &Ctx, selections: &BTreeMap<String, Vec<String>>) -> Result<String> {
    let cats = status_categories(ctx)?;
    let mut lines: Vec<String> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    let mut emit = |name: &str, phrases: &[String]| {
        let clean: Vec<&str> = phrases
            .iter()
            .map(|p| p.trim().trim_end_matches('.').trim())
            .filter(|p| !p.is_empty())
            .collect();
        if !clean.is_empty() {
            lines.push(format!("{name}: {}.", clean.join(", ")));
        }
    };

    for (_, cat) in &cats {
        if let Some(phrases) = selections.get(&cat.name) {
            emit(&cat.name, phrases);
            seen.insert(cat.name.clone());
        }
    }
    for (name, phrases) in selections {
        if !seen.contains(name) {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                emit(trimmed, phrases);
            }
        }
    }
    Ok(lines.join("\n"))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StatusFinding {
    pub(crate) client_id: String,
    pub(crate) session_id: Option<String>,
    pub(crate) date: String,
    pub(crate) selections: BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) text: String,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

pub(crate) fn load_status_finding(ctx: &Ctx, id: &str) -> Result<StatusFinding> {
    load(ctx.store.get(STATUS_FINDING, id)?.ok_or_else(|| not_found("Dieser Status psychicus ist nicht (mehr) vorhanden."))?)
}

pub(crate) fn list_status_findings(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let rows = match client_id {
        Some(cid) => ctx.store.list_of_client(STATUS_FINDING, cid)?,
        None => ctx.store.list(STATUS_FINDING)?,
    };
    let mut all: Vec<(String, StatusFinding)> = rows.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by(|a, b| (&b.1.date, &b.1.created_at, &b.0).cmp(&(&a.1.date, &a.1.created_at, &a.0)));
    all.iter().map(|(id, sf)| out(id, sf)).collect()
}

pub(crate) fn get_status_finding(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    out(id, &load_status_finding(ctx, id)?)
}

pub(crate) fn save_status_finding(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(STATUS_FINDING, id)?.ok_or_else(|| not_found("Dieser Status psychicus ist nicht (mehr) vorhanden."))?),
        None => None,
    };
    let now = now_iso();
    let base: StatusFinding = match &stored {
        Some(f) => load(f.clone())?,
        None => StatusFinding { date: today(), created_at: now.clone(), updated_at: now.clone(), ..StatusFinding::default() },
    };
    let mut next: StatusFinding = patched(&base, patch, &["created_at", "updated_at"])?;
    next.date = next.date.trim().to_string();
    next.text = next.text.replace("\r\n", "\n").trim_end().to_string();
    next.session_id = next.session_id.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    if stored.is_some() && next.client_id != base.client_id {
        return invalid("Der Befund gehört zu einer anderen Person und lässt sich nicht verschieben.");
    }
    if ctx.store.get(CLIENT, &next.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if !is_date(&next.date) {
        return invalid("Datum: bitte ein gültiges Datum eingeben.");
    }
    if let Some(sid) = &next.session_id {
        match ctx.store.get(SESSION, sid)? {
            Some(sf) if sf.get("client_id").and_then(Value::as_str) == Some(next.client_id.as_str()) => {}
            Some(_) => return invalid("Die gewählte Sitzung gehört zu einer anderen Person."),
            None => next.session_id = None,
        }
    }
    let mut clean_sel = BTreeMap::new();
    for (k, phrases) in next.selections {
        let key = k.trim().to_string();
        if key.is_empty() {
            continue;
        }
        let clean: Vec<String> = phrases.into_iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
        if !clean.is_empty() {
            clean_sel.insert(key, clean);
        }
    }
    next.selections = clean_sel;
    if next.text.trim().is_empty() && !next.selections.is_empty() {
        next.text = compose_status(ctx, &next.selections)?;
    }
    if next.text.chars().count() > 50_000 {
        return invalid("Befundtext: höchstens 50000 Zeichen.");
    }
    next.updated_at = now;
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, STATUS_FINDING, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_status_finding(ctx: &Ctx, id: &str) -> Result<()> {
    load_status_finding(ctx, id)?;
    ctx.store.delete(STATUS_FINDING, id)
}

// ---- TestCatalogEntry & TestResult --------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TestCatalogEntry {
    pub(crate) name: String,
    pub(crate) position: u32,
}

pub(crate) fn test_catalogue(ctx: &Ctx) -> Result<Vec<(String, TestCatalogEntry)>> {
    let mut all = Vec::new();
    for (id, f) in ctx.store.list(TEST_CATALOG_ENTRY)? {
        all.push((id, load::<TestCatalogEntry>(f)?));
    }
    all.sort_by(|a, b| (a.1.position, &a.0).cmp(&(b.1.position, &b.0)));
    Ok(all)
}

pub(crate) fn list_test_catalogue(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    test_catalogue(ctx)?.iter().map(|(id, e)| out(id, e)).collect()
}

pub(crate) fn get_test_catalog_entry(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let entry: TestCatalogEntry = load(ctx.store.get(TEST_CATALOG_ENTRY, id)?.ok_or_else(|| not_found("Dieses Testverfahren gibt es nicht (mehr)."))?)?;
    out(id, &entry)
}

pub(crate) fn save_test_catalog_entry(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(TEST_CATALOG_ENTRY, id)?.ok_or_else(|| not_found("Dieses Testverfahren gibt es nicht (mehr)."))?),
        None => None,
    };
    let all = test_catalogue(ctx)?;
    let base = match &stored {
        Some(f) => load(f.clone())?,
        None => TestCatalogEntry { position: all.len() as u32 + 1, ..TestCatalogEntry::default() },
    };
    let mut next: TestCatalogEntry = patched(&base, patch, &[])?;
    next.name = next.name.trim().to_string();
    if next.name.is_empty() {
        return invalid("Der Name des Testverfahrens fehlt.");
    }
    if next.name.chars().count() > 150 {
        return invalid("Testverfahren: höchstens 150 Zeichen.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, TEST_CATALOG_ENTRY, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_test_catalog_entry(ctx: &Ctx, id: &str) -> Result<()> {
    ctx.store.get(TEST_CATALOG_ENTRY, id)?.ok_or_else(|| not_found("Dieses Testverfahren gibt es nicht (mehr)."))?;
    ctx.store.delete(TEST_CATALOG_ENTRY, id)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TestResult {
    pub(crate) client_id: String,
    pub(crate) name: String,
    pub(crate) date: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) scores: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) interpretation: String,
    pub(crate) created_at: String,
}

impl TestResult {
    pub(crate) fn score_rows(&self) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        for line in self.scores.replace("\r\n", "\n").lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some((k, v)) = line.split_once(':') {
                rows.push((k.trim().to_string(), v.trim().to_string()));
            } else {
                rows.push((String::new(), line.to_string()));
            }
        }
        rows
    }
}

pub(crate) fn load_test_result(ctx: &Ctx, id: &str) -> Result<TestResult> {
    load(ctx.store.get(TEST_RESULT, id)?.ok_or_else(|| not_found("Dieses Testergebnis gibt es nicht (mehr)."))?)
}

pub(crate) fn list_test_results(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let rows = match client_id {
        Some(cid) => ctx.store.list_of_client(TEST_RESULT, cid)?,
        None => ctx.store.list(TEST_RESULT)?,
    };
    let mut all: Vec<(String, TestResult)> = rows.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by(|a, b| (&b.1.date, &b.1.created_at, &b.0).cmp(&(&a.1.date, &a.1.created_at, &a.0)));
    all.iter().map(|(id, t)| out(id, t)).collect()
}

pub(crate) fn get_test_result(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    out(id, &load_test_result(ctx, id)?)
}

pub(crate) fn save_test_result(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(TEST_RESULT, id)?.ok_or_else(|| not_found("Dieses Testergebnis gibt es nicht (mehr)."))?),
        None => None,
    };
    let base: TestResult = match &stored {
        Some(f) => load(f.clone())?,
        None => TestResult { date: today(), created_at: now_iso(), ..TestResult::default() },
    };
    let mut next: TestResult = patched(&base, patch, &["created_at"])?;
    next.name = next.name.trim().to_string();
    next.date = next.date.trim().to_string();
    next.scores = next.scores.replace("\r\n", "\n").trim_end().to_string();
    next.interpretation = next.interpretation.replace("\r\n", "\n").trim_end().to_string();

    if stored.is_some() && next.client_id != base.client_id {
        return invalid("Das Testergebnis gehört zu einer anderen Person und lässt sich nicht verschieben.");
    }
    if ctx.store.get(CLIENT, &next.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if next.name.is_empty() {
        return invalid("Bitte ein Testverfahren angeben.");
    }
    if next.name.chars().count() > 150 {
        return invalid("Testverfahren: höchstens 150 Zeichen.");
    }
    if !is_date(&next.date) {
        return invalid("Datum: bitte ein gültiges Datum eingeben.");
    }
    if next.scores.chars().count() > 10_000 {
        return invalid("Werte: höchstens 10000 Zeichen.");
    }
    if next.interpretation.chars().count() > 20_000 {
        return invalid("Interpretation: höchstens 20000 Zeichen.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, TEST_RESULT, &id, stored.as_ref(), &next)?;
    out(&id, &next)
}

pub(crate) fn remove_test_result(ctx: &Ctx, id: &str) -> Result<()> {
    load_test_result(ctx, id)?;
    ctx.store.delete(TEST_RESULT, id)
}

// ---- InsuranceApplication & ApprovedQuota -------------------------------------------------------------------

pub(crate) fn land_label(land: &str) -> &'static str {
    match land {
        "B" => "Burgenland",
        "K" => "Kärnten",
        "N" => "Niederösterreich",
        "O" => "Oberösterreich",
        "S" => "Salzburg",
        "ST" => "Steiermark",
        "T" => "Tirol",
        "V" => "Vorarlberg",
        "W" => "Wien",
        _ => "",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct InsuranceApplication {
    pub(crate) client_id: String,
    /// `"OEGK" | "SVS" | "BVAEB" | "KFA" | "X"`.
    pub(crate) insurer: String,
    /// `"B" | "K" | "N" | "O" | "S" | "ST" | "T" | "V" | "W" | ""` (required for ÖGK).
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) land: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) insurer_name: String,
    /// `"E"` (Erstantrag) | `"F"` (Folgeantrag).
    pub(crate) kind: String,
    pub(crate) requested: Option<u32>,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) period_from: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) period_to: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) diagnosis: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) note: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) submitted_on: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) approved_on: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) rejected_on: String,
    pub(crate) approved_sessions: Option<u32>,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) approved_from: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) approved_until: String,
    pub(crate) created_at: String,
}

impl Default for InsuranceApplication {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            insurer: "OEGK".into(),
            land: String::new(),
            insurer_name: String::new(),
            kind: "E".into(),
            requested: None,
            period_from: String::new(),
            period_to: String::new(),
            diagnosis: String::new(),
            note: String::new(),
            submitted_on: String::new(),
            approved_on: String::new(),
            rejected_on: String::new(),
            approved_sessions: None,
            approved_from: String::new(),
            approved_until: String::new(),
            created_at: String::new(),
        }
    }
}

impl InsuranceApplication {
    pub(crate) fn insurer_label(&self) -> String {
        if self.insurer == "OEGK" {
            let l = land_label(&self.land);
            return if l.is_empty() { "ÖGK".into() } else { format!("ÖGK {l}") };
        }
        if !self.insurer_name.trim().is_empty() {
            return self.insurer_name.trim().to_string();
        }
        match self.insurer.as_str() {
            "SVS" => "SVS".into(),
            "BVAEB" => "BVAEB".into(),
            "KFA" => "KFA".into(),
            _ => "andere Versicherung".into(),
        }
    }

    pub(crate) fn kind_label(&self) -> &'static str {
        match self.kind.as_str() {
            "F" => "Folgeantrag (Verlängerung)",
            _ => "Erstantrag",
        }
    }

    pub(crate) fn kind_short(&self) -> &'static str {
        match self.kind.as_str() {
            "F" => "Folgeantrag",
            _ => "Erstantrag",
        }
    }

    pub(crate) fn status(&self) -> &'static str {
        if !self.rejected_on.is_empty() {
            "abgelehnt"
        } else if !self.approved_on.is_empty() {
            "bewilligt"
        } else if !self.submitted_on.is_empty() {
            "eingereicht"
        } else {
            "in Vorbereitung"
        }
    }

    pub(crate) fn is_pending(&self) -> bool {
        !self.submitted_on.is_empty() && self.approved_on.is_empty() && self.rejected_on.is_empty()
    }

    pub(crate) fn approval_start(&self) -> &str {
        if !self.approved_from.is_empty() {
            &self.approved_from
        } else {
            &self.approved_on
        }
    }
}

pub(crate) fn load_application(ctx: &Ctx, id: &str) -> Result<InsuranceApplication> {
    load(ctx.store.get(INSURANCE_APPLICATION, id)?.ok_or_else(|| not_found("Dieser Kassenantrag ist nicht (mehr) vorhanden."))?)
}

fn out_application(id: &str, a: &InsuranceApplication, clients: &BTreeMap<String, String>) -> Result<Map<String, Value>> {
    let mut map = out(id, a)?;
    map.insert("status".into(), json!(a.status()));
    map.insert("is_pending".into(), json!(a.is_pending()));
    map.insert("insurer_label".into(), json!(a.insurer_label()));
    map.insert("kind_label".into(), json!(a.kind_label()));
    map.insert("client_name".into(), json!(clients.get(&a.client_id).cloned().unwrap_or_default()));
    Ok(map)
}

pub(crate) fn list_applications(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let clients = client_names(ctx)?;
    let rows = match client_id {
        Some(cid) => ctx.store.list_of_client(INSURANCE_APPLICATION, cid)?,
        None => ctx.store.list(INSURANCE_APPLICATION)?,
    };
    let mut all: Vec<(String, InsuranceApplication)> = rows.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by(|a, b| (&b.1.created_at, &b.0).cmp(&(&a.1.created_at, &a.0)));
    all.iter().map(|(id, a)| out_application(id, a, &clients)).collect()
}

pub(crate) fn get_application(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let clients = client_names(ctx)?;
    out_application(id, &load_application(ctx, id)?, &clients)
}

fn find_linked_quota(ctx: &Ctx, application_id: &str) -> Result<Option<(String, crate::store::Fields, ApprovedQuota)>> {
    for (qid, fields) in ctx.store.list(APPROVED_QUOTA)? {
        let q: ApprovedQuota = load(fields.clone())?;
        if q.application_id.as_deref() == Some(application_id) {
            return Ok(Some((qid, fields, q)));
        }
    }
    Ok(None)
}

fn sync_quota_for_application(ctx: &Ctx, app_id: &str, app: &InsuranceApplication) -> Result<()> {
    let existing = find_linked_quota(ctx, app_id)?;
    let wanted = if !app.approved_on.is_empty() && app.rejected_on.is_empty() {
        app.approved_sessions.filter(|&n| n > 0)
    } else {
        None
    };
    let Some(sessions) = wanted else {
        if let Some((qid, _, _)) = existing {
            ctx.store.delete(APPROVED_QUOTA, &qid)?;
        }
        return Ok(());
    };
    let approved_on = app.approval_start().to_string();
    let note = format!("{} {}", app.kind_label(), app.insurer_label());
    match existing {
        Some((qid, old_fields, mut q)) => {
            if q.sessions != sessions || q.approved_on != approved_on || q.note != note {
                q.sessions = sessions;
                q.approved_on = approved_on;
                q.note = note;
                store_diff(ctx, APPROVED_QUOTA, &qid, Some(&old_fields), &q)?;
            }
        }
        None => {
            let q = ApprovedQuota {
                client_id: app.client_id.clone(),
                sessions,
                approved_on,
                note,
                application_id: Some(app_id.to_string()),
                created_at: now_iso(),
            };
            store_diff(ctx, APPROVED_QUOTA, &new_id(), None, &q)?;
        }
    }
    Ok(())
}

pub(crate) fn save_application(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(INSURANCE_APPLICATION, id)?.ok_or_else(|| not_found("Dieser Kassenantrag ist nicht (mehr) vorhanden."))?),
        None => None,
    };
    let base: InsuranceApplication = match &stored {
        Some(f) => load(f.clone())?,
        None => InsuranceApplication { created_at: now_iso(), ..InsuranceApplication::default() },
    };
    let mut a: InsuranceApplication = patched(&base, patch, &["created_at"])?;
    for s in [
        &mut a.insurer,
        &mut a.land,
        &mut a.insurer_name,
        &mut a.kind,
        &mut a.period_from,
        &mut a.period_to,
        &mut a.diagnosis,
        &mut a.submitted_on,
        &mut a.approved_on,
        &mut a.rejected_on,
        &mut a.approved_from,
        &mut a.approved_until,
    ] {
        *s = s.trim().to_string();
    }
    a.note = a.note.replace("\r\n", "\n").trim_end().to_string();

    if stored.is_some() && a.client_id != base.client_id {
        return invalid("Der Antrag gehört zu einer anderen Person und lässt sich nicht verschieben.");
    }
    if ctx.store.get(CLIENT, &a.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if !matches!(a.insurer.as_str(), "OEGK" | "SVS" | "BVAEB" | "KFA" | "X") {
        return invalid("Versicherungsträger: ÖGK, SVS, BVAEB, KFA oder andere.");
    }
    if a.insurer == "OEGK" {
        if land_label(&a.land).is_empty() {
            return invalid("Bei der ÖGK bitte die Landesstelle wählen.");
        }
    } else if !a.land.is_empty() && land_label(&a.land).is_empty() {
        return invalid("Ungültige Landesstelle.");
    }
    if !matches!(a.kind.as_str(), "E" | "F") {
        return invalid("Antragsart: Erstantrag oder Folgeantrag.");
    }
    if a.insurer_name.chars().count() > 100 {
        return invalid("Name des Trägers: höchstens 100 Zeichen.");
    }
    if a.note.chars().count() > 10_000 {
        return invalid("Anmerkungen: höchstens 10000 Zeichen.");
    }
    if a.requested.is_some_and(|n| n == 0 || n > 500) {
        return invalid("Beantragte Sitzungen: 1 bis 500.");
    }
    if a.approved_sessions.is_some_and(|n| n == 0 || n > 500) {
        return invalid("Bewilligte Sitzungen: 1 bis 500.");
    }
    a.diagnosis = clean_icd(&a.diagnosis)?;
    for (label, d) in [
        ("Zeitraum von", &a.period_from),
        ("Zeitraum bis", &a.period_to),
        ("Eingereicht am", &a.submitted_on),
        ("Bewilligt am", &a.approved_on),
        ("Abgelehnt am", &a.rejected_on),
        ("Bewilligung gilt ab", &a.approved_from),
        ("Bewilligung gilt bis", &a.approved_until),
    ] {
        if !d.is_empty() && !is_date(d) {
            return invalid(format!("{label}: bitte ein gültiges Datum eingeben."));
        }
    }
    if !a.period_from.is_empty() && !a.period_to.is_empty() && a.period_to < a.period_from {
        return invalid("Das Ende des Zeitraums liegt vor dem Beginn.");
    }
    if !a.approved_on.is_empty() && !a.rejected_on.is_empty() {
        return invalid("Ein Antrag ist entweder bewilligt oder abgelehnt.");
    }
    if a.approved_on.is_empty() && (a.approved_sessions.is_some() || !a.approved_from.is_empty() || !a.approved_until.is_empty()) {
        return invalid("Bewilligungsangaben sind nur mit einem Datum bei „bewilligt am“ möglich.");
    }
    let start = a.approval_start();
    if !start.is_empty() && !a.approved_until.is_empty() && a.approved_until.as_str() < start {
        return invalid("Das Ende der Bewilligung liegt vor ihrem Beginn.");
    }

    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, INSURANCE_APPLICATION, &id, stored.as_ref(), &a)?;
    sync_quota_for_application(ctx, &id, &a)?;
    let clients = client_names(ctx)?;
    out_application(&id, &a, &clients)
}

pub(crate) fn remove_application(ctx: &Ctx, id: &str) -> Result<()> {
    load_application(ctx, id)?;
    if let Some((qid, _, _)) = find_linked_quota(ctx, id)? {
        ctx.store.delete(APPROVED_QUOTA, &qid)?;
    }
    ctx.store.delete(INSURANCE_APPLICATION, id)
}

// ---- ApprovedQuota ------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ApprovedQuota {
    pub(crate) client_id: String,
    pub(crate) sessions: u32,
    pub(crate) approved_on: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub(crate) note: String,
    pub(crate) application_id: Option<String>,
    pub(crate) created_at: String,
}

/// client_id -> total approved sessions across all quotas for that client.
pub(crate) fn quotas_by_client(ctx: &Ctx) -> Result<BTreeMap<String, u32>> {
    let mut out = BTreeMap::new();
    for (_, fields) in ctx.store.list(APPROVED_QUOTA)? {
        let q: ApprovedQuota = load(fields)?;
        if !q.client_id.is_empty() && q.sessions > 0 {
            let entry = out.entry(q.client_id).or_insert(0u32);
            *entry = entry.saturating_add(q.sessions);
        }
    }
    Ok(out)
}

pub(crate) fn load_quota(ctx: &Ctx, id: &str) -> Result<ApprovedQuota> {
    load(ctx.store.get(APPROVED_QUOTA, id)?.ok_or_else(|| not_found("Dieses Kontingent gibt es nicht (mehr)."))?)
}

pub(crate) fn list_quotas(ctx: &Ctx, client_id: Option<&str>) -> Result<Vec<Map<String, Value>>> {
    let rows = match client_id {
        Some(cid) => ctx.store.list_of_client(APPROVED_QUOTA, cid)?,
        None => ctx.store.list(APPROVED_QUOTA)?,
    };
    let mut all: Vec<(String, ApprovedQuota)> = rows.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by(|a, b| (&a.1.approved_on, &a.0).cmp(&(&b.1.approved_on, &b.0)));
    all.iter().map(|(id, q)| out(id, q)).collect()
}

pub(crate) fn get_quota(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    out(id, &load_quota(ctx, id)?)
}

pub(crate) fn save_quota(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(APPROVED_QUOTA, id)?.ok_or_else(|| not_found("Dieses Kontingent gibt es nicht (mehr)."))?),
        None => None,
    };
    let base: ApprovedQuota = match &stored {
        Some(f) => load(f.clone())?,
        None => ApprovedQuota { approved_on: today(), created_at: now_iso(), ..ApprovedQuota::default() },
    };
    let mut q: ApprovedQuota = patched(&base, patch, &["application_id", "created_at"])?;
    q.approved_on = q.approved_on.trim().to_string();
    q.note = q.note.trim().to_string();
    if stored.is_some() && q.client_id != base.client_id {
        return invalid("Das Kontingent gehört zu einer anderen Person und lässt sich nicht verschieben.");
    }
    if ctx.store.get(CLIENT, &q.client_id)?.is_none() {
        return invalid("Bitte eine Klientin / einen Klienten wählen.");
    }
    if !(1..=500).contains(&q.sessions) {
        return invalid("Bewilligte Sitzungen: 1 bis 500.");
    }
    if !is_date(&q.approved_on) {
        return invalid("Datum „bewilligt am“: bitte ein gültiges Datum eingeben.");
    }
    if q.note.chars().count() > 200 {
        return invalid("Notiz: höchstens 200 Zeichen.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, APPROVED_QUOTA, &id, stored.as_ref(), &q)?;
    out(&id, &q)
}

pub(crate) fn remove_quota(ctx: &Ctx, id: &str) -> Result<()> {
    load_quota(ctx, id)?;
    ctx.store.delete(APPROVED_QUOTA, id)
}

// ---- InsurerForm --------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct InsurerForm {
    pub(crate) title: String,
    /// Stored PDF blob ref (with key); exposed via `blobs::public_ref`.
    pub(crate) file: Value,
    pub(crate) uploaded_at: String,
}

fn out_insurer_form(id: &str, f: &InsurerForm) -> Result<Map<String, Value>> {
    let mut map = out(id, f)?;
    map.insert("file".into(), blobs::public_ref(&f.file));
    Ok(map)
}

pub(crate) fn list_insurer_forms(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let mut all: Vec<(String, InsurerForm)> =
        ctx.store.list(INSURER_FORM)?.into_iter().map(|(id, f)| Ok((id, load(f)?))).collect::<Result<_>>()?;
    all.sort_by_cached_key(|(id, f)| (sort_key(&f.title), id.clone()));
    all.iter().map(|(id, f)| out_insurer_form(id, f)).collect()
}

pub(crate) fn get_insurer_form(ctx: &Ctx, id: &str) -> Result<Map<String, Value>> {
    let f: InsurerForm = load(ctx.store.get(INSURER_FORM, id)?.ok_or_else(|| not_found("Dieses Formular gibt es nicht (mehr)."))?)?;
    out_insurer_form(id, &f)
}

fn pdf_blob_ref(ctx: &Ctx, current: &Value, wanted: &Value) -> Result<Value> {
    let Some(id) = wanted.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return invalid("Bitte eine PDF-Datei hochladen.");
    };
    if current.get("id").and_then(Value::as_str) == Some(id) {
        return Ok(current.clone());
    }
    let stored = blobs::stored_ref(ctx.conn(), id)?;
    let size = stored.get("size").and_then(Value::as_u64).unwrap_or(0) as usize;
    if size > blobs::MAX_FILE_BYTES {
        return invalid("Die Datei ist zu groß (höchstens 20 MB).");
    }
    match blobs::read(ctx.conn(), ctx.data_dir, id)? {
        Local::Here(bytes, _) => {
            if bytes.len() > blobs::MAX_FILE_BYTES {
                return invalid("Die Datei ist zu groß (höchstens 20 MB).");
            }
            if !bytes.starts_with(b"%PDF-") {
                return invalid("Bitte eine PDF-Datei hochladen.");
            }
        }
        Local::Elsewhere(_) => {
            return invalid("Die PDF-Datei wurde auf diesem Gerät nicht gefunden.");
        }
    }
    Ok(stored)
}

pub(crate) fn save_insurer_form(ctx: &Ctx, id: Option<&str>, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
    let stored = match id {
        Some(id) => Some(ctx.store.get(INSURER_FORM, id)?.ok_or_else(|| not_found("Dieses Formular gibt es nicht (mehr)."))?),
        None => None,
    };
    let base: InsurerForm = match &stored {
        Some(f) => load(f.clone())?,
        None => InsurerForm { uploaded_at: now_iso(), ..InsurerForm::default() },
    };
    let mut next: InsurerForm = patched(&base, patch, &["file", "uploaded_at"])?;
    next.title = next.title.trim().to_string();
    if next.title.is_empty() {
        return invalid("Die Bezeichnung des Formulars fehlt.");
    }
    if next.title.chars().count() > 150 {
        return invalid("Bezeichnung: höchstens 150 Zeichen.");
    }
    if let Some(wanted) = patch.get("file") {
        next.file = pdf_blob_ref(ctx, &base.file, wanted)?;
    }
    if !next.file.is_object() {
        return invalid("Bitte eine PDF-Datei hochladen.");
    }
    let id = id.map(str::to_string).unwrap_or_else(new_id);
    store_diff(ctx, INSURER_FORM, &id, stored.as_ref(), &next)?;
    out_insurer_form(&id, &next)
}

pub(crate) fn remove_insurer_form(ctx: &Ctx, id: &str) -> Result<()> {
    ctx.store.get(INSURER_FORM, id)?.ok_or_else(|| not_found("Dieses Formular gibt es nicht (mehr)."))?;
    ctx.store.delete(INSURER_FORM, id)
}

// ---- Seeding ------------------------------------------------------------------------------------------------

pub(crate) fn seed(ctx: &Ctx) -> Result<()> {
    for (i, (kind, name, title, body)) in DEFAULT_REPORT_TEMPLATES.iter().enumerate() {
        let t = ReportTemplate {
            kind: (*kind).into(),
            name: (*name).into(),
            title: (*title).into(),
            body: (*body).into(),
            position: i as u32 + 1,
        };
        store_diff(ctx, REPORT_TEMPLATE, &new_id(), None, &t)?;
    }
    for (i, (name, phrases)) in DEFAULT_STATUS_CATEGORIES.iter().enumerate() {
        let cat = StatusCategory {
            name: (*name).into(),
            phrases: phrases.iter().map(|p| (*p).to_string()).collect(),
            position: i as u32 + 1,
        };
        store_diff(ctx, STATUS_CATEGORY, &new_id(), None, &cat)?;
    }
    for (i, name) in DEFAULT_TEST_CATALOGUE.iter().enumerate() {
        let entry = TestCatalogEntry { name: (*name).into(), position: i as u32 + 1 };
        store_diff(ctx, TEST_CATALOG_ENTRY, &new_id(), None, &entry)?;
    }
    meta_set(ctx.conn(), SEEDED_KEY, "1")
}

/// Lazy one-time seeding for vaults upgrading from <= 0.4.0: runs on unlock when `seeded_reports` is missing.
pub(crate) fn ensure_seeded(ctx: &Ctx) -> Result<()> {
    if meta_get(ctx.conn(), SEEDED_KEY)?.is_some() {
        return Ok(());
    }
    if ctx.store.list(REPORT_TEMPLATE)?.is_empty() {
        for (i, (kind, name, title, body)) in DEFAULT_REPORT_TEMPLATES.iter().enumerate() {
            let t = ReportTemplate {
                kind: (*kind).into(),
                name: (*name).into(),
                title: (*title).into(),
                body: (*body).into(),
                position: i as u32 + 1,
            };
            store_diff(ctx, REPORT_TEMPLATE, &new_id(), None, &t)?;
        }
    }
    if ctx.store.list(STATUS_CATEGORY)?.is_empty() {
        for (i, (name, phrases)) in DEFAULT_STATUS_CATEGORIES.iter().enumerate() {
            let cat = StatusCategory {
                name: (*name).into(),
                phrases: phrases.iter().map(|p| (*p).to_string()).collect(),
                position: i as u32 + 1,
            };
            store_diff(ctx, STATUS_CATEGORY, &new_id(), None, &cat)?;
        }
    }
    if ctx.store.list(TEST_CATALOG_ENTRY)?.is_empty() {
        for (i, name) in DEFAULT_TEST_CATALOGUE.iter().enumerate() {
            let entry = TestCatalogEntry { name: (*name).into(), position: i as u32 + 1 };
            store_diff(ctx, TEST_CATALOG_ENTRY, &new_id(), None, &entry)?;
        }
    }
    meta_set(ctx.conn(), SEEDED_KEY, "1")
}
