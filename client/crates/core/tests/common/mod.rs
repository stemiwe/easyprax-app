//! Shared by the integration tests: a test device (core + temp dir + captured mail + clipboard) and a transport
//! that wraps the real HTTP client so a test can cut the connection or make the server misbehave.

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use easyprax_core::{Core, CoreError, CoreOptions, Host, HttpTransport, KdfParams, Mail, MailError, Mailer, SmtpConfig, Transport, TransportError, TransportResult};
use easyprax_proto::api::{self, ErrorBody};
use easyprax_proto::BlobId;
use serde_json::{json, Value};

pub const PASSPHRASE: &str = "korrekt pferd batterie 7";

#[derive(Default)]
pub struct TestHost {
    pub clipboard: Mutex<Option<String>>,
    /// "Als Mail öffnen": false = no mail program (like the dev bridge); every mail handed over.
    pub mail_program: AtomicBool,
    pub opened: Mutex<Vec<easyprax_core::MailDraft>>,
}

impl Host for TestHost {
    fn clipboard_set(&self, text: &str) -> Result<(), String> {
        *self.clipboard.lock().unwrap() = Some(text.to_string());
        Ok(())
    }
    fn clipboard_get(&self) -> Option<String> {
        self.clipboard.lock().unwrap().clone()
    }
    fn mail_program(&self) -> Result<(), String> {
        if self.mail_program.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err("kein Mailprogramm".into())
        }
    }
    fn open_mail(&self, mail: &easyprax_core::MailDraft) -> Result<(), String> {
        self.opened.lock().unwrap().push(mail.clone());
        Ok(())
    }
}

/// Keeps every mail instead of sending it; can be told to fail like an SMTP server that refuses the login.
#[derive(Default)]
pub struct CaptureMailer {
    pub sent: Mutex<Vec<(SmtpConfig, Mail)>>,
    pub fail: AtomicBool,
}

impl Mailer for CaptureMailer {
    fn send(&self, config: &SmtpConfig, mail: &Mail) -> Result<(), MailError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(MailError::Authentication("535 5.7.8 authentication failed".into()));
        }
        self.sent.lock().unwrap().push((config.clone(), mail.clone()));
        Ok(())
    }
}

pub type HeldPush = Box<dyn FnOnce() -> TransportResult<api::PushResponse> + Send>;

/// What a test can do to a device's connection.
#[derive(Default)]
pub struct Wire {
    /// Every request fails as if there were no network.
    pub offline: AtomicBool,
    /// This many exclusive pushes are answered with `conflict` without reaching the server.
    pub conflicts: AtomicUsize,
    /// Exclusive pushes seen (refused ones included).
    pub exclusive_pushes: AtomicUsize,
    /// All pushes that reached the server.
    pub pushes: AtomicUsize,
    /// The next pull answer loses its first envelope (a server that drops a change).
    pub drop_next: AtomicBool,
    pub logins: AtomicUsize,
    /// The next push reaches the server, but its answer is lost on the way back.
    pub lose_push_answer: AtomicBool,
    /// The next exclusive push is held back on the way to the server: the client sees a timeout, the
    /// request is delivered later with [`Wire::deliver_held`].
    pub hold_exclusive: AtomicBool,
    pub held: Mutex<Option<HeldPush>>,
    /// The next registry request is answered with the answer before the last one (a registry fetched just
    /// before another device was added).
    pub stale_registry: AtomicBool,
    pub registry_seen: Mutex<Vec<api::RegistryResponse>>,
    /// Pull answers claim an empty log (a server restored from an old backup).
    pub rewind: AtomicBool,
    /// The next registry append reaches the server, but its answer is lost.
    pub lose_append_answer: AtomicBool,
}

impl Wire {
    /// The held-back exclusive push arrives at the server now.
    pub fn deliver_held(&self) -> TransportResult<api::PushResponse> {
        let held = self.held.lock().unwrap().take().expect("a push was held back");
        held()
    }
}

pub struct WiredTransport {
    url: String,
    inner: HttpTransport,
    wire: Arc<Wire>,
}

impl WiredTransport {
    fn up(&self) -> TransportResult<()> {
        if self.wire.offline.load(Ordering::SeqCst) {
            Err(TransportError::Offline("test: cable pulled".into()))
        } else {
            Ok(())
        }
    }
}

