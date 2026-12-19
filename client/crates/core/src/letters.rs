//! Short letters on the practice letterhead (Stefan 2026-12-08):
//!
//! - **Zeitbestätigung** of a session: client name, date, time or length; never a diagnosis or anything about
//!   the treatment. Made on request, stored as an attachment of the session (a blob like every file).
//! - **Informationen für Klient:in**: the client's free text as a PDF inside an AES-256 encrypted ZIP (password =
//!   the client's invoice password), sent like an invoice (SMTP of the practice, mail log) or handed to the
//!   user's mail program ("Als Mail öffnen").

use std::io::{Cursor, Write};

use easyprax_docs::{letter_pdf, Attachment, DocError, LetterDoc, Mail};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::blobs;
use crate::domain::client::{load_client, Client};
use crate::domain::practice::{load_practice, Practice};
use crate::domain::session::{self, load_session};
use crate::domain::settings::{self, MailLog};
use crate::domain::Ctx;
use crate::error::{err, fail, internal, invalid, Result};
use crate::invoices::{image, log_text, mail_failure, smtp_config, template_of};
use crate::util::{b64, german_date, today};
use crate::Core;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ConfirmationArgs {
    pub(crate) session_id: String,
    /// Start of the session, "HH:MM"; empty = only the date and the length are printed.
    #[serde(default)]
    pub(crate) start: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct InfoArgs {
    pub(crate) client_id: String,
}

/// The practice's letter with its head, font and (optionally) stamp / signature.
fn letter(ctx: &Ctx, practice: &Practice, title: String, paragraphs: Vec<String>, signature: bool) -> Result<Vec<u8>> {
    let doc = LetterDoc {
        letterhead: practice.letterhead.lines().map(str::to_string).collect(),
        registration_note: practice.printed_note(),
        logo: image(ctx, &practice.logo)?,
        signature: if signature { image(ctx, &practice.signature)? } else { None },
        signature_align: practice.signature_align.clone(),
        font: practice.invoice_font.clone(),
        title,
        date: german_date(&today()),
        paragraphs,
    };
    letter_pdf(&doc).map_err(|e| match e {
        DocError::Image(_) => err("invalid", "Logo oder Unterschrift lassen sich nicht einfügen: bitte ein PNG- oder JPEG-Bild hochladen (Einstellungen)."),
        other => internal(format!("PDF ({other})")),
    })
}

/// "HH:MM" as minutes after midnight.
fn clock(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && text.trim().len() == 5).then_some(h * 60 + m)
}

