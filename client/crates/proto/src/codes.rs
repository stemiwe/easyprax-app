//! Text codes a person reads from paper or a screen and types in: the recovery key (14 groups
//! of 4 characters), the pairing code (8 groups of 4) and the sync server's one-time access code
//! for creating a practice (4 groups of 4, 80 random bits, no checksum: the server checks it).
//!
//! Crockford Base32 (`0-9 A-Z` without `I L O U`), 5 bits per character, most significant bit
//! first. A code is `secret ‖ checksum`, where the checksum is the start of
//! `SHA-256(domain ‖ secret)`; it only detects typos, it is not a security feature.
//! Decoding ignores case, spaces and dashes and reads `O` as `0` and `I` / `L` as `1`.

use zeroize::Zeroizing;

use crate::crypto;

/// The 32 characters, in value order.
pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Characters per group.
pub const GROUP_LEN: usize = 4;
/// Groups of a recovery key (32 bytes key + 3 bytes checksum).
pub const RECOVERY_GROUPS: usize = 14;
/// Groups of a pairing code (16 bytes secret + 4 bytes checksum).
pub const PAIRING_GROUPS: usize = 8;

/// Groups of an access code (10 random bytes, no checksum).
pub const ACCESS_CODE_GROUPS: usize = 4;
const ACCESS_CODE_BYTES: usize = 10;
const ACCESS_CODE_HASH_DOMAIN: &[u8] = b"easyprax access-code v1";

pub(crate) const RECOVERY_CODE_DOMAIN: &[u8] = b"easyprax recovery-code v1";
pub(crate) const PAIRING_CODE_DOMAIN: &[u8] = b"easyprax pairing-code v1";

/// Why a typed code was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodeError {
    /// Not the expected number of characters (spaces and dashes not counted).
    #[error("code has {got} characters, expected {expected}")]
    Length {
        /// Characters a complete code has.
        expected: usize,
        /// Characters found.
        got: usize,
    },
    /// A character that is in no code (e.g. `U`, punctuation).
    #[error("invalid character in group {group}")]
    InvalidChar {
        /// Group with the character, counted from 1.
        group: usize,
    },
    /// Well-formed, but mistyped somewhere.
    #[error("checksum does not match: the code contains a typo")]
    Checksum,
}

/// State of one group of a code that is being typed (see [`check_groups`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupStatus {
    /// Nothing typed yet.
    Empty,
    /// Fewer than 4 characters, all valid so far.
    Incomplete,
    /// Contains a character that is in no code.
    Invalid,
    /// 4 valid characters. (A typo that is still a valid character shows only in the checksum.)
    Ok,
}

/// Value of a typed character; `None` if it is in no code.
fn value_of(c: char) -> Option<u8> {
    let c = match c.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        other => other,
    };
    ALPHABET.iter().position(|a| char::from(*a) == c).map(|p| p as u8)
}

/// The significant characters of a typed code: everything except whitespace and dashes.
fn significant(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '\u{2010}'..='\u{2015}'))
}

/// Typing aid: the state of each of the `groups` groups in `text`, without looking at the
/// checksum. Characters beyond the last group are ignored here (decoding reports them).
pub fn check_groups(text: &str, groups: usize) -> Vec<GroupStatus> {
    let mut out = vec![GroupStatus::Empty; groups];
    let mut counts = vec![0usize; groups];
    for (i, c) in significant(text).enumerate() {
        let g = i / GROUP_LEN;
        if g >= groups {
            break;
        }
        counts[g] += 1;
        if value_of(c).is_none() {
            out[g] = GroupStatus::Invalid;
        }
    }
    for (status, count) in out.iter_mut().zip(counts) {
        if *status != GroupStatus::Invalid {
            *status = match count {
                0 => GroupStatus::Empty,
                GROUP_LEN => GroupStatus::Ok,
                _ => GroupStatus::Incomplete,
            };
        }
    }
    out
}

/// Bytes as groups of 4 characters joined by `-`. The bit length must be a multiple of 20.
fn encode(payload: &[u8]) -> Zeroizing<String> {
    assert!((payload.len() * 8).is_multiple_of(5 * GROUP_LEN), "payload must fill whole groups");
    let chars = payload.len() * 8 / 5;
    let mut out = Zeroizing::new(String::with_capacity(chars + chars / GROUP_LEN));
    let (mut acc, mut bits) = (0u32, 0u32);
    for byte in payload {
        acc = (acc << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            if !out.is_empty() && (out.len() + 1).is_multiple_of(GROUP_LEN + 1) {
                out.push('-');
            }
            out.push(char::from(ALPHABET[((acc >> bits) & 31) as usize]));
        }
        acc &= (1 << bits) - 1;
    }
    out
}

