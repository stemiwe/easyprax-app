//! The HTTP layer: routes, body limits, rate limits, bearer tokens. All rules are in
//! [`crate::store`].

use std::net::{IpAddr, SocketAddr};

use axum::{
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, Query, Request, State as Shared},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use easyprax_proto::{
    api::{paths, ErrorBody, ErrorCode, HealthResponse, PullQuery, SCHEMA_BEFORE_HEADER, SCHEMA_HEADER},
    blob::MAX_BLOB_STORED_BYTES,
    BlobId, PracticeId,
};
use serde::de::DeserializeOwned;

use crate::{
    error::ApiError,
    rate::Key,
    store::{Auth, Store},
    State,
};

/// The API as a router: every endpoint of `easyprax_proto::api` under `/v1`.
///
/// Serve it with `into_make_service_with_connect_info::<SocketAddr>()` (as [`crate::serve`]
/// does) so that unauthenticated requests are rate-limited per client address; without it they
/// all share one bucket.
pub fn app(state: State) -> Router {
    Router::new()
        .route(paths::HEALTH, get(health))
        .route(paths::PRACTICES, post(create_practice))
        .route(paths::AUTH_CHALLENGE, post(challenge))
        .route(paths::AUTH_LOGIN, post(login))
        .route(paths::AUTH_RECOVERY, post(recovery_login))
        .route(paths::REGISTRY, get(registry_get).post(registry_append))
        .route(paths::KEYS, get(keys))
        .route(paths::PAIRING, post(pairing_create))
        .route(paths::PAIRING_TICKET_ROUTE, get(pairing_status))
        .route(paths::PAIRING_JOIN_ROUTE, post(pairing_join))
        .route(paths::CHANGES, get(pull).post(push))
        .route(paths::COMPACT, post(compact))
        .route(paths::BLOB_ROUTE, get(blob_get).put(blob_put))
        .route(paths::MEET_KEY, put(meet_key_put))
        .route(paths::MEET_KEY_GET_ROUTE, get(meet_key_get))
        .route(paths::BACKUPS, get(backup_list))
        .route(paths::BACKUP_ROUTE, get(backup_get).put(backup_put).delete(backup_delete))
        .fallback(|| async { ApiError::new(ErrorCode::NotFound, "no such endpoint") })
        .method_not_allowed_fallback(|| async {
            (StatusCode::METHOD_NOT_ALLOWED, Json(ErrorBody::new(ErrorCode::BadRequest, "method not allowed")))
        })
        // Bodies are read by `read_body` with a limit per route.
        .layer(DefaultBodyLimit::disable())
        .with_state(state)
}

type Answer<T> = Result<Json<T>, ApiError>;

/// What a handler needs from the request head. The address is used for rate limiting only.
struct Meta {
    ip: Key,
    bearer: Option<String>,
    /// The record schema the calling app understands ([`SCHEMA_HEADER`]).
    schema: u32,
}

fn rate_limited() -> ApiError {
    ApiError::new(ErrorCode::RateLimited, "too many requests")
}

impl State {
    fn meta(&self, req: &Request) -> Meta {
        let addr: Option<IpAddr> = if self.0.config.trust_proxy {
            req.headers().get("x-real-ip").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok())
        } else {
            req.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip())
        };
        let bearer = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(|token| token.trim().to_owned());
        let schema = req.headers().get(SCHEMA_HEADER).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
        Meta { ip: Key::ip(addr), bearer, schema: schema.unwrap_or(SCHEMA_BEFORE_HEADER) }
    }

    /// Rate limit of endpoints without a token.
    fn limit_ip(&self, meta: &Meta) -> Result<(), ApiError> {
        if self.0.limiter.allow(meta.ip, self.0.config.limits.ip_rate) {
            Ok(())
        } else {
            Err(rate_limited())
        }
    }

    /// Checks the token, then runs `f`. A request with a valid token counts against its
    /// practice (if `charge`), one without against the client address.
    async fn authed<T: Send + 'static>(
        &self,
        meta: Meta,
        charge: bool,
        f: impl FnOnce(&mut Store, &Auth, u64) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let state = self.clone();
        self.db(move |store, now| {
            let limits = &state.0.config.limits;
            let auth = match store.authenticate(meta.bearer.as_deref(), now) {
                Ok(auth) => auth,
                Err(e) if state.0.limiter.allow(meta.ip, limits.ip_rate) => return Err(e),
                Err(_) => return Err(rate_limited()),
            };
            if charge && !state.0.limiter.allow(Key::Practice(auth.practice_id), limits.practice_rate) {
                return Err(rate_limited());
            }
            store.check_schema(&auth, meta.schema)?;
            f(store, &auth, now)
        })
        .await
    }
}

