//! JSON request and response types of the sync server (`/v1`, design section 6).
//!
//! Binary fields are base64url without padding, ids are UUID strings. Every error answer has an
//! [`ErrorBody`]. Authenticated endpoints take `Authorization: Bearer <token>`.
//!
//! | Method, path | Auth | Request → response |
//! |---|---|---|
//! | `POST /practices` | none | [`CreatePracticeRequest`] → [`CreatePracticeResponse`] |
//! | `POST /auth/challenge` | none | [`ChallengeRequest`] → [`ChallengeResponse`] |
//! | `POST /auth/login` | none | [`LoginRequest`] → [`LoginResponse`] |
//! | `POST /auth/recovery` | none | [`RecoveryLoginRequest`] → [`RecoveryLoginResponse`] |
//! | `GET /registry` | device or recovery token | → [`RegistryResponse`] |
//! | `POST /registry` | admin device or recovery token | [`RegistryAppendRequest`] → [`RegistryAppendResponse`] |
//! | `GET /keys` | device token | → [`KeysResponse`] |
//! | `POST /pairing` | admin device token | [`PairingCreateRequest`] → [`PairingCreateResponse`] |
//! | `GET /pairing/{ticket}` | none (ticket) | → [`PairingStatusResponse`] |
//! | `POST /pairing/{ticket}/join` | none (ticket) | [`PairingJoinRequest`] → [`Empty`] |
//! | `POST /changes` | device token | [`PushRequest`] → [`PushResponse`] |
//! | `GET /changes?after=&limit=` | device token | [`PullQuery`] → [`PullResponse`] |
//! | `PUT /blobs/{id}` | device token | raw bytes → [`BlobPutResponse`] |
//! | `GET /blobs/{id}` | device token | → raw bytes |
//! | `GET /health` | none | → [`HealthResponse`] |
//!
//! # Flows
//! **Create a practice**: the device makes a practice id, device keys, a recovery key and
//! practice key (epoch 1), then posts the founding registry entry, the practice key wrapped for
//! itself and `wrap_rk`. It stores the founding hash as its registry pin.
//!
//! **Login**: challenge (`kind: device`) → sign the nonce ([`crate::auth::sign_login`]) → login
//! → bearer token for [`TOKEN_TTL_SECS`].
//!
//! **Sync**: pull with `after` = last applied server seq until `has_more` is false; push own
//! envelopes (their `device_seq` continues the device's count). Finalising an invoice pushes
//! with `base_seq` = the head just pulled; on [`ErrorCode::Conflict`] pull and retry.
//!
//! **Pairing**: see [`crate::pairing`]. The new device needs no login until the admin has
//! appended its registry entry: it polls `GET /pairing/{ticket}` until
//! [`PairingState::Completed`], then logs in like any device.
//!
//! **Recovery**: the new device derives [`crate::recovery::RecoveryAuthKey`] from the typed
//! recovery key and asks for a challenge with `kind: recovery` (the server finds the practice by
//! the recovery public key, so the sheet needs no practice id). It signs the nonce, gets a
//! recovery token plus `wrap_rk` and the key ring, fetches the registry (verified with
//! [`crate::registry::FoundingPin::Recovery`]), unwraps the practice key, and appends one
//! recovery-signed registry entry for itself together with the practice key wrapped for itself.
//! That uses up the recovery token; from then on it logs in as a normal admin device.

use serde::{Deserialize, Serialize};

use crate::{
    pairing::{PairingJoin, PairingOffer},
    recovery::RecoveryPublic,
    registry::{RegistryEntry, RegistryHead},
    BlobId, DeviceId, Envelope, PracticeId, WrappedKey,
};

/// URL paths. The `*_ROUTE` constants are route patterns in axum syntax.
pub mod paths {
    use crate::BlobId;

