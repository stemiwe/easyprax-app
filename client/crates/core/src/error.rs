//! The error the UI gets, and short constructors for the codes listed in `api.ts`.

use serde::Serialize;

/// Error as the UI gets it: `code` for logic, `message` in German, ready to show.
#[derive(Debug, Clone, Serialize)]
pub struct CoreError {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for CoreError {}

pub(crate) type Result<T, E = CoreError> = std::result::Result<T, E>;

pub(crate) fn err(code: &str, message: impl Into<String>) -> CoreError {
    CoreError { code: code.into(), message: message.into() }
}

pub(crate) fn fail<T>(code: &str, message: impl Into<String>) -> Result<T> {
    Err(err(code, message))
}

pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T> {
    fail("invalid", message)
}

pub(crate) fn locked() -> CoreError {
    err("locked", "Die Anwendung ist gesperrt.")
}

pub(crate) fn not_found(message: &str) -> CoreError {
    err("not_found", message)
}

/// Something that should not happen (disk, database, a bug). The detail is technical and holds no record content.
pub(crate) fn internal(what: impl std::fmt::Display) -> CoreError {
    err("internal", format!("Interner Fehler: {what}"))
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        internal(format!("Datenbank ({e})"))
    }
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        internal(format!("Dateizugriff ({e})"))
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        internal(format!("Datenformat ({e})"))
    }
}

impl From<easyprax_proto::Error> for CoreError {
    fn from(e: easyprax_proto::Error) -> Self {
        internal(format!("Protokoll ({e})"))
    }
}
