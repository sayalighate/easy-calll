# easy-call

Private voice and video rooms for phones. No sign-up, no app, no global chat.

- Create a room and get a short ID and link. Only people with the ID or link can join.
- Schedule rooms for later. Guests see a countdown; the host can enter early.
- Voice calls, with optional video and front/back camera switching.
- Chat inside the room. Messages are not stored.
- Up to 6 people per room. Audio and video go directly between phones (WebRTC).

The server is a single static Rust binary (about 5 MB, about 10 MB of RAM) that serves the
web client, the REST API and WebSocket signaling. The client is plain HTML, CSS and
JavaScript, built for mobile Safari and Chrome.

## Docs

- [User guide](docs/USER_GUIDE.md): creating, scheduling and joining rooms
- [Self-hosting](docs/SELF_HOSTING.md): run it on your own server with Docker and HTTPS
- [API and protocol](docs/API.md)
- [Development](docs/DEVELOPMENT.md)

## Quick start

```sh
git clone https://github.com/sayalighate/easy-calll.git easy-call
cd easy-call
cp .env.example .env
./deploy/deploy.sh          # prebuilt binary, or: docker compose up -d --build
```

Then put HTTPS in front of `127.0.0.1:8080`. See [Self-hosting](docs/SELF_HOSTING.md).

## Development

```sh
cargo test --all-targets
npm test
```