    /// `POST`: create a practice.
    pub const PRACTICES: &str = "/v1/practices";
    /// `POST`: get a login nonce.
    pub const AUTH_CHALLENGE: &str = "/v1/auth/challenge";
    /// `POST`: device login.
    pub const AUTH_LOGIN: &str = "/v1/auth/login";
    /// `POST`: recovery login.
    pub const AUTH_RECOVERY: &str = "/v1/auth/recovery";
    /// `GET` the chain, `POST` new entries.
    pub const REGISTRY: &str = "/v1/registry";
    /// `GET`: this device's wrapped practice keys.
    pub const KEYS: &str = "/v1/keys";
    /// `POST`: open a pairing mailbox.
    pub const PAIRING: &str = "/v1/pairing";
    /// Route of `GET /v1/pairing/{ticket}`.
    pub const PAIRING_TICKET_ROUTE: &str = "/v1/pairing/{ticket}";
    /// Route of `POST /v1/pairing/{ticket}/join`.
    pub const PAIRING_JOIN_ROUTE: &str = "/v1/pairing/{ticket}/join";
    /// `POST` push, `GET` pull.
    pub const CHANGES: &str = "/v1/changes";
    /// `POST`: compact envelopes up to `up_to_seq` into admin-signed snapshot envelopes and drop unreferenced blobs.
    pub const COMPACT: &str = "/v1/compact";
    /// Route of `PUT` / `GET /v1/blobs/{id}`.
    pub const BLOB_ROUTE: &str = "/v1/blobs/{id}";
    /// `PUT`: register or rotate the practice's Ed25519 video-link public key.
    pub const MEET_KEY: &str = "/v1/meet-key";
    /// Route of `GET /v1/meet-key/{practice_id}`: public key for verifying meet v2 tokens.
    pub const MEET_KEY_GET_ROUTE: &str = "/v1/meet-key/{practice_id}";
    /// `GET`: list encrypted cloud auto-backups for this practice.
    pub const BACKUPS: &str = "/v1/backups";
    /// Route of `PUT` / `GET` / `DELETE /v1/backups/{date}`.
    pub const BACKUP_ROUTE: &str = "/v1/backups/{date}";
    /// `GET`: liveness.
    pub const HEALTH: &str = "/v1/health";

    /// Path of a pairing mailbox.
    pub fn pairing_ticket(ticket: &str) -> String {
        format!("{PAIRING}/{ticket}")
    }

    /// Path to join a pairing mailbox.
    pub fn pairing_join(ticket: &str) -> String {
        format!("{PAIRING}/{ticket}/join")
    }

    /// Path of a blob.
    pub fn blob(id: BlobId) -> String {
        format!("/v1/blobs/{id}")
    }

    /// Path to fetch a practice's video-link public key.
    pub fn meet_key(practice_id: crate::PracticeId) -> String {
        format!("{MEET_KEY}/{practice_id}")
    }

    /// Path of a daily encrypted cloud backup snapshot (`YYYY-MM-DD`).
    pub fn backup(date: &str) -> String {
        format!("{BACKUPS}/{date}")
    }
}

/// Lifetime of a bearer token in seconds.
pub const TOKEN_TTL_SECS: u64 = 15 * 60;
/// Lifetime of a login nonce in seconds.
pub const CHALLENGE_TTL_SECS: u64 = 2 * 60;
/// Lifetime of a pairing mailbox in seconds.
pub const PAIRING_TTL_SECS: u64 = 10 * 60;
/// Envelopes per pull when `limit` is not given.
pub const DEFAULT_PULL_LIMIT: u32 = 100;
/// Largest `limit` of a pull.
pub const MAX_PULL_LIMIT: u32 = 500;
/// Most envelopes in one push.
pub const MAX_PUSH_BATCHES: usize = 64;

/// An answer without content (`{}`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Empty {}

// ---- errors ----------------------------------------------------------------------------------

/// Machine-readable reason of an error answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The request is malformed or fails a check (bad signature, invalid registry entry …).
    BadRequest,
    /// No token, or it is unknown or expired: log in again.
    Unauthorized,
    /// The token does not allow this (e.g. a recovery token, a member device, a revoked device).
    Forbidden,
    /// No such practice, ticket or blob.
    NotFound,
    /// Exclusive push refused: the head moved (`head_seq` says where to). Also: the practice or
    /// blob exists already, the mailbox was joined already.
    Conflict,
    /// An envelope's `device_seq` is not the device's next one (`expected_device_seq` says it).
    Gap,
    /// The nonce or pairing ticket is no longer valid.
    Expired,
    /// A size limit was exceeded.
    TooLarge,
    /// Too many requests: try again later.
    RateLimited,
    /// Server-wide storage limit reached (HTTP 507).
    Quota,
    /// The server failed.
    Internal,
}

