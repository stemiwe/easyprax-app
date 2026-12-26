//! Per-practice Ed25519 video-link signing (v2 tokens for `meet.easyprax.at`, Stefan 2026-12-09).
//!
//! Token format: `<practice_id>.<room>.<role>.<exp>.<sig>`
//! - `practice_id`: hyphenated lowercase UUID of the practice
//! - `room`: 16–64 base64url chars (16 random bytes = 22 chars)
//! - `role`: `"t"` (therapist) or `"c"` (client)
//! - `exp`: Unix timestamp in seconds
//! - `sig`: 86-char base64url (no padding) Ed25519 signature over `"easyprax-meet-v2:<practice_id>.<room>.<role>.<exp>"`
//!
//! The private signing key is synced end-to-end encrypted inside the practice record and never
//! leaves the practice's devices. Only its 32-byte public half is registered on the sync server,
//! where the meet server reads it to verify v2 tokens.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

use crate::{b64, crypto, Error, PracticeId};

/// Domain prefix signed in v2 meet tokens (matches `meet/linktoken.py`).
pub const MEET_V2_PREFIX: &str = "easyprax-meet-v2:";

/// A practice's Ed25519 signing key for video-call links. Wiped on drop.
pub struct MeetSigningKey(SigningKey);

impl MeetSigningKey {
    /// Generates a fresh random key pair.
    pub fn generate() -> Self {
        Self(SigningKey::from_bytes(&crypto::random::<32>()))
    }

    /// Loads from a 32-byte Ed25519 seed.
    pub fn from_bytes(seed: &[u8; 32]) -> Self {
        Self(SigningKey::from_bytes(seed))
    }

    /// The 32-byte seed, for storage inside the encrypted practice record.
    pub fn to_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.0.to_bytes())
    }

    /// The 32-byte Ed25519 verifying key, registered on the sync server.
    pub fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    /// Signs a v2 room token: `<practice>.<room>.<role>.<exp>.<sig>`.
    pub fn sign_v2(&self, practice_id: PracticeId, room: &str, role: char, exp_secs: u64) -> Result<String, Error> {
        if !matches!(role, 't' | 'c') || !valid_room(room) {
            return Err(Error::Malformed("meet token"));
        }
        let body = format!("{practice_id}.{room}.{role}.{exp_secs}");
        let msg = format!("{MEET_V2_PREFIX}{body}");
        let sig = self.0.sign(msg.as_bytes()).to_bytes();
        Ok(format!("{body}.{}", b64::encode(sig)))
    }
}

/// Checks a room identifier (16–64 URL-safe characters).
pub fn valid_room(room: &str) -> bool {
    (16..=64).contains(&room.len())
        && room.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Generates a random 16-byte room identifier (22 base64url chars, matching Django's `token_urlsafe(16)`).
pub fn new_room_id() -> String {
    b64::encode(crypto::random::<16>())
}

/// Verifies a v2 token against `public_key` at Unix time `now_secs`.
/// Returns `(practice_id, room, role)` when valid and unexpired.
pub fn verify_v2(token: &str, public_key: &[u8; 32], now_secs: u64) -> Option<(PracticeId, String, char)> {
    let mut parts = token.split('.');
    let practice_str = parts.next()?;
    let room = parts.next()?;
    let role_str = parts.next()?;
    let exp_str = parts.next()?;
    let sig_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let practice_id: PracticeId = practice_str.parse().ok()?;
    if !valid_room(room) || sig_str.len() != 86 {
        return None;
    }
    let role = match role_str {
        "t" => 't',
        "c" => 'c',
        _ => return None,
    };
    let exp: u64 = exp_str.parse().ok()?;
    if exp < now_secs {
        return None;
    }
    let sig_bytes: [u8; 64] = b64::decode(sig_str).ok()?.try_into().ok()?;
    let key = VerifyingKey::from_bytes(public_key).ok()?;
    let msg = format!("{MEET_V2_PREFIX}{practice_str}.{room}.{role_str}.{exp_str}");
    key.verify_strict(msg.as_bytes(), &Signature::from_bytes(&sig_bytes)).ok()?;
    Some((practice_id, room.to_string(), role))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v2_token_round_trip_and_checks() {
        let key = MeetSigningKey::generate();
        let pid = PracticeId::new();
        let room = new_room_id();
        assert_eq!(room.len(), 22);
        let tok = key.sign_v2(pid, &room, 't', 2_000_000_000).unwrap();
        let parts: Vec<&str> = tok.split('.').collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[4].len(), 86);
        assert_eq!(verify_v2(&tok, &key.public_key(), 1_900_000_000), Some((pid, room.clone(), 't')));
        // Expired
        assert_eq!(verify_v2(&tok, &key.public_key(), 2_000_000_001), None);
        // Wrong key (e.g. rotated)
        assert_eq!(verify_v2(&tok, &MeetSigningKey::generate().public_key(), 1_900_000_000), None);
        // Role tampering
        assert_eq!(verify_v2(&tok.replace(".t.", ".c."), &key.public_key(), 1_900_000_000), None);
        // Reload from bytes
        let restored = MeetSigningKey::from_bytes(&key.to_bytes());
        assert_eq!(restored.public_key(), key.public_key());
    }
}