/// Typed text back to `len` bytes.
fn decode(text: &str, len: usize) -> Result<Zeroizing<Vec<u8>>, CodeError> {
    let expected = len * 8 / 5;
    let mut out = Zeroizing::new(Vec::with_capacity(len));
    let (mut acc, mut bits, mut got) = (0u32, 0u32, 0usize);
    let mut invalid = None;
    for (i, c) in significant(text).enumerate() {
        got += 1;
        match value_of(c) {
            Some(v) if i < expected => {
                acc = (acc << 5) | u32::from(v);
                bits += 5;
                if bits >= 8 {
                    bits -= 8;
                    out.push((acc >> bits) as u8);
                    acc &= (1 << bits) - 1;
                }
            }
            Some(_) => {}
            None => invalid = invalid.or(Some(i / GROUP_LEN + 1)),
        }
    }
    if got != expected {
        return Err(CodeError::Length { expected, got });
    }
    if let Some(group) = invalid {
        return Err(CodeError::InvalidChar { group });
    }
    Ok(out)
}

/// `secret ‖ checksum` as a code.
pub(crate) fn encode_checked(domain: &[u8], secret: &[u8], checksum_len: usize) -> Zeroizing<String> {
    let mut payload = Zeroizing::new(secret.to_vec());
    payload.extend_from_slice(&crypto::sha256(&[domain, secret])[..checksum_len]);
    encode(&payload)
}

/// A typed code back to the secret, after checking format and checksum.
pub(crate) fn decode_checked(
    domain: &[u8],
    text: &str,
    secret_len: usize,
    checksum_len: usize,
) -> Result<Zeroizing<Vec<u8>>, CodeError> {
    let mut payload = decode(text, secret_len + checksum_len)?;
    let (secret, checksum) = payload.split_at(secret_len);
    if crypto::sha256(&[domain, secret])[..checksum_len] != *checksum {
        return Err(CodeError::Checksum);
    }
    payload.truncate(secret_len);
    Ok(payload)
}

/// A fresh one-time access code for creating a practice on a sync server, e.g.
/// `7K2M-QX9D-...` (4 groups, 80 bits from the OS).
pub fn new_access_code() -> Zeroizing<String> {
    let secret = Zeroizing::new(crypto::random::<ACCESS_CODE_BYTES>());
    encode(secret.as_slice())
}