impl ErrorCode {
    /// The HTTP status that goes with the code.
    pub fn http_status(self) -> u16 {
        match self {
            ErrorCode::BadRequest => 400,
            ErrorCode::Unauthorized => 401,
            ErrorCode::Forbidden => 403,
            ErrorCode::NotFound => 404,
            ErrorCode::Conflict | ErrorCode::Gap => 409,
            ErrorCode::Expired => 410,
            ErrorCode::TooLarge => 413,
            ErrorCode::RateLimited => 429,
            ErrorCode::Quota => 507,
            ErrorCode::Internal => 500,
        }
    }
}

/// Request header with the app's [`crate::SCHEMA_VERSION`] (since 0.3; without it: [`SCHEMA_BEFORE_HEADER`]). Once a
/// device of a practice has sent a higher one, the server refuses the practice's devices with a lower one.
pub const SCHEMA_HEADER: &str = "x-easyprax-schema";
/// What apps without the header (0.2.x and older) understand.
pub const SCHEMA_BEFORE_HEADER: u32 = 2;
/// The message of that refusal ([`ErrorCode::BadRequest`]). German, because 0.2.x shows the server's message as it is.
pub const UPDATE_NEEDED: &str = "Ein anderes Gerät der Praxis verwendet schon eine neuere Version. Bitte easyPrax auf diesem Gerät aktualisieren; bis dahin wird es nicht synchronisiert. Ihre Änderungen bleiben auf dem Gerät und werden nach dem Update übertragen.";

/// Body of every error answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// The reason.
    pub code: ErrorCode,
    /// Text for logs (English, never shown to users, never contains secrets).
    pub message: String,
    /// With [`ErrorCode::Conflict`] on a push: the server's current head seq.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_seq: Option<u64>,
    /// With [`ErrorCode::Gap`]: the `device_seq` the server expects next from this device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_device_seq: Option<u64>,
}

impl ErrorBody {
    /// An error without extra data.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), head_seq: None, expected_device_seq: None }
    }

    /// The 409 of an exclusive push.
    pub fn conflict(head_seq: u64) -> Self {
        Self { head_seq: Some(head_seq), ..Self::new(ErrorCode::Conflict, "head moved") }
    }

    /// A push whose `device_seq` is not the next one.
    pub fn gap(expected_device_seq: u64) -> Self {
        Self {
            expected_device_seq: Some(expected_device_seq),
            ..Self::new(ErrorCode::Gap, "device_seq is not the next one")
        }
    }
}

// ---- practices -------------------------------------------------------------------------------

/// `POST /practices`: creates a practice.
///
/// Server: the id must be new ([`ErrorCode::Conflict`]);
/// [`crate::RegistryState::from_founding`] with [`crate::registry::FoundingPin::Unpinned`] must
/// accept `founding`; `wrapped_key` must be for and by the founding device and pass
/// [`WrappedKey::verify`]; `wrap_rk` must be [`crate::recovery::WRAP_RK_LEN`] bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePracticeRequest {
    /// The new practice's id, chosen by the client ([`PracticeId::new`]).
    pub practice_id: PracticeId,
    /// The founding registry entry ([`crate::Registry::founding`]).
    pub founding: RegistryEntry,
    /// The practice key wrapped by the founding device for itself.
    pub wrapped_key: WrappedKey,
    /// The practice key wrapped under the recovery key ([`crate::recovery::wrap_rk`]).
    #[serde(with = "crate::b64")]
    pub wrap_rk: Vec<u8>,
    /// One-time access code ([`crate::codes::new_access_code`]) on a server that requires one
    /// ([`ErrorCode::Forbidden`] when it is missing, unknown or used for another practice).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_code: Option<String>,
}

/// Answer to [`CreatePracticeRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePracticeResponse {
    /// The practice's id.
    pub practice_id: PracticeId,
}

