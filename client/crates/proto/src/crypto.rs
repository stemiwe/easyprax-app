//! Thin wrappers around the crypto crates, so every other module uses them the same way.

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::Error;

pub(crate) const NONCE_LEN: usize = 24;
pub(crate) const TAG_LEN: usize = 16;
pub(crate) const SIG_LEN: usize = 64;

/// Random bytes from the operating system. Panics if the OS has no randomness (never continue
/// with weak keys).
pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("operating system random number generator failed");
    out
}

/// SHA-256 over the concatenation of `parts`.
pub(crate) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// HKDF-SHA256 (no salt) with `info` = concatenation of the parts, 32 bytes out.
pub(crate) fn hkdf32(ikm: &[u8], info: &[&[u8]]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(None, ikm)
        .expand_multi_info(info, out.as_mut_slice())
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

/// HMAC-SHA256 over the concatenation of `parts`.
pub(crate) fn hmac256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC accepts keys of any length");
    for p in parts {
        mac.update(p);
    }
    mac.finalize().into_bytes().into()
}

/// Constant-time comparison.
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

/// XChaCha20-Poly1305 with a fresh random nonce. Returns (nonce, ciphertext ‖ tag).
pub(crate) fn aead_seal(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> ([u8; NONCE_LEN], Vec<u8>) {
    let nonce: [u8; NONCE_LEN] = random();
    let cipher = XChaCha20Poly1305::new(key.into());
    let ct = cipher
        .encrypt(&XNonce::from(nonce), Payload { msg: plaintext, aad })
        .expect("XChaCha20-Poly1305 encryption cannot fail for in-memory sizes");
    (nonce, ct)
}

/// Opens what [`aead_seal`] made.
pub(crate) fn aead_open(
    key: &[u8; 32],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(&XNonce::from(*nonce), Payload { msg: ciphertext, aad })
        .map(Zeroizing::new)
        .map_err(|_| Error::Decrypt)
}

/// The bytes that are actually signed: `domain ‖ SHA-256(domain ‖ parts…)`.
/// Callers make `parts` unambiguous (fixed lengths or length prefixes).
fn signed_message(domain: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut all: Vec<&[u8]> = Vec::with_capacity(parts.len() + 1);
    all.push(domain);
    all.extend_from_slice(parts);
    let mut msg = domain.to_vec();
    msg.extend_from_slice(&sha256(&all));
    msg
}

/// Ed25519 signature over [`signed_message`].
pub(crate) fn sign(key: &SigningKey, domain: &[u8], parts: &[&[u8]]) -> [u8; SIG_LEN] {
    key.sign(&signed_message(domain, parts)).to_bytes()
}

/// Strict Ed25519 verification of a signature made by [`sign`].
pub(crate) fn verify(
    public: &[u8; 32],
    domain: &[u8],
    parts: &[&[u8]],
    signature: &[u8; SIG_LEN],
) -> Result<(), Error> {
    let key = VerifyingKey::from_bytes(public).map_err(|_| Error::BadSignature)?;
    key.verify_strict(&signed_message(domain, parts), &Signature::from_bytes(signature))
        .map_err(|_| Error::BadSignature)
}

/// Length-prefixed padding: `len (u32 BE) ‖ data ‖ zeros`, so that the result plus `overhead`
/// bytes is the smallest power of two that is at least `min_total`.
pub(crate) fn pad(data: &[u8], overhead: usize, min_total: usize) -> Zeroizing<Vec<u8>> {
    let need = overhead + 4 + data.len();
    let total = need.max(min_total).next_power_of_two();
    let mut out = Zeroizing::new(Vec::with_capacity(total - overhead));
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    out.resize(total - overhead, 0);
    out
}

/// Removes the padding of [`pad`]; rejects a wrong length or non-zero padding bytes.
pub(crate) fn unpad(padded: &[u8]) -> Result<&[u8], Error> {
    if padded.len() < 4 {
        return Err(Error::Malformed("padding"));
    }
    let (len, rest) = padded.split_at(4);
    let len = u32::from_be_bytes(len.try_into().expect("4 bytes")) as usize;
    if len > rest.len() {
        return Err(Error::Malformed("padding"));
    }
    let (data, zeros) = rest.split_at(len);
    if zeros.iter().any(|b| *b != 0) {
        return Err(Error::Malformed("padding"));
    }
    Ok(data)
}
