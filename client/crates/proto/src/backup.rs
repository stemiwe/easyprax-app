//! Encrypted local backup file (`.easyprax`, design §4, plan §1).
//!
//! Format: 8-byte magic `b"EPRXBK\x00\x01"` followed by CBOR of [`BackupFile`].
//! The payload (zstd-compressed) is encrypted with XChaCha20-Poly1305 using a key derived from
//! the practice's current [`PracticeKey`]; `wrap_rk` inside the file lets the printed
//! [`RecoveryKey`] unwrap that practice key offline without any server.

use std::io::Read;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    crypto::{self, NONCE_LEN},
    recovery, Error, KeyRing, PracticeId, PracticeKey, RecoveryKey,
};

const MAGIC: &[u8; 8] = b"EPRXBK\x00\x01";
const DOMAIN: &[u8] = b"easyprax backup v1";
const ZSTD_LEVEL: i32 = 3;
/// Cap on decompressed backup payload (512 MiB, zip-bomb guard).
pub const MAX_BACKUP_PAYLOAD_BYTES: usize = 512 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct BackupFile {
    practice_id: PracticeId,
    created_at: String,
    #[serde(with = "serde_bytes_vec")]
    wrap_rk: Vec<u8>,
    #[serde(with = "serde_bytes_vec")]
    key_ring: Vec<u8>,
    #[serde(with = "serde_bytes_nonce")]
    nonce: [u8; NONCE_LEN],
    #[serde(with = "serde_bytes_vec")]
    ciphertext: Vec<u8>,
}

mod serde_bytes_vec {
    use serde::{Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(v)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        // Accept CBOR byte strings or sequences of u8.
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("byte string")
            }
            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                Ok(v.to_vec())
            }
            fn visit_byte_buf<E: serde::de::Error>(self, v: Vec<u8>) -> Result<Self::Value, E> {
                Ok(v)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(b) = seq.next_element()? {
                    out.push(b);
                }
                Ok(out)
            }
        }
        d.deserialize_any(V)
    }
}

mod serde_bytes_nonce {
    use super::NONCE_LEN;
    use serde::{Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[u8; NONCE_LEN], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(v)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; NONCE_LEN], D::Error> {
        let bytes = super::serde_bytes_vec::deserialize(d)?;
        bytes.try_into().map_err(|_| serde::de::Error::custom("nonce length"))
    }
}

/// Decrypted result of [`open_backup`].
pub struct OpenedBackup {
    /// Practice id of the backed-up vault.
    pub practice_id: PracticeId,
    /// ISO 8601 UTC timestamp when the backup was created.
    pub created_at: String,
    /// Full key ring (current epoch and any older epochs).
    pub ring: KeyRing,
    /// `wrap_rk` blob from the backup (kept so the restored device can create new backups offline).
    pub wrap_rk: Vec<u8>,
    /// Decrypted, decompressed payload bytes.
    pub payload: Zeroizing<Vec<u8>>,
}

fn backup_key(pk: &PracticeKey, practice_id: PracticeId) -> Zeroizing<[u8; 32]> {
    crypto::hkdf32(pk.expose(), &[DOMAIN, practice_id.as_bytes(), &pk.epoch().to_be_bytes()])
}

fn backup_aad(practice_id: PracticeId, epoch: u32, created_at: &str, wrap_rk: &[u8], key_ring: &[u8]) -> [u8; 32] {
    crypto::sha256(&[
        DOMAIN,
        practice_id.as_bytes(),
        &epoch.to_be_bytes(),
        created_at.as_bytes(),
        wrap_rk,
        key_ring,
    ])
}

/// Seals a backup payload (arbitrary bytes, compressed with zstd) into a `.easyprax` file.
pub fn seal_backup(
    practice_id: PracticeId,
    created_at: String,
    ring: &KeyRing,
    wrap_rk: Vec<u8>,
    payload: &[u8],
) -> Result<Vec<u8>, Error> {
    if wrap_rk.len() != recovery::WRAP_RK_LEN || wrap_rk.len() < 5 || wrap_rk[0] != 1 {
        return Err(Error::Malformed("wrap_rk"));
    }
    let pk = ring.current();
    let wrap_epoch = u32::from_be_bytes([wrap_rk[1], wrap_rk[2], wrap_rk[3], wrap_rk[4]]);
    if wrap_epoch != pk.epoch() {
        return Err(Error::Malformed("wrap_rk"));
    }
    let key_ring = ring.seal(practice_id);
    let compressed = Zeroizing::new(
        zstd::bulk::compress(payload, ZSTD_LEVEL).map_err(|_| Error::Malformed("compression"))?,
    );
    let key = backup_key(pk, practice_id);
    let aad = backup_aad(practice_id, pk.epoch(), &created_at, &wrap_rk, &key_ring);
    let (nonce, ciphertext) = crypto::aead_seal(&key, &aad, &compressed);
    let file = BackupFile { practice_id, created_at, wrap_rk, key_ring, nonce, ciphertext };
    let mut out = Vec::from(MAGIC.as_slice());
    ciborium::into_writer(&file, &mut out).map_err(|_| Error::Malformed("backup"))?;
    Ok(out)
}

