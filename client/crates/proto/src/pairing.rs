//! Pairing a new device with an admin device through the server's pairing mailbox.
//!
//! The admin device makes a [`PairingSecret`] `S` (128 bit) and shows it as a code / QR. Only the
//! two devices know `S`; the server only sees the ticket, a one-way function of `S`.
//!
//! 1. Admin: `POST /pairing` with [`PairingSecret::ticket`] and a [`PairingOffer`] (practice id,
//!    the admin's public keys, the hash of the founding registry entry; MAC'd with `S`).
//! 2. New device: types / scans `S`, `GET /pairing/{ticket}`, checks [`PairingOffer::verify`]
//!    (now it knows the practice, the admin's keys and the registry pin, none of which the
//!    server could alter), makes its keys and posts a [`PairingJoin`] (its public keys and an
//!    encrypted label; MAC'd with `S`).
//! 3. Admin: `GET /pairing/{ticket}`, checks [`PairingJoin::verify`]. Both screens show
//!    [`check_number`]; the user compares and confirms on the admin device.
//! 4. Admin: `POST /registry` with the add entry, the wrapped practice key and the ticket.
//! 5. New device: polls `GET /pairing/{ticket}` until the state is `completed`, then logs in,
//!    fetches and verifies the registry (pinned by the offer's founding hash; it must contain
//!    this device, added by the offer's admin) and `GET /keys`.
//!
//! Keys derived from `S` with HKDF-SHA256: ticket (`"easyprax pairing-ticket v1"`), MAC key
//! (`"easyprax pairing-mac v1"`, used with HMAC-SHA256), label key (`"easyprax pairing-label
//! v1"`), check number key (`"easyprax pairing-check v1"`). `S` itself is never used as a key
//! directly, so the ticket the server sees tells nothing about the other keys.

use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    codes::{self, CodeError},
    crypto, DevicePublic, Error, PracticeId,
};

const TICKET_DOMAIN: &[u8] = b"easyprax pairing-ticket v1";
const MAC_DOMAIN: &[u8] = b"easyprax pairing-mac v1";
const LABEL_DOMAIN: &[u8] = b"easyprax pairing-label v1";
const CHECK_DOMAIN: &[u8] = b"easyprax pairing-check v1";
const OFFER_TAG: &[u8] = b"offer";
const JOIN_TAG: &[u8] = b"join";
const CHECKSUM_LEN: usize = 4;

/// Longest device label in bytes (UTF-8).
pub const MAX_LABEL_BYTES: usize = 200;
/// Length of a ticket string (base64url of 32 bytes).
pub const TICKET_LEN: usize = 43;

/// The pairing secret `S`: 16 random bytes, shown once on the admin device. Wiped on drop.
#[derive(Clone)]
pub struct PairingSecret(Zeroizing<[u8; 16]>);

impl PairingSecret {
    /// A new random secret (admin device).
    pub fn generate() -> Self {
        Self(Zeroizing::new(crypto::random()))
    }

    /// From raw bytes (scanned QR code).
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The secret bytes (for the QR code).
    pub fn expose(&self) -> &[u8; 16] {
        &self.0
    }

    /// The code to show: 8 groups of 4 characters joined by `-` (see [`crate::codes`]).
    pub fn to_code(&self) -> Zeroizing<String> {
        codes::encode_checked(codes::PAIRING_CODE_DOMAIN, self.0.as_slice(), CHECKSUM_LEN)
    }

    /// Reads a typed code (same tolerance and checksum as the recovery key).
    pub fn from_code(text: &str) -> Result<Self, CodeError> {
        let bytes = codes::decode_checked(codes::PAIRING_CODE_DOMAIN, text, 16, CHECKSUM_LEN)?;
        Ok(Self(Zeroizing::new(<[u8; 16]>::try_from(bytes.as_slice()).expect("16 bytes"))))
    }

    /// The one-time server ticket: base64url of `HKDF(S, "easyprax pairing-ticket v1")`,
    /// [`TICKET_LEN`] URL-safe characters. Not secret from the server.
    pub fn ticket(&self) -> String {
        crate::b64::encode(self.key(TICKET_DOMAIN).as_slice())
    }

    fn key(&self, domain: &[u8]) -> Zeroizing<[u8; 32]> {
        crypto::hkdf32(self.0.as_slice(), &[domain])
    }

    fn mac(&self, parts: &[&[u8]]) -> [u8; 32] {
        crypto::hmac256(self.key(MAC_DOMAIN).as_slice(), parts)
    }
}

impl fmt::Debug for PairingSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PairingSecret(<secret>)")
    }
}

/// Whether a string has the form of a ticket (server-side check of the URL path segment).
pub fn is_valid_ticket(ticket: &str) -> bool {
    ticket.len() == TICKET_LEN && crate::b64::decode(ticket).is_ok_and(|b| b.len() == 32)
}

