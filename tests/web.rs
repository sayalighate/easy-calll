//! HTTP tests for the embedded web client, ICE endpoint and headers.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use easy_call::state::{system_clock, AppState, Config};
use http_body_util::BodyExt;
use tower::ServiceExt;

async fn get(config: Config, uri: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    let app = easy_call::app(AppState::new(config, system_clock()));
    let res = app
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

fn with_base(base: &str) -> Config {
    Config {
        base_path: base.into(),
        ..Config::default()
    }
}

#[tokio::test]
async fn index_is_served_with_base_href() {
    let (status, headers, body) = get(with_base("/call"), "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/html"));
    assert!(body.contains(r#"<base href="/call/">"#));
}

#[tokio::test]
async fn room_links_serve_the_app() {
    let (status, _, body) = get(Config::default(), "/r/abcdefghjk").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(r#"<base href="/">"#));
}

#[tokio::test]
async fn assets_have_correct_types() {
    let (s, h, _) = get(Config::default(), "/js/main.js").await;
    assert_eq!(s, StatusCode::OK);
    assert!(h["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/javascript"));
    let (s, h, _) = get(Config::default(), "/app.css").await;
    assert_eq!(s, StatusCode::OK);
    assert!(h["content-type"].to_str().unwrap().starts_with("text/css"));
}

#[tokio::test]
async fn unknown_assets_are_404() {
    assert_eq!(
        get(Config::default(), "/nope.js").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(Config::default(), "/js/nope.js").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn security_headers_on_every_response() {
    for uri in ["/", "/api/ice", "/healthz", "/nope.js"] {
        let (_, h, _) = get(Config::default(), uri).await;
        assert!(h.contains_key("content-security-policy"), "{uri}");
        assert_eq!(h["referrer-policy"], "no-referrer", "{uri}");
        assert_eq!(h["x-content-type-options"], "nosniff", "{uri}");
        assert_eq!(h["x-frame-options"], "DENY", "{uri}");
    }
}

#[tokio::test]
async fn ice_endpoint_returns_stun_by_default() {
    let (s, h, body) = get(Config::default(), "/api/ice").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["cache-control"], "no-store");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        v["ice_servers"][0]["urls"][0],
        "stun:stun.l.google.com:19302"
    );
}

#[tokio::test]
async fn ice_endpoint_includes_turn_when_configured() {
    let mut config = Config::default();
    config.ice.turn_urls = vec!["turn:example.org:3478".into()];
    config.ice.turn_secret = Some("secret".into());
    let (_, _, body) = get(config, "/api/ice").await;
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    let turn = &v["ice_servers"][1];
    assert_eq!(turn["urls"][0], "turn:example.org:3478");
    assert!(turn["username"].as_str().unwrap().ends_with(":easycall"));
    assert!(!turn["credential"].as_str().unwrap().is_empty());
}
