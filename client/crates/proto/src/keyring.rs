//! All epochs of the practice key a device knows, and the encrypted key-ring record that hands
//! the older epochs to devices that only got the newest one.

use std::collections::BTreeMap;

use zeroize::Zeroizing;

use crate::{crypto, Error, PracticeId, PracticeKey};

const DOMAIN: &[u8] = b"easyprax key-ring v1";
const VERSION: u8 = 1;
const HEADER: usize = 1 + 4 + crypto::NONCE_LEN;
/// Most epochs a key-ring record may hold.
pub const MAX_EPOCHS: usize = 4096;

/// Practice keys by epoch, in memory. Never empty.
#[derive(Clone, Debug)]
pub struct KeyRing {
    keys: BTreeMap<u32, PracticeKey>,
}

impl KeyRing {
    /// A ring with one key.
    pub fn new(pk: PracticeKey) -> Self {
        Self { keys: BTreeMap::from([(pk.epoch(), pk)]) }
    }

    /// Adds a key (replaces one of the same epoch).
    pub fn insert(&mut self, pk: PracticeKey) {
        self.keys.insert(pk.epoch(), pk);
    }

    /// The key of `epoch`.
    pub fn get(&self, epoch: u32) -> Option<&PracticeKey> {
        self.keys.get(&epoch)
    }

    /// The key of the highest epoch: the one new envelopes are sealed with.
    pub fn current(&self) -> &PracticeKey {
        self.keys.values().next_back().expect("a key ring is never empty")
    }

    /// The epochs in the ring, ascending.
    pub fn epochs(&self) -> impl Iterator<Item = u32> + '_ {
        self.keys.keys().copied()
    }

    fn aad(practice_id: PracticeId, epoch: u32) -> Vec<u8> {
        [DOMAIN, practice_id.as_bytes(), &epoch.to_be_bytes()].concat()
    }

    /// The key-ring record: every older epoch encrypted under the newest key
    /// (`version ‖ newest epoch ‖ nonce ‖ ciphertext`). Stored on the server as an opaque blob.
    pub fn seal(&self, practice_id: PracticeId) -> Vec<u8> {
        let current = self.current();
        let mut plain = Zeroizing::new(Vec::with_capacity(4 + (self.keys.len() - 1) * 36));
        plain.extend_from_slice(&(self.keys.len() as u32 - 1).to_be_bytes());
        for pk in self.keys.values().filter(|pk| pk.epoch() != current.epoch()) {
            plain.extend_from_slice(&pk.epoch().to_be_bytes());
            plain.extend_from_slice(pk.expose());
        }
        let (nonce, ct) =
            crypto::aead_seal(current.expose(), &Self::aad(practice_id, current.epoch()), &plain);
        let mut out = Vec::with_capacity(HEADER + ct.len());
        out.push(VERSION);
        out.extend_from_slice(&current.epoch().to_be_bytes());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    /// Opens a key-ring record with the newest key (from a [`crate::WrappedKey`] or the recovery
    /// key) and returns the full ring. [`Error::UnknownEpoch`] if the record was sealed under
    /// another epoch than `current`.
    pub fn open(current: PracticeKey, practice_id: PracticeId, sealed: &[u8]) -> Result<Self, Error> {
        if sealed.is_empty() {
            return Err(Error::Malformed("key ring"));
        }
        if sealed[0] != VERSION {
            return Err(Error::UnsupportedVersion(u32::from(sealed[0])));
        }
        if sealed.len() < HEADER + 4 + crypto::TAG_LEN {
            return Err(Error::Malformed("key ring"));
        }
        if sealed.len() > HEADER + 4 + MAX_EPOCHS * 36 + crypto::TAG_LEN {
            return Err(Error::TooLarge);
        }
        let epoch = u32::from_be_bytes(sealed[1..5].try_into().expect("4 bytes"));
        if epoch != current.epoch() {
            return Err(Error::UnknownEpoch(epoch));
        }
        let nonce: [u8; crypto::NONCE_LEN] = sealed[5..HEADER].try_into().expect("24 bytes");
        let plain =
            crypto::aead_open(current.expose(), &nonce, &Self::aad(practice_id, epoch), &sealed[HEADER..])?;
        let count = u32::from_be_bytes(plain[..4].try_into().expect("4 bytes")) as usize;
        if plain.len() != 4 + count * 36 {
            return Err(Error::Malformed("key ring"));
        }
        let mut ring = Self::new(current);
        for item in plain[4..].as_chunks::<36>().0 {
            let old = u32::from_be_bytes(item[..4].try_into().expect("4 bytes"));
            if old >= epoch || ring.keys.contains_key(&old) {
                return Err(Error::Malformed("key ring"));
            }
            ring.insert(PracticeKey::from_bytes(old, item[4..].try_into().expect("32 bytes")));
        }
        Ok(ring)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_round_trip() {
        let practice = PracticeId::new();
        let (k1, k2, k3) = (PracticeKey::generate(1), PracticeKey::generate(2), PracticeKey::generate(3));
        let mut ring = KeyRing::new(k1.clone());
        assert_eq!(ring.current().epoch(), 1);
        ring.insert(k3.clone());
        ring.insert(k2.clone());
        assert_eq!(ring.current().epoch(), 3);
        assert_eq!(ring.epochs().collect::<Vec<_>>(), vec![1, 2, 3]);
        let sealed = ring.seal(practice);

        let opened = KeyRing::open(k3.clone(), practice, &sealed).unwrap();
        assert_eq!(opened.epochs().collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(opened.get(1).unwrap().expose(), k1.expose());
        assert_eq!(opened.get(2).unwrap().expose(), k2.expose());
        assert!(opened.get(4).is_none());

        assert_eq!(KeyRing::open(k2, practice, &sealed).unwrap_err(), Error::UnknownEpoch(3));
        assert_eq!(KeyRing::open(PracticeKey::generate(3), practice, &sealed).unwrap_err(), Error::Decrypt);
        assert_eq!(KeyRing::open(k3.clone(), PracticeId::new(), &sealed).unwrap_err(), Error::Decrypt);
        let mut t = sealed.clone();
        *t.last_mut().unwrap() ^= 1;
        assert_eq!(KeyRing::open(k3.clone(), practice, &t).unwrap_err(), Error::Decrypt);

        // A ring with a single epoch seals to an empty list.
        let single = KeyRing::new(k3.clone());
        let opened = KeyRing::open(k3, practice, &single.seal(practice)).unwrap();
        assert_eq!(opened.epochs().count(), 1);
    }
}
