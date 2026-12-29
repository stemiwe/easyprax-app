//! easyPrax 2 sync server (design `docs/e2e-design.md`, sections 5–7).
//!
//! It stores ciphertext only and cannot read or forge anything: every registry entry, wrapped
//! key and envelope is verified with the `easyprax-proto` crate before it is stored, and what
//! clients get back they verify again themselves.
//!
//! # Use
//! - Binary `easyprax-sync`: plain HTTP on `EASYPRAX_SYNC_LISTEN`, data under
//!   `EASYPRAX_SYNC_DATA` (see [`Config::from_env`]).
//! - Library: [`app`] gives the `axum::Router`, [`serve`] runs it on a listener, and
//!   [`spawn_test_server`] starts a server with an in-memory database on its own thread, for
//!   tests of other crates (usable from synchronous code).
//!
//! # Not logged, not stored
//! No request log, no IP address anywhere but the in-memory rate limiter.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod error;
mod http;
mod rate;
mod store;

use std::{
    future::Future,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub use error::ApiError;
pub use http::app;
pub use rate::RateLimit;

pub use store::{AccessCode, PracticeInfo};
use store::Store;

/// Access-code and practice administration on the database of a stopped or running server, for the
/// `easyprax-sync new-code` / `list-codes` / `list-practices` / `suspend` / `resume` commands.
/// Opens only `sync.db` in `data_dir` (safe next to a running server).
pub mod admin {
    use std::path::Path;

    use easyprax_proto::PracticeId;

    use crate::store;
    pub use crate::store::{AccessCode, PracticeInfo};

    /// `count` fresh codes in plain text (sync-only); their hashes are stored as unused.
    pub fn new_codes(data_dir: &Path, count: usize) -> Result<Vec<String>, String> {
        new_codes_with_video(data_dir, count, false)
    }

    /// `count` fresh codes in plain text with optional video-meetings entitlement.
    pub fn new_codes_with_video(data_dir: &Path, count: usize, video_enabled: bool) -> Result<Vec<String>, String> {
        let conn = store::open_admin(data_dir)?;
        store::new_access_codes(&conn, count, crate::unix_now(), video_enabled)
    }

    /// Every code: hash prefix, created, used (when, for which practice), video flag.
    pub fn list_codes(data_dir: &Path) -> Result<Vec<AccessCode>, String> {
        let conn = store::open_admin(data_dir)?;
        store::list_access_codes(&conn)
    }

    /// Every practice: id, created_at, active devices, used bytes, head seq, status, video flag, label.
    pub fn list_practices(data_dir: &Path) -> Result<Vec<PracticeInfo>, String> {
        let conn = store::open_admin(data_dir)?;
        store::list_practices(&conn)
    }

    /// Enables or disables video meetings (`PUT /v1/meet-key`) for a practice without touching existing meet keys.
    pub fn set_video_enabled(data_dir: &Path, practice_id: PracticeId, enabled: bool) -> Result<(), String> {
        let conn = store::open_admin(data_dir)?;
        store::set_video_enabled(&conn, practice_id, enabled)
    }

    /// Sets (or clears if empty) the operator label for a practice.
    pub fn set_practice_label(data_dir: &Path, practice_id: PracticeId, label: &str) -> Result<(), String> {
        let conn = store::open_admin(data_dir)?;
        store::set_practice_label(&conn, practice_id, label)
    }

    /// Suspends a practice (blocks writes, keeps read/export open) and clears active pairing tickets.
    pub fn suspend_practice(data_dir: &Path, practice_id: PracticeId) -> Result<(), String> {
        let conn = store::open_admin(data_dir)?;
        store::suspend_practice(&conn, practice_id, crate::unix_now())
    }

    /// Resumes a suspended practice.
    pub fn resume_practice(data_dir: &Path, practice_id: PracticeId) -> Result<(), String> {
        let conn = store::open_admin(data_dir)?;
        store::resume_practice(&conn, practice_id)
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Size and rate limits.
#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    /// Bytes of envelopes and blobs one practice may store (`too_large` beyond it).
    pub quota_bytes: u64,
    /// Bytes stored across all practices (`quota` / HTTP 507 beyond it; `0` = unlimited).
    pub max_total_bytes: u64,
    /// Minimum free disk bytes required on `data_dir` before accepting writes (`0` = disabled).
    pub min_free_bytes: u64,
    /// Registry entries, wrapped keys and the key ring count against the quota too, but may
    /// exceed it by this much, so that a practice whose data filled the quota can still add
    /// and revoke devices and rotate keys.
    pub registry_reserve_bytes: u64,
    /// Largest JSON body of every authenticated request except a push.
    pub max_json_body_bytes: usize,
    /// Largest JSON body of unauthenticated endpoints (`/v1/auth/*`, `/v1/practices`,
    /// `/v1/pairing/*`).
    pub max_unauth_json_body_bytes: usize,
    /// Largest JSON body of `POST /changes`. Each envelope is also limited by the protocol
    /// (2 MiB binary); a client with more than fits splits the push.
    pub max_push_body_bytes: usize,
    /// A pull answer stops growing after this many envelope bytes (it always has at least one).
    pub max_pull_bytes: usize,
    /// Pairing mailboxes a practice may have open at once.
    pub max_open_pairings: u32,
    /// Bucket per client IP address, for requests without a valid token.
    pub ip_rate: RateLimit,
    /// Bucket per practice, for requests with a valid token.
    pub practice_rate: RateLimit,
    /// Bucket per client IP address for refused access codes: once it is empty, creating a
    /// practice from that address is refused without looking at the code.
    pub access_code_fail_rate: RateLimit,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            quota_bytes: 5 * 1024 * 1024 * 1024,
            max_total_bytes: 20 * 1024 * 1024 * 1024,
            min_free_bytes: 2 * 1024 * 1024 * 1024,
            registry_reserve_bytes: 16 * 1024 * 1024,
            max_json_body_bytes: 1024 * 1024,
            max_unauth_json_body_bytes: 64 * 1024,
            max_push_body_bytes: 32 * 1024 * 1024,
            max_pull_bytes: 16 * 1024 * 1024,
            max_open_pairings: 8,
            ip_rate: RateLimit::new(120, 2.0),
            practice_rate: RateLimit::new(1200, 20.0),
            // 10 wrong codes at once, then one more every 6 minutes
            access_code_fail_rate: RateLimit::new(10, 1.0 / 360.0),
        }
    }
}

