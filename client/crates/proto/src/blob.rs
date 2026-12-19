//! Encrypted blobs (PDFs, client files).
//!
//! Each blob has its own random key. The [`BlobKey`] (id + key + size) travels inside a change,
//! so a blob is readable only by devices that can read that change. Stored form:
//! `nonce (24) ‖ XChaCha20-Poly1305(key, padded plaintext, aad = "easyprax blob v1" ‖ blob_id)`,
//! padded like envelopes so that the stored size is a power of two from 4 KiB up.

use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::{
    crypto::{self, NONCE_LEN, TAG_LEN},
    envelope::MIN_PADDED_BYTES,
    BlobId, Error,
};

const AAD_DOMAIN: &[u8] = b"easyprax blob v1";
const OVERHEAD: usize = NONCE_LEN + TAG_LEN;

/// Largest blob content in bytes (25 MiB).
pub const MAX_BLOB_PLAINTEXT_BYTES: usize = 25 * 1024 * 1024;
/// Largest stored (padded, encrypted) blob: the server's upload limit. 32 MiB, because a blob
/// over 16 MiB pads to the next power of two.
pub const MAX_BLOB_STORED_BYTES: usize = 32 * 1024 * 1024;

/// Reference to a blob and the key to read it. Put it into a field of a change (it serializes
/// as `{"id": …, "key": …, "size": …}`); never store it unencrypted.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct BlobKey {
    /// The blob's id on the server (`/v1/blobs/{id}`).
    #[zeroize(skip)]
    pub id: BlobId,
    #[serde(with = "crate::b64")]
    key: [u8; 32],
    /// Size of the content in bytes.
    #[zeroize(skip)]
    pub size: u64,
}

impl fmt::Debug for BlobKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BlobKey {{ id: {}, size: {}, key: <secret> }}", self.id, self.size)
    }
}

fn aad(id: BlobId) -> Vec<u8> {
    [AAD_DOMAIN, id.as_bytes()].concat()
}

/// Encrypts a blob under a new random key and id. Returns the key (for the change that
/// references the blob) and the bytes to upload. [`Error::TooLarge`] over
/// [`MAX_BLOB_PLAINTEXT_BYTES`].
pub fn encrypt_blob(plaintext: &[u8]) -> Result<(BlobKey, Vec<u8>), Error> {
    if plaintext.len() > MAX_BLOB_PLAINTEXT_BYTES {
        return Err(Error::TooLarge);
    }
    let key = BlobKey { id: BlobId::new(), key: crypto::random(), size: plaintext.len() as u64 };
    let padded = crypto::pad(plaintext, OVERHEAD, MIN_PADDED_BYTES);
    let (nonce, ct) = crypto::aead_seal(&key.key, &aad(key.id), &padded);
    let mut stored = Vec::with_capacity(NONCE_LEN + ct.len());
    stored.extend_from_slice(&nonce);
    stored.extend_from_slice(&ct);
    Ok((key, stored))
}

/// Decrypts a downloaded blob. [`Error::Decrypt`] for a wrong key, another blob's bytes or any
/// alteration.
pub fn decrypt_blob(key: &BlobKey, stored: &[u8]) -> Result<Vec<u8>, Error> {
    if stored.len() > MAX_BLOB_STORED_BYTES {
        return Err(Error::TooLarge);
    }
    if stored.len() < MIN_PADDED_BYTES || !stored.len().is_power_of_two() {
        return Err(Error::Malformed("blob"));
    }
    let (nonce, ct) = stored.split_at(NONCE_LEN);
    let nonce: [u8; NONCE_LEN] = nonce.try_into().expect("24 bytes");
    let padded = crypto::aead_open(&key.key, &nonce, &aad(key.id), ct)?;
    let plain = crypto::unpad(&padded)?;
    if plain.len() as u64 != key.size {
        return Err(Error::Malformed("blob size"));
    }
    Ok(plain.to_vec())
}

