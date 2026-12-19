use crate::{codes::CodeError, registry::RegistryError};

/// Errors of this crate.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// A signature did not verify, or the signer is not the claimed device.
    #[error("signature verification failed")]
    BadSignature,
    /// The key ring has no practice key for this epoch.
    #[error("no practice key for epoch {0}")]
    UnknownEpoch(u32),
    /// Authenticated decryption failed: wrong key, wrong context or altered data.
    #[error("decryption failed")]
    Decrypt,
    /// The data does not have the expected structure.
    #[error("malformed data: {0}")]
    Malformed(&'static str),
    /// A size limit was exceeded.
    #[error("size limit exceeded")]
    TooLarge,
    /// Made by a newer version of the protocol.
    #[error("unsupported version {0}")]
    UnsupportedVersion(u32),
    /// A pairing message was not made with the pairing secret.
    #[error("message authentication failed")]
    BadMac,
    /// Key bytes that are not a valid key.
    #[error("invalid key material")]
    InvalidKey,
    /// A typed code (recovery key, pairing code) is wrong.
    #[error(transparent)]
    Code(#[from] CodeError),
    /// The device registry chain is invalid.
    #[error(transparent)]
    Registry(#[from] RegistryError),
}
