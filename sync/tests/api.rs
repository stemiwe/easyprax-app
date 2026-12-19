//! API tests against an in-memory server, called straight through the router.

mod common;

use std::time::Duration;

use common::*;
use easyprax_proto::{
    api::*,
    auth, blob,
    pairing::{self, PairingJoin, PairingOffer, PairingSecret},
    recovery::{self, RecoveryAuthKey},
    registry::FoundingPin,
    wrap, BlobId, DeviceId, DeviceKeys, PracticeId, PracticeKey, RecoveryKey, Registry, Role, FIRST_EPOCH,
};
use easyprax_sync::{Config, Limits, RateLimit, State};

fn code<T: std::fmt::Debug>(result: Result<T, ErrorBody>) -> ErrorCode {
    result.expect_err("the request must be refused").code
}

// ---- practices ---------------------------------------------------------------------------------

#[test]
fn health_needs_nothing() {
    let (api, _) = Api::direct();
    let health: HealthResponse = api.get(paths::HEALTH, None).unwrap();
    assert_eq!(health, HealthResponse::ok());
}

#[test]
fn create_practice_and_refuse_duplicates_and_invalid_ones() {
    let (api, _) = Api::direct();
    let (create, practice) = Practice::new();
    let created: CreatePracticeResponse = api.post(paths::PRACTICES, None, &create).unwrap();
    assert_eq!(created.practice_id, practice.id);
    // The same id again.
    assert_eq!(code(api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &create)), ErrorCode::Conflict);

    // A founding entry made for another practice id.
    let (mut other, _) = Practice::new();
    other.practice_id = PracticeId::new();
    assert_eq!(code(api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &other)), ErrorCode::BadRequest);

    // A wrapped key that is not by and for the founding device.
    let (mut other, p) = Practice::new();
    let stranger = DeviceKeys::generate();
    other.wrapped_key = wrap::wrap_pk_for_device(&p.founder.public(), p.id, &p.pk, &stranger).unwrap();
    assert_eq!(code(api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &other)), ErrorCode::BadRequest);

    // A wrap_rk of the wrong length.
    let (mut other, _) = Practice::new();
    other.wrap_rk.pop();
    assert_eq!(code(api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &other)), ErrorCode::BadRequest);

    // A tampered founding signature.
    let (mut other, _) = Practice::new();
    other.founding.signature[0] ^= 1;
    assert_eq!(code(api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &other)), ErrorCode::BadRequest);
}

// ---- login -------------------------------------------------------------------------------------

#[test]
fn login_challenge_response() {
    let (api, state) = Api::direct();
    let p = api.practice();
    let login = |device: &DeviceKeys, signer: &DeviceKeys, nonce: [u8; 32]| LoginRequest {
        practice_id: p.id,
        device_id: device.device_id(),
        nonce,
        signature: auth::sign_login(signer, p.id, &nonce),
    };

    // The token works.
    let registry: RegistryResponse = api.get(paths::REGISTRY, Some(&p.token)).unwrap();
    assert_eq!(registry.entries, vec![p.founding.clone()]);

    // Wrong signature (signed by another key); the nonce is used up by the attempt.
    let stranger = DeviceKeys::generate();
    let challenge = api.challenge(p.id, &p.founder).unwrap();
    assert_eq!(challenge.expires_in_secs, CHALLENGE_TTL_SECS);
    let forged = LoginRequest { device_id: p.founder.device_id(), ..login(&stranger, &stranger, challenge.nonce) };
    assert_eq!(code(api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &forged)), ErrorCode::Unauthorized);
    let honest = login(&p.founder, &p.founder, challenge.nonce);
    assert_eq!(code(api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &honest)), ErrorCode::Expired);

    // A nonce works once.
    let challenge = api.challenge(p.id, &p.founder).unwrap();
    let request = login(&p.founder, &p.founder, challenge.nonce);
    api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &request).unwrap();
    assert_eq!(code(api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &request)), ErrorCode::Expired);

    // A nonce the server never issued.
    let request = login(&p.founder, &p.founder, auth::new_nonce());
    assert_eq!(code(api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &request)), ErrorCode::Expired);

    // An expired nonce.
    let challenge = api.challenge(p.id, &p.founder).unwrap();
    state.advance_clock(Duration::from_secs(CHALLENGE_TTL_SECS + 1));
    let request = login(&p.founder, &p.founder, challenge.nonce);
    assert_eq!(code(api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &request)), ErrorCode::Expired);

    // A device that is not in the registry gets a nonce but no token.
    let challenge = api.challenge(p.id, &stranger).unwrap();
    let request = login(&stranger, &stranger, challenge.nonce);
    assert_eq!(code(api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &request)), ErrorCode::Unauthorized);

    // A nonce issued for one device does not log another one in (and stays usable for its own).
    let (second, _) = api.add_device(&p, Role::Admin);
    let challenge = api.challenge(p.id, &p.founder).unwrap();
    let request = login(&second, &second, challenge.nonce);
    assert_eq!(code(api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &request)), ErrorCode::Expired);
    api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &login(&p.founder, &p.founder, challenge.nonce)).unwrap();

    // A nonce of one practice is no use in another.
    let other = api.practice();
    let challenge = api.challenge(other.id, &p.founder).unwrap();
    let request = login(&p.founder, &p.founder, challenge.nonce);
    assert_eq!(code(api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &request)), ErrorCode::Expired);

    // An unknown practice.
    assert_eq!(code(api.challenge(PracticeId::new(), &p.founder)), ErrorCode::NotFound);
}

#[test]
fn tokens_expire_and_bad_tokens_are_refused() {
    let (api, state) = Api::direct();
    let p = api.practice();
    api.pull(&p.token, 0, None).unwrap();
    assert_eq!(code(api.get::<RegistryResponse>(paths::REGISTRY, None)), ErrorCode::Unauthorized);
    assert_eq!(code(api.pull("not-a-token", 0, None)), ErrorCode::Unauthorized);
    assert_eq!(code(api.pull(&p.token.to_uppercase(), 0, None)), ErrorCode::Unauthorized);

    state.advance_clock(Duration::from_secs(TOKEN_TTL_SECS - 5));
    api.pull(&p.token, 0, None).unwrap();
    state.advance_clock(Duration::from_secs(5));
    assert_eq!(code(api.pull(&p.token, 0, None)), ErrorCode::Unauthorized);
    // The expired token is gone from the table, and logging in again works.
    assert_eq!(state.transient_counts().0, 0);
    api.pull(&api.login(p.id, &p.founder).unwrap(), 0, None).unwrap();
}

// ---- changes -----------------------------------------------------------------------------------

#[test]
fn push_and_pull_with_pagination() {
    let (api, _) = Api::direct_with(Config {
        limits: Limits { max_pull_bytes: 3 * 4096, ..Config::in_memory().limits },
        ..Config::in_memory()
    });
    let p = api.practice();
    let empty = api.pull(&p.token, 0, None).unwrap();
    assert_eq!((empty.batches.len(), empty.head_seq, empty.has_more), (0, 0, false));

    let sent: Vec<_> = (1..=5).map(|seq| p.envelope(&p.founder, seq)).collect();
    let pushed = api.push(&p.token, None, sent[..2].to_vec()).unwrap();
    assert_eq!((pushed.seqs, pushed.head_seq), (vec![1, 2], 2));
    let pushed = api.push(&p.token, None, sent[2..].to_vec()).unwrap();
    assert_eq!((pushed.seqs, pushed.head_seq), (vec![3, 4, 5], 5));

    let page = api.pull(&p.token, 0, Some(2)).unwrap();
    assert_eq!(page.batches.iter().map(|b| b.seq).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(page.batches[0].envelope, sent[0]);
    assert_eq!((page.head_seq, page.has_more), (5, true));
    let page = api.pull(&p.token, 2, Some(2)).unwrap();
    assert_eq!(page.batches.iter().map(|b| b.seq).collect::<Vec<_>>(), vec![3, 4]);
    assert!(page.has_more);
    let page = api.pull(&p.token, 4, Some(2)).unwrap();
    assert_eq!(page.batches.iter().map(|b| b.envelope.clone()).collect::<Vec<_>>(), vec![sent[4].clone()]);
    assert!(!page.has_more);
    let page = api.pull(&p.token, 5, None).unwrap();
    assert_eq!((page.batches.len(), page.has_more), (0, false));
    // Past the head, and absurd values: no error, nothing more.
    let page = api.pull(&p.token, u64::MAX, Some(0)).unwrap();
    assert_eq!((page.batches.len(), page.head_seq, page.has_more), (0, 5, false));

    // The answer is capped by size (here three envelopes), `has_more` says so.
    let page = api.pull(&p.token, 0, None).unwrap();
    assert_eq!((page.batches.len(), page.has_more), (3, true));

    // A malformed query is an error body, not a panic.
    assert_eq!(code(api.get::<PullResponse>(&format!("{}?after=x", paths::CHANGES), Some(&p.token))), ErrorCode::BadRequest);

    // Another practice sees nothing of it.
    let other = api.practice();
    assert_eq!(api.pull(&other.token, 0, None).unwrap().head_seq, 0);
}

#[test]
fn exclusive_push_conflict() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Admin);

    // Both saw head 0 and finalise an invoice: exactly one wins.
    let first = api.push(&p.token, Some(0), vec![p.envelope(&p.founder, 1)]).unwrap();
    assert_eq!((first.seqs, first.head_seq), (vec![1], 1));
    let lost = api.push(&phone_token, Some(0), vec![p.envelope(&phone, 1)]).unwrap_err();
    assert_eq!((lost.code, lost.head_seq), (ErrorCode::Conflict, Some(1)));
    // Nothing of the refused push was stored: the phone's device_seq 1 is still free.
    assert_eq!(api.pull(&phone_token, 0, None).unwrap().head_seq, 1);
    let retried = api.push(&phone_token, Some(1), vec![p.envelope(&phone, 1)]).unwrap();
    assert_eq!((retried.seqs, retried.head_seq), (vec![2], 2));

    // A base_seq ahead of the head is a conflict too; an empty exclusive push checks the head.
    assert_eq!(code(api.push(&p.token, Some(7), vec![p.envelope(&p.founder, 2)])), ErrorCode::Conflict);
    assert_eq!(code(api.push(&p.token, Some(1), vec![])), ErrorCode::Conflict);
    assert_eq!(api.push(&p.token, Some(2), vec![]).unwrap().head_seq, 2);
}

