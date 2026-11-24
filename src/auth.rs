//! Optional access key (`access_key` in hearth.toml). Without one, everything stays open as
//! before. With one, the API, WebSocket and endpoint connections need it; the web client asks
//! once and keeps it in an HttpOnly cookie. Stream URLs (`/stream/...`) stay open because
//! renderers like Sonos can't log in; their ids are random and short-lived.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::api::AppState;

pub const COOKIE: &str = "hearth_key";

/// 128 random bits as hex (std's per-instance random SipHash keys plus a counter and the clock).
pub fn random_token() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        h.write_i64(crate::clock::now_ns());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// Compare without leaking where the first difference is.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

/// The key presented with a request: `Authorization: Bearer`, the cookie, or `?key=`.
pub fn presented(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(v) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(k) = v.strip_prefix("Bearer ") {
            return Some(k.trim().to_string());
        }
    }
    for c in headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()) {
        for part in c.split(';') {
            if let Some(k) = part.trim().strip_prefix(&format!("{COOKIE}=")) {
                return Some(k.to_string());
            }
        }
    }
    query?.split('&').find_map(|p| p.strip_prefix("key=")).map(|k| k.to_string())
}

pub fn authorized(s: &AppState, headers: &HeaderMap, query: Option<&str>) -> bool {
    match &s.access_key {
        None => true,
        Some(key) => presented(headers, query).is_some_and(|k| same(&k, key) || crate::bridge::kiosk_token_valid(&k)),
    }
}

/// Guards `/api/*` (except login and the minimal status) when an access key is configured.
pub async fn guard(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let open = !path.starts_with("/api/") || matches!(path, "/api/login" | "/api/logout" | "/api/status");
    if open || authorized(&s, req.headers(), req.uri().query()) {
        return next.run(req).await;
    }
    (StatusCode::UNAUTHORIZED, Json(json!({ "error": "access key required", "auth": true }))).into_response()
}

#[derive(Deserialize)]
pub struct LoginBody {
    key: String,
}

fn cookie(value: &str, max_age: u64) -> HeaderValue {
    HeaderValue::from_str(&format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}"))
        .unwrap_or_else(|_| HeaderValue::from_static("hearth_key=; Path=/; Max-Age=0"))
}

pub async fn login(State(s): State<AppState>, Json(b): Json<LoginBody>) -> Response {
    let Some(key) = &s.access_key else { return StatusCode::NO_CONTENT.into_response() };
    // A bridge screen logs in with its kiosk token; the cookie then holds that token.
    let given = b.key.trim();
    if crate::bridge::kiosk_token_valid(given) {
        let mut res = StatusCode::NO_CONTENT.into_response();
        res.headers_mut().insert(header::SET_COOKIE, cookie(given, 365 * 24 * 3600));
        return res;
    }
    if !same(given, key) {
        // Slow down guessing.
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "wrong access key" }))).into_response();
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut().insert(header::SET_COOKIE, cookie(key, 365 * 24 * 3600));
    res
}

pub async fn logout() -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut().insert(header::SET_COOKIE, cookie("", 0));
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "abcd") && !same("", "a"));
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("theme=x; hearth_key=s3cret"));
        assert_eq!(presented(&h, None).as_deref(), Some("s3cret"));
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer tok"));
        assert_eq!(presented(&h, Some("key=other")).as_deref(), Some("tok"));
        assert_eq!(presented(&HeaderMap::new(), Some("a=1&key=q")).as_deref(), Some("q"));
        let (a, b) = (random_token(), random_token());
        assert!(a.len() == 32 && a != b);
    }
}
