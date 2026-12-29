//! REST API for rooms.
//!
//! POST   /api/rooms        create a room            -> 201 + host key
//! GET    /api/rooms/{id}   public room info         -> 200
//! PATCH  /api/rooms/{id}   reschedule (X-Host-Key)  -> 200
//! DELETE /api/rooms/{id}   delete (X-Host-Key)      -> 204
//! GET    /healthz          liveness                 -> 200

use crate::room::{normalize_id, Room, RoomError, RoomRequest};
use crate::state::SharedState;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::SocketAddr;

pub const HOST_KEY_HEADER: &str = "x-host-key";
const MAX_BODY_BYTES: usize = 4 * 1024;

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/api/rooms", post(create_room))
        .route(
            "/api/rooms/:id",
            get(get_room).patch(update_room).delete(delete_room),
        )
        .route("/healthz", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
}

#[derive(Debug, Deserialize, Default)]
pub struct RoomBody {
    pub title: Option<String>,
    pub starts_at: Option<u64>,
}

impl RoomBody {
    fn as_request(&self) -> RoomRequest<'_> {
        RoomRequest {
            title: self.title.as_deref(),
            starts_at: self.starts_at,
        }
    }
}

/// Room info anyone holding the id may see. Never includes the host key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PublicRoom {
    pub id: String,
    pub title: Option<String>,
    pub starts_at: Option<u64>,
    pub expires_at: u64,
    pub open: bool,
    pub server_time: u64,
}