/// What the admin device puts into the mailbox when it starts a pairing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingOffer {
    /// The practice the new device will join.
    pub practice_id: PracticeId,
    /// The admin device that will sign the registry entry and wrap the practice key.
    pub admin: DevicePublic,
    /// Hash of the founding registry entry: the new device's
    /// [`crate::registry::FoundingPin::Hash`].
    #[serde(with = "crate::b64")]
    pub founding_hash: [u8; 32],
    /// HMAC over the fields above, keyed from the pairing secret.
    #[serde(with = "crate::b64")]
    mac: [u8; 32],
}

impl PairingOffer {
    /// Admin device: makes the offer.
    pub fn new(
        secret: &PairingSecret,
        practice_id: PracticeId,
        admin: &DevicePublic,
        founding_hash: [u8; 32],
    ) -> Self {
        let mut offer = Self { practice_id, admin: *admin, founding_hash, mac: [0; 32] };
        offer.mac = offer.expected_mac(secret);
        offer
    }

    fn expected_mac(&self, secret: &PairingSecret) -> [u8; 32] {
        secret.mac(&[
            OFFER_TAG,
            self.practice_id.as_bytes(),
            &self.admin.canonical_bytes(),
            &self.founding_hash,
        ])
    }

    /// New device: checks that the offer was made with the pairing secret. Use no field of an
    /// offer before this succeeded.
    pub fn verify(&self, secret: &PairingSecret) -> Result<(), Error> {
        if crypto::ct_eq(&self.mac, &self.expected_mac(secret)) {
            Ok(())
        } else {
            Err(Error::BadMac)
        }
    }
}

/// What the new device puts into the mailbox: its public keys and, encrypted, its label.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingJoin {
    /// The new device's public keys.
    pub device: DevicePublic,
    /// The device label (e.g. "Praxis-Handy"), encrypted with a key from the pairing secret.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::b64::opt")]
    label: Option<Vec<u8>>,
    /// HMAC over the keys and the label ciphertext, keyed from the pairing secret.
    #[serde(with = "crate::b64")]
    mac: [u8; 32],
}

impl PairingJoin {
    /// New device: makes the join message. [`Error::TooLarge`] if the label is longer than
    /// [`MAX_LABEL_BYTES`].
    pub fn new(
        secret: &PairingSecret,
        device: &DevicePublic,
        label: Option<&str>,
    ) -> Result<Self, Error> {
        let label = match label {
            Some(text) if text.len() > MAX_LABEL_BYTES => return Err(Error::TooLarge),
            Some(text) => {
                let key = secret.key(LABEL_DOMAIN);
                let (nonce, ct) = crypto::aead_seal(&key, &device.canonical_bytes(), text.as_bytes());
                Some([nonce.as_slice(), &ct].concat())
            }
            None => None,
        };
        let mut join = Self { device: *device, label, mac: [0; 32] };
        join.mac = join.expected_mac(secret);
        Ok(join)
    }

    fn expected_mac(&self, secret: &PairingSecret) -> [u8; 32] {
        let label: &[u8] = self.label.as_deref().unwrap_or_default();
        secret.mac(&[
            JOIN_TAG,
            &self.device.canonical_bytes(),
            &[u8::from(self.label.is_some())],
            &(label.len() as u32).to_be_bytes(),
            label,
        ])
    }

    /// Admin device: checks that the join message was made with the pairing secret (so the
    /// server could not swap the keys) and returns the decrypted label. Use no field of a join
    /// message before this succeeded.
    pub fn verify(&self, secret: &PairingSecret) -> Result<Option<String>, Error> {
        if !crypto::ct_eq(&self.mac, &self.expected_mac(secret)) {
            return Err(Error::BadMac);
        }
        let Some(label) = &self.label else {
            return Ok(None);
        };
        let max = crypto::NONCE_LEN + MAX_LABEL_BYTES + crypto::TAG_LEN;
        if label.len() < crypto::NONCE_LEN + crypto::TAG_LEN || label.len() > max {
            return Err(Error::Malformed("pairing label"));
        }
        let (nonce, ct) = label.split_at(crypto::NONCE_LEN);
        let nonce: [u8; crypto::NONCE_LEN] = nonce.try_into().expect("24 bytes");
        let plain = crypto::aead_open(&secret.key(LABEL_DOMAIN), &nonce, &self.device.canonical_bytes(), ct)?;
        String::from_utf8(plain.to_vec()).map(Some).map_err(|_| Error::Malformed("pairing label"))
    }
}

