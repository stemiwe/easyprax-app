//! Test client: builds valid requests with the protocol crate and sends them either straight
//! into the router or over real HTTP.
#![allow(dead_code)]

use std::collections::BTreeMap;

use axum::{body::Body, http::Request, Router};
use easyprax_proto::{
    api::*,
    auth,
    change::split_into_batches,
    envelope,
    recovery::{self, RecoveryAuthKey},
    registry::{FoundingPin, RegistryHead},
    wrap, BlobId, Change, DeviceKeys, Envelope, Hlc, Op, PracticeId, PracticeKey, RecordId, RecoveryKey, Registry,
    RegistryEntry, RegistryState, Role, FIRST_EPOCH, SCHEMA_VERSION,
};
use easyprax_sync::{Config, State};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;
use tower::ServiceExt;

pub const NOW: u64 = 1_800_000_000_000;

/// How a request reaches the server: `(status, body)`.
pub trait Transport {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> (u16, Vec<u8>);
}

/// Straight into the router, no socket.
pub struct Direct {
    app: Router,
    runtime: tokio::runtime::Runtime,
}

impl Transport for Direct {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> (u16, Vec<u8>) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let request = request.body(body.map_or_else(Body::empty, Body::from)).unwrap();
        self.runtime.block_on(async {
            let response = self.app.clone().oneshot(request).await.unwrap();
            let status = response.status().as_u16();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (status, bytes.to_vec())
        })
    }
}

/// Over HTTP to a base URL.
pub struct Http {
    base: String,
    agent: ureq::Agent,
}

impl Transport for Http {
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> (u16, Vec<u8>) {
        let url = format!("{}{path}", self.base);
        let bearer = token.map(|t| format!("Bearer {t}"));
        let response = match method {
            "GET" => {
                let mut request = self.agent.get(&url);
                if let Some(bearer) = &bearer {
                    request = request.header("authorization", bearer);
                }
                request.call()
            }
            "POST" | "PUT" => {
                let mut request = if method == "POST" { self.agent.post(&url) } else { self.agent.put(&url) };
                if let Some(bearer) = &bearer {
                    request = request.header("authorization", bearer);
                }
                request.send(&body.unwrap_or_default()[..])
            }
            other => panic!("method {other} not used in tests"),
        }
        .unwrap();
        let status = response.status().as_u16();
        let bytes = response.into_body().into_with_config().limit(128 * 1024 * 1024).read_to_vec().unwrap();
        (status, bytes)
    }
}

/// The API as a client sees it.
pub struct Api {
    transport: Box<dyn Transport + Send + Sync>,
}

impl Api {
    /// A fresh in-memory server, called without a socket.
    pub fn direct() -> (Api, State) {
        Self::direct_with(Config::in_memory())
    }

    pub fn direct_with(config: Config) -> (Api, State) {
        let state = State::open(config).unwrap();
        (Self::direct_on(state.clone()), state)
    }

    pub fn direct_on(state: State) -> Api {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        Api { transport: Box::new(Direct { app: easyprax_sync::app(state), runtime }) }
    }

    /// A server reached over HTTP at `base` (e.g. `TestServer::url`).
    pub fn http(base: &str) -> Api {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        Api { transport: Box::new(Http { base: base.to_owned(), agent }) }
    }

    pub fn raw(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> (u16, Vec<u8>) {
        self.transport.send(method, path, token, body)
    }

    /// Sends and checks that an error answer is a well-formed `ErrorBody` with the right status.
    fn bytes(&self, method: &str, path: &str, token: Option<&str>, body: Option<Vec<u8>>) -> Result<Vec<u8>, ErrorBody> {
        let (status, bytes) = self.raw(method, path, token, body);
        if status == 200 {
            return Ok(bytes);
        }
        let error: ErrorBody = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| panic!("{method} {path}: status {status} without an ErrorBody: {}", String::from_utf8_lossy(&bytes)));
        assert_eq!(error.code.http_status(), status, "{method} {path}: status does not match {:?}", error.code);
        Err(error)
    }

    pub fn post<Req: Serialize, Res: DeserializeOwned>(&self, path: &str, token: Option<&str>, body: &Req) -> Result<Res, ErrorBody> {
        let bytes = self.bytes("POST", path, token, Some(serde_json::to_vec(body).unwrap()))?;
        Ok(serde_json::from_slice(&bytes).expect("answer has the documented type"))
    }

    pub fn get<Res: DeserializeOwned>(&self, path: &str, token: Option<&str>) -> Result<Res, ErrorBody> {
        let bytes = self.bytes("GET", path, token, None)?;
        Ok(serde_json::from_slice(&bytes).expect("answer has the documented type"))
    }

    pub fn put_blob(&self, id: BlobId, token: &str, bytes: Vec<u8>) -> Result<BlobPutResponse, ErrorBody> {
        let bytes = self.bytes("PUT", &paths::blob(id), Some(token), Some(bytes))?;
        Ok(serde_json::from_slice(&bytes).unwrap())
    }

    pub fn get_blob(&self, id: BlobId, token: &str) -> Result<Vec<u8>, ErrorBody> {
        self.bytes("GET", &paths::blob(id), Some(token), None)
    }

    // ---- flows -------------------------------------------------------------------------------

