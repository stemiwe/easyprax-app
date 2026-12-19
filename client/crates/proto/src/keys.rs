//! Key types. Every secret is wiped from memory on drop and never shows in `Debug` output.

use std::fmt;

use ed25519_dalek::SigningKey;
use hpke::{kem::X25519HkdfSha256, Kem, Serializable};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    codes::{self, CodeError},
    crypto, DeviceId, Error,
};

/// The practice key of one epoch: encrypts all synced content.
#[derive(Clone)]
pub struct PracticeKey {
    epoch: u32,
    key: Zeroizing<[u8; 32]>,
}

impl PracticeKey {
    /// A new random key for `epoch` (the first epoch is [`crate::FIRST_EPOCH`]).
    pub fn generate(epoch: u32) -> Self {
        Self::from_bytes(epoch, crypto::random())
    }

    /// From stored bytes (the local encrypted DB).
    pub fn from_bytes(epoch: u32, key: [u8; 32]) -> Self {
        Self { epoch, key: Zeroizing::new(key) }
    }

    /// The epoch this key belongs to.
    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The secret bytes, only for storing them in the local encrypted DB.
    pub fn expose(&self) -> &[u8; 32] {
        &self.key
    }
}

impl fmt::Debug for PracticeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PracticeKey {{ epoch: {}, key: <secret> }}", self.epoch)
    }
}

/// The public half of a device: what the registry holds and the server sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DevicePublic {
    /// The device.
    pub device_id: DeviceId,
    /// X25519 public key: practice keys are wrapped for it.
    #[serde(with = "crate::b64")]
    pub x_pub: [u8; 32],
    /// Ed25519 public key: verifies the device's changes, logins and registry entries.
    #[serde(with = "crate::b64")]
    pub sign_pub: [u8; 32],
}

impl DevicePublic {
    /// Fixed 80-byte form used inside signatures and MACs: id ‖ x_pub ‖ sign_pub.
    pub fn canonical_bytes(&self) -> [u8; 80] {
        let mut out = [0u8; 80];
        out[..16].copy_from_slice(self.device_id.as_bytes());
        out[16..48].copy_from_slice(&self.x_pub);
        out[48..].copy_from_slice(&self.sign_pub);
        out
    }
}

/// The secret keys of this installation: X25519 (receives wrapped practice keys) and Ed25519
/// (signs). They never leave the device; the vault stores [`DeviceKeys::to_vault_bytes`].
pub struct DeviceKeys {
    device_id: DeviceId,
    x_secret: Zeroizing<[u8; 32]>,
    x_pub: [u8; 32],
    sign: SigningKey,
}

const VAULT_VERSION: u8 = 1;
const VAULT_LEN: usize = 1 + 16 + 32 + 32;

impl DeviceKeys {
    /// New keys and a new device id.
    pub fn generate() -> Self {
        let ikm = Zeroizing::new(crypto::random::<32>());
        let sign_seed = Zeroizing::new(crypto::random::<32>());
        let (x_secret, _) = X25519HkdfSha256::derive_keypair(ikm.as_slice());
        let x_secret = Zeroizing::new(<[u8; 32]>::from(x_secret.to_bytes()));
        Self::from_parts(DeviceId::new(), x_secret, &sign_seed)
            .expect("freshly derived keys are valid")
    }

    fn from_parts(
        device_id: DeviceId,
        x_secret: Zeroizing<[u8; 32]>,
        sign_seed: &[u8; 32],
    ) -> Result<Self, Error> {
        let sk = crate::wrap::x_private(&x_secret)?;
        let x_pub = <[u8; 32]>::from(X25519HkdfSha256::sk_to_pk(&sk).to_bytes());
        Ok(Self { device_id, x_secret, x_pub, sign: SigningKey::from_bytes(sign_seed) })
    }

    /// This device's id.
    pub fn device_id(&self) -> DeviceId {
        self.device_id
    }

    /// The public half.
    pub fn public(&self) -> DevicePublic {
        DevicePublic {
            device_id: self.device_id,
            x_pub: self.x_pub,
            sign_pub: self.sign.verifying_key().to_bytes(),
        }
    }

