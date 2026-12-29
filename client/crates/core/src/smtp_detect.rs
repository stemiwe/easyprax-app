//! SMTP auto-detection for Einstellungen → E-Mail:
//! 1. Offline curated provider table (Austrian / DACH / major providers)
//! 2. HTTPS Mozilla/Thunderbird Autoconfig XML (`autoconfig.<domain>`, `.well-known/autoconfig`, ISPDB)
//! 3. Fast TCP reachability probe (`mail.<domain>` / `smtp.<domain>` on ports 587 / 465)

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::error::{invalid, Result};
use crate::Core;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SmtpDetection {
    pub(crate) found: bool,
    pub(crate) host: String,
    pub(crate) port: u32,
    pub(crate) security: String,
    pub(crate) user: String,
    pub(crate) provider: String,
    pub(crate) source: String,
    pub(crate) hint: String,
}

struct Provider {
    domains: &'static [&'static str],
    host: &'static str,
    port: u32,
    security: &'static str,
    name: &'static str,
    hint: &'static str,
}

const PROVIDERS: &[Provider] = &[
    Provider { domains: &["mailbox.org"], host: "smtp.mailbox.org", port: 465, security: "tls", name: "mailbox.org", hint: "" },
    Provider { domains: &["gmx.at", "gmx.de", "gmx.net", "gmx.ch"], host: "mail.gmx.net", port: 587, security: "starttls", name: "GMX", hint: "Bei GMX muss „POP3/IMAP Zugriff erlauben“ in den GMX-Einstellungen aktiviert sein." },
    Provider { domains: &["web.de"], host: "smtp.web.de", port: 587, security: "starttls", name: "WEB.DE", hint: "Bei WEB.DE muss der Abruf über externe Programme in den Einstellungen aktiviert sein." },
    Provider { domains: &["a1.net", "aon.at"], host: "smtp.a1.net", port: 587, security: "starttls", name: "A1", hint: "" },
    Provider { domains: &["chello.at", "magenta.at", "upcmail.at"], host: "mail.magenta.at", port: 587, security: "starttls", name: "Magenta", hint: "" },
    Provider { domains: &["drei.at"], host: "smtp.drei.at", port: 587, security: "starttls", name: "Drei", hint: "" },
    Provider { domains: &["kabsi.at"], host: "mail.kabsi.at", port: 587, security: "starttls", name: "kabelplus", hint: "" },
    Provider { domains: &["liwest.at"], host: "mail.liwest.at", port: 587, security: "starttls", name: "LIWEST", hint: "" },
    Provider { domains: &["salzburg.at"], host: "mail.salzburg.at", port: 587, security: "starttls", name: "Salzburg AG", hint: "" },
    Provider { domains: &["inode.at"], host: "mail.inode.at", port: 587, security: "starttls", name: "inode / Magenta", hint: "" },
    Provider { domains: &["posteo.de", "posteo.at", "posteo.net", "posteo.ch"], host: "posteo.de", port: 587, security: "starttls", name: "Posteo", hint: "" },
    Provider { domains: &["t-online.de", "magenta.de"], host: "securesmtp.t-online.de", port: 465, security: "tls", name: "Telekom / T-Online", hint: "Bei T-Online ist ein eigenes E-Mail-Passwort nötig." },
    Provider { domains: &["gmail.com", "googlemail.com"], host: "smtp.gmail.com", port: 587, security: "starttls", name: "Gmail", hint: "Bei Gmail ist ein Google-App-Passwort (bei aktiver 2-Faktor-Anmeldung) nötig." },
    Provider { domains: &["outlook.com", "outlook.at", "outlook.de", "hotmail.com", "hotmail.at", "hotmail.de", "live.at", "live.de", "live.com"], host: "smtp-mail.outlook.com", port: 587, security: "starttls", name: "Outlook / Microsoft", hint: "Bei Microsoft-Konten ist je nach Konto ein App-Passwort erforderlich." },
    Provider { domains: &["icloud.com", "me.com", "mac.com"], host: "smtp.mail.me.com", port: 587, security: "starttls", name: "iCloud", hint: "Bei iCloud ist ein anwendungsspezifisches Passwort aus den Apple-Kontoeinstellungen nötig." },
    Provider { domains: &["yahoo.com", "yahoo.de", "yahoo.at"], host: "smtp.mail.yahoo.com", port: 465, security: "tls", name: "Yahoo", hint: "Bei Yahoo ist ein App-Passwort nötig." },
    Provider { domains: &["freenet.de"], host: "mx.freenet.de", port: 587, security: "starttls", name: "freenet", hint: "" },
    Provider { domains: &["bluewin.ch"], host: "smtpauths.bluewin.ch", port: 465, security: "tls", name: "Bluewin", hint: "" },
    Provider { domains: &["hispeed.ch"], host: "smtp.hispeed.ch", port: 587, security: "starttls", name: "hispeed", hint: "" },
    Provider { domains: &["hosttech.eu", "hosttech.at", "hosttech.ch"], host: "mail.hosttech.eu", port: 465, security: "tls", name: "hosttech", hint: "" },
    Provider { domains: &["world4you.com"], host: "smtp.world4you.com", port: 587, security: "starttls", name: "World4You", hint: "" },
    Provider { domains: &["easyname.at", "easyname.eu"], host: "smtp.easyname.eu", port: 587, security: "starttls", name: "easyname", hint: "" },
    Provider { domains: &["proton.me", "protonmail.com", "protonmail.ch", "pm.me"], host: "127.0.0.1", port: 1025, security: "starttls", name: "Proton Mail", hint: "Proton Mail unterstützt SMTP nur lokal über Proton Mail Bridge (oder SMTP-Token im Business-Tarif)." },
];