#[test]
fn device_seq_gap_replay_and_idempotent_retry() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Admin);
    let (e1, e2, e3) = (p.envelope(&p.founder, 1), p.envelope(&p.founder, 2), p.envelope(&p.founder, 3));

    // Must start at 1.
    let gap = api.push(&p.token, None, vec![e2.clone()]).unwrap_err();
    assert_eq!((gap.code, gap.expected_device_seq), (ErrorCode::Gap, Some(1)));
    // Must be consecutive within a push; nothing of it is stored.
    let gap = api.push(&p.token, None, vec![e1.clone(), e3.clone()]).unwrap_err();
    assert_eq!((gap.code, gap.expected_device_seq), (ErrorCode::Gap, Some(1)));
    assert_eq!(api.pull(&p.token, 0, None).unwrap().head_seq, 0);

    // The exclusive push whose answer got lost …
    let first = api.push(&p.token, Some(0), vec![e1.clone(), e2.clone()]).unwrap();
    assert_eq!(first.seqs, vec![1, 2]);
    // … is sent again: same seqs, nothing stored twice.
    let again = api.push(&p.token, Some(0), vec![e1.clone(), e2.clone()]).unwrap();
    assert_eq!((again.seqs, again.head_seq), (vec![1, 2], 2));
    assert_eq!(api.pull(&p.token, 0, None).unwrap().batches.len(), 2);

    // Also after someone else pushed in between: the first attempt did win at base 0.
    api.push(&phone_token, None, vec![p.envelope(&phone, 1)]).unwrap();
    let again = api.push(&p.token, Some(0), vec![e1.clone(), e2.clone()]).unwrap();
    assert_eq!((again.seqs, again.head_seq), (vec![1, 2], 3));
    assert_eq!(api.push(&p.token, None, vec![e2.clone()]).unwrap().seqs, vec![2]);
    // But a retry never turns into a win it did not have: claimed base 1, stored after 0.
    let lost = api.push(&p.token, Some(1), vec![e1.clone(), e2.clone()]).unwrap_err();
    assert_eq!((lost.code, lost.head_seq), (ErrorCode::Conflict, Some(3)));
    // e2 alone sits at seq 2, right after base 1: that claim is true.
    assert_eq!(api.push(&p.token, Some(1), vec![e2.clone()]).unwrap().seqs, vec![2]);

    // A retry that grew: the stored part keeps its seqs, the new part is appended.
    let grown = api.push(&p.token, None, vec![e1.clone(), e2.clone(), e3.clone()]).unwrap();
    assert_eq!((grown.seqs, grown.head_seq), (vec![1, 2, 4], 4));
    // Exclusive and grown: e3 was not stored right after e2 (the phone was in between).
    assert_eq!(code(api.push(&p.token, Some(1), vec![e2.clone(), e3.clone()])), ErrorCode::Conflict);
    let e4 = p.envelope(&p.founder, 4);
    assert_eq!(code(api.push(&p.token, Some(2), vec![e3.clone(), e4.clone()])), ErrorCode::Conflict);
    assert_eq!(api.pull(&p.token, 0, None).unwrap().head_seq, 4);
    // e3 is at 4 = base 3 + 1 and the head is still 4: e4 follows directly.
    let grown = api.push(&p.token, Some(3), vec![e3.clone(), e4.clone()]).unwrap();
    assert_eq!((grown.seqs, grown.head_seq), (vec![4, 5], 5));

    // A used device_seq with other content is a replay/gap, whatever comes with it.
    let other1 = p.envelope(&p.founder, 1);
    assert_ne!(other1, e1);
    let gap = api.push(&p.token, None, vec![other1.clone()]).unwrap_err();
    assert_eq!((gap.code, gap.expected_device_seq), (ErrorCode::Gap, Some(5)));
    let gap = api.push(&p.token, None, vec![other1, e2.clone()]).unwrap_err();
    assert_eq!(gap.code, ErrorCode::Gap);
    // A skipped one.
    let gap = api.push(&p.token, None, vec![p.envelope(&p.founder, 6)]).unwrap_err();
    assert_eq!((gap.code, gap.expected_device_seq), (ErrorCode::Gap, Some(5)));

    // The log: no duplicates, server seqs and device seqs without gaps.
    let log = api.pull(&phone_token, 0, None).unwrap();
    assert_eq!(log.batches.iter().map(|b| b.seq).collect::<Vec<_>>(), vec![1, 2, 3, 4, 5]);
    let mine: Vec<u64> =
        log.batches.iter().filter(|b| b.envelope.device_id() == p.founder.device_id()).map(|b| b.envelope.device_seq()).collect();
    assert_eq!(mine, vec![1, 2, 3, 4]);
}

#[test]
fn envelopes_of_other_devices_and_practices_are_refused() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Member);

    // Sealed by the founder, pushed with the phone's login.
    assert_eq!(code(api.push(&phone_token, None, vec![p.envelope(&p.founder, 1)])), ErrorCode::BadRequest);
    // Sealed for another practice id.
    let foreign = seal(PracticeId::new(), &p.pk, &phone, 1, "x");
    assert_eq!(code(api.push(&phone_token, None, vec![foreign])), ErrorCode::BadRequest);
    // Sealed by a device nobody registered, with the phone's login.
    let stranger = DeviceKeys::generate();
    assert_eq!(code(api.push(&phone_token, None, vec![p.envelope(&stranger, 1)])), ErrorCode::BadRequest);
    // A changed envelope (the signature no longer fits).
    let mut value = serde_json::to_value(p.envelope(&phone, 1)).unwrap();
    value["epoch"] = 2.into();
    let body = serde_json::json!({ "batches": [value] });
    assert_eq!(code(api.post::<_, PushResponse>(paths::CHANGES, Some(&phone_token), &body)), ErrorCode::BadRequest);
    // More envelopes than allowed in one push.
    let many: Vec<_> = (1..=MAX_PUSH_BATCHES as u64 + 1).map(|seq| p.envelope(&phone, seq)).collect();
    assert_eq!(code(api.push(&phone_token, None, many.clone())), ErrorCode::TooLarge);
    // Nothing was stored; a member device may push its own.
    assert_eq!(api.pull(&p.token, 0, None).unwrap().head_seq, 0);
    assert_eq!(api.push(&phone_token, None, many[..MAX_PUSH_BATCHES].to_vec()).unwrap().head_seq, MAX_PUSH_BATCHES as u64);
}

// ---- registry ----------------------------------------------------------------------------------

#[test]
fn revoked_device_is_locked_out() {
    let (api, state) = Api::direct();
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Admin);
    api.push(&phone_token, None, vec![p.envelope(&phone, 1)]).unwrap();
    let keys: KeysResponse = api.get(paths::KEYS, Some(&phone_token)).unwrap();
    assert_eq!(keys.wrapped_keys.len(), 1);
    let tokens_before = state.transient_counts().0;

    let registry = api.registry(&p, &p.token);
    let revoke = Registry::revoke_device(&registry, &p.founder, phone.device_id(), NOW).unwrap();
    let head = api.append(&p.token, &RegistryAppendRequest { entries: vec![revoke], ..Default::default() }).unwrap();
    assert_eq!(head.seq, 2);

    // Its token died with the revocation …
    assert_eq!(state.transient_counts().0, tokens_before - 1);
    assert_eq!(code(api.push(&phone_token, None, vec![p.envelope(&phone, 2)])), ErrorCode::Unauthorized);
    assert_eq!(code(api.get::<KeysResponse>(paths::KEYS, Some(&phone_token))), ErrorCode::Unauthorized);
    // … and it gets no new one.
    assert_eq!(code(api.login(p.id, &phone)), ErrorCode::Forbidden);
    // Its old change stays, and the others go on.
    assert_eq!(api.pull(&p.token, 0, None).unwrap().batches.len(), 1);
    assert!(!api.registry(&p, &p.token).is_active(phone.device_id()));

    // The last admin cannot be revoked.
    let registry = api.registry(&p, &p.token);
    assert!(Registry::revoke_device(&registry, &p.founder, p.founder.device_id(), NOW).is_err());
}

