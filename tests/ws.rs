//! End-to-end tests: real server on a random port, real WebSocket clients.

use easy_call::state::{AppState, Clock, Config, SharedState};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const NOW: u64 = 1_000_000;

struct Server {
    addr: SocketAddr,
    state: SharedState,
    time: Arc<AtomicU64>,
}

async fn start() -> Server {
    let time = Arc::new(AtomicU64::new(NOW));
    let t = time.clone();
    let clock: Clock = Arc::new(move || t.load(Ordering::SeqCst));
    let state = AppState::new(Config::default(), clock);
    let app = easy_call::app(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    Server { addr, state, time }
}

impl Server {
    /// Create a room directly in the store. Returns (id, host_key).
    fn room(&self, starts_at: Option<u64>) -> (String, String) {
        let req = easy_call::room::RoomRequest {
            title: None,
            starts_at,
        };
        let room = self
            .state
            .rooms
            .lock()
            .unwrap()
            .create(&mut rand::thread_rng(), req, NOW)
            .unwrap();
        (room.id, room.host_key)
    }

    async fn connect(&self, id: &str) -> Ws {
        let url = format!("ws://{}/ws/{}", self.addr, id);
        tokio_tungstenite::connect_async(url).await.unwrap().0
    }

    /// Connect and join; returns the socket and the welcome message.
    async fn join(&self, id: &str, name: &str) -> (Ws, Value) {
        let mut ws = self.connect(id).await;
        send(&mut ws, json!({"type":"join","name":name})).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["type"], "welcome", "{welcome}");
        (ws, welcome)
    }
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string())).await.unwrap();
}

/// Next JSON text message, skipping pings.
async fn recv(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timed out waiting for message")
            .expect("socket closed")
            .unwrap();
        if let Message::Text(t) = msg {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

/// True if the server closes the socket (or sends nothing more).
async fn closes(ws: &mut Ws) -> bool {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
            Err(_) => return false,
            Ok(None) | Ok(Some(Err(_))) | Ok(Some(Ok(Message::Close(_)))) => return true,
            Ok(Some(Ok(_))) => continue,
        }
    }
}

#[tokio::test]
async fn join_returns_welcome_with_room_info() {
    let s = start().await;
    let (id, _) = s.room(None);
    let (_ws, welcome) = s.join(&id, "Ana").await;
    assert!(welcome["you"].as_u64().unwrap() > 0);
    assert_eq!(welcome["peers"], json!([]));
    assert_eq!(welcome["room"]["id"], id);
    assert!(welcome["room"].get("host_key").is_none());
}

#[tokio::test]
async fn unknown_room_gets_not_found() {
    let s = start().await;
    let mut ws = s.connect("abcdefghjk").await;
    send(&mut ws, json!({"type":"join"})).await;
    assert_eq!(recv(&mut ws).await["code"], "not_found");
    assert!(closes(&mut ws).await);
}

#[tokio::test]
async fn malformed_id_is_rejected_before_upgrade() {
    let s = start().await;
    let url = format!("ws://{}/ws/bad", s.addr);
    assert!(tokio_tungstenite::connect_async(url).await.is_err());
}

#[tokio::test]
async fn first_message_must_be_join() {
    let s = start().await;
    let (id, _) = s.room(None);
    let mut ws = s.connect(&id).await;
    send(&mut ws, json!({"type":"leave"})).await;
    assert_eq!(recv(&mut ws).await["code"], "bad_request");
}

#[tokio::test]
async fn guests_wait_for_scheduled_room_but_host_can_enter() {
    let s = start().await;
    let (id, key) = s.room(Some(NOW + 3600));

    let mut guest = s.connect(&id).await;
    send(&mut guest, json!({"type":"join","name":"G"})).await;
    assert_eq!(recv(&mut guest).await["code"], "not_open");

    let mut host = s.connect(&id).await;
    send(&mut host, json!({"type":"join","name":"H","host_key":key})).await;
    assert_eq!(recv(&mut host).await["type"], "welcome");

    s.time.store(NOW + 3600, Ordering::SeqCst);
    let (_g, welcome) = s.join(&id, "G").await;
    assert_eq!(welcome["peers"][0]["name"], "H");
}

