//! Adding a device (design section 5), both sides, exactly as the protocol crate's flow test plays it.
//!
//! Offering device: `pairing_start` opens a mailbox on the server and shows the code; `pairing_state` polls
//! the mailbox, checks the join message's MAC and exposes the check number; `pairing_confirm(true)` appends
//! the registry entry and the wrapped practice key.
//! Joining device: `pairing_join` checks the offer's MAC, makes vault and keys and posts its keys;
//! `pairing_state` polls until the admin confirmed, then logs in, verifies the registry against the founding
//! hash from the offer, unwraps the practice key and pulls everything.

use std::sync::Arc;
use std::time::{Duration, Instant};

use easyprax_docs::qr_svg;
use easyprax_proto::api::{ErrorCode, PairingCreateRequest, PairingJoinRequest, PairingState as ServerState, RegistryAppendRequest};
use easyprax_proto::pairing::{self, PairingJoin, PairingOffer, PairingSecret};
use easyprax_proto::registry::FoundingPin;
use easyprax_proto::{wrap, DeviceKeys, KeyRing, Registry, Role};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::db::meta_set;
use crate::error::{err, fail, internal, invalid, locked, CoreError, Result};
use crate::state::{load_keyring, save_keyring, save_registry, Mode};
use crate::sync::net_error;
use crate::transport::{check_server_url, Transport, TransportError};
use crate::util::{ms_to_iso, now_ms};
use crate::vault::{self, check_passphrase, VaultState};
use crate::Core;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Waiting,
    Confirm,
    Done,
    Expired,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Waiting => "waiting",
            Phase::Confirm => "confirm",
            Phase::Done => "done",
            Phase::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Offering,
    Joining,
}

/// A running pairing; lives in memory only.
pub(crate) struct Pairing {
    side: Side,
    phase: Phase,
    secret: PairingSecret,
    ticket: String,
    transport: Arc<dyn Transport>,
    expires: Instant,
    check_number: String,
    /// Offering side: the verified join message.
    join: Option<(PairingJoin, Option<String>)>,
    /// Joining side: the admin device named in the (MAC-checked) offer; only it may hand over the key.
    admin: Option<easyprax_proto::DeviceId>,
}

impl Pairing {
    fn view(&self) -> Value {
        let show = matches!(self.phase, Phase::Confirm | Phase::Done);
        json!({ "state": self.phase.name(), "check_number": if show { self.check_number.as_str() } else { "" } })
    }
}

fn no_pairing() -> CoreError {
    err("no_pairing", "Es läuft keine Kopplung.")
}

fn expired<T>() -> Result<T> {
    fail("pairing_expired", "Die Kopplung ist abgelaufen. Bitte neu beginnen.")
}

fn gone(e: &TransportError) -> bool {
    matches!(e.code(), Some(ErrorCode::Expired | ErrorCode::NotFound))
}

#[derive(Deserialize)]
pub(crate) struct JoinArgs {
    #[serde(default)]
    server_url: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    passphrase: String,
    #[serde(default)]
    device_label: String,
}

