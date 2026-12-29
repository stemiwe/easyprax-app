//! The envelope: one encrypted, signed batch of changes as the server stores it.
//!
//! ```text
//! batch → CBOR → zstd → pad → XChaCha20-Poly1305(PK_epoch, random nonce,
//!     aad = "easyprax change v1" ‖ practice_id ‖ device_id ‖ device_seq ‖ epoch)
//! signature = Ed25519(device, "easyprax change-sig v1" ‖ SHA-256(domain ‖ practice_id ‖ header ‖ ciphertext))
//! ```
//!
//! Binary form ([`Envelope::to_bytes`], what the server should store and count):
//! `v (1) ‖ epoch (4) ‖ device_id (16) ‖ device_seq (8) ‖ nonce (24) ‖ ciphertext ‖ signature (64)`,
//! integers big-endian. The plaintext is padded so that this form is always a power of two,
//! at least 4 KiB and at most [`MAX_ENVELOPE_BYTES`]. The JSON form carries the same fields with
//! base64url for the binary ones.
//!
//! What each side checks:
//! - **Server** (cannot decrypt): [`Envelope::verify_signature`] with the registry's keys of the
//!   logged-in device, the device is active, `device_seq` = that device's last + 1.
//! - **Client**: [`open`] with the sender's keys from the verified registry (active or revoked:
//!   history of a revoked device stays valid), then `device_seq` continuity per device.

use std::io::Read;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    change::{ChangeBatch, MAX_BATCH_BYTES},
    crypto::{self, NONCE_LEN, SIG_LEN, TAG_LEN},
    DeviceId, DeviceKeys, DevicePublic, Error, KeyRing, PracticeId, PracticeKey, ENVELOPE_VERSION,
};

const AAD_DOMAIN: &[u8] = b"easyprax change v1";
const SIG_DOMAIN: &[u8] = b"easyprax change-sig v1";
const HEADER_LEN: usize = 1 + 4 + 16 + 8 + NONCE_LEN;
/// Bytes of the binary form that are not padded plaintext.
const OVERHEAD: usize = HEADER_LEN + TAG_LEN + SIG_LEN;
const ZSTD_LEVEL: i32 = 3;

/// Smallest binary size of an envelope or blob (padding floor).
pub const MIN_PADDED_BYTES: usize = 4096;
/// Largest binary size of an envelope: fits any batch of [`MAX_BATCH_BYTES`].
pub const MAX_ENVELOPE_BYTES: usize = 2 * 1024 * 1024;

/// One encrypted, signed change batch. Made by [`seal`], read by [`open`]; fields cannot be
/// changed from outside.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    v: u8,
    epoch: u32,
    device_id: DeviceId,
    device_seq: u64,
    #[serde(with = "crate::b64")]
    nonce: [u8; NONCE_LEN],
    #[serde(with = "crate::b64")]
    ciphertext: Vec<u8>,
    #[serde(with = "crate::b64")]
    signature: [u8; SIG_LEN],
}

impl Envelope {
    /// Format version ([`ENVELOPE_VERSION`]).
    pub fn version(&self) -> u8 {
        self.v
    }

    /// Epoch of the practice key it is encrypted with.
    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The device that says it made it (proven only by [`Envelope::verify_signature`]).
    pub fn device_id(&self) -> DeviceId {
        self.device_id
    }

    /// The sender's sequence number: 1, 2, 3 … per device without gaps.
    pub fn device_seq(&self) -> u64 {
        self.device_seq
    }

    /// Size of the binary form in bytes (a power of two for every envelope made by [`seal`]).
    pub fn stored_size(&self) -> usize {
        HEADER_LEN + self.ciphertext.len() + SIG_LEN
    }

    fn header(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        h[0] = self.v;
        h[1..5].copy_from_slice(&self.epoch.to_be_bytes());
        h[5..21].copy_from_slice(self.device_id.as_bytes());
        h[21..29].copy_from_slice(&self.device_seq.to_be_bytes());
        h[29..].copy_from_slice(&self.nonce);
        h
    }

