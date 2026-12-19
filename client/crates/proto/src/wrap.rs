//! The practice key wrapped for one device: HPKE (RFC 9180) base mode with
//! DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, ChaCha20-Poly1305 and
//! `info = "easyprax pk-wrap v1" ‖ practice_id ‖ device_id ‖ epoch`, signed by the admin device
//! that made it.
//!
//! The server stores [`WrappedKey`]s per recipient device. A receiver must check that `by` is an
//! admin in the verified registry ([`crate::RegistryState::device`]) and pass that device's
//! public keys to [`unwrap_pk_for_device`]. The founding device and a recovered device wrap the
//! key for themselves (`by == recipient`).

use hpke::{
    aead::ChaCha20Poly1305, kdf::HkdfSha256, kem::X25519HkdfSha256, Deserializable, Kem, OpModeR,
    OpModeS, Serializable,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{DeviceId, DeviceKeys, DevicePublic, Error, PracticeId, PracticeKey};

type K = X25519HkdfSha256;

const INFO_DOMAIN: &[u8] = b"easyprax pk-wrap v1";
const SIG_DOMAIN: &[u8] = b"easyprax pk-wrap-sig v1";
const CIPHERTEXT_LEN: usize = 32 + 16;

/// HPKE private key from stored bytes.
pub(crate) fn x_private(bytes: &[u8; 32]) -> Result<<K as Kem>::PrivateKey, Error> {
    <K as Kem>::PrivateKey::from_bytes(bytes).map_err(|_| Error::InvalidKey)
}

fn info(practice_id: PracticeId, device_id: DeviceId, epoch: u32) -> Vec<u8> {
    [INFO_DOMAIN, practice_id.as_bytes(), device_id.as_bytes(), &epoch.to_be_bytes()].concat()
}

/// A practice key wrapped for one device and signed by the wrapping admin device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedKey {
    /// Epoch of the wrapped practice key.
    pub epoch: u32,
    /// The device that can unwrap it.
    pub recipient: DeviceId,
    /// The admin device that wrapped and signed it.
    pub by: DeviceId,
    /// HPKE encapsulated key.
    #[serde(with = "crate::b64")]
    pub enc: [u8; 32],
    /// HPKE ciphertext of the 32-byte key.
    #[serde(with = "crate::b64")]
    pub ciphertext: Vec<u8>,
    /// Ed25519 signature of `by` over everything above and the practice id.
    #[serde(with = "crate::b64")]
    pub signature: [u8; 64],
}

impl WrappedKey {
    fn signed_parts<R>(&self, practice_id: PracticeId, f: impl FnOnce(&[&[u8]]) -> R) -> R {
        f(&[
            practice_id.as_bytes(),
            &self.epoch.to_be_bytes(),
            self.recipient.as_bytes(),
            self.by.as_bytes(),
            &self.enc,
            &self.ciphertext,
        ])
    }

    /// Checks form and signature without decrypting (the server does this before storing;
    /// `signer` must be the registry's entry for `self.by`, an active admin).
    pub fn verify(&self, practice_id: PracticeId, signer: &DevicePublic) -> Result<(), Error> {
        if self.ciphertext.len() != CIPHERTEXT_LEN {
            return Err(Error::Malformed("wrapped key"));
        }
        if signer.device_id != self.by {
            return Err(Error::BadSignature);
        }
        self.signed_parts(practice_id, |parts| {
            crate::crypto::verify(&signer.sign_pub, SIG_DOMAIN, parts, &self.signature)
        })
    }
}

/// Wraps `pk` for `recipient` and signs the result as `admin`.
pub fn wrap_pk_for_device(
    recipient: &DevicePublic,
    practice_id: PracticeId,
    pk: &PracticeKey,
    admin: &DeviceKeys,
) -> Result<WrappedKey, Error> {
    let recipient_key =
        <K as Kem>::PublicKey::from_bytes(&recipient.x_pub).map_err(|_| Error::InvalidKey)?;
    let (enc, ciphertext) = hpke::single_shot_seal::<ChaCha20Poly1305, HkdfSha256, K>(
        &OpModeS::Base,
        &recipient_key,
        &info(practice_id, recipient.device_id, pk.epoch()),
        pk.expose(),
        b"",
    )
    .map_err(|_| Error::InvalidKey)?;
    let mut wrapped = WrappedKey {
        epoch: pk.epoch(),
        recipient: recipient.device_id,
        by: admin.device_id(),
        enc: enc.to_bytes().into(),
        ciphertext,
        signature: [0; 64],
    };
    wrapped.signature = wrapped.signed_parts(practice_id, |parts| admin.sign(SIG_DOMAIN, parts));
    Ok(wrapped)
}

