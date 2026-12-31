//! The sync server's API as a trait, and its HTTP implementation. Tests plug in an in-memory server.

use std::io::Read;
use std::time::Duration;

use easyprax_proto::api::{self, paths, ErrorBody, ErrorCode};
use easyprax_proto::blob::MAX_BLOB_STORED_BYTES;
use easyprax_proto::BlobId;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::{err, invalid, CoreError};

const MAX_JSON_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PULL_RESPONSE_BYTES: usize = 48 * 1024 * 1024;

/// Why a request to the sync server gave no usable answer.
#[derive(Debug, Clone)]
pub enum TransportError {
    /// The server could not be reached (no network, refused, timeout, TLS failure).
    Offline(String),
    /// The server answered with an error.
    Server(ErrorBody),
    /// The answer is not what the protocol says (not a sync server, a broken proxy …).
    Protocol(String),
    /// Not sent: the vault was locked while the request was being prepared.
    Cancelled,
}

impl TransportError {
    pub(crate) fn code(&self) -> Option<ErrorCode> {
        match self {
            TransportError::Server(body) => Some(body.code),
            _ => None,
        }
    }
}

pub type TransportResult<T> = Result<T, TransportError>;

/// One sync server. All calls block; none holds a lock of the core.
pub trait Transport: Send + Sync {
    fn create_practice(&self, req: &api::CreatePracticeRequest) -> TransportResult<api::CreatePracticeResponse>;
    fn challenge(&self, req: &api::ChallengeRequest) -> TransportResult<api::ChallengeResponse>;
    fn login(&self, req: &api::LoginRequest) -> TransportResult<api::LoginResponse>;
    fn recovery_login(&self, req: &api::RecoveryLoginRequest) -> TransportResult<api::RecoveryLoginResponse>;
    fn registry(&self, token: &str) -> TransportResult<api::RegistryResponse>;
    fn registry_append(&self, token: &str, req: &api::RegistryAppendRequest) -> TransportResult<api::RegistryAppendResponse>;
    fn keys(&self, token: &str) -> TransportResult<api::KeysResponse>;
    fn pairing_create(&self, token: &str, req: &api::PairingCreateRequest) -> TransportResult<api::PairingCreateResponse>;
    fn pairing_status(&self, ticket: &str) -> TransportResult<api::PairingStatusResponse>;
    fn pairing_join(&self, ticket: &str, req: &api::PairingJoinRequest) -> TransportResult<api::Empty>;
    fn push(&self, token: &str, req: &api::PushRequest) -> TransportResult<api::PushResponse>;
    fn pull(&self, token: &str, query: api::PullQuery) -> TransportResult<api::PullResponse>;
    fn compact(&self, token: &str, req: &api::CompactRequest) -> TransportResult<api::CompactResponse>;
    fn blob_put(&self, token: &str, id: BlobId, data: &[u8]) -> TransportResult<api::BlobPutResponse>;
    fn blob_get(&self, token: &str, id: BlobId) -> TransportResult<Vec<u8>>;
    fn meet_key_put(&self, token: &str, req: &api::MeetKey) -> TransportResult<api::Empty>;
    fn backup_list(&self, _token: &str) -> TransportResult<api::BackupListResponse> {
        Err(TransportError::Server(ErrorBody::new(ErrorCode::NotFound, "not supported")))
    }
    fn backup_put(&self, _token: &str, _date: &str, _data: &[u8]) -> TransportResult<api::BackupPutResponse> {
        Err(TransportError::Server(ErrorBody::new(ErrorCode::NotFound, "not supported")))
    }
    fn backup_get(&self, _token: &str, _date: &str) -> TransportResult<Vec<u8>> {
        Err(TransportError::Server(ErrorBody::new(ErrorCode::NotFound, "not supported")))
    }
    fn backup_delete(&self, _token: &str, _date: &str) -> TransportResult<api::Empty> {
        Err(TransportError::Server(ErrorBody::new(ErrorCode::NotFound, "not supported")))
    }
}