    /// The binary form (see the module doc).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.stored_size());
        out.extend_from_slice(&self.header());
        out.extend_from_slice(&self.ciphertext);
        out.extend_from_slice(&self.signature);
        out
    }

    /// Parses the binary form. Checks only the structure; call [`Envelope::verify_signature`] or
    /// [`open`] next.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_ENVELOPE_BYTES {
            return Err(Error::TooLarge);
        }
        if bytes.len() < OVERHEAD {
            return Err(Error::Malformed("envelope"));
        }
        let (header, rest) = bytes.split_at(HEADER_LEN);
        let (ciphertext, signature) = rest.split_at(rest.len() - SIG_LEN);
        Ok(Self {
            v: header[0],
            epoch: u32::from_be_bytes(header[1..5].try_into().expect("4 bytes")),
            device_id: DeviceId::from_bytes(header[5..21].try_into().expect("16 bytes")),
            device_seq: u64::from_be_bytes(header[21..29].try_into().expect("8 bytes")),
            nonce: header[29..].try_into().expect("24 bytes"),
            ciphertext: ciphertext.to_vec(),
            signature: signature.try_into().expect("64 bytes"),
        })
    }

    fn signed_hash(&self, practice_id: PracticeId) -> [u8; 32] {
        crypto::sha256(&[SIG_DOMAIN, practice_id.as_bytes(), &self.header(), &self.ciphertext])
    }

    /// Checks everything that can be checked without the practice key: version, size (a power
    /// of two within the limits), that `sender` is the device named in the envelope, and its
    /// signature over the whole envelope and the practice id. The caller supplies `sender` from
    /// the registry and checks that the device is allowed to write and that
    /// [`Envelope::device_seq`] is the next one.
    pub fn verify_signature(
        &self,
        practice_id: PracticeId,
        sender: &DevicePublic,
    ) -> Result<(), Error> {
        if self.v != ENVELOPE_VERSION {
            return Err(Error::UnsupportedVersion(u32::from(self.v)));
        }
        let size = self.stored_size();
        if size > MAX_ENVELOPE_BYTES {
            return Err(Error::TooLarge);
        }
        if size < MIN_PADDED_BYTES || !size.is_power_of_two() || self.device_seq == 0 {
            return Err(Error::Malformed("envelope"));
        }
        if sender.device_id != self.device_id {
            return Err(Error::BadSignature);
        }
        crypto::verify(&sender.sign_pub, SIG_DOMAIN, &[&self.signed_hash(practice_id)], &self.signature)
    }
}

fn aad(practice_id: PracticeId, device_id: DeviceId, device_seq: u64, epoch: u32) -> Vec<u8> {
    [
        AAD_DOMAIN,
        practice_id.as_bytes(),
        device_id.as_bytes(),
        &device_seq.to_be_bytes(),
        &epoch.to_be_bytes(),
    ]
    .concat()
}

/// Encrypts and signs a batch as this device's envelope number `device_seq` (1, 2, 3 …; the
/// caller persists the counter and never reuses a number).
/// [`Error::TooLarge`] if the batch is over the limits (see [`crate::change::split_into_batches`]).
pub fn seal(
    batch: &ChangeBatch,
    practice_id: PracticeId,
    device: &DeviceKeys,
    device_seq: u64,
    pk: &PracticeKey,
) -> Result<Envelope, Error> {
    if device_seq == 0 {
        return Err(Error::Malformed("device_seq starts at 1"));
    }
    let cbor = Zeroizing::new(batch.to_cbor()?);
    let compressed = Zeroizing::new(
        zstd::bulk::compress(&cbor, ZSTD_LEVEL).map_err(|_| Error::Malformed("compression"))?,
    );
    Ok(seal_padded(&crypto::pad(&compressed, OVERHEAD, MIN_PADDED_BYTES), practice_id, device, device_seq, pk))
}