// ---- auth ------------------------------------------------------------------------------------

/// `POST /auth/challenge`: asks for a login nonce.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChallengeRequest {
    /// For `POST /auth/login`.
    Device {
        /// The practice.
        practice_id: PracticeId,
        /// The device that will log in.
        device_id: DeviceId,
    },
    /// For `POST /auth/recovery`. The server finds the practice whose founding registry entry
    /// carries this key.
    Recovery {
        /// Public key derived from the recovery key.
        recovery_pub: RecoveryPublic,
    },
}

/// Answer to [`ChallengeRequest`]. The server remembers the nonce with what it was issued for
/// and accepts it once within `expires_in_secs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChallengeResponse {
    /// The practice (for a recovery challenge this is how the client learns it).
    pub practice_id: PracticeId,
    /// The nonce to sign.
    #[serde(with = "crate::b64")]
    pub nonce: [u8; crate::auth::NONCE_LEN],
    /// Seconds until the nonce expires ([`CHALLENGE_TTL_SECS`]).
    pub expires_in_secs: u64,
}

/// `POST /auth/login`: device login. Server: nonce issued for this practice and device and
/// unused; device active in the registry; [`crate::auth::verify_login`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
    /// The practice.
    pub practice_id: PracticeId,
    /// The device.
    pub device_id: DeviceId,
    /// The nonce from the challenge.
    #[serde(with = "crate::b64")]
    pub nonce: [u8; crate::auth::NONCE_LEN],
    /// [`crate::auth::sign_login`].
    #[serde(with = "crate::b64")]
    pub signature: [u8; 64],
}

/// Answer to [`LoginRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginResponse {
    /// Bearer token (random; the server stores only its hash).
    pub token: String,
    /// Seconds until the token expires ([`TOKEN_TTL_SECS`]).
    pub expires_in_secs: u64,
}

/// `POST /auth/recovery`: recovery login. Server: nonce issued for a recovery challenge of this
/// practice and unused; [`crate::recovery::verify_recovery_proof`] against
/// [`crate::RegistryState::recovery_public`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryLoginRequest {
    /// The practice (from the challenge answer).
    pub practice_id: PracticeId,
    /// The nonce from the challenge.
    #[serde(with = "crate::b64")]
    pub nonce: [u8; crate::auth::NONCE_LEN],
    /// [`crate::recovery::RecoveryAuthKey::proof`].
    #[serde(with = "crate::b64")]
    pub proof: [u8; 64],
}

/// Answer to [`RecoveryLoginRequest`]. The token is good only for `GET /registry` and for one
/// `POST /registry` that adds one recovery-signed device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryLoginResponse {
    /// Recovery token.
    pub token: String,
    /// Seconds until the token expires.
    pub expires_in_secs: u64,
    /// The newest practice key wrapped under the recovery key.
    #[serde(with = "crate::b64")]
    pub wrap_rk: Vec<u8>,
    /// The key-ring record with older epochs, if there was a rotation ([`crate::KeyRing::open`]).
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    pub key_ring: Option<Vec<u8>>,
}

// ---- registry and keys -----------------------------------------------------------------------

/// Answer of `GET /registry`: the whole chain from entry 0. Verify it with
/// [`crate::Registry::verify`] before using anything from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryResponse {
    /// The entries in chain order.
    pub entries: Vec<RegistryEntry>,
}

/// `POST /registry`: appends entries and stores what belongs to them, all or nothing.
///
/// Server, with a device token: the caller is an active admin; every entry passes
/// [`crate::RegistryState::apply`] ([`ErrorCode::Conflict`] with the current chain length in
/// `head_seq` when `seq` does not continue the chain: someone else appended first); every
/// wrapped key passes [`WrappedKey::verify`] with a signer that is an active admin after the
/// entries, for a recipient that is active after them; every added device gets a wrapped key.
/// A revoke deletes that device's tokens and wrapped keys. `pairing_ticket`, if given, marks
/// that mailbox [`PairingState::Completed`].
///
/// With a recovery token: exactly one entry, an add signed by the recovery key, and exactly one
/// wrapped key, made by and for that device. The token is used up.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryAppendRequest {
    /// New entries, continuing the chain.
    pub entries: Vec<RegistryEntry>,
    /// Practice keys wrapped for devices (new device at pairing; all remaining at a rotation).
    #[serde(default)]
    pub wrapped_keys: Vec<WrappedKey>,
    /// Rotation only: the new practice key wrapped under the recovery key (replaces the old).
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    pub wrap_rk: Option<Vec<u8>>,
    /// Rotation only: the new key-ring record ([`crate::KeyRing::seal`]; replaces the old).
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    pub key_ring: Option<Vec<u8>>,
    /// Pairing only: the ticket of the mailbox this append answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_ticket: Option<String>,
}