/// Opens a `.easyprax` backup file using the printed [`RecoveryKey`].
pub fn open_backup(rk: &RecoveryKey, bytes: &[u8]) -> Result<OpenedBackup, Error> {
    if bytes.len() < MAGIC.len() || &bytes[..6] != b"EPRXBK" {
        return Err(Error::Malformed("backup"));
    }
    if &bytes[6..8] != b"\x00\x01" {
        let ver = u16::from_be_bytes([bytes[6], bytes[7]]);
        return Err(Error::UnsupportedVersion(u32::from(ver)));
    }
    let file: BackupFile =
        ciborium::from_reader(&bytes[MAGIC.len()..]).map_err(|_| Error::Malformed("backup"))?;
    let pk = recovery::unwrap_rk(rk, file.practice_id, &file.wrap_rk)?;
    let ring = KeyRing::open(pk.clone(), file.practice_id, &file.key_ring)?;
    let key = backup_key(&pk, file.practice_id);
    let aad = backup_aad(file.practice_id, pk.epoch(), &file.created_at, &file.wrap_rk, &file.key_ring);
    let compressed = crypto::aead_open(&key, &file.nonce, &aad, &file.ciphertext)?;
    let mut decoder = zstd::stream::read::Decoder::new(compressed.as_slice()).map_err(|_| Error::Malformed("compression"))?;
    decoder.window_log_max(23).map_err(|_| Error::Malformed("compression"))?;
    let mut payload = Zeroizing::new(Vec::new());
    decoder
        .take(MAX_BACKUP_PAYLOAD_BYTES as u64 + 1)
        .read_to_end(&mut payload)
        .map_err(|_| Error::Malformed("compression"))?;
    if payload.len() > MAX_BACKUP_PAYLOAD_BYTES {
        return Err(Error::TooLarge);
    }
    Ok(OpenedBackup {
        practice_id: file.practice_id,
        created_at: file.created_at,
        ring,
        wrap_rk: file.wrap_rk,
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_round_trip_and_tamper_rejection() {
        let practice = PracticeId::new();
        let rk = RecoveryKey::generate();
        let pk1 = PracticeKey::generate(1);
        let pk2 = PracticeKey::generate(2);
        let mut ring = KeyRing::new(pk1.clone());
        ring.insert(pk2.clone());
        let wrap = recovery::wrap_rk(&rk, practice, &pk2);
        let payload = b"sensible gesundheitsdaten \x00\xff";
        let sealed = seal_backup(practice, "2026-12-25T10:00:00Z".into(), &ring, wrap.clone(), payload).unwrap();
        assert!(!sealed.windows(8).any(|w| w == b"sensible"));

        let opened = open_backup(&rk, &sealed).unwrap();
        assert_eq!(opened.practice_id, practice);
        assert_eq!(opened.created_at, "2026-12-25T10:00:00Z");
        assert_eq!(opened.payload.as_slice(), payload);
        assert_eq!(opened.ring.current().epoch(), 2);
        assert_eq!(opened.ring.get(1).unwrap().expose(), pk1.expose());
        assert_eq!(opened.wrap_rk, wrap);

        // Wrong recovery key fails.
        assert_eq!(open_backup(&RecoveryKey::generate(), &sealed).err(), Some(Error::Decrypt));
        // Tampered byte fails.
        let mut bad = sealed.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(open_backup(&rk, &bad).is_err());
        // Bad magic / future version rejected.
        assert!(matches!(open_backup(&rk, b"not a backup"), Err(Error::Malformed(_))));
        let mut v2 = sealed;
        v2[7] = 2;
        assert_eq!(open_backup(&rk, &v2).err(), Some(Error::UnsupportedVersion(2)));

        // wrap_rk epoch mismatch or bad version is rejected by seal_backup.
        let stale_wrap = recovery::wrap_rk(&rk, practice, &pk1);
        assert_eq!(
            seal_backup(practice, "2026-12-25T10:00:00Z".into(), &ring, stale_wrap, payload).err(),
            Some(Error::Malformed("wrap_rk"))
        );
        let mut bad_ver = wrap;
        bad_ver[0] = 2;
        assert_eq!(
            seal_backup(practice, "2026-12-25T10:00:00Z".into(), &ring, bad_ver, payload).err(),
            Some(Error::Malformed("wrap_rk"))
        );
    }
}