/// Server settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Address the binary listens on.
    pub listen: SocketAddr,
    /// Directory of the database (`sync.db`) and the blobs (`blobs/`). `None`: all in memory.
    pub data_dir: Option<PathBuf>,
    /// Take the client address for rate limiting from the `X-Real-IP` header (set by nginx)
    /// instead of the TCP peer. Only behind a reverse proxy that always sets it.
    pub trust_proxy: bool,
    /// `POST /v1/practices` needs an unused one-time access code (made with
    /// `easyprax-sync new-code`, stored hashed), which it then uses up; joining a practice
    /// (pairing, recovery) needs none. `false`: anyone who reaches the server may create a
    /// practice (local use, tests).
    pub access_codes: bool,
    /// Limits.
    pub limits: Limits,
}

impl Default for Config {
    /// The binary's defaults: `127.0.0.1:8787`, data in `./sync-data`.
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 8787)),
            data_dir: Some(PathBuf::from("./sync-data")),
            trust_proxy: false,
            access_codes: false,
            limits: Limits::default(),
        }
    }
}

impl Config {
    /// Nothing on disk and no rate limits: for tests.
    pub fn in_memory() -> Self {
        let limits = Limits {
            min_free_bytes: 0,
            ip_rate: RateLimit::unlimited(),
            practice_rate: RateLimit::unlimited(),
            access_code_fail_rate: RateLimit::unlimited(),
            ..Limits::default()
        };
        Self { data_dir: None, limits, ..Self::default() }
    }

