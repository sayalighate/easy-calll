# API and signaling protocol

All paths are relative to the app base (for example `/call/`). Times are unix
seconds. Errors are JSON: `{"error": "message"}`.

## REST

### `POST api/rooms`

Create a room. Body (optional, max 4 KB):

```json
{ "title": "Weekly sync", "starts_at": 1767000000 }
```

`201 Created`:

```json
{
  "id": "abcdefghjk",
  "title": "Weekly sync",
  "starts_at": 1767000000,
  "expires_at": 1767086400,
  "open": false,
  "server_time": 1766990000,
  "host_key": "<24 chars, keep secret>"
}
```

| Status | When |
|---|---|
| 400 | Invalid JSON, title over 80 characters, start in the past or more than 30 days ahead |
| 413 | Body over 4 KB |
| 429 | Per-IP creation limit reached |
| 503 | Server room cap reached |

### `GET api/rooms/{id}`

Public room info: the same fields without `host_key`. `404` if unknown or
expired. IDs are case-insensitive and may contain dashes.

### `PATCH api/rooms/{id}`

Header `X-Host-Key: <host_key>`. Body like `POST`; both fields are replaced
(send `null` to clear). `403` with a wrong or missing key.

### `DELETE api/rooms/{id}`

Header `X-Host-Key`. `204`. Everyone in the room receives `closed`.

### `GET api/ice`

```json
{ "ice_servers": [
  { "urls": ["stun:stun.l.google.com:19302"] },
  { "urls": ["turn:203.0.113.10:3478?transport=udp"], "username": "1767000000:easycall", "credential": "..." }
] }
```

The TURN entry appears only when `TURN_URLS` and `TURN_SECRET` are set.

### `GET healthz`

`200 ok`.

## WebSocket `ws/{id}`

JSON text messages, each with a `type`. Max 64 KB per message.

### Client → server

| type | fields | notes |
|---|---|---|
| `join` | `name?`, `host_key?` | Must be the first message, within 10 s. Name: max 32 characters, default "Guest". |
| `signal` | `to`, `data` | Forwarded unchanged to peer `to` in the same room. The client sends `{description}` or `{candidate}`. |
| `media` | `audio`, `video` | Mic/camera state for the UI. |
| `chat` | `text` | 1–1000 characters, max 5 per 5 seconds. |
| `leave` | | Close cleanly. |

### Server → client

| type | fields |
|---|---|
| `welcome` | `you`, `peers: [{id, name, audio, video}]`, `room` |
| `peer_joined` | `peer` |
| `peer_left` | `id` |
| `signal` | `from`, `data` |
| `media` | `id`, `audio`, `video` |
| `chat` | `from`, `name`, `text`, `ts` (sent to everyone including the sender) |
| `error` | `code`, `message` |
| `closed` | `reason` (room deleted by host) |

Error codes: `not_found`, `not_open` (scheduled room not open yet, guest),
`full` (6 people), `bad_request`, `bad_chat`, `rate_limited`. After
`not_found`, `not_open` or `full` the server closes the connection.

The server sends a WebSocket ping every 25 seconds to keep mobile
connections alive.