/// Encrypts and signs an already padded plaintext.
fn seal_padded(
    padded: &[u8],
    practice_id: PracticeId,
    device: &DeviceKeys,
    device_seq: u64,
    pk: &PracticeKey,
) -> Envelope {
    let device_id = device.device_id();
    let (nonce, ciphertext) =
        crypto::aead_seal(pk.expose(), &aad(practice_id, device_id, device_seq, pk.epoch()), padded);
    let mut envelope = Envelope {
        v: ENVELOPE_VERSION,
        epoch: pk.epoch(),
        device_id,
        device_seq,
        nonce,
        ciphertext,
        signature: [0; SIG_LEN],
    };
    envelope.signature = device.sign(SIG_DOMAIN, &[&envelope.signed_hash(practice_id)]);
    envelope
}

/// Verifies and decrypts an envelope. Order: signature ([`Error::BadSignature`]), key lookup by
/// epoch ([`Error::UnknownEpoch`]), AEAD ([`Error::Decrypt`]), padding and decoding
/// ([`Error::Malformed`]), with the decompressed size capped ([`Error::TooLarge`]).
///
/// `sender` must come from the verified registry (the entry for [`Envelope::device_id`]).
pub fn open(
    envelope: &Envelope,
    practice_id: PracticeId,
    sender: &DevicePublic,
    ring: &KeyRing,
) -> Result<ChangeBatch, Error> {
    envelope.verify_signature(practice_id, sender)?;
    let pk = ring.get(envelope.epoch).ok_or(Error::UnknownEpoch(envelope.epoch))?;
    let padded = crypto::aead_open(
        pk.expose(),
        &envelope.nonce,
        &aad(practice_id, envelope.device_id, envelope.device_seq, envelope.epoch),
        &envelope.ciphertext,
    )?;
    let cbor = decompress_capped(crypto::unpad(&padded)?, MAX_BATCH_BYTES)?;
    ChangeBatch::from_cbor(&cbor)
}