#[test]
fn a_restarted_server_still_refuses_a_revoked_device() {
    // Same as above, but the token outlives the revocation in another way: the registry state
    // is rebuilt from the stored chain (file database, reopened).
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sync-reopen-{}", PracticeId::new()));
    let config = Config { data_dir: Some(dir.clone()), ..Config::in_memory() };
    let state = State::open(config.clone()).unwrap();
    let api = Api::direct_on(state.clone());
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Admin);
    api.push(&phone_token, None, vec![p.envelope(&phone, 1)]).unwrap();
    let (key, stored) = blob::encrypt_blob(b"letterhead").unwrap();
    api.put_blob(key.id, &p.token, stored.clone()).unwrap();
    let registry = api.registry(&p, &p.token);
    let revoke = Registry::revoke_device(&registry, &p.founder, phone.device_id(), NOW).unwrap();
    api.append(&p.token, &RegistryAppendRequest { entries: vec![revoke], ..Default::default() }).unwrap();
    drop((api, state));

    let api = Api::direct_on(State::open(config).unwrap());
    // Tokens are in the database: the founder's still works, the phone has none and gets none.
    assert_eq!(api.pull(&p.token, 0, None).unwrap().batches.len(), 1);
    assert_eq!(code(api.pull(&phone_token, 0, None)), ErrorCode::Unauthorized);
    assert_eq!(code(api.login(p.id, &phone)), ErrorCode::Forbidden);
    assert_eq!(api.get_blob(key.id, &p.token).unwrap(), stored);
    assert_eq!(api.registry(&p, &p.token).head().seq, 2);
    let pushed = api.push(&p.token, Some(1), vec![p.envelope(&p.founder, 1)]).unwrap();
    assert_eq!(pushed.seqs, vec![2]);

    // On disk: the database and one blob file whose name is not the blob id.
    assert!(dir.join("sync.db").is_file());
    let practice_dirs: Vec<_> = std::fs::read_dir(dir.join("blobs")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(practice_dirs.len(), 1);
    let files: Vec<_> = std::fs::read_dir(&practice_dirs[0]).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(files.len(), 1);
    assert!(files[0].len() == 64 && !files[0].contains(&key.id.to_string().replace('-', "")));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn registry_append_is_verified() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let (member, member_token) = api.add_device(&p, Role::Member);
    let registry = api.registry(&p, &p.token);
    let newcomer = DeviceKeys::generate();
    let key_by = |by: &DeviceKeys| wrap::wrap_pk_for_device(&newcomer.public(), p.id, &p.pk, by).unwrap();
    let good_entry = Registry::add_device(&registry, &p.founder, newcomer.public(), Role::Member, NOW).unwrap();
    let request = |entry: &easyprax_proto::RegistryEntry, key: WrappedKeyOf| RegistryAppendRequest {
        entries: vec![entry.clone()],
        wrapped_keys: key.into_iter().collect(),
        ..Default::default()
    };
    type WrappedKeyOf = Option<easyprax_proto::WrappedKey>;

    // A member device may not append, not even a valid admin-signed entry.
    assert_eq!(code(api.append(&member_token, &request(&good_entry, Some(key_by(&p.founder))))), ErrorCode::Forbidden);
    assert_eq!(code(api.append(&member_token, &RegistryAppendRequest::default())), ErrorCode::Forbidden);

    // Forged: signature changed.
    let mut forged = good_entry.clone();
    forged.signature[5] ^= 1;
    assert_eq!(code(api.append(&p.token, &request(&forged, Some(key_by(&p.founder))))), ErrorCode::BadRequest);
    // Forged: role raised after signing.
    let mut forged = good_entry.clone();
    forged.role = Role::Admin;
    assert_eq!(code(api.append(&p.token, &request(&forged, Some(key_by(&p.founder))))), ErrorCode::BadRequest);
    // Forged: signed by the member, sent with the admin's token (and the other way round).
    let mut by_member = good_entry.clone();
    by_member.by = member.device_id();
    assert_eq!(code(api.append(&p.token, &request(&by_member, Some(key_by(&p.founder))))), ErrorCode::BadRequest);
    // Signed with the wrong recovery key, sent with a device token.
    let wrong_recovery = RecoveryAuthKey::derive(&RecoveryKey::generate());
    if let Ok(entry) = Registry::add_recovered_device(&registry, &wrong_recovery, newcomer.public(), NOW) {
        assert_eq!(code(api.append(&p.token, &request(&entry, Some(key_by(&p.founder))))), ErrorCode::BadRequest);
    }

    // A wrapped key signed by a member, for nobody in the registry, or missing.
    assert_eq!(code(api.append(&p.token, &request(&good_entry, Some(key_by(&member))))), ErrorCode::BadRequest);
    let stray = wrap::wrap_pk_for_device(&DeviceKeys::generate().public(), p.id, &p.pk, &p.founder).unwrap();
    let mut with_stray = request(&good_entry, Some(key_by(&p.founder)));
    with_stray.wrapped_keys.push(stray);
    assert_eq!(code(api.append(&p.token, &with_stray)), ErrorCode::BadRequest);
    assert_eq!(code(api.append(&p.token, &request(&good_entry, None))), ErrorCode::BadRequest);
    // A wrapped key made for another practice.
    let foreign = wrap::wrap_pk_for_device(&newcomer.public(), PracticeId::new(), &p.pk, &p.founder).unwrap();
    assert_eq!(code(api.append(&p.token, &request(&good_entry, Some(foreign)))), ErrorCode::BadRequest);
    // A wrap_rk of the wrong length.
    let mut bad_rk = request(&good_entry, Some(key_by(&p.founder)));
    bad_rk.wrap_rk = Some(vec![0; 5]);
    assert_eq!(code(api.append(&p.token, &bad_rk)), ErrorCode::BadRequest);

    // Nothing of all that was stored.
    assert_eq!(api.registry(&p, &p.token).head(), registry.head());

    // The real one goes through; sending it again is a conflict that names the chain length.
    let head = api.append(&p.token, &request(&good_entry, Some(key_by(&p.founder)))).unwrap();
    assert_eq!(head.seq, 2);
    let stale = api.append(&p.token, &request(&good_entry, Some(key_by(&p.founder)))).unwrap_err();
    assert_eq!((stale.code, stale.head_seq), (ErrorCode::Conflict, Some(3)));
    let newcomer_token = api.login(p.id, &newcomer).unwrap();
    let keys: KeysResponse = api.get(paths::KEYS, Some(&newcomer_token)).unwrap();
    assert_eq!(keys.wrapped_keys.len(), 1);
    assert_eq!(keys.key_ring, None);
}

#[test]
fn rotation_replaces_wrap_rk_and_key_ring() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Admin);
    let (lost, _) = api.add_device(&p, Role::Member);
    let registry = api.registry(&p, &p.token);

    // Revoke one device and hand the next epoch to the two that remain, in one request.
    let pk2 = PracticeKey::generate(FIRST_EPOCH + 1);
    let mut ring = easyprax_proto::KeyRing::new(PracticeKey::generate(FIRST_EPOCH));
    ring.insert(PracticeKey::generate(FIRST_EPOCH + 1));
    let sealed_ring = ring.seal(p.id);
    let rotation = RegistryAppendRequest {
        entries: vec![Registry::revoke_device(&registry, &p.founder, lost.device_id(), NOW).unwrap()],
        wrapped_keys: vec![
            wrap::wrap_pk_for_device(&p.founder.public(), p.id, &pk2, &p.founder).unwrap(),
            wrap::wrap_pk_for_device(&phone.public(), p.id, &pk2, &p.founder).unwrap(),
        ],
        wrap_rk: Some(recovery::wrap_rk(&p.rk, p.id, &pk2)),
        key_ring: Some(sealed_ring.clone()),
        pairing_ticket: None,
    };
    // A key for the device being revoked makes the whole request fail.
    let mut with_lost = rotation.clone();
    with_lost.wrapped_keys.push(wrap::wrap_pk_for_device(&lost.public(), p.id, &pk2, &p.founder).unwrap());
    assert_eq!(code(api.append(&p.token, &with_lost)), ErrorCode::BadRequest);
    api.append(&p.token, &rotation).unwrap();

    let keys: KeysResponse = api.get(paths::KEYS, Some(&phone_token)).unwrap();
    assert_eq!(keys.wrapped_keys.iter().map(|k| k.epoch).collect::<Vec<_>>(), vec![FIRST_EPOCH, FIRST_EPOCH + 1]);
    assert_eq!(keys.key_ring, Some(sealed_ring.clone()));

    // The recovery login hands out the new wrap_rk and the ring.
    let recovery_key = RecoveryAuthKey::derive(&p.rk);
    let challenge: ChallengeResponse =
        api.post(paths::AUTH_CHALLENGE, None, &ChallengeRequest::Recovery { recovery_pub: recovery_key.public() }).unwrap();
    let granted: RecoveryLoginResponse = api
        .post(
            paths::AUTH_RECOVERY,
            None,
            &RecoveryLoginRequest { practice_id: p.id, nonce: challenge.nonce, proof: recovery_key.proof(p.id, &challenge.nonce) },
        )
        .unwrap();
    assert_eq!(granted.key_ring, Some(sealed_ring));
    assert_eq!(recovery::unwrap_rk(&p.rk, p.id, &granted.wrap_rk).unwrap().epoch(), FIRST_EPOCH + 1);
}

// ---- pairing -----------------------------------------------------------------------------------

struct Pairing {
    secret: PairingSecret,
    ticket: String,
    offer: PairingOffer,
}