impl Transport for WiredTransport {
    fn create_practice(&self, req: &api::CreatePracticeRequest) -> TransportResult<api::CreatePracticeResponse> {
        self.up()?;
        self.inner.create_practice(req)
    }
    fn challenge(&self, req: &api::ChallengeRequest) -> TransportResult<api::ChallengeResponse> {
        self.up()?;
        self.inner.challenge(req)
    }
    fn login(&self, req: &api::LoginRequest) -> TransportResult<api::LoginResponse> {
        self.up()?;
        self.wire.logins.fetch_add(1, Ordering::SeqCst);
        self.inner.login(req)
    }
    fn recovery_login(&self, req: &api::RecoveryLoginRequest) -> TransportResult<api::RecoveryLoginResponse> {
        self.up()?;
        self.inner.recovery_login(req)
    }
    fn registry(&self, token: &str) -> TransportResult<api::RegistryResponse> {
        self.up()?;
        let mut seen = self.wire.registry_seen.lock().unwrap();
        if self.wire.stale_registry.swap(false, Ordering::SeqCst) {
            return Ok(seen[seen.len() - 2].clone());
        }
        let answer = self.inner.registry(token)?;
        seen.push(answer.clone());
        Ok(answer)
    }
    fn registry_append(&self, token: &str, req: &api::RegistryAppendRequest) -> TransportResult<api::RegistryAppendResponse> {
        self.up()?;
        let answer = self.inner.registry_append(token, req)?;
        if self.wire.lose_append_answer.swap(false, Ordering::SeqCst) {
            return Err(TransportError::Offline("test: answer lost".into()));
        }
        Ok(answer)
    }
    fn keys(&self, token: &str) -> TransportResult<api::KeysResponse> {
        self.up()?;
        self.inner.keys(token)
    }
    fn pairing_create(&self, token: &str, req: &api::PairingCreateRequest) -> TransportResult<api::PairingCreateResponse> {
        self.up()?;
        self.inner.pairing_create(token, req)
    }
    fn pairing_status(&self, ticket: &str) -> TransportResult<api::PairingStatusResponse> {
        self.up()?;
        self.inner.pairing_status(ticket)
    }
    fn pairing_join(&self, ticket: &str, req: &api::PairingJoinRequest) -> TransportResult<api::Empty> {
        self.up()?;
        self.inner.pairing_join(ticket, req)
    }
    fn push(&self, token: &str, req: &api::PushRequest) -> TransportResult<api::PushResponse> {
        self.up()?;
        if req.base_seq.is_some() && self.wire.hold_exclusive.swap(false, Ordering::SeqCst) {
            let (url, token, req) = (self.url.clone(), token.to_string(), req.clone());
            *self.wire.held.lock().unwrap() = Some(Box::new(move || HttpTransport::new(&url).unwrap().push(&token, &req)));
            return Err(TransportError::Offline("test: timeout, request still on its way".into()));
        }
        if req.base_seq.is_some() {
            self.wire.exclusive_pushes.fetch_add(1, Ordering::SeqCst);
            let refuse = self.wire.conflicts.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok();
            if refuse {
                return Err(TransportError::Server(ErrorBody::conflict(req.base_seq.unwrap_or(0) + 1)));
            }
        }
        self.wire.pushes.fetch_add(1, Ordering::SeqCst);
        let answer = self.inner.push(token, req)?;
        if self.wire.lose_push_answer.swap(false, Ordering::SeqCst) {
            return Err(TransportError::Offline("test: answer lost".into()));
        }
        Ok(answer)
    }
    fn pull(&self, token: &str, query: api::PullQuery) -> TransportResult<api::PullResponse> {
        self.up()?;
        let mut response = self.inner.pull(token, query)?;
        if self.wire.rewind.load(Ordering::SeqCst) {
            return Ok(api::PullResponse { batches: Vec::new(), head_seq: 0, has_more: false, compacted_before: None });
        }
        if !response.batches.is_empty() && self.wire.drop_next.swap(false, Ordering::SeqCst) {
            response.batches.remove(0);
        }
        Ok(response)
    }
    fn compact(&self, token: &str, req: &api::CompactRequest) -> TransportResult<api::CompactResponse> {
        self.up()?;
        self.inner.compact(token, req)
    }
    fn blob_put(&self, token: &str, id: BlobId, data: &[u8]) -> TransportResult<api::BlobPutResponse> {
        self.up()?;
        self.inner.blob_put(token, id, data)
    }
    fn blob_get(&self, token: &str, id: BlobId) -> TransportResult<Vec<u8>> {
        self.up()?;
        self.inner.blob_get(token, id)
    }
    fn meet_key_put(&self, token: &str, req: &api::MeetKey) -> TransportResult<api::Empty> {
        self.up()?;
        self.inner.meet_key_put(token, req)
    }
    fn backup_list(&self, token: &str) -> TransportResult<api::BackupListResponse> {
        self.up()?;
        self.inner.backup_list(token)
    }
    fn backup_put(&self, token: &str, date: &str, data: &[u8]) -> TransportResult<api::BackupPutResponse> {
        self.up()?;
        self.inner.backup_put(token, date, data)
    }
    fn backup_get(&self, token: &str, date: &str) -> TransportResult<Vec<u8>> {
        self.up()?;
        self.inner.backup_get(token, date)
    }
    fn backup_delete(&self, token: &str, date: &str) -> TransportResult<api::Empty> {
        self.up()?;
        self.inner.backup_delete(token, date)
    }
}