fn hhmm(minutes: u32) -> String {
    let m = minutes % (24 * 60);
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// "Frau Anna Beispiel", "Herr …", or the name alone (neutral / no gender).
fn who(client: &Client) -> String {
    match client.gender.as_str() {
        "F" => format!("Frau {}", client.full_name()),
        "M" => format!("Herr {}", client.full_name()),
        _ => client.full_name(),
    }
}

/// The sentence of the Zeitbestätigung: date and time (from start + length), or date and length.
pub(crate) fn confirmation_sentence(client: &Client, date: &str, start: Option<u32>, minutes: Option<u32>) -> String {
    let when = match (start, minutes.filter(|m| *m > 0)) {
        (Some(s), Some(m)) => format!("am {} von {} bis {} Uhr einen Termin", german_date(date), hhmm(s), hhmm(s + m)),
        (Some(s), None) => format!("am {} um {} Uhr einen Termin", german_date(date), hhmm(s)),
        (None, Some(m)) => format!("am {} einen Termin (Dauer: {m} Minuten)", german_date(date)),
        (None, None) => format!("am {} einen Termin", german_date(date)),
    };
    format!("Hiermit bestätige ich, dass {} {when} in meiner Praxis wahrgenommen hat.", who(client))
}

/// Subject, body and attachment name of the information mail; "Du" when the client's mail template is informal.
fn info_texts(ctx: &Ctx, client: &Client, practice: &Practice) -> Result<(String, String, String)> {
    let template = template_of(ctx, client)?;
    let informal = template.as_ref().is_some_and(|t| t.informal);
    let sender = if practice.sender_name.trim().is_empty() { practice.name.trim() } else { practice.sender_name.trim() };
    let anrede = client.anrede(template.as_ref());
    let body = if informal {
        format!(
            "{anrede},\n\nim Anhang findest du Informationen für dich als passwortgeschützte ZIP-Datei. Das Passwort ist \
             dasselbe wie für deine Rechnungen. Zum Öffnen braucht es ein Programm, das verschlüsselte ZIP-Dateien \
             kennt (z. B. 7-Zip).\n\nLiebe Grüße\n{sender}"
        )
    } else {
        format!(
            "{anrede},\n\nim Anhang finden Sie Informationen für Sie als passwortgeschützte ZIP-Datei. Das Passwort ist \
             dasselbe wie für Ihre Rechnungen. Zum Öffnen braucht es ein Programm, das verschlüsselte ZIP-Dateien \
             kennt (z. B. 7-Zip).\n\nMit freundlichen Grüßen\n{sender}"
        )
    };
    let subject = if sender.is_empty() { "Informationen".to_string() } else { format!("Informationen von {sender}") };
    Ok((subject, practice.signed(&body), "Informationen.zip".into()))
}

/// The information text as a PDF (no signature: it is no confirmation).
fn info_pdf(ctx: &Ctx, client: &Client, practice: &Practice) -> Result<Vec<u8>> {
    let text = client.client_info.trim();
    if text.is_empty() {
        return invalid("In der Akte stehen noch keine Informationen (Bearbeiten → Informationen).");
    }
    // Blank lines separate paragraphs.
    let paragraphs: Vec<String> = text.replace("\r\n", "\n").split("\n\n").map(|p| p.trim_matches('\n').to_string()).filter(|p| !p.trim().is_empty()).collect();
    letter(ctx, practice, format!("Informationen für {}", client.full_name()), paragraphs, false)
}

/// `name` with `data` inside a ZIP, the entry AES-256 encrypted (WinZip AE-2) with `password`.
pub(crate) fn encrypted_zip(name: &str, data: &[u8], password: &str) -> Result<Vec<u8>> {
    use zip::write::SimpleFileOptions;
    if password.is_empty() {
        return invalid("In der Akte fehlt das Passwort für Rechnungen.");
    }
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .with_aes_encryption(zip::AesMode::Aes256, password);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let failed = |e: &dyn std::fmt::Display| internal(format!("ZIP ({e})"));
    zip.start_file(name, options).map_err(|e| failed(&e))?;
    zip.write_all(data).map_err(|e| failed(&e))?;
    Ok(zip.finish().map_err(|e| failed(&e))?.into_inner())
}

/// What may stop the information mail before anything is built.
fn info_ready(ctx: &Ctx, client_id: &str, need_email: bool) -> Result<()> {
    let client = load_client(ctx, client_id)?;
    if client.client_info.trim().is_empty() {
        return invalid("In der Akte stehen noch keine Informationen (Bearbeiten → Informationen).");
    }
    if need_email && client.email.is_empty() {
        return fail("no_email", "In der Akte ist keine E-Mail-Adresse eingetragen.");
    }
    if client.invoice_password.is_empty() {
        return invalid("In der Akte fehlt das Passwort für Rechnungen.");
    }
    Ok(())
}

impl Core {
    /// "Zeitbestätigung erstellen": the PDF, stored as a file of the session; answers the session, the new file and the PDF.
    pub(crate) fn session_time_confirmation(&self, args: &ConfirmationArgs) -> Result<Value> {
        let start = match args.start.trim() {
            "" => None,
            text => Some(clock(text).ok_or_else(|| err("invalid", "Beginn: bitte eine Uhrzeit wie 10:00 eingeben (oder leer lassen)."))?),
        };
        self.ensure_images()?;
        self.write(|ctx| {
            let s = load_session(ctx, &args.session_id)?;
            let client = load_client(ctx, &s.client_id)?;
            let practice = load_practice(ctx)?;
            let sentence = confirmation_sentence(&client, &s.date, start, s.minutes);
            let pdf = letter(ctx, &practice, "Zeitbestätigung".into(), vec![sentence], true)?;
            let reference = blobs::put(ctx.conn(), ctx.data_dir, &format!("Zeitbestätigung-{}.pdf", s.date), "application/pdf", &pdf)?;
            let mut files: Vec<Value> = s.files.iter().filter_map(|f| f.get("id")).map(|id| json!({ "id": id })).collect();
            files.push(json!({ "id": reference.get("id").cloned().unwrap_or(Value::Null) }));
            let patch: Map<String, Value> = [("files".to_string(), Value::Array(files))].into_iter().collect();
            let saved = session::save(ctx, Some(&args.session_id), &patch)?;
            Ok(json!({ "session": saved, "file": blobs::public_ref(&reference), "pdf": b64(&pdf) }))
        })
    }

    /// The information PDF as the client gets it (inside the ZIP), for the preview.
    pub(crate) fn client_info_pdf(&self, args: &InfoArgs) -> Result<Value> {
        self.ensure_images()?;
        let pdf = self.read(|ctx| info_pdf(ctx, &load_client(ctx, &args.client_id)?, &load_practice(ctx)?))?;
        Ok(json!({ "pdf": b64(&pdf), "filename": "Informationen.pdf" }))
    }

    /// Sends the information text as an encrypted ZIP over the practice's SMTP mailbox (like an invoice).
    pub(crate) fn client_info_send(&self, args: &InfoArgs) -> Result<Value> {
        self.read(|ctx| {
            info_ready(ctx, &args.client_id, true)?;
            smtp_config(&load_practice(ctx)?).map(|_| ())
        })?;
        self.ensure_images()?;
        let (config, mail, copy, generation) = {
            let mut state = self.state();
            state.last_touch = std::time::Instant::now();
            let generation = state.generation;
            let ctx = state.ready()?.ctx(&self.data_dir);
            let client = load_client(&ctx, &args.client_id)?;
            let practice = load_practice(&ctx)?;
            let (subject, body, filename) = info_texts(&ctx, &client, &practice)?;
            let zip = encrypted_zip("Informationen.pdf", &info_pdf(&ctx, &client, &practice)?, &client.invoice_password)?;
            let copy = practice.mail_copy && !practice.sender_email.is_empty();
            let mail = Mail {
                from_name: practice.sender_name.clone(),
                from_email: practice.sender_email.clone(),
                to: client.email.clone(),
                bcc: copy.then(|| practice.sender_email.clone()),
                subject,
                body,
                attachment: Some(Attachment { filename, mime: "application/zip".into(), data: zip }),
            };
            (smtp_config(&practice)?, mail, copy, generation)
        };
        let sent = self.options.mailer.send(&config, &mail);
        let entry = MailLog {
            client_id: Some(args.client_id.clone()),
            recipient: mail.to.clone(),
            kind: "info".into(),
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

    /// "Als Mail öffnen": the encrypted ZIP goes to the mail program as attachment, like an invoice
    /// (`Core::invoice_mail_open`): no file is written by the core.
    pub(crate) fn client_info_mail_open(&self, args: &InfoArgs) -> Result<Value> {
        self.host.mail_program().map_err(|message| err("unsupported", message))?;
        self.read(|ctx| info_ready(ctx, &args.client_id, false))?;
        self.ensure_images()?;
        let (draft, generation) = {
            let mut state = self.state();
            state.last_touch = std::time::Instant::now();
            let generation = state.generation;
            let ctx = state.ready()?.ctx(&self.data_dir);
            let client = load_client(&ctx, &args.client_id)?;
            let practice = load_practice(&ctx)?;
            let (subject, body, _) = info_texts(&ctx, &client, &practice)?;
            let zip = encrypted_zip("Informationen.pdf", &info_pdf(&ctx, &client, &practice)?, &client.invoice_password)?;
            let short: String = client.short().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
            let filename = if short.is_empty() { "Informationen.zip".to_string() } else { format!("Informationen-{short}.zip") };
            (crate::MailDraft { from: practice.sender_email.clone(), to: client.email.clone(), subject, body, attachment_name: filename, attachment: zip }, generation)
        };
        let opened = self.host.open_mail(&draft);
        let entry = MailLog {
            client_id: Some(args.client_id.clone()),
            recipient: draft.to.clone(),
            kind: "info".into(),
            subject: draft.subject.clone(),
            ok: opened.is_ok(),
            error: opened.as_ref().err().map(|e| format!("Mailprogramm: {e}")).unwrap_or_default(),
            via: "program".into(),
            ..MailLog::default()
        };
        self.write_at(generation, |ctx| settings::add_mail_log(ctx, entry))?;
        match opened {
            Ok(()) => Ok(json!({ "to": draft.to })),
            Err(e) => fail("mail_program", format!("Das Mailprogramm ließ sich nicht öffnen ({e}).")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn client(gender: &str) -> Client {
        Client { first_name: "Anna".into(), last_name: "Beispiel".into(), gender: gender.into(), ..Client::default() }
    }

    #[test]
    fn sentence_with_time_length_or_neither() {
        let c = client("F");
        assert_eq!(
            confirmation_sentence(&c, "2026-11-12", clock("10:00"), Some(50)),
            "Hiermit bestätige ich, dass Frau Anna Beispiel am 12.11.2026 von 10:00 bis 10:50 Uhr einen Termin in meiner Praxis wahrgenommen hat."
        );
        assert!(confirmation_sentence(&client("M"), "2026-11-12", None, Some(50)).contains("Herr Anna Beispiel am 12.11.2026 einen Termin (Dauer: 50 Minuten) in"));
        assert!(confirmation_sentence(&client(""), "2026-11-12", clock("09:05"), None).contains("dass Anna Beispiel am 12.11.2026 um 09:05 Uhr einen"));
        assert!(confirmation_sentence(&client("N"), "2026-11-12", None, None).ends_with("am 12.11.2026 einen Termin in meiner Praxis wahrgenommen hat."));
        assert!(confirmation_sentence(&c, "2026-11-12", clock("23:30"), Some(50)).contains("von 23:30 bis 00:20 Uhr"));
    }

    #[test]
    fn clock_accepts_only_hh_mm() {
        assert_eq!(clock("10:00"), Some(600));
        assert_eq!(clock("00:00"), Some(0));
        for bad in ["24:00", "10:60", "1000", "9:00", "ab:cd", "10:00:00"] {
            assert_eq!(clock(bad), None, "{bad}");
        }
    }

    #[test]
    fn zip_is_aes_encrypted_and_opens_only_with_the_password() {
        let zip = encrypted_zip("Informationen.pdf", b"%PDF-1.7 geheim", "k7mp-x3qa").unwrap();
        if let Ok(dir) = std::env::var("EASYPRAX_SAMPLES") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(std::path::Path::new(&dir).join("info.zip"), &zip).unwrap(); // for a check with 7-Zip
        }
        // local file header: "encrypted" flag set and compression method 99 (WinZip AES), never ZipCrypto
        assert_eq!(&zip[0..4], b"PK\x03\x04");
        assert_eq!(zip[6] & 1, 1);
        assert_eq!(u16::from_le_bytes([zip[8], zip[9]]), 99);
        assert!(!zip.windows(6).any(|w| w == b"geheim"), "content is not in clear");
        let mut archive = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
        assert!(archive.by_index_decrypt(0, b"falsch").is_err());
        let mut file = archive.by_index_decrypt(0, b"k7mp-x3qa").unwrap();
        assert_eq!(file.name().unwrap(), "Informationen.pdf");
        let mut out = Vec::new();
        file.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"%PDF-1.7 geheim");
        drop(file);
        assert!(encrypted_zip("x.pdf", b"x", "").is_err());
    }
}
