//! Identifiers: newtypes over UUIDs, written as hyphenated lowercase strings in every format.

use std::{fmt, str::FromStr};

use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::{crypto, Error};

fn random_uuid() -> Uuid {
    uuid::Builder::from_random_bytes(crypto::random()).into_uuid()
}

macro_rules! uuid_id {
    ($(#[$meta:meta])* $name:ident, $new_doc:literal, $new:expr) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Uuid);

        impl $name {
            #[doc = $new_doc]
            #[allow(clippy::new_without_default)]
            pub fn new() -> Self {
                Self($new)
            }
            /// Wraps an existing UUID.
            pub const fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }
            /// The UUID.
            pub const fn as_uuid(&self) -> &Uuid {
                &self.0
            }
            /// From the 16 raw bytes.
            pub const fn from_bytes(bytes: [u8; 16]) -> Self {
                Self(Uuid::from_bytes(bytes))
            }
            /// The 16 raw bytes (the form used inside signatures and AADs).
            pub const fn as_bytes(&self) -> &[u8; 16] {
                self.0.as_bytes()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0.hyphenated(), f)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), self.0.hyphenated())
            }
        }

        impl FromStr for $name {
            type Err = Error;
            fn from_str(s: &str) -> Result<Self, Error> {
                Uuid::try_parse(s).map(Self).map_err(|_| Error::Malformed("uuid"))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(&self.0.hyphenated())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let text = String::deserialize(d)?;
                text.parse().map_err(|_| D::Error::custom("invalid UUID"))
            }
        }
    };
}

uuid_id!(
    /// A practice (tenant) on the sync server. Random, chosen by the founding device.
    PracticeId,
    "A new random id (UUIDv4: no creation time in it).",
    random_uuid()
);
uuid_id!(
    /// One app installation.
    DeviceId,
    "A new id (UUIDv7).",
    Uuid::now_v7()
);
uuid_id!(
    /// A record of any type (client, session, invoice …).
    RecordId,
    "A new id (UUIDv7, sorts by creation time).",
    Uuid::now_v7()
);
uuid_id!(
    /// An encrypted blob on the sync server.
    BlobId,
    "A new random id (UUIDv4: no creation time in it).",
    random_uuid()
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_strings_in_json_and_cbor() {
        let id = RecordId::new();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{id}\""));
        assert_eq!(serde_json::from_str::<RecordId>(&json).unwrap(), id);
        let mut cbor = Vec::new();
        ciborium::into_writer(&id, &mut cbor).unwrap();
        let back: RecordId = ciborium::from_reader(cbor.as_slice()).unwrap();
        assert_eq!(back, id);
        assert_eq!(id.to_string().parse::<RecordId>().unwrap(), id);
        assert!("nonsense".parse::<DeviceId>().is_err());
        assert_eq!(id.as_uuid().get_version_num(), 7);
        assert_eq!(PracticeId::new().as_uuid().get_version_num(), 4);
    }
}