#[tokio::test]
async fn peers_see_each_other_and_relay_signals() {
    let s = start().await;
    let (id, _) = s.room(None);
    let (mut a, wa) = s.join(&id, "A").await;
    let (mut b, wb) = s.join(&id, "B").await;
    let a_id = wa["you"].clone();
    let b_id = wb["you"].clone();
    assert_eq!(wb["peers"][0]["id"], a_id);

    let joined = recv(&mut a).await;
    assert_eq!(joined["type"], "peer_joined");
    assert_eq!(joined["peer"]["id"], b_id);

    send(
        &mut b,
        json!({"type":"signal","to":a_id,"data":{"sdp":"offer"}}),
    )
    .await;
    let sig = recv(&mut a).await;
    assert_eq!(sig["type"], "signal");
    assert_eq!(sig["from"], b_id);
    assert_eq!(sig["data"]["sdp"], "offer");
}

#[tokio::test]
async fn media_updates_reach_others() {
    let s = start().await;
    let (id, _) = s.room(None);
    let (mut a, _) = s.join(&id, "A").await;
    let (mut b, wb) = s.join(&id, "B").await;
    recv(&mut a).await; // peer_joined
    send(&mut b, json!({"type":"media","audio":false,"video":true})).await;
    let m = recv(&mut a).await;
    assert_eq!(m["type"], "media");
    assert_eq!(m["id"], wb["you"]);
    assert_eq!(m["video"], true);
}

#[tokio::test]
async fn chat_is_delivered_to_room_including_sender() {
    let s = start().await;
    let (id, _) = s.room(None);
    let (other_id, _) = s.room(None);
    let (mut a, _) = s.join(&id, "A").await;
    let (mut b, wb) = s.join(&id, "Bea").await;
    let (mut outsider, _) = s.join(&other_id, "X").await;
    recv(&mut a).await; // peer_joined
    send(&mut b, json!({"type":"chat","text":"hi there"})).await;
    for ws in [&mut a, &mut b] {
        let m = recv(ws).await;
        assert_eq!(m["type"], "chat");
        assert_eq!(m["from"], wb["you"]);
        assert_eq!(m["name"], "Bea");
        assert_eq!(m["text"], "hi there");
        assert_eq!(m["ts"], NOW);
    }
    send(&mut outsider, json!({"type":"chat","text":"ping"})).await;
    assert_eq!(recv(&mut outsider).await["text"], "ping");
}

#[tokio::test]
async fn empty_chat_gets_error() {
    let s = start().await;
    let (id, _) = s.room(None);
    let (mut a, _) = s.join(&id, "A").await;
    send(&mut a, json!({"type":"chat","text":"   "})).await;
    assert_eq!(recv(&mut a).await["code"], "bad_chat");
}

#[tokio::test]
async fn disconnect_notifies_peers() {
    let s = start().await;
    let (id, _) = s.room(None);
    let (mut a, _) = s.join(&id, "A").await;
    let (b, wb) = s.join(&id, "B").await;
    recv(&mut a).await; // peer_joined
    drop(b);
    let left = recv(&mut a).await;
    assert_eq!(left["type"], "peer_left");
    assert_eq!(left["id"], wb["you"]);
}

#[tokio::test]
async fn invalid_message_returns_error_but_keeps_connection() {
    let s = start().await;
    let (id, _) = s.room(None);
    let (mut a, _) = s.join(&id, "A").await;
    a.send(Message::Text("not json".into())).await.unwrap();
    assert_eq!(recv(&mut a).await["code"], "bad_request");
    send(&mut a, json!({"type":"media","audio":true,"video":false})).await;
    let (_b, wb) = s.join(&id, "B").await;
    assert_eq!(wb["peers"][0]["audio"], true);
}

#[tokio::test]
async fn deleting_room_disconnects_everyone() {
    let s = start().await;
    let (id, key) = s.room(None);
    let (mut a, _) = s.join(&id, "A").await;
    let res = reqwest_delete(s.addr, &id, &key).await;
    assert_eq!(res, 204);
    let closed = recv(&mut a).await;
    assert_eq!(closed["type"], "closed");
    assert!(closes(&mut a).await);
}

#[tokio::test]
async fn room_rejects_seventh_peer() {
    let s = start().await;
    let (id, _) = s.room(None);
    let mut keep = Vec::new();
    for i in 0..easy_call::signal::MAX_PEERS {
        keep.push(s.join(&id, &format!("P{i}")).await.0);
    }
    let mut extra = s.connect(&id).await;
    send(&mut extra, json!({"type":"join"})).await;
    assert_eq!(recv(&mut extra).await["code"], "full");
}

/// Minimal HTTP DELETE over a raw TCP socket, to avoid an HTTP client dependency.
async fn reqwest_delete(addr: SocketAddr, id: &str, key: &str) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "DELETE /api/rooms/{id} HTTP/1.1\r\nHost: x\r\nx-host-key: {key}\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf);
    text.split_whitespace().nth(1).unwrap().parse().unwrap()
}