    /// Settings from the environment:
    /// `EASYPRAX_SYNC_LISTEN` (default `127.0.0.1:8787`), `EASYPRAX_SYNC_DATA` (default
    /// `./sync-data`), `EASYPRAX_SYNC_QUOTA_BYTES` (default 5 GiB per practice),
    /// `EASYPRAX_SYNC_MAX_TOTAL_BYTES` (default 20 GiB across all practices; `0` = unlimited),
    /// `EASYPRAX_SYNC_MIN_FREE_BYTES` (default 2 GiB free-space floor; `0` = disabled),
    /// `EASYPRAX_SYNC_TRUST_PROXY` (`1`: rate-limit by the `X-Real-IP` header),
    /// `EASYPRAX_SYNC_ACCESS_CODES` (`1`: creating a practice needs a one-time access code,
    /// see [`Config::access_codes`]; unset: open).
    pub fn from_env() -> Result<Self, String> {
        let mut config = Self::default();
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        if let Some(listen) = var("EASYPRAX_SYNC_LISTEN") {
            config.listen = listen.parse().map_err(|_| format!("EASYPRAX_SYNC_LISTEN: not an address: {listen}"))?;
        }
        if let Some(dir) = var("EASYPRAX_SYNC_DATA") {
            config.data_dir = Some(PathBuf::from(dir));
        }
        if let Some(quota) = var("EASYPRAX_SYNC_QUOTA_BYTES") {
            config.limits.quota_bytes = quota.parse().map_err(|_| format!("EASYPRAX_SYNC_QUOTA_BYTES: not a number: {quota}"))?;
        }
        if let Some(max_total) = var("EASYPRAX_SYNC_MAX_TOTAL_BYTES") {
            config.limits.max_total_bytes = max_total.parse().map_err(|_| format!("EASYPRAX_SYNC_MAX_TOTAL_BYTES: not a number: {max_total}"))?;
        }
        if let Some(min_free) = var("EASYPRAX_SYNC_MIN_FREE_BYTES") {
            config.limits.min_free_bytes = min_free.parse().map_err(|_| format!("EASYPRAX_SYNC_MIN_FREE_BYTES: not a number: {min_free}"))?;
        }
        let flag = |name: &str| var(name).is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes"));
        config.trust_proxy = flag("EASYPRAX_SYNC_TRUST_PROXY");
        config.access_codes = flag("EASYPRAX_SYNC_ACCESS_CODES");
        if var("EASYPRAX_SYNC_REGISTRATION_TOKEN").is_some() {
            return Err("EASYPRAX_SYNC_REGISTRATION_TOKEN is gone: use EASYPRAX_SYNC_ACCESS_CODES=1 and `easyprax-sync new-code`".into());
        }
        Ok(config)
    }
}

struct Inner {
    store: Mutex<Store>,
    limiter: rate::Limiter,
    config: Config,
    /// Seconds added to the system clock (tests jump ahead with [`State::advance_clock`]).
    clock_offset: AtomicU64,
}

/// The server's shared state: database, blob store, rate limiter. Cheap to clone.
#[derive(Clone)]
pub struct State(Arc<Inner>);

impl State {
    /// Opens the database and blob directory of `config` (creating them if needed).
    pub fn open(config: Config) -> Result<Self, String> {
        let store = Store::open(config.data_dir.as_deref(), config.limits.clone())?;
        Ok(Self(Arc::new(Inner {
            store: Mutex::new(store),
            limiter: rate::Limiter::default(),
            config,
            clock_offset: AtomicU64::new(0),
        })))
    }

    /// A state with an in-memory database and blob store and no rate limits
    /// ([`Config::in_memory`]).
    pub fn in_memory() -> Self {
        Self::open(Config::in_memory()).expect("an in-memory database always opens")
    }

    /// The settings the state was opened with.
    pub fn config(&self) -> &Config {
        &self.0.config
    }

    /// Moves the server's clock ahead (tests: let tokens, nonces and pairing tickets expire).
    pub fn advance_clock(&self, by: Duration) {
        self.0.clock_offset.fetch_add(by.as_secs(), Ordering::Relaxed);
    }

    /// Drops expired tokens, nonces and pairing mailboxes ([`serve`] does this every minute).
    pub fn purge_expired(&self) {
        let now = self.now();
        let _ = self.0.store.lock().unwrap_or_else(|e| e.into_inner()).purge(now);
    }

    /// Makes `count` fresh one-time access codes (sync-only) and returns them in plain text (only their
    /// hashes are stored).
    pub fn new_access_codes(&self, count: usize) -> Result<Vec<String>, String> {
        self.new_access_codes_with_video(count, false)
    }

    /// Makes `count` fresh one-time access codes with optional video-meetings entitlement.
    pub fn new_access_codes_with_video(&self, count: usize, video_enabled: bool) -> Result<Vec<String>, String> {
        let now = self.now();
        let store = self.0.store.lock().unwrap_or_else(|e| e.into_inner());
        store::new_access_codes(store.conn(), count, now, video_enabled)
    }

    /// Enables or disables video meetings (`PUT /v1/meet-key`) for a practice without invalidating existing links.
    pub fn set_video_enabled(&self, practice_id: easyprax_proto::PracticeId, enabled: bool) -> Result<(), String> {
        let store = self.0.store.lock().unwrap_or_else(|e| e.into_inner());
        store::set_video_enabled(store.conn(), practice_id, enabled)
    }

    /// Sets (or clears) the operator label for a practice.
    pub fn set_practice_label(&self, practice_id: easyprax_proto::PracticeId, label: &str) -> Result<(), String> {
        let store = self.0.store.lock().unwrap_or_else(|e| e.into_inner());
        store::set_practice_label(store.conn(), practice_id, label)
    }

