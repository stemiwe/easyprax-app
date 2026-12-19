//! Mail over the practice's own SMTP mailbox (design section 9).
//!
//! Always encrypted (implicit TLS or STARTTLS), certificates always verified against the bundled Mozilla
//! roots, never a fallback to plaintext: without a verified TLS channel neither the password nor the mail
//! leaves the device.

use std::error::Error as StdError;
use std::sync::mpsc;
use std::time::Duration;

use lettre::address::{Address, Envelope};
use lettre::message::header::ContentType;
use lettre::message::{Attachment as LettreAttachment, Mailbox, Message, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{SmtpConnection, TlsParameters};
use lettre::transport::smtp::commands::{Data, Mail as MailCommand, Rcpt};
use lettre::transport::smtp::extension::{ClientId, MailParameter};
use serde::{Deserialize, Serialize};

/// Longest wait for one network step (connect, one reply).
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest time `send` blocks altogether.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);

/// How the connection is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SmtpSecurity {
    /// Plain connection upgraded with STARTTLS before anything else is sent (usually port 587).
    StartTls,
    /// TLS from the first byte (usually port 465).
    Tls,
}

/// The practice's mailbox settings.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpConfig {
    /// Server name as in its certificate, e.g. "mail.example.at".
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    /// Login name (usually the mail address).
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for SmtpConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("user", &self.user)
            .field("password", &"***")
            .finish()
    }
}

/// A file sent along.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// File name the recipient sees, e.g. "Rechnung_2026017.pdf".
    pub filename: String,
    /// MIME type, e.g. "application/pdf".
    pub mime: String,
    pub data: Vec<u8>,
}

/// One mail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mail {
    /// Sender name shown to the recipient, e.g. "Praxis Muster"; may be empty.
    pub from_name: String,
    /// Sender address.
    pub from_email: String,
    /// Recipient address.
    pub to: String,
    /// Address that gets a blind copy (the practice's own); never appears in the headers.
    pub bcc: Option<String>,
    pub subject: String,
    /// Plain text, UTF-8.
    pub body: String,
    pub attachment: Option<Attachment>,
}

/// Why a mail was not sent. `detail` is the raw technical text (SMTP reply or error chain) for the mail log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum MailError {
    /// An address, the attachment type or another part of the mail itself is invalid; nothing was sent.
    #[error("invalid mail: {0}")]
    Message(String),
    /// Server not reachable: wrong host or port, no network, timeout.
    #[error("connection failed: {0}")]
    Connection(String),
    /// No verified encryption: certificate invalid or for another name, no STARTTLS, handshake failed.
    #[error("TLS failed: {0}")]
    Tls(String),
    /// The server refused user name or password.
    #[error("authentication failed: {0}")]
    Authentication(String),
    /// The server refused the sender address.
    #[error("sender rejected: {0}")]
    Sender(String),
    /// The server refused a recipient address (named in the detail).
    #[error("recipient rejected: {0}")]
    Recipient(String),
    /// Anything else, e.g. the server refused the message content or dropped the connection midway.
    #[error("sending failed: {0}")]
    Other(String),
}

impl MailError {
    /// The raw technical text.
    pub fn detail(&self) -> &str {
        match self {
            Self::Message(d)
            | Self::Connection(d)
            | Self::Tls(d)
            | Self::Authentication(d)
            | Self::Sender(d)
            | Self::Recipient(d)
            | Self::Other(d) => d,
        }
    }

    /// One German sentence for the user; show `detail()` below it.
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Message(_) => "Die E-Mail konnte nicht erstellt werden. Bitte prüfen Sie die E-Mail-Adressen.",
            Self::Connection(_) => "Der Mailserver ist nicht erreichbar. Bitte prüfen Sie Server, Port und Ihre Internetverbindung.",
            Self::Tls(_) => "Die Verbindung zum Mailserver konnte nicht sicher verschlüsselt werden. Die E-Mail wurde nicht gesendet.",
            Self::Authentication(_) => "Der Mailserver hat die Anmeldung abgelehnt. Bitte prüfen Sie Benutzername und Passwort.",
            Self::Sender(_) => "Der Mailserver hat die Absender-Adresse abgelehnt.",
            Self::Recipient(_) => "Der Mailserver hat die Empfänger-Adresse abgelehnt.",
            Self::Other(_) => "Die E-Mail konnte nicht gesendet werden.",
        }
    }
}