fn open_pairing(api: &Api, p: &Practice) -> Pairing {
    let secret = PairingSecret::generate();
    let registry = api.registry(p, &p.token);
    let offer = PairingOffer::new(&secret, p.id, &p.founder.public(), registry.founding_hash());
    let ticket = secret.ticket();
    let opened: PairingCreateResponse =
        api.post(paths::PAIRING, Some(&p.token), &PairingCreateRequest { ticket: ticket.clone(), offer: offer.clone() }).unwrap();
    assert_eq!(opened.expires_in_secs, PAIRING_TTL_SECS);
    Pairing { secret, ticket, offer }
}

fn join(api: &Api, pairing: &Pairing, device: &DeviceKeys) -> Result<Empty, ErrorBody> {
    let join = PairingJoin::new(&pairing.secret, &device.public(), Some("Handy")).unwrap();
    api.post(&paths::pairing_join(&pairing.ticket), None, &PairingJoinRequest { join })
}

fn confirm(api: &Api, p: &Practice, pairing: &Pairing) -> Result<(), ErrorBody> {
    let status: PairingStatusResponse = api.get(&paths::pairing_ticket(&pairing.ticket), None)?;
    let joined = status.join.expect("someone joined");
    joined.verify(&pairing.secret).unwrap();
    let registry = api.registry(p, &p.token);
    let request = RegistryAppendRequest {
        entries: vec![Registry::add_device(&registry, &p.founder, joined.device, Role::Admin, NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&joined.device, p.id, &p.pk, &p.founder).unwrap()],
        pairing_ticket: Some(pairing.ticket.clone()),
        ..Default::default()
    };
    api.append(&p.token, &request).map(|_| ())
}

#[test]
fn pairing_full_flow() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let pairing = open_pairing(&api, &p);
    let status_path = paths::pairing_ticket(&pairing.ticket);

    // The new device knows only the code: no token.
    let status: PairingStatusResponse = api.get(&status_path, None).unwrap();
    assert_eq!((status.state, &status.offer, &status.join), (PairingState::Open, &pairing.offer, &None));
    assert!(status.expires_in_secs <= PAIRING_TTL_SECS && status.expires_in_secs > PAIRING_TTL_SECS - 10);
    status.offer.verify(&pairing.secret).unwrap();

    // The admin cannot complete a mailbox nobody joined.
    let registry = api.registry(&p, &p.token);
    let phone = DeviceKeys::generate();
    let early = RegistryAppendRequest {
        entries: vec![Registry::add_device(&registry, &p.founder, phone.public(), Role::Admin, NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&phone.public(), p.id, &p.pk, &p.founder).unwrap()],
        pairing_ticket: Some(pairing.ticket.clone()),
        ..Default::default()
    };
    assert_eq!(code(api.append(&p.token, &early)), ErrorCode::Conflict);

    // It joins; a second join (someone else who saw the code) is refused and changes nothing.
    join(&api, &pairing, &phone).unwrap();
    let intruder = DeviceKeys::generate();
    assert_eq!(code(join(&api, &pairing, &intruder)), ErrorCode::Conflict);
    let status: PairingStatusResponse = api.get(&status_path, None).unwrap();
    assert_eq!(status.state, PairingState::Joined);
    assert_eq!(status.join.as_ref().unwrap().device, phone.public());
    assert_eq!(status.join.unwrap().verify(&pairing.secret).unwrap().as_deref(), Some("Handy"));
    // Not in the registry yet: no login.
    assert_eq!(code(api.login(p.id, &phone)), ErrorCode::Unauthorized);

    // The ticket completes only an append that adds the device that joined.
    let registry = api.registry(&p, &p.token);
    let swapped = RegistryAppendRequest {
        entries: vec![Registry::add_device(&registry, &p.founder, intruder.public(), Role::Admin, NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&intruder.public(), p.id, &p.pk, &p.founder).unwrap()],
        pairing_ticket: Some(pairing.ticket.clone()),
        ..Default::default()
    };
    assert_eq!(code(api.append(&p.token, &swapped)), ErrorCode::BadRequest);
    assert_eq!(api.registry(&p, &p.token).head().seq, 0);

    // The admin confirms; the new device sees it, logs in and gets its key.
    confirm(&api, &p, &pairing).unwrap();
    let status: PairingStatusResponse = api.get(&status_path, None).unwrap();
    assert_eq!(status.state, PairingState::Completed);
    let phone_token = api.login(p.id, &phone).unwrap();
    let entries = api.get::<RegistryResponse>(paths::REGISTRY, Some(&phone_token)).unwrap().entries;
    let registry = Registry::verify(&entries, p.id, &FoundingPin::Hash(status.offer.founding_hash), None).unwrap();
    let keys: KeysResponse = api.get(paths::KEYS, Some(&phone_token)).unwrap();
    assert_eq!(keys.wrapped_keys.len(), 1);
    let admin = registry.device(keys.wrapped_keys[0].by).unwrap().public;
    let pk = wrap::unwrap_pk_for_device(&keys.wrapped_keys[0], p.id, &phone, &admin).unwrap();
    assert_eq!(pk.epoch(), FIRST_EPOCH);
    api.push(&phone_token, None, vec![seal(p.id, &pk, &phone, 1, "vom Handy")]).unwrap();

    // A completed mailbox takes no further join and no second confirmation.
    assert_eq!(code(join(&api, &pairing, &intruder)), ErrorCode::Conflict);
    let registry = api.registry(&p, &p.token);
    let second = RegistryAppendRequest {
        entries: vec![Registry::add_device(&registry, &p.founder, intruder.public(), Role::Admin, NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&intruder.public(), p.id, &p.pk, &p.founder).unwrap()],
        pairing_ticket: Some(pairing.ticket.clone()),
        ..Default::default()
    };
    assert_eq!(code(api.append(&p.token, &second)), ErrorCode::Conflict);
}

#[test]
fn pairing_tickets_expire_and_are_checked() {
    let (api, state) = Api::direct();
    let p = api.practice();
    let phone = DeviceKeys::generate();

    // Unknown and malformed tickets.
    let unknown = PairingSecret::generate().ticket();
    assert_eq!(code(api.get::<PairingStatusResponse>(&paths::pairing_ticket(&unknown), None)), ErrorCode::NotFound);
    assert_eq!(code(api.get::<PairingStatusResponse>(&paths::pairing_ticket("abc"), None)), ErrorCode::NotFound);
    let ghost = Pairing { ticket: unknown, secret: PairingSecret::generate(), offer: open_pairing(&api, &p).offer };
    assert_eq!(code(join(&api, &ghost, &phone)), ErrorCode::NotFound);

    // Who may open a mailbox, and with what.
    let secret = PairingSecret::generate();
    let founding_hash = api.registry(&p, &p.token).founding_hash();
    let offer = PairingOffer::new(&secret, p.id, &p.founder.public(), founding_hash);
    let create = |token: &str, ticket: &str, offer: &PairingOffer| {
        api.post::<_, PairingCreateResponse>(paths::PAIRING, Some(token), &PairingCreateRequest { ticket: ticket.into(), offer: offer.clone() })
    };
    let (member, member_token) = api.add_device(&p, Role::Member);
    assert_eq!(code(create(&member_token, &secret.ticket(), &offer)), ErrorCode::Forbidden);
    assert_eq!(code(api.post::<_, PairingCreateResponse>(paths::PAIRING, None, &PairingCreateRequest { ticket: secret.ticket(), offer: offer.clone() })), ErrorCode::Unauthorized);
    assert_eq!(code(create(&p.token, "short", &offer)), ErrorCode::BadRequest);
    let as_member = PairingOffer::new(&secret, p.id, &member.public(), founding_hash);
    assert_eq!(code(create(&p.token, &secret.ticket(), &as_member)), ErrorCode::BadRequest);
    let other_practice = PairingOffer::new(&secret, PracticeId::new(), &p.founder.public(), founding_hash);
    assert_eq!(code(create(&p.token, &secret.ticket(), &other_practice)), ErrorCode::BadRequest);
    create(&p.token, &secret.ticket(), &offer).unwrap();
    assert_eq!(code(create(&p.token, &secret.ticket(), &offer)), ErrorCode::Conflict);
    // Another practice cannot complete (or probe) this practice's mailbox.
    let other = api.practice();
    let stolen = RegistryAppendRequest { pairing_ticket: Some(secret.ticket()), ..Default::default() };
    assert_eq!(code(api.append(&other.token, &stolen)), ErrorCode::NotFound);

    // A mailbox lives ten minutes, joined or not.
    let pairing = open_pairing(&api, &p);
    join(&api, &pairing, &phone).unwrap();
    state.advance_clock(Duration::from_secs(PAIRING_TTL_SECS + 1));
    let founder_token = api.login(p.id, &p.founder).unwrap(); // ten minutes later the 15-minute token is nearly gone
    let p = Practice { token: founder_token, ..p };
    assert_eq!(code(api.get::<PairingStatusResponse>(&paths::pairing_ticket(&pairing.ticket), None)), ErrorCode::Expired);
    assert_eq!(code(join(&api, &pairing, &DeviceKeys::generate())), ErrorCode::Expired);
    let registry = api.registry(&p, &p.token);
    let late = RegistryAppendRequest {
        entries: vec![Registry::add_device(&registry, &p.founder, phone.public(), Role::Admin, NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&phone.public(), p.id, &p.pk, &p.founder).unwrap()],
        pairing_ticket: Some(pairing.ticket.clone()),
        ..Default::default()
    };
    assert_eq!(code(api.append(&p.token, &late)), ErrorCode::Expired);
    assert!(!api.registry(&p, &p.token).is_active(phone.device_id()));

    // Later the expired mailboxes are purged altogether.
    assert!(state.transient_counts().2 >= 2);
    state.advance_clock(Duration::from_secs(PAIRING_TTL_SECS));
    state.purge_expired();
    assert_eq!(state.transient_counts().2, 0);
    assert_eq!(code(api.get::<PairingStatusResponse>(&paths::pairing_ticket(&pairing.ticket), None)), ErrorCode::NotFound);
}

