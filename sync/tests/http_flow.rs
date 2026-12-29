//! The scenario of the protocol crate's `tests/flows.rs`, played over real HTTP against
//! `spawn_test_server()` from synchronous code: create, login, sync, pairing, exclusive push,
//! blob, recovery, revocation.

mod common;

use std::collections::BTreeMap;

use common::*;
use easyprax_proto::{
    api::*,
    blob,
    change::split_into_batches,
    envelope,
    pairing::{self, PairingJoin, PairingOffer, PairingSecret},
    recovery,
    registry::{FoundingPin, RegistryHead},
    wrap, Change, DeviceId, DeviceKeys, Error, Hlc, KeyRing, PracticeId, PracticeKey, RecoveryKey, Registry,
    RegistryState, Role, FIRST_EPOCH,
};
use easyprax_sync::{spawn_test_server, spawn_test_server_with, Config};

/// What a client device keeps.
struct Device {
    keys: DeviceKeys,
    practice_id: PracticeId,
    token: String,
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
    fn new(keys: DeviceKeys, practice_id: PracticeId, pin: [u8; 32], ring: KeyRing) -> Self {
        Self {
            keys,
            practice_id,
            token: String::new(),
            pin,
            head: None,
            ring,
            device_seq: 0,
            clock: None,
            last_seq: 0,
            seen: BTreeMap::new(),
            applied: Vec::new(),
        }
    }

    fn login(&mut self, api: &Api) {
        self.token = api.login(self.practice_id, &self.keys).unwrap();
    }

    /// Fetches the chain and verifies it against the pin and the last head.
    fn registry(&mut self, api: &Api) -> RegistryState {
        let entries = api.get::<RegistryResponse>(paths::REGISTRY, Some(&self.token)).unwrap().entries;
        let state = Registry::verify(&entries, self.practice_id, &FoundingPin::Hash(self.pin), self.head.as_ref()).unwrap();
        self.head = Some(state.head());
        state
    }

    fn change(&mut self, name: &str) -> Change {
        let mut change = change(&self.keys, name);
        change.hlc = Hlc::now(self.clock.as_ref(), NOW, self.keys.device_id());
        self.clock = Some(change.hlc);
        change
    }

    fn push(&mut self, api: &Api, changes: Vec<Change>, exclusive: bool) -> Result<PushResponse, ErrorBody> {
        let mut seq = self.device_seq;
        let batches = split_into_batches(changes)
            .unwrap()
            .iter()
            .map(|batch| {
                seq += 1;
                envelope::seal(batch, self.practice_id, &self.keys, seq, self.ring.current()).unwrap()
            })
            .collect();
        let res = api.push(&self.token, exclusive.then_some(self.last_seq), batches)?;
        self.device_seq = seq;
        Ok(res)
    }

    fn pull(&mut self, api: &Api) {
        let state = self.registry(api);
        loop {
            let res = api.pull(&self.token, self.last_seq, Some(2)).unwrap();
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
                assert_eq!(self.last_seq, res.head_seq);
                break;
            }
        }
    }
}