pub struct Device {
    pub core: Arc<Core>,
    pub dir: tempfile::TempDir,
    pub host: Arc<TestHost>,
    pub mailer: Arc<CaptureMailer>,
    pub wire: Arc<Wire>,
}

fn options(mailer: &Arc<CaptureMailer>, wire: &Arc<Wire>) -> CoreOptions {
    let wire = wire.clone();
    CoreOptions {
        kdf: KdfParams::INSECURE_TEST,
        mailer: mailer.clone(),
        connect: Arc::new(move |url| Ok(Arc::new(WiredTransport { url: url.to_string(), inner: HttpTransport::new(url)?, wire: wire.clone() }) as Arc<dyn Transport>)),
    }
}

impl Device {
    pub fn new() -> Device {
        let dir = tempfile::Builder::new().prefix("easyprax-core-").tempdir().unwrap();
        let host = Arc::new(TestHost::default());
        let mailer = Arc::new(CaptureMailer::default());
        let wire = Arc::new(Wire::default());
        let core = Arc::new(Core::with_options(dir.path().join("data"), host.clone(), options(&mailer, &wire)).unwrap());
        Device { core, dir, host, mailer, wire }
    }

    /// The app is closed and started again on the same data directory.
    pub fn restart(&mut self) {
        self.core = Arc::new(Core::with_options(self.data_dir(), self.host.clone(), options(&self.mailer, &self.wire)).unwrap());
    }

