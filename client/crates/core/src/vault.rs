//! The vault (design sections 4 and 8): `vault.json` holds the Argon2id salt and parameters and, wrapped with
//! XChaCha20-Poly1305 under the passphrase-derived vault key, everything this installation must keep secret:
//! the database key, the device's secret keys, and during a setup the recovery key. Nothing secret is ever in
//! the file in clear; changing the passphrase rewraps only this file.

use std::fs;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{err, fail, internal, Result};
use crate::util::{b64, random, unb64};

const FILE: &str = "vault.json";
/// AAD of version 1 files (constant). Version 2 binds state, KDF parameters and salt as well: see [`aad`].
const AAD_V1: &[u8] = b"easyprax vault v1";
const AAD_V2: &[u8] = b"easyprax vault v2";
pub(crate) const MIN_PASSPHRASE_CHARS: usize = 12;

/// Argon2id cost. Stored in the vault file, so it can grow later without breaking old vaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Passes.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

impl KdfParams {
    /// Desktop: 256 MiB, 3 passes (design section 2).
    pub const DESKTOP: KdfParams = KdfParams { m_kib: 256 * 1024, t: 3, p: 1 };
    /// Tiny parameters for tests only: no protection at all.
    pub const INSECURE_TEST: KdfParams = KdfParams { m_kib: 32, t: 1, p: 1 };
}

/// Where a vault stands; in clear in the file, so a start without passphrase knows what to offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VaultState {
    /// A practice is set up.
    Ready,
    /// `setup_begin` ran, the recovery key is not confirmed yet (it is inside the encrypted payload).
    Setup,
    /// A pairing join is running; its secret lives in memory only, so it cannot go on after a restart.
    Joining,
    /// A recovery was started: the device keys exist, the device may or may not be in the registry yet.
    Recovering,
}

impl VaultState {
    /// A practice (or its confirmed-to-be setup) lives here, as opposed to an unfinished join or recovery.
    pub(crate) fn established(self) -> bool {
        matches!(self, VaultState::Ready | VaultState::Setup)
    }

    fn tag(self) -> u8 {
        match self {
            VaultState::Ready => 1,
            VaultState::Setup => 2,
            VaultState::Joining => 3,
            VaultState::Recovering => 4,
        }
    }
}

/// What the payload's authentication covers besides the payload: the state shown in clear, the KDF
/// parameters and the salt. Changing any of them in the file makes the vault fail to open.
fn aad(state: VaultState, kdf: KdfParams, salt: &[u8]) -> Vec<u8> {
    let mut out = AAD_V2.to_vec();
    out.push(state.tag());
    for n in [kdf.m_kib, kdf.t, kdf.p] {
        out.extend_from_slice(&n.to_be_bytes());
    }
    out.extend_from_slice(&(salt.len() as u32).to_be_bytes());
    out.extend_from_slice(salt);
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct VaultFile {
    v: u32,
    pub(crate) state: VaultState,
    alg: String,
    kdf: KdfParams,
    salt: String,
    nonce: String,
    ct: String,
}

/// A setup that waits for the user to confirm two groups of the recovery key.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct PendingSetup {
    pub(crate) recovery_key: String,
    pub(crate) confirm: [usize; 2],
    pub(crate) practice_name: String,
}

/// The secret content of the vault.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct VaultPayload {
    /// SQLCipher raw key, base64 of 32 bytes.
    pub(crate) db_key: String,
    /// `DeviceKeys::to_vault_bytes`, base64.
    pub(crate) device_keys: String,
    pub(crate) practice_id: String,
    /// Hash of the founding registry entry (base64): what every registry fetched later must start with.
    pub(crate) founding_pin: String,
    #[serde(default)]
    pub(crate) setup: Option<PendingSetup>,
}

impl Drop for VaultPayload {
    fn drop(&mut self) {
        self.db_key.zeroize();
        self.device_keys.zeroize();
    }
}

impl Drop for PendingSetup {
    fn drop(&mut self) {
        self.recovery_key.zeroize();
    }
}