/// Header values must stay on one line.
fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

fn address(text: &str, what: &str) -> Result<Address, MailError> {
    text.trim().parse::<Address>().map_err(|e| MailError::Message(format!("{what} {text:?}: {e}")))
}

fn random_hex() -> Result<String, MailError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| MailError::Other(format!("no random numbers: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn compose(mail: &Mail) -> Result<Message, MailError> {
    let from = address(&mail.from_email, "sender address")?;
    let to = address(&mail.to, "recipient address")?;
    let mut recipients = vec![to.clone()];
    if let Some(bcc) = mail.bcc.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
        let bcc = address(bcc, "copy address")?;
        if !recipients.contains(&bcc) {
            recipients.push(bcc);
        }
    }
    // The blind copy exists only in the envelope: no Bcc header is ever written.
    let envelope = Envelope::new(Some(from.clone()), recipients).map_err(|e| MailError::Message(e.to_string()))?;
    let from_name = one_line(&mail.from_name);
    let builder = Message::builder()
        .from(Mailbox::new(if from_name.is_empty() { None } else { Some(from_name) }, from.clone()))
        .to(Mailbox::new(None, to))
        .subject(one_line(&mail.subject))
        // own id: lettre would put the machine's host name (or "localhost") into it
        .message_id(Some(format!("<{}@{}>", random_hex()?, from.domain())))
        .envelope(envelope);

    let text = SinglePart::plain(mail.body.replace("\r\n", "\n").replace('\n', "\r\n"));
    let message = match &mail.attachment {
        None => builder.singlepart(text),
        Some(attachment) => {
            let mime = ContentType::parse(attachment.mime.trim())
                .map_err(|e| MailError::Message(format!("attachment type {:?}: {e}", attachment.mime)))?;
            let filename: String = one_line(&attachment.filename).chars().filter(|c| !matches!(c, '/' | '\\' | '"')).collect();
            if filename.is_empty() {
                return Err(MailError::Message("attachment without file name".into()));
            }
            let part = LettreAttachment::new(filename).body(attachment.data.clone(), mime);
            builder.multipart(MultiPart::mixed().singlepart(text).singlepart(part))
        }
    };
    message.map_err(|e| MailError::Message(e.to_string()))
}

/// The mail as RFC 5322 bytes, exactly as [`send`] transmits it (without the blind-copy address).
pub fn build_message(mail: &Mail) -> Result<Vec<u8>, MailError> {
    Ok(compose(mail)?.formatted())
}

/// The whole error chain in one line.
fn chain(error: &dyn StdError) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(inner) = source {
        let part = inner.to_string();
        if !text.contains(&part) {
            text.push_str(": ");
            text.push_str(&part);
        }
        source = inner.source();
    }
    text
}

/// Did the connection fail below TLS (refused, unreachable, timeout, name not found)?
fn is_network(error: &lettre::transport::smtp::Error) -> bool {
    use std::io::ErrorKind as K;
    if error.is_timeout() {
        return true;
    }
    let mut source = error.source();
    while let Some(inner) = source {
        if let Some(io) = inner.downcast_ref::<std::io::Error>() {
            // A handshake failure arrives as InvalidData/Other/UnexpectedEof wrapped in io::Error: not network.
            let network = matches!(
                io.kind(),
                K::ConnectionRefused
                    | K::ConnectionReset
                    | K::ConnectionAborted
                    | K::NotConnected
                    | K::AddrNotAvailable
                    | K::NetworkUnreachable
                    | K::HostUnreachable
                    | K::NetworkDown
                    | K::TimedOut
                    | K::BrokenPipe
            );
            // getaddrinfo failures have no kind of their own
            let lookup = io.raw_os_error().is_none()
                && io.get_ref().is_none_or(|e| !e.to_string().to_lowercase().contains("certificate"))
                && io.to_string().to_lowercase().contains("lookup");
            return network || lookup;
        }
        source = inner.source();
    }
    chain(error).contains("could not resolve")
}

