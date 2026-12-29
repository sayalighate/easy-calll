//! ICE server configuration for clients: `GET /api/ice`.
//!
//! STUN lets peers discover their public address. TURN relays media when a
//! direct path is impossible (strict NAT, some mobile networks). TURN
//! credentials are short-lived and derived from a shared secret, using the
//! scheme coturn calls `use-auth-secret` (username = "<expiry>:<tag>",
//! password = base64(HMAC-SHA1(secret, username))).

use crate::state::SharedState;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine;
use hmac::{Hmac, Mac};
use serde::Serialize;
use sha1::Sha1;

#[derive(Clone, Debug, Default)]
pub struct IceConfig {
    pub stun_urls: Vec<String>,
    pub turn_urls: Vec<String>,
    pub turn_secret: Option<String>,
    pub turn_ttl_secs: u64,
}

impl IceConfig {
    pub fn default_stun() -> Self {
        Self {
            stun_urls: vec!["stun:stun.l.google.com:19302".into()],
            turn_urls: Vec::new(),
            turn_secret: None,
            turn_ttl_secs: 12 * 60 * 60,
        }
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct IceServer {
    pub urls: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct IceResponse {
    pub ice_servers: Vec<IceServer>,
}

/// Split a comma-separated env value into trimmed, non-empty entries.
pub fn split_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

pub fn hmac_sha1(key: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("hmac accepts any key length");
    mac.update(msg);
    mac.finalize().into_bytes().to_vec()
}

/// Time-limited TURN credentials (coturn `use-auth-secret`).
pub fn turn_credentials(secret: &str, now: u64, ttl: u64) -> (String, String) {
    let username = format!("{}:easycall", now + ttl);
    let password = base64::engine::general_purpose::STANDARD
        .encode(hmac_sha1(secret.as_bytes(), username.as_bytes()));
    (username, password)
}

pub fn ice_servers(cfg: &IceConfig, now: u64) -> Vec<IceServer> {
    let mut out = Vec::new();
    if !cfg.stun_urls.is_empty() {
        out.push(IceServer {
            urls: cfg.stun_urls.clone(),
            username: None,
            credential: None,
        });
    }
    if let (false, Some(secret)) = (cfg.turn_urls.is_empty(), cfg.turn_secret.as_deref()) {
        let (username, credential) = turn_credentials(secret, now, cfg.turn_ttl_secs);
        out.push(IceServer {
            urls: cfg.turn_urls.clone(),
            username: Some(username),
            credential: Some(credential),
        });
    }
    out
}

pub fn router() -> Router<SharedState> {
    Router::new().route("/api/ice", get(handler))
}

async fn handler(State(state): State<SharedState>) -> impl IntoResponse {
    let body = IceResponse {
        ice_servers: ice_servers(&state.config.ice, state.now()),
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn hmac_sha1_matches_known_vector() {
        let mac = hmac_sha1(b"key", b"The quick brown fox jumps over the lazy dog");
        assert_eq!(hex(&mac), "de7c9b85b8b78aa6bc8a7a36f70a90701c9db4d9");
    }

    #[test]
    fn turn_credentials_follow_coturn_scheme() {
        let (user, pass) = turn_credentials("s3cret", 1000, 60);
        assert_eq!(user, "1060:easycall");
        let expected = base64::engine::general_purpose::STANDARD
            .encode(hmac_sha1(b"s3cret", b"1060:easycall"));
        assert_eq!(pass, expected);
    }

    #[test]
    fn split_list_trims_and_skips_empty() {
        assert_eq!(split_list(" a, b ,,c "), vec!["a", "b", "c"]);
        assert!(split_list("").is_empty());
    }

    #[test]
    fn stun_only_config() {
        let servers = ice_servers(&IceConfig::default_stun(), 0);
        assert_eq!(servers.len(), 1);
        assert!(servers[0].username.is_none());
    }

    #[test]
    fn turn_needs_both_urls_and_secret() {
        let mut cfg = IceConfig::default_stun();
        cfg.turn_urls = vec!["turn:t:3478".into()];
        assert_eq!(ice_servers(&cfg, 0).len(), 1, "no secret -> no turn entry");
        cfg.turn_secret = Some("s".into());
        let servers = ice_servers(&cfg, 0);
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[1].urls, vec!["turn:t:3478"]);
        assert!(servers[1].credential.is_some());
    }

    #[test]
    fn serializes_without_empty_credentials() {
        let v = serde_json::to_value(ice_servers(&IceConfig::default_stun(), 0)).unwrap();
        assert_eq!(
            v,
            serde_json::json!([{"urls":["stun:stun.l.google.com:19302"]}])
        );
    }
}