// ---- recovery ----------------------------------------------------------------------------------

#[test]
fn recovery_login_registers_one_device() {
    let (api, _) = Api::direct();
    let p = api.practice();
    api.push(&p.token, None, vec![p.envelope(&p.founder, 1)]).unwrap();
    let recovery_key = RecoveryAuthKey::derive(&p.rk);
    let ask = ChallengeRequest::Recovery { recovery_pub: recovery_key.public() };
    let recover = |nonce: [u8; 32], proof: [u8; 64]| {
        api.post::<_, RecoveryLoginResponse>(paths::AUTH_RECOVERY, None, &RecoveryLoginRequest { practice_id: p.id, nonce, proof })
    };

    // A recovery key nobody registered.
    let wrong_key = RecoveryAuthKey::derive(&RecoveryKey::generate());
    let unknown = ChallengeRequest::Recovery { recovery_pub: wrong_key.public() };
    assert_eq!(code(api.post::<_, ChallengeResponse>(paths::AUTH_CHALLENGE, None, &unknown)), ErrorCode::NotFound);

    // The practice is found by the public key alone. A wrong proof fails and uses up the nonce.
    let challenge: ChallengeResponse = api.post(paths::AUTH_CHALLENGE, None, &ask).unwrap();
    assert_eq!(challenge.practice_id, p.id);
    assert_eq!(code(recover(challenge.nonce, wrong_key.proof(p.id, &challenge.nonce))), ErrorCode::Unauthorized);
    assert_eq!(code(recover(challenge.nonce, recovery_key.proof(p.id, &challenge.nonce))), ErrorCode::Expired);
    // A device login signature is no recovery proof, and a device nonce no recovery nonce.
    let challenge: ChallengeResponse = api.post(paths::AUTH_CHALLENGE, None, &ask).unwrap();
    assert_eq!(code(recover(challenge.nonce, auth::sign_login(&p.founder, p.id, &challenge.nonce))), ErrorCode::Unauthorized);
    let device_nonce = api.challenge(p.id, &p.founder).unwrap().nonce;
    assert_eq!(code(recover(device_nonce, recovery_key.proof(p.id, &device_nonce))), ErrorCode::Expired);

    // The real thing.
    let challenge: ChallengeResponse = api.post(paths::AUTH_CHALLENGE, None, &ask).unwrap();
    let granted = recover(challenge.nonce, recovery_key.proof(p.id, &challenge.nonce)).unwrap();
    let token = granted.token.as_str();
    let pk = recovery::unwrap_rk(&p.rk, p.id, &granted.wrap_rk).unwrap();
    assert_eq!(granted.key_ring, None);

    // The recovery token reads the registry and nothing else.
    let entries = api.get::<RegistryResponse>(paths::REGISTRY, Some(token)).unwrap().entries;
    let registry = Registry::verify(&entries, p.id, &FoundingPin::Recovery(recovery_key.public()), None).unwrap();
    assert_eq!(code(api.get::<KeysResponse>(paths::KEYS, Some(token))), ErrorCode::Forbidden);
    assert_eq!(code(api.pull(token, 0, None)), ErrorCode::Forbidden);
    assert_eq!(code(api.push(token, None, vec![])), ErrorCode::Forbidden);
    assert_eq!(code(api.put_blob(BlobId::new(), token, vec![0; 4096])), ErrorCode::Forbidden);
    assert_eq!(code(api.get_blob(BlobId::new(), token)), ErrorCode::Forbidden);
    let secret = PairingSecret::generate();
    let offer = PairingOffer::new(&secret, p.id, &p.founder.public(), registry.founding_hash());
    let open = PairingCreateRequest { ticket: secret.ticket(), offer };
    assert_eq!(code(api.post::<_, PairingCreateResponse>(paths::PAIRING, Some(token), &open)), ErrorCode::Forbidden);

    // It appends exactly one recovery-signed device with that device's own wrapped key.
    let tablet = DeviceKeys::generate();
    let entry = Registry::add_recovered_device(&registry, &recovery_key, tablet.public(), NOW).unwrap();
    let own_key = wrap::wrap_pk_for_device(&tablet.public(), p.id, &pk, &tablet).unwrap();
    let good = RegistryAppendRequest { entries: vec![entry.clone()], wrapped_keys: vec![own_key.clone()], ..Default::default() };
    //  - not: nothing, an entry without key, extra payload
    assert_eq!(code(api.append(token, &RegistryAppendRequest::default())), ErrorCode::Forbidden);
    assert_eq!(code(api.append(token, &RegistryAppendRequest { wrapped_keys: vec![], ..good.clone() })), ErrorCode::Forbidden);
    assert_eq!(code(api.append(token, &RegistryAppendRequest { wrap_rk: Some(granted.wrap_rk.clone()), ..good.clone() })), ErrorCode::Forbidden);
    //  - not: a key wrapped by or for someone else
    let by_founder = wrap::wrap_pk_for_device(&tablet.public(), p.id, &pk, &p.founder).unwrap();
    assert_eq!(code(api.append(token, &RegistryAppendRequest { wrapped_keys: vec![by_founder], ..good.clone() })), ErrorCode::Forbidden);
    //  - not: an admin-signed entry (a stolen recovery token must not carry other entries)
    let admin_signed = Registry::add_device(&registry, &p.founder, tablet.public(), Role::Admin, NOW).unwrap();
    assert_eq!(code(api.append(token, &RegistryAppendRequest { entries: vec![admin_signed], ..good.clone() })), ErrorCode::Forbidden);
    //  - not: an entry signed with another recovery key
    let mut forged = entry.clone();
    forged.signature[0] ^= 1;
    assert_eq!(code(api.append(token, &RegistryAppendRequest { entries: vec![forged], ..good.clone() })), ErrorCode::BadRequest);
    //  - the token survived the refused attempts and now does its one job
    assert_eq!(api.append(token, &good).unwrap().seq, 1);

    // Used up: the token is void, for reading too.
    assert_eq!(code(api.get::<RegistryResponse>(paths::REGISTRY, Some(token))), ErrorCode::Unauthorized);
    let second = DeviceKeys::generate();
    let registry = api.registry(&p, &p.token);
    let again = RegistryAppendRequest {
        entries: vec![Registry::add_recovered_device(&registry, &recovery_key, second.public(), NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&second.public(), p.id, &pk, &second).unwrap()],
        ..Default::default()
    };
    assert_eq!(code(api.append(token, &again)), ErrorCode::Unauthorized);

    // The recovered device is a normal admin now.
    let tablet_token = api.login(p.id, &tablet).unwrap();
    let keys: KeysResponse = api.get(paths::KEYS, Some(&tablet_token)).unwrap();
    assert_eq!(keys.wrapped_keys, vec![own_key]);
    assert_eq!(api.pull(&tablet_token, 0, None).unwrap().batches.len(), 1);
    let registry = api.registry(&p, &tablet_token);
    assert!(registry.is_admin(tablet.device_id()));
    let revoke = Registry::revoke_device(&registry, &tablet, p.founder.device_id(), NOW).unwrap();
    api.append(&tablet_token, &RegistryAppendRequest { entries: vec![revoke], ..Default::default() }).unwrap();
    assert_eq!(code(api.pull(&p.token, 0, None)), ErrorCode::Unauthorized);

    // A device token cannot carry a recovery-signed entry.
    let registry = api.registry(&p, &tablet_token);
    let sneaky = RegistryAppendRequest {
        entries: vec![Registry::add_recovered_device(&registry, &recovery_key, second.public(), NOW).unwrap()],
        wrapped_keys: vec![wrap::wrap_pk_for_device(&second.public(), p.id, &pk, &second).unwrap()],
        ..Default::default()
    };
    assert_eq!(code(api.append(&tablet_token, &sneaky)), ErrorCode::BadRequest);
}

#[test]
fn a_new_recovery_login_voids_the_previous_recovery_token() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let recovery_key = RecoveryAuthKey::derive(&p.rk);
    let recover = || {
        let ask = ChallengeRequest::Recovery { recovery_pub: recovery_key.public() };
        let challenge: ChallengeResponse = api.post(paths::AUTH_CHALLENGE, None, &ask).unwrap();
        let request = RecoveryLoginRequest { practice_id: p.id, nonce: challenge.nonce, proof: recovery_key.proof(p.id, &challenge.nonce) };
        api.post::<_, RecoveryLoginResponse>(paths::AUTH_RECOVERY, None, &request).unwrap().token
    };
    let (first, second) = (recover(), recover());
    assert_eq!(code(api.get::<RegistryResponse>(paths::REGISTRY, Some(&first))), ErrorCode::Unauthorized);
    api.get::<RegistryResponse>(paths::REGISTRY, Some(&second)).unwrap();
}

// ---- blobs -------------------------------------------------------------------------------------

