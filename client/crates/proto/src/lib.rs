//! easyPrax 2 protocol crate: everything the client core and the sync server share.
//!
//! No I/O, no async, no OS-specific code. See `docs/e2e-design.md`.
//!
//! | Module | Content |
//! |---|---|
//! | [`ids`] | `PracticeId`, `DeviceId`, `RecordId`, `BlobId` |
//! | [`hlc`] | hybrid logical clock |
//! | [`keys`] | `PracticeKey`, `DeviceKeys`, `DevicePublic`, `RecoveryKey` |
//! | [`codes`] | Crockford Base32 text codes (recovery key, pairing code) |
//! | [`recovery`] | `wrap_rk` / `unwrap_rk`, recovery login proof |
//! | [`wrap`] | practice key wrapped per device (HPKE) |
//! | [`keyring`] | all epochs of the practice key |
//! | [`change`] | `Change`, `ChangeBatch`, batch splitting |
//! | [`envelope`] | encrypted, signed change batch |
//! | [`blob`] | encrypted files |
//! | [`registry`] | signed device registry chain |
//! | [`auth`] | device login signature |
//! | [`pairing`] | pairing secret, ticket, offer, join, check number |
//! | [`api`] | JSON request / response types of the sync server |
//! | [`b64`] | base64url helpers used by all wire types |
//!
//! Conventions: binary fields are base64url without padding in JSON; ids are hyphenated lowercase
//! UUID strings; every signature and MAC covers a domain string, so a value made for one purpose
//! is never valid for another.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod api;
pub mod auth;
pub mod b64;
pub mod backup;
pub mod blob;
pub mod change;
pub mod codes;
mod crypto;
pub mod envelope;
mod error;
pub mod hlc;
pub mod ids;
pub mod keyring;
pub mod keys;
pub mod meet;
pub mod pairing;
pub mod recovery;
pub mod registry;
pub mod wrap;

/// SHA-256 digest of a byte slice (used to commit `wrap_rk` and `key_ring` hashes in the registry).
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    crypto::sha256(&[bytes])
}

pub use change::{Change, ChangeBatch, Op};
pub use codes::CodeError;
pub use envelope::Envelope;
pub use error::Error;
pub use hlc::Hlc;
pub use ids::{BlobId, DeviceId, PracticeId, RecordId};
pub use keyring::KeyRing;
pub use keys::{DeviceKeys, DevicePublic, PracticeKey, RecoveryKey};
pub use registry::{Registry, RegistryEntry, RegistryError, RegistryState, Role};
pub use wrap::WrappedKey;

/// Highest version of the record schema this app understands; every [`Change`] carries the version it needs.
/// 1: everything up to 0.1.3-rc.3. 2: an invoice that came in by an import may be overwritten by a later import
/// (changes marked `reimport`); older apps park such changes until they are updated. 3 (app 0.3): revisions of a final
/// invoice, anonymised invoices and destroyed clients (changes marked `revision`, `anonymized`, `destroyed`).
pub const SCHEMA_VERSION: u32 = 3;
/// Version of the sync protocol (API and envelope format together).
pub const PROTOCOL_VERSION: u32 = 1;
/// Value of the `v` field of an [`Envelope`].
pub const ENVELOPE_VERSION: u8 = 1;
/// First epoch of a practice key.
pub const FIRST_EPOCH: u32 = 1;