    /// Secret bytes for the vault (81 bytes: version, device id, both secret keys). Store them
    /// only encrypted under the vault key.
    pub fn to_vault_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(VAULT_LEN));
        out.push(VAULT_VERSION);
        out.extend_from_slice(self.device_id.as_bytes());
        out.extend_from_slice(self.x_secret.as_slice());
        out.extend_from_slice(self.sign.as_bytes());
        out
    }

    /// Restores what [`DeviceKeys::to_vault_bytes`] made.
    pub fn from_vault_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != VAULT_LEN {
            return Err(Error::Malformed("device keys"));
        }
        if bytes[0] != VAULT_VERSION {
            return Err(Error::UnsupportedVersion(u32::from(bytes[0])));
        }
        let device_id = DeviceId::from_bytes(bytes[1..17].try_into().expect("16 bytes"));
        let x_secret = Zeroizing::new(<[u8; 32]>::try_from(&bytes[17..49]).expect("32 bytes"));
        let sign_seed = Zeroizing::new(<[u8; 32]>::try_from(&bytes[49..81]).expect("32 bytes"));
        Self::from_parts(device_id, x_secret, &sign_seed)
    }

    pub(crate) fn x_secret(&self) -> &[u8; 32] {
        &self.x_secret
    }

    /// Signs `domain ‖ SHA-256(domain ‖ parts…)`.
    pub(crate) fn sign(&self, domain: &[u8], parts: &[&[u8]]) -> [u8; 64] {
        crypto::sign(&self.sign, domain, parts)
    }
}

impl fmt::Debug for DeviceKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceKeys {{ device_id: {}, keys: <secret> }}", self.device_id)
    }
}

/// The recovery key: 32 random bytes, printed once on the recovery sheet.
#[derive(Clone)]
pub struct RecoveryKey(Zeroizing<[u8; 32]>);

const RECOVERY_CHECKSUM_LEN: usize = 3;

impl RecoveryKey {
    /// A new random recovery key.
    pub fn generate() -> Self {
        Self::from_bytes(crypto::random())
    }

    /// From raw bytes (e.g. scanned from the QR code).
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The secret bytes (for the QR code on the recovery sheet).
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    /// The printed form: 14 groups of 4 characters joined by `-` (see [`crate::codes`]).
    pub fn to_text(&self) -> Zeroizing<String> {
        codes::encode_checked(codes::RECOVERY_CODE_DOMAIN, self.0.as_slice(), RECOVERY_CHECKSUM_LEN)
    }

    /// The 14 groups one by one (setup asks the user to re-type two of them).
    pub fn groups(&self) -> Zeroizing<Vec<String>> {
        Zeroizing::new(self.to_text().split('-').map(str::to_owned).collect())
    }

    /// Reads a typed key. Tolerant of case, spaces, dashes and `O` / `I` / `L`; a typo gives
    /// [`CodeError::Checksum`]. For feedback while typing see [`codes::check_groups`].
    pub fn from_text(text: &str) -> Result<Self, CodeError> {
        let bytes = codes::decode_checked(codes::RECOVERY_CODE_DOMAIN, text, 32, RECOVERY_CHECKSUM_LEN)?;
        Ok(Self(Zeroizing::new(<[u8; 32]>::try_from(bytes.as_slice()).expect("32 bytes"))))
    }
}

impl fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKey(<secret>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_keys_survive_the_vault() {
        let keys = DeviceKeys::generate();
        let bytes = keys.to_vault_bytes();
        assert_eq!(bytes.len(), 81);
        let back = DeviceKeys::from_vault_bytes(&bytes).unwrap();
        assert_eq!(back.public(), keys.public());
        assert_eq!(back.sign(b"d", &[b"m"]), keys.sign(b"d", &[b"m"]));
        assert!(DeviceKeys::from_vault_bytes(&bytes[1..]).is_err());
        let mut newer = bytes.to_vec();
        newer[0] = 2;
        assert_eq!(DeviceKeys::from_vault_bytes(&newer).unwrap_err(), Error::UnsupportedVersion(2));
        assert_ne!(DeviceKeys::generate().public(), keys.public());
    }

    #[test]
    fn debug_output_has_no_secret_bytes() {
        let pk = PracticeKey::from_bytes(1, [0xAB; 32]);
        let rk = RecoveryKey::from_bytes([0xAB; 32]);
        let dk = DeviceKeys::generate();
        for text in [format!("{pk:?}"), format!("{rk:?}"), format!("{dk:?}")] {
            assert!(text.contains("<secret>"), "{text}");
            assert!(!text.to_lowercase().contains("abab") && !text.contains("171, 171"), "{text}");
        }
    }

    #[test]
    fn device_public_json() {
        let p = DeviceKeys::generate().public();
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<DevicePublic>(&json).unwrap(), p);
        assert!(json.contains(&crate::b64::encode(p.sign_pub)));
    }
}