#[test]
fn blobs_put_get_and_limits() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let other = api.practice();
    let (key, stored) = blob::encrypt_blob(b"%PDF-1.7 ...").unwrap();

    assert_eq!(code(api.get_blob(key.id, &p.token)), ErrorCode::NotFound);
    let put = api.put_blob(key.id, &p.token, stored.clone()).unwrap();
    assert_eq!((put.id, put.size), (key.id, stored.len() as u64));
    assert_eq!(api.get_blob(key.id, &p.token).unwrap(), stored);
    assert_eq!(blob::decrypt_blob(&key, &api.get_blob(key.id, &p.token).unwrap()).unwrap(), b"%PDF-1.7 ...");

    // The same bytes again: fine (a retry). Other bytes under the same id: refused, unchanged.
    assert_eq!(api.put_blob(key.id, &p.token, stored.clone()).unwrap(), put);
    let mut changed = stored.clone();
    changed[100] ^= 1;
    assert_eq!(code(api.put_blob(key.id, &p.token, changed.clone())), ErrorCode::Conflict);
    assert_eq!(api.get_blob(key.id, &p.token).unwrap(), stored);

    // Only within the practice: another practice neither reads nor blocks the id.
    assert_eq!(code(api.get_blob(key.id, &other.token)), ErrorCode::NotFound);
    api.put_blob(key.id, &other.token, changed.clone()).unwrap();
    assert_eq!(api.get_blob(key.id, &other.token).unwrap(), changed);
    assert_eq!(api.get_blob(key.id, &p.token).unwrap(), stored);

    // No token, sizes that no client makes, a malformed id.
    assert_eq!(api.raw("PUT", &paths::blob(BlobId::new()), None, Some(stored.clone())).0, 401);
    assert_eq!(api.raw("GET", &paths::blob(key.id), None, None).0, 401);
    assert_eq!(code(api.put_blob(BlobId::new(), &p.token, vec![0; 5000])), ErrorCode::BadRequest);
    assert_eq!(code(api.put_blob(BlobId::new(), &p.token, vec![0; 2048])), ErrorCode::BadRequest);
    assert_eq!(code(api.put_blob(BlobId::new(), &p.token, vec![])), ErrorCode::BadRequest);
    assert_eq!(api.raw("PUT", "/v1/blobs/not-a-uuid", Some(&p.token), Some(stored.clone())).0, 400);

    // The largest allowed blob goes through, one byte (or one power of two) more does not.
    let big_id = BlobId::new();
    let big = vec![7u8; blob::MAX_BLOB_STORED_BYTES];
    assert_eq!(api.put_blob(big_id, &p.token, big.clone()).unwrap().size, blob::MAX_BLOB_STORED_BYTES as u64);
    assert!(api.get_blob(big_id, &p.token).unwrap() == big);
    let mut too_big = big;
    too_big.push(0);
    assert_eq!(code(api.put_blob(BlobId::new(), &p.token, too_big)), ErrorCode::TooLarge);
}

// ---- limits ------------------------------------------------------------------------------------

#[test]
fn rate_limits() {
    let limits = Limits { ip_rate: RateLimit::new(4, 0.0), practice_rate: RateLimit::new(3, 0.0), ..Limits::default() };
    let (api, _) = Api::direct_with(Config { limits, ..Config::in_memory() });
    // Create + challenge + login = 3 of the 4 unauthenticated requests of this "address".
    let p = api.practice();

    // Authenticated requests count against the practice, not the address.
    for _ in 0..3 {
        api.pull(&p.token, 0, None).unwrap();
    }
    assert_eq!(code(api.pull(&p.token, 0, None)), ErrorCode::RateLimited);
    assert_eq!(code(api.get::<KeysResponse>(paths::KEYS, Some(&p.token))), ErrorCode::RateLimited);

    // Health is never limited; the fourth unauthenticated request passes, the fifth does not.
    api.get::<HealthResponse>(paths::HEALTH, None).unwrap();
    api.challenge(p.id, &p.founder).unwrap();
    assert_eq!(code(api.challenge(p.id, &p.founder)), ErrorCode::RateLimited);
    let (create, _) = Practice::new();
    assert_eq!(code(api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &create)), ErrorCode::RateLimited);
    let ticket = PairingSecret::generate().ticket();
    assert_eq!(code(api.get::<PairingStatusResponse>(&paths::pairing_ticket(&ticket), None)), ErrorCode::RateLimited);
    // Guessing tokens counts against the address as well.
    assert_eq!(code(api.pull("guess", 0, None)), ErrorCode::RateLimited);
    api.get::<HealthResponse>(paths::HEALTH, None).unwrap();
}

#[test]
fn rate_limit_is_per_practice() {
    let limits = Limits { practice_rate: RateLimit::new(2, 0.0), ..Config::in_memory().limits };
    let (api, _) = Api::direct_with(Config { limits, ..Config::in_memory() });
    let (a, b) = (api.practice(), api.practice());
    api.pull(&a.token, 0, None).unwrap();
    api.pull(&a.token, 0, None).unwrap();
    assert_eq!(code(api.pull(&a.token, 0, None)), ErrorCode::RateLimited);
    api.pull(&b.token, 0, None).unwrap();
}

#[test]
fn storage_quota() {
    // Room for three small envelopes or blobs.
    // (plus the practice's own registry entry and wrapped key, which count as well).
    let limits = Limits { quota_bytes: 3 * 4096 + 3000, ..Config::in_memory().limits };
    let (api, _) = Api::direct_with(Config { limits, ..Config::in_memory() });
    let p = api.practice();
    let (key, stored) = blob::encrypt_blob(b"x").unwrap();
    assert_eq!(stored.len(), 4096);

    api.push(&p.token, None, vec![p.envelope(&p.founder, 1)]).unwrap();
    api.put_blob(key.id, &p.token, stored.clone()).unwrap();
    // Two more do not fit, and nothing of a refused push is kept.
    assert_eq!(code(api.push(&p.token, None, vec![p.envelope(&p.founder, 2), p.envelope(&p.founder, 3)])), ErrorCode::TooLarge);
    assert_eq!(api.pull(&p.token, 0, None).unwrap().head_seq, 1);
    // Retries of what is stored cost nothing.
    api.put_blob(key.id, &p.token, stored.clone()).unwrap();
    let e2 = p.envelope(&p.founder, 2);
    api.push(&p.token, None, vec![e2.clone()]).unwrap();
    api.push(&p.token, None, vec![e2]).unwrap();
    // Full.
    assert_eq!(code(api.put_blob(BlobId::new(), &p.token, stored.clone())), ErrorCode::TooLarge);
    assert_eq!(code(api.push(&p.token, None, vec![p.envelope(&p.founder, 3)])), ErrorCode::TooLarge);
    // The quota is per practice.
    let other = api.practice();
    api.put_blob(BlobId::new(), &other.token, stored).unwrap();
}

// ---- malformed input ---------------------------------------------------------------------------

#[test]
fn malformed_requests_get_error_bodies() {
    let limits = Limits { max_json_body_bytes: 64 * 1024, max_push_body_bytes: 128 * 1024, ..Config::in_memory().limits };
    let (api, _) = Api::direct_with(Config { limits, ..Config::in_memory() });
    let p = api.practice();
    let error = |method: &str, path: &str, token: Option<&str>, body: Option<&[u8]>| -> (u16, ErrorCode) {
        let (status, bytes) = api.raw(method, path, token, body.map(<[u8]>::to_vec));
        let parsed: ErrorBody = serde_json::from_slice(&bytes).unwrap_or_else(|_| panic!("{method} {path}: no ErrorBody"));
        (status, parsed.code)
    };
    let token = Some(p.token.as_str());

    // Not JSON, wrong shape, wrong field sizes, empty.
    for path in [paths::PRACTICES, paths::AUTH_CHALLENGE, paths::AUTH_LOGIN, paths::AUTH_RECOVERY] {
        for body in [&b"{"[..], b"", b"[]", b"{\"practice_id\": 1}", b"\xff\xfe", b"null"] {
            assert_eq!(error("POST", path, None, Some(body)), (400, ErrorCode::BadRequest), "{path}");
        }
    }
    for path in [paths::REGISTRY, paths::PAIRING, paths::CHANGES] {
        for body in [&b"{"[..], b"", b"[]", b"{\"entries\": 5, \"batches\": {}}"] {
            assert_eq!(error("POST", path, token, Some(body)), (400, ErrorCode::BadRequest), "{path}");
        }
    }
    let short_nonce = serde_json::json!({"practice_id": p.id, "device_id": DeviceId::new(), "nonce": "AAAA", "signature": "AAAA"});
    assert_eq!(error("POST", paths::AUTH_LOGIN, None, Some(short_nonce.to_string().as_bytes())), (400, ErrorCode::BadRequest));
    let ticket = PairingSecret::generate().ticket();
    assert!(pairing::is_valid_ticket(&ticket));
    assert_eq!(error("POST", &paths::pairing_join(&ticket), None, Some(b"{}")), (400, ErrorCode::BadRequest));

    // Bodies over the limit of their route.
    let huge = vec![b' '; 64 * 1024 + 1];
    assert_eq!(error("POST", paths::PRACTICES, None, Some(&huge)), (413, ErrorCode::TooLarge));
    assert_eq!(error("POST", paths::REGISTRY, token, Some(&huge)), (413, ErrorCode::TooLarge));
    assert_eq!(error("POST", &paths::pairing_join(&ticket), None, Some(&huge[..16 * 1024 + 1])), (413, ErrorCode::TooLarge));
    assert_eq!(error("POST", paths::CHANGES, token, Some(&huge)), (400, ErrorCode::BadRequest));
    assert_eq!(error("POST", paths::CHANGES, token, Some(&vec![b' '; 128 * 1024 + 1])), (413, ErrorCode::TooLarge));
    // A push is not even read without a valid token.
    assert_eq!(error("POST", paths::CHANGES, None, Some(&huge)), (401, ErrorCode::Unauthorized));

    // Unknown paths and wrong methods.
    assert_eq!(error("GET", "/v1/nothing", None, None), (404, ErrorCode::NotFound));
    assert_eq!(error("GET", "/", None, None), (404, ErrorCode::NotFound));
    assert_eq!(error("GET", paths::PRACTICES, None, None), (405, ErrorCode::BadRequest));
    assert_eq!(error("PUT", paths::CHANGES, token, Some(b"{}")), (405, ErrorCode::BadRequest));
    // Odd authorization headers.
    assert_eq!(error("GET", paths::KEYS, Some(""), None), (401, ErrorCode::Unauthorized));
    assert_eq!(error("GET", paths::KEYS, Some(&"x".repeat(5000)), None), (401, ErrorCode::Unauthorized));

    // After all that the server still works.
    api.pull(&p.token, 0, None).unwrap();
}

