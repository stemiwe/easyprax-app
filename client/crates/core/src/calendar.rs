//! Calendar ICS export (RFC 5545 with exact Europe/Vienna DST rules), appointment mails
//! (invitation with `.ics`, cancellation, and one-click reminders for tomorrow).

use chrono::{Datelike, Duration, NaiveDate, NaiveTime, Weekday};
use easyprax_docs::{Attachment, Mail};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::appointment::{self, load_appointment, Appointment};
use crate::domain::client::{load_client, Client};
use crate::domain::practice::{load_practice, Practice};
use crate::domain::settings::{self, MailLog};
use crate::domain::Ctx;
use crate::error::{err, fail, invalid, Result};
use crate::invoices::{export_target, log_text, mail_failure, smtp_config, template_of, write_export};
use crate::util::{add_days, german_date, parse_date, today};
use crate::Core;

// ---- Europe/Vienna wall-clock → UTC (exact EU DST rules) ----------------------------------------

fn last_sunday(year: i32, month: u32) -> NaiveDate {
    let next_month_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1).expect("valid date")
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1).expect("valid date")
    };
    let mut d = next_month_first - Duration::days(1);
    while d.weekday() != Weekday::Sun {
        d -= Duration::days(1);
    }
    d
}

/// Converts a Europe/Vienna wall-clock `(date, minutes_from_midnight)` to UTC `YYYYMMDDTHHMMSSZ`.
/// Handles spring-forward (non-existent 02:00–02:59 → +1h in CEST) and fall-back (first pass, CEST)
/// identically to `app/praxis/termine.py`.
pub(crate) fn vienna_to_utc(date: &str, total_minutes: u32) -> Option<String> {
    let base = parse_date(date)?;
    let extra_days = i64::from(total_minutes / 1440);
    let mins = total_minutes % 1440;
    let d = base + Duration::days(extra_days);
    let t = NaiveTime::from_hms_opt(mins / 60, mins % 60, 0)?;
    let mut naive = d.and_time(t);

    let spring = last_sunday(d.year(), 3);
    let autumn = last_sunday(d.year(), 10);

    // Non-existent hour on last Sunday of March (02:00..03:00): move forward 1h into CEST.
    if d == spring && mins >= 120 && mins < 180 {
        naive += Duration::hours(1);
    }
    let in_cest = if d > spring && d < autumn {
        true
    } else if d == spring {
        naive.time() >= NaiveTime::from_hms_opt(3, 0, 0).expect("valid")
    } else if d == autumn {
        // First pass of 02:00..02:59 is CEST; from 03:00 onwards is CET.
        naive.time() < NaiveTime::from_hms_opt(3, 0, 0).expect("valid")
    } else {
        false
    };
    let offset_hours = if in_cest { 2 } else { 1 };
    let utc = naive - Duration::hours(offset_hours);
    Some(utc.format("%Y%m%dT%H%M%SZ").to_string())
}

// ---- RFC 5545 ICS generation --------------------------------------------------------------------

fn ics_escape(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len());
    for c in normalized.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            c if c.is_ascii_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// RFC 5545 line folding: at most 75 octets per line, continued with CRLF + single space,
/// never splitting inside a UTF-8 codepoint.
fn ics_fold(line: &str) -> String {
    let bytes = line.as_bytes();
    if bytes.len() <= 75 {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 16);
    let mut pos = 0usize;
    let mut first = true;
    while pos < bytes.len() {
        let max_chunk = if first { 75 } else { 74 };
        let mut end = (pos + max_chunk).min(bytes.len());
        while end > pos && end < bytes.len() && (bytes[end] & 0xC0) == 0x80 {
            end -= 1;
        }
        if !first {
            out.push_str("\r\n ");
        }
        out.push_str(std::str::from_utf8(&bytes[pos..end]).unwrap_or(""));
        pos = end;
        first = false;
    }
    out
}

fn dtstamp(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|d| d.with_timezone(&chrono::Utc).format("%Y%m%dT%H%M%SZ").to_string())
        .unwrap_or_else(|_| chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string())
}

