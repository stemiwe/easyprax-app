//! Hybrid logical clock: orders changes of all devices totally, close to wall-clock time.

use std::{fmt, str::FromStr};

use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::{DeviceId, Error};

/// Timestamp `(wall_ms, counter, device_id)`, compared in that order (the derived `Ord`).
///
/// The string form ([`fmt::Display`], [`FromStr`], serde) is
/// `<wall_ms: 16 hex>-<counter: 8 hex>-<device id: 32 hex>`, all lowercase and fixed width, so
/// comparing the strings as bytes gives the same order as comparing the structs. The core stores
/// this string per field in SQLite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hlc {
    /// Milliseconds since the Unix epoch (never behind any timestamp seen before).
    pub wall_ms: u64,
    /// Distinguishes events within the same millisecond.
    pub counter: u32,
    /// The device that made the timestamp (tie-breaker).
    pub device_id: DeviceId,
}

/// Length of the string form of an [`Hlc`].
pub const HLC_STRING_LEN: usize = 16 + 1 + 8 + 1 + 32;

impl Hlc {
    /// Timestamp for a new local event. `prev` is the device's latest timestamp (its own or the
    /// result of [`Hlc::observe`]), `wall_ms` the current system time. The result is always
    /// greater than `prev`, even when the system clock went backwards.
    pub fn now(prev: Option<&Hlc>, wall_ms: u64, device_id: DeviceId) -> Hlc {
        match prev {
            Some(p) if p.wall_ms >= wall_ms => Self::after(p.wall_ms, p.counter, device_id),
            _ => Hlc { wall_ms, counter: 0, device_id },
        }
    }

    /// The device's new latest timestamp after it has seen `remote` (call it for every change
    /// pulled from the server, then keep the result as `prev` for [`Hlc::now`]). The result is
    /// greater than both `self` and `remote` and carries this device's id.
    pub fn observe(&self, remote: &Hlc, wall_ms: u64) -> Hlc {
        let device_id = self.device_id;
        let top = self.wall_ms.max(remote.wall_ms);
        if wall_ms > top {
            return Hlc { wall_ms, counter: 0, device_id };
        }
        let counter = match (self.wall_ms == top, remote.wall_ms == top) {
            (true, true) => self.counter.max(remote.counter),
            (true, false) => self.counter,
            _ => remote.counter,
        };
        Self::after(top, counter, device_id)
    }

    /// The next timestamp after `(wall_ms, counter)`; a full counter moves to the next ms.
    fn after(wall_ms: u64, counter: u32, device_id: DeviceId) -> Hlc {
        match counter.checked_add(1) {
            Some(counter) => Hlc { wall_ms, counter, device_id },
            None => Hlc { wall_ms: wall_ms.saturating_add(1), counter: 0, device_id },
        }
    }
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:016x}-{:08x}-{}",
            self.wall_ms,
            self.counter,
            self.device_id.as_uuid().simple()
        )
    }
}

impl FromStr for Hlc {
    type Err = Error;

    /// Accepts only the canonical form (fixed width, lowercase), so string order stays valid.
    fn from_str(s: &str) -> Result<Self, Error> {
        const BAD: Error = Error::Malformed("hlc");
        let b = s.as_bytes();
        let canonical_hex = |part: &[u8]| part.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        if b.len() != HLC_STRING_LEN
            || b[16] != b'-'
            || b[25] != b'-'
            || !canonical_hex(&b[..16])
            || !canonical_hex(&b[17..25])
            || !canonical_hex(&b[26..])
        {
            return Err(BAD);
        }
        Ok(Hlc {
            wall_ms: u64::from_str_radix(&s[..16], 16).map_err(|_| BAD)?,
            counter: u32::from_str_radix(&s[17..25], 16).map_err(|_| BAD)?,
            device_id: DeviceId::from_uuid(Uuid::try_parse(&s[26..]).map_err(|_| BAD)?),
        })
    }
}

