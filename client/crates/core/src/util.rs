//! Small helpers: time, dates, money (integer cents, never floats), random bytes, base64, German sorting.

use base64::Engine;
use chrono::{Datelike, Local, NaiveDate, SecondsFormat, TimeZone, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::error::{internal, Result};

pub(crate) fn now_ms() -> u64 {
    Utc::now().timestamp_millis().max(0) as u64
}

/// Now as ISO 8601 UTC with milliseconds ("2026-11-23T10:15:00.123Z").
pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn ms_to_iso(ms: u64) -> String {
    match Utc.timestamp_millis_opt(ms as i64).single() {
        Some(t) => t.to_rfc3339_opts(SecondsFormat::Millis, true),
        None => String::new(),
    }
}

/// Today in the device's time zone, "YYYY-MM-DD".
pub(crate) fn today() -> String {
    Local::now().date_naive().format("%Y-%m-%d").to_string()
}

pub(crate) fn parse_date(text: &str) -> Option<NaiveDate> {
    if text.len() != 10 {
        return None;
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()
}

pub(crate) fn is_date(text: &str) -> bool {
    parse_date(text).is_some()
}

pub(crate) fn add_days(date: &str, days: i64) -> Option<String> {
    let d = parse_date(date)?.checked_add_signed(chrono::Duration::days(days))?;
    Some(d.format("%Y-%m-%d").to_string())
}

pub(crate) fn year_of(date: &str) -> Option<i64> {
    parse_date(date).map(|d| i64::from(d.year()))
}

/// Moves `date` forward by `months` months; clamps the day to the last day of shorter months (e.g. Jan 31 + 1m -> Feb 28/29).
pub(crate) fn add_months(date: &str, months: i32) -> Option<String> {
    let d = parse_date(date)?;
    let total = d.year() * 12 + (d.month() as i32 - 1) + months;
    let y = total.div_euclid(12);
    let m = (total.rem_euclid(12) + 1) as u32;
    let last_day = (1..=31).rev().find(|&day| NaiveDate::from_ymd_opt(y, m, day).is_some())?;
    let next = NaiveDate::from_ymd_opt(y, m, d.day().min(last_day))?;
    Some(next.format("%Y-%m-%d").to_string())
}

/// Parses `"HH:MM"` (strict 5-char 24h clock) into minutes after midnight.
pub(crate) fn parse_hhmm(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.len() != 5 {
        return None;
    }
    let (h, m) = text.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Exact integer split of a gross amount in cents into `(net, vat)` for `vat_rate_tenths` (tenths of %,
/// e.g. `200` = 20.0 %, `135` = 13.5 %). Uses round-half-away-from-zero so `net + vat == gross_cents`
/// for both positive invoices and negative Stornos.
pub(crate) fn split_vat(gross_cents: i64, vat_rate_tenths: u32) -> (i64, i64) {
    if vat_rate_tenths == 0 || gross_cents == 0 {
        return (gross_cents, 0);
    }
    let denom = 1000i128 + i128::from(vat_rate_tenths);
    let sign = if gross_cents < 0 { -1i128 } else { 1i128 };
    let num = i128::from(gross_cents.unsigned_abs()) * 1000i128;
    let net_abs = (2 * num + denom) / (2 * denom);
    let net = (sign * net_abs) as i64;
    (net, gross_cents - net)
}

/// "2026-01-05" as "05.01.2026"; anything else unchanged.
pub(crate) fn german_date(date: &str) -> String {
    match parse_date(date) {
        Some(d) => d.format("%d.%m.%Y").to_string(),
        None => date.to_string(),
    }
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|e| internal(format!("kein Zufall ({e})")))?;
    Ok(out)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Creates `dir` (and parents) and sets `0700` on Unix.
pub(crate) fn create_private_dir(dir: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes `data` to `path` with `0600` permissions on Unix and syncs it to disk.
pub(crate) fn write_private_file(path: &std::path::Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(path)?;
    f.write_all(data)?;
    f.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Standard base64 as the UI sends it (padding optional, URL-safe alphabet accepted too).
pub(crate) fn unb64(text: &str) -> Option<Vec<u8>> {
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let trimmed = clean.trim_end_matches('=');
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed))
        .ok()
}

/// Sort key close to German dictionary order (umlauts with their base letter, case ignored).
pub(crate) fn sort_key(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => out.push('a'),
            'ö' => out.push('o'),
            'ü' => out.push('u'),
            'ß' => out.push_str("ss"),
            'é' | 'è' | 'ê' => out.push('e'),
            'á' | 'à' | 'â' => out.push('a'),
            other => out.push(other),
        }
    }
    out
}

/// An amount in cents. In JSON a decimal string with two places ("90.00").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) struct Money(pub i64);

impl Money {
    /// "90", "90.5", "90,50"; no sign, at most two decimals.
    pub(crate) fn parse(text: &str) -> Option<Money> {
        let text = text.trim().replace(',', ".");
        let (whole, frac) = match text.split_once('.') {
            Some((w, f)) => (w, f),
            None => (text.as_str(), ""),
        };
        if whole.is_empty() || whole.len() > 12 || frac.len() > 2 || text.ends_with('.') {
            return None;
        }
        if !whole.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let whole: i64 = whole.parse().ok()?;
        let frac: i64 = match frac.len() {
            0 => 0,
            1 => frac.parse::<i64>().ok()? * 10,
            _ => frac.parse().ok()?,
        };
        Some(Money(whole * 100 + frac))
    }

    /// Like [`Money::parse`], allowing an optional leading `-` (for Storno invoices).
    pub(crate) fn parse_signed(text: &str) -> Option<Money> {
        let trimmed = text.trim();
        if let Some(rest) = trimmed.strip_prefix('-') {
            let abs = Money::parse(rest)?;
            Some(Money(-abs.0))
        } else {
            Money::parse(trimmed)
        }
    }

    pub(crate) fn from_value(value: &Value) -> Option<Money> {
        match value {
            Value::String(s) => Money::parse(s),
            // A number is turned into text first, so no float arithmetic touches the amount.
            Value::Number(n) => Money::parse(&n.to_string()),
            _ => None,
        }
    }

    pub(crate) fn from_value_signed(value: &Value) -> Option<Money> {
        match value {
            Value::String(s) => Money::parse_signed(s),
            Value::Number(n) => Money::parse_signed(&n.to_string()),
            _ => None,
        }
    }

    /// "1234,50 €" (or "-160,00 €") as the Django app writes amounts in texts.
    pub(crate) fn german(self) -> String {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        format!("{sign}{},{:02} €", abs / 100, abs % 100)
    }
}

pub(crate) fn deserialize_signed_money<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Money, D::Error> {
    let value = Value::deserialize(d)?;
    Money::from_value_signed(&value).ok_or_else(|| serde::de::Error::custom("amount"))
}

impl std::fmt::Display for Money {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        write!(f, "{sign}{}.{:02}", abs / 100, abs % 100)
    }
}

impl Serialize for Money {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        Money::from_value(&value).ok_or_else(|| serde::de::Error::custom("amount"))
    }
}