pub(crate) type VaultKey = Zeroizing<[u8; 32]>;

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// The vault file, if there is one. An unreadable file is an error, never "no vault": it must not be overwritten.
pub(crate) fn read(dir: &Path) -> Result<Option<VaultFile>> {
    let text = match fs::read_to_string(path(dir)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let file: VaultFile = serde_json::from_str(&text)
        .map_err(|_| err("vault_damaged", "Die Schlüsseldatei (vault.json) ist beschädigt und lässt sich nicht lesen."))?;
    if !(1..=2).contains(&file.v) || file.alg != "argon2id" {
        return fail("vault_damaged", "Die Schlüsseldatei stammt von einer neueren Version von easyPrax. Bitte easyPrax aktualisieren.");
    }
    Ok(Some(file))
}

const MAX_ARGON2_M_KIB: u32 = 4 * 1024 * 1024;
const MAX_ARGON2_T: u32 = 64;
const MAX_ARGON2_P: u32 = 16;

pub(crate) fn derive(passphrase: &str, kdf: KdfParams, salt: &[u8]) -> Result<VaultKey> {
    if kdf.m_kib > MAX_ARGON2_M_KIB || kdf.t > MAX_ARGON2_T || kdf.p > MAX_ARGON2_P {
        return fail("vault_damaged", "Die Schlüsseldatei (vault.json) enthält unzulässige Argon2-Parameter.");
    }
    let params = Params::new(kdf.m_kib, kdf.t, kdf.p, Some(32)).map_err(|e| internal(format!("Argon2-Parameter ({e})")))?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), salt, key.as_mut_slice())
        .map_err(|e| internal(format!("Argon2 ({e})")))?;
    Ok(key)
}

impl VaultFile {
    /// The vault key for this passphrase (slow: Argon2id). Says nothing yet about whether it is right.
    pub(crate) fn derive(&self, passphrase: &str) -> Result<VaultKey> {
        let salt = unb64(&self.salt).ok_or_else(|| internal("vault salt"))?;
        derive(passphrase, self.kdf, &salt)
    }

    /// Opens the payload; `wrong_passphrase` when the key does not fit.
    pub(crate) fn open(&self, key: &VaultKey) -> Result<VaultPayload> {
        let wrong = || err("wrong_passphrase", "Das Passwort stimmt nicht.");
        let nonce: [u8; 24] = unb64(&self.nonce).and_then(|n| n.try_into().ok()).ok_or_else(|| internal("vault nonce"))?;
        let ct = unb64(&self.ct).ok_or_else(|| internal("vault content"))?;
        let salt = unb64(&self.salt).ok_or_else(|| internal("vault salt"))?;
        let aad = if self.v == 1 { AAD_V1.to_vec() } else { aad(self.state, self.kdf, &salt) };
        let cipher = XChaCha20Poly1305::new((&**key).into());
        let plain = Zeroizing::new(
            cipher.decrypt(&XNonce::from(nonce), Payload { msg: &ct, aad: &aad }).map_err(|_| wrong())?,
        );
        serde_json::from_slice(&plain).map_err(|_| internal("vault payload"))
    }

    fn sealed(state: VaultState, kdf: KdfParams, salt: &[u8], key: &VaultKey, payload: &VaultPayload) -> Result<VaultFile> {
        let plain = Zeroizing::new(serde_json::to_vec(payload)?);
        let nonce: [u8; 24] = random()?;
        let cipher = XChaCha20Poly1305::new((&**key).into());
        let ct = cipher
            .encrypt(&XNonce::from(nonce), Payload { msg: &plain, aad: &aad(state, kdf, salt) })
            .map_err(|_| internal("vault encryption"))?;
        Ok(VaultFile { v: 2, state, alg: "argon2id".into(), kdf, salt: b64(salt), nonce: b64(&nonce), ct: b64(&ct) })
    }

    /// The same vault with new content or state, under the same key and salt (fresh nonce).
    pub(crate) fn with_payload(&self, state: VaultState, key: &VaultKey, payload: &VaultPayload) -> Result<VaultFile> {
        let salt = unb64(&self.salt).ok_or_else(|| internal("vault salt"))?;
        Self::sealed(state, self.kdf, &salt, key, payload)
    }
}