/// Answer to [`RegistryAppendRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryAppendResponse {
    /// The chain's newest entry after the append.
    pub head: RegistryHead,
}

/// Answer of `GET /keys`: what the calling device needs to get all practice keys.
/// Unwrap with [`crate::wrap::unwrap_pk_for_device`], then [`crate::KeyRing::open`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysResponse {
    /// The practice keys wrapped for this device, one per epoch since it joined.
    pub wrapped_keys: Vec<WrappedKey>,
    /// The key-ring record with older epochs, if there was a rotation.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    pub key_ring: Option<Vec<u8>>,
    /// The newest practice key wrapped under the recovery key (since 0.4, for offline backups).
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    pub wrap_rk: Option<Vec<u8>>,
}

/// Request of `PUT /v1/meet-key` and answer of `GET /v1/meet-key/{practice_id}`:
/// the practice's Ed25519 public key for checking v2 video-call links on meet.easyprax.at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetKey {
    /// Raw 32-byte Ed25519 verifying key.
    #[serde(with = "crate::b64")]
    pub public_key: [u8; 32],
}

// ---- pairing ---------------------------------------------------------------------------------

/// `POST /pairing`: an admin device opens a mailbox. Server: the ticket is well-formed
/// ([`crate::pairing::is_valid_ticket`]) and unused; `offer.practice_id` and `offer.admin` are
/// the caller's practice and registered keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingCreateRequest {
    /// [`crate::pairing::PairingSecret::ticket`].
    pub ticket: String,
    /// What the new device needs to know, authenticated with the pairing secret.
    pub offer: PairingOffer,
}

/// Answer to [`PairingCreateRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingCreateResponse {
    /// Seconds until the mailbox expires ([`PAIRING_TTL_SECS`]).
    pub expires_in_secs: u64,
}

/// Where a pairing stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingState {
    /// Waiting for the new device.
    Open,
    /// The new device has posted its keys; waiting for the admin to confirm.
    Joined,
    /// The admin has appended the registry entry: the new device can log in.
    Completed,
}

/// Answer of `GET /pairing/{ticket}`, polled by both devices. An unknown ticket is
/// [`ErrorCode::NotFound`], an expired one [`ErrorCode::Expired`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingStatusResponse {
    /// Where the pairing stands.
    pub state: PairingState,
    /// The admin's offer (check [`PairingOffer::verify`]).
    pub offer: PairingOffer,
    /// The new device's keys once it has joined (check [`PairingJoin::verify`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<PairingJoin>,
    /// Seconds until the mailbox expires.
    pub expires_in_secs: u64,
}

/// `POST /pairing/{ticket}/join`: the new device posts its keys. Accepted once per ticket
/// (then [`ErrorCode::Conflict`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingJoinRequest {
    /// The new device's keys, authenticated with the pairing secret.
    pub join: PairingJoin,
}

// ---- changes ---------------------------------------------------------------------------------

/// `POST /changes`: pushes envelopes, all or nothing.
///
/// Server, per envelope and in order: [`Envelope::device_id`] is the calling device;
/// [`Envelope::verify_signature`] with its registered keys (covers version and size);
/// [`Envelope::device_seq`] = the device's last + 1 (else [`ErrorCode::Gap`]). If `base_seq` is
/// given and the head is not equal to it: [`ErrorCode::Conflict`] with `head_seq`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRequest {
    /// Exclusive push: accept only if the practice's head seq is still this value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_seq: Option<u64>,
    /// The envelopes, in `device_seq` order (at most [`MAX_PUSH_BATCHES`]).
    pub batches: Vec<Envelope>,
}

