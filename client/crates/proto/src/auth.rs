//! Device login on the sync server: challenge-response with the device's Ed25519 key.
//!
//! `POST /v1/auth/challenge` returns a random nonce; the device signs
//! `"easyprax auth v1" ‖ practice_id ‖ device_id ‖ nonce` and sends it to `POST /v1/auth/login`.
//! The server checks it against the device's key in the registry, checks that the device is
//! active, and uses each nonce once. (Recovery login: see [`crate::recovery`].)

use crate::{crypto, DeviceKeys, DevicePublic, Error, PracticeId};

pub use crate::recovery::NONCE_LEN;

const DOMAIN: &[u8] = b"easyprax auth v1";

/// A fresh login nonce (server side).
pub fn new_nonce() -> [u8; NONCE_LEN] {
    crypto::random()
}

/// Client: the login signature for a nonce.
pub fn sign_login(device: &DeviceKeys, practice_id: PracticeId, nonce: &[u8; NONCE_LEN]) -> [u8; 64] {
    device.sign(DOMAIN, &[practice_id.as_bytes(), device.device_id().as_bytes(), nonce])
}

/// Server: checks a login signature against the device's registry entry.
pub fn verify_login(
    device: &DevicePublic,
    practice_id: PracticeId,
    nonce: &[u8; NONCE_LEN],
    signature: &[u8; 64],
) -> Result<(), Error> {
    crypto::verify(
        &device.sign_pub,
        DOMAIN,
        &[practice_id.as_bytes(), device.device_id.as_bytes(), nonce],
        signature,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{recovery::RecoveryAuthKey, DeviceId, RecoveryKey};

    #[test]
    fn login_signature() {
        let (device, practice, nonce) = (DeviceKeys::generate(), PracticeId::new(), new_nonce());
        let sig = sign_login(&device, practice, &nonce);
        verify_login(&device.public(), practice, &nonce, &sig).unwrap();

        assert!(verify_login(&device.public(), practice, &new_nonce(), &sig).is_err());
        assert!(verify_login(&device.public(), PracticeId::new(), &nonce, &sig).is_err());
        assert!(verify_login(&DeviceKeys::generate().public(), practice, &nonce, &sig).is_err());
        let mut renamed = device.public();
        renamed.device_id = DeviceId::new();
        assert!(verify_login(&renamed, practice, &nonce, &sig).is_err());
        let mut bad = sig;
        bad[0] ^= 1;
        assert_eq!(verify_login(&device.public(), practice, &nonce, &bad).unwrap_err(), Error::BadSignature);

        // A recovery proof for the same nonce is not a device login and vice versa.
        let recovery = RecoveryAuthKey::derive(&RecoveryKey::generate());
        let mut as_device = device.public();
        as_device.sign_pub = recovery.public().0;
        assert!(verify_login(&as_device, practice, &nonce, &recovery.proof(practice, &nonce)).is_err());
    }
}