impl Serialize for Hlc {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Hlc {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(|_| D::Error::custom("invalid HLC"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto;

    fn random_hlc(devices: &[DeviceId]) -> Hlc {
        let r: [u8; 14] = crypto::random();
        // Small ranges on purpose, so equal walls and counters happen often.
        let wall_ms = match r[0] % 4 {
            0 => u64::from(r[1] % 3),
            1 => 1_700_000_000_000 + u64::from(r[1] % 4),
            2 => u64::from_be_bytes(r[2..10].try_into().unwrap()),
            _ => u64::MAX - u64::from(r[1] % 2),
        };
        let counter = match r[10] % 3 {
            0 => u32::from(r[11] % 3),
            1 => u32::from_be_bytes(r[10..14].try_into().unwrap()),
            _ => u32::MAX,
        };
        Hlc { wall_ms, counter, device_id: devices[usize::from(r[12]) % devices.len()] }
    }

    #[test]
    fn string_order_equals_struct_order() {
        let devices: Vec<DeviceId> =
            (0..4).map(|_| DeviceId::from_bytes(crypto::random())).collect();
        for _ in 0..20_000 {
            let (a, b) = (random_hlc(&devices), random_hlc(&devices));
            let (sa, sb) = (a.to_string(), b.to_string());
            assert_eq!(sa.len(), HLC_STRING_LEN);
            assert_eq!(a.cmp(&b), sa.cmp(&sb), "{sa} vs {sb}");
            assert_eq!(sa.parse::<Hlc>().unwrap(), a);
        }
    }

    #[test]
    fn ordering_is_wall_then_counter_then_device() {
        let d1 = DeviceId::from_bytes([1; 16]);
        let d2 = DeviceId::from_bytes([2; 16]);
        let h = |wall_ms, counter, device_id| Hlc { wall_ms, counter, device_id };
        assert!(h(1, 9, d2) < h(2, 0, d1));
        assert!(h(1, 1, d2) < h(1, 2, d1));
        assert!(h(1, 1, d1) < h(1, 1, d2));
    }

    #[test]
    fn now_is_monotonic() {
        let d = DeviceId::new();
        let a = Hlc::now(None, 1000, d);
        assert_eq!((a.wall_ms, a.counter), (1000, 0));
        let b = Hlc::now(Some(&a), 1000, d);
        assert_eq!((b.wall_ms, b.counter), (1000, 1));
        let c = Hlc::now(Some(&b), 900, d); // clock went backwards
        assert_eq!((c.wall_ms, c.counter), (1000, 2));
        let e = Hlc::now(Some(&c), 1001, d);
        assert_eq!((e.wall_ms, e.counter), (1001, 0));
        assert!(a < b && b < c && c < e);
        let full = Hlc { wall_ms: 5, counter: u32::MAX, device_id: d };
        let next = Hlc::now(Some(&full), 5, d);
        assert_eq!((next.wall_ms, next.counter), (6, 0));
    }

    #[test]
    fn observe_is_greater_than_both() {
        let devices = [DeviceId::from_bytes([1; 16]), DeviceId::from_bytes([2; 16])];
        for _ in 0..5_000 {
            let mut local = random_hlc(&devices);
            let mut remote = random_hlc(&devices);
            // Leave room at the very top, where nothing greater exists.
            local.wall_ms = local.wall_ms.min(u64::MAX - 2);
            remote.wall_ms = remote.wall_ms.min(u64::MAX - 2);
            let wall = random_hlc(&devices).wall_ms.min(u64::MAX - 2);
            let seen = local.observe(&remote, wall);
            assert!(seen > local && seen > remote, "{local} {remote} {wall} -> {seen}");
            assert_eq!(seen.device_id, local.device_id);
            assert!(Hlc::now(Some(&seen), wall, local.device_id) > seen);
        }
    }

    #[test]
    fn rejects_non_canonical_strings() {
        let h = Hlc { wall_ms: 0xabc, counter: 0xd, device_id: DeviceId::from_bytes([0xef; 16]) };
        let s = h.to_string();
        assert!(s.to_uppercase().parse::<Hlc>().is_err());
        assert!(s[1..].parse::<Hlc>().is_err());
        assert!(s.replace('-', "_").parse::<Hlc>().is_err());
        assert_eq!(serde_json::from_str::<Hlc>(&serde_json::to_string(&h).unwrap()).unwrap(), h);
    }
}