/// Answer to [`PushRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushResponse {
    /// The server seq given to each envelope, in request order.
    pub seqs: Vec<u64>,
    /// The practice's head seq after the push.
    pub head_seq: u64,
}

/// Query of `GET /changes`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullQuery {
    /// Return envelopes with server seq greater than this (0 = from the start).
    #[serde(default)]
    pub after: u64,
    /// Most envelopes to return ([`DEFAULT_PULL_LIMIT`] if absent, at most [`MAX_PULL_LIMIT`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// An envelope with the seq the server gave it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequencedEnvelope {
    /// Server seq: 1, 2, 3 … per practice in arrival order.
    pub seq: u64,
    /// The envelope as pushed.
    pub envelope: Envelope,
}

/// Answer of `GET /changes`. The server may return fewer envelopes than `limit` (it caps the
/// answer's size); go by `has_more`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullResponse {
    /// Envelopes in server order, own ones included.
    pub batches: Vec<SequencedEnvelope>,
    /// The practice's head seq now.
    pub head_seq: u64,
    /// Whether there are envelopes after the last one returned.
    pub has_more: bool,
    /// Set when the server compacted history past the requested `after` seq: the first available
    /// server seq (an admin-signed snapshot starts here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacted_before: Option<u64>,
}

/// `POST /compact`: atomically replaces envelopes `<= up_to_seq` with admin-signed snapshot
/// envelopes and deletes any server blobs not listed in `keep_blobs` (GDPR Art. 17).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactRequest {
    /// Must equal the practice's current `head_seq` (else [`ErrorCode::Conflict`]).
    pub up_to_seq: u64,
    /// 1..=[`MAX_PUSH_BATCHES`] admin-signed envelopes carrying the compacted live state.
    pub snapshots: Vec<Envelope>,
    /// Blobs still referenced by live records; all other practice blobs are deleted.
    #[serde(default)]
    pub keep_blobs: Vec<BlobId>,
}

/// Answer to [`CompactRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactResponse {
    /// The practice's new `head_seq` after storing the snapshot envelopes.
    pub seq: u64,
    /// Number of old envelopes deleted from the server.
    pub dropped_envelopes: u64,
    /// Number of unreferenced blobs deleted from the server.
    pub dropped_blobs: u64,
}

// ---- blobs and health ------------------------------------------------------------------------

/// Answer of `PUT /blobs/{id}` (body: the bytes from [`crate::blob::encrypt_blob`]). Server:
/// [`crate::blob::check_stored_size`]; an existing id is [`ErrorCode::Conflict`] (blobs never
/// change).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobPutResponse {
    /// The blob.
    pub id: BlobId,
    /// Stored size in bytes.
    pub size: u64,
}

/// Answer of `GET /health`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    /// `"ok"`.
    pub status: String,
    /// [`crate::PROTOCOL_VERSION`] of the server.
    pub protocol: u32,
}

impl HealthResponse {
    /// The answer of a healthy server.
    pub fn ok() -> Self {
        Self { status: "ok".into(), protocol: crate::PROTOCOL_VERSION }
    }
}

/// Metadata of one encrypted cloud auto-backup snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupMeta {
    /// Calendar date `YYYY-MM-DD`.
    pub date: String,
    /// Size of the encrypted `.easyprax` file in bytes.
    pub size: u64,
    /// Unix timestamp (seconds) when uploaded.
    pub created_at: u64,
}

/// `GET /v1/backups`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupListResponse {
    /// Stored encrypted snapshots for this practice, newest first.
    pub backups: Vec<BackupMeta>,
}

