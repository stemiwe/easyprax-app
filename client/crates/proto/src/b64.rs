//! base64url (no padding) for binary fields in JSON.
//!
//! Use as `#[serde(with = "easyprax_proto::b64")]` on `Vec<u8>` or `[u8; N]` fields and
//! `#[serde(default, with = "easyprax_proto::b64::opt")]` on `Option`s of them.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{de::Error as _, Deserialize, Deserializer, Serializer};

use crate::Error;

/// Encodes bytes as base64url without padding.
pub fn encode(bytes: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes base64url without padding.
pub fn decode(text: &str) -> Result<Vec<u8>, Error> {
    URL_SAFE_NO_PAD.decode(text).map_err(|_| Error::Malformed("base64"))
}

/// serde: bytes as a base64url string.
pub fn serialize<T: AsRef<[u8]>, S: Serializer>(value: &T, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&encode(value))
}

/// serde: base64url string to bytes; a wrong length for a fixed-size array is an error.
pub fn deserialize<'de, T: TryFrom<Vec<u8>>, D: Deserializer<'de>>(d: D) -> Result<T, D::Error> {
    let text = String::deserialize(d)?;
    let bytes = decode(&text).map_err(|_| D::Error::custom("invalid base64url"))?;
    T::try_from(bytes).map_err(|_| D::Error::custom("wrong length"))
}

/// The same for `Option<…>` fields (`null` or absent = `None`).
pub mod opt {
    use super::*;

    /// serde: optional bytes as a base64url string or `null`.
    pub fn serialize<T: AsRef<[u8]>, S: Serializer>(
        value: &Option<T>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(v) => s.serialize_some(&encode(v)),
            None => s.serialize_none(),
        }
    }

    /// serde: optional base64url string to bytes.
    pub fn deserialize<'de, T: TryFrom<Vec<u8>>, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<T>, D::Error> {
        let Some(text) = Option::<String>::deserialize(d)? else {
            return Ok(None);
        };
        let bytes = decode(&text).map_err(|_| D::Error::custom("invalid base64url"))?;
        T::try_from(bytes).map(Some).map_err(|_| D::Error::custom("wrong length"))
    }
}
