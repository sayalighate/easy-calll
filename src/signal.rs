//! WebRTC signaling: an in-memory hub of connected peers per room and the
//! WebSocket endpoint `GET /ws/{id}`.
//!
//! Media never passes through the server. Peers exchange SDP offers/answers
//! and ICE candidates through `signal` messages, then connect directly.

use crate::api::PublicRoom;
use crate::room::{normalize_id, secrets_match};
use crate::state::SharedState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc;

/// Mesh calls get heavy on phones beyond this many people.
pub const MAX_PEERS: usize = 6;
pub const MAX_NAME_CHARS: usize = 32;
/// Longest chat message, in characters.
pub const MAX_CHAT_CHARS: usize = 1000;
/// Chat messages one peer may send per window.
pub const CHAT_BURST: u32 = 5;
pub const CHAT_WINDOW_SECS: u64 = 5;
/// Largest WebSocket message accepted (SDP offers are a few KB).
pub const MAX_WS_MESSAGE: usize = 64 * 1024;
/// Messages queued per peer before new ones are dropped.
pub const PEER_QUEUE: usize = 256;
const JOIN_TIMEOUT: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(25);

pub type PeerId = u32;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    Join {
        name: Option<String>,
        host_key: Option<String>,
    },
    Signal {
        to: PeerId,
        data: Value,
    },
    Media {
        audio: bool,
        video: bool,
    },
    Chat {
        text: String,
    },
    Leave,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct PeerInfo {
    pub id: PeerId,
    pub name: String,
    pub audio: bool,
    pub video: bool,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Welcome {
        you: PeerId,
        peers: Vec<PeerInfo>,
        room: PublicRoom,
    },
    PeerJoined {
        peer: PeerInfo,
    },
    PeerLeft {
        id: PeerId,
    },
    Signal {
        from: PeerId,
        data: Value,
    },
    Media {
        id: PeerId,
        audio: bool,
        video: bool,
    },
    Chat {
        from: PeerId,
        name: String,
        text: String,
        ts: u64,
    },
    Error {
        code: &'static str,
        message: &'static str,
    },
    Closed {
        reason: &'static str,
    },
}

impl ServerMsg {
    pub fn error(code: &'static str, message: &'static str) -> Self {
        ServerMsg::Error { code, message }
    }
}