/// A new vault under a new salt. Returns the file (not yet written) and its key.
pub(crate) fn create(passphrase: &str, kdf: KdfParams, state: VaultState, payload: &VaultPayload) -> Result<(VaultFile, VaultKey)> {
    let salt: [u8; 16] = random()?;
    let key = derive(passphrase, kdf, &salt)?;
    Ok((VaultFile::sealed(state, kdf, &salt, &key, payload)?, key))
}

/// Writes the vault atomically: temp file, fsync, rename, fsync of the directory.
pub(crate) fn write(dir: &Path, file: &VaultFile) -> Result<()> {
    crate::util::create_private_dir(dir)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    crate::util::write_private_file(&tmp, serde_json::to_string_pretty(file)?.as_bytes())?;
    fs::rename(&tmp, path(dir))?;
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

pub(crate) fn delete(dir: &Path) -> Result<()> {
    match fs::remove_file(path(dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// A simple strength estimate (length, character classes, variety); the same rule as the UI mock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Strength {
    pub(crate) score: u8,
    pub(crate) ok: bool,
    pub(crate) hint: String,
}

pub(crate) fn strength(passphrase: &str) -> Strength {
    let n = passphrase.chars().count();
    let classes = [
        passphrase.chars().any(char::is_lowercase),
        passphrase.chars().any(char::is_uppercase),
        passphrase.chars().any(|c| c.is_ascii_digit()),
        passphrase.chars().any(|c| !c.is_alphabetic() && !c.is_ascii_digit()),
    ]
    .iter()
    .filter(|c| **c)
    .count();
    let distinct = passphrase.to_lowercase().chars().collect::<std::collections::BTreeSet<_>>().len();
    let mut score: u8 = if n >= 20 && classes >= 2 {
        4
    } else if n >= 16 || (n >= MIN_PASSPHRASE_CHARS && classes >= 3) {
        3
    } else if n >= MIN_PASSPHRASE_CHARS {
        2
    } else if n >= 8 {
        1
    } else {
        0
    };
    if distinct < 6 && score > 1 {
        score = 1;
    }
    let ok = n >= MIN_PASSPHRASE_CHARS && score >= 2;
    let hint = if n == 0 {
        String::new()
    } else if n < MIN_PASSPHRASE_CHARS {
        format!("Noch {} Zeichen: mindestens {MIN_PASSPHRASE_CHARS} Zeichen.", MIN_PASSPHRASE_CHARS - n)
    } else if !ok {
        "Zu einfach: mehr verschiedene Zeichen verwenden.".into()
    } else if score < 3 {
        "In Ordnung. Stärker wird sie mit mehreren Wörtern, Ziffern oder Zeichen.".into()
    } else if score < 4 {
        "Gut.".into()
    } else {
        "Sehr gut.".into()
    };
    Strength { score, ok, hint }
}

pub(crate) fn check_passphrase(passphrase: &str) -> Result<()> {
    if strength(passphrase).ok {
        Ok(())
    } else {
        fail("weak_passphrase", "Das Passwort ist zu schwach: mindestens 12 Zeichen, nicht nur ein paar gleiche.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload() -> VaultPayload {
        VaultPayload {
            db_key: b64(&[7u8; 32]),
            device_keys: b64(&[1u8; 81]),
            practice_id: "p".into(),
            founding_pin: b64(&[2u8; 32]),
            setup: Some(PendingSetup { recovery_key: "ABCD-EFGH".into(), confirm: [1, 5], practice_name: "Praxis Geheim".into() }),
        }
    }

    #[test]
    fn open_wrong_passphrase_and_rewrap() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(dir.path()).unwrap().is_none());
        let (file, key) = create("richtige passphrase 1", KdfParams::INSECURE_TEST, VaultState::Setup, &payload()).unwrap();
        write(dir.path(), &file).unwrap();

        let on_disk = fs::read_to_string(dir.path().join(FILE)).unwrap();
        for secret in ["ABCD-EFGH", "Praxis Geheim", &b64(&[7u8; 32])] {
            assert!(!on_disk.contains(secret), "secret in clear in the vault file");
        }
        assert!(!dir.path().join("vault.json.tmp").exists());

        let file = read(dir.path()).unwrap().unwrap();
        assert_eq!(file.state, VaultState::Setup);
        let opened = file.open(&file.derive("richtige passphrase 1").unwrap()).unwrap();
        assert_eq!(opened.db_key, payload().db_key);
        assert_eq!(opened.setup.as_ref().unwrap().confirm, [1, 5]);
        assert_eq!(file.open(&file.derive("falsche passphrase 1").unwrap()).err().unwrap().code, "wrong_passphrase");

        // Same key, new content and state.
        let mut next = payload();
        next.setup = None;
        let file2 = file.with_payload(VaultState::Ready, &key, &next).unwrap();
        write(dir.path(), &file2).unwrap();
        let file2 = read(dir.path()).unwrap().unwrap();
        assert_eq!(file2.state, VaultState::Ready);
        assert!(file2.open(&key).unwrap().setup.is_none());

        // New passphrase: new salt and key, same payload.
        let (file3, key3) = create("eine andere passphrase", KdfParams::INSECURE_TEST, VaultState::Ready, &next).unwrap();
        write(dir.path(), &file3).unwrap();
        let file3 = read(dir.path()).unwrap().unwrap();
        assert!(file3.open(&key).is_err());
        assert_eq!(file3.open(&key3).unwrap().db_key, next.db_key);
        assert!(file3.open(&file3.derive("eine andere passphrase").unwrap()).is_ok());
    }

    #[test]
    fn state_kdf_and_salt_are_authenticated() {
        let (file, key) = create("richtige passphrase 1", KdfParams::INSECURE_TEST, VaultState::Ready, &payload()).unwrap();
        assert!(file.open(&key).is_ok());
        // Someone edits the clear part of the file: the vault no longer opens, instead of being taken
        // for an unfinished join that may be thrown away.
        for state in [VaultState::Joining, VaultState::Recovering, VaultState::Setup] {
            let mut forged = file.clone();
            forged.state = state;
            assert!(forged.open(&key).is_err(), "{state:?}");
        }
        let mut forged = file.clone();
        forged.kdf.t += 1;
        assert!(forged.open(&key).is_err());
        let mut forged = file.clone();
        forged.salt = b64(&[0u8; 16]);
        assert!(forged.open(&key).is_err());
        // Files written before the AAD covered these (version 1) still open.
        let plain = serde_json::to_vec(&payload()).unwrap();
        let nonce = [5u8; 24];
        let ct = XChaCha20Poly1305::new((&*key).into()).encrypt(&XNonce::from(nonce), Payload { msg: &plain, aad: AAD_V1 }).unwrap();
        let old = VaultFile { v: 1, nonce: b64(&nonce), ct: b64(&ct), ..file.clone() };
        assert_eq!(old.open(&key).unwrap().practice_id, "p");
    }

    #[test]
    fn damaged_file_is_an_error_not_a_missing_vault() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), "{ not json").unwrap();
        assert_eq!(read(dir.path()).unwrap_err().code, "vault_damaged");
    }

    #[test]
    fn argon2_params_are_capped() {
        let salt = [7u8; 16];
        for bad in [
            KdfParams { m_kib: MAX_ARGON2_M_KIB + 1, t: 1, p: 1 },
            KdfParams { m_kib: 32, t: MAX_ARGON2_T + 1, p: 1 },
            KdfParams { m_kib: 32, t: 1, p: MAX_ARGON2_P + 1 },
        ] {
            assert_eq!(derive("passphrase", bad, &salt).unwrap_err().code, "vault_damaged", "{bad:?}");
        }
    }

    #[test]
    fn strength_rules() {
        assert_eq!(strength("").score, 0);
        assert!(!strength("kurz").ok);
        assert!(strength("elf zeichen").hint.contains("Noch 1 Zeichen"));
        assert!(!strength("aaaaaaaaaaaaaaaa").ok, "few distinct characters");
        let fine = strength("zwölf zeichen");
        assert!(fine.ok && fine.score == 2);
        assert_eq!(strength("Korrekt Pferd 7 Batterie!").score, 4);
        assert_eq!(strength("demo-passphrase-2026").score, 4);
        assert!(check_passphrase("demo-passphrase-2026").is_ok());
        assert_eq!(check_passphrase("111111111111").unwrap_err().code, "weak_passphrase");
    }
}