    /// Every access code without its text: see [`AccessCode`].
    pub fn access_codes(&self) -> Result<Vec<AccessCode>, String> {
        let store = self.0.store.lock().unwrap_or_else(|e| e.into_inner());
        store::list_access_codes(store.conn())
    }

    /// Every practice stored on this server.
    pub fn list_practices(&self) -> Result<Vec<PracticeInfo>, String> {
        let store = self.0.store.lock().unwrap_or_else(|e| e.into_inner());
        store::list_practices(store.conn())
    }

    /// Suspends a practice (blocks writes, keeps read/export open) and deletes active pairings.
    pub fn suspend_practice(&self, practice_id: easyprax_proto::PracticeId) -> Result<(), String> {
        let now = self.now();
        let store = self.0.store.lock().unwrap_or_else(|e| e.into_inner());
        store::suspend_practice(store.conn(), practice_id, now)
    }

    /// Resumes a suspended practice.
    pub fn resume_practice(&self, practice_id: easyprax_proto::PracticeId) -> Result<(), String> {
        let store = self.0.store.lock().unwrap_or_else(|e| e.into_inner());
        store::resume_practice(store.conn(), practice_id)
    }

    /// Rows in the short-lived tables `(tokens, nonces, pairing mailboxes)`, for tests.
    #[doc(hidden)]
    pub fn transient_counts(&self) -> (u64, u64, u64) {
        self.0.store.lock().unwrap_or_else(|e| e.into_inner()).transient_counts().unwrap_or_default()
    }

    /// Unix time in seconds.
    fn now(&self) -> u64 {
        let system = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        system + self.0.clock_offset.load(Ordering::Relaxed)
    }

    /// Runs `f` with the store on the blocking pool. One request at a time holds the store, so
    /// every `f` is atomic.
    async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store, u64) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            let now = state.now();
            let mut store = state.0.store.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut store, now)
        })
        .await
        .unwrap_or_else(|_| Err(ApiError::internal("the request failed")))
    }
}

/// Serves the API on `listener` until the task is dropped.
pub async fn serve(listener: tokio::net::TcpListener, state: State) -> std::io::Result<()> {
    serve_with_shutdown(listener, state, std::future::pending()).await
}

/// Serves the API on `listener` until `shutdown` completes, then lets open requests finish.
pub async fn serve_with_shutdown(
    listener: tokio::net::TcpListener,
    state: State,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let housekeeping = tokio::spawn({
        let state = state.clone();
        async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                let state = state.clone();
                let _ = tokio::task::spawn_blocking(move || state.purge_expired()).await;
            }
        }
    });
    let service = app(state).into_make_service_with_connect_info::<SocketAddr>();
    let result = axum::serve(listener, service).with_graceful_shutdown(shutdown).await;
    housekeeping.abort();
    result
}

/// A server on `127.0.0.1` with an ephemeral port, running on its own thread. Stops when
/// dropped.
pub struct TestServer {
    /// Base URL without a trailing slash, e.g. `http://127.0.0.1:40123` (the API is under
    /// `/v1`, see `easyprax_proto::api::paths`).
    pub url: String,
    /// The address it listens on.
    pub addr: SocketAddr,
    /// The server's state, e.g. for [`State::advance_clock`].
    pub state: State,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Starts a server with an in-memory database and no rate limits ([`Config::in_memory`]) on its
/// own thread and runtime. Callable from synchronous code and from inside another runtime.
///
/// # Panics
/// If no local port can be bound or the thread cannot start.
pub fn spawn_test_server() -> TestServer {
    spawn_test_server_with(Config::in_memory())
}

/// Like [`spawn_test_server`] with your own settings (`listen` is ignored: always an ephemeral
/// port on `127.0.0.1`).
///
/// # Panics
/// If the state cannot be opened, no local port can be bound or the thread cannot start.
pub fn spawn_test_server_with(config: Config) -> TestServer {
    let state = State::open(config).expect("cannot open the server state");
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("cannot bind a local port");
    listener.set_nonblocking(true).expect("cannot make the listener non-blocking");
    let addr = listener.local_addr().expect("the listener has an address");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server_state = state.clone();
    let thread = std::thread::Builder::new()
        .name("easyprax-sync-test".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("cannot start a runtime");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).expect("cannot use the listener");
                tokio::select! {
                    _ = serve(listener, server_state) => {}
                    _ = stopped => {}
                }
            });
            // Open keep-alive connections of test clients must not keep the thread alive.
            runtime.shutdown_background();
        })
        .expect("cannot start the server thread");
    TestServer { url: format!("http://{addr}"), addr, state, stop: Some(stop), thread: Some(thread) }
}