pub(crate) fn lookup_known(email: &str, domain: &str) -> Option<SmtpDetection> {
    let p = PROVIDERS.iter().find(|p| p.domains.contains(&domain))?;
    Some(SmtpDetection {
        found: true,
        host: p.host.into(),
        port: p.port,
        security: p.security.into(),
        user: email.into(),
        provider: p.name.into(),
        source: "known".into(),
        hint: p.hint.into(),
    })
}

pub(crate) fn parse_autoconfig_xml(xml: &str, email: &str, domain: &str) -> Option<SmtpDetection> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let provider = doc
        .descendants()
        .find(|n| n.has_tag_name("displayName"))
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(domain)
        .to_string();
    let local = email.split_once('@').map(|(l, _)| l).unwrap_or(email);
    let mut best: Option<(u8, SmtpDetection)> = None;
    for node in doc.descendants().filter(|n| n.has_tag_name("outgoingServer") && n.attribute("type") == Some("smtp")) {
        let child = |name: &str| node.children().find(|c| c.has_tag_name(name)).and_then(|c| c.text()).map(str::trim).unwrap_or("");
        let host = child("hostname").to_string();
        let port: u32 = child("port").parse().ok().filter(|&p| (1..=65535).contains(&p))?;
        let sock = child("socketType").to_ascii_uppercase();
        let (security, rank) = match sock.as_str() {
            "SSL" => ("tls", 2u8),
            "STARTTLS" => ("starttls", 1u8),
            _ => continue,
        };
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) {
            continue;
        }
        let raw_user = child("username");
        let user = if raw_user.is_empty() {
            email.to_string()
        } else {
            raw_user
                .replace("%EMAILADDRESS%", email)
                .replace("%EMAILLOCALPART%", local)
                .replace("%EMAILDOMAIN%", domain)
        };
        let det = SmtpDetection {
            found: true,
            host,
            port,
            security: security.into(),
            user,
            provider: provider.clone(),
            source: "autoconfig".into(),
            hint: String::new(),
        };
        if best.as_ref().is_none_or(|(r, _)| rank > *r) {
            best = Some((rank, det));
        }
    }
    best.map(|(_, d)| d)
}

fn fetch_autoconfig(email: &str, domain: &str) -> Option<SmtpDetection> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .ok()?;
    let urls = [
        format!("https://autoconfig.{domain}/mail/config-v1.1.xml?emailaddress={email}"),
        format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml"),
        format!("https://autoconfig.thunderbird.net/v1.1/{domain}"),
    ];
    for url in urls {
        let Ok(resp) = client.get(&url).send() else { continue };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(text) = resp.text() else { continue };
        if text.len() > 256 * 1024 {
            continue;
        }
        if let Some(det) = parse_autoconfig_xml(&text, email, domain) {
            return Some(det);
        }
    }
    None
}

