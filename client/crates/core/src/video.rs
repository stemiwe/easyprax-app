//! Video-call links (`meet.easyprax.at`, v2 per-practice Ed25519 keys; `docs/feedback-next.md` 2026-12-09).
//!
//! Each practice holds an Ed25519 key pair inside its encrypted `practice` record (`meet_key_secret` +
//! `meet_key_pub`), synced E2E across devices. The public half is registered with the sync server
//! (`PUT /v1/meet-key`), where the meet box reads it to verify v2 tokens:
//!   `https://meet.easyprax.at/#<practice>.<room>.<role>.<exp>.<sig>`
//! Links are signed completely offline on the device. Rotating the key immediately invalidates all
//! previous links; `purge-practice` removes the key from the sync server.

use chrono::{Duration, Utc};
use easyprax_docs::Mail;
use easyprax_proto::api::{ErrorCode, MeetKey};
use easyprax_proto::meet::{new_room_id, MeetSigningKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::db::{meta_get, meta_set};
use crate::domain::client::{load_client, Client};
use crate::domain::practice::{load_practice, Practice};
use crate::domain::settings::{self, MailLog};
use crate::domain::{load, new_id, out, store_diff, Ctx, CLIENT, MEET_ROOM, PRACTICE};
use crate::error::{err, fail, internal, invalid, not_found, Result};
use crate::invoices::{log_text, mail_failure, smtp_config, template_of};
use crate::transport::TransportError;
use crate::util::{b64, german_date, now_iso, unb64};
use crate::Core;

/// Public meet server address.
pub(crate) const MEET_URL: &str = "https://meet.easyprax.at";

/// Validity of a client's personal video room (days).
const CLIENT_VALID_DAYS: i64 = 365;
/// Allowed validities for non-client guest rooms (days).
const GUEST_DAYS: [i64; 4] = [7, 30, 90, 365];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct VideoLinks {
    pub(crate) therapist: String,
    pub(crate) client: String,
    pub(crate) expires: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MeetRoom {
    pub(crate) title: String,
    pub(crate) room: String,
    pub(crate) expires: String,
    pub(crate) valid_days: i64,
    pub(crate) created_at: String,
}

fn load_signing_key(practice: &Practice) -> Option<MeetSigningKey> {
    if practice.meet_key_secret.is_empty() {
        return None;
    }
    let bytes: [u8; 32] = unb64(&practice.meet_key_secret)?.try_into().ok()?;
    Some(MeetSigningKey::from_bytes(&bytes))
}

fn parse_exp_secs(iso: &str) -> Option<u64> {
    let dt = chrono::DateTime::parse_from_rfc3339(iso).ok()?;
    let secs = dt.timestamp();
    (secs > 0).then_some(secs as u64)
}

fn sign_pair(ctx: &Ctx, key: &MeetSigningKey, room: &str, expires_iso: &str) -> Result<Option<VideoLinks>> {
    if room.is_empty() {
        return Ok(None);
    }
    let Some(exp) = parse_exp_secs(expires_iso) else { return Ok(None) };
    let now = Utc::now().timestamp().max(0) as u64;
    if exp <= now {
        return Ok(None);
    }
    let t_tok = key.sign_v2(ctx.practice_id, room, 't', exp).map_err(|e| internal(format!("Videolink ({e})")))?;
    let c_tok = key.sign_v2(ctx.practice_id, room, 'c', exp).map_err(|e| internal(format!("Videolink ({e})")))?;
    Ok(Some(VideoLinks {
        therapist: format!("{MEET_URL}/#{t_tok}"),
        client: format!("{MEET_URL}/#{c_tok}"),
        expires: expires_iso.to_string(),
    }))
}

/// Computes signed therapist + client links for a client if the practice has a key and the client has an unexpired room.
pub(crate) fn client_links(ctx: &Ctx, client: &Client) -> Result<Option<VideoLinks>> {
    let practice = load_practice(ctx)?;
    let Some(key) = load_signing_key(&practice) else { return Ok(None) };
    let Some(expires) = client.meet_expires.as_deref() else { return Ok(None) };
    sign_pair(ctx, &key, &client.meet_room, expires)
}

/// Ensures the practice has an Ed25519 meet signing key; generates one if absent. Returns `(key, pub_b64, pub_bytes)`.
fn ensure_key(ctx: &Ctx) -> Result<(MeetSigningKey, String, [u8; 32])> {
    let stored = ctx.store.get(PRACTICE, &ctx.practice_key())?.ok_or_else(|| internal("Praxisdaten fehlen"))?;
    let mut practice: Practice = load(stored.clone())?;
    if let Some(key) = load_signing_key(&practice) {
        let pub_bytes = key.public_key();
        let pub_b64 = if practice.meet_key_pub.is_empty() {
            let p = b64(&pub_bytes);
            practice.meet_key_pub = p.clone();
            store_diff(ctx, PRACTICE, &ctx.practice_key(), Some(&stored), &practice)?;
            p
        } else {
            practice.meet_key_pub.clone()
        };
        return Ok((key, pub_b64, pub_bytes));
    }
    let key = MeetSigningKey::generate();
    let pub_bytes = key.public_key();
    let pub_b64 = b64(&pub_bytes);
    practice.meet_key_secret = b64(key.to_bytes().as_slice());
    practice.meet_key_pub = pub_b64.clone();
    store_diff(ctx, PRACTICE, &ctx.practice_key(), Some(&stored), &practice)?;
    Ok((key, pub_b64, pub_bytes))
}

/// Non-client video rooms (`meet_room`), newest first, with computed links.
pub(crate) fn list_rooms(ctx: &Ctx) -> Result<Vec<Map<String, Value>>> {
    let practice = load_practice(ctx)?;
    let key = load_signing_key(&practice);
    let mut items: Vec<(String, MeetRoom)> = ctx
        .store
        .list(MEET_ROOM)?
        .into_iter()
        .map(|(id, f)| Ok((id, load(f)?)))
        .collect::<Result<_>>()?;
    items.sort_by(|a, b| b.1.created_at.cmp(&a.1.created_at).then_with(|| b.0.cmp(&a.0)));
    let mut result = Vec::with_capacity(items.len());
    for (id, room) in items {
        let links = match &key {
            Some(k) => sign_pair(ctx, k, &room.room, &room.expires)?,
            None => None,
        };
        let mut map = out(&id, &room)?;
        map.remove("room");
        map.insert("expired".into(), json!(links.is_none()));
        map.insert("therapist_link".into(), json!(links.as_ref().map(|l| l.therapist.as_str()).unwrap_or("")));
        map.insert("client_link".into(), json!(links.as_ref().map(|l| l.client.as_str()).unwrap_or("")));
        result.push(map);
    }
    Ok(result)
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct VideoClientArgs {
    pub(crate) client_id: String,
    #[serde(default)]
    pub(crate) mode: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct VideoRoomCreateArgs {
    #[serde(default)]
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) days: i64,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct VideoRoomId {
    pub(crate) id: String,
}

impl Core {
    /// Best-effort registration of `pub_bytes` with the sync server; returns `(registered, server_denied)`.
    fn try_register_meet_key(&self, pub_b64: &str, pub_bytes: [u8; 32]) -> (bool, bool) {
        let already = self
            .read(|ctx| Ok(meta_get(ctx.conn(), "meet_key_registered")?.as_deref() == Some(pub_b64)))
            .unwrap_or(false);
        if already {
            return (true, false);
        }
        let Ok(net) = self.net() else { return (false, false) };
        match self.authed(&net, |token| net.transport.meet_key_put(token, &MeetKey { public_key: pub_bytes })) {
            Ok(_) => {
                let _ = self.write_at(net.generation, |ctx| {
                    meta_set(ctx.conn(), "meet_key_registered", pub_b64)?;
                    meta_set(ctx.conn(), "meet_key_denied", "")
                });
                (true, false)
            }
            Err(TransportError::Server(body))
                if body.code == ErrorCode::Forbidden && body.message.to_ascii_lowercase().contains("video") =>
            {
                let _ = self.write_at(net.generation, |ctx| meta_set(ctx.conn(), "meet_key_denied", "1"));
                (false, true)
            }
            Err(_) => (false, false),
        }
    }

    pub(crate) fn video_status(&self) -> Result<Value> {
        self.read(|ctx| {
            let p = load_practice(ctx)?;
            let enabled = !p.meet_key_pub.is_empty();
            let registered = enabled && meta_get(ctx.conn(), "meet_key_registered")?.as_deref() == Some(p.meet_key_pub.as_str());
            let server_denied = !registered && meta_get(ctx.conn(), "meet_key_denied")?.as_deref() == Some("1");
            Ok(json!({
                "enabled": enabled,
                "key_registered": registered,
                "server_denied": server_denied,
                "meet_url": MEET_URL,
            }))
        })
    }

    /// Creates (or replaces) the personal video room of a client (valid 365 days).
    pub(crate) fn video_client_create(&self, args: &VideoClientArgs) -> Result<Value> {
        let (links, pub_b64, pub_bytes) = self.write(|ctx| {
            let stored = ctx.store.get(CLIENT, &args.client_id)?.ok_or_else(|| not_found("Diese Person gibt es nicht (mehr)."))?;
            let mut client = Client::from_fields(stored.clone())?;
            let (key, pub_b64, pub_bytes) = ensure_key(ctx)?;
            let room = new_room_id();
            let expires = (Utc::now() + Duration::days(CLIENT_VALID_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            client.meet_room = room.clone();
            client.meet_expires = Some(expires.clone());
            store_diff(ctx, CLIENT, &args.client_id, Some(&stored), &client)?;
            let links = sign_pair(ctx, &key, &room, &expires)?.ok_or_else(|| internal("Videolink"))?;
            Ok((links, pub_b64, pub_bytes))
        })?;
        let (key_registered, server_denied) = self.try_register_meet_key(&pub_b64, pub_bytes);
        Ok(json!({
            "therapist": links.therapist,
            "client": links.client,
            "expires": links.expires,
            "key_registered": key_registered,
            "server_denied": server_denied,
        }))
    }

    /// Removes the client's personal video link (the therapist no longer enters that room).
    pub(crate) fn video_client_remove(&self, args: &VideoClientArgs) -> Result<Value> {
        self.write(|ctx| {
            let stored = ctx.store.get(CLIENT, &args.client_id)?.ok_or_else(|| not_found("Diese Person gibt es nicht (mehr)."))?;
            let mut client = Client::from_fields(stored.clone())?;
            client.meet_room.clear();
            client.meet_expires = None;
            store_diff(ctx, CLIENT, &args.client_id, Some(&stored), &client)
        })?;
        Ok(json!({}))
    }

    /// Sends the client's video link by e-mail (SMTP or `"program"` for "Als Mail öffnen").
    pub(crate) fn video_client_send(&self, args: &VideoClientArgs) -> Result<Value> {
        let via_program = args.mode == "program";
        if via_program {
            self.host.mail_program().map_err(|message| err("unsupported", message))?;
        }
        let (config_opt, mail, copy, generation) = {
            let mut state = self.state();
            state.last_touch = std::time::Instant::now();
            let generation = state.generation;
            let ctx = state.ready()?.ctx(&self.data_dir);
            let client = load_client(&ctx, &args.client_id)?;
            let links = client_links(&ctx, &client)?.ok_or_else(|| invalid::<String>("Für diese Person gibt es noch keinen gültigen Videolink.").unwrap_err())?;
            if !via_program && client.email.is_empty() {
                return fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
            }
            let practice = load_practice(&ctx)?;
            let config = if via_program { None } else { Some(smtp_config(&practice)?) };
            let template = template_of(&ctx, &client)?;
            let informal = template.as_ref().is_some_and(|t| t.informal);
            let anrede = client.anrede(template.as_ref());
            let sender = if practice.sender_name.trim().is_empty() { practice.name.trim() } else { practice.sender_name.trim() };
            let until = german_date(&links.expires[..10.min(links.expires.len())]);
            let subject = format!("Videolink für unsere Sitzungen – {sender}");
            let body = if informal {
                format!("{anrede},\n\nhier ist dein persönlicher Link für unsere Videotermine (gültig bis {until}):\n{}\n\nDer Link funktioniert direkt im Browser, ohne Installation und ohne Konto.\n\nLiebe Grüße\n{sender}", links.client)
            } else {
                format!("{anrede},\n\nhier ist Ihr persönlicher Link für unsere Videotermine (gültig bis {until}):\n{}\n\nDer Link funktioniert direkt im Browser, ohne Installation und ohne Konto.\n\nMit freundlichen Grüßen\n{sender}", links.client)
            };
            let copy = practice.mail_copy && !practice.sender_email.is_empty();
            let mail = Mail {
                from_name: practice.sender_name.clone(),
                from_email: practice.sender_email.clone(),
                to: client.email.clone(),
                bcc: copy.then(|| practice.sender_email.clone()),
                subject,
                body: practice.signed(&body),
                attachment: None,
            };
            (config, mail, copy, generation)
        };

        if via_program {
            let draft = crate::MailDraft {
                from: mail.from_email.clone(),
                to: mail.to.clone(),
                subject: mail.subject.clone(),
                body: mail.body.clone(),
                attachment_name: String::new(),
                attachment: Vec::new(),
            };
            let opened = self.host.open_mail(&draft);
            let entry = MailLog {
                client_id: Some(args.client_id.clone()),
                recipient: mail.to.clone(),
                kind: "video".into(),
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
            client_id: Some(args.client_id.clone()),
            recipient: mail.to.clone(),
            kind: "video".into(),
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

    /// Creates a video link for a non-client (title + validity 7 / 30 / 90 / 365 days).
    pub(crate) fn video_room_create(&self, args: &VideoRoomCreateArgs) -> Result<Value> {
        let title = args.title.trim().to_string();
        if title.is_empty() {
            return invalid("Bitte einen Titel für den Videolink eingeben.");
        }
        if title.chars().count() > 200 {
            return invalid("Titel: höchstens 200 Zeichen.");
        }
        let days = if args.days == 0 { 30 } else { args.days };
        if !GUEST_DAYS.contains(&days) {
            return invalid("Gültigkeit: 7, 30, 90 oder 365 Tage.");
        }
        let (record, pub_b64, pub_bytes) = self.write(|ctx| {
            let (key, pub_b64, pub_bytes) = ensure_key(ctx)?;
            let room_code = new_room_id();
            let expires = (Utc::now() + Duration::days(days)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let record = MeetRoom { title, room: room_code.clone(), expires: expires.clone(), valid_days: days, created_at: now_iso() };
            let id = new_id();
            store_diff(ctx, MEET_ROOM, &id, None, &record)?;
            let links = sign_pair(ctx, &key, &room_code, &expires)?.ok_or_else(|| internal("Videolink"))?;
            let mut map = out(&id, &record)?;
            map.remove("room");
            map.insert("expired".into(), json!(false));
            map.insert("therapist_link".into(), json!(links.therapist));
            map.insert("client_link".into(), json!(links.client));
            Ok((Value::Object(map), pub_b64, pub_bytes))
        })?;
        let _ = self.try_register_meet_key(&pub_b64, pub_bytes);
        Ok(record)
    }

    pub(crate) fn video_room_remove(&self, args: &VideoRoomId) -> Result<Value> {
        self.write(|ctx| {
            ctx.store.get(MEET_ROOM, &args.id)?.ok_or_else(|| not_found("Dieser Videolink ist nicht (mehr) vorhanden."))?;
            ctx.store.delete(MEET_ROOM, &args.id)
        })?;
        Ok(json!({}))
    }

    /// Generates a new Ed25519 video signing key for the practice and registers it on the sync server.
    /// All links created under the old key immediately stop working once the meet server picks up the new key.
    pub(crate) fn video_rotate_key(&self) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let (pub_b64, pub_bytes) = self.write(|ctx| {
            let stored = ctx.store.get(PRACTICE, &ctx.practice_key())?.ok_or_else(|| internal("Praxisdaten fehlen"))?;
            let mut practice: Practice = load(stored.clone())?;
            let key = MeetSigningKey::generate();
            let pub_bytes = key.public_key();
            let pub_b64 = b64(&pub_bytes);
            practice.meet_key_secret = b64(key.to_bytes().as_slice());
            practice.meet_key_pub = pub_b64.clone();
            store_diff(ctx, PRACTICE, &ctx.practice_key(), Some(&stored), &practice)?;
            Ok((pub_b64, pub_bytes))
        })?;
        let (key_registered, server_denied) = self.try_register_meet_key(&pub_b64, pub_bytes);
        Ok(json!({ "key_registered": key_registered, "server_denied": server_denied }))
    }
}