/// Server-side check of an uploaded blob: allowed sizes only (it cannot check more).
pub fn check_stored_size(len: usize) -> Result<(), Error> {
    if len > MAX_BLOB_STORED_BYTES {
        return Err(Error::TooLarge);
    }
    if len < MIN_PADDED_BYTES || !len.is_power_of_two() {
        return Err(Error::Malformed("blob"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_padding() {
        for size in [0usize, 1, 4000, 4052, 4053, 4096, 10_000, 100_000, 1_000_000] {
            let plain: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let (key, stored) = encrypt_blob(&plain).unwrap();
            assert!(stored.len().is_power_of_two() && stored.len() >= 4096, "{size} -> {}", stored.len());
            assert!(stored.len() >= size + OVERHEAD + 4 && (stored.len() == 4096 || stored.len() < 2 * (size + OVERHEAD + 4)));
            check_stored_size(stored.len()).unwrap();
            assert_eq!(key.size, size as u64);
            assert_eq!(decrypt_blob(&key, &stored).unwrap(), plain);
        }
        assert_eq!(encrypt_blob(&[1u8; 4052]).unwrap().1.len(), 4096);
        assert_eq!(encrypt_blob(&[1u8; 4053]).unwrap().1.len(), 8192);
    }

    #[test]
    fn tampering_and_wrong_keys_fail() {
        let plain = b"%PDF-1.7 invoice".to_vec();
        let (key, stored) = encrypt_blob(&plain).unwrap();
        for i in [0, 23, 24, 100, stored.len() - 1] {
            let mut t = stored.clone();
            t[i] ^= 1;
            assert_eq!(decrypt_blob(&key, &t).unwrap_err(), Error::Decrypt, "byte {i}");
        }
        // Another blob's key, and the right key under another blob id (server swaps blobs).
        let (other_key, other_stored) = encrypt_blob(&plain).unwrap();
        assert_eq!(decrypt_blob(&other_key, &stored).unwrap_err(), Error::Decrypt);
        let mut swapped = key.clone();
        swapped.id = other_key.id;
        assert_eq!(decrypt_blob(&swapped, &stored).unwrap_err(), Error::Decrypt);
        assert_ne!(stored, other_stored);
        assert!(matches!(decrypt_blob(&key, &stored[..stored.len() - 1]), Err(Error::Malformed(_))));
        assert!(matches!(decrypt_blob(&key, &[]), Err(Error::Malformed(_))));
        let mut wrong_size = key.clone();
        wrong_size.size += 1;
        assert!(matches!(decrypt_blob(&wrong_size, &stored), Err(Error::Malformed(_))));
    }

    #[test]
    fn limits() {
        assert_eq!(encrypt_blob(&vec![0u8; MAX_BLOB_PLAINTEXT_BYTES + 1]).unwrap_err(), Error::TooLarge);
        let (key, stored) = encrypt_blob(&vec![7u8; MAX_BLOB_PLAINTEXT_BYTES]).unwrap();
        assert_eq!(stored.len(), MAX_BLOB_STORED_BYTES);
        assert_eq!(decrypt_blob(&key, &stored).unwrap().len(), MAX_BLOB_PLAINTEXT_BYTES);
        assert_eq!(check_stored_size(MAX_BLOB_STORED_BYTES * 2).unwrap_err(), Error::TooLarge);
        assert!(check_stored_size(5000).is_err());
    }

    #[test]
    fn blob_key_travels_in_a_change_field() {
        let (key, _) = encrypt_blob(b"x").unwrap();
        let value = serde_json::to_value(&key).unwrap();
        assert!(value["id"].is_string() && value["key"].is_string() && value["size"] == 1);
        let back: BlobKey = serde_json::from_value(value).unwrap();
        assert_eq!(back, key);
        assert!(!format!("{key:?}").contains(&crate::b64::encode(key.key)));
    }
}
