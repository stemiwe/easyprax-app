//! The sync engine (design section 6): login, registry check, pull with continuity checks, blob upload, push.
//!
//! A round never holds the state mutex while it talks to the server: each step reads what it needs under the
//! mutex, does its request without it, and writes the result back in one transaction after checking that the
//! vault was not locked in between. Rounds are serialised by `Core::op_lock`. A round holds no key: the
//! device keys stay in the session and are used only under the mutex, so `lock` takes effect at once.
//!
//! # Envelope numbers (`device_seq`)
//! The server accepts a number once. Two rules keep a number from ever standing for two different envelopes:
//!
//! 1. A sealed envelope is stored (with its changes) before it is sent, and it is dropped only when
//!    (a) the server acknowledged it, or (b) it came back in a pull with the same bytes, or (c) it is an
//!    exclusive push and the server answered a definite `conflict` to exactly these bytes with their original
//!    `base_seq`. Never because of a timeout, a `gap` answer or its absence from a pull.
//! 2. A number is given out again only in case (c). That is safe: `conflict` means the head is past
//!    `base_seq` and the envelope is not stored right behind it, so the server holds nothing under this
//!    number, and a copy of the request that is still on its way will meet the same moved head and be refused.
//!
//! Until an exclusive envelope is settled this way it is re-sent byte for byte before anything else is pushed.
//! Should a pull ever deliver an own envelope whose bytes differ from the sealed one with that number (a
//! restored database, a bug), the pulled one wins the number and the sealed one's changes go back to the
//! outbox: nothing is lost.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use easyprax_proto::api::{ChallengeRequest, ErrorCode, LoginRequest, LoginResponse, MeetKey, PullQuery, PullResponse, PushRequest, MAX_PUSH_BATCHES, UPDATE_NEEDED};
use easyprax_proto::change::split_into_batches;
use easyprax_proto::registry::FoundingPin;
use easyprax_proto::{auth, envelope, sha256_bytes, wrap, BlobId, Change, DeviceId, DevicePublic, Envelope, KeyRing, PracticeId, Registry};
use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::blobs;
use crate::db::{meta_get, meta_set, meta_u64};
use crate::domain::{Ctx, DEVICE};
use crate::error::{err, internal, locked, CoreError};
use crate::state::{in_tx, load_keyring, registry_head, save_keyring, save_registry, Problem, Session};
use crate::store::clock_plausible;
use crate::transport::{Transport, TransportError, TransportResult};
use crate::util::{b64, now_iso, now_ms, unb64};
use crate::Core;

const MAX_PUSH_BYTES: usize = 12 * 1024 * 1024;

pub(crate) const OFFLINE_MESSAGE: &str =
    "Der Sync-Server ist nicht erreichbar. Änderungen bleiben auf diesem Gerät und werden später übertragen.";

/// Why a sync step stopped.
#[derive(Debug, Clone)]
pub(crate) enum SyncFail {
    /// The vault was locked meanwhile.
    Locked,
    /// No server is configured.
    Off,
    /// The server cannot be reached: try again later.
    Offline,
    /// The server or the data broke a rule of the protocol: stop and tell the user (German).
    Fatal(String),
    /// A local failure (database, disk).
    Local(CoreError),
    /// An envelope came from a device the stored registry does not know yet; nothing of its page was kept.
    /// The round starts again with a fresh registry.
    Retry,
}

impl From<CoreError> for SyncFail {
    fn from(e: CoreError) -> Self {
        if e.code == "locked" {
            SyncFail::Locked
        } else {
            SyncFail::Local(e)
        }
    }
}

impl From<TransportError> for SyncFail {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::Offline(_) => SyncFail::Offline,
            TransportError::Cancelled => SyncFail::Locked,
            TransportError::Server(body) => match body.code {
                ErrorCode::RateLimited | ErrorCode::Internal => SyncFail::Offline,
                ErrorCode::Forbidden => SyncFail::Fatal("Der Sync-Server lehnt dieses Gerät ab. Es wurde vermutlich aus der Praxis entfernt.".into()),
                _ if body.message == UPDATE_NEEDED => SyncFail::Fatal(body.message),
                _ => SyncFail::Fatal(format!("Der Sync-Server hat die Synchronisierung abgelehnt ({:?}: {}).", body.code, body.message)),
            },
            TransportError::Protocol(detail) => SyncFail::Fatal(format!("Unter dieser Adresse antwortet kein easyPrax-Sync-Server ({detail}).")),
        }
    }
}