fn ics_summary(a: &Appointment, client: Option<&Client>, names: &str) -> String {
    if let Some(c) = client {
        return match names {
            "initials" => format!("Termin {}", c.short()),
            "full" => format!("Termin {}", c.full_name()),
            _ => "Termin".into(),
        };
    }
    if a.title.is_empty() { "Termin".into() } else { a.title.clone() }
}

pub(crate) fn build_ics(events: &[(String, Appointment, String)], cal_name: &str) -> String {
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        "PRODID:-//easyPrax//Kalender//DE".into(),
        "CALSCALE:GREGORIAN".into(),
        "METHOD:PUBLISH".into(),
    ];
    if !cal_name.is_empty() {
        lines.push(format!("X-WR-CALNAME:{}", ics_escape(cal_name)));
    }
    for (id, a, summary) in events {
        let Some(dtstart) = vienna_to_utc(&a.date, a.start_minute()) else { continue };
        let Some(dtend) = vienna_to_utc(&a.date, a.end_minute()) else { continue };
        lines.push("BEGIN:VEVENT".into());
        lines.push(format!("UID:{id}@easyprax"));
        lines.push(format!("DTSTAMP:{}", dtstamp(&a.updated_at)));
        lines.push(format!("DTSTART:{dtstart}"));
        lines.push(format!("DTEND:{dtend}"));
        lines.push(format!("SUMMARY:{}", ics_escape(summary)));
        let place = a.place();
        if !place.is_empty() {
            lines.push(format!("LOCATION:{}", ics_escape(&place)));
        }
        if a.status == "cancelled" {
            lines.push("STATUS:CANCELLED".into());
        }
        lines.push("END:VEVENT".into());
    }
    lines.push("END:VCALENDAR".into());
    let mut out = lines.iter().map(|l| ics_fold(l)).collect::<Vec<_>>().join("\r\n");
    out.push_str("\r\n");
    out
}

// ---- appointment mails --------------------------------------------------------------------------

const WEEKDAYS_DE: [&str; 7] = ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"];

fn weekday_de(date: &str) -> &'static str {
    parse_date(date)
        .map(|d| WEEKDAYS_DE[d.weekday().num_days_from_monday() as usize])
        .unwrap_or("")
}

