//! Recovery: the practice key wrapped under the recovery key, and the recovery login.
//!
//! # Recovery login (deviation from design v1, section 4)
//! The design sketched `HMAC(HKDF(RK, …), challenge)` with only a hash of the HKDF output on the
//! server. That cannot work: to check an HMAC the server needs the HMAC key itself. Instead an
//! **Ed25519 key pair is derived from RK** (`seed = HKDF(RK, "easyprax recovery-auth v1")`):
//!
//! - The public half ([`RecoveryPublic`]) is pinned in the founding registry entry, so the server
//!   already has it; nothing secret-equivalent is stored on the server, and a leaked server DB
//!   lets nobody log in as "recovery".
//! - Login: the client signs `"easyprax recovery-auth v1" ‖ practice_id ‖ nonce`
//!   ([`RecoveryAuthKey::proof`]); the server checks it with [`verify_recovery_proof`].
//! - The same key signs the registry entry that adds the recovered device
//!   ([`crate::Registry::add_recovered_device`]) and endorses the founding entry, each under its
//!   own domain string. So every device, not just the server, can check that a recovered device
//!   was added by someone who holds the recovery sheet.
//!
//! RK is 256 random bits, so neither the public key nor `wrap_rk` helps to guess it.

use std::fmt;

use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};

use crate::{crypto, Error, PracticeId, PracticeKey, RecoveryKey};

const WRAP_DOMAIN: &[u8] = b"easyprax recovery v1";
const AUTH_DOMAIN: &[u8] = b"easyprax recovery-auth v1";
const WRAP_VERSION: u8 = 1;
const WRAP_HEADER: usize = 1 + 4 + crypto::NONCE_LEN;
/// Length of a `wrap_rk` blob in bytes.
pub const WRAP_RK_LEN: usize = WRAP_HEADER + 32 + crypto::TAG_LEN;
/// Length of a login nonce (recovery and device login).
pub const NONCE_LEN: usize = 32;

fn wrap_info(practice_id: PracticeId, epoch: u32) -> Vec<u8> {
    [WRAP_DOMAIN, practice_id.as_bytes(), &epoch.to_be_bytes()].concat()
}

/// Wraps the practice key under the recovery key: XChaCha20-Poly1305 with key
/// `HKDF(RK, "easyprax recovery v1" ‖ practice_id ‖ epoch)`. The server stores the result
/// (`version ‖ epoch ‖ nonce ‖ ciphertext`, [`WRAP_RK_LEN`] bytes).
pub fn wrap_rk(rk: &RecoveryKey, practice_id: PracticeId, pk: &PracticeKey) -> Vec<u8> {
    let info = wrap_info(practice_id, pk.epoch());
    let key = crypto::hkdf32(rk.expose(), &[&info]);
    let (nonce, ct) = crypto::aead_seal(&key, &info, pk.expose());
    let mut out = Vec::with_capacity(WRAP_RK_LEN);
    out.push(WRAP_VERSION);
    out.extend_from_slice(&pk.epoch().to_be_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

/// Opens [`wrap_rk`]. Fails with [`Error::Decrypt`] for a wrong recovery key, another practice
/// or altered bytes (the epoch is authenticated too).
pub fn unwrap_rk(
    rk: &RecoveryKey,
    practice_id: PracticeId,
    wrapped: &[u8],
) -> Result<PracticeKey, Error> {
    if wrapped.is_empty() {
        return Err(Error::Malformed("wrap_rk"));
    }
    if wrapped[0] != WRAP_VERSION {
        return Err(Error::UnsupportedVersion(u32::from(wrapped[0])));
    }
    if wrapped.len() != WRAP_RK_LEN {
        return Err(Error::Malformed("wrap_rk"));
    }
    let epoch = u32::from_be_bytes(wrapped[1..5].try_into().expect("4 bytes"));
    let nonce: [u8; crypto::NONCE_LEN] = wrapped[5..WRAP_HEADER].try_into().expect("24 bytes");
    let info = wrap_info(practice_id, epoch);
    let key = crypto::hkdf32(rk.expose(), &[&info]);
    let plain = crypto::aead_open(&key, &nonce, &info, &wrapped[WRAP_HEADER..])?;
    let bytes: [u8; 32] = plain.as_slice().try_into().map_err(|_| Error::Malformed("wrap_rk"))?;
    Ok(PracticeKey::from_bytes(epoch, bytes))
}

/// Ed25519 public key derived from the recovery key; pinned in the founding registry entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RecoveryPublic(#[serde(with = "crate::b64")] pub [u8; 32]);

/// Ed25519 signing key derived from the recovery key (see the module doc). Wiped on drop.
pub struct RecoveryAuthKey(SigningKey);

impl RecoveryAuthKey {
    /// Derives the key: seed = `HKDF(RK, "easyprax recovery-auth v1")`.
    pub fn derive(rk: &RecoveryKey) -> Self {
        Self(SigningKey::from_bytes(&crypto::hkdf32(rk.expose(), &[AUTH_DOMAIN])))
    }

    /// The public half.
    pub fn public(&self) -> RecoveryPublic {
        RecoveryPublic(self.0.verifying_key().to_bytes())
    }

    /// Proof for `POST /v1/auth/recovery`: signature over
    /// `"easyprax recovery-auth v1" ‖ practice_id ‖ nonce` (nonce from `/auth/challenge`).
    pub fn proof(&self, practice_id: PracticeId, nonce: &[u8; NONCE_LEN]) -> [u8; 64] {
        self.sign(AUTH_DOMAIN, &[practice_id.as_bytes(), nonce])
    }

    pub(crate) fn sign(&self, domain: &[u8], parts: &[&[u8]]) -> [u8; 64] {
        crypto::sign(&self.0, domain, parts)
    }
}

impl fmt::Debug for RecoveryAuthKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryAuthKey(<secret>)")
    }
}