/// The 6-digit check number both screens show before the admin confirms: derived from the
/// pairing secret and both devices' public keys. Different numbers mean the two devices do not
/// see the same keys: abort.
pub fn check_number(admin: &DevicePublic, new_device: &DevicePublic, secret: &PairingSecret) -> String {
    let mac = crypto::hmac256(
        secret.key(CHECK_DOMAIN).as_slice(),
        &[&admin.canonical_bytes(), &new_device.canonical_bytes()],
    );
    let n = u64::from_be_bytes(mac[..8].try_into().expect("8 bytes")) % 1_000_000;
    format!("{n:06}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceKeys;

    #[test]
    fn ticket_is_url_safe_and_stable() {
        let secret = PairingSecret::generate();
        let ticket = secret.ticket();
        assert_eq!(ticket.len(), TICKET_LEN);
        assert!(ticket.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
        assert!(is_valid_ticket(&ticket));
        assert!(!is_valid_ticket("short") && !is_valid_ticket(&format!("{}/", &ticket[..42])));
        assert_eq!(PairingSecret::from_code(&secret.to_code()).unwrap().ticket(), ticket);
        assert_eq!(PairingSecret::from_bytes(*secret.expose()).ticket(), ticket);
        assert_ne!(PairingSecret::generate().ticket(), ticket);
        // The ticket is not the secret and not the MAC key.
        assert_ne!(crate::b64::decode(&ticket).unwrap()[..16], secret.expose()[..]);
        assert_ne!(crate::b64::decode(&ticket).unwrap(), secret.key(MAC_DOMAIN).to_vec());
        assert_eq!(format!("{secret:?}"), "PairingSecret(<secret>)");
    }

    #[test]
    fn offer_mac() {
        let (secret, admin, practice) = (PairingSecret::generate(), DeviceKeys::generate().public(), PracticeId::new());
        let offer = PairingOffer::new(&secret, practice, &admin, [3; 32]);
        offer.verify(&secret).unwrap();
        let json = serde_json::to_string(&offer).unwrap();
        let parsed: PairingOffer = serde_json::from_str(&json).unwrap();
        parsed.verify(&secret).unwrap();

        assert_eq!(offer.verify(&PairingSecret::generate()).unwrap_err(), Error::BadMac);
        let mut t = offer.clone();
        t.practice_id = PracticeId::new();
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = offer.clone();
        t.admin = DeviceKeys::generate().public();
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = offer.clone();
        t.admin.x_pub[0] ^= 1;
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = offer.clone();
        t.founding_hash[0] ^= 1;
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = offer;
        t.mac[0] ^= 1;
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
    }

    #[test]
    fn join_mac_and_label() {
        let (secret, device) = (PairingSecret::generate(), DeviceKeys::generate().public());
        let join = PairingJoin::new(&secret, &device, Some("Praxis-Handy")).unwrap();
        assert_eq!(join.verify(&secret).unwrap().as_deref(), Some("Praxis-Handy"));
        let json = serde_json::to_string(&join).unwrap();
        assert!(!json.contains("Praxis-Handy"));
        let parsed: PairingJoin = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.verify(&secret).unwrap().as_deref(), Some("Praxis-Handy"));

        let plain = PairingJoin::new(&secret, &device, None).unwrap();
        assert_eq!(plain.verify(&secret).unwrap(), None);
        assert!(!serde_json::to_string(&plain).unwrap().contains("label"));

        // The server swaps a key, the label, or everything.
        assert_eq!(join.verify(&PairingSecret::generate()).unwrap_err(), Error::BadMac);
        let mut t = join.clone();
        t.device.sign_pub[0] ^= 1;
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = join.clone();
        t.device.x_pub = DeviceKeys::generate().public().x_pub;
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = join.clone();
        t.device.device_id = crate::DeviceId::new();
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = join.clone();
        t.label.as_mut().unwrap()[30] ^= 1;
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = join.clone();
        t.label = None;
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        let mut t = plain;
        t.label = Some(Vec::new());
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);
        // An offer MAC is not a join MAC.
        let offer = PairingOffer::new(&secret, PracticeId::new(), &device, [0; 32]);
        let mut t = join;
        t.mac = offer.mac;
        assert_eq!(t.verify(&secret).unwrap_err(), Error::BadMac);

        assert_eq!(PairingJoin::new(&secret, &device, Some(&"x".repeat(201))).unwrap_err(), Error::TooLarge);
        assert!(PairingJoin::new(&secret, &device, Some(&"x".repeat(200))).unwrap().verify(&secret).is_ok());
    }

    #[test]
    fn check_number_depends_on_everything() {
        let secret = PairingSecret::generate();
        let (admin, new) = (DeviceKeys::generate().public(), DeviceKeys::generate().public());
        let n = check_number(&admin, &new, &secret);
        assert_eq!(n.len(), 6);
        assert!(n.bytes().all(|c| c.is_ascii_digit()));
        assert_eq!(check_number(&admin, &new, &secret), n);
        // With 6 digits a single comparison may collide by chance; several cannot all collide.
        let differs = |f: &dyn Fn() -> String| (0..4).any(|_| f() != n);
        assert!(differs(&|| check_number(&admin, &DeviceKeys::generate().public(), &secret)));
        assert!(differs(&|| check_number(&DeviceKeys::generate().public(), &new, &secret)));
        assert!(differs(&|| check_number(&admin, &new, &PairingSecret::generate())));
        let swapped = (0..4).any(|_| {
            let (a, b, s) = (DeviceKeys::generate().public(), DeviceKeys::generate().public(), PairingSecret::generate());
            check_number(&a, &b, &s) != check_number(&b, &a, &s)
        });
        assert!(swapped);
        assert_eq!(check_number(&admin, &new, &PairingSecret::from_bytes([0; 16])).len(), 6);
    }
}