/// Reads the body, at most `limit` bytes.
async fn read_body(req: Request, limit: usize) -> Result<Bytes, ApiError> {
    let too_large = || ApiError::new(ErrorCode::TooLarge, "the request body is too large");
    let declared = req.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|len| len > limit as u64) {
        return Err(too_large());
    }
    // The only way this fails for a client that is still there is the limit.
    axum::body::to_bytes(req.into_body(), limit).await.map_err(|_| too_large())
}

async fn read_json<T: DeserializeOwned>(req: Request, limit: usize) -> Result<T, ApiError> {
    let body = read_body(req, limit).await?;
    serde_json::from_slice(&body).map_err(|_| ApiError::bad("malformed JSON body"))
}

impl State {
    /// For authenticated requests with a JSON body: checks the token and the practice's rate
    /// limit first, and only then reads and parses the body. Returns the request head for the
    /// second token check that goes with the operation itself (`authed(meta, false, …)`).
    async fn authed_json<T: DeserializeOwned>(&self, req: Request, limit: usize) -> Result<(Meta, T), ApiError> {
        let meta = self.meta(&req);
        let again = Meta { ip: meta.ip, bearer: meta.bearer.clone(), schema: meta.schema };
        self.authed(meta, true, |_, _, _| Ok(())).await?;
        Ok((again, read_json(req, limit).await?))
    }
}

/// The ticket in `/v1/pairing/{ticket}` or `/v1/pairing/{ticket}/join`.
fn ticket_of(req: &Request) -> Result<String, ApiError> {
    let path = req.uri().path();
    let rest = path.strip_prefix(paths::PAIRING).and_then(|p| p.strip_prefix('/')).unwrap_or_default();
    let ticket = rest.strip_suffix("/join").unwrap_or(rest);
    if easyprax_proto::pairing::is_valid_ticket(ticket) {
        Ok(ticket.to_owned())
    } else {
        Err(ApiError::new(ErrorCode::NotFound, "no such pairing ticket"))
    }
}

/// The id in `/v1/blobs/{id}`.
fn blob_id_of(req: &Request) -> Result<BlobId, ApiError> {
    let id = req.uri().path().rsplit('/').next().unwrap_or_default();
    id.parse().map_err(|_| ApiError::bad("malformed blob id"))
}

/// The date in `/v1/backups/{date}`.
fn backup_date_of(req: &Request) -> Result<String, ApiError> {
    let date = req.uri().path().rsplit('/').next().unwrap_or_default();
    if easyprax_proto::backup::is_valid_backup_date(date) {
        Ok(date.to_owned())
    } else {
        Err(ApiError::bad("malformed backup date"))
    }
}

/// The practice id in `/v1/meet-key/{practice_id}`.
fn practice_id_of(req: &Request) -> Result<PracticeId, ApiError> {
    let id = req.uri().path().rsplit('/').next().unwrap_or_default();
    id.parse().map_err(|_| ApiError::bad("malformed practice id"))
}

// ---- handlers --------------------------------------------------------------------------------

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse::ok())
}