/// Verifies the admin's signature, then unwraps the practice key with this device's secret key.
/// [`Error::BadSignature`] if `signer` did not make it, [`Error::Decrypt`] if it was wrapped for
/// another device, practice or epoch.
pub fn unwrap_pk_for_device(
    wrapped: &WrappedKey,
    practice_id: PracticeId,
    me: &DeviceKeys,
    signer: &DevicePublic,
) -> Result<PracticeKey, Error> {
    wrapped.verify(practice_id, signer)?;
    let enc = <K as Kem>::EncappedKey::from_bytes(&wrapped.enc).map_err(|_| Error::Decrypt)?;
    let plain = hpke::single_shot_open::<ChaCha20Poly1305, HkdfSha256, K>(
        &OpModeR::Base,
        &x_private(me.x_secret())?,
        &enc,
        &info(practice_id, me.device_id(), wrapped.epoch),
        &wrapped.ciphertext,
        b"",
    )
    .map(Zeroizing::new)
    .map_err(|_| Error::Decrypt)?;
    let bytes: [u8; 32] = plain.as_slice().try_into().map_err(|_| Error::Malformed("wrapped key"))?;
    Ok(PracticeKey::from_bytes(wrapped.epoch, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Re-signs after a change, to test the HPKE binding behind the signature.
    fn resign(w: &mut WrappedKey, practice_id: PracticeId, admin: &DeviceKeys) {
        w.signature = w.signed_parts(practice_id, |parts| admin.sign(SIG_DOMAIN, parts));
    }

    #[test]
    fn round_trip() {
        let (admin, device, practice) = (DeviceKeys::generate(), DeviceKeys::generate(), PracticeId::new());
        let pk = PracticeKey::generate(2);
        let w = wrap_pk_for_device(&device.public(), practice, &pk, &admin).unwrap();
        w.verify(practice, &admin.public()).unwrap();
        let back = unwrap_pk_for_device(&w, practice, &device, &admin.public()).unwrap();
        assert_eq!((back.epoch(), back.expose()), (2, pk.expose()));
        let json = serde_json::to_string(&w).unwrap();
        assert_eq!(serde_json::from_str::<WrappedKey>(&json).unwrap(), w);
        // Self-wrap (founding or recovered device).
        let own = wrap_pk_for_device(&admin.public(), practice, &pk, &admin).unwrap();
        assert_eq!(unwrap_pk_for_device(&own, practice, &admin, &admin.public()).unwrap().expose(), pk.expose());
    }

    #[test]
    fn wrong_device_key_fails() {
        let (admin, device, other, practice) =
            (DeviceKeys::generate(), DeviceKeys::generate(), DeviceKeys::generate(), PracticeId::new());
        let w = wrap_pk_for_device(&device.public(), practice, &PracticeKey::generate(1), &admin).unwrap();
        assert_eq!(unwrap_pk_for_device(&w, practice, &other, &admin.public()).unwrap_err(), Error::Decrypt);
        // The right secret key under another device id: the HPKE info differs.
        let mut bytes = device.to_vault_bytes().to_vec();
        bytes[1..17].copy_from_slice(other.device_id().as_bytes());
        let renamed = DeviceKeys::from_vault_bytes(&bytes).unwrap();
        assert_eq!(unwrap_pk_for_device(&w, practice, &renamed, &admin.public()).unwrap_err(), Error::Decrypt);
    }

    #[test]
    fn wrong_info_fails_even_with_a_valid_signature() {
        let (admin, device, practice) = (DeviceKeys::generate(), DeviceKeys::generate(), PracticeId::new());
        let pk = PracticeKey::generate(1);
        let good = wrap_pk_for_device(&device.public(), practice, &pk, &admin).unwrap();

        // Other practice.
        let other_practice = PracticeId::new();
        let mut w = good.clone();
        resign(&mut w, other_practice, &admin);
        assert_eq!(unwrap_pk_for_device(&w, other_practice, &device, &admin.public()).unwrap_err(), Error::Decrypt);

        // Other epoch.
        let mut w = good.clone();
        w.epoch = 2;
        resign(&mut w, practice, &admin);
        assert_eq!(unwrap_pk_for_device(&w, practice, &device, &admin.public()).unwrap_err(), Error::Decrypt);

        // Wrapped for another device id but the same X25519 key.
        let mut as_other = device.public();
        as_other.device_id = DeviceId::new();
        let w = wrap_pk_for_device(&as_other, practice, &pk, &admin).unwrap();
        assert_eq!(unwrap_pk_for_device(&w, practice, &device, &admin.public()).unwrap_err(), Error::Decrypt);
    }

    #[test]
    fn signature_is_checked_first() {
        let (admin, device, practice) = (DeviceKeys::generate(), DeviceKeys::generate(), PracticeId::new());
        let good = wrap_pk_for_device(&device.public(), practice, &PracticeKey::generate(1), &admin).unwrap();
        let stranger = DeviceKeys::generate();
        assert_eq!(good.verify(practice, &stranger.public()).unwrap_err(), Error::BadSignature);
        assert_eq!(good.verify(PracticeId::new(), &admin.public()).unwrap_err(), Error::BadSignature);
        // Same id as the admin, other key.
        let mut fake = stranger.public();
        fake.device_id = admin.device_id();
        assert_eq!(good.verify(practice, &fake).unwrap_err(), Error::BadSignature);
        let mut t = good.clone();
        t.epoch = 9;
        assert_eq!(unwrap_pk_for_device(&t, practice, &device, &admin.public()).unwrap_err(), Error::BadSignature);
        let mut t = good.clone();
        t.ciphertext[0] ^= 1;
        assert_eq!(unwrap_pk_for_device(&t, practice, &device, &admin.public()).unwrap_err(), Error::BadSignature);
        let mut t = good.clone();
        t.enc[0] ^= 1;
        assert_eq!(t.verify(practice, &admin.public()).unwrap_err(), Error::BadSignature);
        let mut t = good;
        t.ciphertext.push(0);
        assert!(matches!(t.verify(practice, &admin.public()), Err(Error::Malformed(_))));
    }
}