// ---- regression tests of the review 2026-11-23 ---------------------------------------------------

#[test]
fn flooding_challenges_cannot_block_logins() {
    let (api, state) = Api::direct();
    let p = api.practice();
    let (phone, _) = api.add_device(&p, Role::Admin);
    let login_with = |device: &DeviceKeys, nonce: [u8; 32]| {
        let request =
            LoginRequest { practice_id: p.id, device_id: device.device_id(), nonce, signature: auth::sign_login(device, p.id, &nonce) };
        api.post::<_, LoginResponse>(paths::AUTH_LOGIN, None, &request)
    };

    // Anyone who knows the practice id asks for nonces for the founder's device id, over and over.
    let first = api.challenge(p.id, &p.founder).unwrap().nonce;
    for _ in 0..300 {
        api.challenge(p.id, &p.founder).unwrap();
    }
    // Only a handful are kept for that device; the oldest was evicted.
    assert!(state.transient_counts().1 <= 8, "nonces per device are bounded");
    assert_eq!(code(login_with(&p.founder, first)), ErrorCode::Expired);
    // The founder and every other device still get a nonce and log in.
    api.login(p.id, &p.founder).unwrap();
    api.login(p.id, &phone).unwrap();

    // The same with a new made-up device id each time, and with recovery challenges.
    let phone_nonce = api.challenge(p.id, &phone).unwrap().nonce;
    for _ in 0..1100 {
        api.challenge(p.id, &DeviceKeys::generate()).unwrap();
    }
    let recovery_pub = RecoveryAuthKey::derive(&p.rk).public();
    for _ in 0..20 {
        api.post::<_, ChallengeResponse>(paths::AUTH_CHALLENGE, None, &ChallengeRequest::Recovery { recovery_pub }).unwrap();
    }
    assert!(state.transient_counts().1 <= 1024, "nonces per practice are bounded");
    assert_eq!(code(login_with(&phone, phone_nonce)), ErrorCode::Expired); // evicted, not blocking
    api.login(p.id, &p.founder).unwrap();
    api.login(p.id, &phone).unwrap();
    // Another practice is not affected at all.
    let other = api.practice();
    api.login(other.id, &other.founder).unwrap();
}

#[test]
fn a_blob_row_without_its_file_heals_on_upload() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sync-heal-{}", PracticeId::new()));
    let api = Api::direct_on(State::open(Config { data_dir: Some(dir.clone()), ..Config::in_memory() }).unwrap());
    let p = api.practice();
    let (key, stored) = blob::encrypt_blob(b"Befund").unwrap();
    api.put_blob(key.id, &p.token, stored.clone()).unwrap();

    // The file is lost (what a power cut between rename and commit could do without the syncs).
    let practice_dir = std::fs::read_dir(dir.join("blobs")).unwrap().next().unwrap().unwrap().path();
    let file = std::fs::read_dir(&practice_dir).unwrap().next().unwrap().unwrap().path();
    std::fs::remove_file(&file).unwrap();

    // Not a server error for ever, but "not there": the client uploads it again.
    assert_eq!(code(api.get_blob(key.id, &p.token)), ErrorCode::NotFound);
    // Other bytes are still refused, and do not get written.
    let mut other = stored.clone();
    other[0] ^= 1;
    assert_eq!(code(api.put_blob(key.id, &p.token, other)), ErrorCode::Conflict);
    assert_eq!(code(api.get_blob(key.id, &p.token)), ErrorCode::NotFound);
    // The same bytes heal it.
    api.put_blob(key.id, &p.token, stored.clone()).unwrap();
    assert_eq!(api.get_blob(key.id, &p.token).unwrap(), stored);
    assert!(file.is_file());

    // A truncated file is replaced as well.
    std::fs::write(&file, &stored[..100]).unwrap();
    api.put_blob(key.id, &p.token, stored.clone()).unwrap();
    assert_eq!(api.get_blob(key.id, &p.token).unwrap(), stored);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn wrapped_keys_and_registry_entries_count_against_the_quota() {
    // A full data quota, and room for a few kilobytes of registry on top.
    let limits = Limits { quota_bytes: 4096 + 2000, registry_reserve_bytes: 3000, ..Config::in_memory().limits };
    let (api, _) = Api::direct_with(Config { limits, ..Config::in_memory() });
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Admin);
    api.push(&p.token, None, vec![p.envelope(&p.founder, 1)]).unwrap();
    assert_eq!(code(api.push(&p.token, None, vec![p.envelope(&p.founder, 2)])), ErrorCode::TooLarge);

    let key_for = |device: &DeviceKeys, epoch: u32| {
        wrap::wrap_pk_for_device(&device.public(), p.id, &PracticeKey::generate(epoch), &p.founder).unwrap()
    };
    let store_keys = |epochs: std::ops::Range<u32>| {
        let wrapped_keys = epochs.map(|epoch| key_for(&phone, epoch)).collect();
        api.append(&p.token, &RegistryAppendRequest { wrapped_keys, ..Default::default() })
    };
    // Wrapped keys are stored only as far as the reserve goes: no free storage through them.
    let mut epoch = 2;
    while store_keys(epoch..epoch + 1).is_ok() {
        epoch += 1;
        assert!(epoch < 40, "wrapped keys must run into the quota");
    }
    assert!(epoch > 3, "the reserve leaves room for some keys");
    assert_eq!(code(store_keys(100..400)), ErrorCode::TooLarge);
    let stored = api.get::<KeysResponse>(paths::KEYS, Some(&phone_token)).unwrap().wrapped_keys.len() as u32;
    assert_eq!(stored, epoch - 1, "a refused append stores nothing");

    // One key per device and epoch: sending an epoch again replaces it and costs nothing.
    store_keys(2..3).unwrap();
    assert_eq!(api.get::<KeysResponse>(paths::KEYS, Some(&phone_token)).unwrap().wrapped_keys.len() as u32, stored);
    // A new device no longer fits …
    let registry = api.registry(&p, &p.token);
    let tablet = DeviceKeys::generate();
    let add = RegistryAppendRequest {
        entries: vec![Registry::add_device(&registry, &p.founder, tablet.public(), Role::Member, NOW).unwrap()],
        wrapped_keys: vec![key_for(&tablet, FIRST_EPOCH)],
        ..Default::default()
    };
    assert_eq!(code(api.append(&p.token, &add)), ErrorCode::TooLarge);
    assert_eq!(api.registry(&p, &p.token).head(), registry.head());
    // … but a revocation always does (it frees that device's keys), and then there is room.
    let revoke = Registry::revoke_device(&registry, &p.founder, phone.device_id(), NOW).unwrap();
    api.append(&p.token, &RegistryAppendRequest { entries: vec![revoke], ..Default::default() }).unwrap();
    let registry = api.registry(&p, &p.token);
    let add = RegistryAppendRequest {
        entries: vec![Registry::add_device(&registry, &p.founder, tablet.public(), Role::Member, NOW).unwrap()],
        wrapped_keys: vec![key_for(&tablet, FIRST_EPOCH)],
        ..Default::default()
    };
    api.append(&p.token, &add).unwrap();
}

#[test]
fn the_registry_chain_has_a_maximum_length() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let mut registry = api.registry(&p, &p.token);
    let mut last = None;
    let add_some = |registry: &mut easyprax_proto::RegistryState, count: usize| {
        let mut request = RegistryAppendRequest::default();
        let mut devices = Vec::new();
        for _ in 0..count {
            let device = DeviceKeys::generate();
            let entry = Registry::add_device(registry, &p.founder, device.public(), Role::Member, NOW).unwrap();
            registry.apply(&entry).unwrap();
            request.entries.push(entry);
            request.wrapped_keys.push(wrap::wrap_pk_for_device(&device.public(), p.id, &p.pk, &p.founder).unwrap());
            devices.push(device);
        }
        (api.append(&p.token, &request), devices)
    };
    // 1 founding entry + 4095 more = 4096.
    for _ in 0..255 {
        let (result, mut devices) = add_some(&mut registry, 16);
        result.unwrap();
        last = devices.pop();
    }
    let (result, _) = add_some(&mut registry, 15);
    assert_eq!(result.unwrap().seq, 4095);
    let served = api.get::<RegistryResponse>(paths::REGISTRY, Some(&p.token)).unwrap().entries;
    assert_eq!(served.len(), 4096);

    // Full: no further device …
    let mut registry = api.registry(&p, &p.token);
    let (result, _) = add_some(&mut registry.clone(), 1);
    assert_eq!(code(result), ErrorCode::TooLarge);
    // … but a device can still be revoked.
    let revoke = Registry::revoke_device(&registry, &p.founder, last.unwrap().device_id(), NOW).unwrap();
    registry.apply(&revoke).unwrap();
    assert_eq!(api.append(&p.token, &RegistryAppendRequest { entries: vec![revoke], ..Default::default() }).unwrap().seq, 4096);
    let (result, _) = add_some(&mut registry, 1);
    assert_eq!(code(result), ErrorCode::TooLarge);
}

