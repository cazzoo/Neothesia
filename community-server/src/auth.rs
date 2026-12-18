//! The `Signed` extractor: signature, clock skew, replay, rate and ban checks.

use crate::AppState;
use crate::error::ApiFail;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, FromRequest, Request};
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use community_proto::api::ApiErrorCode;
use community_proto::auth::verify_request;
use std::net::SocketAddr;

pub const SKEW_SECS: i64 = 300;

pub struct Signed {
    /// Lower-case hex public key.
    pub key: String,
    pub body: Bytes,
    pub content_type: Option<String>,
    /// Salted daily hash of the client address.
    pub ip: String,
}

fn header<'a>(parts: &'a Parts, name: &str) -> Option<&'a str> {
    parts.headers.get(name).and_then(|v| v.to_str().ok())
}

/// Salted daily hash of the caller's address (see `Config::real_ip_header`).
pub fn client_ip_hash(state: &AppState, parts: &Parts) -> String {
    let mut ip = parts
        .extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_string())
        .unwrap_or_else(|| "unknown".into());
    if let Some(name) = &state.config.real_ip_header
        && let Some(v) = header(parts, name)
    {
        // The rightmost entry is the one the trusted proxy appended; earlier ones are client-chosen.
        ip = v.rsplit(',').next().unwrap_or("").trim().to_string();
    }
    state.limiter().ip_hash(&ip, state.now())
}

impl FromRequest<AppState> for Signed {
    type Rejection = ApiFail;

    async fn from_request(req: Request, state: &AppState) -> Result<Signed, ApiFail> {
        let (parts, body) = req.into_parts();
        let bad = || ApiFail::new(ApiErrorCode::BadSignature, "missing or invalid signature");
        let key = header(&parts, "x-key").ok_or_else(bad)?.to_ascii_lowercase();
        let sig = header(&parts, "x-sig").ok_or_else(bad)?.to_ascii_lowercase();
        let time: i64 = header(&parts, "x-time").and_then(|t| t.parse().ok()).ok_or_else(bad)?;

        let now = state.now();
        if (now - time).abs() > SKEW_SECS {
            return Err(ApiFail::new(
                ApiErrorCode::ClockSkew,
                "your clock differs from the server's by more than 5 minutes",
            ));
        }
        let body = axum::body::to_bytes(body, state.config.limits.max_body())
            .await
            .map_err(|_| ApiFail::new(ApiErrorCode::TooLarge, "request body too large"))?;
        verify_request(&key, time, &sig, parts.method.as_str(), parts.uri.path(), &body)
            .map_err(|code| ApiFail::new(code, "signature does not match"))?;

        // Only a valid signature is remembered, so junk cannot fill the cache.
        if !state.replay().check_and_insert(&sig, time, now, SKEW_SECS) {
            return Err(ApiFail::new(ApiErrorCode::Replay, "this request was already sent"));
        }
        if !state.limiter().allow_request(&key, now, state.config.limits.requests_per_key_per_min) {
            return Err(ApiFail::new(ApiErrorCode::RateLimited, "too many requests, slow down"));
        }
        let banned = state.with_db(|c| Ok(crate::db::account_by_key(c, &key)?))?;
        if banned.is_some_and(|a| a.banned) {
            return Err(ApiFail::new(ApiErrorCode::Banned, "this account is banned"));
        }
        let ip = client_ip_hash(state, &parts);
        let content_type =
            parts.headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(str::to_string);
        Ok(Signed { key, body, content_type, ip })
    }
}