fn appointment_mail_texts(ctx: &Ctx, a: &Appointment, client: &Client, practice: &Practice, kind: &str) -> Result<(String, String)> {
    let template = template_of(ctx, client)?;
    let informal = template.as_ref().is_some_and(|t| t.informal);
    let anrede = client.anrede(template.as_ref());
    let sender = if practice.sender_name.trim().is_empty() { practice.name.trim() } else { practice.sender_name.trim() };
    let when = format!("{}, {} um {} Uhr ({} Minuten)", weekday_de(&a.date), german_date(&a.date), a.start_time, a.minutes);
    let place = a.place();
    let video_line = if a.location == "online" {
        crate::video::client_links(ctx, client)?
            .map(|l| format!("\nVideolink: {}", l.client))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let (subject, body) = match kind {
        "invite" => {
            let subject = format!("Terminbestätigung: {} um {} Uhr", german_date(&a.date), a.start_time);
            let body = if informal {
                format!("{anrede},\n\nich bestätige deinen Termin am {when}.\nOrt: {place}{video_line}\n\nIm Anhang findest du die Termineinladung (.ics) für deinen Kalender.\n\nLiebe Grüße\n{sender}")
            } else {
                format!("{anrede},\n\nich bestätige Ihren Termin am {when}.\nOrt: {place}{video_line}\n\nIm Anhang finden Sie die Termineinladung (.ics) für Ihren Kalender.\n\nMit freundlichen Grüßen\n{sender}")
            };
            (subject, body)
        }
        "remind" => {
            let subject = format!("Terminerinnerung: {} um {} Uhr", german_date(&a.date), a.start_time);
            let body = if informal {
                format!("{anrede},\n\nich erinnere dich kurz an unseren Termin am {when}.\nOrt: {place}{video_line}\n\nLiebe Grüße\n{sender}")
            } else {
                format!("{anrede},\n\nich erinnere Sie kurz an unseren Termin am {when}.\nOrt: {place}{video_line}\n\nMit freundlichen Grüßen\n{sender}")
            };
            (subject, body)
        }
        "cancel" => {
            let subject = format!("Terminabsage: {} um {} Uhr", german_date(&a.date), a.start_time);
            let body = if informal {
                format!("{anrede},\n\nunser Termin am {when} wurde abgesagt.\n\nLiebe Grüße\n{sender}")
            } else {
                format!("{anrede},\n\nunser Termin am {when} wurde abgesagt.\n\nMit freundlichen Grüßen\n{sender}")
            };
            (subject, body)
        }
        _ => return invalid("Unbekannte E-Mail-Art (invite, remind oder cancel)."),
    };
    Ok((subject, practice.signed(&body)))
}

// ---- commands -----------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RepeatSpec {
    pub(crate) interval_weeks: u32,
    #[serde(default)]
    pub(crate) count: Option<usize>,
    #[serde(default)]
    pub(crate) until: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SaveSeriesArgs {
    #[serde(default)]
    pub(crate) id: Option<String>,
    #[serde(default)]
    pub(crate) fields: serde_json::Map<String, Value>,
    /// `"one"` (default) or `"following"` when updating an existing series appointment.
    #[serde(default)]
    pub(crate) scope: String,
    /// Only when creating a new recurring series.
    #[serde(default)]
    pub(crate) repeat: Option<RepeatSpec>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RemoveSeriesArgs {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) scope: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct IcsArgs {
    #[serde(default)]
    pub(crate) id: Option<String>,
    #[serde(default)]
    pub(crate) from: Option<String>,
    #[serde(default)]
    pub(crate) to: Option<String>,
    /// `"none"` (default), `"initials"` or `"full"`.
    #[serde(default)]
    pub(crate) names: String,
    #[serde(default)]
    pub(crate) path: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct AppointmentMailArgs {
    pub(crate) id: String,
    /// `"invite"`, `"remind"` or `"cancel"`.
    #[serde(default)]
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) subject: Option<String>,
    #[serde(default)]
    pub(crate) body: Option<String>,
    /// `"smtp"` (default) or `"program"`.
    #[serde(default)]
    pub(crate) mode: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RemindersSendArgs {
    #[serde(default)]
    pub(crate) ids: Vec<String>,
}

fn collect_ics(ctx: &Ctx, args: &IcsArgs) -> Result<(String, String, usize)> {
    let names = match args.names.as_str() {
        "initials" | "full" => args.names.as_str(),
        _ => "none",
    };
    let mut events = Vec::new();
    if let Some(id) = args.id.as_deref().filter(|s| !s.is_empty()) {
        let a = load_appointment(ctx, id)?;
        let client = a.client_id.as_deref().and_then(|cid| load_client(ctx, cid).ok());
        let summary = ics_summary(&a, client.as_ref(), names);
        events.push((id.to_string(), a, summary));
    } else {
        for (id, fields) in ctx.store.list(crate::domain::APPOINTMENT)? {
            let a: Appointment = crate::domain::load(fields)?;
            if matches!(a.status.as_str(), "cancelled" | "no_show") {
                continue;
            }
            if let Some(from) = args.from.as_deref().filter(|s| !s.is_empty()) {
                if a.date.as_str() < from {
                    continue;
                }
            }
            if let Some(to) = args.to.as_deref().filter(|s| !s.is_empty()) {
                if a.date.as_str() > to {
                    continue;
                }
            }
            let client = a.client_id.as_deref().and_then(|cid| load_client(ctx, cid).ok());
            let summary = ics_summary(&a, client.as_ref(), names);
            events.push((id, a, summary));
        }
    }
    let count = events.len();
    let practice = load_practice(ctx)?;
    let ics = build_ics(&events, &practice.name);
    let filename = if args.id.as_deref().is_some_and(|s| !s.is_empty()) {
        "Termin.ics".into()
    } else {
        format!("easyPrax-Kalender-{}.ics", today())
    };
    Ok((ics, filename, count))
}

/// Checks if a mail of `kind` (or `"invite"`) was already successfully sent for this appointment on its current date/time.
fn already_reminded(logs: &[serde_json::Map<String, Value>], client_id: &str, date: &str, start_time: &str) -> bool {
    let needle = format!("{} um {} Uhr", german_date(date), start_time);
    logs.iter().any(|l| {
        l.get("ok").and_then(Value::as_bool) == Some(true)
            && l.get("client_id").and_then(Value::as_str) == Some(client_id)
            && matches!(l.get("kind").and_then(Value::as_str), Some("remind" | "invite"))
            && l.get("subject").and_then(Value::as_str).is_some_and(|s| s.contains(&needle))
    })
}

impl Core {
    pub(crate) fn appointment_save_series(&self, args: &SaveSeriesArgs) -> Result<Value> {
        self.write(|ctx| {
            let id = args.id.as_deref().filter(|s| !s.is_empty());
            let list = match (id, &args.repeat) {
                (None, Some(r)) => appointment::create_series(ctx, &args.fields, r.interval_weeks, r.count, r.until.as_deref())?,
                (None, None) => vec![appointment::save(ctx, None, &args.fields)?],
                (Some(id), _) => appointment::update_series(ctx, id, &args.fields, args.scope == "following")?,
            };
            Ok(Value::Array(list.into_iter().map(Value::Object).collect()))
        })
    }

    pub(crate) fn appointment_remove_series(&self, args: &RemoveSeriesArgs) -> Result<Value> {
        let removed = self.write(|ctx| appointment::remove_series(ctx, &args.id, args.scope == "following"))?;
        Ok(json!({ "removed": removed }))
    }

    pub(crate) fn calendar_ics(&self, args: &IcsArgs) -> Result<Value> {
        let (ics, filename, count) = self.read(|ctx| collect_ics(ctx, args))?;
        Ok(json!({ "ics": ics, "filename": filename, "count": count }))
    }

    pub(crate) fn calendar_export(&self, args: &IcsArgs) -> Result<Value> {
        let target = export_target(&self.data_dir, &args.path)?;
        let (ics, _, count) = self.read(|ctx| collect_ics(ctx, args))?;
        write_export(&target, ics.as_bytes()).map_err(|e| err("invalid", format!("Die Datei lässt sich dort nicht speichern ({e}).")))?;
        Ok(json!({ "count": count }))
    }

    pub(crate) fn appointment_mail_preview(&self, args: &AppointmentMailArgs) -> Result<Value> {
        self.read(|ctx| {
            let a = load_appointment(ctx, &args.id)?;
            let cid = a.client_id.as_deref().ok_or_else(|| invalid::<String>("Dieser Termin ist keiner Person zugeordnet.").unwrap_err())?;
            let client = load_client(ctx, cid)?;
            let practice = load_practice(ctx)?;
            let kind = if args.kind.is_empty() { "invite" } else { args.kind.as_str() };
            let (subject, body) = appointment_mail_texts(ctx, &a, &client, &practice, kind)?;
            let attachment = if kind == "invite" { "termin.ics" } else { "" };
            Ok(json!({ "to": client.email, "subject": subject, "body": body, "attachment": attachment }))
        })
    }

    pub(crate) fn appointment_mail_send(&self, args: &AppointmentMailArgs) -> Result<Value> {
        let kind = if args.kind.is_empty() { "invite" } else { args.kind.as_str() };
        let via_program = args.mode == "program";
        if via_program {
            self.host.mail_program().map_err(|message| err("unsupported", message))?;
        }
        let (config_opt, mail, client_id, copy, generation) = {
            let mut state = self.state();
            state.last_touch = std::time::Instant::now();
            let generation = state.generation;
            let ctx = state.ready()?.ctx(&self.data_dir);
            let a = load_appointment(&ctx, &args.id)?;
            let cid = a.client_id.clone().ok_or_else(|| err("invalid", "Dieser Termin ist keiner Person zugeordnet."))?;
            let client = load_client(&ctx, &cid)?;
            if !via_program && client.email.is_empty() {
                return fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
            }
            let practice = load_practice(&ctx)?;
            let config = if via_program { None } else { Some(smtp_config(&practice)?) };
            let (def_subject, def_body) = appointment_mail_texts(&ctx, &a, &client, &practice, kind)?;
            let subject = args.subject.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&def_subject).to_string();
            let body = args.body.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&def_body).to_string();
            let attachment = if kind == "invite" {
                let ics_data = build_ics(&[(args.id.clone(), a.clone(), format!("Termin {}", practice.name))], &practice.name);
                Some(Attachment { filename: "termin.ics".into(), mime: "text/calendar".into(), data: ics_data.into_bytes() })
            } else {
                None
            };
            let copy = practice.mail_copy && !practice.sender_email.is_empty();
            let mail = Mail {
                from_name: practice.sender_name.clone(),
                from_email: practice.sender_email.clone(),
                to: client.email.clone(),
                bcc: copy.then(|| practice.sender_email.clone()),
                subject,
                body,
                attachment,
            };
            (config, mail, cid, copy, generation)
        };

        if via_program {
            let attachment_bytes = mail.attachment.as_ref().map(|a| a.data.clone()).unwrap_or_default();
            let attachment_name = mail.attachment.as_ref().map(|a| a.filename.clone()).unwrap_or_default();
            let draft = crate::MailDraft {
                from: mail.from_email.clone(),
                to: mail.to.clone(),
                subject: mail.subject.clone(),
                body: mail.body.clone(),
                attachment_name,
                attachment: attachment_bytes,
            };
            let opened = self.host.open_mail(&draft);
            let entry = MailLog {
                client_id: Some(client_id),
                recipient: mail.to.clone(),
                kind: kind.into(),
                subject: mail.subject.clone(),
                ok: opened.is_ok(),
                error: opened.as_ref().err().map(|e| format!("Mailprogramm: {e}")).unwrap_or_default(),
                via: "program".into(),
                ..MailLog::default()
            };
            self.write_at(generation, |ctx| settings::add_mail_log(ctx, entry))?;
            return match opened {
                Ok(()) => Ok(json!({ "to": mail.to })),
                Err(e) => fail("mail_program", format!("Das Mailprogramm ließ sich nicht öffnen ({e}).")),
            };
        }

        let config = config_opt.expect("checked above");
        let sent = self.options.mailer.send(&config, &mail);
        let entry = MailLog {
            client_id: Some(client_id),
            recipient: mail.to.clone(),
            kind: kind.into(),
            subject: mail.subject.clone(),
            ok: sent.is_ok(),
            error: sent.as_ref().err().map(log_text).unwrap_or_default(),
            copy,
            ..MailLog::default()
        };
        self.write_at(generation, |ctx| settings::add_mail_log(ctx, entry))?;
        match sent {
            Ok(()) => Ok(json!({ "to": mail.to })),
            Err(e) => Err(mail_failure("Die E-Mail wurde nicht verschickt:", &e)),
        }
    }

    /// Planned appointments tomorrow for clients with an e-mail address who haven't been reminded or invited yet.
    pub(crate) fn calendar_reminders_due(&self) -> Result<Value> {
        self.read(|ctx| {
            let tomorrow = add_days(&today(), 1).unwrap_or_else(today);
            let logs = settings::list_mail_log(ctx)?;
            let mut due = Vec::new();
            for item in appointment::list(ctx, None)? {
                if item.get("date").and_then(Value::as_str) != Some(tomorrow.as_str()) {
                    continue;
                }
                if item.get("status").and_then(Value::as_str) != Some("planned") {
                    continue;
                }
                let Some(cid) = item.get("client_id").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
                let Ok(client) = load_client(ctx, cid) else { continue };
                if client.email.is_empty() {
                    continue;
                }
                let start = item.get("start_time").and_then(Value::as_str).unwrap_or("");
                if already_reminded(&logs, cid, &tomorrow, start) {
                    continue;
                }
                due.push(json!({
                    "id": item["id"],
                    "client_id": cid,
                    "client_name": item["client_name"],
                    "email": client.email,
                    "date": tomorrow,
                    "start_time": start,
                    "minutes": item["minutes"],
                }));
            }
            Ok(Value::Array(due))
        })
    }

    /// Sends tomorrow's reminders in one click over SMTP.
    pub(crate) fn calendar_reminders_send(&self, args: &RemindersSendArgs) -> Result<Value> {
        let targets: Vec<String> = if !args.ids.is_empty() {
            args.ids.clone()
        } else {
            self.calendar_reminders_due()?
                .as_array()
                .map(|arr| arr.iter().filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_string)).collect())
                .unwrap_or_default()
        };
        let mut sent = 0usize;
        let mut failed = 0usize;
        let mut errors = Vec::new();
        for id in targets {
            let mail_args = AppointmentMailArgs { id, kind: "remind".into(), subject: None, body: None, mode: "smtp".into() };
            match self.appointment_mail_send(&mail_args) {
                Ok(_) => sent += 1,
                Err(e) => {
                    failed += 1;
                    errors.push(e.message);
                }
            }
        }
        Ok(json!({ "sent": sent, "failed": failed, "errors": errors }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vienna_dst_transitions_match_utc() {
        // Winter (CET = UTC+1)
        assert_eq!(vienna_to_utc("2026-01-15", 9 * 60).as_deref(), Some("20260115T080000Z"));
        // Summer (CEST = UTC+2)
        assert_eq!(vienna_to_utc("2026-07-15", 9 * 60).as_deref(), Some("20260715T070000Z"));
        // 2026 spring forward: last Sunday of March is 2026-03-29
        assert_eq!(vienna_to_utc("2026-03-29", 1 * 60 + 30).as_deref(), Some("20260329T003000Z"));
        // Non-existent 02:30 shifts +1h to 03:30 CEST = 01:30 UTC
        assert_eq!(vienna_to_utc("2026-03-29", 2 * 60 + 30).as_deref(), Some("20260329T013000Z"));
        assert_eq!(vienna_to_utc("2026-03-29", 3 * 60 + 30).as_deref(), Some("20260329T013000Z"));
        // 2026 autumn fall back: last Sunday of October is 2026-10-25
        assert_eq!(vienna_to_utc("2026-10-25", 2 * 60 + 30).as_deref(), Some("20261025T003000Z")); // first pass (CEST)
        assert_eq!(vienna_to_utc("2026-10-25", 3 * 60 + 30).as_deref(), Some("20261025T023000Z")); // CET
    }

    #[test]
    fn ics_folding_respects_utf8_and_75_octets() {
        let long = format!("SUMMARY:{}", "Österreichische Psychotherapie ".repeat(5));
        let folded = ics_fold(&long);
        for part in folded.split("\r\n") {
            assert!(part.len() <= 75, "line too long: {} bytes", part.len());
        }
        assert_eq!(folded.replace("\r\n ", ""), long);
    }

    #[test]
    fn ics_never_contains_internal_note() {
        let a = Appointment {
            date: "2026-06-10".into(),
            start_time: "10:00".into(),
            minutes: 50,
            location: "praxis".into(),
            note: "STRENG GEHEIME DIAGNOSE".into(),
            ..Appointment::default()
        };
        let ics = build_ics(&[("uid1".into(), a, "Termin".into())], "Praxis");
        assert!(ics.contains("DTSTART:20260610T080000Z"));
        assert!(ics.contains("DTEND:20260610T085000Z"));
        assert!(ics.contains("SUMMARY:Termin"));
        assert!(!ics.contains("STRENG GEHEIME"));
    }

    #[test]
    fn ics_escape_handles_cr_and_control_chars() {
        assert_eq!(ics_escape("A\r\nB\rC\nD"), "A\\nB\\nC\\nD");
        assert_eq!(ics_escape("a;b,c\\d\x00\x07\x1b\t"), "a\\;b\\,c\\\\d");
    }
}