async fn create_practice(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::CreatePracticeResponse> {
    let meta = state.meta(&req);
    state.limit_ip(&meta)?;
    let require_code = state.0.config.access_codes;
    let fail_limit = state.0.config.limits.access_code_fail_rate;
    let failures = meta.ip.access_code_failures();
    // Atomically check and charge the failure bucket before reading the body or checking the DB,
    // so concurrent wrong guesses cannot bypass the limit; refund when the code was not refused.
    if require_code && !state.0.limiter.allow(failures, fail_limit) {
        return Err(rate_limited());
    }
    let body = match read_json(req, state.0.config.limits.max_unauth_json_body_bytes).await {
        Ok(body) => body,
        Err(e) => {
            if require_code {
                state.0.limiter.refund(failures, fail_limit);
            }
            return Err(e);
        }
    };
    let result = state.db(move |store, now| store.create_practice(body, now, require_code)).await;
    if require_code && !matches!(&result, Err(e) if e.code() == ErrorCode::Forbidden) {
        state.0.limiter.refund(failures, fail_limit);
    }
    result.map(Json)
}

async fn challenge(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::ChallengeResponse> {
    state.limit_ip(&state.meta(&req))?;
    let body = read_json(req, state.0.config.limits.max_unauth_json_body_bytes).await?;
    state.db(move |store, now| store.challenge(body, now)).await.map(Json)
}

async fn login(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::LoginResponse> {
    state.limit_ip(&state.meta(&req))?;
    let body = read_json(req, state.0.config.limits.max_unauth_json_body_bytes).await?;
    state.db(move |store, now| store.login(body, now)).await.map(Json)
}

async fn recovery_login(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::RecoveryLoginResponse> {
    state.limit_ip(&state.meta(&req))?;
    let body = read_json(req, state.0.config.limits.max_unauth_json_body_bytes).await?;
    state.db(move |store, now| store.recovery_login(body, now)).await.map(Json)
}

async fn registry_get(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::RegistryResponse> {
    state.authed(state.meta(&req), true, |store, auth, _| store.registry_get(auth)).await.map(Json)
}

async fn registry_append(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::RegistryAppendResponse> {
    let body = state.authed_json(req, state.0.config.limits.max_json_body_bytes).await?;
    state.authed(body.0, false, move |store, auth, now| store.registry_append(auth, body.1, now)).await.map(Json)
}

async fn keys(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::KeysResponse> {
    state.authed(state.meta(&req), true, |store, auth, _| store.keys(auth)).await.map(Json)
}

async fn pairing_create(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::PairingCreateResponse> {
    let body = state.authed_json(req, state.0.config.limits.max_json_body_bytes).await?;
    state.authed(body.0, false, move |store, auth, now| store.pairing_create(auth, body.1, now)).await.map(Json)
}

async fn pairing_status(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::PairingStatusResponse> {
    state.limit_ip(&state.meta(&req))?;
    let ticket = ticket_of(&req)?;
    state.db(move |store, now| store.pairing_status(&ticket, now)).await.map(Json)
}

async fn pairing_join(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::Empty> {
    state.limit_ip(&state.meta(&req))?;
    let ticket = ticket_of(&req)?;
    let body = read_json(req, state.0.config.limits.max_unauth_json_body_bytes.min(16 * 1024)).await?;
    state.db(move |store, now| store.pairing_join(&ticket, body, now)).await.map(Json)
}

async fn push(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::PushResponse> {
    let body = state.authed_json(req, state.0.config.limits.max_push_body_bytes).await?;
    state.authed(body.0, false, move |store, auth, _| store.push(auth, body.1)).await.map(Json)
}

async fn pull(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::PullResponse> {
    let Query(query) = Query::<PullQuery>::try_from_uri(req.uri()).map_err(|_| ApiError::bad("malformed query"))?;
    state.authed(state.meta(&req), true, move |store, auth, _| store.pull(auth, query)).await.map(Json)
}

async fn compact(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::CompactResponse> {
    let body = state.authed_json(req, state.0.config.limits.max_push_body_bytes).await?;
    state.authed(body.0, false, move |store, auth, _| store.compact(auth, body.1)).await.map(Json)
}

async fn blob_put(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::BlobPutResponse> {
    let meta = state.meta(&req);
    let again = Meta { ip: meta.ip, bearer: meta.bearer.clone(), schema: meta.schema };
    let id = blob_id_of(&req)?;
    state.authed(meta, true, |_, _, _| Ok(())).await?;
    let body = read_body(req, MAX_BLOB_STORED_BYTES).await?;
    state.authed(again, false, move |store, auth, _| store.blob_put(auth, id, body.into())).await.map(Json)
}

async fn blob_get(Shared(state): Shared<State>, req: Request) -> Result<Response, ApiError> {
    let id = blob_id_of(&req)?;
    let bytes = state.authed(state.meta(&req), true, move |store, auth, _| store.blob_get(auth, id)).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

async fn meet_key_put(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::Empty> {
    let body = state.authed_json(req, 4096).await?;
    state.authed(body.0, false, move |store, auth, now| store.meet_key_put(auth, body.1, now)).await.map(Json)
}

async fn meet_key_get(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::MeetKey> {
    // Local signaling.py queries loopback directly without X-Real-IP: exempt so random token floods
    // cannot lock it out.
    let is_local = req.headers().get("x-real-ip").is_none()
        && req.extensions().get::<ConnectInfo<SocketAddr>>().is_some_and(|info| info.0.ip().is_loopback());
    if !is_local {
        state.limit_ip(&state.meta(&req))?;
    }
    let id = practice_id_of(&req)?;
    state.db(move |store, _| store.meet_key_get(id)).await.map(Json)
}

async fn backup_list(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::BackupListResponse> {
    state.authed(state.meta(&req), true, |store, auth, _| store.backup_list(auth)).await.map(Json)
}

async fn backup_put(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::BackupPutResponse> {
    let meta = state.meta(&req);
    let again = Meta { ip: meta.ip, bearer: meta.bearer.clone(), schema: meta.schema };
    let date = backup_date_of(&req)?;
    state.authed(meta, true, |_, _, _| Ok(())).await?;
    let body = read_body(req, easyprax_proto::backup::MAX_AUTO_BACKUP_BYTES).await?;
    state.authed(again, false, move |store, auth, now| store.backup_put(auth, date, body.into(), now)).await.map(Json)
}

async fn backup_get(Shared(state): Shared<State>, req: Request) -> Result<Response, ApiError> {
    let date = backup_date_of(&req)?;
    let bytes = state.authed(state.meta(&req), true, move |store, auth, _| store.backup_get(auth, &date)).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

async fn backup_delete(Shared(state): Shared<State>, req: Request) -> Answer<easyprax_proto::api::Empty> {
    let date = backup_date_of(&req)?;
    state.authed(state.meta(&req), true, move |store, auth, _| store.backup_delete(auth, &date)).await.map(Json)
}