/// What the server stores of an access code: SHA-256 over the decoded bytes, so case, spaces,
/// dashes and look-alikes (`O`/`0`, `I`/`L`/`1`) do not matter. Malformed text is an error.
pub fn access_code_hash(text: &str) -> Result<[u8; 32], CodeError> {
    let bytes = decode(text, ACCESS_CODE_BYTES)?;
    Ok(crypto::sha256(&[ACCESS_CODE_HASH_DOMAIN, &bytes]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pairing::PairingSecret, RecoveryKey};

    fn fixed_key() -> RecoveryKey {
        let mut bytes = [0u8; 32];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(37).wrapping_add(11);
        }
        RecoveryKey::from_bytes(bytes)
    }

    #[test]
    fn access_codes_are_fresh_readable_and_hash_tolerantly() {
        let a = new_access_code();
        let b = new_access_code();
        assert_ne!(*a, *b);
        let groups: Vec<&str> = a.split('-').collect();
        assert_eq!(groups.len(), ACCESS_CODE_GROUPS);
        assert!(groups.iter().all(|g| g.len() == GROUP_LEN && g.bytes().all(|c| ALPHABET.contains(&c))));
        let hash = access_code_hash(&a).unwrap();
        let sloppy = format!(" {} ", a.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l"));
        assert_eq!(access_code_hash(&sloppy).unwrap(), hash);
        assert_ne!(access_code_hash(&b).unwrap(), hash);
        assert!(matches!(access_code_hash(&a[..a.len() - 1]), Err(CodeError::Length { .. })));
        assert!(matches!(access_code_hash("UUUU-UUUU-UUUU-UUUU"), Err(CodeError::InvalidChar { group: 1 })));
        assert!(access_code_hash("").is_err());
    }

    #[test]
    fn recovery_key_round_trip() {
        for _ in 0..50 {
            let rk = RecoveryKey::generate();
            let text = rk.to_text();
            assert_eq!(text.len(), 14 * 4 + 13);
            let groups: Vec<&str> = text.split('-').collect();
            assert_eq!(groups.len(), RECOVERY_GROUPS);
            assert!(groups.iter().all(|g| g.len() == 4 && g.bytes().all(|c| ALPHABET.contains(&c))));
            assert_eq!(RecoveryKey::from_text(&text).unwrap().expose(), rk.expose());
            assert_eq!(rk.groups().join("-"), *text);
        }
    }

    #[test]
    fn tolerant_of_case_spaces_dashes_and_look_alikes() {
        let rk = fixed_key();
        let text = rk.to_text();
        let lower = text.to_lowercase().replace('-', " ");
        assert_eq!(RecoveryKey::from_text(&lower).unwrap().expose(), rk.expose());
        let packed = text.replace('-', "");
        assert_eq!(RecoveryKey::from_text(&packed).unwrap().expose(), rk.expose());
        let spaced = format!("  {}\n", text.replace('-', " - "));
        assert_eq!(RecoveryKey::from_text(&spaced).unwrap().expose(), rk.expose());

        // A key whose text contains 0 and 1, typed with the look-alike letters.
        let zeros = RecoveryKey::from_bytes([0x00; 32]);
        let ones = RecoveryKey::from_bytes([0x08; 32]); // bit pattern gives many '1'
        for key in [zeros, ones] {
            let t = key.to_text();
            assert!(t.contains('0') || t.contains('1'));
            for typed in [
                t.replace('0', "O").replace('1', "I"),
                t.replace('0', "o").replace('1', "l"),
                t.replace('1', "L"),
            ] {
                assert_eq!(RecoveryKey::from_text(&typed).unwrap().expose(), key.expose());
            }
        }
    }

    #[test]
    fn checksum_catches_every_single_character_typo() {
        let text = fixed_key().to_text();
        let chars: Vec<char> = text.chars().collect();
        let mut tried = 0;
        for i in 0..chars.len() {
            if chars[i] == '-' {
                continue;
            }
            for a in ALPHABET {
                let a = char::from(*a);
                if a == chars[i] {
                    continue;
                }
                let mut typo = chars.clone();
                typo[i] = a;
                let typo: String = typo.into_iter().collect();
                assert_eq!(RecoveryKey::from_text(&typo).unwrap_err(), CodeError::Checksum);
                tried += 1;
            }
        }
        assert_eq!(tried, 56 * 31);
    }

    #[test]
    fn checksum_catches_swapped_groups() {
        let text = fixed_key().to_text();
        let groups: Vec<&str> = text.split('-').collect();
        for i in 0..groups.len() {
            for j in i + 1..groups.len() {
                if groups[i] == groups[j] {
                    continue;
                }
                let mut swapped = groups.clone();
                swapped.swap(i, j);
                assert_eq!(
                    RecoveryKey::from_text(&swapped.join("-")).unwrap_err(),
                    CodeError::Checksum
                );
            }
        }
    }

    #[test]
    fn format_errors() {
        let text = fixed_key().to_text();
        assert_eq!(
            RecoveryKey::from_text(&text[..text.len() - 1]).unwrap_err(),
            CodeError::Length { expected: 56, got: 55 }
        );
        assert_eq!(
            RecoveryKey::from_text(&format!("{}A", *text)).unwrap_err(),
            CodeError::Length { expected: 56, got: 57 }
        );
        let mut bad: Vec<char> = text.chars().collect();
        bad[6] = 'U'; // second group
        let bad: String = bad.into_iter().collect();
        assert_eq!(RecoveryKey::from_text(&bad).unwrap_err(), CodeError::InvalidChar { group: 2 });
        assert_eq!(RecoveryKey::from_text("").unwrap_err(), CodeError::Length { expected: 56, got: 0 });
    }

    #[test]
    fn per_group_aid() {
        use GroupStatus::*;
        assert_eq!(check_groups("", 3), vec![Empty, Empty, Empty]);
        assert_eq!(check_groups("ab12-c", 3), vec![Ok, Incomplete, Empty]);
        assert_eq!(check_groups("ab12 cu", 3), vec![Ok, Invalid, Empty]);
        assert_eq!(check_groups("oIl0-!!!!-ZZZZ-extra", 3), vec![Ok, Invalid, Ok]);
        let text = fixed_key().to_text();
        assert!(check_groups(&text, RECOVERY_GROUPS).iter().all(|s| *s == Ok));
    }

    #[test]
    fn pairing_code_round_trip_and_typos() {
        let secret = PairingSecret::generate();
        let code = secret.to_code();
        assert_eq!(code.split('-').count(), PAIRING_GROUPS);
        assert_eq!(code.len(), 8 * 4 + 7);
        let back = PairingSecret::from_code(&code.to_lowercase().replace('-', " ")).unwrap();
        assert_eq!(back.ticket(), secret.ticket());
        // A recovery key is not a pairing code and vice versa.
        assert!(matches!(
            PairingSecret::from_code(&fixed_key().to_text()),
            Err(CodeError::Length { .. })
        ));
        let mut typo: Vec<char> = code.chars().collect();
        typo[0] = if typo[0] == 'Z' { 'Y' } else { 'Z' };
        let typo: String = typo.into_iter().collect();
        assert_eq!(PairingSecret::from_code(&typo).unwrap_err(), CodeError::Checksum);
    }
}