fn deliver(config: &SmtpConfig, envelope: &Envelope, bytes: &[u8]) -> Result<(), MailError> {
    let host = config.host.trim();
    let hello = ClientId::Domain("localhost".into()); // nothing about this machine
    // Default parameters: certificate and host name are verified, TLS 1.2 or newer.
    let tls = TlsParameters::new_rustls(host.to_string()).map_err(|e| MailError::Tls(chain(&e)))?;

    let mut conn = match config.security {
        SmtpSecurity::Tls => SmtpConnection::connect((host, config.port), Some(STEP_TIMEOUT), &hello, Some(&tls), None)
            .map_err(|e| if is_network(&e) { MailError::Connection(chain(&e)) } else { MailError::Tls(chain(&e)) })?,
        SmtpSecurity::StartTls => {
            let mut conn = SmtpConnection::connect((host, config.port), Some(STEP_TIMEOUT), &hello, None, None)
                .map_err(|e| MailError::Connection(chain(&e)))?;
            if !conn.can_starttls() {
                conn.abort();
                return Err(MailError::Tls("the server does not offer STARTTLS".into()));
            }
            if let Err(e) = conn.starttls(&tls, &hello) {
                conn.abort();
                return Err(MailError::Tls(chain(&e)));
            }
            conn
        }
    };
    if !conn.is_encrypted() {
        conn.abort();
        return Err(MailError::Tls("the connection is not encrypted".into()));
    }

    let fail = |conn: &mut SmtpConnection, error: MailError| {
        conn.abort();
        Err(error)
    };
    let credentials = Credentials::new(config.user.clone(), config.password.clone());
    if let Err(e) = conn.auth(&[Mechanism::Plain, Mechanism::Login], &credentials) {
        let error = if e.is_permanent() || e.is_transient() || e.is_client() {
            MailError::Authentication(chain(&e))
        } else {
            MailError::Other(chain(&e))
        };
        return fail(&mut conn, error);
    }

    let mut parameters = Vec::new();
    let ascii = |a: &Address| a.to_string().is_ascii();
    if !envelope.from().is_none_or(ascii) || !envelope.to().iter().all(ascii) {
        parameters.push(MailParameter::SmtpUtfEight);
    }
    if let Err(e) = conn.command(MailCommand::new(envelope.from().cloned(), parameters)) {
        let error = if e.status().is_some() { MailError::Sender(chain(&e)) } else { MailError::Other(chain(&e)) };
        return fail(&mut conn, error);
    }
    for recipient in envelope.to() {
        if let Err(e) = conn.command(Rcpt::new(recipient.clone(), vec![])) {
            let error = if e.status().is_some() {
                MailError::Recipient(format!("{recipient}: {}", chain(&e)))
            } else {
                MailError::Other(chain(&e))
            };
            return fail(&mut conn, error);
        }
    }
    if let Err(e) = conn.command(Data) {
        return fail(&mut conn, MailError::Other(chain(&e)));
    }
    if let Err(e) = conn.message(bytes) {
        return fail(&mut conn, MailError::Other(chain(&e)));
    }
    let _ = conn.quit(); // the mail is accepted; a lost goodbye changes nothing
    Ok(())
}