/// Units (Einheiten) in hundredths: 1,5 and 1,25 are possible (Stefan 2026-12-08), never floats in arithmetic.
/// In JSON a whole number stays an integer (`2`, so apps that read whole units keep working), else a decimal
/// number (`1.5`, `1.25`). Read from an integer, a number with at most two decimals or a text ("1,5").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct Units(pub u32);

impl Units {
    pub(crate) const fn whole(n: u32) -> Units {
        Units(n * 100)
    }

    /// "2", "1,5", "1.25"; no sign, at most two decimals.
    pub(crate) fn parse(text: &str) -> Option<Units> {
        let money = Money::parse(text)?;
        u32::try_from(money.0).ok().map(Units)
    }

    pub(crate) fn from_value(value: &Value) -> Option<Units> {
        match value {
            Value::String(s) => Units::parse(s),
            Value::Number(n) => {
                if let Some(i) = n.as_u64() {
                    return u32::try_from(i).ok().and_then(|i| i.checked_mul(100)).map(Units);
                }
                // A float from JSON: round to hundredths, but refuse a real third decimal (1.255).
                let f = n.as_f64()?;
                let h = (f * 100.0).round();
                if !(0.0..=f64::from(u32::MAX)).contains(&h) || (f * 100.0 - h).abs() > 1e-6 {
                    return None;
                }
                Some(Units(h as u32))
            }
            _ => None,
        }
    }

    /// The whole units, if there are no decimals.
    pub(crate) fn as_whole(self) -> Option<u32> {
        (self.0 % 100 == 0).then_some(self.0 / 100)
    }

    /// Between `min` and `max` hundredths, both included.
    pub(crate) fn within(self, min: u32, max: u32) -> bool {
        (min..=max).contains(&self.0)
    }