    pub fn data_dir(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    pub fn try_call(&self, cmd: &str, args: Value) -> Result<Value, CoreError> {
        self.core.dispatch(cmd, args)
    }

    pub fn call(&self, cmd: &str, args: Value) -> Value {
        match self.core.dispatch(cmd, args.clone()) {
            Ok(value) => value,
            Err(e) => panic!("{cmd} {args} failed: {} ({})", e.message, e.code),
        }
    }

    pub fn code(&self, cmd: &str, args: Value) -> String {
        match self.core.dispatch(cmd, args.clone()) {
            Ok(value) => panic!("{cmd} {args} should fail, got {value}"),
            Err(e) => {
                assert!(!e.message.is_empty());
                e.code
            }
        }
    }

    /// Setup to the end; returns the recovery key as printed.
    pub fn setup(&self, practice: &str, label: &str) -> String {
        let info = self.call("setup_begin", json!({"practice_name": practice, "passphrase": PASSPHRASE, "device_label": label}));
        let groups: Vec<String> = info["groups"].as_array().unwrap().iter().map(|g| g.as_str().unwrap().to_string()).collect();
        let mut answers = serde_json::Map::new();
        for index in info["confirm"].as_array().unwrap() {
            let index = index.as_u64().unwrap() as usize;
            answers.insert(index.to_string(), json!(groups[index].to_lowercase()));
        }
        let state = self.call("setup_confirm", json!({ "answers": answers }));
        assert_eq!(state["stage"], "unlocked");
        groups.join("-")
    }

    pub fn list(&self, rtype: &str) -> Vec<Value> {
        self.call("list", json!({ "type": rtype })).as_array().unwrap().clone()
    }

    pub fn save(&self, rtype: &str, id: Option<&str>, fields: Value) -> Value {
        self.call("save", json!({ "type": rtype, "id": id, "fields": fields }))
    }

    pub fn sync(&self) -> Value {
        let status = self.call("sync_now", json!({}));
        assert_eq!(status["state"], "idle", "sync failed: {status}");
        status
    }

    pub fn client(&self, first: &str, last: &str, extra: Value) -> String {
        let mut fields = json!({"first_name": first, "last_name": last, "started_on": "2026-01-10", "gender": "F"});
        for (k, v) in extra.as_object().unwrap() {
            fields[k] = v.clone();
        }
        self.save("client", None, fields)["id"].as_str().unwrap().to_string()
    }

    /// The core's today (a new session's date).
    pub fn today() -> String {
        let d = Device::new();
        d.setup("Praxis Datum", "Uhr");
        let client = d.client("Nina", "Muster", json!({}));
        d.save("session", None, json!({ "client_id": client }))["date"].as_str().unwrap().to_string()
    }

    pub fn smtp(&self) {
        self.save(
            "practice",
            None,
            json!({"sender_email": "rechnungen@example.at", "smtp_host": "mail.example.at", "smtp_user": "rechnungen@example.at", "smtp_password": "geheim-smtp", "default_fee": "90.00"}),
        );
    }
}

/// A second device that joins `a`'s practice (synced) and has all its data.
pub fn pair(server: &easyprax_sync::TestServer, a: &Device) -> Device {
    let offer = a.call("pairing_start", json!({}));
    let b = Device::new();
    let code = offer["code"].as_str().unwrap().to_lowercase().replace('-', " ");
    b.call("pairing_join", json!({"server_url": server.url, "code": code, "passphrase": PASSPHRASE, "device_label": "Tablet"}));
    assert_eq!(a.call("pairing_state", json!({}))["state"], "confirm");
    a.call("pairing_confirm", json!({"accept": true}));
    assert_eq!(b.call("pairing_state", json!({}))["state"], "done");
    b.sync();
    b
}

/// Every file under `dir`, with its bytes.
pub fn files(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                out.push((path.clone(), std::fs::read(&path).unwrap()));
            }
        }
    }
    out
}

pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Field names of an interface in `client/src/lib/api.ts`: (required, optional).
pub fn api_fields(interface: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../src/lib/api.ts");
    let source = std::fs::read_to_string(path).unwrap();
    let start = source.find(&format!("export interface {interface} {{")).unwrap_or_else(|| panic!("no interface {interface} in api.ts"));
    let body = &source[start + source[start..].find('{').unwrap() + 1..];
    // Drop comments, then keep only what is at brace depth 0 of the body.
    let mut flat = String::new();
    let mut depth = 0i32;
    'lines: for line in body.lines() {
        let line = line.split("//").next().unwrap_or("");
        for c in line.chars() {
            match c {
                '{' | '<' | '(' | '[' => depth += 1,
                '>' | ')' | ']' => depth -= 1,
                '}' if depth == 0 => break 'lines,
                '}' => depth -= 1,
                _ if depth == 0 => flat.push(c),
                _ => {}
            }
        }
        flat.push(';');
    }
    let (mut required, mut optional) = (BTreeSet::new(), BTreeSet::new());
    for part in flat.split(';') {
        let Some((name, _)) = part.split_once(':') else { continue };
        let name = name.trim();
        if name.is_empty() || name.starts_with("/*") || name.starts_with('*') {
            continue;
        }
        match name.strip_suffix('?') {
            Some(name) => optional.insert(name.trim().to_string()),
            None => required.insert(name.to_string()),
        };
    }
    assert!(!required.is_empty(), "no fields found for {interface}");
    (required, optional)
}

/// The value has every required field of the interface and nothing the interface does not know.
pub fn assert_shape(interface: &str, value: &Value) {
    let (required, optional) = api_fields(interface);
    let have: BTreeSet<String> = value.as_object().unwrap_or_else(|| panic!("{interface}: not an object: {value}")).keys().cloned().collect();
    let missing: Vec<_> = required.difference(&have).collect();
    let extra: Vec<_> = have.iter().filter(|k| !required.contains(*k) && !optional.contains(*k)).collect();
    assert!(missing.is_empty() && extra.is_empty(), "{interface}: missing {missing:?}, not in api.ts {extra:?} in {value}");
}