impl SyncFail {
    /// As the error of a command that needed the server.
    pub(crate) fn into_error(self) -> CoreError {
        match self {
            SyncFail::Locked => locked(),
            SyncFail::Off => err("sync_off", "Die Synchronisierung ist nicht eingerichtet."),
            SyncFail::Offline => err("offline", "Der Sync-Server ist nicht erreichbar."),
            SyncFail::Fatal(message) => err("sync_error", message),
            SyncFail::Local(e) => e,
            SyncFail::Retry => err("sync_error", "Die Geräteliste hat sich während der Synchronisierung geändert. Bitte noch einmal versuchen."),
        }
    }
}

/// A transport error as the error of a command (setup flows that talk to the server directly).
pub(crate) fn net_error(e: TransportError) -> CoreError {
    SyncFail::from(e).into_error()
}

/// What a round needs to talk to the server, read once under the mutex. No secrets.
#[derive(Clone)]
pub(crate) struct Net {
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) practice_id: PracticeId,
    pub(crate) device: DevicePublic,
    pub(crate) pin: [u8; 32],
    pub(crate) generation: u64,
}

/// How an exclusive (finalising) envelope ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Settled {
    /// There was none waiting.
    Nothing,
    /// The server has it; its changes are applied.
    Accepted,
    /// Definitely refused: number and draft are free again.
    Refused,
}

pub(crate) fn seen_seq(ctx: &Ctx, device_id: &str) -> Result<u64, CoreError> {
    let seen: Option<i64> = ctx.conn().query_row("SELECT device_seq FROM seen WHERE device_id = ?1", [device_id], |r| r.get(0)).optional()?;
    Ok(seen.unwrap_or(0).max(0) as u64)
}

/// All `(device_id -> highest seen device_seq)` entries on this device (included in sealed batches for
/// withheld-data detection, design §13).
pub(crate) fn all_seen(ctx: &Ctx) -> Result<BTreeMap<DeviceId, u64>, CoreError> {
    let mut stmt = ctx.conn().prepare("SELECT device_id, device_seq FROM seen")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut map = BTreeMap::new();
    for row in rows {
        let (id, seq) = row?;
        if let Ok(dev) = id.parse::<DeviceId>() {
            if seq > 0 {
                map.insert(dev, seq as u64);
            }
        }
    }
    Ok(map)
}

pub(crate) fn server_url(session: &Session) -> Result<String, CoreError> {
    Ok(meta_get(&session.conn, "server_url")?.unwrap_or_default())
}

/// Whether this practice exists on a sync server (then invoice numbers are only given out through it).
pub(crate) fn registered(ctx: &Ctx) -> Result<bool, CoreError> {
    Ok(meta_get(ctx.conn(), "registered")?.as_deref() == Some("1"))
}

fn device_label(ctx: &Ctx, device_id: &str) -> String {
    ctx.store
        .get(DEVICE, device_id)
        .ok()
        .flatten()
        .and_then(|f| f.get("label").and_then(Value::as_str).map(str::to_string))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "(noch ohne Namen)".into())
}

