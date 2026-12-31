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
/// Cap on a single uploaded encrypted auto-backup snapshot (64 MiB).
pub const MAX_AUTO_BACKUP_BYTES: usize = 64 * 1024 * 1024;

/// GFS retention daily tier: newest 7 daily snapshots kept.
pub const GFS_DAILY_KEEP: usize = 7;
/// GFS retention weekly tier: up to 4 distinct older ISO weeks kept.
pub const GFS_WEEKLY_KEEP: usize = 4;
/// GFS retention monthly tier: up to 12 distinct older calendar months kept.
pub const GFS_MONTHLY_KEEP: usize = 12;

/// Checks `YYYY-MM-DD` (exact 10 ASCII bytes, valid calendar day between 2000-01-01 and 2199-12-31).
pub fn is_valid_backup_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let Ok(y) = s[0..4].parse::<i32>() else { return false };
    let Ok(m) = s[5..7].parse::<u32>() else { return false };
    let Ok(d) = s[8..10].parse::<u32>() else { return false };
    if !(2000..=2199).contains(&y) || !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    d <= days_in_month(y, m)
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap(y) { 29 } else { 28 },
        _ => 0,
    }
}

/// Civil date -> days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - if m <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// ISO-8601 week key `(iso_year, iso_week)` for a valid `YYYY-MM-DD` date.
fn iso_week_key(s: &str) -> (i32, u32) {
    let y: i32 = s[0..4].parse().unwrap_or(2000);
    let m: u32 = s[5..7].parse().unwrap_or(1);
    let d: u32 = s[8..10].parse().unwrap_or(1);
    let days = days_from_civil(y, m, d);
    // 1970-01-01 was Thursday (ISO weekday 4 -> index 3 in 0=Mon..6=Sun).
    let dow = (days + 3).rem_euclid(7);
    // Thursday of the same ISO week determines the ISO week-numbering year.
    let thursday = days + (3 - dow);
    // Find Jan 1 of candidate year around `y`
    let mut iso_year = y;
    let jan1_next = days_from_civil(y + 1, 1, 1);
    let jan1_cur = days_from_civil(y, 1, 1);
    if thursday >= jan1_next {
        iso_year = y + 1;
    } else if thursday < jan1_cur {
        iso_year = y - 1;
    }
    let jan1 = days_from_civil(iso_year, 1, 1);
    let week = ((thursday - jan1) / 7) as u32 + 1;
    (iso_year, week)
}

/// Grandfather-Father-Son (GFS) backup pruning:
/// - Keeps the 7 newest backup dates (daily tier).
/// - Among older backups, keeps the newest backup per ISO week for up to 4 distinct weeks (weekly tier).
/// - Among remaining older backups, keeps the newest backup per calendar month for up to 12 distinct months (monthly tier).
/// Returns the sorted list of backup dates to **delete** (never deletes the sole remaining backup).
pub fn prune_backup_dates(dates: &[String]) -> Vec<String> {
    use std::collections::BTreeSet;

    let mut valid: Vec<String> = dates.iter().filter(|d| is_valid_backup_date(d)).cloned().collect();
    valid.sort();
    valid.dedup();
    if valid.len() <= GFS_DAILY_KEEP {
        return Vec::new();
    }
    // Newest first.
    valid.reverse();

    let mut keep = BTreeSet::new();
    let mut kept_weeks = BTreeSet::new();
    let mut kept_months = BTreeSet::new();

    // 1. Daily tier: newest 7 snapshots.
    for d in valid.iter().take(GFS_DAILY_KEEP) {
        keep.insert(d.clone());
    }

    // 2. Weekly tier: up to 4 distinct ISO weeks (newest snapshot per week) among older backups.
    let mut remaining = Vec::new();
    for d in valid.iter().skip(GFS_DAILY_KEEP) {
        let wk = iso_week_key(d);
        if kept_weeks.len() < GFS_WEEKLY_KEEP && !kept_weeks.contains(&wk) {
            kept_weeks.insert(wk);
            keep.insert(d.clone());
        } else {
            remaining.push(d);
        }
    }

    // 3. Monthly tier: up to 12 distinct calendar months (newest snapshot per month) among remaining older backups.
    for d in remaining {
        let month = &d[0..7]; // "YYYY-MM"
        if kept_months.len() < GFS_MONTHLY_KEEP && !kept_months.contains(month) {
            kept_months.insert(month.to_string());
            keep.insert(d.clone());
        }
    }

    let mut prune: Vec<String> = valid.into_iter().filter(|d| !keep.contains(d)).collect();
    prune.sort();
    prune
}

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

    #[test]
    fn gfs_pruning_keeps_7_daily_4_weekly_12_monthly() {
        assert!(is_valid_backup_date("2026-12-31"));
        assert!(is_valid_backup_date("2024-02-29"));
        assert!(!is_valid_backup_date("2026-02-29"));
        assert!(!is_valid_backup_date("2026-13-01"));
        assert!(!is_valid_backup_date("../evil"));

        // 7 or fewer backups: nothing pruned.
        let small: Vec<String> = (1..=7).map(|d| format!("2026-12-{d:02}")).collect();
        assert!(prune_backup_dates(&small).is_empty());

        // Generate 400 consecutive daily dates ending 2026-12-31.
        let mut dates = Vec::new();
        let mut y = 2025i32;
        let mut m = 11u32;
        let mut d = 27u32;
        for _ in 0..400 {
            dates.push(format!("{y:04}-{m:02}-{d:02}"));
            d += 1;
            if d > days_in_month(y, m) {
                d = 1;
                m += 1;
                if m > 12 {
                    m = 1;
                    y += 1;
                }
            }
        }
        let pruned = prune_backup_dates(&dates);
        let kept_count = dates.len() - pruned.len();
        assert_eq!(kept_count, GFS_DAILY_KEEP + GFS_WEEKLY_KEEP + GFS_MONTHLY_KEEP, "expected 23 kept snapshots");
        for newest in &dates[dates.len() - 7..] {
            assert!(!pruned.contains(newest), "newest daily {newest} must be kept");
        }
    }
}
