//! Reports, two-pass injection-safe template engine, PDF generation/finalisation, Status psychicus compose,
//! insurer application Datenblatt PDF, and dashboard insurer reminders.

use std::collections::{BTreeMap, BTreeSet};

use chrono::Datelike;
use easyprax_docs::{render_application, render_report, ApplicationData, DocError, ReportData};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::blobs;
use crate::domain::appointment::Appointment;
use crate::domain::client::{load_client, Client, ClientView};
use crate::domain::practice::{load_practice, Practice};
use crate::domain::reports::{
    self, compose_status, load_application, load_report, load_status_finding, load_template, quotas_by_client, InsuranceApplication, Report,
    StatusFinding, TestResult,
};
use crate::domain::session::{Flags, Session};
use crate::domain::settings;
use crate::domain::{load, to_fields, Ctx, APPOINTMENT, CLIENT, INSURANCE_APPLICATION, REPORT, SESSION, STATUS_FINDING, TEST_RESULT};
use crate::error::{err, fail, internal, invalid, Result};
use crate::invoices::{export_target, letterhead_image, practice_header, write_export};
use crate::texts::tidy;
use crate::util::{b64, german_date, is_date, now_iso, parse_date, sort_key, today};
use crate::Core;

// ---- Template variables & validation ------------------------------------------------------------------------

pub(crate) const REPORT_VARS: [&str; 35] = [
    "name",
    "vorname",
    "nachname",
    "anredename",
    "anrede",
    "geburtsdatum",
    "alter",
    "adresse",
    "svnr",
    "versicherung",
    "beruf",
    "beginn",
    "ende",
    "heute",
    "ort_datum",
    "zeitraum",
    "sitzungen",
    "sitzungen_zeitraum",
    "sitzungsliste",
    "sitzungsdaten",
    "erste_sitzung",
    "letzte_sitzung",
    "termin_datum",
    "termin_von",
    "termin_bis",
    "diagnosen",
    "diagnosecodes",
    "status",
    "status_datum",
    "testliste",
    "testergebnisse",
    "praxis",
    "therapeut",
    "methode",
    "praxisadresse",
];

/// Variables forbidden in a Zeitbestätigung (`ZB`) for employer/school privacy.
pub(crate) const CLINICAL_VARS: [&str; 13] = [
    "diagnosen",
    "diagnosecodes",
    "status",
    "status_datum",
    "testliste",
    "testergebnisse",
    "svnr",
    "versicherung",
    "sitzungsliste",
    "sitzungsdaten",
    "sitzungen",
    "sitzungen_zeitraum",
    "methode",
];

/// Validates all `${…}` expressions in `texts` for a template of `kind`.
/// Rejects unknown variables, malformed `${g:…}` gender forms, and clinical variables in `ZB`.
pub(crate) fn validate_template(kind: &str, texts: &[&str]) -> Result<()> {
    let mut unknown = Vec::new();
    let mut forbidden = Vec::new();
    for text in texts {
        let bytes = text.as_bytes();
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == b'$' && bytes[i + 1] == b'{' {
                let start = i + 2;
                let mut end = start;
                while end < bytes.len() && !matches!(bytes[end], b'}' | b'{' | b'\n' | b'\r') {
                    end += 1;
                }
                if end < bytes.len() && bytes[end] == b'}' {
                    let inner = &text[start..end];
                    if let Some(rest) = inner.strip_prefix("g:") {
                        let pipes = rest.bytes().filter(|&b| b == b'|').count();
                        if pipes != 1 && pipes != 2 {
                            return invalid(format!("Ungültige Geschlechtsform: ${{{inner}}}"));
                        }
                    } else if !REPORT_VARS.contains(&inner) {
                        unknown.push(format!("${{{inner}}}"));
                    } else if kind == "ZB" && CLINICAL_VARS.contains(&inner) {
                        forbidden.push(format!("${{{inner}}}"));
                    }
                    i = end + 1;
                    continue;
                }
            }
            i += 1;
        }
    }
    if !unknown.is_empty() {
        unknown.sort();
        unknown.dedup();
        return invalid(format!("Unbekannte Variable: {}", unknown.join(", ")));
    }
    if !forbidden.is_empty() {
        forbidden.sort();
        forbidden.dedup();
        return invalid(format!(
            "In einer Zeitbestätigung nicht erlaubt (Datenschutz): {}",
            forbidden.join(", ")
        ));
    }
    Ok(())
}

// ---- Two-pass injection-safe template engine ----------------------------------------------------------------

