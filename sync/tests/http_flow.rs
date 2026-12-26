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
use easyprax_sync::spawn_test_server;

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