/// Sends the mail and returns once the server has accepted it for all recipients (or refused it).
///
/// Blocking; at most 30 s (10 s per network step). Call it off the UI thread.
pub fn send(config: &SmtpConfig, mail: &Mail) -> Result<(), MailError> {
    let message = compose(mail)?;
    let envelope = message.envelope().clone();
    let bytes = message.formatted();
    if config.host.trim().is_empty() {
        return Err(MailError::Connection("no mail server set".into()));
    }

    // The steps have their own timeouts, but only a watchdog bounds the sum (slow DNS, many addresses,
    // a server that answers every step just in time).
    let (tx, rx) = mpsc::channel();
    let config = config.clone();
    std::thread::Builder::new()
        .name("easyprax-smtp".into())
        .spawn(move || {
            let _ = tx.send(deliver(&config, &envelope, &bytes));
        })
        .map_err(|e| MailError::Other(format!("no thread: {e}")))?;
    match rx.recv_timeout(TOTAL_TIMEOUT) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            Err(MailError::Connection(format!("no result after {} s", TOTAL_TIMEOUT.as_secs())))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(MailError::Other("the sending thread died".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    fn mail() -> Mail {
        Mail {
            from_name: "Praxis Müller".into(),
            from_email: "rechnungen@praxis-example.at".into(),
            to: "nina.beispiel@example.org".into(),
            bcc: Some("kopie@praxis-example.at".into()),
            subject: "Rechnung Nr. 2026017 für Jänner – schöne Grüße".into(),
            body: "Sehr geehrte Frau Beispiel,\n\nanbei die Rechnung über 160,00 €.\n\nFreundliche Grüße\nMaria Müller\n".into(),
            attachment: Some(Attachment {
                filename: "Rechnung_2026017.pdf".into(),
                mime: "application/pdf".into(),
                data: (0..=255u8).cycle().take(5000).collect(),
            }),
        }
    }

    fn config(port: u16, security: SmtpSecurity) -> SmtpConfig {
        SmtpConfig { host: "127.0.0.1".into(), port, security, user: "rechnungen@praxis-example.at".into(), password: "geheim-123".into() }
    }

    /// Header block with folded lines joined, and the body.
    fn split(bytes: &[u8]) -> (String, String) {
        let text = String::from_utf8(bytes.to_vec()).expect("7-bit clean message");
        let (head, body) = text.split_once("\r\n\r\n").expect("header/body separator");
        (head.replace("\r\n ", " ").replace("\r\n\t", " "), body.to_string())
    }

    fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.split("\r\n").find_map(|line| {
            let (n, v) = line.split_once(':')?;
            n.eq_ignore_ascii_case(name).then_some(v.trim())
        })
    }

    fn b64(data: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
            out.push(T[(n >> 18) as usize & 63] as char);
            out.push(T[(n >> 12) as usize & 63] as char);
            out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
            out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
        }
        out
    }

    fn unb64(text: &str) -> Vec<u8> {
        let val = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        let clean: Vec<u8> = text.bytes().filter(|c| c.is_ascii_alphanumeric() || *c == b'+' || *c == b'/').collect();
        let mut out = Vec::new();
        for chunk in clean.chunks(4) {
            let mut n = 0u32;
            for (i, c) in chunk.iter().enumerate() {
                n |= (val(*c) as u32) << (18 - 6 * i);
            }
            out.push((n >> 16) as u8);
            if chunk.len() > 2 {
                out.push((n >> 8) as u8);
            }
            if chunk.len() > 3 {
                out.push(n as u8);
            }
        }
        out
    }

    #[test]
    fn headers_of_a_message() {
        let bytes = build_message(&mail()).unwrap();
        assert!(bytes.is_ascii(), "message must be 7-bit clean");
        let (head, _) = split(&bytes);
        assert_eq!(header(&head, "To"), Some("nina.beispiel@example.org"));
        let from = header(&head, "From").unwrap();
        assert!(from.ends_with("<rechnungen@praxis-example.at>"), "{from}");
        assert!(from.contains("=?utf-8?") || from.contains("=?UTF-8?"), "name with umlaut must be an encoded word: {from}");
        assert!(header(&head, "Date").is_some());
        assert_eq!(header(&head, "MIME-Version"), Some("1.0"));
        let id = header(&head, "Message-ID").unwrap();
        assert!(id.starts_with('<') && id.ends_with("@praxis-example.at>"), "{id}");
        assert!(header(&head, "Content-Type").unwrap().starts_with("multipart/mixed"));
        assert_ne!(header(&split(&build_message(&mail()).unwrap()).0, "Message-ID"), Some(id));
    }

    #[test]
    fn subject_with_umlauts_is_encoded_utf8() {
        let (head, _) = split(&build_message(&mail()).unwrap());
        let subject = header(&head, "Subject").unwrap();
        assert!(subject.is_ascii());
        // decode the RFC 2047 words (lettre writes base64 "B" words) and compare
        // (white space between two encoded words does not count, RFC 2047 6.2)
        let mut decoded = Vec::new();
        let mut last_encoded = false;
        for (n, word) in subject.split_whitespace().enumerate() {
            let parts: Vec<&str> = word.split('?').collect();
            let encoded = parts.len() == 5 && parts[0] == "=" && parts[1].eq_ignore_ascii_case("utf-8") && parts[2].eq_ignore_ascii_case("b");
            if n > 0 && !(encoded && last_encoded) {
                decoded.push(b' ');
            }
            if encoded {
                decoded.extend(unb64(parts[3]));
            } else {
                assert!(!word.contains("=?"), "unexpected encoding: {word}");
                decoded.extend(word.as_bytes());
            }
            last_encoded = encoded;
        }
        assert_eq!(String::from_utf8(decoded).unwrap(), "Rechnung Nr. 2026017 für Jänner – schöne Grüße", "raw: {subject}");
    }

    #[test]
    fn bcc_is_only_in_the_envelope() {
        let message = compose(&mail()).unwrap();
        let text = String::from_utf8(message.formatted()).unwrap();
        assert!(!text.to_lowercase().contains("bcc"));
        assert!(!text.contains("kopie@praxis-example.at"));
        let recipients: Vec<String> = message.envelope().to().iter().map(|a| a.to_string()).collect();
        assert_eq!(recipients, vec!["nina.beispiel@example.org", "kopie@praxis-example.at"]);
        assert_eq!(message.envelope().from().unwrap().to_string(), "rechnungen@praxis-example.at");

        let none = Mail { bcc: None, ..mail() };
        assert_eq!(compose(&none).unwrap().envelope().to().len(), 1);
        let same = Mail { bcc: Some("nina.beispiel@example.org".into()), ..mail() };
        assert_eq!(compose(&same).unwrap().envelope().to().len(), 1);
    }

    #[test]
    fn attachment_is_present_and_base64() {
        let m = mail();
        let (head, body) = split(&build_message(&m).unwrap());
        let content_type = header(&head, "Content-Type").unwrap();
        let boundary = content_type.split("boundary=").nth(1).unwrap().trim_matches('"');
        let parts: Vec<&str> = body.split(&format!("--{boundary}")).collect();
        assert_eq!(parts.len(), 4, "preamble, text, attachment, end"); // "", text, pdf, "--"

        let (text_head, text_body) = parts[1].trim_start().split_once("\r\n\r\n").unwrap();
        assert!(text_head.to_lowercase().contains("text/plain; charset=utf-8"), "{text_head}");
        let encoding = header(text_head, "Content-Transfer-Encoding").unwrap().to_lowercase();
        let decoded = match encoding.as_str() {
            "base64" => String::from_utf8(unb64(text_body)).unwrap(),
            "quoted-printable" => {
                let joined = text_body.replace("=\r\n", "");
                let raw = joined.as_bytes();
                let mut out = Vec::new();
                let mut i = 0;
                while i < raw.len() {
                    if raw[i] == b'=' && i + 2 < raw.len() {
                        out.push(u8::from_str_radix(&joined[i + 1..i + 3], 16).unwrap());
                        i += 3;
                    } else {
                        out.push(raw[i]);
                        i += 1;
                    }
                }
                String::from_utf8(out).unwrap()
            }
            other => panic!("8-bit text must be encoded, got {other}"),
        };
        assert!(decoded.contains("anbei die Rechnung über 160,00 €.") && decoded.contains("Freundliche Grüße"), "{decoded}");

        let (pdf_head, pdf_body) = parts[2].trim_start().split_once("\r\n\r\n").unwrap();
        let pdf_head = pdf_head.replace("\r\n ", " ");
        assert_eq!(header(&pdf_head, "Content-Type"), Some("application/pdf"));
        assert_eq!(header(&pdf_head, "Content-Transfer-Encoding").map(str::to_lowercase).as_deref(), Some("base64"));
        let disposition = header(&pdf_head, "Content-Disposition").unwrap();
        assert!(disposition.starts_with("attachment") && disposition.contains("Rechnung_2026017.pdf"), "{disposition}");
        let data = &m.attachment.as_ref().unwrap().data;
        assert_eq!(&unb64(pdf_body), data);
        let lines: Vec<&str> = pdf_body.trim().split("\r\n").collect();
        assert!(lines.iter().all(|l| l.len() <= 76));
        assert_eq!(lines.concat(), b64(data));
    }

    #[test]
    fn mail_without_attachment_is_a_single_part() {
        let m = Mail { attachment: None, from_name: String::new(), ..mail() };
        let (head, _) = split(&build_message(&m).unwrap());
        assert!(header(&head, "Content-Type").unwrap().to_lowercase().starts_with("text/plain"));
        assert_eq!(header(&head, "From"), Some("rechnungen@praxis-example.at"));
    }

    #[test]
    fn header_injection_and_bad_addresses() {
        let m = Mail { subject: "Rechnung\r\nBcc: boese@example.com\nX-Evil: 1".into(), from_name: "Praxis\r\nX-Evil: 2".into(), ..mail() };
        let (head, _) = split(&build_message(&m).unwrap());
        assert!(header(&head, "X-Evil").is_none() && header(&head, "Bcc").is_none(), "{head}");

        for (field, m) in [
            ("to", Mail { to: "keine adresse".into(), ..mail() }),
            ("to", Mail { to: "a@b.at\r\nRCPT TO:<x@y.at>".into(), ..mail() }),
            ("to", Mail { to: String::new(), ..mail() }),
            ("from", Mail { from_email: "praxis".into(), ..mail() }),
            ("bcc", Mail { bcc: Some("x@".into()), ..mail() }),
            ("mime", Mail { attachment: Some(Attachment { mime: "kein typ".into(), ..mail().attachment.unwrap() }), ..mail() }),
            ("filename", Mail { attachment: Some(Attachment { filename: "//".into(), ..mail().attachment.unwrap() }), ..mail() }),
        ] {
            assert!(matches!(build_message(&m), Err(MailError::Message(_))), "{field}");
            assert!(matches!(send(&config(1, SmtpSecurity::Tls), &m), Err(MailError::Message(_))), "{field}");
        }
        // an empty blind copy is no blind copy
        assert!(build_message(&Mail { bcc: Some("  ".into()), ..mail() }).is_ok());
    }

    #[test]
    fn closed_port_is_a_connection_error_quickly() {
        let port = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        for security in [SmtpSecurity::StartTls, SmtpSecurity::Tls] {
            let start = Instant::now();
            let result = send(&config(port, security), &mail());
            assert!(matches!(result, Err(MailError::Connection(_))), "{security:?}: {result:?}");
            assert!(start.elapsed() < Duration::from_secs(5));
            assert!(!result.unwrap_err().detail().is_empty());
        }
        let unknown = SmtpConfig { host: "mail.invalid".into(), ..config(587, SmtpSecurity::StartTls) };
        assert!(matches!(send(&unknown, &mail()), Err(MailError::Connection(_))));
        let empty = SmtpConfig { host: " ".into(), ..config(587, SmtpSecurity::StartTls) };
        assert!(matches!(send(&empty, &mail()), Err(MailError::Connection(_))));
    }

    /// A one-connection SMTP server without TLS. `starttls`: advertise STARTTLS, accept it, then answer the
    /// handshake with garbage. Returns the port and everything the client sent.
    fn fake_plaintext_server(starttls: bool) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else { return };
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let _ = stream.write_all(b"220 fake.example ESMTP\r\n");
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(n) if n > 0 => {}
                    _ => break,
                }
                // a TLS ClientHello is not text: read_line returns an error for it, or a lossy line
                log.lock().unwrap().push(line.trim_end().to_string());
                let upper = line.to_uppercase();
                let reply: &[u8] = if upper.starts_with("EHLO") {
                    if starttls {
                        b"250-fake.example\r\n250-STARTTLS\r\n250 AUTH PLAIN LOGIN\r\n"
                    } else {
                        b"250-fake.example\r\n250 AUTH PLAIN LOGIN\r\n"
                    }
                } else if upper.starts_with("STARTTLS") && starttls {
                    let _ = stream.write_all(b"220 go ahead\r\n");
                    let mut hello = [0u8; 16];
                    let _ = reader.read(&mut hello);
                    let _ = stream.write_all(b"this is not TLS at all, sorry\r\n");
                    break;
                } else if upper.starts_with("QUIT") {
                    let _ = stream.write_all(b"221 bye\r\n");
                    break;
                } else {
                    b"250 ok\r\n"
                };
                if stream.write_all(reply).is_err() {
                    break;
                }
            }
        });
        (port, seen)
    }

    fn assert_no_secrets(seen: &Arc<Mutex<Vec<String>>>) {
        std::thread::sleep(Duration::from_millis(100));
        let lines = seen.lock().unwrap().clone();
        let all = lines.join("\n");
        for forbidden in ["AUTH", "MAIL FROM", "RCPT", "DATA", "geheim", "Z2VoZWltLTEyMw", "Rechnung", "nina"] {
            assert!(!all.contains(forbidden), "{forbidden:?} was sent over plaintext: {lines:?}");
        }
    }

    #[test]
    fn plaintext_only_server_is_refused_with_starttls() {
        let (port, seen) = fake_plaintext_server(false);
        let start = Instant::now();
        let result = send(&config(port, SmtpSecurity::StartTls), &mail());
        assert!(matches!(result, Err(MailError::Tls(_))), "{result:?}");
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_no_secrets(&seen);
        assert!(seen.lock().unwrap().iter().any(|l| l.starts_with("EHLO")));
    }

    #[test]
    fn plaintext_only_server_is_refused_with_implicit_tls() {
        let (port, seen) = fake_plaintext_server(false);
        let result = send(&config(port, SmtpSecurity::Tls), &mail());
        assert!(matches!(result, Err(MailError::Tls(_))), "{result:?}");
        assert_no_secrets(&seen);
    }

    #[test]
    fn broken_starttls_handshake_is_refused() {
        let (port, seen) = fake_plaintext_server(true);
        let result = send(&config(port, SmtpSecurity::StartTls), &mail());
        assert!(matches!(result, Err(MailError::Tls(_))), "{result:?}");
        assert_no_secrets(&seen);
    }

    #[test]
    fn errors_have_german_messages_and_hide_the_password() {
        let e = MailError::Authentication("permanent error (535): 5.7.8 Error: authentication failed".into());
        assert!(e.user_message().contains("Benutzername und Passwort"));
        assert_eq!(e.detail(), "permanent error (535): 5.7.8 Error: authentication failed");
        assert_eq!(serde_json::to_string(&MailError::Tls("x".into())).unwrap(), r#"{"kind":"tls","detail":"x"}"#);
        assert!(!format!("{:?}", config(1, SmtpSecurity::Tls)).contains("geheim"));
    }
}