#[test]
fn access_codes_gate_practice_creation_once_each() {
    let config = Config { access_codes: true, ..Config::in_memory() };
    let (api, state) = Api::direct_with(config);
    let codes = state.new_access_codes(2).unwrap();
    assert_eq!(state.access_codes().unwrap().iter().filter(|c| c.used_at.is_none()).count(), 2);
    let with = |body: &CreatePracticeRequest, code: Option<&str>| {
        let body = CreatePracticeRequest { access_code: code.map(String::from), ..body.clone() };
        api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &body)
    };
    let (body, p) = Practice::new();
    // missing, malformed, unknown: one generic answer
    let unknown = easyprax_proto::codes::new_access_code();
    for wrong in [None, Some(""), Some("ABCD"), Some(unknown.as_str()), Some("UUUU-UUUU-UUUU-UUUU")] {
        let err = with(&body, wrong).unwrap_err();
        assert_eq!((err.code, err.message.as_str()), (ErrorCode::Forbidden, "invalid access code"), "{wrong:?}");
    }
    // case, spaces and look-alikes do not matter; the code is used up for this practice
    let sloppy = codes[0].to_lowercase().replace('-', " ");
    assert_eq!(with(&body, Some(&sloppy)).unwrap().practice_id, p.id);
    // a retry of the same request (lost answer) is the usual conflict, not a refused code
    assert_eq!(with(&body, Some(&codes[0])).unwrap_err().code, ErrorCode::Conflict);
    // the used code creates nothing else
    let (other, _) = Practice::new();
    assert_eq!(with(&other, Some(&codes[0])).unwrap_err().code, ErrorCode::Forbidden);
    assert!(with(&other, Some(&codes[1])).is_ok());
    let listed = state.access_codes().unwrap();
    assert!(listed.iter().all(|c| c.used_at.is_some() && c.id.len() == 8));
    let used_for: std::collections::HashSet<_> = listed.iter().filter_map(|c| c.practice_id).collect();
    assert_eq!(used_for, std::collections::HashSet::from([p.id, other.practice_id]));
    // devices of the practice log in without any code
    assert!(api.login(p.id, &p.founder).is_ok());

    // Without the setting, creating stays open.
    let (open, _) = Api::direct();
    open.practice();
}

#[test]
fn wrong_access_codes_lock_the_address_out() {
    let limits = Limits { access_code_fail_rate: RateLimit::new(3, 0.0), ..Config::in_memory().limits };
    let (api, state) = Api::direct_with(Config { access_codes: true, limits, ..Config::in_memory() });
    let good = state.new_access_codes(1).unwrap().remove(0);
    let (body, _) = Practice::new();
    let attempt = |code: &str| {
        let body = CreatePracticeRequest { access_code: Some(code.into()), ..body.clone() };
        api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &body).map_err(|e| e.code)
    };
    for _ in 0..3 {
        assert_eq!(attempt(&easyprax_proto::codes::new_access_code()), Err(ErrorCode::Forbidden));
    }
    // now even the right code gets no answer about itself, and stays unused
    assert_eq!(attempt(&good), Err(ErrorCode::RateLimited));
    assert!(state.access_codes().unwrap()[0].used_at.is_none());
}

#[test]
fn admin_commands_work_next_to_a_running_server() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("access-codes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let config = Config { access_codes: true, data_dir: Some(dir.clone()), ..Config::in_memory() };
    let (api, _state) = Api::direct_with(config);
    let codes = easyprax_sync::admin::new_codes(&dir, 3).unwrap();
    assert_eq!(codes.len(), 3);
    assert!(codes.iter().all(|c| c.len() == 19 && c.split('-').count() == 4));
    let (body, p) = Practice::new();
    let body = CreatePracticeRequest { access_code: Some(codes[1].clone()), ..body };
    assert_eq!(api.post::<_, CreatePracticeResponse>(paths::PRACTICES, None, &body).unwrap().practice_id, p.id);
    let listed = easyprax_sync::admin::list_codes(&dir).unwrap();
    assert_eq!(listed.len(), 3);
    assert_eq!(listed.iter().filter(|c| c.practice_id == Some(p.id)).count(), 1);
    // the text of a code is stored nowhere
    let db = std::fs::read(dir.join("sync.db")).unwrap();
    let wal = std::fs::read(dir.join("sync.db-wal")).unwrap_or_default();
    for code in &codes {
        let text = code.as_bytes();
        assert!(!db.windows(text.len()).any(|w| w == text) && !wal.windows(text.len()).any(|w| w == text));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn registry_and_pairing_bodies_are_not_read_without_a_token() {
    let limits = Limits { max_json_body_bytes: 64 * 1024, practice_rate: RateLimit::new(3, 0.0), ..Config::in_memory().limits };
    let (api, _) = Api::direct_with(Config { limits, ..Config::in_memory() });
    let p = api.practice();
    let huge = vec![b' '; 64 * 1024 + 1];
    let status = |path: &str, token: Option<&str>, body: &[u8]| {
        let (status, bytes) = api.raw("POST", path, token, Some(body.to_vec()));
        (status, serde_json::from_slice::<ErrorBody>(&bytes).unwrap().code)
    };
    for path in [paths::REGISTRY, paths::PAIRING, paths::CHANGES] {
        // No or a wrong token: refused before size or content of the body matter.
        assert_eq!(status(path, None, &huge), (401, ErrorCode::Unauthorized), "{path}");
        assert_eq!(status(path, Some("guess"), b"{"), (401, ErrorCode::Unauthorized), "{path}");
        // With a token the body is looked at …
        assert_eq!(status(path, Some(&p.token), b"{"), (400, ErrorCode::BadRequest), "{path}");
    }
    // … and each request counted once against the practice's rate limit (3), body or not.
    assert_eq!(status(paths::REGISTRY, Some(&p.token), &huge), (429, ErrorCode::RateLimited));
}

#[test]
fn unsettled_exclusive_push_resent_with_its_original_base_seq() {
    let (api, _) = Api::direct();
    let p = api.practice();
    let (phone, phone_token) = api.add_device(&p, Role::Admin);
    let other = |seq: u64| vec![p.envelope(&phone, seq)];

    // 1. Never stored, head still == base_seq: stored now.
    let a = vec![p.envelope(&p.founder, 1)];
    let stored = api.push(&p.token, Some(0), a.clone()).unwrap();
    assert_eq!((stored.seqs.clone(), stored.head_seq), (vec![1], 1));

    // 2. Stored right after base_seq earlier (the answer was lost): success with the original
    //    seqs, however often it is sent and however far the head has moved since.
    assert_eq!(api.push(&p.token, Some(0), a.clone()).unwrap().seqs, vec![1]);
    api.push(&phone_token, None, other(1)).unwrap();
    api.push(&phone_token, None, other(2)).unwrap();
    let again = api.push(&p.token, Some(0), a.clone()).unwrap();
    assert_eq!((again.seqs, again.head_seq), (vec![1], 3));

    // 3. Never stored and the head has moved: conflict, every time, with the current head.
    let b = vec![p.envelope(&p.founder, 2), p.envelope(&p.founder, 3)];
    api.push(&phone_token, None, other(3)).unwrap(); // head 4, the founder still believes 3
    for _ in 0..3 {
        let lost = api.push(&p.token, Some(3), b.clone()).unwrap_err();
        assert_eq!((lost.code, lost.head_seq), (ErrorCode::Conflict, Some(4)));
    }
    // 4. Once refused for a base_seq, the same envelopes are never accepted with that base_seq:
    //    not after more pushes by others …
    api.push(&phone_token, None, other(4)).unwrap();
    assert_eq!(code(api.push(&p.token, Some(3), b.clone())), ErrorCode::Conflict);
    //    … and not after they were stored under a newer base_seq (the client renumbered and
    //    happened to produce the same bytes, or an old request arrives late).
    let stored = api.push(&p.token, Some(5), b.clone()).unwrap();
    assert_eq!(stored.seqs, vec![6, 7]);
    let late = api.push(&p.token, Some(3), b.clone()).unwrap_err();
    assert_eq!((late.code, late.head_seq), (ErrorCode::Conflict, Some(7)));
    assert_eq!(api.push(&p.token, Some(5), b.clone()).unwrap().seqs, vec![6, 7]);

    // Nothing was stored twice.
    let log = api.pull(&p.token, 0, None).unwrap();
    assert_eq!(log.batches.len(), 7);
    let founder_seqs: Vec<u64> =
        log.batches.iter().filter(|x| x.envelope.device_id() == p.founder.device_id()).map(|x| x.envelope.device_seq()).collect();
    assert_eq!(founder_seqs, vec![1, 2, 3]);
}