/// Display name: control characters removed, trimmed, capped; "Guest" if empty.
pub fn clean_name(input: Option<&str>) -> String {
    let cleaned: String = input
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let trimmed: String = cleaned.trim().chars().take(MAX_NAME_CHARS).collect();
    let trimmed = trimmed.trim_end();
    if trimmed.is_empty() {
        "Guest".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Chat text: trimmed, control characters removed except newlines and tabs.
/// Returns None if empty or too long.
pub fn clean_chat(input: &str) -> Option<String> {
    let cleaned: String = input
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    let trimmed = cleaned.trim();
    let len = trimmed.chars().count();
    (1..=MAX_CHAT_CHARS)
        .contains(&len)
        .then(|| trimmed.to_string())
}

pub type PeerTx = mpsc::Sender<ServerMsg>;

struct Member {
    info: PeerInfo,
    tx: PeerTx,
    /// (window start, messages in window) for chat rate limiting.
    chat_window: (u64, u32),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChatError {
    Invalid,
    RateLimited,
    NotInRoom,
}

#[derive(Debug, PartialEq, Eq)]
pub enum JoinError {
    Full,
}

/// Connected peers, grouped by room id.
#[derive(Default)]
pub struct Hub {
    rooms: HashMap<String, HashMap<PeerId, Member>>,
    next_id: PeerId,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a peer. Others in the room get `peer_joined`; the caller gets the
    /// list of peers already present.
    pub fn join(
        &mut self,
        room_id: &str,
        name: String,
        tx: PeerTx,
    ) -> Result<(PeerId, Vec<PeerInfo>), JoinError> {
        let members = self.rooms.entry(room_id.to_string()).or_default();
        if members.len() >= MAX_PEERS {
            return Err(JoinError::Full);
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = self.next_id;
        let info = PeerInfo {
            id,
            name,
            audio: true,
            video: false,
        };
        let mut existing: Vec<PeerInfo> = members.values().map(|m| m.info.clone()).collect();
        existing.sort_by_key(|p| p.id);
        for m in members.values() {
            let _ = m.tx.try_send(ServerMsg::PeerJoined { peer: info.clone() });
        }
        members.insert(
            id,
            Member {
                info,
                tx,
                chat_window: (0, 0),
            },
        );
        Ok((id, existing))
    }

    /// Remove a peer and tell the others. Empty rooms are dropped.
    pub fn leave(&mut self, room_id: &str, peer: PeerId) {
        let Some(members) = self.rooms.get_mut(room_id) else {
            return;
        };
        if members.remove(&peer).is_none() {
            return;
        }
        for m in members.values() {
            let _ = m.tx.try_send(ServerMsg::PeerLeft { id: peer });
        }
        if members.is_empty() {
            self.rooms.remove(room_id);
        }
    }

    /// Forward signaling data to one peer in the same room.
    /// Returns `false` if the target is not in the room.
    pub fn relay(&self, room_id: &str, from: PeerId, to: PeerId, data: Value) -> bool {
        let Some(members) = self.rooms.get(room_id) else {
            return false;
        };
        if from == to || !members.contains_key(&from) {
            return false;
        }
        match members.get(&to) {
            Some(m) => {
                let _ = m.tx.try_send(ServerMsg::Signal { from, data });
                true
            }
            None => false,
        }
    }

    /// Update a peer's mic/camera state and tell the others.
    pub fn set_media(&mut self, room_id: &str, peer: PeerId, audio: bool, video: bool) {
        let Some(members) = self.rooms.get_mut(room_id) else {
            return;
        };
        let Some(me) = members.get_mut(&peer) else {
            return;
        };
        me.info.audio = audio;
        me.info.video = video;
        let msg = ServerMsg::Media {
            id: peer,
            audio,
            video,
        };
        for (id, m) in members.iter() {
            if *id != peer {
                let _ = m.tx.try_send(msg.clone());
            }
        }
    }

    /// Send a chat message to everyone in the room, sender included, so all
    /// peers see the same order and server timestamp. Nothing is stored.
    pub fn chat(
        &mut self,
        room_id: &str,
        from: PeerId,
        text: &str,
        now: u64,
    ) -> Result<(), ChatError> {
        let members = self.rooms.get_mut(room_id).ok_or(ChatError::NotInRoom)?;
        let me = members.get_mut(&from).ok_or(ChatError::NotInRoom)?;
        let text = clean_chat(text).ok_or(ChatError::Invalid)?;
        let (start, count) = &mut me.chat_window;
        if now >= *start + CHAT_WINDOW_SECS {
            *start = now;
            *count = 0;
        }
        if *count >= CHAT_BURST {
            return Err(ChatError::RateLimited);
        }
        *count += 1;
        let msg = ServerMsg::Chat {
            from,
            name: me.info.name.clone(),
            text,
            ts: now,
        };
        for m in members.values() {
            let _ = m.tx.try_send(msg.clone());
        }
        Ok(())
    }

    /// Send a message to every peer in the room, optionally skipping one.
    pub fn broadcast(&self, room_id: &str, msg: &ServerMsg, except: Option<PeerId>) {
        if let Some(members) = self.rooms.get(room_id) {
            for (id, m) in members {
                if Some(*id) != except {
                    let _ = m.tx.try_send(msg.clone());
                }
            }
        }
    }

    /// Send a message to one peer.
    pub fn send_to(&self, room_id: &str, peer: PeerId, msg: ServerMsg) {
        if let Some(m) = self.rooms.get(room_id).and_then(|r| r.get(&peer)) {
            let _ = m.tx.try_send(msg);
        }
    }

    /// Disconnect everyone in a room (for example when the host deletes it).
    pub fn close_room(&mut self, room_id: &str, reason: &'static str) {
        if let Some(members) = self.rooms.remove(room_id) {
            for m in members.values() {
                let _ = m.tx.try_send(ServerMsg::Closed { reason });
            }
        }
    }

    pub fn peer_count(&self, room_id: &str) -> usize {
        self.rooms.get(room_id).map_or(0, HashMap::len)
    }

    pub fn peer_name(&self, room_id: &str, peer: PeerId) -> Option<String> {
        self.rooms
            .get(room_id)
            .and_then(|r| r.get(&peer))
            .map(|m| m.info.name.clone())
    }
}

/// Decide whether a connection may enter the room. The host may enter a
/// scheduled room early; guests wait until it opens.
pub fn admit(
    state: &SharedState,
    room_id: &str,
    host_key: Option<&str>,
) -> Result<PublicRoom, ServerMsg> {
    let now = state.now();
    let rooms = state.rooms.lock().unwrap();
    let room = rooms
        .get(room_id, now)
        .ok_or_else(|| ServerMsg::error("not_found", "room not found"))?;
    let is_host = host_key.is_some_and(|k| secrets_match(&room.host_key, k));
    if !is_host && !room.is_open(now) {
        return Err(ServerMsg::error("not_open", "room has not started yet"));
    }
    Ok(PublicRoom::from_room(room, now))
}

/// Handle one text message from a joined peer. Returns `false` to disconnect.
pub fn handle_text(state: &SharedState, room_id: &str, me: PeerId, text: &str) -> bool {
    let msg = match serde_json::from_str::<ClientMsg>(text) {
        Ok(m) => m,
        Err(_) => {
            let hub = state.hub.lock().unwrap();
            hub.send_to(
                room_id,
                me,
                ServerMsg::error("bad_request", "invalid message"),
            );
            return true;
        }
    };
    let now = state.now();
    let mut hub = state.hub.lock().unwrap();
    match msg {
        ClientMsg::Chat { text } => match hub.chat(room_id, me, &text, now) {
            Ok(()) | Err(ChatError::NotInRoom) => {}
            Err(ChatError::Invalid) => hub.send_to(
                room_id,
                me,
                ServerMsg::error("bad_chat", "message is empty or too long"),
            ),
            Err(ChatError::RateLimited) => hub.send_to(
                room_id,
                me,
                ServerMsg::error("rate_limited", "sending messages too fast"),
            ),
        },
        ClientMsg::Signal { to, data } => {
            hub.relay(room_id, me, to, data);
        }
        ClientMsg::Media { audio, video } => hub.set_media(room_id, me, audio, video),
        ClientMsg::Join { .. } => hub.send_to(
            room_id,
            me,
            ServerMsg::error("bad_request", "already joined"),
        ),
        ClientMsg::Leave => return false,
    }
    true
}

pub fn router() -> Router<SharedState> {
    Router::new().route("/ws/:id", get(upgrade))
}

async fn upgrade(
    ws: WebSocketUpgrade,
    State(state): State<SharedState>,
    Path(raw): Path<String>,
) -> Response {
    let Some(room_id) = normalize_id(&raw) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    ws.max_message_size(MAX_WS_MESSAGE)
        .max_frame_size(MAX_WS_MESSAGE)
        .on_upgrade(move |socket| run(socket, state, room_id))
}

fn encode(msg: &ServerMsg) -> Message {
    Message::Text(serde_json::to_string(msg).unwrap_or_default())
}

async fn run(socket: WebSocket, state: SharedState, room_id: String) {
    let (mut sink, mut stream) = socket.split();

    // The first message must be `join`.
    let first = tokio::time::timeout(JOIN_TIMEOUT, stream.next()).await;
    let Ok(Some(Ok(Message::Text(text)))) = first else {
        return;
    };
    let (name, host_key) = match serde_json::from_str::<ClientMsg>(&text) {
        Ok(ClientMsg::Join { name, host_key }) => (name, host_key),
        _ => {
            let err = ServerMsg::error("bad_request", "first message must be join");
            let _ = sink.send(encode(&err)).await;
            return;
        }
    };
    let room = match admit(&state, &room_id, host_key.as_deref()) {
        Ok(r) => r,
        Err(err) => {
            let _ = sink.send(encode(&err)).await;
            return;
        }
    };

    let (tx, mut rx) = mpsc::channel::<ServerMsg>(PEER_QUEUE);
    let joined = state
        .hub
        .lock()
        .unwrap()
        .join(&room_id, clean_name(name.as_deref()), tx.clone());
    let me = match joined {
        Ok((me, peers)) => {
            let _ = tx.try_send(ServerMsg::Welcome {
                you: me,
                peers,
                room,
            });
            me
        }
        Err(JoinError::Full) => {
            let err = ServerMsg::error("full", "room is full");
            let _ = sink.send(encode(&err)).await;
            return;
        }
    };
    drop(tx);

    // Writer: queued messages plus keep-alive pings for mobile networks.
    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(PING_EVERY);
        ping.tick().await;
        loop {
            tokio::select! {
                msg = rx.recv() => {
                    let Some(msg) = msg else { break };
                    let closing = matches!(msg, ServerMsg::Closed { .. });
                    if sink.send(encode(&msg)).await.is_err() || closing {
                        break;
                    }
                }
                _ = ping.tick() => {
                    if sink.send(Message::Ping(Vec::new())).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = sink.close().await;
    });

    while let Some(Ok(msg)) = stream.next().await {
        match msg {
            Message::Text(text) => {
                if !handle_text(&state, &room_id, me, &text) {
                    break;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    // Removing the member drops the last sender, which ends the writer.
    state.hub.lock().unwrap().leave(&room_id, me);
    let _ = writer.await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn peer() -> (PeerTx, mpsc::Receiver<ServerMsg>) {
        mpsc::channel(PEER_QUEUE)
    }

    fn drain(rx: &mut mpsc::Receiver<ServerMsg>) -> Vec<ServerMsg> {
        let mut out = Vec::new();
        while let Ok(m) = rx.try_recv() {
            out.push(m);
        }
        out
    }

    #[test]
    fn clean_name_defaults_trims_and_caps() {
        assert_eq!(clean_name(None), "Guest");
        assert_eq!(clean_name(Some("  \n ")), "Guest");
        assert_eq!(clean_name(Some("  Ana\u{7} ")), "Ana");
        let long = "x".repeat(MAX_NAME_CHARS + 10);
        assert_eq!(clean_name(Some(&long)).chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn client_messages_parse() {
        let m: ClientMsg = serde_json::from_str(r#"{"type":"join","name":"A"}"#).unwrap();
        assert_eq!(
            m,
            ClientMsg::Join {
                name: Some("A".into()),
                host_key: None
            }
        );
        let m: ClientMsg =
            serde_json::from_str(r#"{"type":"signal","to":2,"data":{"sdp":"x"}}"#).unwrap();
        assert_eq!(
            m,
            ClientMsg::Signal {
                to: 2,
                data: json!({"sdp":"x"})
            }
        );
        assert!(serde_json::from_str::<ClientMsg>(r#"{"type":"nope"}"#).is_err());
    }

    #[test]
    fn server_messages_serialize_with_type_tag() {
        let s = serde_json::to_value(ServerMsg::PeerLeft { id: 3 }).unwrap();
        assert_eq!(s, json!({"type":"peer_left","id":3}));
    }

    #[test]
    fn first_peer_sees_empty_room() {
        let mut hub = Hub::new();
        let (tx, _rx) = peer();
        let (id, peers) = hub.join("r", "A".into(), tx).unwrap();
        assert!(id > 0);
        assert!(peers.is_empty());
        assert_eq!(hub.peer_count("r"), 1);
    }

    #[test]
    fn second_peer_gets_list_and_first_is_notified() {
        let mut hub = Hub::new();
        let (tx_a, mut rx_a) = peer();
        let (tx_b, _rx_b) = peer();
        let (a, _) = hub.join("r", "A".into(), tx_a).unwrap();
        let (b, peers) = hub.join("r", "B".into(), tx_b).unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].id, a);
        assert_eq!(
            drain(&mut rx_a),
            vec![ServerMsg::PeerJoined {
                peer: PeerInfo {
                    id: b,
                    name: "B".into(),
                    audio: true,
                    video: false
                }
            }]
        );
    }

    #[test]
    fn rooms_are_isolated() {
        let mut hub = Hub::new();
        let (tx_a, mut rx_a) = peer();
        let (tx_b, _rx_b) = peer();
        hub.join("r1", "A".into(), tx_a).unwrap();
        let (_, peers) = hub.join("r2", "B".into(), tx_b).unwrap();
        assert!(peers.is_empty());
        assert!(drain(&mut rx_a).is_empty());
    }

    #[test]
    fn room_is_capped() {
        let mut hub = Hub::new();
        let mut keep = Vec::new();
        for _ in 0..MAX_PEERS {
            let (tx, rx) = peer();
            keep.push(rx);
            hub.join("r", "P".into(), tx).unwrap();
        }
        let (tx, _rx) = peer();
        assert_eq!(hub.join("r", "X".into(), tx), Err(JoinError::Full));
    }

    #[test]
    fn leave_notifies_and_cleans_up() {
        let mut hub = Hub::new();
        let (tx_a, mut rx_a) = peer();
        let (tx_b, _rx_b) = peer();
        let (a, _) = hub.join("r", "A".into(), tx_a).unwrap();
        let (b, _) = hub.join("r", "B".into(), tx_b).unwrap();
        drain(&mut rx_a);
        hub.leave("r", b);
        assert_eq!(drain(&mut rx_a), vec![ServerMsg::PeerLeft { id: b }]);
        hub.leave("r", a);
        assert_eq!(hub.peer_count("r"), 0);
        hub.leave("r", a); // no panic on repeat
    }

    #[test]
    fn relay_reaches_only_target_in_same_room() {
        let mut hub = Hub::new();
        let (tx_a, _rx_a) = peer();
        let (tx_b, mut rx_b) = peer();
        let (tx_c, mut rx_c) = peer();
        let (a, _) = hub.join("r", "A".into(), tx_a).unwrap();
        let (b, _) = hub.join("r", "B".into(), tx_b).unwrap();
        let (c, _) = hub.join("other", "C".into(), tx_c).unwrap();
        drain(&mut rx_b);
        assert!(hub.relay("r", a, b, json!({"sdp":"o"})));
        assert_eq!(
            drain(&mut rx_b),
            vec![ServerMsg::Signal {
                from: a,
                data: json!({"sdp":"o"})
            }]
        );
        assert!(!hub.relay("r", a, c, json!(1)), "cross-room relay");
        assert!(!hub.relay("r", a, a, json!(1)), "self relay");
        assert!(!hub.relay("r", c, b, json!(1)), "sender not in room");
        assert!(drain(&mut rx_c).is_empty());
    }

    #[test]
    fn media_state_is_stored_and_broadcast() {
        let mut hub = Hub::new();
        let (tx_a, mut rx_a) = peer();
        let (tx_b, mut rx_b) = peer();
        let (a, _) = hub.join("r", "A".into(), tx_a).unwrap();
        hub.join("r", "B".into(), tx_b).unwrap();
        drain(&mut rx_a);
        hub.set_media("r", a, false, true);
        assert_eq!(
            drain(&mut rx_b),
            vec![ServerMsg::Media {
                id: a,
                audio: false,
                video: true
            }]
        );
        assert!(drain(&mut rx_a).is_empty(), "sender is not echoed");
        let (tx_c, _rx_c) = peer();
        let (_, peers) = hub.join("r", "C".into(), tx_c).unwrap();
        let pa = peers.iter().find(|p| p.id == a).unwrap();
        assert!(!pa.audio && pa.video);
    }

    #[test]
    fn clean_chat_rules() {
        assert_eq!(clean_chat("  hi  ").as_deref(), Some("hi"));
        assert_eq!(clean_chat("a\nb").as_deref(), Some("a\nb"));
        assert_eq!(clean_chat("a\u{0}b").as_deref(), Some("ab"));
        assert_eq!(clean_chat("   "), None);
        assert!(clean_chat(&"\u{e9}".repeat(MAX_CHAT_CHARS)).is_some());
        assert!(clean_chat(&"a".repeat(MAX_CHAT_CHARS + 1)).is_none());
    }

    #[test]
    fn chat_reaches_everyone_in_room_only() {
        let mut hub = Hub::new();
        let (tx_a, mut rx_a) = peer();
        let (tx_b, mut rx_b) = peer();
        let (tx_c, mut rx_c) = peer();
        let (a, _) = hub.join("r", "Ana".into(), tx_a).unwrap();
        hub.join("r", "B".into(), tx_b).unwrap();
        hub.join("other", "C".into(), tx_c).unwrap();
        drain(&mut rx_a);
        hub.chat("r", a, " hello ", 42).unwrap();
        let expected = ServerMsg::Chat {
            from: a,
            name: "Ana".into(),
            text: "hello".into(),
            ts: 42,
        };
        assert_eq!(drain(&mut rx_a), vec![expected.clone()]);
        assert_eq!(drain(&mut rx_b), vec![expected]);
        assert!(drain(&mut rx_c).is_empty());
    }

    #[test]
    fn chat_rejects_invalid_and_outsiders() {
        let mut hub = Hub::new();
        let (tx_a, _rx_a) = peer();
        let (a, _) = hub.join("r", "A".into(), tx_a).unwrap();
        assert_eq!(hub.chat("r", a, "  ", 0), Err(ChatError::Invalid));
        assert_eq!(hub.chat("r", 999, "x", 0), Err(ChatError::NotInRoom));
        assert_eq!(hub.chat("nope", a, "x", 0), Err(ChatError::NotInRoom));
    }

    #[test]
    fn chat_is_rate_limited_per_peer() {
        let mut hub = Hub::new();
        let (tx_a, _rx_a) = peer();
        let (tx_b, _rx_b) = peer();
        let (a, _) = hub.join("r", "A".into(), tx_a).unwrap();
        let (b, _) = hub.join("r", "B".into(), tx_b).unwrap();
        for _ in 0..CHAT_BURST {
            hub.chat("r", a, "x", 100).unwrap();
        }
        assert_eq!(hub.chat("r", a, "x", 100), Err(ChatError::RateLimited));
        assert!(hub.chat("r", b, "x", 100).is_ok(), "other peer unaffected");
        assert!(hub.chat("r", a, "x", 100 + CHAT_WINDOW_SECS).is_ok());
    }

    #[test]
    fn close_room_notifies_everyone() {
        let mut hub = Hub::new();
        let (tx_a, mut rx_a) = peer();
        hub.join("r", "A".into(), tx_a).unwrap();
        hub.close_room("r", "deleted");
        assert_eq!(
            drain(&mut rx_a),
            vec![ServerMsg::Closed { reason: "deleted" }]
        );
        assert_eq!(hub.peer_count("r"), 0);
    }

    #[test]
    fn full_queue_drops_instead_of_blocking() {
        let mut hub = Hub::new();
        let (tx_a, _rx_a) = mpsc::channel(1);
        let (tx_b, _rx_b) = peer();
        let (a, _) = hub.join("r", "A".into(), tx_a).unwrap();
        let (b, _) = hub.join("r", "B".into(), tx_b).unwrap(); // fills A's queue
        assert!(hub.relay("r", b, a, json!(1))); // dropped, but no block
    }
}