fn is_var_char(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

/// Expands `${g:male|female}` and `${g:male|female|neutral}` according to `client_gender`.
/// Supports both easyPrax's `"M"/"F"/"N"/""` and German `"m"/"w"/"d"/""`.
pub(crate) fn expand_gender(text: &str, client_gender: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 4 <= bytes.len() && &bytes[i..i + 4] == b"${g:" {
            let start = i + 4;
            let mut end = start;
            while end < bytes.len() && !matches!(bytes[end], b'}' | b'{') {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'}' {
                let inner = &text[start..end];
                let parts: Vec<&str> = inner.split('|').collect();
                if parts.len() == 2 || parts.len() == 3 {
                    let (male, female) = (parts[0], parts[1]);
                    let neutral = parts.get(2).copied();
                    let chosen = match client_gender {
                        "M" | "m" => male.to_string(),
                        "F" | "f" | "W" | "w" => female.to_string(),
                        _ => match neutral {
                            Some(n) => n.to_string(),
                            None => format!("{male} / {female}"),
                        },
                    };
                    out.push_str(&chosen);
                    i = end + 1;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Two-pass injection-safe fill:
/// 1. Replace `${var}` (for known keys in `vals`) with `\x00<idx>\x00` sentinels.
/// 2. Expand `${g:m|f|n}` on the template text (never touching values).
/// 3. Substitute sentinels back with their literal values (never rescanned).
pub(crate) fn fill_report(text: &str, vals: &BTreeMap<String, String>, client_gender: &str) -> String {
    let clean = text.replace('\0', "");
    let bytes = clean.as_bytes();
    let mut marks: Vec<String> = Vec::new();
    let mut pass1 = String::with_capacity(clean.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 2 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'{' {
            let open = i + 2;
            let mut end = open;
            while end < bytes.len() && is_var_char(bytes[end]) {
                end += 1;
            }
            if end > open && end < bytes.len() && bytes[end] == b'}' {
                let name = &clean[open..end];
                if let Some(val) = vals.get(name) {
                    let idx = marks.len();
                    marks.push(val.clone());
                    pass1.push('\0');
                    pass1.push_str(&idx.to_string());
                    pass1.push('\0');
                    i = end + 1;
                    continue;
                }
            }
        }
        let ch = clean[i..].chars().next().unwrap();
        pass1.push(ch);
        i += ch.len_utf8();
    }

    let pass2 = expand_gender(&pass1, client_gender);

    let mut out = String::with_capacity(pass2.len());
    let p2 = pass2.as_bytes();
    let mut j = 0;
    while j < p2.len() {
        if p2[j] == 0 {
            let start = j + 1;
            let mut end = start;
            while end < p2.len() && p2[end].is_ascii_digit() {
                end += 1;
            }
            if end > start && end < p2.len() && p2[end] == 0 {
                if let Ok(idx) = pass2[start..end].parse::<usize>() {
                    if let Some(val) = marks.get(idx) {
                        out.push_str(val);
                        j = end + 1;
                        continue;
                    }
                }
            }
        }
        let ch = pass2[j..].chars().next().unwrap();
        out.push(ch);
        j += ch.len_utf8();
    }
    out
}

// ---- Variable computation helpers ---------------------------------------------------------------------------

fn age_on(birth_date: &str, on: &str) -> Option<i32> {
    let born = parse_date(birth_date)?;
    let on = parse_date(on)?;
    let years = on.year() - born.year() - i32::from((on.month(), on.day()) < (born.month(), born.day()));
    (years >= 0).then_some(years)
}

/// Extracts the town from a practice address (e.g. `"Musterstraße 1, 1020 Wien"` or `"Musterstraße 1\n1010 Wien"` -> `"Wien"`).
pub(crate) fn practice_place(address: &str) -> String {
    for line in address.replace("\r\n", "\n").lines().rev() {
        let trimmed = line.trim();
        let bytes = trimmed.as_bytes();
        // Find last 4-5 digit postal code followed by whitespace and a city name
        let mut best: Option<String> = None;
        let mut i = 0;
        while i < bytes.len() {
            let at_boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if at_boundary && bytes[i].is_ascii_digit() {
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let digits = i - start;
                if (digits == 4 || digits == 5) && i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    let mut ws = i;
                    while ws < bytes.len() && bytes[ws].is_ascii_whitespace() {
                        ws += 1;
                    }
                    let rest = trimmed[ws..].trim();
                    if !rest.is_empty()
                        && !rest.contains(',')
                        && rest.chars().next().is_some_and(|c| !c.is_ascii_digit() && c != ',')
                    {
                        best = Some(rest.to_string());
                    }
                }
                continue;
            }
            i += 1;
        }
        if let Some(city) = best {
            return city;
        }
    }
    String::new()
}

fn split_diagnosis_codes(diagnosis: &str) -> Vec<String> {
    diagnosis
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn format_diagnoses(diagnosis: &str, titles: &BTreeMap<String, String>) -> Vec<String> {
    split_diagnosis_codes(diagnosis)
        .into_iter()
        .map(|code| {
            let stripped = code.trim_end_matches(&['!', '*', '+'][..]);
            let title = titles
                .get(&code)
                .or_else(|| titles.get(stripped))
                .map(|t| t.trim())
                .filter(|t| !t.is_empty());
            match title {
                Some(t) => format!("{code} {t}"),
                None => code,
            }
        })
        .collect()
}

fn test_block(t: &TestResult) -> String {
    let mut lines = vec![format!("{} ({})", t.name, german_date(&t.date))];
    for (k, v) in t.score_rows() {
        if k.is_empty() {
            lines.push(v);
        } else {
            lines.push(format!("{k}: {v}"));
        }
    }
    let interp = t.interpretation.trim().replace("\r\n", "\n");
    if !interp.is_empty() {
        lines.push(interp);
    }
    lines.join("\n")
}

/// If client has exactly 1 active (`"planned"` or `"done"`) appointment on `day`, returns `(start_time, end_time)`.
fn single_appointment_times(ctx: &Ctx, client_id: &str, day: &str) -> Result<Option<(String, String)>> {
    let mut active = Vec::new();
    for (_, fields) in ctx.store.list_of_client(APPOINTMENT, client_id)? {
        let a: Appointment = load(fields)?;
        if a.date == day && matches!(a.status.as_str(), "planned" | "done") {
            active.push(a);
        }
    }
    if active.len() == 1 {
        Ok(Some((active[0].start_time.clone(), active[0].end_time())))
    } else {
        Ok(None)
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct PrefillArgs {
    pub(crate) client_id: String,
    #[serde(default)]
    pub(crate) template_id: Option<String>,
    #[serde(default)]
    pub(crate) kind: Option<String>,
    #[serde(default)]
    pub(crate) date: Option<String>,
    #[serde(default)]
    pub(crate) from: Option<String>,
    #[serde(default)]
    pub(crate) to: Option<String>,
    #[serde(default)]
    pub(crate) day: Option<String>,
    #[serde(default)]
    pub(crate) time_from: Option<String>,
    #[serde(default)]
    pub(crate) time_to: Option<String>,
    #[serde(default)]
    pub(crate) status_id: Option<String>,
    #[serde(default)]
    pub(crate) diagnosis_titles: BTreeMap<String, String>,
}

fn opt_clean(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn build_values(ctx: &Ctx, client_id: &str, client: &Client, practice: &Practice, args: &PrefillArgs, on: &str, kind: &str) -> Result<BTreeMap<String, String>> {
    let from = opt_clean(&args.from);
    let to = opt_clean(&args.to);
    let day = opt_clean(&args.day);
    let mut time_from = opt_clean(&args.time_from).map(str::to_string).unwrap_or_default();
    let mut time_to = opt_clean(&args.time_to).map(str::to_string).unwrap_or_default();

    if kind == "ZB" && day.is_some() && time_from.is_empty() && time_to.is_empty() {
        if let Some((f, t)) = single_appointment_times(ctx, client_id, day.unwrap())? {
            time_from = f;
            time_to = t;
        }
    }

    let flags = Flags::load(ctx)?;
    let kinds = settings::kinds(ctx)?;
    let view = ClientView::load(ctx)?;

    let mut all_treatments: Vec<(String, Session)> = Vec::new();
    let mut last_any_session: Option<String> = None;
    for (sid, fields) in ctx.store.list_of_client(SESSION, client_id)? {
        let s: Session = load(fields)?;
        if is_date(&s.date) && last_any_session.as_deref().is_none_or(|d| s.date.as_str() > d) {
            last_any_session = Some(s.date.clone());
        }
        let (counts, _) = flags.of(s.kind_id.as_deref(), s.counts, s.counts_session);
        if counts {
            all_treatments.push((sid, s));
        }
    }
    all_treatments.sort_by(|a, b| (&a.1.date, &a.1.created_at, &a.0).cmp(&(&b.1.date, &b.1.created_at, &b.0)));

    let filtered_treatments: Vec<&(String, Session)> = all_treatments
        .iter()
        .filter(|(_, s)| from.is_none_or(|f| s.date.as_str() >= f) && to.is_none_or(|t| s.date.as_str() <= t))
        .collect();

    let mut tests: Vec<(String, TestResult)> = ctx
        .store
        .list_of_client(TEST_RESULT, client_id)?
        .into_iter()
        .map(|(id, f)| Ok((id, load(f)?)))
        .collect::<Result<_>>()?;
    tests.retain(|(_, t)| from.is_none_or(|f| t.date.as_str() >= f) && to.is_none_or(|to_d| t.date.as_str() <= to_d));
    tests.sort_by(|a, b| (&a.1.date, &a.0).cmp(&(&b.1.date, &b.0)));

    let status: Option<StatusFinding> = match opt_clean(&args.status_id) {
        Some(sid) => Some(load_status_finding(ctx, sid)?),
        None => {
            let mut findings: Vec<(String, StatusFinding)> = ctx
                .store
                .list_of_client(STATUS_FINDING, client_id)?
                .into_iter()
                .map(|(id, f)| Ok((id, load(f)?)))
                .collect::<Result<_>>()?;
            findings.sort_by(|a, b| (&b.1.date, &b.1.created_at, &b.0).cmp(&(&a.1.date, &a.1.created_at, &a.0)));
            findings.into_iter().next().map(|(_, sf)| sf)
        }
    };

    let last_with_title = [&client.title_pre, &client.last_name]
        .iter()
        .filter(|p| !p.is_empty())
        .map(|p| p.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let anredename = match client.gender.as_str() {
        "F" | "f" | "W" | "w" => format!("Frau {last_with_title}"),
        "M" | "m" => format!("Herr {last_with_title}"),
        _ => format!("{} {}", client.first_name, client.last_name).trim().to_string(),
    };

    let period = match (from, to) {
        (Some(f), Some(t)) => format!("{} bis {}", german_date(f), german_date(t)),
        (Some(f), None) => format!("seit {}", german_date(f)),
        (None, Some(t)) => format!("bis {}", german_date(t)),
        (None, None) => match (all_treatments.first(), all_treatments.last()) {
            (Some((_, f)), Some((_, l))) => format!("{} bis {}", german_date(&f.date), german_date(&l.date)),
            _ => String::new(),
        },
    };

    let town = practice_place(&practice.address);
    let ort_datum = if town.is_empty() {
        german_date(on)
    } else {
        format!("{town}, am {}", german_date(on))
    };

    let session_line = |s: &Session| -> String {
        let mut parts = vec![german_date(&s.date)];
        if let Some(m) = s.minutes {
            parts.push(format!("{m} Minuten"));
        }
        let kname = s
            .kind_id
            .as_deref()
            .and_then(|kid| kinds.iter().find(|(id, _)| id == kid))
            .map(|(_, k)| {
                let first = k.name.lines().next().unwrap_or("").trim();
                if !k.label.trim().is_empty() {
                    k.label.trim().to_string()
                } else if !first.is_empty() {
                    first.to_string()
                } else {
                    "Psychotherapie".into()
                }
            })
            .unwrap_or_else(|| "Psychotherapie".into());
        parts.push(kname);
        parts.join(", ")
    };

    let address = [client.street.as_str(), &format!("{} {}", client.zip_code, client.city).trim().to_string()]
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ");

    let beginn = view.start(client_id, client).as_deref().map(german_date).unwrap_or_default();
    let ende = if client.is_closed() {
        client
            .ended_on
            .as_deref()
            .or(last_any_session.as_deref())
            .map(german_date)
            .unwrap_or_default()
    } else {
        String::new()
    };

    let diag_lines = format_diagnoses(&client.diagnosis, &args.diagnosis_titles);
    let diag_codes = split_diagnosis_codes(&client.diagnosis);

    let vals = BTreeMap::from([
        ("name".to_string(), client.full_name()),
        ("vorname".to_string(), client.first_name.clone()),
        ("nachname".to_string(), client.last_name.clone()),
        ("anredename".to_string(), anredename),
        ("anrede".to_string(), client.anrede(None)),
        ("geburtsdatum".to_string(), client.birth_date.as_deref().map(german_date).unwrap_or_default()),
        (
            "alter".to_string(),
            client
                .birth_date
                .as_deref()
                .and_then(|b| age_on(b, on))
                .map(|a| a.to_string())
                .unwrap_or_default(),
        ),
        ("adresse".to_string(), address),
        ("svnr".to_string(), client.svnr_full()),
        ("versicherung".to_string(), client.insurer.clone()),
        ("beruf".to_string(), client.occupation.clone()),
        ("beginn".to_string(), beginn),
        ("ende".to_string(), ende),
        ("heute".to_string(), german_date(on)),
        ("ort_datum".to_string(), ort_datum),
        ("zeitraum".to_string(), period),
        ("sitzungen".to_string(), all_treatments.len().to_string()),
        ("sitzungen_zeitraum".to_string(), filtered_treatments.len().to_string()),
        (
            "sitzungsliste".to_string(),
            filtered_treatments.iter().map(|(_, s)| session_line(s)).collect::<Vec<_>>().join("\n"),
        ),
        (
            "sitzungsdaten".to_string(),
            filtered_treatments.iter().map(|(_, s)| german_date(&s.date)).collect::<Vec<_>>().join(", "),
        ),
        (
            "erste_sitzung".to_string(),
            all_treatments.first().map(|(_, s)| german_date(&s.date)).unwrap_or_default(),
        ),
        (
            "letzte_sitzung".to_string(),
            all_treatments.last().map(|(_, s)| german_date(&s.date)).unwrap_or_default(),
        ),
        ("termin_datum".to_string(), day.map(german_date).unwrap_or_default()),
        ("termin_von".to_string(), time_from),
        ("termin_bis".to_string(), time_to),
        ("diagnosen".to_string(), diag_lines.join("\n")),
        ("diagnosecodes".to_string(), diag_codes.join(", ")),
        (
            "status".to_string(),
            status
                .as_ref()
                .map(|s| s.text.trim().replace("\r\n", "\n"))
                .unwrap_or_default(),
        ),
        ("status_datum".to_string(), status.as_ref().map(|s| german_date(&s.date)).unwrap_or_default()),
        (
            "testliste".to_string(),
            tests
                .iter()
                .map(|(_, t)| format!("{} ({})", t.name, german_date(&t.date)))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        (
            "testergebnisse".to_string(),
            tests.iter().map(|(_, t)| test_block(t)).collect::<Vec<_>>().join("\n\n"),
        ),
        ("praxis".to_string(), practice.name.clone()),
        ("therapeut".to_string(), practice.letterhead.lines().next().unwrap_or("").trim().to_string()),
        ("methode".to_string(), practice.therapy_method.clone()),
        ("praxisadresse".to_string(), practice.address.clone()),
    ]);
    Ok(vals)
}

// ---- Report PDF rendering -----------------------------------------------------------------------------------

fn render_report_bytes(ctx: &Ctx, report: &Report) -> Result<Vec<u8>> {
    let practice = load_practice(ctx)?;
    let data = ReportData {
        header: practice_header(ctx, &practice, true)?,
        title: report.title.clone(),
        date: german_date(&report.date),
        recipient: report.recipient.clone(),
        body: report.body.clone(),
        footer_note: None,
        letterhead_image: letterhead_image(ctx, &practice)?,
    };
    render_report(&data).map_err(|e| match e {
        DocError::Image(_) => err("invalid", "Logo, Unterschrift oder Briefpapier lassen sich nicht einfügen."),
        other => internal(format!("Bericht-PDF ({other})")),
    })
}

fn report_filename(client: &Client, report: &Report) -> String {
    let base: String = report
        .label()
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' })
        .collect();
    let short: String = client.short().chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_')).collect();
    let base = base.trim_matches('-');
    let base = if base.is_empty() { "Dokument" } else { base };
    let short = if short.is_empty() { "Klient" } else { &short };
    format!("{base}-{short}-{}.pdf", report.date)
}

// ---- Application Datenblatt PDF rendering -------------------------------------------------------------------

fn render_application_bytes(ctx: &Ctx, app: &InsuranceApplication, diagnosis_titles: &BTreeMap<String, String>) -> Result<(Vec<u8>, String)> {
    let client = load_client(ctx, &app.client_id)?;
    let practice = load_practice(ctx)?;
    let flags = Flags::load(ctx)?;
    let view = ClientView::load(ctx)?;

    let mut dates: Vec<String> = Vec::new();
    for (_, fields) in ctx.store.list_of_client(SESSION, &app.client_id)? {
        let s: Session = load(fields)?;
        let (counts, _) = flags.of(s.kind_id.as_deref(), s.counts, s.counts_session);
        if counts && is_date(&s.date) {
            dates.push(s.date);
        }
    }
    dates.sort();

    let period = match (app.period_from.is_empty(), app.period_to.is_empty()) {
        (false, false) => format!("{} bis {}", german_date(&app.period_from), german_date(&app.period_to)),
        (false, true) => format!("ab {}", german_date(&app.period_from)),
        (true, false) => format!("bis {}", german_date(&app.period_to)),
        (true, true) => String::new(),
    };
    let start = app.approval_start();
    let approved_period = match (start.is_empty(), app.approved_until.is_empty()) {
        (false, false) => Some(format!("ab {} bis {}", german_date(start), german_date(&app.approved_until))),
        (false, true) => Some(format!("ab {}", german_date(start))),
        (true, false) => Some(format!("bis {}", german_date(&app.approved_until))),
        (true, true) => None,
    };

    let diag_src = if !app.diagnosis.is_empty() { &app.diagnosis } else { &client.diagnosis };
    let diagnoses = format_diagnoses(diag_src, diagnosis_titles);

    let address = [client.street.as_str(), &format!("{} {}", client.zip_code, client.city).trim().to_string()]
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\n");

    let status_cap = match app.status() {
        "abgelehnt" => "Abgelehnt",
        "bewilligt" => "Bewilligt",
        "eingereicht" => "Eingereicht",
        _ => "In Vorbereitung",
    };

    let non_empty = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_string());
    let opt_date = |s: &str| (!s.trim().is_empty()).then(|| german_date(s));

    let data = ApplicationData {
        header: practice_header(ctx, &practice, true)?,
        kind_label: app.kind_short().into(),
        insurer_label: app.insurer_label(),
        requested: app.requested,
        period,
        client_name: client.full_name(),
        birth_date: client.birth_date.as_deref().map(german_date),
        svnr_full: non_empty(&client.svnr_full()),
        address,
        diagnoses,
        method: non_empty(&practice.therapy_method),
        therapy_start: view.start(&app.client_id, &client).as_deref().map(german_date),
        session_count: dates.len() as u32,
        first_session: dates.first().map(|d| german_date(d)),
        last_session: dates.last().map(|d| german_date(d)),
        note: app.note.clone(),
        submitted_on: opt_date(&app.submitted_on),
        status_label: Some(status_cap.into()),
        approved_on: opt_date(&app.approved_on),
        approved_sessions: app.approved_sessions,
        approved_period,
        rejected_on: opt_date(&app.rejected_on),
        date: german_date(&today()),
        letterhead_image: letterhead_image(ctx, &practice)?,
    };

    let pdf = render_application(&data).map_err(|e| match e {
        DocError::Image(_) => err("invalid", "Logo, Unterschrift oder Briefpapier lassen sich nicht einfügen."),
        other => internal(format!("Antrag-Datenblatt-PDF ({other})")),
    })?;
    let short: String = client.short().chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_')).collect();
    let short = if short.is_empty() { "Klient" } else { &short };
    let filename = format!("Datenblatt-{}-{short}.pdf", app.kind_short());
    Ok((pdf, filename))
}

// ---- Dashboard insurer reminders (4 rules from Django reports.py) -------------------------------------------

fn plural(n: u32, singular: &str) -> String {
    if n == 1 {
        format!("{n} {singular}")
    } else {
        format!("{n} {singular}en")
    }
}

pub(crate) fn compute_reminders(ctx: &Ctx, today_str: &str) -> Result<Vec<Value>> {
    let today_date = parse_date(today_str).ok_or_else(|| internal("today date"))?;
    let practice = load_practice(ctx)?;

    // Active (non-closed) clients
    let mut active_clients: BTreeMap<String, Client> = BTreeMap::new();
    for (cid, fields) in ctx.store.list(CLIENT)? {
        let c = Client::from_fields(fields)?;
        if !c.is_closed() {
            active_clients.insert(cid, c);
        }
    }

    // Counting treatments per active client
    let flags = Flags::load(ctx)?;
    let mut treatment_counts: BTreeMap<String, u32> = BTreeMap::new();
    for (_, fields) in ctx.store.list(SESSION)? {
        let s: Session = load(fields)?;
        if !active_clients.contains_key(&s.client_id) {
            continue;
        }
        let (counts, _) = flags.of(s.kind_id.as_deref(), s.counts, s.counts_session);
        if counts {
            *treatment_counts.entry(s.client_id).or_insert(0) += 1;
        }
    }

    // Applications of active clients
    let mut applications: Vec<(String, InsuranceApplication)> = Vec::new();
    for (aid, fields) in ctx.store.list(INSURANCE_APPLICATION)? {
        let a: InsuranceApplication = load(fields)?;
        if active_clients.contains_key(&a.client_id) {
            applications.push((aid, a));
        }
    }

    let quotas = quotas_by_client(ctx)?;
    let with_quota: BTreeSet<String> = quotas.keys().filter(|cid| active_clients.contains_key(*cid)).cloned().collect();

    struct ReminderItem {
        client_id: String,
        client_name: String,
        text: String,
        urgent: bool,
        action: &'static str,
        kind: &'static str,
        application_id: Option<String>,
    }

    let mut out: Vec<ReminderItem> = Vec::new();
    let mut waiting: BTreeSet<String> = BTreeSet::new();

    // 1. Pending applications open too long
    for (aid, a) in &applications {
        if a.is_pending() {
            waiting.insert(a.client_id.clone());
            if practice.application_open_days > 0 {
                if let Some(sub) = parse_date(&a.submitted_on) {
                    let days = today_date.signed_duration_since(sub).num_days();
                    if days >= i64::from(practice.application_open_days) {
                        let c = &active_clients[&a.client_id];
                        out.push(ReminderItem {
                            client_id: a.client_id.clone(),
                            client_name: c.full_name(),
                            text: format!("{} ({}) seit {days} Tagen offen", a.kind_label(), a.insurer_label()),
                            urgent: false,
                            action: "Antrag öffnen",
                            kind: "pending",
                            application_id: Some(aid.clone()),
                        });
                    }
                }
            }
        }
    }

    // 2. Latest approved application expiring or expired
    let mut latest: BTreeMap<String, (&str, &InsuranceApplication)> = BTreeMap::new();
    for (aid, a) in &applications {
        if !a.approved_on.is_empty() && a.rejected_on.is_empty() {
            let replace = match latest.get(&a.client_id) {
                None => true,
                Some((best_id, best_a)) => (a.approval_start(), aid.as_str()) > (best_a.approval_start(), *best_id),
            };
            if replace {
                latest.insert(a.client_id.clone(), (aid.as_str(), a));
            }
        }
    }
    if practice.approval_warn_days > 0 {
        for (cid, (_, a)) in &latest {
            if a.approved_until.is_empty() || waiting.contains(cid) {
                continue;
            }
            if let Some(until) = parse_date(&a.approved_until) {
                let days = until.signed_duration_since(today_date).num_days();
                let c = &active_clients[cid];
                if days < 0 {
                    out.push(ReminderItem {
                        client_id: cid.clone(),
                        client_name: c.full_name(),
                        text: format!("Bewilligung seit {} abgelaufen: Folgeantrag stellen", german_date(&a.approved_until)),
                        urgent: true,
                        action: "Antrag anlegen",
                        kind: "expiring",
                        application_id: None,
                    });
                } else if days <= i64::from(practice.approval_warn_days) {
                    let tag = if days == 1 { "Tag" } else { "Tagen" };
                    out.push(ReminderItem {
                        client_id: cid.clone(),
                        client_name: c.full_name(),
                        text: format!(
                            "Bewilligung läuft in {days} {tag} aus (bis {}): Folgeantrag stellen",
                            german_date(&a.approved_until)
                        ),
                        urgent: days <= 7,
                        action: "Antrag anlegen",
                        kind: "expiring",
                        application_id: None,
                    });
                }
            }
        }
    }

    // 3. Approved quota low, exhausted, or exceeded
    if practice.approval_warn_sessions > 0 {
        for cid in &with_quota {
            if waiting.contains(cid) {
                continue;
            }
            let approved = quotas.get(cid).copied().unwrap_or(0);
            let covered = practice.free_sessions.saturating_add(approved);
            let total = treatment_counts.get(cid).copied().unwrap_or(0);
            let left = covered.saturating_sub(total);
            let over = total.saturating_sub(covered);
            let c = &active_clients[cid];
            if over > 0 {
                out.push(ReminderItem {
                    client_id: cid.clone(),
                    client_name: c.full_name(),
                    text: format!("{} über der Bewilligung: Folgeantrag stellen", plural(over, "Sitzung")),
                    urgent: true,
                    action: "Antrag anlegen",
                    kind: "quota",
                    application_id: None,
                });
            } else if left == 0 {
                out.push(ReminderItem {
                    client_id: cid.clone(),
                    client_name: c.full_name(),
                    text: "Bewilligte Sitzungen aufgebraucht: Folgeantrag stellen".into(),
                    urgent: true,
                    action: "Antrag anlegen",
                    kind: "quota",
                    application_id: None,
                });
            } else if left <= practice.approval_warn_sessions {
                out.push(ReminderItem {
                    client_id: cid.clone(),
                    client_name: c.full_name(),
                    text: format!("Noch {} (bis Sitzung {covered}): Folgeantrag stellen", plural(left, "bewilligte Sitzung")),
                    urgent: true,
                    action: "Antrag anlegen",
                    kind: "quota",
                    application_id: None,
                });
            }
        }
    }

    // 4. Erstantrag due
    if practice.application_first_sessions > 0 {
        let submitted: BTreeSet<String> = applications
            .iter()
            .filter(|(_, a)| !a.submitted_on.is_empty() || !a.approved_on.is_empty())
            .map(|(_, a)| a.client_id.clone())
            .collect();
        let mut drafts: BTreeMap<String, String> = BTreeMap::new();
        for (aid, a) in &applications {
            if a.submitted_on.is_empty() && a.approved_on.is_empty() && a.rejected_on.is_empty() {
                drafts.insert(a.client_id.clone(), aid.clone());
            }
        }
        let last = practice.free_sessions.max(practice.application_first_sessions);
        for (cid, c) in &active_clients {
            if c.insurer.trim().is_empty() || submitted.contains(cid) || with_quota.contains(cid) {
                continue;
            }
            let total = treatment_counts.get(cid).copied().unwrap_or(0);
            if total >= practice.application_first_sessions {
                let draft = drafts.get(cid).cloned();
                let action = if draft.is_some() { "Antrag öffnen" } else { "Antrag anlegen" };
                out.push(ReminderItem {
                    client_id: cid.clone(),
                    client_name: c.full_name(),
                    text: format!(
                        "Sitzung {total}: Erstantrag stellen (zwischen Sitzung {} und {last})",
                        practice.application_first_sessions
                    ),
                    urgent: total >= last,
                    action,
                    kind: "first",
                    application_id: draft,
                });
            }
        }
    }

    out.sort_by_cached_key(|r| (!r.urgent, sort_key(&r.client_name), r.client_id.clone()));
    Ok(out
        .into_iter()
        .map(|r| {
            json!({
                "client_id": r.client_id,
                "client_name": r.client_name,
                "text": r.text,
                "urgent": r.urgent,
                "action": r.action,
                "kind": r.kind,
                "application_id": r.application_id,
            })
        })
        .collect())
}

// ---- Core command args & entry points -----------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
pub(crate) struct IdArg {
    pub(crate) id: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ReportExportArgs {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) path: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct StatusComposeArgs {
    #[serde(default)]
    pub(crate) selections: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ApplicationPdfArgs {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) diagnosis_titles: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) path: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RemindersArgs {
    #[serde(default)]
    pub(crate) today: Option<String>,
}

impl Core {
    pub(crate) fn report_prefill(&self, args: &PrefillArgs) -> Result<Value> {
        self.read(|ctx| {
            let client = load_client(ctx, &args.client_id)?;
            let practice = load_practice(ctx)?;
            for (label, d) in [("Datum", opt_clean(&args.date)), ("Von", opt_clean(&args.from)), ("Bis", opt_clean(&args.to)), ("Termin-Datum", opt_clean(&args.day))] {
                if let Some(d) = d {
                    if !is_date(d) {
                        return invalid(format!("{label}: bitte ein gültiges Datum eingeben."));
                    }
                }
            }
            if let (Some(f), Some(t)) = (opt_clean(&args.from), opt_clean(&args.to)) {
                if f > t {
                    return invalid("Der Zeitraum ist ungültig: „Von“ liegt nach „Bis“.");
                }
            }

            let on = opt_clean(&args.date).map(str::to_string).unwrap_or_else(today);
            let (kind, tpl_title, tpl_body) = if let Some(tid) = opt_clean(&args.template_id) {
                let t = load_template(ctx, tid)?;
                (t.kind, t.title, t.body)
            } else if let Some(k) = opt_clean(&args.kind) {
                if let Some((_, t)) = reports::templates(ctx)?.into_iter().find(|(_, t)| t.kind == k) {
                    (t.kind, t.title, t.body)
                } else {
                    (k.to_string(), String::new(), String::new())
                }
            } else {
                ("BR".to_string(), String::new(), String::new())
            };

            let vals = build_values(ctx, &args.client_id, &client, &practice, args, &on, &kind)?;
            let title: String = fill_report(&tpl_title, &vals, &client.gender).chars().take(200).collect();
            let body = tidy(&fill_report(&tpl_body, &vals, &client.gender));
            Ok(json!({
                "kind": kind,
                "title": title,
                "date": on,
                "recipient": "",
                "body": body,
            }))
        })
    }

    pub(crate) fn report_finalize(&self, args: &IdArg) -> Result<Value> {
        self.write(|ctx| {
            let mut report = load_report(ctx, &args.id)?;
            if report.is_final() {
                return fail("finalized", "Dieses Dokument ist schon abgeschlossen.");
            }
            let client = load_client(ctx, &report.client_id)?;
            let pdf = render_report_bytes(ctx, &report)?;
            let filename = report_filename(&client, &report);
            let blob_ref = blobs::put(ctx.conn(), ctx.data_dir, &filename, "application/pdf", &pdf)?;
            let now = now_iso();
            report.pdf = blob_ref;
            report.finalized_at = Some(now.clone());
            report.updated_at = now;
            // Write the full snapshot so the finalizing change is self-contained on every device.
            let fields: BTreeMap<String, Value> = to_fields(&report)?.into_iter().collect();
            ctx.store.write(REPORT, &args.id, fields)?;
            let mut clients = BTreeMap::new();
            clients.insert(report.client_id.clone(), format!("{} {}", client.last_name, client.first_name).trim().to_string());
            Ok(Value::Object(reports::out_report(&args.id, &report, &clients)?))
        })
    }

    fn report_pdf_bytes(&self, id: &str) -> Result<(Vec<u8>, String)> {
        let (report, filename) = self.read(|ctx| {
            let r = load_report(ctx, id)?;
            let client = load_client(ctx, &r.client_id)?;
            let fname = report_filename(&client, &r);
            Ok((r, fname))
        })?;
        if report.is_final() {
            if let Some(blob_id) = report.pdf.get("id").and_then(Value::as_str) {
                let (bytes, _) = self.blob_bytes(blob_id)?;
                return Ok((bytes, filename));
            }
        }
        let pdf = self.read(|ctx| render_report_bytes(ctx, &report))?;
        Ok((pdf, filename))
    }

    pub(crate) fn report_pdf(&self, args: &IdArg) -> Result<Value> {
        let (pdf, filename) = self.report_pdf_bytes(&args.id)?;
        Ok(json!({ "pdf": b64(&pdf), "filename": filename }))
    }

    pub(crate) fn report_export(&self, args: &ReportExportArgs) -> Result<Value> {
        let target = export_target(&self.data_dir, &args.path)?;
        let (pdf, _) = self.report_pdf_bytes(&args.id)?;
        write_export(&target, &pdf).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({}))
    }

    pub(crate) fn status_compose(&self, args: &StatusComposeArgs) -> Result<Value> {
        let text = self.read(|ctx| compose_status(ctx, &args.selections))?;
        Ok(json!({ "text": text }))
    }

    pub(crate) fn application_pdf(&self, args: &ApplicationPdfArgs) -> Result<Value> {
        let (pdf, filename) = self.read(|ctx| {
            let app = load_application(ctx, &args.id)?;
            render_application_bytes(ctx, &app, &args.diagnosis_titles)
        })?;
        Ok(json!({ "pdf": b64(&pdf), "filename": filename }))
    }

    pub(crate) fn application_export(&self, args: &ApplicationPdfArgs) -> Result<Value> {
        let target = export_target(&self.data_dir, &args.path)?;
        let (pdf, _) = self.read(|ctx| {
            let app = load_application(ctx, &args.id)?;
            render_application_bytes(ctx, &app, &args.diagnosis_titles)
        })?;
        write_export(&target, &pdf).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({}))
    }

    pub(crate) fn reports_reminders(&self, args: &RemindersArgs) -> Result<Value> {
        let today_str = match opt_clean(&args.today) {
            Some(d) => {
                if !is_date(d) {
                    return invalid("Datum: bitte ein gültiges Datum eingeben.");
                }
                d.to_string()
            }
            None => today(),
        };
        let items = self.read(|ctx| compute_reminders(ctx, &today_str))?;
        Ok(json!({ "items": items }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_pass_fill_prevents_injection_and_handles_gender() {
        let vals = BTreeMap::from([
            ("vorname".into(), "${svnr}".into()),
            ("nachname".into(), "${g:A|B}".into()),
            ("svnr".into(), "9999 010190".into()),
        ]);
        let tpl = "${g:Herr|Frau|Person} ${vorname} ${nachname} (${g:er|sie})";
        assert_eq!(fill_report(tpl, &vals, "M"), "Herr ${svnr} ${g:A|B} (er)");
        assert_eq!(fill_report(tpl, &vals, "w"), "Frau ${svnr} ${g:A|B} (sie)");
        assert_eq!(fill_report(tpl, &vals, "d"), "Person ${svnr} ${g:A|B} (er / sie)");
        assert_eq!(fill_report("${g:Herr|Frau|} ${nachname}", &vals, ""), " ${g:A|B}");
    }

    #[test]
    fn practice_place_extracts_city() {
        assert_eq!(practice_place("Musterstraße 1/2, 1020 Wien"), "Wien");
        assert_eq!(practice_place("Hauptplatz 3\n8010 Graz"), "Graz");
        assert_eq!(practice_place("1010 Innere Stadt"), "Innere Stadt");
        assert_eq!(practice_place("ohne PLZ"), "");
    }
}
