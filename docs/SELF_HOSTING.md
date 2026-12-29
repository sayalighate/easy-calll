# Self-hosting easy-call

This guide sets up easy-call on your own Linux server with Docker, behind
HTTPS. It takes about 15 minutes.

## What you need

- A Linux server (x86_64) with a public IP address. 1 CPU and 512 MB RAM are
  enough to *run* easy-call; it uses about 10 MB of memory.
- A domain or subdomain pointing at the server (an `A` record). Free options
  such as DuckDNS work.
- Docker with the Compose plugin (`docker compose version` should work).
- A reverse proxy for HTTPS. This guide uses Caddy, which gets certificates
  automatically. An nginx example is at the end.

HTTPS is required: browsers only allow camera and microphone on secure pages.

## How it fits together

```
phone ──HTTPS/WSS──> Caddy :443 ──> easy-call 127.0.0.1:8080   (pages, API, signaling)
phone <───────────── WebRTC audio/video ─────────────> phone    (direct, peer to peer)
phone ──UDP/TCP 3478──> coturn (optional relay when direct fails)
```

easy-call never handles audio or video. It only introduces the phones to each
other. Rooms and chat live in memory and are gone after a restart.

## 1. Get the code

```sh
git clone https://github.com/sayalighate/easy-calll.git easy-call
cd easy-call
cp .env.example .env
```

## 2. Configure `.env`

The important settings:

| Variable | Default | Meaning |
|---|---|---|
| `EASYCALL_PORT` | `8080` | Local port, bound to `127.0.0.1` only. Pick a free one. |
| `BASE_PATH` | empty | Set to `/call` if the app lives at `https://example.org/call/`. Leave empty for a whole (sub)domain. |
| `TRUST_PROXY` | `true` | Read the client IP from `X-Forwarded-For`. Keep `true` behind a proxy; set `false` if the app is exposed directly. |
| `STUN_URLS` | Google STUN | Comma-separated STUN servers. |
| `TURN_URLS`, `TURN_SECRET`, `TURN_EXTERNAL_IP` | empty | TURN relay, see step 5. |
| `CREATE_LIMIT` | `20` | Rooms one IP may create per 10 minutes. |
| `MAX_ROOMS` | `10000` | Cap on live rooms. |

Check that your port is free:

```sh
ss -tln | grep ':8080 ' || echo free
```

## 3. Start the app

Choose one:

**A. Use the prebuilt binary (recommended for small servers).** CI publishes
a static binary for every commit on `main`. Nothing is compiled on your
server:

```sh
./deploy/deploy.sh
```

The script downloads the binary from the `latest` GitHub release, checks its
SHA-256, builds a tiny image around it and starts the container.

**B. Build from source.** Needs about 2 GB of RAM while compiling:

```sh
docker compose up -d --build
```

Check it:

```sh
curl -s http://127.0.0.1:8080/healthz     # -> ok
docker compose logs easy-call
```

## 4. Put HTTPS in front

### Caddy, whole subdomain

Add to `/etc/caddy/Caddyfile`:

```
call.example.org {
    reverse_proxy 127.0.0.1:8080
}
```

### Caddy, under a path (`/call`)

Set `BASE_PATH=/call` in `.env` and restart (`./deploy/deploy.sh` or
`docker compose up -d`). Then, inside your existing site block:

```
example.org {
    handle /call {
        redir * /call/ permanent
    }
    handle_path /call/* {
        reverse_proxy 127.0.0.1:8080
    }
    # ... your other routes
}
```

`handle_path` strips `/call` before passing the request on; the app adds it
back in the links it generates. Put these blocks *before* any catch-all
`handle { ... }`.

Validate and reload:

```sh
sudo cp /etc/caddy/Caddyfile /etc/caddy/Caddyfile.bak
sudo caddy validate --config /etc/caddy/Caddyfile
sudo systemctl reload caddy
```

Open `https://example.org/call/` (or your subdomain). Create a room, open the
link on a second phone, and talk.

### nginx

```nginx
location /call/ {
    proxy_pass http://127.0.0.1:8080/;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_read_timeout 1h;
}
```

The `Upgrade` headers are required for the WebSocket. With nginx at a whole
domain, use `location /` and `proxy_pass http://127.0.0.1:8080;`.

## 5. TURN relay (recommended)

Without TURN, calls work on most Wi-Fi and home networks. Some mobile
carriers and corporate networks block direct connections; there, a call
connects but nobody hears anything. A TURN server relays the media in that
case.

1. Generate a secret and fill in `.env`:

   ```sh
   openssl rand -hex 32
   ```

   ```
   TURN_SECRET=<the secret>
   TURN_EXTERNAL_IP=<your public IP>
   TURN_URLS=turn:<your public IP>:3478?transport=udp,turn:<your public IP>:3478?transport=tcp
   ```

2. Open these ports in **both** the server firewall and your cloud
   provider's firewall (security list / security group):

   | Port | Protocol |
   |---|---|
   | 3478 | UDP and TCP |
   | 49160–49200 | UDP |

   Example with `ufw`: `sudo ufw allow 3478 && sudo ufw allow 49160:49200/udp`.
   Oracle Cloud images also have `iptables` rules; add matching `ACCEPT`
   rules before the final `REJECT` and save them with `netfilter-persistent save`.

3. Start with the TURN profile:

   ```sh
   ./deploy/deploy.sh --turn       # or: docker compose --profile turn up -d --build
   ```

4. Check that clients get TURN credentials:

   ```sh
   curl -s http://127.0.0.1:8080/api/ice
   ```

   The response should contain a `turn:` entry with a `username` and
   `credential`. Credentials expire after 12 hours (`TURN_TTL_SECS`).

The relay range of 41 ports supports roughly 20 simultaneous relayed calls.
Widen `TURN_MIN_PORT`/`TURN_MAX_PORT` (and the firewall rule) for more.

## Updating

```sh
cd easy-call
git pull
./deploy/deploy.sh          # add --turn if you use it
```

Active calls drop for a few seconds and reconnect automatically. Rooms are
kept in memory, so a restart deletes existing rooms.

## Troubleshooting

| Symptom | Likely cause |
|---|---|
| "Microphone access is needed" | Page not on HTTPS, or permission denied in browser/OS settings. On iOS: Settings → Safari → Microphone. |
| Call shows "Connecting…" forever | Direct connection blocked. Set up TURN (step 5) and open its ports. |
| Page loads but rooms 404 under `/call` | `BASE_PATH` not set, or proxy not stripping the prefix (`handle_path` in Caddy, trailing `/` in nginx `proxy_pass`). |
| "Connection lost. Reconnecting…" loops | Proxy is not forwarding WebSocket upgrades (nginx `Upgrade`/`Connection` headers). |
| "too many rooms created" | Per-IP limit. Raise `CREATE_LIMIT`, or check `TRUST_PROXY` so users are not all seen as the proxy's IP. |

Logs: `docker compose logs -f easy-call`.

## Security notes

- Room IDs are 10 random characters from a 31-letter alphabet (about 8×10¹⁴
  combinations). Anyone with the ID or link can join, so share it only with
  people you invite.
- The host key (returned when a room is created) is stored only in the
  creator's browser. It allows editing and deleting the room.
- Media is encrypted end to end by WebRTC (DTLS-SRTP). With TURN, the relay
  forwards encrypted packets it cannot read.
- The container runs as an unprivileged user with a read-only filesystem, no
  capabilities, and a 128 MB memory limit.
