//! Bundled offline Austrian German (`de_AT`) + psychotherapy spellchecker.
//!
//! Embeds the zstd-compressed `de_AT` Hunspell dictionary (LibreOffice `de_AT_frami` converted to UTF-8
//! with Austrian psychotherapy terminology appended, ~0.95 MB compressed):
//! 1. On Linux, [`extract_hunspell_dict`] unpacks `de_AT.{dic,aff}` into `<data_dir>/hunspell/` before
//!    WebKitGTK initializes so native browser/WebView spellcheck works offline with `de_AT` + therapy terms.
//! 2. Cross-platform (Linux, Windows, tests), [`check_text`] runs an in-process reverse-affix Hunspell
//!    checker with compound splitting, Austrian gender-colon handling (`Klient:innen`), and edit-distance
//!    suggestions — zero network, zero external binaries.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DE_AT_AFF_ZST: &[u8] = include_bytes!("../data/de_AT.aff.zst");
const DE_AT_DIC_ZST: &[u8] = include_bytes!("../data/de_AT.dic.zst");
const DICT_STAMP: &str = "de_AT-frami-2026-12-31-v1\n";

/// Maximum characters scanned per `spellcheck_check` call.
const MAX_TEXT_CHARS: usize = 40_000;
/// Maximum flagged errors returned per call.
const MAX_ERRORS: usize = 80;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SpellcheckArgs {
    #[serde(default)]
    pub(crate) text: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct AutocorrectArgs {
    #[serde(default)]
    pub(crate) word: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpellError {
    pub word: String,
    /// UTF-16 code-unit offset in the input string (matches JS `string.slice` / DOM `Range`).
    pub start: usize,
    /// UTF-16 code-unit end offset (exclusive).
    pub end: usize,
    pub suggestions: Vec<String>,
}

/// Extracts the bundled `de_AT` Hunspell dictionary into `<data_dir>/hunspell/` (idempotent).
pub fn extract_hunspell_dict(data_dir: &Path) -> io::Result<PathBuf> {
    let dir = data_dir.join("hunspell");
    let aff_path = dir.join("de_AT.aff");
    let dic_path = dir.join("de_AT.dic");
    let stamp_path = dir.join(".stamp");
    if aff_path.is_file() && dic_path.is_file() {
        if let Ok(stamp) = fs::read_to_string(&stamp_path) {
            if stamp == DICT_STAMP {
                return Ok(dir);
            }
        }
    }
    fs::create_dir_all(&dir)?;
    let aff = zstd::stream::decode_all(DE_AT_AFF_ZST)?;
    let dic = zstd::stream::decode_all(DE_AT_DIC_ZST)?;
    fs::write(&aff_path, aff)?;
    fs::write(&dic_path, dic)?;
    fs::write(&stamp_path, DICT_STAMP)?;
    Ok(dir)
}

#[derive(Clone)]
struct AffixRule {
    flag: char,
    cross: bool,
    strip: String,
    cond: String,
}

struct Dictionary {
    /// Exact-case stem -> Hunspell flag characters (empty string if none).
    stems: HashMap<String, String>,
    /// Lowercase stem -> canonical casing (for case-insensitive checks & suggestions).
    lower: HashMap<String, String>,
    /// Suffix rules grouped by added suffix string.
    sfx_by_add: HashMap<String, Vec<AffixRule>>,
    /// Prefix rules grouped by added prefix string.
    pfx_by_add: HashMap<String, Vec<AffixRule>>,
    max_sfx_len: usize,
    max_pfx_len: usize,
}

static DICT: OnceLock<Dictionary> = OnceLock::new();

fn dict() -> &'static Dictionary {
    DICT.get_or_init(Dictionary::load)
}

impl Dictionary {
    fn load() -> Self {
        let aff_bytes = zstd::stream::decode_all(DE_AT_AFF_ZST).expect("bundled de_AT.aff.zst");
        let dic_bytes = zstd::stream::decode_all(DE_AT_DIC_ZST).expect("bundled de_AT.dic.zst");
        let aff_text = String::from_utf8_lossy(&aff_bytes);
        let dic_text = String::from_utf8_lossy(&dic_bytes);

        let mut sfx_by_add: HashMap<String, Vec<AffixRule>> = HashMap::new();
        let mut pfx_by_add: HashMap<String, Vec<AffixRule>> = HashMap::new();
        let mut cross_flags: HashMap<(bool, char), bool> = HashMap::new();
        let mut max_sfx_len = 0usize;
        let mut max_pfx_len = 0usize;

        for raw in aff_text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 4 && (parts[0] == "SFX" || parts[0] == "PFX") {
                if let Some(flag) = parts[1].chars().next() {
                    cross_flags.insert((parts[0] == "SFX", flag), parts[2] == "Y");
                }
            } else if parts.len() >= 5 && (parts[0] == "SFX" || parts[0] == "PFX") {
                let is_sfx = parts[0] == "SFX";
                let Some(flag) = parts[1].chars().next() else { continue };
                let strip = if parts[2] == "0" { String::new() } else { parts[2].to_string() };
                let add_raw = parts[3].split('/').next().unwrap_or("");
                let add = if add_raw == "0" { String::new() } else { add_raw.to_string() };
                let cond = parts[4].to_string();
                let cross = *cross_flags.get(&(is_sfx, flag)).unwrap_or(&false);
                let rule = AffixRule { flag, cross, strip, cond };
                if is_sfx {
                    max_sfx_len = max_sfx_len.max(add.len());
                    sfx_by_add.entry(add).or_default().push(rule);
                } else {
                    max_pfx_len = max_pfx_len.max(add.len());
                    pfx_by_add.entry(add).or_default().push(rule);
                }
            }
        }

        let mut stems = HashMap::with_capacity(270_000);
        let mut lower = HashMap::with_capacity(270_000);
        for (idx, raw) in dic_text.lines().enumerate() {
            if idx == 0 {
                continue;
            }
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('\t') {
                continue;
            }
            let (word, flags) = match line.split_once('/') {
                Some((w, f)) => (w.trim(), f.trim()),
                None => (line, ""),
            };
            if word.is_empty() {
                continue;
            }
            let entry = stems.entry(word.to_string()).or_insert_with(String::new);
            for ch in flags.chars() {
                if !entry.contains(ch) {
                    entry.push(ch);
                }
            }
            lower.entry(word.to_lowercase()).or_insert_with(|| word.to_string());
        }

        Self { stems, lower, sfx_by_add, pfx_by_add, max_sfx_len, max_pfx_len }
    }

    fn has_stem(&self, word: &str, flag: Option<char>) -> bool {
        let check_entry = |f: &str| match flag {
            None => true,
            Some(c) => f.contains(c),
        };
        if let Some(f) = self.stems.get(word) {
            if check_entry(f) {
                return true;
            }
        }
        // Sentence-initial capitalization: check lowercase form when `word` is Titlecase.
        if is_titlecase(word) {
            let lo = word.to_lowercase();
            if let Some(f) = self.stems.get(&lo) {
                if check_entry(f) {
                    return true;
                }
            }
        }
        false
    }

    fn matches_simple(&self, word: &str) -> bool {
        if self.has_stem(word, None) {
            return true;
        }
        if self.matches_suffix(word, None) {
            return true;
        }
        if self.matches_prefix(word) {
            return true;
        }
        false
    }

    fn matches_suffix(&self, word: &str, required_pfx_flag: Option<char>) -> bool {
        let bytes = word.as_bytes();
        let max_len = self.max_sfx_len.min(bytes.len());
        for len in 0..=max_len {
            let split = bytes.len() - len;
            if !word.is_char_boundary(split) {
                continue;
            }
            let add = &word[split..];
            let Some(rules) = self.sfx_by_add.get(add) else { continue };
            let base = &word[..split];
            for rule in rules {
                if required_pfx_flag.is_some() && !rule.cross {
                    continue;
                }
                let candidate = if rule.strip.is_empty() {
                    base.to_string()
                } else {
                    format!("{base}{}", rule.strip)
                };
                if !cond_matches_suffix(&candidate, &rule.cond) {
                    continue;
                }
                if self.has_stem(&candidate, Some(rule.flag))
                    && required_pfx_flag.is_none_or(|pf| self.has_stem(&candidate, Some(pf)))
                {
                    return true;
                }
            }
        }
        false
    }

    fn matches_prefix(&self, word: &str) -> bool {
        let bytes = word.as_bytes();
        let max_len = self.max_pfx_len.min(bytes.len());
        for len in 1..=max_len {
            if !word.is_char_boundary(len) {
                continue;
            }
            let add = &word[..len];
            let Some(rules) = self.pfx_by_add.get(add) else { continue };
            let rest = &word[len..];
            for rule in rules {
                let candidate = if rule.strip.is_empty() {
                    rest.to_string()
                } else {
                    format!("{}{rest}", rule.strip)
                };
                if !cond_matches_prefix(&candidate, &rule.cond) {
                    continue;
                }
                if self.has_stem(&candidate, Some(rule.flag)) {
                    return true;
                }
                if rule.cross && self.matches_suffix(&candidate, Some(rule.flag)) {
                    return true;
                }
            }
        }
        // Also try lowercase version of Titlecase words for prefixes like "Ge..." -> "ge..."
        if is_titlecase(word) {
            let lo = word.to_lowercase();
            let lo_bytes = lo.as_bytes();
            let max_lo = self.max_pfx_len.min(lo_bytes.len());
            for len in 1..=max_lo {
                if !lo.is_char_boundary(len) {
                    continue;
                }
                let add = &lo[..len];
                let Some(rules) = self.pfx_by_add.get(add) else { continue };
                let rest = &lo[len..];
                for rule in rules {
                    let candidate = if rule.strip.is_empty() {
                        rest.to_string()
                    } else {
                        format!("{}{rest}", rule.strip)
                    };
                    if !cond_matches_prefix(&candidate, &rule.cond) {
                        continue;
                    }
                    if self.has_stem(&candidate, Some(rule.flag))
                        || (rule.cross && self.matches_suffix(&candidate, Some(rule.flag)))
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn matches_compound(&self, word: &str, depth: u8) -> bool {
        if depth > 2 {
            return false;
        }
        let chars: Vec<(usize, char)> = word.char_indices().collect();
        if chars.len() < 7 {
            return false;
        }
        // Try splitting into a valid left component (>= 3 chars) + optional Fugenlaut + right component (>= 3 chars).
        for split_idx in 3..=(chars.len() - 3) {
            let byte_pos = chars[split_idx].0;
            let left = &word[..byte_pos];
            let right_raw = &word[byte_pos..];
            if !self.is_valid_compound_part(left) {
                continue;
            }
            for fuga in ["", "s", "es", "n", "en"] {
                let Some(rest) = right_raw.strip_prefix(fuga) else { continue };
                if rest.chars().count() < 3 {
                    continue;
                }
                let rest_cap = capitalize_first(rest);
                if self.matches_simple(rest)
                    || self.matches_simple(&rest_cap)
                    || (depth < 2 && (self.matches_compound(rest, depth + 1) || self.matches_compound(&rest_cap, depth + 1)))
                {
                    return true;
                }
            }
        }
        false
    }

    fn is_valid_compound_part(&self, part: &str) -> bool {
        if self.stems.contains_key(part) || self.lower.contains_key(&part.to_lowercase()) {
            return true;
        }
        // Common truncated linking stems in German (e.g. "Schul-" from "Schule", "Therapie-" etc.)
        let with_e = format!("{part}e");
        self.stems.contains_key(&with_e) || self.lower.contains_key(&with_e.to_lowercase())
    }

    fn is_correct(&self, word: &str) -> bool {
        if word.chars().count() <= 1 {
            return true;
        }
        // Gender-inclusive Austrian forms: Klient:in, Klient:innen, Therapeut*in, Klient/innen
        if let Some((base, suffix)) = split_gender_form(word) {
            let sfx_ok = matches!(suffix.to_lowercase().as_str(), "in" | "innen" | "r" | "n" | "en" | "e" | "s" | "m");
            if sfx_ok && (self.is_correct(base) || self.is_correct(&format!("{base}in")) || self.is_correct(&format!("{base}e"))) {
                return true;
            }
        }
        // Hyphenated compounds: check each part.
        if word.contains('-') {
            let parts: Vec<&str> = word.split('-').filter(|p| !p.is_empty()).collect();
            if parts.len() >= 2 && parts.iter().all(|p| p.chars().count() <= 2 || self.is_correct(p)) {
                return true;
            }
        }
        if self.matches_simple(word) {
            return true;
        }
        // Accept lowercase spelling of nouns only when checking lowercase? No: enforce standard German capitalization,
        // but allow case-insensitive match for exact dictionary entries in ALL-CAPS or mixed brand names.
        if self.matches_compound(word, 0) {
            return true;
        }
        false
    }

    fn suggest(&self, word: &str, limit: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut push = |cand: String| {
            if out.len() < limit && seen.insert(cand.clone()) {
                out.push(cand);
            }
        };

        // 1. Capitalization fix (very common in German!).
        let cap = capitalize_first(word);
        if cap != word && self.is_correct(&cap) {
            push(cap);
        }
        let lo = word.to_lowercase();
        if lo != word && self.is_correct(&lo) {
            push(lo.clone());
        }
        if let Some(canon) = self.lower.get(&lo) {
            if canon != word {
                push(canon.clone());
            }
        }

        // 2. Edit distance 1 candidates (delete, transpose, replace, insert).
        const ALPHABET: &[char] = &[
            'e', 'n', 'i', 's', 'r', 'a', 't', 'd', 'h', 'u', 'l', 'c', 'g', 'm', 'o', 'b', 'w', 'f', 'k', 'z', 'p', 'v', 'ä', 'ö', 'ü', 'ß',
            'j', 'y', 'x', 'q',
        ];
        let chars: Vec<char> = word.chars().collect();
        if chars.len() > 28 {
            return out;
        }

        let mut try_cand = |cand: String| -> bool {
            if out.len() >= limit {
                return true;
            }
            if !seen.contains(&cand) && self.matches_simple(&cand) {
                seen.insert(cand.clone());
                out.push(cand);
            }
            out.len() >= limit
        };

        // Transpositions (adjacent swap)
        for i in 0..chars.len().saturating_sub(1) {
            let mut v = chars.clone();
            v.swap(i, i + 1);
            if try_cand(v.into_iter().collect()) {
                return out;
            }
        }
        // Deletions
        for i in 0..chars.len() {
            let mut v = Vec::with_capacity(chars.len() - 1);
            v.extend_from_slice(&chars[..i]);
            v.extend_from_slice(&chars[i + 1..]);
            if try_cand(v.into_iter().collect()) {
                return out;
            }
        }
        // Substitutions
        for i in 0..chars.len() {
            let orig = chars[i];
            for &ch in ALPHABET {
                let c = if i == 0 && orig.is_uppercase() { ch.to_uppercase().next().unwrap_or(ch) } else { ch };
                if c == orig {
                    continue;
                }
                let mut v = chars.clone();
                v[i] = c;
                if try_cand(v.into_iter().collect()) {
                    return out;
                }
            }
        }
        // Insertions
        for i in 0..=chars.len() {
            for &ch in ALPHABET {
                let mut v = Vec::with_capacity(chars.len() + 1);
                v.extend_from_slice(&chars[..i]);
                v.push(ch);
                v.extend_from_slice(&chars[i..]);
                if try_cand(v.into_iter().collect()) {
                    return out;
                }
            }
        }
        out
    }
}

fn is_titlecase(w: &str) -> bool {
    let mut chars = w.chars();
    let Some(first) = chars.next() else { return false };
    if !first.is_uppercase() {
        return false;
    }
    let rest: Vec<char> = chars.collect();
    !rest.is_empty() && rest.iter().all(|c| !c.is_uppercase())
}

fn capitalize_first(w: &str) -> String {
    let mut chars = w.chars();
    let Some(first) = chars.next() else { return String::new() };
    let mut out = first.to_uppercase().to_string();
    out.push_str(chars.as_str());
    out
}

fn split_gender_form(w: &str) -> Option<(&str, &str)> {
    for sep in [':', '*'] {
        if let Some((a, b)) = w.rsplit_once(sep) {
            if !a.is_empty() && !b.is_empty() {
                return Some((a, b));
            }
        }
    }
    None
}

/// Evaluates a Hunspell affix condition (`.`, literal chars, `[abc]`, `[^abc]`) against the end of `word`.
fn cond_matches_suffix(word: &str, cond: &str) -> bool {
    if cond == "." || cond.is_empty() {
        return true;
    }
    let tokens = parse_cond_tokens(cond);
    let wchars: Vec<char> = word.chars().collect();
    if wchars.len() < tokens.len() {
        return false;
    }
    let start = wchars.len() - tokens.len();
    tokens.iter().enumerate().all(|(i, tok)| tok.matches(wchars[start + i]))
}

fn cond_matches_prefix(word: &str, cond: &str) -> bool {
    if cond == "." || cond.is_empty() {
        return true;
    }
    let tokens = parse_cond_tokens(cond);
    let wchars: Vec<char> = word.chars().collect();
    if wchars.len() < tokens.len() {
        return false;
    }
    tokens.iter().enumerate().all(|(i, tok)| tok.matches(wchars[i]))
}

enum CondTok {
    Any,
    Char(char),
    Class { negate: bool, chars: Vec<char> },
}

impl CondTok {
    fn matches(&self, c: char) -> bool {
        match self {
            CondTok::Any => true,
            CondTok::Char(x) => *x == c,
            CondTok::Class { negate, chars } => {
                let has = chars.contains(&c);
                if *negate { !has } else { has }
            }
        }
    }
}

fn parse_cond_tokens(cond: &str) -> Vec<CondTok> {
    let mut out = Vec::new();
    let chars: Vec<char> = cond.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '.' => {
                out.push(CondTok::Any);
                i += 1;
            }
            '[' => {
                i += 1;
                let negate = chars.get(i) == Some(&'^');
                if negate {
                    i += 1;
                }
                let mut set = Vec::new();
                while i < chars.len() && chars[i] != ']' {
                    set.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() && chars[i] == ']' {
                    i += 1;
                }
                out.push(CondTok::Class { negate, chars: set });
            }
            c => {
                out.push(CondTok::Char(c));
                i += 1;
            }
        }
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '-' | ':' | '*' | '’' | '\'')
}

/// Checks `text` against the bundled `de_AT` + psychotherapy dictionary and returns misspelled spans (UTF-16 offsets).
pub fn check_text(text: &str) -> Vec<SpellError> {
    let d = dict();
    let mut errors = Vec::new();
    let mut utf16_pos = 0usize;
    let mut chars_seen = 0usize;
    let mut iter = text.char_indices().peekable();

    while let Some((byte_start, ch)) = iter.next() {
        if chars_seen >= MAX_TEXT_CHARS || errors.len() >= MAX_ERRORS {
            break;
        }
        chars_seen += 1;
        // Skip `${variable}` placeholders and URLs / emails
        if ch == '$' && text[byte_start..].starts_with("${") {
            utf16_pos += ch.len_utf16();
            while let Some((_, c2)) = iter.next() {
                chars_seen += 1;
                utf16_pos += c2.len_utf16();
                if c2 == '}' {
                    break;
                }
            }
            continue;
        }
        if !ch.is_alphabetic() {
            utf16_pos += ch.len_utf16();
            continue;
        }
        let token_utf16_start = utf16_pos;
        let mut byte_end = byte_start + ch.len_utf8();
        utf16_pos += ch.len_utf16();
        let mut has_digit_or_at = false;
        while let Some(&(next_byte, next_ch)) = iter.peek() {
            if is_word_char(next_ch) {
                iter.next();
                chars_seen += 1;
                byte_end = next_byte + next_ch.len_utf8();
                utf16_pos += next_ch.len_utf16();
            } else if next_ch.is_ascii_digit() || matches!(next_ch, '@' | '/' | '.') && text[next_byte..].chars().nth(1).is_some_and(|c| c.is_alphanumeric()) {
                has_digit_or_at = true;
                iter.next();
                chars_seen += 1;
                byte_end = next_byte + next_ch.len_utf8();
                utf16_pos += next_ch.len_utf16();
            } else {
                break;
            }
        }
        if has_digit_or_at {
            continue;
        }
        // Trim trailing punctuation (-, :, *, ') from the token
        let raw = &text[byte_start..byte_end];
        let trimmed = raw.trim_end_matches(|c: char| !c.is_alphabetic());
        if trimmed.is_empty() {
            continue;
        }
        let trimmed_utf16_len: usize = trimmed.chars().map(char::len_utf16).sum();
        let token_utf16_end = token_utf16_start + trimmed_utf16_len;

        // Skip short ALL-CAPS abbreviations (e.g. ÖGK, SVS, ICD, AMDP, PDF, IBAN)
        let char_count = trimmed.chars().count();
        if char_count <= 6 && trimmed.chars().all(|c| c.is_uppercase() || c == '-') {
            continue;
        }
        if !d.is_correct(trimmed) {
            errors.push(SpellError {
                word: trimmed.to_string(),
                start: token_utf16_start,
                end: token_utf16_end,
                suggestions: d.suggest(trimmed, 5),
            });
        }
    }
    errors
}

/// High-frequency German & psychotherapy typos mapped to their unambiguous correction.
/// Values starting with uppercase are German nouns (capitalized even when typed lowercase);
/// lowercase values adopt the input's initial capitalization (e.g. `"Udn"` -> `"Und"`).
const COMMON_TYPOS: &[(&str, &str)] = &[
    ("udn", "und"),
    ("undn", "und"),
    ("nciht", "nicht"),
    ("nhict", "nicht"),
    ("niht", "nicht"),
    ("nihct", "nicht"),
    ("ihc", "ich"),
    ("ichh", "ich"),
    ("dne", "den"),
    ("sidn", "sind"),
    ("snid", "sind"),
    ("wrid", "wird"),
    ("wurd", "wurde"),
    ("scih", "sich"),
    ("sihc", "sich"),
    ("acuh", "auch"),
    ("auhc", "auch"),
    ("eien", "eine"),
    ("eienr", "einer"),
    ("eienm", "einem"),
    ("eienn", "einen"),
    ("eiene", "eine"),
    ("kien", "kein"),
    ("kiene", "keine"),
    ("kienem", "keinem"),
    ("kienen", "keinen"),
    ("kiener", "keiner"),
    ("abern", "aber"),
    ("odre", "oder"),
    ("wiel", "weil"),
    ("dsas", "dass"),
    ("dases", "dass"),
    ("sondren", "sondern"),
    ("imemr", "immer"),
    ("wiedre", "wieder"),
    ("weider", "wieder"),
    ("shcon", "schon"),
    ("nohc", "noch"),
    ("nru", "nur"),
    ("vieleicht", "vielleicht"),
    ("vieleciht", "vielleicht"),
    ("vielleciht", "vielleicht"),
    ("eigentlcih", "eigentlich"),
    ("natürlcih", "natürlich"),
    ("möglcih", "möglich"),
    ("wirklcih", "wirklich"),
    ("deutlcih", "deutlich"),
    ("täglcih", "täglich"),
    ("wöchentlcih", "wöchentlich"),
    ("monatlcih", "monatlich"),
    ("jährlcih", "jährlich"),
    ("persönlcih", "persönlich"),
    ("ärztlcih", "ärztlich"),
    ("standardmässig", "standardmäßig"),
    ("regelmässig", "regelmäßig"),
    ("verhältnismässig", "verhältnismäßig"),
    ("therpaie", "Therapie"),
    ("therapiee", "Therapie"),
    ("psychotherpaie", "Psychotherapie"),
    ("psychoterapie", "Psychotherapie"),
    ("psychotherpie", "Psychotherapie"),
    ("klinet", "Klient"),
    ("klinetin", "Klientin"),
    ("klineten", "Klienten"),
    ("sitzugn", "Sitzung"),
    ("sitzugnen", "Sitzungen"),
    ("rechugn", "Rechnung"),
    ("rechnugn", "Rechnung"),
    ("rechngun", "Rechnung"),
    ("honroar", "Honorar"),
    ("terimn", "Termin"),
    ("terimne", "Termine"),
    ("gesrpäch", "Gespräch"),
    ("erstgesrpäch", "Erstgespräch"),
    ("diagnsoe", "Diagnose"),
    ("symptmoe", "Symptome"),
    ("behnaldung", "Behandlung"),
    ("behandlugn", "Behandlung"),
    ("verhaletn", "Verhalten"),
    ("beziehugn", "Beziehung"),
    ("entscheidugn", "Entscheidung"),
    ("erfahrug", "Erfahrung"),
    ("erfahrugn", "Erfahrung"),
    ("empfindugn", "Empfindung"),
    ("belastugn", "Belastung"),
    ("stabilisierugn", "Stabilisierung"),
    ("stabiliseirung", "Stabilisierung"),
    ("ressourcn", "Ressourcen"),
    ("krankeknasse", "Krankenkasse"),
    ("überweisugn", "Überweisung"),
    ("bestätigugn", "Bestätigung"),
    ("zahlungserinerung", "Zahlungserinnerung"),
    ("mahnugn", "Mahnung"),
    ("supervisoin", "Supervision"),
    ("ausbildugn", "Ausbildung"),
    ("vereinbarugn", "Vereinbarung"),
    ("verändergun", "Veränderung"),
    ("veränderugn", "Veränderung"),
    ("schwierigekit", "Schwierigkeit"),
    ("möglcihkeit", "Möglichkeit"),
    ("wahrnehmugn", "Wahrnehmung"),
    ("schlafstörugn", "Schlafstörung"),
    ("angststörugn", "Angststörung"),
    ("depressoin", "Depression"),
    ("suizidaltiät", "Suizidalität"),
    ("medikatoin", "Medikation"),
    ("anamnse", "Anamnese"),
    ("interventoin", "Intervention"),
    ("psychosomatishc", "psychosomatisch"),
];

/// Conservative offline German (`de_AT`) autocorrection for a single word just finished by space/punctuation.
/// Returns `Some(replacement)` only when confident and unambiguous; never modifies valid words, acronyms,
/// codes, gender forms, or short capitalized proper nouns.
pub fn autocorrect_word(word: &str) -> Option<String> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 2 || chars.len() > 40 {
        return None;
    }
    if !chars.iter().all(|c| c.is_alphabetic()) {
        return None;
    }
    // Never touch ALL-CAPS acronyms (e.g. ÖGK, SVNR, AMDP, PTBS, PDF).
    if chars.iter().all(|c| c.is_uppercase()) {
        return None;
    }

    let d = dict();

    // 1. Double-leading-caps fix: "THerapie" -> "Therapie", "DIe" -> "Die" (skip if exact dictionary stem).
    if chars.len() >= 3
        && chars[0].is_uppercase()
        && chars[1].is_uppercase()
        && chars[2..].iter().all(|c| c.is_lowercase())
        && !d.stems.contains_key(word)
    {
        let mut cand = String::with_capacity(word.len());
        cand.push(chars[0]);
        for c in chars[1].to_lowercase() {
            cand.push(c);
        }
        for &c in &chars[2..] {
            cand.push(c);
        }
        if d.is_correct(&cand) {
            return Some(cand);
        }
    }

    if d.is_correct(word) {
        return None;
    }

    // 2. Curated high-frequency German & psychotherapy typos.
    let lo = word.to_lowercase();
    if let Some(&(_, fixed)) = COMMON_TYPOS.iter().find(|&&(bad, _)| bad == lo) {
        let result = if fixed.chars().next().is_some_and(char::is_uppercase) {
            fixed.to_string()
        } else if chars[0].is_uppercase() {
            capitalize_first(fixed)
        } else {
            fixed.to_string()
        };
        if result != word {
            return Some(result);
        }
    }

    let starts_upper = chars[0].is_uppercase();
    let rest_lower = chars[1..].iter().all(|c| c.is_lowercase());
    if !rest_lower {
        return None;
    }

    // 3. Unambiguous adjacent transposition (words >= 4 chars): near-zero false-positive rate.
    if chars.len() >= 4 {
        let mut unique: Option<String> = None;
        let mut ambiguous = false;
        for i in 0..(chars.len() - 1) {
            let mut v = chars.clone();
            if i == 0 && starts_upper {
                // Keep initial cap when swapping first two letters (e.g. "Erf..." / "SIt...").
                let a = v[0].to_lowercase().next().unwrap_or(v[0]);
                let b = v[1].to_uppercase().next().unwrap_or(v[1]);
                v[0] = b;
                v[1] = a;
            } else {
                v.swap(i, i + 1);
            }
            let cand: String = v.into_iter().collect();
            if cand != word && d.matches_simple(&cand) {
                match &unique {
                    None => unique = Some(cand),
                    Some(prev) if prev == &cand => {}
                    Some(_) => {
                        ambiguous = true;
                        break;
                    }
                }
            }
        }
        if !ambiguous {
            if let Some(found) = unique {
                return Some(found);
            }
        }
    }

    // 4. Unambiguous single edit-distance-1 fix (lowercase >= 5 chars, or capitalized >= 7 chars to protect short names).
    let allow_edit1 = (!starts_upper && chars.len() >= 5) || (starts_upper && chars.len() >= 7);
    if !allow_edit1 || chars.len() > 28 {
        return None;
    }

    const ALPHABET: &[char] = &[
        'e', 'n', 'i', 's', 'r', 'a', 't', 'd', 'h', 'u', 'l', 'c', 'g', 'm', 'o', 'b', 'w', 'f', 'k', 'z', 'p', 'v', 'ä', 'ö', 'ü', 'ß',
        'j', 'y', 'x', 'q',
    ];
    let mut unique: Option<String> = None;
    let mut check = |cand: String| -> bool {
        if cand == word || !d.matches_simple(&cand) {
            return true;
        }
        match &unique {
            None => {
                unique = Some(cand);
                true
            }
            Some(prev) if prev == &cand => true,
            Some(_) => {
                unique = None;
                false // ambiguous: stop immediately
            }
        }
    };

    // Deletions
    for i in 0..chars.len() {
        let mut v = Vec::with_capacity(chars.len() - 1);
        v.extend_from_slice(&chars[..i]);
        v.extend_from_slice(&chars[i + 1..]);
        if i == 0 && starts_upper && !v.is_empty() {
            v[0] = v[0].to_uppercase().next().unwrap_or(v[0]);
        }
        if !check(v.into_iter().collect()) {
            return None;
        }
    }
    // Substitutions
    for i in 0..chars.len() {
        let orig = chars[i];
        for &ch in ALPHABET {
            let c = if i == 0 && starts_upper { ch.to_uppercase().next().unwrap_or(ch) } else { ch };
            if c == orig {
                continue;
            }
            let mut v = chars.clone();
            v[i] = c;
            if !check(v.into_iter().collect()) {
                return None;
            }
        }
    }
    // Insertions
    for i in 0..=chars.len() {
        for &ch in ALPHABET {
            let mut v = Vec::with_capacity(chars.len() + 1);
            v.extend_from_slice(&chars[..i]);
            let c = if i == 0 && starts_upper { ch.to_uppercase().next().unwrap_or(ch) } else { ch };
            v.push(c);
            if i == 0 && starts_upper && !chars.is_empty() {
                v.push(chars[0].to_lowercase().next().unwrap_or(chars[0]));
                v.extend_from_slice(&chars[1..]);
            } else {
                v.extend_from_slice(&chars[i..]);
            }
            if !check(v.into_iter().collect()) {
                return None;
            }
        }
    }
    unique
}

impl crate::Core {
    pub(crate) fn spellcheck_check(&self, args: &SpellcheckArgs) -> crate::error::Result<Value> {
        let errors = check_text(&args.text);
        Ok(json!({ "errors": errors }))
    }

    pub(crate) fn spellcheck_autocorrect(&self, args: &AutocorrectArgs) -> crate::error::Result<Value> {
        Ok(json!({ "replacement": autocorrect_word(args.word.trim()) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn austrian_and_therapy_words_pass() {
        let text = "Im Jänner kam die Klient:in zur Psychotherapie. Die Honorarnote und Zahlungserinnerung wurden für die ÖGK (ICD F32.1) mit ${rechnungsnummer} erstellt. Psychoedukation und Ressourcenaktivierung.";
        let errs = check_text(text);
        assert!(errs.is_empty(), "unexpected errors: {errs:?}");
    }

    #[test]
    fn catches_typos_and_gives_suggestions() {
        let errs = check_text("Die Sitzung war sehr erfogreich und ruhig.");
        assert_eq!(errs.len(), 1, "errors: {errs:?}");
        assert_eq!(errs[0].word, "erfogreich");
        assert!(errs[0].suggestions.iter().any(|s| s == "erfolgreich"), "suggestions: {:?}", errs[0].suggestions);
    }

    #[test]
    fn autocorrects_safe_typos_and_double_caps_without_touching_valid_or_names() {
        assert_eq!(autocorrect_word("udn").as_deref(), Some("und"));
        assert_eq!(autocorrect_word("Udn").as_deref(), Some("Und"));
        assert_eq!(autocorrect_word("nciht").as_deref(), Some("nicht"));
        assert_eq!(autocorrect_word("THerapie").as_deref(), Some("Therapie"));
        assert_eq!(autocorrect_word("DIe").as_deref(), Some("Die"));
        assert_eq!(autocorrect_word("Sitzugn").as_deref(), Some("Sitzung"));
        assert_eq!(autocorrect_word("erfogreich").as_deref(), Some("erfolgreich"));
        assert_eq!(autocorrect_word("Psychoterapie").as_deref(), Some("Psychotherapie"));
        // Valid words, acronyms, codes, short names must stay untouched.
        assert_eq!(autocorrect_word("Jänner"), None);
        assert_eq!(autocorrect_word("Psychotherapie"), None);
        assert_eq!(autocorrect_word("ÖGK"), None);
        assert_eq!(autocorrect_word("SVNR"), None);
        assert_eq!(autocorrect_word("Klient:in"), None);
        assert_eq!(autocorrect_word("F32"), None);
    }

    #[test]
    fn extracts_hunspell_dict_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = extract_hunspell_dict(tmp.path()).unwrap();
        assert!(dir.join("de_AT.aff").is_file());
        assert!(dir.join("de_AT.dic").is_file());
        let dir2 = extract_hunspell_dict(tmp.path()).unwrap();
        assert_eq!(dir, dir2);
    }
}