impl PublicRoom {
    pub fn from_room(room: &Room, now: u64) -> Self {
        Self {
            id: room.id.clone(),
            title: room.title.clone(),
            starts_at: room.starts_at,
            expires_at: room.expires_at,
            open: room.is_open(now),
            server_time: now,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreatedRoom {
    #[serde(flatten)]
    pub room: PublicRoom,
    pub host_key: String,
}

pub struct ApiError(StatusCode, &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<RoomError> for ApiError {
    fn from(e: RoomError) -> Self {
        match e {
            RoomError::NotFound => ApiError(StatusCode::NOT_FOUND, "room not found"),
            RoomError::Forbidden => ApiError(StatusCode::FORBIDDEN, "invalid host key"),
            RoomError::Full => ApiError(StatusCode::SERVICE_UNAVAILABLE, "server is full"),
            RoomError::Invalid(msg) => ApiError(StatusCode::BAD_REQUEST, msg),
        }
    }
}

impl From<BytesRejection> for ApiError {
    fn from(_: BytesRejection) -> Self {
        ApiError(StatusCode::PAYLOAD_TOO_LARGE, "body too large")
    }
}

/// Parse an optional JSON body. An empty body means "no fields".
fn parse_body(body: Result<Bytes, BytesRejection>) -> ApiResult<RoomBody> {
    let bytes = body?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(RoomBody::default());
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "invalid json body"))
}

type ApiResult<T> = Result<T, ApiError>;

fn parse_id(raw: &str) -> ApiResult<String> {
    normalize_id(raw).ok_or(ApiError(StatusCode::NOT_FOUND, "room not found"))
}

fn host_key(headers: &HeaderMap) -> ApiResult<&str> {
    headers
        .get(HOST_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or(ApiError(StatusCode::FORBIDDEN, "invalid host key"))
}

/// Client address for rate limiting.
pub fn client_key(
    headers: &HeaderMap,
    conn: Option<&ConnectInfo<SocketAddr>>,
    trust_proxy: bool,
) -> String {
    if trust_proxy {
        let forwarded = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|v| !v.is_empty());
        if let Some(ip) = forwarded {
            return ip.to_string();
        }
    }
    conn.map(|c| c.0.ip().to_string())
        .unwrap_or_else(|| "unknown".into())
}

async fn create_room(
    State(state): State<SharedState>,
    conn: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> ApiResult<(StatusCode, Json<CreatedRoom>)> {
    let now = state.now();
    let key = client_key(&headers, conn.as_ref(), state.config.trust_proxy);
    if !state.create_limiter.lock().unwrap().check(&key, now) {
        return Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "too many rooms created",
        ));
    }
    let body = parse_body(body)?;
    let room =
        state
            .rooms
            .lock()
            .unwrap()
            .create(&mut rand::thread_rng(), body.as_request(), now)?;
    let created = CreatedRoom {
        room: PublicRoom::from_room(&room, now),
        host_key: room.host_key,
    };
    Ok((StatusCode::CREATED, Json(created)))
}

async fn get_room(
    State(state): State<SharedState>,
    Path(raw): Path<String>,
) -> ApiResult<Json<PublicRoom>> {
    let id = parse_id(&raw)?;
    let now = state.now();
    let rooms = state.rooms.lock().unwrap();
    let room = rooms.get(&id, now).ok_or(RoomError::NotFound)?;
    Ok(Json(PublicRoom::from_room(room, now)))
}

async fn update_room(
    State(state): State<SharedState>,
    Path(raw): Path<String>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> ApiResult<Json<PublicRoom>> {
    let id = parse_id(&raw)?;
    let key = host_key(&headers)?;
    let body = parse_body(body)?;
    let now = state.now();
    let room = state
        .rooms
        .lock()
        .unwrap()
        .reschedule(&id, key, body.as_request(), now)?;
    Ok(Json(PublicRoom::from_room(&room, now)))
}

async fn delete_room(
    State(state): State<SharedState>,
    Path(raw): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let id = parse_id(&raw)?;
    let key = host_key(&headers)?;
    let now = state.now();
    state.rooms.lock().unwrap().remove(&id, key, now)?;
    state.hub.lock().unwrap().close_room(&id, "deleted");
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{AppState, Clock, Config};
    use axum::body::Body;
    use axum::http::{Method, Request};
    use http_body_util::BodyExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use tower::ServiceExt;

    const NOW: u64 = 1_000_000;

    struct Harness {
        app: Router,
        time: Arc<AtomicU64>,
    }

    fn harness_with(config: Config) -> Harness {
        let time = Arc::new(AtomicU64::new(NOW));
        let t = time.clone();
        let clock: Clock = Arc::new(move || t.load(Ordering::SeqCst));
        let app = router().with_state(AppState::new(config, clock));
        Harness { app, time }
    }

    fn harness() -> Harness {
        harness_with(Config::default())
    }

    impl Harness {
        async fn call(
            &self,
            method: Method,
            uri: &str,
            body: Option<&str>,
            headers: &[(&str, &str)],
        ) -> (StatusCode, serde_json::Value) {
            let mut req = Request::builder().method(method).uri(uri);
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            let req = match body {
                Some(b) => req
                    .header("content-type", "application/json")
                    .body(Body::from(b.to_string())),
                None => req.body(Body::empty()),
            }
            .unwrap();
            let res = self.app.clone().oneshot(req).await.unwrap();
            let status = res.status();
            let bytes = res.into_body().collect().await.unwrap().to_bytes();
            let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
            (status, json)
        }

        async fn create(&self, body: Option<&str>) -> (StatusCode, serde_json::Value) {
            self.call(Method::POST, "/api/rooms", body, &[]).await
        }
    }

    #[tokio::test]
    async fn health_is_ok() {
        let h = harness();
        let req = Request::get("/healthz").body(Body::empty()).unwrap();
        let res = h.app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn create_without_body_returns_id_and_host_key() {
        let h = harness();
        let (status, json) = h.create(None).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(json["id"].as_str().unwrap().len(), crate::room::ID_LEN);
        assert_eq!(
            json["host_key"].as_str().unwrap().len(),
            crate::room::HOST_KEY_LEN
        );
        assert_eq!(json["open"], true);
        assert_eq!(json["server_time"], NOW);
    }

    #[tokio::test]
    async fn create_with_schedule() {
        let h = harness();
        let body = format!(r#"{{"title":"Standup","starts_at":{}}}"#, NOW + 3600);
        let (status, json) = h.create(Some(&body)).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(json["title"], "Standup");
        assert_eq!(json["starts_at"], NOW + 3600);
        assert_eq!(json["open"], false);
    }

    #[tokio::test]
    async fn create_rejects_bad_json() {
        let h = harness();
        let (status, json) = h.create(Some("{nope")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(json["error"], "invalid json body");
    }

    #[tokio::test]
    async fn create_rejects_past_start() {
        let h = harness();
        let (status, json) = h.create(Some(r#"{"starts_at":1}"#)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(json["error"], "start time is in the past");
    }

    #[tokio::test]
    async fn create_rejects_oversized_body() {
        let h = harness();
        let big = format!(r#"{{"title":"{}"}}"#, "a".repeat(MAX_BODY_BYTES));
        let (status, _) = h.create(Some(&big)).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn create_is_rate_limited() {
        let h = harness_with(Config {
            create_limit: 2,
            ..Config::default()
        });
        assert_eq!(h.create(None).await.0, StatusCode::CREATED);
        assert_eq!(h.create(None).await.0, StatusCode::CREATED);
        assert_eq!(h.create(None).await.0, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn create_returns_503_when_full() {
        let h = harness_with(Config {
            max_rooms: 1,
            ..Config::default()
        });
        assert_eq!(h.create(None).await.0, StatusCode::CREATED);
        let (status, json) = h.create(None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(json["error"], "server is full");
    }

    #[tokio::test]
    async fn get_room_hides_host_key() {
        let h = harness();
        let (_, created) = h.create(None).await;
        let id = created["id"].as_str().unwrap();
        let (status, json) = h
            .call(Method::GET, &format!("/api/rooms/{id}"), None, &[])
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["id"], id);
        assert!(json.get("host_key").is_none());
    }

    #[tokio::test]
    async fn get_room_accepts_uppercase_id() {
        let h = harness();
        let (_, created) = h.create(None).await;
        let id = created["id"].as_str().unwrap().to_uppercase();
        let (status, _) = h
            .call(Method::GET, &format!("/api/rooms/{id}"), None, &[])
            .await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn get_unknown_or_malformed_is_404() {
        let h = harness();
        let (s1, _) = h
            .call(Method::GET, "/api/rooms/abcdefghjk", None, &[])
            .await;
        let (s2, _) = h.call(Method::GET, "/api/rooms/x", None, &[]).await;
        assert_eq!(s1, StatusCode::NOT_FOUND);
        assert_eq!(s2, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn get_expired_is_404() {
        let h = harness();
        let (_, created) = h.create(None).await;
        let id = created["id"].as_str().unwrap();
        h.time
            .store(NOW + crate::room::DEFAULT_TTL_SECS, Ordering::SeqCst);
        let (status, _) = h
            .call(Method::GET, &format!("/api/rooms/{id}"), None, &[])
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn scheduled_room_becomes_open() {
        let h = harness();
        let body = format!(r#"{{"starts_at":{}}}"#, NOW + 3600);
        let (_, created) = h.create(Some(&body)).await;
        let uri = format!("/api/rooms/{}", created["id"].as_str().unwrap());
        assert_eq!(h.call(Method::GET, &uri, None, &[]).await.1["open"], false);
        h.time.store(NOW + 3600, Ordering::SeqCst);
        assert_eq!(h.call(Method::GET, &uri, None, &[]).await.1["open"], true);
    }

    #[tokio::test]
    async fn patch_reschedules_with_host_key() {
        let h = harness();
        let (_, created) = h.create(None).await;
        let uri = format!("/api/rooms/{}", created["id"].as_str().unwrap());
        let key = created["host_key"].as_str().unwrap();
        let body = format!(r#"{{"title":"Later","starts_at":{}}}"#, NOW + 600);
        let (status, json) = h
            .call(Method::PATCH, &uri, Some(&body), &[(HOST_KEY_HEADER, key)])
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["title"], "Later");
        assert_eq!(json["starts_at"], NOW + 600);
    }

    #[tokio::test]
    async fn patch_without_or_with_wrong_key_is_403() {
        let h = harness();
        let (_, created) = h.create(None).await;
        let uri = format!("/api/rooms/{}", created["id"].as_str().unwrap());
        let (s1, _) = h.call(Method::PATCH, &uri, Some("{}"), &[]).await;
        let (s2, _) = h
            .call(
                Method::PATCH,
                &uri,
                Some("{}"),
                &[(HOST_KEY_HEADER, "nope")],
            )
            .await;
        assert_eq!(s1, StatusCode::FORBIDDEN);
        assert_eq!(s2, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn delete_with_host_key() {
        let h = harness();
        let (_, created) = h.create(None).await;
        let uri = format!("/api/rooms/{}", created["id"].as_str().unwrap());
        let key = created["host_key"].as_str().unwrap();
        assert_eq!(
            h.call(Method::DELETE, &uri, None, &[]).await.0,
            StatusCode::FORBIDDEN
        );
        let (status, _) = h
            .call(Method::DELETE, &uri, None, &[(HOST_KEY_HEADER, key)])
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(
            h.call(Method::GET, &uri, None, &[]).await.0,
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn client_key_prefers_forwarded_only_when_trusted() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "203.0.113.7, 10.0.0.1".parse().unwrap());
        let conn = ConnectInfo("10.0.0.1:5000".parse::<SocketAddr>().unwrap());
        assert_eq!(client_key(&headers, Some(&conn), true), "203.0.113.7");
        assert_eq!(client_key(&headers, Some(&conn), false), "10.0.0.1");
        assert_eq!(client_key(&HeaderMap::new(), None, false), "unknown");
    }
}
