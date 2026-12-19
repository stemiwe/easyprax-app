//! In-memory rate limiting: one token bucket per IP address (unauthenticated requests) or per
//! practice (authenticated requests). Nothing here is written to disk.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::Instant,
};

use easyprax_proto::PracticeId;

/// A token bucket: `burst` requests at once, refilled with `per_second` requests per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RateLimit {
    /// Size of the bucket. `0` switches the limit off.
    pub burst: u32,
    /// Tokens added per second.
    pub per_second: f64,
}

impl RateLimit {
    /// No limit.
    pub const fn unlimited() -> Self {
        Self { burst: 0, per_second: 0.0 }
    }

    /// A bucket of `burst` requests refilled with `per_second` requests per second.
    pub const fn new(burst: u32, per_second: f64) -> Self {
        Self { burst, per_second }
    }
}

/// Who a bucket belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// An IPv4 address or an IPv6 /64 network. `None`: the address is not known.
    Ip(Option<[u8; 16]>),
    /// A practice.
    Practice(PracticeId),
    /// Refused access codes from an address (same grouping as [`Key::Ip`]).
    AccessCodeFailures(Option<[u8; 16]>),
}

impl Key {
    /// The bucket of a client address (IPv6 clients share one bucket per /64).
    pub(crate) fn ip(addr: Option<IpAddr>) -> Self {
        Key::Ip(addr.map(|addr| match addr.to_canonical() {
            IpAddr::V4(v4) => v4.to_ipv6_mapped().octets(),
            IpAddr::V6(v6) => {
                let mut net = v6.octets();
                net[8..].fill(0);
                net
            }
        }))
    }
}

impl Key {
    /// The bucket that counts refused access codes from the same address as `self` (an
    /// [`Key::Ip`]); any other key maps to the unknown address.
    pub(crate) fn access_code_failures(self) -> Self {
        match self {
            Key::Ip(addr) | Key::AccessCodeFailures(addr) => Key::AccessCodeFailures(addr),
            Key::Practice(_) => Key::AccessCodeFailures(None),
        }
    }
}

/// Above this many buckets the full (idle) ones are dropped.
const SWEEP_AT: usize = 50_000;

#[derive(Default)]
pub(crate) struct Limiter {
    buckets: Mutex<HashMap<Key, (f64, Instant)>>,
}

impl Limiter {
    /// Whether the key's bucket has a token, without taking it.
    pub(crate) fn has_token(&self, key: Key, limit: RateLimit) -> bool {
        if limit.burst == 0 {
            return true;
        }
        let now = Instant::now();
        let buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        buckets.get(&key).is_none_or(|(tokens, at)| {
            (*tokens + now.duration_since(*at).as_secs_f64() * limit.per_second).min(f64::from(limit.burst)) >= 1.0
        })
    }

    /// Takes one token from the key's bucket; `false` when it is empty.
    pub(crate) fn allow(&self, key: Key, limit: RateLimit) -> bool {
        if limit.burst == 0 {
            return true;
        }
        let burst = f64::from(limit.burst);
        let now = Instant::now();
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if buckets.len() >= SWEEP_AT {
            buckets.retain(|_, (tokens, at)| {
                *tokens + now.duration_since(*at).as_secs_f64() * limit.per_second < burst
            });
        }
        let (tokens, at) = buckets.entry(key).or_insert((burst, now));
        *tokens = (*tokens + now.duration_since(*at).as_secs_f64() * limit.per_second).min(burst);
        *at = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_empties_and_keys_are_separate() {
        let limiter = Limiter::default();
        let limit = RateLimit::new(3, 0.0);
        let a = Key::ip(Some("10.0.0.1".parse().unwrap()));
        let b = Key::ip(Some("10.0.0.2".parse().unwrap()));
        assert!((0..3).all(|_| limiter.allow(a, limit)));
        assert!(!limiter.allow(a, limit));
        assert!(limiter.allow(b, limit));
        assert!((0..100).all(|_| limiter.allow(a, RateLimit::unlimited())));
    }

    #[test]
    fn has_token_only_looks() {
        let limiter = Limiter::default();
        let limit = RateLimit::new(2, 0.0);
        let key = Key::ip(Some("10.0.0.9".parse().unwrap())).access_code_failures();
        assert!(limiter.has_token(key, limit) && limiter.has_token(key, limit));
        assert!(limiter.allow(key, limit) && limiter.allow(key, limit));
        assert!(!limiter.has_token(key, limit));
        assert!(limiter.has_token(Key::ip(Some("10.0.0.9".parse().unwrap())), limit), "the request bucket is separate");
    }

    #[test]
    fn bucket_refills() {
        let limiter = Limiter::default();
        let limit = RateLimit::new(1, 1000.0);
        let key = Key::Practice(PracticeId::new());
        assert!(limiter.allow(key, limit));
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(limiter.allow(key, limit));
    }

    #[test]
    fn ipv6_clients_share_a_slash_64() {
        let a = Key::ip(Some("2001:db8::1".parse().unwrap()));
        let b = Key::ip(Some("2001:db8::ffff:2".parse().unwrap()));
        let c = Key::ip(Some("2001:db8:0:1::1".parse().unwrap()));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(Key::ip(Some("::ffff:10.0.0.1".parse().unwrap())), Key::ip(Some("10.0.0.1".parse().unwrap())));
    }
}