#[test]
fn create_login_pair_sync_recover_over_http() {
    let server = spawn_test_server();
    let api = Api::http(&server.url);
    assert_eq!(api.get::<HealthResponse>(paths::HEALTH, None).unwrap(), HealthResponse::ok());

    // ---- Create a practice and log in ----------------------------------------------------------
    let (create, practice) = Practice::new();
    let (practice_id, sheet) = (practice.id, practice.rk.to_text().to_string());
    api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &create).unwrap();
    let mut laptop = Device::new(practice.founder, practice_id, practice.founding.hash(practice_id), KeyRing::new(practice.pk));
    laptop.login(&api);
    let stranger = DeviceKeys::generate();
    assert_eq!(api.login(practice_id, &stranger).unwrap_err().code, ErrorCode::Unauthorized);

    // ---- First changes -------------------------------------------------------------------------
    let changes: Vec<Change> = (0..300).map(|i| laptop.change(&format!("Klientin {i}"))).collect();
    let pushed = laptop.push(&api, changes, false).unwrap();
    assert_eq!((pushed.seqs.clone(), pushed.head_seq), (vec![1, 2], 2));
    laptop.pull(&api);
    assert_eq!(laptop.applied.len(), 300);

    // ---- Pairing: laptop (admin) adds the phone --------------------------------------------------
    let secret = PairingSecret::generate();
    let code = secret.to_code().to_string(); // shown on the laptop
    let state = laptop.registry(&api);
    let open = PairingCreateRequest {
        ticket: secret.ticket(),
        offer: PairingOffer::new(&secret, practice_id, &laptop.keys.public(), state.founding_hash()),
    };
    api.post::<_, PairingCreateResponse>(paths::PAIRING, Some(&laptop.token), &open).unwrap();

    // Phone: types the code, reads the mailbox, posts its keys. It has no token.
    let phone_secret = PairingSecret::from_code(&code.to_lowercase()).unwrap();
    let ticket = phone_secret.ticket();
    let status: PairingStatusResponse = api.get(&paths::pairing_ticket(&ticket), None).unwrap();
    assert_eq!(status.state, PairingState::Open);
    status.offer.verify(&phone_secret).unwrap();
    let phone_keys = DeviceKeys::generate();
    let join = PairingJoinRequest { join: PairingJoin::new(&phone_secret, &phone_keys.public(), Some("Handy")).unwrap() };
    api.post::<_, Empty>(&paths::pairing_join(&ticket), None, &join).unwrap();
    let phone_number = pairing::check_number(&status.offer.admin, &phone_keys.public(), &phone_secret);

    // Laptop: sees the join, compares the number, signs.
    let status: PairingStatusResponse = api.get(&paths::pairing_ticket(&secret.ticket()), None).unwrap();
    assert_eq!(status.state, PairingState::Joined);
    let joined = status.join.unwrap();
    assert_eq!(joined.verify(&secret).unwrap().as_deref(), Some("Handy"));
    assert_eq!(pairing::check_number(&laptop.keys.public(), &joined.device, &secret), phone_number);
    let append = RegistryAppendRequest {
        entries: vec![Registry::add_device(&state, &laptop.keys, joined.device, Role::Admin, NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&joined.device, practice_id, laptop.ring.current(), &laptop.keys).unwrap()],
        pairing_ticket: Some(secret.ticket()),
        ..Default::default()
    };
    assert_eq!(api.append(&laptop.token, &append).unwrap().seq, 1);

    // Phone: sees "completed", pins the registry from the offer, logs in, gets its key, syncs.
    let status: PairingStatusResponse = api.get(&paths::pairing_ticket(&ticket), None).unwrap();
    assert_eq!(status.state, PairingState::Completed);
    let placeholder = KeyRing::new(PracticeKey::generate(999));
    let mut phone = Device::new(phone_keys, status.offer.practice_id, status.offer.founding_hash, placeholder);
    phone.login(&api);
    let state = phone.registry(&api);
    assert!(state.is_active(phone.keys.device_id()));
    let keys: KeysResponse = api.get(paths::KEYS, Some(&phone.token)).unwrap();
    assert_eq!(keys.wrapped_keys.len(), 1);
    let wrapped = &keys.wrapped_keys[0];
    assert_eq!(wrapped.by, status.offer.admin.device_id);
    let admin = state.device(wrapped.by).filter(|d| d.role == Role::Admin).unwrap().public;
    phone.ring = KeyRing::new(wrap::unwrap_pk_for_device(wrapped, practice_id, &phone.keys, &admin).unwrap());
    phone.pull(&api);
    assert_eq!(phone.applied, laptop.applied);

    // ---- Both edit; exclusive push ---------------------------------------------------------------
    let c = phone.change("vom Handy");
    assert!(c.hlc > laptop.applied.last().unwrap().hlc, "the phone's clock moved past what it saw");
    phone.push(&api, vec![c], false).unwrap();
    let c = laptop.change("Rechnung 2026-001");
    let conflict = laptop.push(&api, vec![c.clone()], true).unwrap_err();
    assert_eq!((conflict.code, conflict.head_seq), (ErrorCode::Conflict, Some(3)));
    laptop.pull(&api);
    laptop.push(&api, vec![c], true).unwrap();
    laptop.pull(&api);
    phone.pull(&api);
    assert_eq!(phone.applied, laptop.applied);
    assert_eq!(phone.applied.len(), 302);

    // A used device_seq with other content, or a skipped one, is refused.
    let replay = envelope::seal(
        &split_into_batches(vec![laptop.change("noch einmal")]).unwrap()[0],
        practice_id,
        &laptop.keys,
        1,
        laptop.ring.current(),
    )
    .unwrap();
    let gap = api.push(&laptop.token, None, vec![replay.clone()]).unwrap_err();
    assert_eq!((gap.code, gap.expected_device_seq), (ErrorCode::Gap, Some(4)));
    // An envelope pushed under another device's login is refused.
    assert_eq!(api.push(&phone.token, None, vec![replay]).unwrap_err().code, ErrorCode::BadRequest);
    // The exact envelope the server already has is answered with the seq it has (lost answer).
    let stored = api.pull(&laptop.token, 0, Some(1)).unwrap().batches.remove(0);
    assert_eq!(api.push(&laptop.token, None, vec![stored.envelope]).unwrap().seqs, vec![stored.seq]);

    // ---- A blob referenced from a change ----------------------------------------------------------
    let (blob_key, stored) = blob::encrypt_blob(b"%PDF-1.7 ...").unwrap();
    api.put_blob(blob_key.id, &laptop.token, stored).unwrap();
    let mut c = laptop.change("Rechnung mit PDF");
    c.fields.insert("pdf".into(), serde_json::to_value(&blob_key).unwrap());
    laptop.push(&api, vec![c], false).unwrap();
    phone.pull(&api);
    let received: blob::BlobKey = serde_json::from_value(phone.applied.last().unwrap().fields["pdf"].clone()).unwrap();
    let downloaded = api.get_blob(received.id, &phone.token).unwrap();
    assert_eq!(blob::decrypt_blob(&received, &downloaded).unwrap(), b"%PDF-1.7 ...");

    // ---- Recovery: both devices are gone, only the sheet is left -----------------------------------
    let rk = RecoveryKey::from_text(&sheet).unwrap();
    let recovery_key = recovery::recovery_auth_key(&rk);
    let ask = ChallengeRequest::Recovery { recovery_pub: recovery_key.public() };
    let challenge: ChallengeResponse = api.post(paths::AUTH_CHALLENGE, None, &ask).unwrap();
    let practice_id = challenge.practice_id; // the sheet does not carry it
    let login = RecoveryLoginRequest { practice_id, nonce: challenge.nonce, proof: recovery_key.proof(practice_id, &challenge.nonce) };
    let granted: RecoveryLoginResponse = api.post(paths::AUTH_RECOVERY, None, &login).unwrap();

    let entries = api.get::<RegistryResponse>(paths::REGISTRY, Some(&granted.token)).unwrap().entries;
    let state = Registry::verify(&entries, practice_id, &FoundingPin::Recovery(recovery_key.public()), None).unwrap();
    let pk = recovery::unwrap_rk(&rk, practice_id, &granted.wrap_rk).unwrap();
    assert_eq!(pk.epoch(), FIRST_EPOCH);
    let tablet_keys = DeviceKeys::generate();
    let append = RegistryAppendRequest {
        entries: vec![Registry::add_recovered_device(&state, &recovery_key, tablet_keys.public(), NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&tablet_keys.public(), practice_id, &pk, &tablet_keys).unwrap()],
        ..Default::default()
    };
    api.append(&granted.token, &append).unwrap();
    assert_eq!(api.get::<RegistryResponse>(paths::REGISTRY, Some(&granted.token)).unwrap_err().code, ErrorCode::Unauthorized);
    let mut tablet = Device::new(tablet_keys, practice_id, state.founding_hash(), KeyRing::new(pk));
    tablet.head = Some(state.head());
    tablet.login(&api);
    tablet.pull(&api);
    assert_eq!(tablet.applied, phone.applied);

    // The recovered device is admin: it revokes the lost laptop, which can then neither push nor
    // log in, and the phone learns it from the chain.
    let state = tablet.registry(&api);
    let revoke = Registry::revoke_device(&state, &tablet.keys, laptop.keys.device_id(), NOW).unwrap();
    api.append(&tablet.token, &RegistryAppendRequest { entries: vec![revoke], ..Default::default() }).unwrap();
    let c = laptop.change("nach dem Widerruf");
    assert_eq!(laptop.push(&api, vec![c], false).unwrap_err().code, ErrorCode::Unauthorized);
    assert_eq!(api.login(practice_id, &laptop.keys).unwrap_err().code, ErrorCode::Forbidden);
    let state = phone.registry(&api);
    assert!(!state.is_active(laptop.keys.device_id()) && state.is_admin(tablet.keys.device_id()));
    // Its old changes stay readable.
    phone.pull(&api);
    assert_eq!(phone.applied.len(), 303);

    // A server that hid the revocation would be caught by the stored head.
    let entries = api.get::<RegistryResponse>(paths::REGISTRY, Some(&phone.token)).unwrap().entries;
    let shortened = &entries[..entries.len() - 1];
    assert!(Registry::verify(shortened, practice_id, &FoundingPin::Hash(phone.pin), phone.head.as_ref()).is_err());

    // A revoked device cannot append to the registry.
    assert_eq!(api.append(&laptop.token, &RegistryAppendRequest::default()).unwrap_err().code, ErrorCode::Unauthorized);
    // Nothing the server holds opens without a key.
    let outsider = KeyRing::new(PracticeKey::generate(FIRST_EPOCH));
    let first = api.pull(&phone.token, 0, Some(1)).unwrap().batches.remove(0).envelope;
    let sender = state.device(first.device_id()).unwrap().public;
    assert_eq!(envelope::open(&first, practice_id, &sender, &outsider).unwrap_err(), Error::Decrypt);
}