impl Core {
    /// Offering device: opens the mailbox and returns code and QR.
    pub(crate) fn pairing_start(&self) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let net = self.net().map_err(|f| match f {
            crate::sync::SyncFail::Off => err(
                "sync_off",
                "Zum Hinzufügen eines Geräts muss zuerst die Synchronisierung eingerichtet sein (Einstellungen → Geräte und Synchronisierung).",
            ),
            other => other.into_error(),
        })?;
        self.fetch_registry(&net).map_err(|f| f.into_error())?;
        let founding_hash = self.read(|ctx| Ok(ctx.registry()?.founding_hash()))?;
        let secret = PairingSecret::generate();
        let ticket = secret.ticket();
        let offer = PairingOffer::new(&secret, net.practice_id, &net.device, founding_hash);
        let created = self
            .authed(&net, |token| net.transport.pairing_create(token, &PairingCreateRequest { ticket: ticket.clone(), offer: offer.clone() }))
            .map_err(net_error)?;
        let code = secret.to_code().to_string();
        let out = json!({ "code": code, "qr_svg": qr_svg(&code), "expires_at": ms_to_iso(now_ms() + created.expires_in_secs * 1000) });
        let mut state = self.state();
        if state.generation != net.generation {
            return Err(locked());
        }
        state.pairing = Some(Pairing {
            side: Side::Offering,
            phase: Phase::Waiting,
            secret,
            ticket,
            transport: net.transport.clone(),
            expires: Instant::now() + Duration::from_secs(created.expires_in_secs),
            check_number: String::new(),
            join: None,
            admin: None,
        });
        Ok(out)
    }

    /// Both sides: where the pairing stands; polls the server's mailbox.
    pub(crate) fn pairing_state(&self) -> Result<Value> {
        let (side, phase, ticket, transport, generation) = {
            let mut state = self.state();
            let generation = state.generation;
            let pairing = state.pairing.as_mut().ok_or_else(no_pairing)?;
            if matches!(pairing.phase, Phase::Waiting | Phase::Confirm) && Instant::now() > pairing.expires {
                pairing.phase = Phase::Expired;
            }
            (pairing.side, pairing.phase, pairing.ticket.clone(), pairing.transport.clone(), generation)
        };
        let waiting_for_server = matches!((side, phase), (Side::Offering, Phase::Waiting) | (Side::Joining, Phase::Confirm));
        if !waiting_for_server {
            return self.pairing_view(generation);
        }
        let status = match transport.pairing_status(&ticket) {
            Ok(status) => status,
            Err(e) if gone(&e) => {
                self.pairing_phase(generation, Phase::Expired);
                return self.pairing_view(generation);
            }
            // Not reachable right now: the UI polls again.
            Err(_) => return self.pairing_view(generation),
        };
        match (side, status.state, status.join) {
            (Side::Offering, ServerState::Joined, Some(join)) => {
                let mut state = self.state();
                if state.generation != generation {
                    return Err(locked());
                }
                let own = state.ready()?.keys.public();
                let pairing = state.pairing.as_mut().ok_or_else(no_pairing)?;
                // Nothing of the join message is used before its MAC is checked: the server cannot swap keys.
                match join.verify(&pairing.secret) {
                    Ok(label) => {
                        pairing.check_number = pairing::check_number(&own, &join.device, &pairing.secret);
                        pairing.join = Some((join, label));
                        pairing.phase = Phase::Confirm;
                    }
                    Err(_) => pairing.phase = Phase::Expired,
                }
            }
            (Side::Joining, ServerState::Completed, _) => {
                // Offline in the middle: stay in "confirm", the next poll tries again.
                match self.finish_join(generation, transport.as_ref()) {
                    Ok(()) => {}
                    Err(e) if e.code == "offline" => {}
                    Err(e) => return Err(e),
                }
            }
            _ => {}
        }
        self.pairing_view(generation)
    }

    fn pairing_phase(&self, generation: u64, phase: Phase) {
        let mut state = self.state();
        if state.generation == generation {
            if let Some(pairing) = state.pairing.as_mut() {
                pairing.phase = phase;
            }
        }
    }

    fn pairing_view(&self, generation: u64) -> Result<Value> {
        let state = self.state();
        match &state.pairing {
            Some(pairing) => Ok(pairing.view()),
            // The join finished and the state moved on, or the device was locked.
            None if state.generation != generation => Err(locked()),
            None => Err(no_pairing()),
        }
    }

    /// Offering device: the user compared the check number.
    pub(crate) fn pairing_confirm(&self, accept: bool) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let (join, label, ticket) = {
            let mut state = self.state();
            let pairing = state.pairing.as_mut().ok_or_else(no_pairing)?;
            if pairing.side != Side::Offering || pairing.phase != Phase::Confirm || Instant::now() > pairing.expires {
                if !accept {
                    pairing.phase = Phase::Expired;
                    return Ok(pairing.view());
                }
                return expired();
            }
            if !accept {
                pairing.phase = Phase::Expired;
                return Ok(pairing.view());
            }
            let (join, label) = pairing.join.clone().ok_or_else(no_pairing)?;
            (join, label, pairing.ticket.clone())
        };
        let net = self.net().map_err(|f| f.into_error())?;
        let mut attempt = 0;
        loop {
            self.fetch_registry(&net).map_err(|f| f.into_error())?;
            self.refresh_keys(&net).map_err(|f| f.into_error())?;
            let request = self.read(|ctx| {
                let registry = ctx.registry()?;
                let ring = load_keyring(ctx.conn())?;
                let entry = Registry::add_device(&registry, ctx.keys, join.device, Role::Admin, now_ms())
                    .map_err(|_| err("invalid", "Dieses Gerät gehört schon zur Praxis oder lässt sich nicht hinzufügen."))?;
                let wrapped = wrap::wrap_pk_for_device(&join.device, net.practice_id, ring.current(), ctx.keys)?;
                Ok(RegistryAppendRequest { entries: vec![entry], wrapped_keys: vec![wrapped], pairing_ticket: Some(ticket.clone()), ..Default::default() })
            })?;
            match self.authed(&net, |token| net.transport.registry_append(token, &request)) {
                Ok(_) => break,
                // Another admin appended in between: build the entry on the new head.
                Err(e) if e.code() == Some(ErrorCode::Conflict) && attempt < 2 => attempt += 1,
                Err(e) if gone(&e) => {
                    self.pairing_phase(net.generation, Phase::Expired);
                    return expired();
                }
                Err(e) => return Err(net_error(e)),
            }
        }
        self.fetch_registry(&net).map_err(|f| f.into_error())?;
        let label = label.map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).unwrap_or_else(|| "Neues Gerät".into());
        self.write_at(net.generation, |ctx| crate::devices::write_label(ctx, &join.device.device_id.to_string(), &label))?;
        self.pairing_phase(net.generation, Phase::Done);
        // The label reaches the new device with the next push.
        let _ = self.run_sync_with(&net);
        self.pairing_view(net.generation)
    }

    /// Both sides, any state, never an error. The joining device is back to stage "new".
    pub(crate) fn pairing_cancel(&self) -> Result<Value> {
        let mut state = self.state();
        if state.session.as_ref().is_some_and(|s| s.mode == Mode::Joining) {
            let _ = self.reset(&mut state);
        }
        state.pairing = None;
        Ok(json!({}))
    }

    /// New device: join with the code.
    pub(crate) fn pairing_join(&self, args: JoinArgs) -> Result<Value> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.state().occupied() {
            return fail("already_set_up", "Auf diesem Gerät ist schon eine Praxis eingerichtet.");
        }
        let url = check_server_url(&args.server_url)?;
        let secret = PairingSecret::from_code(&args.code)
            .map_err(|_| err("bad_pairing_code", "Der Kopplungscode ist nicht vollständig oder enthält einen Tippfehler."))?;
        let device_label = args.device_label.trim().to_string();
        if device_label.is_empty() {
            return invalid("Der Name des Geräts fehlt.");
        }
        check_passphrase(&args.passphrase)?;

        let transport = (self.options.connect)(&url)?;
        let ticket = secret.ticket();
        let status = transport.pairing_status(&ticket).map_err(|e| {
            if gone(&e) {
                err("pairing_expired", "Dieser Kopplungscode ist unbekannt oder abgelaufen. Bitte am anderen Gerät einen neuen Code erzeugen.")
            } else {
                net_error(e)
            }
        })?;
        if status.state != ServerState::Open {
            return fail("pairing_expired", "Dieser Kopplungscode wurde schon verwendet. Bitte am anderen Gerät einen neuen Code erzeugen.");
        }
        status.offer.verify(&secret).map_err(|_| err("server", "Der Sync-Server hat ein verändertes Kopplungsangebot geliefert. Die Kopplung wurde abgebrochen."))?;

        let keys = DeviceKeys::generate();
        let check_number = pairing::check_number(&status.offer.admin, &keys.public(), &secret);
        let join = PairingJoin::new(&secret, &keys.public(), Some(&device_label)).map_err(|_| err("invalid", "Der Name des Geräts ist zu lang."))?;
        let (file, session) = self.install(&args.passphrase, VaultState::Joining, status.offer.practice_id, &keys, status.offer.founding_hash, None)?;
        meta_set(&session.conn, "server_url", &url)?;
        if let Err(e) = transport.pairing_join(&ticket, &PairingJoinRequest { join }) {
            drop(session);
            crate::setup::wipe_files(&self.data_dir)?;
            return Err(if gone(&e) || e.code() == Some(ErrorCode::Conflict) {
                err("pairing_expired", "Dieser Kopplungscode ist abgelaufen oder wurde schon verwendet.")
            } else {
                net_error(e)
            });
        }
        let mut state = self.state();
        self.adopt(&mut state, file, session, &device_label)?;
        let pairing = Pairing {
            side: Side::Joining,
            phase: Phase::Confirm,
            secret,
            ticket,
            transport,
            expires: Instant::now() + Duration::from_secs(status.expires_in_secs),
            check_number,
            join: None,
            admin: Some(status.offer.admin.device_id),
        };
        let view = pairing.view();
        state.pairing = Some(pairing);
        Ok(view)
    }

    /// New device, after the admin confirmed: log in, check the registry, get the practice key, pull everything.
    fn finish_join(&self, generation: u64, transport: &dyn Transport) -> Result<()> {
        let _op = self.op_lock.lock().unwrap_or_else(|p| p.into_inner());
        let (device_id, practice_id, pin, offer_admin) = {
            let state = self.state();
            if state.generation != generation {
                return Err(locked());
            }
            let session = state.session.as_ref().filter(|s| s.mode == Mode::Joining).ok_or_else(no_pairing)?;
            let admin = state.pairing.as_ref().and_then(|p| p.admin).ok_or_else(no_pairing)?;
            (session.keys.device_id(), session.practice_id, session.pin, admin)
        };
        let token = self.login_open(transport, generation).map_err(net_error)?.token;
        let entries = transport.registry(&token).map_err(net_error)?.entries;
        let tampered = || err("server", "Der Sync-Server hat eine Geräteliste oder einen Schlüssel geliefert, die nicht zum Kopplungscode passen. Die Kopplung wurde abgebrochen.");
        let registry = Registry::verify(&entries, practice_id, &FoundingPin::Hash(pin), None).map_err(|_| tampered())?;
        if !registry.is_active(device_id) {
            return Err(tampered());
        }
        let answer = transport.keys(&token).map_err(net_error)?;
        if let Some(expected) = registry.wrap_rk_hash() {
            if answer.wrap_rk.as_deref().map(easyprax_proto::sha256_bytes) != Some(expected) {
                return Err(tampered());
            }
        }
        if let Some(expected) = registry.key_ring_hash() {
            if answer.key_ring.as_deref().map(easyprax_proto::sha256_bytes) != Some(expected) {
                return Err(tampered());
            }
        }
        // The practice key is accepted only from the device whose offer the pairing code authenticated, and
        // only while that device is an active admin: a revoked device (or any other admin the server might
        // pick) cannot slip in a key of its own.
        let wrapped = answer
            .wrapped_keys
            .iter()
            .filter(|k| k.recipient == device_id && k.by == offer_admin && k.epoch == registry.current_epoch())
            .max_by_key(|k| k.epoch)
            .ok_or_else(tampered)?;
        let admin = registry.active_device(offer_admin).filter(|d| d.is_admin()).ok_or_else(tampered)?.public;
        let ring = {
            let state = self.state();
            if state.generation != generation {
                return Err(locked());
            }
            let session = state.session.as_ref().ok_or_else(locked)?;
            let pk = wrap::unwrap_pk_for_device(wrapped, practice_id, &session.keys, &admin).map_err(|_| tampered())?;
            match &answer.key_ring {
                Some(sealed) => KeyRing::open(pk, practice_id, sealed).map_err(|_| tampered())?,
                None => KeyRing::new(pk),
            }
        };

        {
            let mut state = self.state();
            if state.generation != generation {
                return Err(locked());
            }
            let session = state.session.as_ref().ok_or_else(locked)?;
            save_keyring(&session.conn, &ring)?;
            if let Some(wrap_rk) = &answer.wrap_rk {
                meta_set(&session.conn, "wrap_rk", &crate::util::b64(wrap_rk))?;
            }
            save_registry(&session.conn, &entries, &registry)?;
            meta_set(&session.conn, "registered", "1")?;
            let file = state.vault.as_ref().ok_or_else(|| internal("vault"))?.with_payload(VaultState::Ready, &session.vault_key, &session.payload)?;
            vault::write(&self.data_dir, &file)?;
            state.vault = Some(file);
            if let Some(session) = state.session.as_mut() {
                session.mode = Mode::Ready;
            }
            if let Some(pairing) = state.pairing.as_mut() {
                pairing.phase = Phase::Done;
            }
            state.last_touch = Instant::now();
        }
        // From seq 0. If this fails the device is set up all the same and catches up with the next sync.
        let _ = self.run_sync_locked();
        Ok(())
    }
}