fn probe_common_hosts(email: &str, domain: &str) -> Option<SmtpDetection> {
    let timeout = Duration::from_secs(2);
    let candidates = [
        (format!("mail.{domain}"), 587u32, "starttls"),
        (format!("mail.{domain}"), 465u32, "tls"),
        (format!("smtp.{domain}"), 587u32, "starttls"),
        (format!("smtp.{domain}"), 465u32, "tls"),
    ];
    for (host, port, security) in candidates {
        let Ok(addrs) = (host.as_str(), port as u16).to_socket_addrs() else { continue };
        for addr in addrs.take(2) {
            if TcpStream::connect_timeout(&addr, timeout).is_ok() {
                return Some(SmtpDetection {
                    found: true,
                    host,
                    port,
                    security: security.into(),
                    user: email.into(),
                    provider: domain.into(),
                    source: "probe".into(),
                    hint: "Server automatisch über Verbindungstest gefunden – bitte Benutzername und Passwort prüfen.".into(),
                });
            }
        }
    }
    None
}

fn valid_domain(domain: &str) -> bool {
    !domain.is_empty()
        && domain.len() <= 253
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

impl Core {
    /// Auto-detects SMTP settings for an e-mail address (known table -> HTTPS autoconfig -> TCP probe).
    pub(crate) fn smtp_detect(&self, email: &str) -> Result<Value> {
        let email = email.trim();
        let Some((local, raw_domain)) = email.split_once('@') else {
            return invalid("Bitte zuerst eine gültige Absender-Adresse eingeben.");
        };
        let domain = raw_domain.trim().to_ascii_lowercase();
        if local.trim().is_empty() || !valid_domain(&domain) {
            return invalid("Bitte zuerst eine gültige Absender-Adresse eingeben.");
        }
        let det = lookup_known(email, &domain)
            .or_else(|| fetch_autoconfig(email, &domain))
            .or_else(|| probe_common_hosts(email, &domain))
            .unwrap_or_else(|| SmtpDetection {
                found: false,
                host: String::new(),
                port: 587,
                security: "starttls".into(),
                user: email.into(),
                provider: String::new(),
                source: "none".into(),
                hint: "Keine automatischen Einstellungen gefunden – bitte die SMTP-Daten Ihres Mailanbieters eintragen.".into(),
            });
        Ok(serde_json::to_value(det)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_austrian_and_major_providers_resolve_offline() {
        let mb = lookup_known("praxis@mailbox.org", "mailbox.org").unwrap();
        assert_eq!((mb.host.as_str(), mb.port, mb.security.as_str()), ("smtp.mailbox.org", 465, "tls"));
        let gmx = lookup_known("praxis@example.at", "gmx.at").unwrap();
        assert_eq!((gmx.host.as_str(), gmx.port, gmx.security.as_str()), ("mail.gmx.net", 587, "starttls"));
        let a1 = lookup_known("a@a1.net", "a1.net").unwrap();
        assert_eq!((a1.host.as_str(), a1.port), ("smtp.a1.net", 587));
        assert!(lookup_known("x@unbekannt-example.invalid", "unbekannt-example.invalid").is_none());
    }

    #[test]
    fn parses_thunderbird_autoconfig_xml() {
        let xml = r#"<?xml version="1.0"?>
        <clientConfig version="1.1">
          <emailProvider id="example.at">
            <displayName>Beispiel Mail</displayName>
            <outgoingServer type="smtp">
              <hostname>smtp.example.at</hostname>
              <port>465</port>
              <socketType>SSL</socketType>
              <username>%EMAILADDRESS%</username>
            </outgoingServer>
          </emailProvider>
        </clientConfig>"#;
        let det = parse_autoconfig_xml(xml, "praxis@example.at", "example.at").unwrap();
        assert_eq!(det.host, "smtp.example.at");
        assert_eq!(det.port, 465);
        assert_eq!(det.security, "tls");
        assert_eq!(det.user, "praxis@example.at");
        assert_eq!(det.provider, "Beispiel Mail");
        assert_eq!(det.source, "autoconfig");
    }
}