#[test]
fn racing_exclusive_pushes_over_http_have_one_winner() {
    let server = spawn_test_server();
    let api = Api::http(&server.url);
    let p = api.practice();
    let devices: Vec<(DeviceKeys, String)> = (0..6).map(|_| api.add_device(&p, Role::Admin)).collect();

    for round in 0..5u64 {
        let head = api.pull(&p.token, 0, Some(1)).unwrap().head_seq;
        assert_eq!(head, round);
        let barrier = std::sync::Barrier::new(devices.len());
        let outcomes: Vec<Result<PushResponse, ErrorBody>> = std::thread::scope(|scope| {
            let handles: Vec<_> = devices
                .iter()
                .enumerate()
                .map(|(i, (keys, token))| {
                    let (barrier, p, url) = (&barrier, &p, server.url.as_str());
                    scope.spawn(move || {
                        // Each device has pushed as many envelopes as it has won rounds.
                        let api = Api::http(url);
                        let own = api.pull(token, 0, None).unwrap();
                        let won = own.batches.iter().filter(|b| b.envelope.device_id() == keys.device_id()).count() as u64;
                        let envelope = seal(p.id, &p.pk, keys, won + 1, &format!("Rechnung {round} von {i}"));
                        barrier.wait();
                        api.push(token, Some(head), vec![envelope])
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let winners: Vec<_> = outcomes.iter().filter_map(|o| o.as_ref().ok()).collect();
        assert_eq!(winners.len(), 1, "exactly one exclusive push wins round {round}");
        assert_eq!((winners[0].seqs.clone(), winners[0].head_seq), (vec![head + 1], head + 1));
        for lost in outcomes.iter().filter_map(|o| o.as_ref().err()) {
            assert_eq!((lost.code, lost.head_seq), (ErrorCode::Conflict, Some(head + 1)));
        }
    }
    assert_eq!(api.pull(&p.token, 0, None).unwrap().head_seq, 5);
}

#[test]
fn test_servers_are_independent_and_stop_on_drop() {
    let (first, second) = (spawn_test_server(), spawn_test_server());
    assert_ne!(first.addr, second.addr);
    let p = Api::http(&first.url).practice();
    // The other server does not know the practice.
    assert_eq!(Api::http(&second.url).challenge(p.id, &p.founder).unwrap_err().code, ErrorCode::NotFound);
    // The state handle reaches the running server: an expired token is refused.
    first.state.advance_clock(std::time::Duration::from_secs(TOKEN_TTL_SECS + 1));
    assert_eq!(Api::http(&first.url).pull(&p.token, 0, None).unwrap_err().code, ErrorCode::Unauthorized);

    let addr = first.addr;
    drop(first);
    assert!(std::net::TcpStream::connect(addr).is_err(), "the port is closed after drop");
}

#[test]
fn an_older_app_is_refused_once_a_newer_one_was_there() {
    let server = spawn_test_server();
    let api = Api::http(&server.url);
    let practice = api.practice();
    let token = api.login(practice.id, &practice.founder).unwrap();
    let pull = |schema: Option<u32>| {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let mut request = agent.get(format!("{}{}?after=0", server.url, paths::CHANGES)).header("authorization", format!("Bearer {token}"));
        if let Some(schema) = schema {
            request = request.header(SCHEMA_HEADER, schema.to_string());
        }
        let mut response = request.call().unwrap();
        (response.status().as_u16(), response.body_mut().read_to_string().unwrap())
    };
    assert_eq!(pull(None).0, 200, "only old apps so far");
    assert_eq!(pull(Some(3)).0, 200);
    let (status, body) = pull(None);
    assert_eq!((status, serde_json::from_str::<ErrorBody>(&body).unwrap().message.as_str()), (400, UPDATE_NEEDED));
    assert_eq!(pull(Some(2)).0, 400);
    assert_eq!(pull(Some(3)).0, 200);
    // another practice is not affected
    let other = api.practice();
    let token = api.login(other.id, &other.founder).unwrap();
    assert!(api.pull(&token, 0, None).is_ok());
}

#[test]
fn meet_key_put_get_and_rotation_hashes() {
    let server = spawn_test_server();
    let api = Api::http(&server.url);
    let p = api.practice();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();

    // No meet key yet → 404.
    let res = agent.get(format!("{}{}", server.url, paths::meet_key(p.id))).call().unwrap();
    assert_eq!(res.status().as_u16(), 404);

    // PUT meet key with admin token → 200, then GET returns the same key.
    let key = MeetKey { public_key: [42u8; 32] };
    let res = agent
        .put(format!("{}{}", server.url, paths::MEET_KEY))
        .header("authorization", format!("Bearer {}", p.token))
        .send_json(&key)
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let got: MeetKey = api.get(&paths::meet_key(p.id), None).unwrap();
    assert_eq!(got, key);

    // GET /keys also returns wrap_rk.
    let keys: KeysResponse = api.get(paths::KEYS, Some(&p.token)).unwrap();
    assert!(keys.wrap_rk.is_some());

    // Rotation entry with committed hashes: mismatched wrap_rk is rejected, matching succeeds.
    let pk2 = PracticeKey::generate(2);
    let mut ring = KeyRing::new(p.pk.clone());
    ring.insert(pk2.clone());
    let wrap_rk = recovery::wrap_rk(&p.rk, p.id, &pk2);
    let key_ring = ring.seal(p.id);
    let sha = |b: &[u8]| -> [u8; 32] {
        use sha2::{Digest, Sha256};
        Sha256::digest(b).into()
    };
    let entries = api.get::<RegistryResponse>(paths::REGISTRY, Some(&p.token)).unwrap().entries;
    let state = Registry::verify(&entries, p.id, &FoundingPin::Unpinned, None).unwrap();
    let rotate = Registry::rotate_key(&state, &p.founder, 2, sha(&wrap_rk), sha(&key_ring), NOW + 1).unwrap();
    let wrapped = wrap::wrap_pk_for_device(&p.founder.public(), p.id, &pk2, &p.founder).unwrap();

    // Bad hash rejected
    let bad = api.post::<_, RegistryAppendResponse>(
        paths::REGISTRY,
        Some(&p.token),
        &RegistryAppendRequest {
            entries: vec![rotate.clone()],
            wrapped_keys: vec![wrapped.clone()],
            wrap_rk: Some(recovery::wrap_rk(&p.rk, p.id, &PracticeKey::generate(2))),
            key_ring: Some(key_ring.clone()),
            pairing_ticket: None,
        },
    );
    assert_eq!(bad.unwrap_err().code, ErrorCode::BadRequest);

    // Matching hashes accepted
    let ok = api.post::<_, RegistryAppendResponse>(
        paths::REGISTRY,
        Some(&p.token),
        &RegistryAppendRequest {
            entries: vec![rotate],
            wrapped_keys: vec![wrapped],
            wrap_rk: Some(wrap_rk.clone()),
            key_ring: Some(key_ring.clone()),
            pairing_ticket: None,
        },
    );
    assert!(ok.is_ok());
    let keys: KeysResponse = api.get(paths::KEYS, Some(&p.token)).unwrap();
    assert_eq!(keys.wrap_rk.as_deref(), Some(wrap_rk.as_slice()));
    assert_eq!(keys.key_ring.as_deref(), Some(key_ring.as_slice()));
}

#[test]
fn revoke_race_conflicts_when_target_pushed_newer_seq() {
    let server = spawn_test_server();
    let api = Api::http(&server.url);
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Member);

    // Target pushes seq 1 and seq 2.
    api.push(&phone_token, None, vec![p.envelope(&phone, 1), p.envelope(&phone, 2)]).unwrap();

    let pk2 = PracticeKey::generate(2);
    let mut ring = KeyRing::new(p.pk.clone());
    ring.insert(pk2.clone());
    let wrap_rk = recovery::wrap_rk(&p.rk, p.id, &pk2);
    let key_ring = ring.seal(p.id);
    let sha = |b: &[u8]| -> [u8; 32] {
        use sha2::{Digest, Sha256};
        Sha256::digest(b).into()
    };
    let state = api.registry(&p, &p.token);
    let wrapped = wrap::wrap_pk_for_device(&p.founder.public(), p.id, &pk2, &p.founder).unwrap();

    // Admin signs a revoke claiming revoked_last_seq = 1, but phone already pushed 2 -> Conflict.
    let stale_revoke = Registry::revoke_and_rotate(
        &state,
        &p.founder,
        phone.device_id(),
        1,
        2,
        sha(&wrap_rk),
        sha(&key_ring),
        NOW + 1,
    )
    .unwrap();
    let err = api
        .append(
            &p.token,
            &RegistryAppendRequest {
                entries: vec![stale_revoke],
                wrapped_keys: vec![wrapped.clone()],
                wrap_rk: Some(wrap_rk.clone()),
                key_ring: Some(key_ring.clone()),
                pairing_ticket: None,
            },
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    // Phone is still active because the revoke did not commit.
    assert!(api.registry(&p, &p.token).is_active(phone.device_id()));

    // Retrying with the true max device_seq (2) succeeds.
    let exact_revoke = Registry::revoke_and_rotate(
        &state,
        &p.founder,
        phone.device_id(),
        2,
        2,
        sha(&wrap_rk),
        sha(&key_ring),
        NOW + 2,
    )
    .unwrap();
    api.append(
        &p.token,
        &RegistryAppendRequest {
            entries: vec![exact_revoke],
            wrapped_keys: vec![wrapped],
            wrap_rk: Some(wrap_rk),
            key_ring: Some(key_ring),
            pairing_ticket: None,
        },
    )
    .unwrap();
    assert!(!api.registry(&p, &p.token).is_active(phone.device_id()));
}

#[test]
fn rotation_requires_wrap_rk_and_key_ring_and_added_device_uses_current_epoch() {
    let server = spawn_test_server();
    let api = Api::http(&server.url);
    let p = api.practice();
    let (phone, _) = api.add_device(&p, Role::Member);

    let pk2 = PracticeKey::generate(2);
    let mut ring = KeyRing::new(p.pk.clone());
    ring.insert(pk2.clone());
    let wrap_rk = recovery::wrap_rk(&p.rk, p.id, &pk2);
    let key_ring = ring.seal(p.id);
    let sha = |b: &[u8]| -> [u8; 32] {
        use sha2::{Digest, Sha256};
        Sha256::digest(b).into()
    };
    let state = api.registry(&p, &p.token);
    let wrapped_founder = wrap::wrap_pk_for_device(&p.founder.public(), p.id, &pk2, &p.founder).unwrap();
    let wrapped_phone = wrap::wrap_pk_for_device(&phone.public(), p.id, &pk2, &p.founder).unwrap();

    // Rotate without wrap_rk or without key_ring -> BadRequest.
    let rotate = Registry::rotate_key(&state, &p.founder, 2, sha(&wrap_rk), sha(&key_ring), NOW + 1).unwrap();
    let no_wrap = api.append(
        &p.token,
        &RegistryAppendRequest {
            entries: vec![rotate.clone()],
            wrapped_keys: vec![wrapped_founder.clone(), wrapped_phone.clone()],
            wrap_rk: None,
            key_ring: Some(key_ring.clone()),
            pairing_ticket: None,
        },
    );
    assert_eq!(no_wrap.unwrap_err().code, ErrorCode::BadRequest);

    let no_ring = api.append(
        &p.token,
        &RegistryAppendRequest {
            entries: vec![rotate.clone()],
            wrapped_keys: vec![wrapped_founder.clone(), wrapped_phone.clone()],
            wrap_rk: Some(wrap_rk.clone()),
            key_ring: None,
            pairing_ticket: None,
        },
    );
    assert_eq!(no_ring.unwrap_err().code, ErrorCode::BadRequest);

    // Revoke+rotate without wrap_rk or key_ring -> BadRequest.
    let revoke_rot = Registry::revoke_and_rotate(
        &state,
        &p.founder,
        phone.device_id(),
        0,
        2,
        sha(&wrap_rk),
        sha(&key_ring),
        NOW + 1,
    )
    .unwrap();
    assert_eq!(
        api.append(
            &p.token,
            &RegistryAppendRequest {
                entries: vec![revoke_rot.clone()],
                wrapped_keys: vec![wrapped_founder.clone()],
                wrap_rk: None,
                key_ring: Some(key_ring.clone()),
                pairing_ticket: None,
            },
        )
        .unwrap_err()
        .code,
        ErrorCode::BadRequest
    );
    assert_eq!(
        api.append(
            &p.token,
            &RegistryAppendRequest {
                entries: vec![revoke_rot],
                wrapped_keys: vec![wrapped_founder.clone()],
                wrap_rk: Some(wrap_rk.clone()),
                key_ring: None,
                pairing_ticket: None,
            },
        )
        .unwrap_err()
        .code,
        ErrorCode::BadRequest
    );

    // Valid rotation commits epoch 2.
    api.append(
        &p.token,
        &RegistryAppendRequest {
            entries: vec![rotate],
            wrapped_keys: vec![wrapped_founder, wrapped_phone],
            wrap_rk: Some(wrap_rk),
            key_ring: Some(key_ring),
            pairing_ticket: None,
        },
    )
    .unwrap();

    // Adding a device at epoch 2 with an epoch-1 wrapped key -> BadRequest; epoch 2 succeeds.
    let state = api.registry(&p, &p.token);
    let tablet = DeviceKeys::generate();
    let add = Registry::add_device(&state, &p.founder, tablet.public(), Role::Member, NOW + 2).unwrap();
    let stale_key = wrap::wrap_pk_for_device(&tablet.public(), p.id, &p.pk, &p.founder).unwrap();
    assert_eq!(
        api.append(
            &p.token,
            &RegistryAppendRequest {
                entries: vec![add.clone()],
                wrapped_keys: vec![stale_key],
                ..Default::default()
            },
        )
        .unwrap_err()
        .code,
        ErrorCode::BadRequest
    );
    let fresh_key = wrap::wrap_pk_for_device(&tablet.public(), p.id, &pk2, &p.founder).unwrap();
    api.append(
        &p.token,
        &RegistryAppendRequest { entries: vec![add], wrapped_keys: vec![fresh_key], ..Default::default() },
    )
    .unwrap();
}

#[test]
fn unauthenticated_json_bodies_capped_at_64_kib() {
    use std::io::{Read, Write};

    let server = spawn_test_server();
    let (direct, _) = Api::direct();
    let huge = vec![b' '; 64 * 1024 + 1];
    let ticket = PairingSecret::generate().ticket();
    for path in [
        paths::PRACTICES.to_string(),
        paths::AUTH_CHALLENGE.to_string(),
        paths::AUTH_LOGIN.to_string(),
        paths::AUTH_RECOVERY.to_string(),
        paths::pairing_join(&ticket),
    ] {
        // Direct router (no Content-Length header): exercises streaming body-byte cap.
        let (status, bytes) = direct.raw("POST", &path, None, Some(huge.clone()));
        let err: ErrorBody = serde_json::from_slice(&bytes).unwrap_or_else(|_| panic!("POST {path}: status {status}"));
        assert_eq!((status, err.code), (413, ErrorCode::TooLarge), "direct POST {path}");

        // Real HTTP with declared Content-Length > 64 KiB: rejected immediately with 413.
        let mut stream = std::net::TcpStream::connect(server.addr).unwrap();
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            huge.len()
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        let (head, body) = resp.split_once("\r\n\r\n").unwrap_or_else(|| panic!("bad HTTP response for {path}: {resp}"));
        assert!(head.starts_with("HTTP/1.1 413 "), "http POST {path}: {head}");
        let err: ErrorBody = serde_json::from_str(body).unwrap_or_else(|_| panic!("POST {path}: bad JSON {body}"));
        assert_eq!(err.code, ErrorCode::TooLarge, "http POST {path}");
    }
}

#[test]
fn meet_key_get_exempts_loopback_without_x_real_ip() {
    let mut cfg = easyprax_sync::Config::in_memory();
    cfg.trust_proxy = true;
    cfg.limits.ip_rate = easyprax_sync::RateLimit::new(1, 0.0);
    let server = easyprax_sync::spawn_test_server_with(cfg);
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let url = format!("{}{}", server.url, paths::meet_key(PracticeId::new()));

    // Direct loopback calls without X-Real-IP are never rate-limited (404, not 429).
    for _ in 0..5 {
        let res = agent.get(&url).call().unwrap();
        assert_eq!(res.status().as_u16(), 404);
    }

    // Calls carrying X-Real-IP are rate-limited after burst (1).
    let res1 = agent.get(&url).header("x-real-ip", "198.51.100.1").call().unwrap();
    assert_eq!(res1.status().as_u16(), 404);
    let res2 = agent.get(&url).header("x-real-ip", "198.51.100.1").call().unwrap();
    assert_eq!(res2.status().as_u16(), 429);
}

#[test]
fn suspend_blocks_writes_allows_reads_and_resume_restores_writes() {
    let server = spawn_test_server();
    let api = Api::http(&server.url);
    let p = api.practice();

    // Seed an envelope, a blob, and an open pairing mailbox.
    api.push(&p.token, None, vec![p.envelope(&p.founder, 1)]).unwrap();
    let (blob_key, blob_bytes) = easyprax_proto::blob::encrypt_blob(b"client data").unwrap();
    api.put_blob(blob_key.id, &p.token, blob_bytes.clone()).unwrap();
    let secret = PairingSecret::generate();
    let offer = PairingOffer::new(&secret, p.id, &p.founder.public(), p.founding.hash(p.id));
    api.post::<_, PairingCreateResponse>(
        paths::PAIRING,
        Some(&p.token),
        &PairingCreateRequest { ticket: secret.ticket(), offer: offer.clone() },
    )
    .unwrap();

    // Active in list_practices.
    let list = server.state.list_practices().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].practice_id, p.id);
    assert_eq!(list[0].devices, 1);
    assert_eq!(list[0].head_seq, 1);
    assert_eq!(list[0].suspended_at, None);

    // Suspend the practice.
    server.state.suspend_practice(p.id).unwrap();
    let list = server.state.list_practices().unwrap();
    assert!(list[0].suspended_at.is_some());

    // Open pairing tickets were cleared on suspend.
    assert_eq!(
        api.get::<PairingStatusResponse>(&paths::pairing_ticket(&secret.ticket()), None).unwrap_err().code,
        ErrorCode::NotFound
    );

    // Writes are refused with Forbidden("practice suspended").
    let err = api.push(&p.token, None, vec![p.envelope(&p.founder, 2)]).unwrap_err();
    assert_eq!((err.code, err.message.as_str()), (ErrorCode::Forbidden, "practice suspended"));

    let (blob2, blob2_bytes) = easyprax_proto::blob::encrypt_blob(b"more data").unwrap();
    let err = api.put_blob(blob2.id, &p.token, blob2_bytes.clone()).unwrap_err();
    assert_eq!((err.code, err.message.as_str()), (ErrorCode::Forbidden, "practice suspended"));

    let secret2 = PairingSecret::generate();
    let offer2 = PairingOffer::new(&secret2, p.id, &p.founder.public(), p.founding.hash(p.id));
    let err = api
        .post::<_, PairingCreateResponse>(
            paths::PAIRING,
            Some(&p.token),
            &PairingCreateRequest { ticket: secret2.ticket(), offer: offer2 },
        )
        .unwrap_err();
    assert_eq!((err.code, err.message.as_str()), (ErrorCode::Forbidden, "practice suspended"));

    let state = api.registry(&p, &p.token);
    let extra = DeviceKeys::generate();
    let add = Registry::add_device(&state, &p.founder, extra.public(), Role::Member, NOW + 1).unwrap();
    let err = api
        .append(
            &p.token,
            &RegistryAppendRequest {
                entries: vec![add],
                wrapped_keys: vec![wrap::wrap_pk_for_device(&extra.public(), p.id, &p.pk, &p.founder).unwrap()],
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!((err.code, err.message.as_str()), (ErrorCode::Forbidden, "practice suspended"));

    let (status, body) = api.raw(
        "PUT",
        paths::MEET_KEY,
        Some(&p.token),
        Some(serde_json::to_vec(&MeetKey { public_key: [7u8; 32] }).unwrap()),
    );
    assert_eq!(status, 403);
    let err: ErrorBody = serde_json::from_slice(&body).unwrap();
    assert_eq!((err.code, err.message.as_str()), (ErrorCode::Forbidden, "practice suspended"));

    // Read & export endpoints + fresh login STILL work while suspended.
    let fresh_token = api.login(p.id, &p.founder).unwrap();
    assert_eq!(api.pull(&fresh_token, 0, None).unwrap().batches.len(), 1);
    assert_eq!(api.get_blob(blob_key.id, &fresh_token).unwrap(), blob_bytes);
    let keys: KeysResponse = api.get(paths::KEYS, Some(&fresh_token)).unwrap();
    assert_eq!(keys.wrapped_keys.len(), 1);

    // Resume restores writes.
    server.state.resume_practice(p.id).unwrap();
    assert_eq!(server.state.list_practices().unwrap()[0].suspended_at, None);
    api.push(&fresh_token, None, vec![p.envelope(&p.founder, 2)]).unwrap();
    api.put_blob(blob2.id, &fresh_token, blob2_bytes).unwrap();
}

#[test]
fn global_max_total_bytes_cap_returns_507_quota() {
    let mut cfg = easyprax_sync::Config::in_memory();
    // Allow ~10 KiB total across all practices (enough for founding metadata + one 4 KiB envelope, not two more).
    cfg.limits.max_total_bytes = 10 * 1024;
    let server = easyprax_sync::spawn_test_server_with(cfg);
    let api = Api::http(&server.url);
    let p1 = api.practice();
    let p2 = api.practice();

    api.push(&p1.token, None, vec![p1.envelope(&p1.founder, 1)]).unwrap();
    // Next 4 KiB envelope + 4 KiB blob push total over 10 KiB -> 507 Quota.
    let (blob_key, blob_bytes) = easyprax_proto::blob::encrypt_blob(&vec![42u8; 6000]).unwrap();
    assert!(blob_bytes.len() >= 8192);
    let err = api.put_blob(blob_key.id, &p2.token, blob_bytes).unwrap_err();
    assert_eq!(err.code, ErrorCode::Quota);
    assert_eq!(err.message, "server storage full");

    // Push also enforces max_total_bytes.
    api.push(&p2.token, None, vec![p2.envelope(&p2.founder, 1)]).unwrap();
    let err = api.push(&p2.token, None, vec![p2.envelope(&p2.founder, 2)]).unwrap_err();
    assert_eq!(err.code, ErrorCode::Quota);
    assert_eq!(err.message, "server storage full");
}

#[test]
fn compact_drops_old_envelopes_and_blobs_rejects_stale_and_non_admin() {
    let server = spawn_test_server();
    let api = Api::http(&server.url);
    let p = api.practice();
    let (member, member_token) = api.add_device(&p, Role::Member);

    // Push envelopes from founder (1, 2) and member (1) -> head_seq = 3.
    api.push(&p.token, None, vec![p.envelope(&p.founder, 1), p.envelope(&p.founder, 2)]).unwrap();
    api.push(&member_token, None, vec![p.envelope(&member, 1)]).unwrap();

    // Upload two blobs: one to keep, one to drop.
    let (keep_key, keep_bytes) = easyprax_proto::blob::encrypt_blob(b"keep me").unwrap();
    let (drop_key, drop_bytes) = easyprax_proto::blob::encrypt_blob(b"drop me").unwrap();
    api.put_blob(keep_key.id, &p.token, keep_bytes.clone()).unwrap();
    api.put_blob(drop_key.id, &p.token, drop_bytes).unwrap();

    // Member device cannot compact -> Forbidden.
    let member_snap = p.envelope(&member, 2);
    let err = api
        .post::<_, CompactResponse>(
            paths::COMPACT,
            Some(&member_token),
            &CompactRequest { up_to_seq: 3, snapshots: vec![member_snap], keep_blobs: vec![keep_key.id] },
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Forbidden);

    // Admin with stale up_to_seq -> Conflict with head_seq = 3.
    let mut snap_batch = easyprax_proto::ChangeBatch {
        changes: vec![common::change(&p.founder, "live")],
        seen: std::collections::BTreeMap::from([(p.founder.device_id(), 2), (member.device_id(), 1)]),
        snapshot: true,
    };
    snap_batch.snapshot = true;
    let snap_env = easyprax_proto::envelope::seal(&snap_batch, p.id, &p.founder, 3, &p.pk).unwrap();
    let err = api
        .post::<_, CompactResponse>(
            paths::COMPACT,
            Some(&p.token),
            &CompactRequest { up_to_seq: 2, snapshots: vec![snap_env.clone()], keep_blobs: vec![keep_key.id] },
        )
        .unwrap_err();
    assert_eq!((err.code, err.head_seq), (ErrorCode::Conflict, Some(3)));

    // Admin compacts cleanly up to head_seq = 3.
    let res: CompactResponse = api
        .post(
            paths::COMPACT,
            Some(&p.token),
            &CompactRequest { up_to_seq: 3, snapshots: vec![snap_env], keep_blobs: vec![keep_key.id] },
        )
        .unwrap();
    assert_eq!(res, CompactResponse { seq: 4, dropped_envelopes: 3, dropped_blobs: 1 });

    // Kept blob survives, unreferenced blob is gone.
    assert_eq!(api.get_blob(keep_key.id, &p.token).unwrap(), keep_bytes);
    assert_eq!(api.get_blob(drop_key.id, &p.token).unwrap_err().code, ErrorCode::NotFound);

    // Pull from after=0 returns compacted_before=Some(4) and starts at seq 4.
    let lagging = api.pull(&p.token, 0, None).unwrap();
    assert_eq!(lagging.compacted_before, Some(4));
    assert_eq!(lagging.head_seq, 4);
    assert!(!lagging.has_more);
    assert_eq!(lagging.batches.len(), 1);
    assert_eq!(lagging.batches[0].seq, 4);

    // Pull from after=3 (caught up) returns compacted_before=None and seq 4.
    let caught_up = api.pull(&p.token, 3, None).unwrap();
    assert_eq!(caught_up.compacted_before, None);
    assert_eq!(caught_up.batches.len(), 1);
    assert_eq!(caught_up.batches[0].seq, 4);

    // Member device can continue pushing from device_seq=2 (its pre-compaction last_seq=1 was preserved!).
    let pushed = api.push(&member_token, None, vec![p.envelope(&member, 2)]).unwrap();
    assert_eq!(pushed, PushResponse { seqs: vec![5], head_seq: 5 });
}

#[test]
fn video_flag_gates_meet_key_put_without_invalidating_existing_links() {
    let config = Config { access_codes: true, ..Config::in_memory() };
    let server = spawn_test_server_with(config);
    let api = Api::http(&server.url);
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();

    // Default code creates a sync-only practice (video_enabled = false).
    let sync_code = server.state.new_access_codes(1).unwrap().remove(0);
    let video_code = server.state.new_access_codes_with_video(1, true).unwrap().remove(0);
    let codes = server.state.access_codes().unwrap();
    assert_eq!(codes.iter().filter(|c| !c.video_enabled).count(), 1);
    assert_eq!(codes.iter().filter(|c| c.video_enabled).count(), 1);

    let (body1, p1) = Practice::new();
    api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &CreatePracticeRequest { access_code: Some(sync_code), ..body1 }).unwrap();
    let tok1 = api.login(p1.id, &p1.founder).unwrap();

    // PUT /v1/meet-key refused when video_enabled = false.
    let key1 = MeetKey { public_key: [11u8; 32] };
    let res = agent
        .put(format!("{}{}", server.url, paths::MEET_KEY))
        .header("authorization", format!("Bearer {tok1}"))
        .send_json(&key1)
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);
    assert_eq!(agent.get(format!("{}{}", server.url, paths::meet_key(p1.id))).call().unwrap().status().as_u16(), 404);

    // Enable video + label -> PUT succeeds and GET returns key1.
    server.state.set_video_enabled(p1.id, true).unwrap();
    server.state.set_practice_label(p1.id, "Praxis\tAlpha\n").unwrap();
    let res = agent
        .put(format!("{}{}", server.url, paths::MEET_KEY))
        .header("authorization", format!("Bearer {tok1}"))
        .send_json(&key1)
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(api.get::<MeetKey>(&paths::meet_key(p1.id), None).unwrap(), key1);

    let info = server.state.list_practices().unwrap().into_iter().find(|x| x.practice_id == p1.id).unwrap();
    assert!(info.video_enabled);
    assert!(info.has_meet_key);
    assert_eq!(info.label, "Praxis Alpha");

    // Disable video afterwards -> new PUT is refused, BUT existing GET /v1/meet-key/<id> STILL serves key1!
    server.state.set_video_enabled(p1.id, false).unwrap();
    let key2 = MeetKey { public_key: [22u8; 32] };
    let res = agent
        .put(format!("{}{}", server.url, paths::MEET_KEY))
        .header("authorization", format!("Bearer {tok1}"))
        .send_json(&key2)
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);
    assert_eq!(api.get::<MeetKey>(&paths::meet_key(p1.id), None).unwrap(), key1);

    // Practice created with a --video code starts with video_enabled = true immediately.
    let (body2, p2) = Practice::new();
    api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &CreatePracticeRequest { access_code: Some(video_code), ..body2 }).unwrap();
    let tok2 = api.login(p2.id, &p2.founder).unwrap();
    let res = agent
        .put(format!("{}{}", server.url, paths::MEET_KEY))
        .header("authorization", format!("Bearer {tok2}"))
        .send_json(&key2)
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(api.get::<MeetKey>(&paths::meet_key(p2.id), None).unwrap(), key2);
}
