# Development

## Layout

```
src/
  main.rs       binary: env config, server, healthcheck subcommand
  lib.rs        app() router
  room.rs       room ids, host keys, scheduling, in-memory store
  api.rs        REST API (/api/rooms)
  ratelimit.rs  per-IP room creation limit
  signal.rs     WebSocket signaling hub, chat (/ws/{id})
  ice.rs        STUN/TURN config with temporary TURN credentials (/api/ice)
  web.rs        embedded web client, security headers
tests/          end-to-end tests (real server + WebSocket clients)
web/            browser client, plain ES modules, no build step
  js/util.js        pure helpers
  js/api.js         REST client
  js/signaling.js   WebSocket client with reconnect
  js/call.js        WebRTC mesh
  js/chat.js        chat state and safe rendering
  js/main.js        UI controller
  test/             node:test unit tests with browser fakes
deploy/         prebuilt-binary Docker setup and deploy script
```

The web files are compiled into the binary with `include_bytes!`, so the
server is a single file.

## Requirements

- Rust (stable) for the server.
- Node.js 22+ for the client tests.

## Commands

```sh
cargo run                          # http://localhost:8080
cargo test --all-targets           # Rust unit + end-to-end tests
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
npm test                           # web client tests
```

Camera and microphone work on `http://localhost` without HTTPS, so local
testing on a laptop works. To test on a phone, use HTTPS (for example a
tunnel or a staging server).

## Workflow

- One branch per feature: `feature/<name>`.
- Push the branch; CI runs lint, Rust tests and web tests.
- Merge into `main` with `--no-ff` only when CI is green.
- Every green push to `main` publishes a static binary to the `latest`
  release, which `deploy/deploy.sh` uses.

## Protocol

See [API.md](API.md).

## Design choices

- **Mesh WebRTC, max 6 people.** Each phone sends its media to every other
  phone. No media server is needed and audio stays end-to-end encrypted.
  Beyond about 6 people, phone upload bandwidth and CPU become the limit;
  larger rooms would need an SFU.
- **Only the joiner offers.** The peer that joins later creates the offer on
  each connection, including ICE restarts. This prevents offer collisions.
- **Video without renegotiation.** Every connection starts with one audio and
  one video transceiver. Turning the camera on or switching cameras calls
  `replaceTrack()`.
- **In-memory state.** Rooms, peers and chat are not persisted. A restart
  clears them. This keeps the server stateless on disk and private.