/// The address as stored: trimmed, without a trailing slash. `https://` is required; plain `http://` is
/// accepted only for a server on this machine (`localhost`, `127.0.0.1`, `[::1]`).
pub(crate) fn check_server_url(url: &str) -> Result<String, CoreError> {
    let url = url.trim().trim_end_matches('/').to_string();
    let (scheme, rest) = match url.split_once("://") {
        Some(parts) => parts,
        None => return invalid("Die Server-Adresse muss mit https:// beginnen."),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || url.chars().any(char::is_whitespace) {
        return invalid("Die Server-Adresse ist unvollständig.");
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        format!("[{}]", v6.split(']').next().unwrap_or(""))
    } else {
        authority.split(':').next().unwrap_or("").to_lowercase()
    };
    let local = matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]");
    match scheme.to_lowercase().as_str() {
        "https" => Ok(url),
        "http" if local => Ok(url),
        "http" => invalid("Die Server-Adresse muss mit https:// beginnen (http:// nur für einen Server auf diesem Gerät)."),
        _ => invalid("Die Server-Adresse muss mit https:// beginnen."),
    }
}

/// The real server over HTTPS (rustls with the bundled Mozilla roots; no system TLS library).
pub struct HttpTransport {
    base: String,
    client: reqwest::blocking::Client,
}

impl HttpTransport {
    pub fn new(url: &str) -> Result<Self, CoreError> {
        let base = check_server_url(url)?;
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let tls = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| err("internal", format!("Interner Fehler: TLS ({e})")))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(api::SCHEMA_HEADER, easyprax_proto::SCHEMA_VERSION.into());
        let client = reqwest::blocking::Client::builder()
            .default_headers(headers)
            .tls_backend_preconfigured(tls)
            .https_only(base.starts_with("https://"))
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(40))
            .no_proxy()
            .user_agent(concat!("easyprax/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| err("internal", format!("Interner Fehler: HTTP-Client ({e})")))?;
        Ok(Self { base, client })
    }

    fn finish(&self, sent: reqwest::Result<reqwest::blocking::Response>, limit: usize) -> TransportResult<Vec<u8>> {
        let response = sent.map_err(|e| TransportError::Offline(describe(&e)))?;
        let status = response.status();
        if let Some(len) = response.content_length() {
            if len > limit as u64 {
                return Err(TransportError::Protocol(format!("response too large ({len} bytes)")));
            }
        }
        let mut bytes = Vec::new();
        response
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| TransportError::Offline(e.to_string()))?;
        if bytes.len() > limit {
            return Err(TransportError::Protocol(format!("response exceeds limit ({limit} bytes)")));
        }
        if status.is_success() {
            return Ok(bytes);
        }
        match serde_json::from_slice::<ErrorBody>(&bytes) {
            Ok(body) => Err(TransportError::Server(body)),
            Err(_) => Err(TransportError::Protocol(format!("HTTP {}", status.as_u16()))),
        }
    }

    fn request(&self, method: reqwest::Method, path: &str, token: Option<&str>) -> reqwest::blocking::RequestBuilder {
        let request = self.client.request(method, format!("{}{path}", self.base));
        match token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    fn json<T: DeserializeOwned>(bytes: Vec<u8>) -> TransportResult<T> {
        serde_json::from_slice(&bytes).map_err(|e| TransportError::Protocol(format!("unexpected answer ({e})")))
    }

    fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, token: Option<&str>, body: &B) -> TransportResult<T> {
        Self::json(self.finish(self.request(reqwest::Method::POST, path, token).json(body).send(), MAX_JSON_RESPONSE_BYTES)?)
    }

    fn get<T: DeserializeOwned>(&self, path: &str, token: Option<&str>) -> TransportResult<T> {
        Self::json(self.finish(self.request(reqwest::Method::GET, path, token).send(), MAX_JSON_RESPONSE_BYTES)?)
    }
}

fn describe(e: &reqwest::Error) -> String {
    let mut text = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(inner) = source {
        text = format!("{text}: {inner}");
        source = inner.source();
    }
    text
}