    /// "2", "1,5", "1,25": German comma, no trailing zeros.
    pub(crate) fn german(self) -> String {
        let (whole, frac) = (self.0 / 100, self.0 % 100);
        match frac {
            0 => whole.to_string(),
            f if f % 10 == 0 => format!("{whole},{}", f / 10),
            f => format!("{whole},{f:02}"),
        }
    }

    /// `cents` × units, rounded to whole cents (half away from zero).
    pub(crate) fn times_cents(self, cents: i64) -> i64 {
        let product = i128::from(cents) * i128::from(self.0);
        let rounded = if product >= 0 { (product + 50) / 100 } else { (product - 50) / 100 };
        rounded as i64
    }

    /// Minutes for these units at `per` minutes a unit, rounded half up.
    pub(crate) fn times_minutes(self, per: u32) -> u32 {
        ((u64::from(self.0) * u64::from(per) + 50) / 100).min(u64::from(u32::MAX)) as u32
    }
}

impl Serialize for Units {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self.as_whole() {
            Some(n) => s.serialize_u32(n),
            None => s.serialize_f64(f64::from(self.0) / 100.0),
        }
    }
}

impl<'de> Deserialize<'de> for Units {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        Units::from_value(&value).ok_or_else(|| serde::de::Error::custom("Einheiten: eine Zahl ab 0 mit höchstens zwei Nachkommastellen"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_parses_and_prints() {
        assert_eq!(Money::parse("90"), Some(Money(9000)));
        assert_eq!(Money::parse("90.5"), Some(Money(9050)));
        assert_eq!(Money::parse("90,05"), Some(Money(9005)));
        assert_eq!(Money::parse("0.07").unwrap().to_string(), "0.07");
        assert_eq!(Money(123450).german(), "1234,50 €");
        for bad in ["", "-1", "1.234", "1.", ".5", "abc", "1e3"] {
            assert_eq!(Money::parse(bad), None, "{bad}");
        }
        assert_eq!(serde_json::to_value(Money(9000)).unwrap(), serde_json::json!("90.00"));
        assert_eq!(serde_json::from_value::<Money>(serde_json::json!(110)).unwrap(), Money(11000));
        assert_eq!(serde_json::from_value::<Money>(serde_json::json!(80.5)).unwrap(), Money(8050));
    }

    #[test]
    fn units_json_and_math() {
        use serde_json::json;
        assert_eq!(serde_json::to_value(Units::whole(2)).unwrap(), json!(2));
        assert!(serde_json::to_value(Units::whole(2)).unwrap().is_u64(), "whole units stay an integer");
        assert_eq!(serde_json::to_value(Units(150)).unwrap(), json!(1.5));
        assert_eq!(serde_json::to_value(Units(125)).unwrap(), json!(1.25));
        for (v, h) in [(json!(2), 200), (json!(1.5), 150), (json!(1.25), 125), (json!(1.1), 110), (json!("1,5"), 150), (json!("0.07"), 7)] {
            let u: Units = serde_json::from_value(v.clone()).unwrap();
            assert_eq!(u, Units(h), "{v}");
            assert_eq!(serde_json::from_value::<Units>(serde_json::to_value(u).unwrap()).unwrap(), u, "round trip {v}");
        }
        for bad in [json!(1.255), json!(-1), json!("1,255"), json!("x"), json!(null)] {
            assert!(serde_json::from_value::<Units>(bad.clone()).is_err(), "{bad}");
        }
        assert_eq!((Units(200).german(), Units(150).german(), Units(125).german(), Units(5).german()), ("2".into(), "1,5".into(), "1,25".into(), "0,05".into()));
        assert_eq!(Units(150).times_cents(9000), 13500);
        assert_eq!(Units(125).times_cents(9000), 11250);
        assert_eq!(Units(125).times_cents(8550), 10688, "106.875 rounds half up");
        assert_eq!(Units(150).times_minutes(50), 75);
        assert_eq!(Units(125).times_minutes(50), 63, "62.5 rounds half up");
    }

    #[test]
    fn dates() {
        assert_eq!(add_days("2026-12-25", 14).as_deref(), Some("2027-01-08"));
        assert_eq!(german_date("2026-01-05"), "05.01.2026");
        assert!(!is_date("2026-02-30") && !is_date("2026-1-5") && is_date("2028-02-29"));
        assert_eq!(year_of("2026-11-23"), Some(2026));
        assert!(sort_key("Östlich") < sort_key("Pa"));
    }
}