    pub fn challenge(&self, practice_id: PracticeId, device: &DeviceKeys) -> Result<ChallengeResponse, ErrorBody> {
        self.post(paths::AUTH_CHALLENGE, None, &ChallengeRequest::Device { practice_id, device_id: device.device_id() })
    }

    pub fn login(&self, practice_id: PracticeId, device: &DeviceKeys) -> Result<String, ErrorBody> {
        let challenge = self.challenge(practice_id, device)?;
        let request = LoginRequest {
            practice_id,
            device_id: device.device_id(),
            nonce: challenge.nonce,
            signature: auth::sign_login(device, practice_id, &challenge.nonce),
        };
        let granted: LoginResponse = self.post(paths::AUTH_LOGIN, None, &request)?;
        assert_eq!(granted.expires_in_secs, TOKEN_TTL_SECS);
        Ok(granted.token)
    }

    /// Creates a practice and logs its founding device in.
    pub fn practice(&self) -> Practice {
        let (create, practice) = Practice::new();
        let created: CreatePracticeResponse = self.post(paths::PRACTICES, None, &create).unwrap();
        assert_eq!(created.practice_id, practice.id);
        let token = self.login(practice.id, &practice.founder).unwrap();
        Practice { token, ..practice }
    }

    /// The chain as the server serves it, verified like a client does.
    pub fn registry(&self, practice: &Practice, token: &str) -> RegistryState {
        let res: RegistryResponse = self.get(paths::REGISTRY, Some(token)).unwrap();
        Registry::verify(&res.entries, practice.id, &FoundingPin::Hash(practice.founding.hash(practice.id)), None).unwrap()
    }

    pub fn append(&self, token: &str, request: &RegistryAppendRequest) -> Result<RegistryHead, ErrorBody> {
        self.post::<_, RegistryAppendResponse>(paths::REGISTRY, Some(token), request).map(|r| r.head)
    }

    /// The founder adds a new device (without the pairing mailbox) and it logs in.
    pub fn add_device(&self, practice: &Practice, role: Role) -> (DeviceKeys, String) {
        let device = DeviceKeys::generate();
        let state = self.registry(practice, &practice.token);
        let request = RegistryAppendRequest {
            entries: vec![Registry::add_device(&state, &practice.founder, device.public(), role, NOW).unwrap()],
            wrapped_keys: vec![wrap::wrap_pk_for_device(&device.public(), practice.id, &practice.pk, &practice.founder).unwrap()],
            ..Default::default()
        };
        self.append(&practice.token, &request).unwrap();
        let token = self.login(practice.id, &device).unwrap();
        (device, token)
    }

    pub fn push(&self, token: &str, base_seq: Option<u64>, batches: Vec<Envelope>) -> Result<PushResponse, ErrorBody> {
        self.post(paths::CHANGES, Some(token), &PushRequest { base_seq, batches })
    }

    pub fn pull(&self, token: &str, after: u64, limit: Option<u32>) -> Result<PullResponse, ErrorBody> {
        let limit = limit.map(|l| format!("&limit={l}")).unwrap_or_default();
        self.get(&format!("{}?after={after}{limit}", paths::CHANGES), Some(token))
    }
}

/// A practice as its founding device knows it.
pub struct Practice {
    pub id: PracticeId,
    pub founder: DeviceKeys,
    pub rk: RecoveryKey,
    pub pk: PracticeKey,
    pub founding: RegistryEntry,
    /// The founder's bearer token (empty until logged in).
    pub token: String,
}

impl Practice {
    /// A new practice and the request that creates it.
    pub fn new() -> (CreatePracticeRequest, Practice) {
        let id = PracticeId::new();
        let founder = DeviceKeys::generate();
        let rk = RecoveryKey::generate();
        let pk = PracticeKey::generate(FIRST_EPOCH);
        let founding = Registry::founding(id, &founder, &RecoveryAuthKey::derive(&rk), NOW);
        let create = CreatePracticeRequest {
            practice_id: id,
            wrapped_key: wrap::wrap_pk_for_device(&founder.public(), id, &pk, &founder).unwrap(),
            wrap_rk: recovery::wrap_rk(&rk, id, &pk),
            founding: founding.clone(),
            access_code: None,
        };
        (create, Practice { id, founder, rk, pk, founding, token: String::new() })
    }

    /// A small envelope of `device` with the given `device_seq` (4096 bytes stored).
    pub fn envelope(&self, device: &DeviceKeys, device_seq: u64) -> Envelope {
        seal(self.id, &self.pk, device, device_seq, &format!("change {device_seq}"))
    }
}

pub fn change(device: &DeviceKeys, name: &str) -> Change {
    Change {
        record_type: "client".into(),
        record_id: RecordId::new(),
        op: Op::Upsert,
        fields: BTreeMap::from([("name".to_string(), json!(name))]),
        hlc: Hlc::now(None, NOW, device.device_id()),
        schema: SCHEMA_VERSION,
    }
}

pub fn seal(practice_id: PracticeId, pk: &PracticeKey, device: &DeviceKeys, device_seq: u64, name: &str) -> Envelope {
    let batches = split_into_batches(vec![change(device, name)]).unwrap();
    envelope::seal(&batches[0], practice_id, device, device_seq, pk).unwrap()
}