impl Transport for HttpTransport {
    fn create_practice(&self, req: &api::CreatePracticeRequest) -> TransportResult<api::CreatePracticeResponse> {
        self.post(paths::PRACTICES, None, req)
    }
    fn challenge(&self, req: &api::ChallengeRequest) -> TransportResult<api::ChallengeResponse> {
        self.post(paths::AUTH_CHALLENGE, None, req)
    }
    fn login(&self, req: &api::LoginRequest) -> TransportResult<api::LoginResponse> {
        self.post(paths::AUTH_LOGIN, None, req)
    }
    fn recovery_login(&self, req: &api::RecoveryLoginRequest) -> TransportResult<api::RecoveryLoginResponse> {
        self.post(paths::AUTH_RECOVERY, None, req)
    }
    fn registry(&self, token: &str) -> TransportResult<api::RegistryResponse> {
        self.get(paths::REGISTRY, Some(token))
    }
    fn registry_append(&self, token: &str, req: &api::RegistryAppendRequest) -> TransportResult<api::RegistryAppendResponse> {
        self.post(paths::REGISTRY, Some(token), req)
    }
    fn keys(&self, token: &str) -> TransportResult<api::KeysResponse> {
        self.get(paths::KEYS, Some(token))
    }
    fn pairing_create(&self, token: &str, req: &api::PairingCreateRequest) -> TransportResult<api::PairingCreateResponse> {
        self.post(paths::PAIRING, Some(token), req)
    }
    fn pairing_status(&self, ticket: &str) -> TransportResult<api::PairingStatusResponse> {
        self.get(&paths::pairing_ticket(ticket), None)
    }
    fn pairing_join(&self, ticket: &str, req: &api::PairingJoinRequest) -> TransportResult<api::Empty> {
        self.post(&paths::pairing_join(ticket), None, req)
    }
    fn push(&self, token: &str, req: &api::PushRequest) -> TransportResult<api::PushResponse> {
        self.post(paths::CHANGES, Some(token), req)
    }
    fn pull(&self, token: &str, query: api::PullQuery) -> TransportResult<api::PullResponse> {
        let mut path = format!("{}?after={}", paths::CHANGES, query.after);
        if let Some(limit) = query.limit {
            path.push_str(&format!("&limit={limit}"));
        }
        Self::json(self.finish(self.request(reqwest::Method::GET, &path, Some(token)).send(), MAX_PULL_RESPONSE_BYTES)?)
    }
    fn compact(&self, token: &str, req: &api::CompactRequest) -> TransportResult<api::CompactResponse> {
        self.post(paths::COMPACT, Some(token), req)
    }
    fn blob_put(&self, token: &str, id: BlobId, data: &[u8]) -> TransportResult<api::BlobPutResponse> {
        let request = self
            .request(reqwest::Method::PUT, &paths::blob(id), Some(token))
            .header("content-type", "application/octet-stream")
            .body(data.to_vec());
        Self::json(self.finish(request.send(), MAX_JSON_RESPONSE_BYTES)?)
    }
    fn blob_get(&self, token: &str, id: BlobId) -> TransportResult<Vec<u8>> {
        self.finish(self.request(reqwest::Method::GET, &paths::blob(id), Some(token)).send(), MAX_BLOB_STORED_BYTES)
    }
    fn meet_key_put(&self, token: &str, req: &api::MeetKey) -> TransportResult<api::Empty> {
        Self::json(self.finish(self.request(reqwest::Method::PUT, paths::MEET_KEY, Some(token)).json(req).send(), MAX_JSON_RESPONSE_BYTES)?)
    }
    fn backup_list(&self, token: &str) -> TransportResult<api::BackupListResponse> {
        self.get(paths::BACKUPS, Some(token))
    }
    fn backup_put(&self, token: &str, date: &str, data: &[u8]) -> TransportResult<api::BackupPutResponse> {
        let request = self
            .request(reqwest::Method::PUT, &paths::backup(date), Some(token))
            .header("content-type", "application/octet-stream")
            .body(data.to_vec());
        Self::json(self.finish(request.send(), MAX_JSON_RESPONSE_BYTES)?)
    }
    fn backup_get(&self, token: &str, date: &str) -> TransportResult<Vec<u8>> {
        self.finish(
            self.request(reqwest::Method::GET, &paths::backup(date), Some(token)).send(),
            easyprax_proto::backup::MAX_AUTO_BACKUP_BYTES,
        )
    }
    fn backup_delete(&self, token: &str, date: &str) -> TransportResult<api::Empty> {
        Self::json(self.finish(self.request(reqwest::Method::DELETE, &paths::backup(date), Some(token)).send(), MAX_JSON_RESPONSE_BYTES)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_required_except_on_this_machine() {
        for good in ["https://sync.easyprax.at", "https://sync.example.at:8443/", "http://localhost:8787", "http://127.0.0.1:1", "http://[::1]:9000/", " HTTPS://x.at "] {
            assert!(check_server_url(good).is_ok(), "{good}");
        }
        assert_eq!(check_server_url("https://sync.example.at/").unwrap(), "https://sync.example.at");
        for bad in ["http://sync.example.at", "http://localhost.evil.at", "http://127.0.0.1.evil.at:80", "ftp://localhost", "sync.example.at", "https://", "http://user@localhost", "https://a b"] {
            assert_eq!(check_server_url(bad).unwrap_err().code, "invalid", "{bad}");
        }
        assert!(HttpTransport::new("https://sync.example.at").is_ok());
    }
}