/// `PUT /v1/backups/{date}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupPutResponse {
    /// Calendar date `YYYY-MM-DD` stored.
    pub date: String,
    /// Size in bytes stored.
    pub size: u64,
    /// Older dates pruned under GFS retention.
    #[serde(default)]
    pub pruned: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn error_codes_and_bodies() {
        let all = [
            (ErrorCode::BadRequest, "bad_request", 400),
            (ErrorCode::Unauthorized, "unauthorized", 401),
            (ErrorCode::Forbidden, "forbidden", 403),
            (ErrorCode::NotFound, "not_found", 404),
            (ErrorCode::Conflict, "conflict", 409),
            (ErrorCode::Gap, "gap", 409),
            (ErrorCode::Expired, "expired", 410),
            (ErrorCode::TooLarge, "too_large", 413),
            (ErrorCode::RateLimited, "rate_limited", 429),
            (ErrorCode::Quota, "quota", 507),
            (ErrorCode::Internal, "internal", 500),
        ];
        for (code, name, status) in all {
            assert_eq!(serde_json::to_value(code).unwrap(), json!(name));
            assert_eq!(code.http_status(), status);
        }
        assert_eq!(
            serde_json::to_value(ErrorBody::conflict(42)).unwrap(),
            json!({"code": "conflict", "message": "head moved", "head_seq": 42})
        );
        let gap: ErrorBody =
            serde_json::from_value(json!({"code": "gap", "message": "m", "expected_device_seq": 5})).unwrap();
        assert_eq!(gap, ErrorBody { message: "m".into(), ..ErrorBody::gap(5) });
        assert_eq!(
            serde_json::to_value(ErrorBody::new(ErrorCode::NotFound, "no such blob")).unwrap(),
            json!({"code": "not_found", "message": "no such blob"})
        );
    }

    #[test]
    fn json_shapes() {
        let practice_id = PracticeId::new();
        let device_id = DeviceId::new();
        let challenge = ChallengeRequest::Device { practice_id, device_id };
        assert_eq!(
            serde_json::to_value(&challenge).unwrap(),
            json!({"kind": "device", "practice_id": practice_id.to_string(), "device_id": device_id.to_string()})
        );
        let recovery = ChallengeRequest::Recovery { recovery_pub: RecoveryPublic([1; 32]) };
        let value = serde_json::to_value(&recovery).unwrap();
        assert_eq!(value["kind"], "recovery");
        assert_eq!(value["recovery_pub"], crate::b64::encode([1u8; 32]));
        assert_eq!(serde_json::from_value::<ChallengeRequest>(value).unwrap(), recovery);

        let nonce_json = json!({"practice_id": practice_id.to_string(), "nonce": crate::b64::encode([9u8; 32]), "expires_in_secs": 120});
        let parsed: ChallengeResponse = serde_json::from_value(nonce_json).unwrap();
        assert_eq!(parsed.nonce, [9; 32]);
        // A nonce of the wrong length is refused.
        let short = json!({"practice_id": practice_id.to_string(), "nonce": crate::b64::encode([9u8; 31]), "expires_in_secs": 120});
        assert!(serde_json::from_value::<ChallengeResponse>(short).is_err());

        // Optional fields may be absent.
        let push: PushRequest = serde_json::from_value(json!({"batches": []})).unwrap();
        assert_eq!(push.base_seq, None);
        assert_eq!(serde_json::to_value(&push).unwrap(), json!({"batches": []}));
        let append: RegistryAppendRequest = serde_json::from_value(json!({"entries": []})).unwrap();
        assert_eq!(append, RegistryAppendRequest::default());
        let keys: KeysResponse = serde_json::from_value(json!({"wrapped_keys": [], "key_ring": null})).unwrap();
        assert_eq!(keys.key_ring, None);
        let query: PullQuery = serde_json::from_value(json!({})).unwrap();
        assert_eq!(query, PullQuery { after: 0, limit: None });
        assert_eq!(serde_json::to_value(PairingState::Completed).unwrap(), json!("completed"));
        assert_eq!(serde_json::to_value(HealthResponse::ok()).unwrap(), json!({"status": "ok", "protocol": 1}));
        assert_eq!(serde_json::to_string(&Empty {}).unwrap(), "{}");

        let blob = BlobId::new();
        assert_eq!(paths::blob(blob), format!("/v1/blobs/{blob}"));
        assert_eq!(paths::pairing_join("abc"), "/v1/pairing/abc/join");
        assert_eq!(paths::pairing_ticket("abc"), "/v1/pairing/abc");
    }
}