/// zstd decompression that stops at `max` bytes of output (zip-bomb guard).
fn decompress_capped(compressed: &[u8], max: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
    const BAD: Error = Error::Malformed("compression");
    let mut decoder = zstd::stream::read::Decoder::new(compressed).map_err(|_| BAD)?;
    decoder.window_log_max(20).map_err(|_| BAD)?;
    let mut out = Zeroizing::new(Vec::new());
    decoder.take(max as u64 + 1).read_to_end(&mut out).map_err(|e| {
        if e.to_string().contains("Frame requires too much memory") {
            Error::TooLarge
        } else {
            BAD
        }
    })?;
    if out.len() > max {
        return Err(Error::TooLarge);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::tests::sample_change;

    struct Fixture {
        practice: PracticeId,
        device: DeviceKeys,
        pk: PracticeKey,
        ring: KeyRing,
        batch: ChangeBatch,
    }

    fn fixture() -> Fixture {
        let pk = PracticeKey::generate(1);
        Fixture {
            practice: PracticeId::new(),
            device: DeviceKeys::generate(),
            ring: KeyRing::new(pk.clone()),
            pk,
            batch: ChangeBatch { changes: (0..5).map(|n| sample_change(n, "Maria Muster")).collect(), seen: Default::default(), snapshot: false },
        }
    }

    impl Envelope {
        fn resign(&mut self, practice_id: PracticeId, device: &DeviceKeys) {
            self.signature = device.sign(SIG_DOMAIN, &[&self.signed_hash(practice_id)]);
        }
    }

    #[test]
    fn round_trip() {
        let f = fixture();
        let env = seal(&f.batch, f.practice, &f.device, 1, &f.pk).unwrap();
        assert_eq!((env.version(), env.epoch(), env.device_seq()), (1, 1, 1));
        assert_eq!(env.device_id(), f.device.device_id());
        env.verify_signature(f.practice, &f.device.public()).unwrap();
        assert_eq!(open(&env, f.practice, &f.device.public(), &f.ring).unwrap(), f.batch);

        // Binary and JSON forms.
        let bytes = env.to_bytes();
        assert_eq!(bytes.len(), env.stored_size());
        let from_bytes = Envelope::from_bytes(&bytes).unwrap();
        assert_eq!(from_bytes, env);
        let json = serde_json::to_string(&env).unwrap();
        let from_json: Envelope = serde_json::from_str(&json).unwrap();
        assert_eq!(open(&from_json, f.practice, &f.device.public(), &f.ring).unwrap(), f.batch);

        // An empty batch and an older epoch from the ring.
        let empty = seal(&ChangeBatch::default(), f.practice, &f.device, 2, &f.pk).unwrap();
        assert!(open(&empty, f.practice, &f.device.public(), &f.ring).unwrap().changes.is_empty());
        let mut ring = f.ring.clone();
        ring.insert(PracticeKey::generate(2));
        assert_eq!(open(&env, f.practice, &f.device.public(), &ring).unwrap(), f.batch);
        let newer = seal(&f.batch, f.practice, &f.device, 3, ring.current()).unwrap();
        assert_eq!(newer.epoch(), 2);
        assert_eq!(open(&newer, f.practice, &f.device.public(), &ring).unwrap(), f.batch);
        assert_eq!(
            open(&newer, f.practice, &f.device.public(), &f.ring).unwrap_err(),
            Error::UnknownEpoch(2)
        );
        assert!(seal(&f.batch, f.practice, &f.device, 0, &f.pk).is_err());
    }

    #[test]
    fn two_seals_of_the_same_batch_differ() {
        let f = fixture();
        let a = seal(&f.batch, f.practice, &f.device, 1, &f.pk).unwrap();
        let b = seal(&f.batch, f.practice, &f.device, 1, &f.pk).unwrap();
        assert_ne!(a.nonce, b.nonce);
        assert_ne!(a.ciphertext, b.ciphertext);
        let plain = serde_json::to_vec(&f.batch).unwrap();
        assert!(!a.to_bytes().windows(12).any(|w| w == b"Maria Muster"), "no plaintext: {}", plain.len());
    }

    #[test]
    fn sizes_are_powers_of_two_from_4_kib() {
        let f = fixture();
        let mut seen = std::collections::BTreeSet::new();
        // Incompressible payloads of growing size.
        for size in [0usize, 1, 100, 3000, 3900, 3960, 3970, 4000, 4096, 5000, 8000, 8192, 20_000, 70_000, 300_000, 1_000_000] {
            let noise: Vec<u8> = (0..size).flat_map(|_| crypto::random::<1>()).collect();
            let batch = ChangeBatch { changes: vec![sample_change(1, &crate::b64::encode(&noise[..noise.len() * 3 / 4]))], seen: Default::default(), snapshot: false };
            let env = seal(&batch, f.practice, &f.device, 1, &f.pk).unwrap();
            let stored = env.stored_size();
            assert!(stored.is_power_of_two() && (4096..=MAX_ENVELOPE_BYTES).contains(&stored), "{size} -> {stored}");
            assert_eq!(env.to_bytes().len(), stored);
            seen.insert(stored);
            assert_eq!(open(&env, f.practice, &f.device.public(), &f.ring).unwrap(), batch);
        }
        assert!(seen.len() >= 6, "{seen:?}");
        assert_eq!(*seen.first().unwrap(), 4096);
        // A batch at the size limit still fits (base64 of noise compresses to about 3/4).
        let noise: Vec<u8> = (0..780_000).flat_map(|_| crypto::random::<1>()).collect();
        let max = ChangeBatch { changes: vec![sample_change(1, &crate::b64::encode(&noise))], seen: Default::default(), snapshot: false };
        assert!(max.to_cbor().unwrap().len() > 1_000_000);
        let stored = seal(&max, f.practice, &f.device, 1, &f.pk).unwrap().stored_size();
        assert!(stored == 1024 * 1024 || stored == MAX_ENVELOPE_BYTES, "{stored}");
    }

    #[test]
    fn tampered_ciphertext_nonce_or_signature_is_rejected() {
        let f = fixture();
        let sender = f.device.public();
        let env = seal(&f.batch, f.practice, &f.device, 1, &f.pk).unwrap();

        let mut t = env.clone();
        t.ciphertext[100] ^= 1;
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::BadSignature);
        // Even when the attacker could re-sign (a registered but malicious device).
        t.resign(f.practice, &f.device);
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::Decrypt);

        let mut t = env.clone();
        t.nonce[0] ^= 1;
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::BadSignature);
        t.resign(f.practice, &f.device);
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::Decrypt);

        for i in [0, 31, 32, 63] {
            let mut t = env.clone();
            t.signature[i] ^= 1;
            assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::BadSignature);
            assert_eq!(t.verify_signature(f.practice, &sender).unwrap_err(), Error::BadSignature);
        }

        // Every single byte of the binary form matters.
        let bytes = env.to_bytes();
        for i in (0..bytes.len()).step_by(97) {
            let mut b = bytes.clone();
            b[i] ^= 0x40;
            let t = Envelope::from_bytes(&b).unwrap();
            assert!(open(&t, f.practice, &sender, &f.ring).is_err(), "byte {i}");
        }

        // Wrong practice key.
        let other_ring = KeyRing::new(PracticeKey::generate(1));
        assert_eq!(open(&env, f.practice, &sender, &other_ring).unwrap_err(), Error::Decrypt);
    }

    #[test]
    fn each_aad_field_is_bound() {
        let f = fixture();
        let sender = f.device.public();
        let env = seal(&f.batch, f.practice, &f.device, 7, &f.pk).unwrap();

        // Practice: the signature covers it, and so does the AEAD.
        let other_practice = PracticeId::new();
        assert_eq!(open(&env, other_practice, &sender, &f.ring).unwrap_err(), Error::BadSignature);
        let mut t = env.clone();
        t.resign(other_practice, &f.device);
        assert_eq!(open(&t, other_practice, &sender, &f.ring).unwrap_err(), Error::Decrypt);

        // Device: another registered device claims the batch as its own.
        let thief = DeviceKeys::generate();
        assert_eq!(open(&env, f.practice, &thief.public(), &f.ring).unwrap_err(), Error::BadSignature);
        let mut t = env.clone();
        t.device_id = thief.device_id();
        assert_eq!(open(&t, f.practice, &thief.public(), &f.ring).unwrap_err(), Error::BadSignature);
        t.resign(f.practice, &thief);
        t.verify_signature(f.practice, &thief.public()).unwrap();
        assert_eq!(open(&t, f.practice, &thief.public(), &f.ring).unwrap_err(), Error::Decrypt);

        // Sequence number: a replay under a new number.
        let mut t = env.clone();
        t.device_seq = 8;
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::BadSignature);
        t.resign(f.practice, &f.device);
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::Decrypt);

        // Epoch: relabelled to another epoch, with the same key bytes under that epoch.
        let mut t = env.clone();
        t.epoch = 2;
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::BadSignature);
        t.resign(f.practice, &f.device);
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::UnknownEpoch(2));
        let mut ring = f.ring.clone();
        ring.insert(PracticeKey::from_bytes(2, *f.pk.expose()));
        assert_eq!(open(&t, f.practice, &sender, &ring).unwrap_err(), Error::Decrypt);

        // Version.
        let mut t = env.clone();
        t.v = 2;
        assert_eq!(open(&t, f.practice, &sender, &f.ring).unwrap_err(), Error::UnsupportedVersion(2));

        // The untouched envelope still opens.
        assert_eq!(open(&env, f.practice, &sender, &f.ring).unwrap(), f.batch);
    }

    #[test]
    fn malformed_structure_is_rejected() {
        let f = fixture();
        let sender = f.device.public();
        let good = seal(&f.batch, f.practice, &f.device, 1, &f.pk).unwrap();

        // Truncated or extended: not a power of two any more.
        let bytes = good.to_bytes();
        let short = Envelope::from_bytes(&bytes[..bytes.len() - 1]).unwrap();
        assert!(matches!(short.verify_signature(f.practice, &sender), Err(Error::Malformed(_))));
        assert!(matches!(Envelope::from_bytes(&bytes[..50]), Err(Error::Malformed(_))));
        assert_eq!(Envelope::from_bytes(&vec![0u8; MAX_ENVELOPE_BYTES + 1]).unwrap_err(), Error::TooLarge);
        let mut big = good.clone();
        big.ciphertext = vec![0; 4 * 1024 * 1024 - HEADER_LEN - SIG_LEN];
        assert_eq!(big.verify_signature(f.practice, &sender).unwrap_err(), Error::TooLarge);

        let inner = MIN_PADDED_BYTES - OVERHEAD;
        let sealed = |padded: &[u8]| seal_padded(padded, f.practice, &f.device, 1, &f.pk);
        let compressed = zstd::bulk::compress(&f.batch.to_cbor().unwrap(), 3).unwrap();

        // Length prefix beyond the data.
        let mut p = vec![0u8; inner];
        p[..4].copy_from_slice(&(inner as u32).to_be_bytes());
        assert_eq!(open(&sealed(&p), f.practice, &sender, &f.ring).unwrap_err(), Error::Malformed("padding"));
        // Non-zero padding bytes.
        let mut p = crypto::pad(&compressed, OVERHEAD, MIN_PADDED_BYTES).to_vec();
        *p.last_mut().unwrap() = 1;
        assert_eq!(open(&sealed(&p), f.practice, &sender, &f.ring).unwrap_err(), Error::Malformed("padding"));
        // Not zstd.
        let p = crypto::pad(b"definitely not zstd", OVERHEAD, MIN_PADDED_BYTES);
        assert_eq!(open(&sealed(&p), f.practice, &sender, &f.ring).unwrap_err(), Error::Malformed("compression"));
        // zstd, but not a batch.
        let p = crypto::pad(&zstd::bulk::compress(b"hello", 3).unwrap(), OVERHEAD, MIN_PADDED_BYTES);
        assert_eq!(open(&sealed(&p), f.practice, &sender, &f.ring).unwrap_err(), Error::Malformed("change batch"));
        // Truncated zstd frame.
        let p = crypto::pad(&compressed[..compressed.len() - 3], OVERHEAD, MIN_PADDED_BYTES);
        assert!(matches!(open(&sealed(&p), f.practice, &sender, &f.ring), Err(Error::Malformed(_))));
        // And the well-formed one opens.
        let p = crypto::pad(&compressed, OVERHEAD, MIN_PADDED_BYTES);
        assert_eq!(open(&sealed(&p), f.practice, &sender, &f.ring).unwrap(), f.batch);
    }

    #[test]
    fn zstd_bomb_is_rejected() {
        let f = fixture();
        // 256 MiB of zeros compress to a few KiB.
        let bomb = zstd::bulk::compress(&vec![0u8; 256 * 1024 * 1024], 3).unwrap();
        assert!(bomb.len() < 64 * 1024, "{}", bomb.len());
        let env = seal_padded(&crypto::pad(&bomb, OVERHEAD, MIN_PADDED_BYTES), f.practice, &f.device, 1, &f.pk);
        env.verify_signature(f.practice, &f.device.public()).unwrap();
        assert_eq!(open(&env, f.practice, &f.device.public(), &f.ring).unwrap_err(), Error::TooLarge);
        // Just over the limit is refused too, exactly at the limit decompression passes.
        assert_eq!(
            decompress_capped(&zstd::bulk::compress(&vec![0u8; MAX_BATCH_BYTES + 1], 3).unwrap(), MAX_BATCH_BYTES).unwrap_err(),
            Error::TooLarge
        );
        assert_eq!(
            decompress_capped(&zstd::bulk::compress(&vec![0u8; MAX_BATCH_BYTES], 3).unwrap(), MAX_BATCH_BYTES).unwrap().len(),
            MAX_BATCH_BYTES
        );
    }
}
