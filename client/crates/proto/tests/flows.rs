//! The flows of design sections 4–6, played through with the public API only: what the client
//! core and the sync server will do with this crate.

use std::collections::BTreeMap;

use easyprax_proto::{
    api::*,
    auth, blob,
    change::split_into_batches,
    envelope,
    pairing::{self, PairingJoin, PairingOffer, PairingSecret},
    recovery::{self, RecoveryAuthKey},
    registry::{FoundingPin, RegistryHead},
    wrap, Change, DeviceId, DeviceKeys, Envelope, Error, Hlc, KeyRing, Op, PracticeId,
    PracticeKey, RecordId, RecoveryKey, Registry, RegistryEntry, RegistryState, Role, WrappedKey,
    FIRST_EPOCH, SCHEMA_VERSION,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;

const NOW: u64 = 1_800_000_000_000;

/// Everything crosses the "network" as JSON.
fn wire<T: Serialize + DeserializeOwned>(value: &T) -> T {
    serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
}

/// What the sync server keeps for one practice (no key, no plaintext).
struct Server {
    practice_id: PracticeId,
    registry: Vec<RegistryEntry>,
    state: RegistryState,
    wrapped: Vec<WrappedKey>,
    wrap_rk: Vec<u8>,
    log: Vec<Envelope>,
    last_device_seq: BTreeMap<DeviceId, u64>,
}

impl Server {
    fn create(req: CreatePracticeRequest) -> Self {
        let state = RegistryState::from_founding(&req.founding, req.practice_id, &FoundingPin::Unpinned).unwrap();
        let founder = state.device(req.founding.device.device_id).unwrap().public;
        req.wrapped_key.verify(req.practice_id, &founder).unwrap();
        assert_eq!(req.wrapped_key.recipient, founder.device_id);
        assert_eq!(req.wrap_rk.len(), recovery::WRAP_RK_LEN);
        Self {
            practice_id: req.practice_id,
            registry: vec![req.founding],
            state,
            wrapped: vec![req.wrapped_key],
            wrap_rk: req.wrap_rk,
            log: Vec::new(),
            last_device_seq: BTreeMap::new(),
        }
    }

    fn login(&self, req: &LoginRequest) -> Result<(), ErrorBody> {
        let device = self
            .state
            .active_device(req.device_id)
            .ok_or_else(|| ErrorBody::new(ErrorCode::Unauthorized, "unknown device"))?;
        auth::verify_login(&device.public, req.practice_id, &req.nonce, &req.signature)
            .map_err(|_| ErrorBody::new(ErrorCode::Unauthorized, "bad signature"))
    }

    fn append(&mut self, caller: Option<DeviceId>, req: RegistryAppendRequest) -> Result<RegistryAppendResponse, ErrorBody> {
        let bad = |m: &str| ErrorBody::new(ErrorCode::BadRequest, m);
        if let Some(caller) = caller {
            if !self.state.is_admin(caller) {
                return Err(ErrorBody::new(ErrorCode::Forbidden, "not an admin"));
            }
        }
        let mut state = self.state.clone();
        for entry in &req.entries {
            state.apply(entry).map_err(|e| bad(&e.to_string()))?;
        }
        for key in &req.wrapped_keys {
            let signer = state.device(key.by).filter(|d| d.is_admin()).ok_or_else(|| bad("wrapper not admin"))?;
            key.verify(self.practice_id, &signer.public).map_err(|_| bad("wrapped key"))?;
            if !state.is_active(key.recipient) {
                return Err(bad("recipient not active"));
            }
        }
        self.state = state;
        self.registry.extend(req.entries);
        self.wrapped.extend(req.wrapped_keys);
        Ok(RegistryAppendResponse { head: self.state.head() })
    }

    fn keys(&self, device: DeviceId) -> KeysResponse {
        KeysResponse {
            wrapped_keys: self.wrapped.iter().filter(|k| k.recipient == device).cloned().collect(),
            key_ring: None,
            wrap_rk: None,
        }
    }

    fn push(&mut self, caller: DeviceId, req: PushRequest) -> Result<PushResponse, ErrorBody> {
        let head = self.log.len() as u64;
        if req.base_seq.is_some_and(|base| base != head) {
            return Err(ErrorBody::conflict(head));
        }
        let sender = self
            .state
            .active_device(caller)
            .ok_or_else(|| ErrorBody::new(ErrorCode::Forbidden, "revoked"))?
            .public;
        let mut next = self.last_device_seq.get(&caller).copied().unwrap_or(0) + 1;
        for env in &req.batches {
            env.verify_signature(self.practice_id, &sender)
                .map_err(|e| ErrorBody::new(ErrorCode::BadRequest, e.to_string()))?;
            if env.device_seq() != next {
                return Err(ErrorBody::gap(next));
            }
            next += 1;
        }
        self.last_device_seq.insert(caller, next - 1);
        let seqs = (head + 1..=head + req.batches.len() as u64).collect();
        self.log.extend(req.batches);
        Ok(PushResponse { seqs, head_seq: self.log.len() as u64 })
    }

    fn pull(&self, query: PullQuery) -> PullResponse {
        let limit = query.limit.unwrap_or(DEFAULT_PULL_LIMIT).min(MAX_PULL_LIMIT) as usize;
        let batches: Vec<SequencedEnvelope> = self
            .log
            .iter()
            .enumerate()
            .skip(query.after as usize)
            .take(limit)
            .map(|(i, envelope)| SequencedEnvelope { seq: i as u64 + 1, envelope: envelope.clone() })
            .collect();
        let last = batches.last().map_or(query.after, |b| b.seq);
        PullResponse { batches, head_seq: self.log.len() as u64, has_more: last < self.log.len() as u64, compacted_before: None }
    }
}

/// What a client device keeps.
struct Device {
    keys: DeviceKeys,
    practice_id: PracticeId,
    pin: [u8; 32],
    head: Option<RegistryHead>,
    ring: KeyRing,
    device_seq: u64,
    clock: Option<Hlc>,
    last_seq: u64,
    seen: BTreeMap<DeviceId, u64>,
    applied: Vec<Change>,
}

impl Device {
    fn registry(&mut self, server: &Server) -> RegistryState {
        let entries = wire(&RegistryResponse { entries: server.registry.clone() }).entries;
        let state = Registry::verify(&entries, self.practice_id, &FoundingPin::Hash(self.pin), self.head.as_ref()).unwrap();
        self.head = Some(state.head());
        state
    }

    fn change(&mut self, name: &str) -> Change {
        let hlc = Hlc::now(self.clock.as_ref(), NOW, self.keys.device_id());
        self.clock = Some(hlc);
        Change {
            record_type: "client".into(),
            record_id: RecordId::new(),
            op: Op::Upsert,
            fields: BTreeMap::from([("name".to_string(), json!(name))]),
            hlc,
            schema: SCHEMA_VERSION,
        }
    }

    fn push(&mut self, server: &mut Server, changes: Vec<Change>, exclusive: bool) -> Result<PushResponse, ErrorBody> {
        let mut seq = self.device_seq;
        let batches = split_into_batches(changes)
            .unwrap()
            .iter()
            .map(|batch| {
                seq += 1;
                envelope::seal(batch, self.practice_id, &self.keys, seq, self.ring.current()).unwrap()
            })
            .collect();
        let req = PushRequest { base_seq: exclusive.then_some(self.last_seq), batches };
        let res = server.push(self.keys.device_id(), wire(&req))?;
        self.device_seq = seq;
        Ok(res)
    }

    fn pull(&mut self, server: &Server) {
        let state = self.registry(server);
        loop {
            let res = wire(&server.pull(PullQuery { after: self.last_seq, limit: Some(2) }));
            for item in res.batches {
                assert_eq!(item.seq, self.last_seq + 1, "server seqs have no gaps");
                let sender = state.device(item.envelope.device_id()).expect("sender is in the registry").public;
                let batch = envelope::open(&item.envelope, self.practice_id, &sender, &self.ring).unwrap();
                let expected = self.seen.get(&sender.device_id).copied().unwrap_or(0) + 1;
                assert_eq!(item.envelope.device_seq(), expected, "device seqs have no gaps");
                self.seen.insert(sender.device_id, expected);
                for change in batch.changes {
                    if change.hlc.device_id != self.keys.device_id() {
                        let local = self.clock.unwrap_or(Hlc::now(None, NOW, self.keys.device_id()));
                        self.clock = Some(local.observe(&change.hlc, NOW));
                    }
                    self.applied.push(change);
                }
                self.last_seq = item.seq;
            }
            if !res.has_more {
                break;
            }
        }
    }
}

#[test]
fn create_login_pair_sync_recover() {
    // ---- Create a practice ---------------------------------------------------------------
    let practice_id = PracticeId::new();
    let laptop_keys = DeviceKeys::generate();
    let rk = RecoveryKey::generate();
    let sheet = rk.to_text().to_string(); // printed
    let pk = PracticeKey::generate(FIRST_EPOCH);
    let founding = Registry::founding(practice_id, &laptop_keys, &RecoveryAuthKey::derive(&rk), NOW);
    let create = CreatePracticeRequest {
        practice_id,
        wrapped_key: wrap::wrap_pk_for_device(&laptop_keys.public(), practice_id, &pk, &laptop_keys).unwrap(),
        wrap_rk: recovery::wrap_rk(&rk, practice_id, &pk),
        founding: founding.clone(),
        access_code: None,
    };
    drop(rk);
    let mut server = Server::create(wire(&create));
    let mut laptop = Device {
        keys: laptop_keys,
        practice_id,
        pin: founding.hash(practice_id),
        head: None,
        ring: KeyRing::new(pk),
        device_seq: 0,
        clock: None,
        last_seq: 0,
        seen: BTreeMap::new(),
        applied: Vec::new(),
    };

    // ---- Login -----------------------------------------------------------------------------
    let challenge = ChallengeResponse { practice_id, nonce: auth::new_nonce(), expires_in_secs: CHALLENGE_TTL_SECS };
    let challenge = wire(&challenge);
    let login = LoginRequest {
        practice_id,
        device_id: laptop.keys.device_id(),
        nonce: challenge.nonce,
        signature: auth::sign_login(&laptop.keys, practice_id, &challenge.nonce),
    };
    server.login(&wire(&login)).unwrap();
    let stranger = DeviceKeys::generate();
    let bad_login = LoginRequest {
        device_id: stranger.device_id(),
        signature: auth::sign_login(&stranger, practice_id, &challenge.nonce),
        ..login.clone()
    };
    assert_eq!(server.login(&bad_login).unwrap_err().code, ErrorCode::Unauthorized);

    // ---- First changes ---------------------------------------------------------------------
    let changes: Vec<Change> = (0..300).map(|i| laptop.change(&format!("Klientin {i}"))).collect();
    let pushed = laptop.push(&mut server, changes, false).unwrap();
    assert_eq!((pushed.seqs.clone(), pushed.head_seq), (vec![1, 2], 2));
    laptop.pull(&server);
    assert_eq!(laptop.applied.len(), 300);

    // ---- Pairing: laptop (admin) adds the phone ---------------------------------------------
    let secret = PairingSecret::generate();
    let code = secret.to_code().to_string(); // shown on the laptop
    let state = laptop.registry(&server);
    let open = PairingCreateRequest {
        ticket: secret.ticket(),
        offer: PairingOffer::new(&secret, practice_id, &laptop.keys.public(), state.founding_hash()),
    };
    let mailbox = wire(&open);
    assert!(pairing::is_valid_ticket(&mailbox.ticket));
    assert_eq!(mailbox.offer.admin, state.active_device(laptop.keys.device_id()).unwrap().public);

    // Phone: types the code, reads the mailbox.
    let phone_secret = PairingSecret::from_code(&code.to_lowercase()).unwrap();
    assert_eq!(phone_secret.ticket(), mailbox.ticket);
    let status = wire(&PairingStatusResponse { state: PairingState::Open, offer: mailbox.offer.clone(), join: None, expires_in_secs: 600 });
    status.offer.verify(&phone_secret).unwrap();
    let phone_keys = DeviceKeys::generate();
    let join = wire(&PairingJoinRequest { join: PairingJoin::new(&phone_secret, &phone_keys.public(), Some("Handy")).unwrap() });
    let phone_number = pairing::check_number(&status.offer.admin, &phone_keys.public(), &phone_secret);

    // Laptop: sees the join, compares the number, signs.
    let status = wire(&PairingStatusResponse { state: PairingState::Joined, offer: mailbox.offer.clone(), join: Some(join.join), expires_in_secs: 500 });
    let joined = status.join.unwrap();
    assert_eq!(joined.verify(&secret).unwrap().as_deref(), Some("Handy"));
    assert_eq!(pairing::check_number(&laptop.keys.public(), &joined.device, &secret), phone_number);
    let append = RegistryAppendRequest {
        entries: vec![Registry::add_device(&state, &laptop.keys, joined.device, Role::Admin, NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&joined.device, practice_id, laptop.ring.current(), &laptop.keys).unwrap()],
        pairing_ticket: Some(mailbox.ticket.clone()),
        ..Default::default()
    };
    let appended = server.append(Some(laptop.keys.device_id()), wire(&append)).unwrap();
    assert_eq!(appended.head.seq, 1);

    // Phone: sees "completed", pins the registry from the offer, gets its key, syncs.
    let mut phone = Device {
        keys: phone_keys,
        practice_id: status.offer.practice_id,
        pin: status.offer.founding_hash,
        head: None,
        ring: KeyRing::new(PracticeKey::generate(999)), // placeholder until the keys arrive
        device_seq: 0,
        clock: None,
        last_seq: 0,
        seen: BTreeMap::new(),
        applied: Vec::new(),
    };
    let state = phone.registry(&server);
    assert!(state.is_active(phone.keys.device_id()));
    let keys = wire(&server.keys(phone.keys.device_id()));
    assert_eq!(keys.wrapped_keys.len(), 1);
    let wrapped = &keys.wrapped_keys[0];
    assert_eq!(wrapped.by, status.offer.admin.device_id);
    let admin = state.device(wrapped.by).filter(|d| d.role == Role::Admin).unwrap().public;
    phone.ring = KeyRing::new(wrap::unwrap_pk_for_device(wrapped, practice_id, &phone.keys, &admin).unwrap());
    phone.pull(&server);
    assert_eq!(phone.applied, laptop.applied);

    // ---- Both edit; exclusive push ---------------------------------------------------------
    let c = phone.change("vom Handy");
    assert!(c.hlc > laptop.applied.last().unwrap().hlc, "the phone's clock moved past what it saw");
    phone.push(&mut server, vec![c], false).unwrap();
    let c = laptop.change("Rechnung 2026-001");
    let conflict = laptop.push(&mut server, vec![c.clone()], true).unwrap_err();
    assert_eq!((conflict.code, conflict.head_seq), (ErrorCode::Conflict, Some(3)));
    laptop.pull(&server);
    laptop.push(&mut server, vec![c], true).unwrap();
    laptop.pull(&server);
    phone.pull(&server);
    assert_eq!(phone.applied, laptop.applied);
    assert_eq!(phone.applied.len(), 302);

    // A replayed or skipped device_seq is refused by the server.
    let replay = server.log[0].clone();
    let gap = server.push(laptop.keys.device_id(), PushRequest { base_seq: None, batches: vec![replay.clone()] }).unwrap_err();
    assert_eq!((gap.code, gap.expected_device_seq), (ErrorCode::Gap, Some(4)));
    // An envelope pushed under another device's login is refused.
    assert_eq!(
        server.push(phone.keys.device_id(), PushRequest { base_seq: None, batches: vec![replay] }).unwrap_err().code,
        ErrorCode::BadRequest
    );

    // ---- A blob referenced from a change -----------------------------------------------------
    let (blob_key, stored) = blob::encrypt_blob(b"%PDF-1.7 ...").unwrap();
    blob::check_stored_size(stored.len()).unwrap();
    let mut c = laptop.change("Rechnung mit PDF");
    c.fields.insert("pdf".into(), serde_json::to_value(&blob_key).unwrap());
    laptop.push(&mut server, vec![c], false).unwrap();
    phone.pull(&server);
    let received: blob::BlobKey = serde_json::from_value(phone.applied.last().unwrap().fields["pdf"].clone()).unwrap();
    assert_eq!(api_path_id(&received), paths::blob(blob_key.id));
    assert_eq!(blob::decrypt_blob(&received, &stored).unwrap(), b"%PDF-1.7 ...");

    // ---- Recovery: both devices are gone, only the sheet is left ------------------------------
    let rk = RecoveryKey::from_text(&sheet).unwrap();
    let recovery_key = recovery::recovery_auth_key(&rk);
    let ask = wire(&ChallengeRequest::Recovery { recovery_pub: recovery_key.public() });
    let ChallengeRequest::Recovery { recovery_pub } = ask else { panic!() };
    assert_eq!(recovery_pub, server.state.recovery_public(), "the server finds the practice by this key");
    let challenge = wire(&ChallengeResponse { practice_id: server.practice_id, nonce: auth::new_nonce(), expires_in_secs: 120 });
    let login = wire(&RecoveryLoginRequest {
        practice_id: challenge.practice_id,
        nonce: challenge.nonce,
        proof: recovery_key.proof(challenge.practice_id, &challenge.nonce),
    });
    recovery::verify_recovery_proof(&server.state.recovery_public(), login.practice_id, &login.nonce, &login.proof).unwrap();
    let granted = wire(&RecoveryLoginResponse { token: "t".into(), expires_in_secs: 900, wrap_rk: server.wrap_rk.clone(), key_ring: None });

    let practice_id = challenge.practice_id;
    let entries = wire(&RegistryResponse { entries: server.registry.clone() }).entries;
    let state = Registry::verify(&entries, practice_id, &FoundingPin::Recovery(recovery_key.public()), None).unwrap();
    let pk = recovery::unwrap_rk(&rk, practice_id, &granted.wrap_rk).unwrap();
    let tablet_keys = DeviceKeys::generate();
    let append = RegistryAppendRequest {
        entries: vec![Registry::add_recovered_device(&state, &recovery_key, tablet_keys.public(), NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&tablet_keys.public(), practice_id, &pk, &tablet_keys).unwrap()],
        ..Default::default()
    };
    server.append(None, wire(&append)).unwrap();
    let mut tablet = Device {
        keys: tablet_keys,
        practice_id,
        pin: state.founding_hash(),
        head: Some(state.head()),
        ring: KeyRing::new(pk),
        device_seq: 0,
        clock: None,
        last_seq: 0,
        seen: BTreeMap::new(),
        applied: Vec::new(),
    };
    tablet.pull(&server);
    assert_eq!(tablet.applied, phone.applied);

    // The recovered device is admin: it revokes the lost laptop, which can then no longer push,
    // and the phone learns it from the chain.
    let state = tablet.registry(&server);
    let revoke = Registry::revoke_device(&state, &tablet.keys, laptop.keys.device_id(), NOW).unwrap();
    server.append(Some(tablet.keys.device_id()), wire(&RegistryAppendRequest { entries: vec![revoke], ..Default::default() })).unwrap();
    let c = laptop.change("nach dem Widerruf");
    assert_eq!(laptop.push(&mut server, vec![c], false).unwrap_err().code, ErrorCode::Forbidden);
    let state = phone.registry(&server);
    assert!(!state.is_active(laptop.keys.device_id()) && state.is_admin(tablet.keys.device_id()));
    // Its old changes stay readable.
    phone.pull(&server);

    // A server that hides the revocation is caught by the stored head.
    let shortened = &server.registry[..server.registry.len() - 1];
    assert!(Registry::verify(shortened, practice_id, &FoundingPin::Hash(phone.pin), phone.head.as_ref()).is_err());

    // A revoked device cannot append to the registry.
    assert_eq!(
        server.append(Some(laptop.keys.device_id()), RegistryAppendRequest::default()).unwrap_err().code,
        ErrorCode::Forbidden
    );
    // Nothing the server holds opens without a key.
    let outsider = KeyRing::new(PracticeKey::generate(FIRST_EPOCH));
    let first = &server.log[0];
    let sender = state.device(first.device_id()).unwrap().public;
    assert_eq!(envelope::open(first, practice_id, &sender, &outsider).unwrap_err(), Error::Decrypt);
}

fn api_path_id(key: &blob::BlobKey) -> String {
    paths::blob(key.id)
}