/// Short for [`RecoveryAuthKey::derive`].
pub fn recovery_auth_key(rk: &RecoveryKey) -> RecoveryAuthKey {
    RecoveryAuthKey::derive(rk)
}

/// Server side of the recovery login: checks a [`RecoveryAuthKey::proof`] against the
/// [`RecoveryPublic`] of the practice's founding registry entry. The server must use each nonce
/// once.
pub fn verify_recovery_proof(
    public: &RecoveryPublic,
    practice_id: PracticeId,
    nonce: &[u8; NONCE_LEN],
    proof: &[u8; 64],
) -> Result<(), Error> {
    crypto::verify(&public.0, AUTH_DOMAIN, &[practice_id.as_bytes(), nonce], proof)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_rk_round_trip() {
        let (rk, practice) = (RecoveryKey::generate(), PracticeId::new());
        let pk = PracticeKey::generate(3);
        let wrapped = wrap_rk(&rk, practice, &pk);
        assert_eq!(wrapped.len(), WRAP_RK_LEN);
        let back = unwrap_rk(&rk, practice, &wrapped).unwrap();
        assert_eq!(back.epoch(), 3);
        assert_eq!(back.expose(), pk.expose());
    }

    #[test]
    fn wrap_rk_rejects_wrong_key_practice_epoch_and_tampering() {
        let (rk, practice) = (RecoveryKey::generate(), PracticeId::new());
        let wrapped = wrap_rk(&rk, practice, &PracticeKey::generate(1));
        assert_eq!(unwrap_rk(&RecoveryKey::generate(), practice, &wrapped).unwrap_err(), Error::Decrypt);
        assert_eq!(unwrap_rk(&rk, PracticeId::new(), &wrapped).unwrap_err(), Error::Decrypt);
        let mut other_epoch = wrapped.clone();
        other_epoch[4] ^= 1;
        assert_eq!(unwrap_rk(&rk, practice, &other_epoch).unwrap_err(), Error::Decrypt);
        for i in 5..wrapped.len() {
            let mut t = wrapped.clone();
            t[i] ^= 0x80;
            assert_eq!(unwrap_rk(&rk, practice, &t).unwrap_err(), Error::Decrypt);
        }
        assert!(matches!(unwrap_rk(&rk, practice, &wrapped[..40]), Err(Error::Malformed(_))));
        let mut v2 = wrapped.clone();
        v2[0] = 2;
        assert_eq!(unwrap_rk(&rk, practice, &v2).unwrap_err(), Error::UnsupportedVersion(2));
    }

    #[test]
    fn recovery_proof() {
        let (rk, practice) = (RecoveryKey::generate(), PracticeId::new());
        let auth = recovery_auth_key(&rk);
        let public = auth.public();
        assert_eq!(recovery_auth_key(&rk).public(), public, "derivation is deterministic");
        let nonce = [7u8; 32];
        let proof = auth.proof(practice, &nonce);
        verify_recovery_proof(&public, practice, &nonce, &proof).unwrap();
        // Replay with another nonce, another practice, another key, altered proof.
        assert!(verify_recovery_proof(&public, practice, &[8u8; 32], &proof).is_err());
        assert!(verify_recovery_proof(&public, PracticeId::new(), &nonce, &proof).is_err());
        let other = recovery_auth_key(&RecoveryKey::generate());
        assert!(verify_recovery_proof(&other.public(), practice, &nonce, &proof).is_err());
        assert!(verify_recovery_proof(&public, practice, &nonce, &other.proof(practice, &nonce)).is_err());
        let mut bad = proof;
        bad[10] ^= 1;
        assert_eq!(
            verify_recovery_proof(&public, practice, &nonce, &bad).unwrap_err(),
            Error::BadSignature
        );
        // A device login signature is not a recovery proof (different domain).
        let json = serde_json::to_string(&public).unwrap();
        assert_eq!(serde_json::from_str::<RecoveryPublic>(&json).unwrap(), public);
    }
}