/// An own envelope came back from the server: settle the sealed copy with that number (see the module text).
fn reconcile_own(ctx: &Ctx, device_seq: u64, pulled: &Envelope) -> Result<(), CoreError> {
    let conn = ctx.conn();
    type Row = (String, Option<String>, Option<i64>, Option<String>);
    let row: Option<Row> = conn
        .query_row("SELECT envelope, payload, base_seq, blob FROM sealed WHERE device_seq = ?1", [device_seq as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    if let Some((sealed, payload, base_seq, blob)) = row {
        conn.execute("DELETE FROM sealed WHERE device_seq = ?1", [device_seq as i64])?;
        let same = serde_json::from_str::<Envelope>(&sealed).is_ok_and(|e| e == *pulled);
        if !same {
            // The number is taken by other bytes. What the sealed envelope carried must not be lost.
            match (base_seq, blob) {
                (Some(_), blob) => {
                    // A finalisation that never reached the log: the invoice simply stays a draft.
                    if let Some(blob) = blob {
                        blobs::discard(conn, ctx.data_dir, &blob)?;
                    }
                }
                (None, _) => {
                    let changes: Vec<Change> = serde_json::from_str(payload.as_deref().unwrap_or("[]"))?;
                    for change in changes {
                        conn.execute("INSERT INTO outbox (change) VALUES (?1)", [serde_json::to_string(&change)?])?;
                    }
                }
            }
        }
    }
    if meta_u64(conn, "device_seq")? < device_seq {
        meta_set(conn, "device_seq", &device_seq.to_string())?;
    }
    Ok(())
}

impl Core {
    /// The connection for the configured server, or `Off`.
    pub(crate) fn net(&self) -> Result<Net, SyncFail> {
        let mut state = self.state();
        let generation = state.generation;
        let session = state.ready()?;
        let url = server_url(session)?;
        if url.is_empty() {
            return Err(SyncFail::Off);
        }
        let (practice_id, device, pin) = (session.practice_id, session.keys.public(), session.pin);
        let cached = state.sync.transport.as_ref().filter(|(have, _)| *have == url).map(|(_, t)| t.clone());
        let transport = match cached {
            Some(transport) => transport,
            None => {
                let transport = (self.options.connect)(&url)?;
                state.sync.transport = Some((url, transport.clone()));
                state.sync.token = None;
                transport
            }
        };
        Ok(Net { transport, practice_id, device, pin, generation })
    }

    /// Logs in with the keys of the open session. The keys are touched only under the mutex, for the
    /// signature; a vault locked meanwhile cancels the login.
    pub(crate) fn login_open(&self, transport: &dyn Transport, generation: u64) -> TransportResult<LoginResponse> {
        let (practice_id, device_id) = {
            let state = self.state();
            match &state.session {
                Some(session) if state.generation == generation => (session.practice_id, session.keys.device_id()),
                _ => return Err(TransportError::Cancelled),
            }
        };
        let challenge = transport.challenge(&ChallengeRequest::Device { practice_id, device_id })?;
        let signature = {
            let state = self.state();
            match &state.session {
                Some(session) if state.generation == generation => auth::sign_login(&session.keys, practice_id, &challenge.nonce),
                _ => return Err(TransportError::Cancelled),
            }
        };
        transport.login(&LoginRequest { practice_id, device_id, nonce: challenge.nonce, signature })
    }

    fn login(&self, net: &Net) -> TransportResult<Zeroizing<String>> {
        let login = self.login_open(net.transport.as_ref(), net.generation)?;
        let token = Zeroizing::new(login.token);
        let mut state = self.state();
        if state.generation != net.generation {
            return Err(TransportError::Cancelled);
        }
        // Renew half a minute early, so a request never starts with a token about to expire.
        let ttl = Duration::from_secs(login.expires_in_secs.saturating_sub(30));
        state.sync.token = Some((token.clone(), Instant::now() + ttl));
        Ok(token)
    }

    /// Runs a request with the bearer token: reuses the token until it expires, logs in again once when the
    /// server no longer accepts it.
    pub(crate) fn authed<T>(&self, net: &Net, call: impl Fn(&str) -> TransportResult<T>) -> TransportResult<T> {
        let cached = {
            let state = self.state();
            if state.generation != net.generation {
                return Err(TransportError::Cancelled);
            }
            state.sync.token.as_ref().filter(|(_, until)| *until > Instant::now()).map(|(t, _)| t.clone())
        };
        if let Some(token) = cached {
            match call(&token) {
                Err(e) if e.code() == Some(ErrorCode::Unauthorized) => {}
                other => return other,
            }
        }
        let token = self.login(net)?;
        call(&token)
    }

    /// Runs `f` in a transaction if the vault is still the one `net` was made for. An error rolls back
    /// everything `f` wrote.
    fn step<R>(&self, net: &Net, f: impl FnOnce(&Ctx) -> Result<R, SyncFail>) -> Result<R, SyncFail> {
        let state = self.state();
        if state.generation != net.generation {
            return Err(SyncFail::Locked);
        }
        let session = state.ready()?;
        let tx = session.conn.unchecked_transaction().map_err(CoreError::from)?;
        let out = f(&session.ctx(&self.data_dir))?;
        tx.commit().map_err(CoreError::from)?;
        Ok(out)
    }

    /// Fetches the device registry and verifies it against the founding pin and the last accepted head.
    pub(crate) fn fetch_registry(&self, net: &Net) -> Result<(), SyncFail> {
        let entries = self.authed(net, |token| net.transport.registry(token))?.entries;
        self.step(net, |ctx| {
            let known = registry_head(ctx.conn())?;
            let registry = Registry::verify(&entries, net.practice_id, &FoundingPin::Hash(net.pin), known.as_ref()).map_err(|e| {
                SyncFail::Fatal(format!("Die Geräteliste vom Sync-Server ist ungültig oder älter als die bekannte ({e}). Es wird nicht synchronisiert."))
            })?;
            if !registry.is_active(net.device.device_id) {
                return Err(SyncFail::Fatal("Dieses Gerät wurde aus der Praxis entfernt. Es wird nicht mehr synchronisiert.".into()));
            }
            save_registry(ctx.conn(), &entries, &registry)?;
            Ok(())
        })
    }

    /// Fetches updated practice keys from `GET /v1/keys` whenever the registry moved to a newer epoch
    /// or `wrap_rk` is missing locally (e.g. a paired device before 0.4).
    pub(crate) fn refresh_keys(&self, net: &Net) -> Result<(), SyncFail> {
        let (target_epoch, need) = self.step(net, |ctx| {
            let registry = ctx.registry()?;
            let ring = load_keyring(ctx.conn())?;
            let reg_epoch = registry.current_epoch();
            let have_wrap = meta_get(ctx.conn(), "wrap_rk")?.is_some();
            Ok((reg_epoch, reg_epoch > ring.current().epoch() || !have_wrap))
        })?;
        if !need {
            return Ok(());
        }
        let answer = self.authed(net, |token| net.transport.keys(token))?;
        self.step(net, |ctx| {
            let registry = ctx.registry()?;
            let mut ring = load_keyring(ctx.conn())?;
            if let Some(expected) = registry.wrap_rk_hash() {
                if answer.wrap_rk.as_deref().map(sha256_bytes) != Some(expected) {
                    return Err(SyncFail::Fatal("Der Sync-Server hat einen falschen Wiederherstellungs-Umschlag (wrap_rk) geliefert. Es wird nicht synchronisiert.".into()));
                }
            }
            if let Some(expected) = registry.key_ring_hash() {
                if answer.key_ring.as_deref().map(sha256_bytes) != Some(expected) {
                    return Err(SyncFail::Fatal("Der Sync-Server hat einen falschen Schlüsselbund geliefert. Es wird nicht synchronisiert.".into()));
                }
            }
            if let Some(wrap_rk) = &answer.wrap_rk {
                meta_set(ctx.conn(), "wrap_rk", &b64(wrap_rk))?;
            }
            if target_epoch > ring.current().epoch() {
                let wrapped = answer
                    .wrapped_keys
                    .iter()
                    .find(|k| k.recipient == net.device.device_id && k.epoch == target_epoch)
                    .ok_or_else(|| SyncFail::Fatal("Der Sync-Server hat den neuen Praxisschlüssel für dieses Gerät nicht geliefert.".into()))?;
                let signer = registry
                    .device(wrapped.by)
                    .filter(|d| d.role == easyprax_proto::Role::Admin)
                    .ok_or_else(|| SyncFail::Fatal("Der neue Praxisschlüssel stammt von keinem Verwaltungsgerät.".into()))?;
                let pk = wrap::unwrap_pk_for_device(wrapped, net.practice_id, ctx.keys, &signer.public).map_err(|e| {
                    SyncFail::Fatal(format!("Der neue Praxisschlüssel lässt sich nicht entschlüsseln ({e})."))
                })?;
                ring = match &answer.key_ring {
                    Some(sealed) => KeyRing::open(pk, net.practice_id, sealed).map_err(|e| {
                        SyncFail::Fatal(format!("Der Schlüsselbund vom Sync-Server ist ungültig ({e})."))
                    })?,
                    None => {
                        ring.insert(pk);
                        ring
                    }
                };
                save_keyring(ctx.conn(), &ring)?;
            }
            Ok(())
        })
    }

    /// Applies one page of a pull, all of it or nothing: the server seq, the per-device counters and the
    /// records move together. Returns the highest `seen` counters claimed by peer batches in this page.
    fn apply_pulled(&self, net: &Net, response: &PullResponse, claimed: &mut BTreeMap<DeviceId, u64>) -> Result<(), SyncFail> {
        self.step(net, |ctx| {
            let registry = ctx.registry()?;
            let ring = load_keyring(ctx.conn())?;
            let own = net.device.device_id;
            let now = now_ms();
            let mut last = meta_u64(ctx.conn(), "last_seq")?;
            for item in &response.batches {
                if item.seq != last + 1 {
                    return Err(SyncFail::Fatal(format!(
                        "Der Sync-Server hat Änderungen ausgelassen oder doppelt geliefert (erwartet Nr. {}, erhalten Nr. {}). Es wird nicht weiter synchronisiert.",
                        last + 1,
                        item.seq
                    )));
                }
                let sender_id = item.envelope.device_id();
                let Some(sender) = registry.device(sender_id) else {
                    return Err(SyncFail::Retry);
                };
                if let Some(limit) = sender.revoked_last_seq {
                    if item.envelope.device_seq() > limit {
                        return Err(SyncFail::Fatal(
                            "Der Sync-Server hat eine Änderung eines bereits entfernten Geräts geliefert. Es wird nicht weiter synchronisiert.".into(),
                        ));
                    }
                }
                let batch = match envelope::open(&item.envelope, net.practice_id, &sender.public, &ring) {
                    Ok(b) => b,
                    Err(easyprax_proto::Error::UnknownEpoch(_)) => return Err(SyncFail::Retry),
                    Err(e) => {
                        return Err(SyncFail::Fatal(format!(
                            "Eine Änderung vom Sync-Server lässt sich nicht prüfen oder entschlüsseln ({e}). Es wird nicht weiter synchronisiert."
                        )));
                    }
                };
                let seen = seen_seq(ctx, &sender_id.to_string())?;
                if item.envelope.device_seq() != seen + 1 {
                    let what = if item.envelope.device_seq() <= seen { "wiederholt" } else { "ausgelassen" };
                    return Err(SyncFail::Fatal(format!(
                        "Der Sync-Server hat Änderungen eines Geräts {what} (erwartet Nr. {}, erhalten Nr. {}). Es wird nicht weiter synchronisiert.",
                        seen + 1,
                        item.envelope.device_seq()
                    )));
                }
                ctx.conn()
                    .execute(
                        "INSERT INTO seen (device_id, device_seq) VALUES (?1, ?2) ON CONFLICT (device_id) DO UPDATE SET device_seq = ?2",
                        params![sender_id.to_string(), (seen + 1) as i64],
                    )
                    .map_err(CoreError::from)?;
                if sender_id == own {
                    reconcile_own(ctx, seen + 1, &item.envelope)?;
                }
                for (&dev, &seq) in &batch.seen {
                    let slot = claimed.entry(dev).or_insert(0);
                    if seq > *slot {
                        *slot = seq;
                    }
                }
                for change in &batch.changes {
                    if change.hlc.device_id != own && !clock_plausible(&change.hlc, now) {
                        return Err(SyncFail::Fatal(format!(
                            "Die Uhr des Geräts „{}“ geht falsch: Eine Änderung von dort trägt eine Zeit, die mehr als 24 Stunden in der Zukunft liegt. Es wird nicht synchronisiert. Bitte auf diesem und auf jenem Gerät Datum und Uhrzeit prüfen.",
                            device_label(ctx, &change.hlc.device_id.to_string())
                        )));
                    }
                    ctx.store.observe(&change.hlc)?;
                    ctx.store.apply(change)?;
                }
                last = item.seq;
            }
            meta_set(ctx.conn(), "last_seq", &last.to_string())?;
            Ok(())
        })
    }

    /// Pulls until the server has nothing more; returns the head. Checks that the server did not withhold
    /// any envelope another device already saw (design §13).
    fn pull_all(&self, net: &Net) -> Result<u64, SyncFail> {
        let silent = || SyncFail::Fatal("Der Sync-Server liefert Änderungen nicht aus, die er angekündigt hat.".into());
        let mut claimed = BTreeMap::new();
        loop {
            let after = self.step(net, |ctx| Ok(meta_u64(ctx.conn(), "last_seq")?))?;
            let response = self.authed(net, |token| net.transport.pull(token, PullQuery { after, limit: None }))?;
            if response.head_seq < after {
                return Err(SyncFail::Fatal(format!(
                    "Der Sync-Server hat einen älteren Stand als dieses Gerät (Server: Nr. {}, Gerät: Nr. {after}). Er wurde vermutlich aus einer Sicherung wiederhergestellt. Es wird nicht synchronisiert.",
                    response.head_seq
                )));
            }
            self.apply_pulled(net, &response, &mut claimed)?;
            let last = after + response.batches.len() as u64;
            if !response.has_more {
                if response.head_seq > last {
                    return Err(silent());
                }
                // Freshness check: every envelope another device claimed to have seen must have arrived here too.
                if !claimed.is_empty() {
                    self.step(net, |ctx| {
                        for (dev, want) in &claimed {
                            let have = seen_seq(ctx, &dev.to_string())?;
                            if have < *want {
                                return Err(SyncFail::Fatal(format!(
                                    "Der Sync-Server hält Änderungen eines anderen Geräts zurück (erwartet mindestens Nr. {want}, erhalten Nr. {have}). Es wird nicht weiter synchronisiert."
                                )));
                            }
                        }
                        Ok(())
                    })?;
                }
                return Ok(last);
            }
            if response.batches.is_empty() {
                return Err(silent());
            }
        }
    }

    /// Settles a waiting exclusive envelope by sending exactly its bytes with its original `base_seq`
    /// (see the module text). Its blob goes first, so every device that learns of the invoice can fetch the PDF.
    pub(crate) fn settle_exclusive(&self, net: &Net) -> Result<Settled, SyncFail> {
        type Row = (i64, String, i64, Option<String>, Option<String>);
        let row: Option<Row> = self.step(net, |ctx| {
            Ok(ctx
                .conn()
                .query_row("SELECT device_seq, envelope, base_seq, payload, blob FROM sealed WHERE base_seq IS NOT NULL ORDER BY device_seq LIMIT 1", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()
                .map_err(CoreError::from)?)
        })?;
        let Some((device_seq, sealed, base_seq, payload, blob)) = row else { return Ok(Settled::Nothing) };
        let sealed: Envelope = serde_json::from_str(&sealed).map_err(CoreError::from)?;
        let changes: Vec<Change> = serde_json::from_str(payload.as_deref().unwrap_or("[]")).map_err(CoreError::from)?;

        if let Some(blob) = &blob {
            let waiting = self.step(net, |ctx| Ok(blobs::pending_uploads(ctx.conn(), ctx.data_dir)?.into_iter().find(|(id, _)| id == blob)))?;
            if let Some((_, bytes)) = waiting {
                let blob_id: BlobId = blob.parse().map_err(|_| SyncFail::Local(internal("blob id")))?;
                match self.authed(net, |token| net.transport.blob_put(token, blob_id, &bytes)) {
                    Ok(_) => {}
                    Err(e) if e.code() == Some(ErrorCode::Conflict) => {}
                    Err(e) => return Err(e.into()),
                }
                self.step(net, |ctx| Ok(blobs::mark_uploaded(ctx.conn(), blob)?))?;
            }
        }
        let request = PushRequest { base_seq: Some(base_seq.max(0) as u64), batches: vec![sealed] };
        match self.authed(net, |token| net.transport.push(token, &request)) {
            Ok(_) => {
                self.step(net, |ctx| {
                    for change in &changes {
                        ctx.store.apply(change)?;
                    }
                    ctx.conn().execute("DELETE FROM sealed WHERE device_seq = ?1", [device_seq]).map_err(CoreError::from)?;
                    Ok(())
                })?;
                Ok(Settled::Accepted)
            }
            Err(TransportError::Server(body)) if body.code == ErrorCode::Conflict => {
                self.step(net, |ctx| {
                    ctx.conn().execute("DELETE FROM sealed WHERE device_seq = ?1", [device_seq]).map_err(CoreError::from)?;
                    // Nothing was sealed after it (sealing waits for the exclusive envelope), so the
                    // counter stands at this number and goes back by one.
                    if meta_u64(ctx.conn(), "device_seq")? == device_seq as u64 {
                        meta_set(ctx.conn(), "device_seq", &(device_seq - 1).to_string())?;
                    }
                    if let Some(blob) = &blob {
                        blobs::discard(ctx.conn(), ctx.data_dir, blob)?;
                    }
                    Ok(())
                })?;
                Ok(Settled::Refused)
            }
            // Timeout, no network, anything unclear: the envelope stays and is sent again next time.
            Err(e) => Err(e.into()),
        }
    }

    fn upload_blobs(&self, net: &Net) -> Result<(), SyncFail> {
        let pending = self.step(net, |ctx| Ok(blobs::pending_uploads(ctx.conn(), ctx.data_dir)?))?;
        for (id, bytes) in pending {
            let blob_id: BlobId = id.parse().map_err(|_| SyncFail::Local(internal("blob id")))?;
            match self.authed(net, |token| net.transport.blob_put(token, blob_id, &bytes)) {
                Ok(_) => {}
                // Blobs never change: "exists already" means an earlier upload got through.
                Err(e) if e.code() == Some(ErrorCode::Conflict) => {}
                Err(e) => return Err(e.into()),
            }
            self.step(net, |ctx| Ok(blobs::mark_uploaded(ctx.conn(), &id)?))?;
        }
        Ok(())
    }

    /// Seals what is in the outbox (if nothing sealed is waiting) and returns the envelopes to send.
    fn seal_outbox(&self, net: &Net) -> Result<Vec<(u64, Envelope)>, SyncFail> {
        self.step(net, |ctx| {
            let conn = ctx.conn();
            let waiting: i64 = conn.query_row("SELECT count(*) FROM sealed", [], |r| r.get(0)).map_err(CoreError::from)?;
            if waiting == 0 {
                let rows: Vec<(i64, String)> = {
                    let mut stmt = conn.prepare("SELECT n, change FROM outbox ORDER BY n").map_err(CoreError::from)?;
                    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(CoreError::from)?;
                    rows.collect::<rusqlite::Result<_>>().map_err(CoreError::from)?
                };
                if !rows.is_empty() {
                    let changes: Vec<Change> =
                        rows.iter().map(|(_, text)| serde_json::from_str(text)).collect::<Result<_, _>>().map_err(CoreError::from)?;
                    let batches = split_into_batches(changes).map_err(|_| {
                        SyncFail::Fatal("Eine Änderung ist zu groß für die Synchronisierung (über 1 MB in einem Datensatz).".into())
                    })?;
                    let ring = load_keyring(conn)?;
                    let seen_map = all_seen(ctx)?;
                    let mut device_seq = meta_u64(conn, "device_seq")?;
                    let mut taken = 0usize;
                    for mut batch in batches.into_iter().take(MAX_PUSH_BATCHES) {
                        batch.seen = seen_map.clone();
                        device_seq += 1;
                        let sealed = envelope::seal(&batch, net.practice_id, ctx.keys, device_seq, ring.current()).map_err(CoreError::from)?;
                        // Persisted before it is sent: after a lost answer exactly these bytes go out again.
                        conn.execute(
                            "INSERT INTO sealed (device_seq, envelope, changes, base_seq, payload, blob) VALUES (?1, ?2, ?3, NULL, ?4, NULL)",
                            params![
                                device_seq as i64,
                                serde_json::to_string(&sealed).map_err(CoreError::from)?,
                                batch.changes.len() as i64,
                                serde_json::to_string(&batch.changes).map_err(CoreError::from)?
                            ],
                        )
                        .map_err(CoreError::from)?;
                        taken += batch.changes.len();
                    }
                    if let Some((last, _)) = rows.get(taken.saturating_sub(1)) {
                        conn.execute("DELETE FROM outbox WHERE n <= ?1", [*last]).map_err(CoreError::from)?;
                    }
                    meta_set(conn, "device_seq", &device_seq.to_string())?;
                }
            }
            let mut stmt = conn.prepare("SELECT device_seq, envelope FROM sealed WHERE base_seq IS NULL ORDER BY device_seq").map_err(CoreError::from)?;
            let rows: Vec<(u64, String)> = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))
                .map_err(CoreError::from)?
                .collect::<rusqlite::Result<_>>()
                .map_err(CoreError::from)?;
            // The server limits a push request to 32 MiB of JSON: stay well below it.
            let mut out = Vec::new();
            let mut bytes = 0usize;
            for (seq, text) in rows.into_iter().take(MAX_PUSH_BATCHES) {
                bytes += text.len();
                if !out.is_empty() && bytes > MAX_PUSH_BYTES {
                    break;
                }
                out.push((seq, serde_json::from_str::<Envelope>(&text).map_err(CoreError::from)?));
            }
            Ok(out)
        })
    }

    /// Pushes the whole outbox. Returns whether anything was sent.
    fn push_all(&self, net: &Net) -> Result<bool, SyncFail> {
        let mut sent_any = false;
        let mut gaps = 0;
        loop {
            let sealed = self.seal_outbox(net)?;
            let (Some(first), Some(last)) = (sealed.first().map(|s| s.0), sealed.last().map(|s| s.0)) else {
                return Ok(sent_any);
            };
            let request = PushRequest { base_seq: None, batches: sealed.into_iter().map(|s| s.1).collect() };
            match self.authed(net, |token| net.transport.push(token, &request)) {
                Ok(_) => {
                    self.step(net, |ctx| {
                        ctx.conn().execute("DELETE FROM sealed WHERE device_seq <= ?1 AND base_seq IS NULL", [last as i64]).map_err(CoreError::from)?;
                        Ok(())
                    })?;
                    sent_any = true;
                }
                Err(TransportError::Server(body)) if body.code == ErrorCode::Gap => {
                    // The server says it expects another number. Its word alone drops nothing: only what
                    // comes back in a pull (and is compared byte for byte there) settles a sealed envelope.
                    gaps += 1;
                    let expected = body.expected_device_seq.unwrap_or(0);
                    self.pull_all(net)?;
                    let next: Option<i64> = self.step(net, |ctx| {
                        Ok(ctx
                            .conn()
                            .query_row("SELECT min(device_seq) FROM sealed WHERE base_seq IS NULL", [], |r| r.get(0))
                            .map_err(CoreError::from)?)
                    })?;
                    let counter = self.step(net, |ctx| Ok(meta_u64(ctx.conn(), "device_seq")?))?;
                    let fits = match next {
                        Some(next) => next as u64 == expected,
                        None => counter + 1 == expected,
                    };
                    if !fits || gaps > 2 {
                        return Err(SyncFail::Fatal(format!(
                            "Der Sync-Server erwartet von diesem Gerät die Änderung Nr. {expected}, hat die Änderungen davor aber nicht ausgeliefert (dieses Gerät: Nr. {first} bis {last}). Es wird nicht weiter synchronisiert."
                        )));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Registers the practice's video-link Ed25519 public key on the sync server when created offline or rotated.
    pub(crate) fn sync_meet_key(&self, net: &Net) -> Result<(), SyncFail> {
        let pending = self.step(net, |ctx| {
            let p = crate::domain::practice::load_practice(ctx)?;
            if p.meet_key_pub.is_empty() {
                return Ok(None);
            }
            let registered = meta_get(ctx.conn(), "meet_key_registered")?;
            if registered.as_deref() == Some(p.meet_key_pub.as_str()) {
                return Ok(None);
            }
            let bytes = unb64(&p.meet_key_pub).and_then(|b| <[u8; 32]>::try_from(b).ok());
            Ok(bytes.map(|k| (p.meet_key_pub, k)))
        })?;
        if let Some((pub_str, public_key)) = pending {
            // An older sync server without /v1/meet-key answers 404: ignore silently so sync still works.
            match self.authed(net, |token| net.transport.meet_key_put(token, &MeetKey { public_key })) {
                Ok(_) => {
                    self.step(net, |ctx| Ok(meta_set(ctx.conn(), "meet_key_registered", &pub_str)?))?;
                }
                Err(TransportError::Server(body)) if body.code == ErrorCode::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    fn round_once(&self, net: &Net) -> Result<u64, SyncFail> {
        self.fetch_registry(net)?;
        self.refresh_keys(net)?;
        self.pull_all(net)?;
        // Before anything else is numbered: an exclusive envelope whose fate is open.
        self.settle_exclusive(net)?;
        self.upload_blobs(net)?;
        self.push_all(net)?;
        // Own envelopes come back with the next pull; take them now so the head is really the head.
        let head = self.pull_all(net)?;
        self.sync_meet_key(net)?;
        self.step(net, |ctx| Ok(meta_set(ctx.conn(), "last_sync", &now_iso())?))?;
        // Another device may have deleted or destroyed records: their files and traces go from this one too.
        self.read(crate::wipe::clean_up)?;
        Ok(head)
    }

    /// One whole round: registry, pull to head, blobs, push. Afterwards this device has seen everything the
    /// server had and the server has everything of this device; returns the last pulled seq.
    pub(crate) fn sync_round(&self, net: &Net) -> Result<u64, SyncFail> {
        for _ in 0..3 {
            match self.round_once(net) {
                Err(SyncFail::Retry) => continue,
                other => return other,
            }
        }
        Err(SyncFail::Fatal("Der Sync-Server liefert Änderungen von Geräten, die nicht in der Geräteliste stehen.".into()))
    }

    /// A round with bookkeeping for `sync_status`. The caller holds `op_lock`.
    pub(crate) fn run_sync_locked(&self) -> Result<u64, SyncFail> {
        let net = self.net()?;
        self.run_sync_with(&net)
    }

    /// [`Core::sync_round`] with bookkeeping for `sync_status`. The caller holds `op_lock`.
    pub(crate) fn run_sync_with(&self, net: &Net) -> Result<u64, SyncFail> {
        self.syncing.store(true, Ordering::SeqCst);
        let result = self.step(net, |ctx| Ok(crate::devices::write_version(ctx)?)).and_then(|()| self.sync_round(net));
        self.syncing.store(false, Ordering::SeqCst);
        let mut state = self.state();
        state.sync.last_attempt = Some(Instant::now());
        match &result {
            Ok(_) => state.sync.problem = None,
            Err(SyncFail::Offline) => state.sync.problem = Some(Problem { fatal: false, message: OFFLINE_MESSAGE.into() }),
            Err(SyncFail::Fatal(message)) => state.sync.problem = Some(Problem { fatal: true, message: message.clone() }),
            Err(SyncFail::Local(e)) => state.sync.problem = Some(Problem { fatal: false, message: e.message.clone() }),
            Err(SyncFail::Locked | SyncFail::Off | SyncFail::Retry) => {}
        }
        result
    }

    /// Fetches a blob this device does not have yet and stores it.
    pub(crate) fn fetch_blob(&self, reference: &Value) -> Result<Vec<u8>, CoreError> {
        let id: BlobId = reference.get("id").and_then(|v| v.as_str()).and_then(|s| s.parse().ok()).ok_or_else(|| internal("blob id"))?;
        let unreachable = || err("offline", "Die Datei liegt noch nicht auf diesem Gerät, und der Sync-Server ist nicht erreichbar.");
        let net = self.net().map_err(|fail| match fail {
            SyncFail::Off | SyncFail::Offline => unreachable(),
            other => other.into_error(),
        })?;
        let stored = self.authed(&net, |token| net.transport.blob_get(token, id)).map_err(|e| match e {
            TransportError::Offline(_) => unreachable(),
            other => net_error(other),
        })?;
        let state = self.state();
        if state.generation != net.generation {
            return Err(locked());
        }
        let session = state.ready()?;
        in_tx(session, &self.data_dir, |ctx| blobs::store_fetched(ctx.conn(), ctx.data_dir, reference, &stored))
    }
}
