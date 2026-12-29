#!/usr/bin/env sh
# Deploy or update easy-call from the CI-built binary. No compiling on the server.
#
#   ./deploy/deploy.sh            # app only
#   ./deploy/deploy.sh --turn     # app + coturn (needs TURN_* in .env)
set -eu

cd "$(dirname "$0")/.."
REPO="${EASYCALL_REPO:-sayalighate/easy-calll}"
ASSET="easy-call-x86_64-linux-musl"
URL="https://github.com/$REPO/releases/download/latest/$ASSET"

[ -f .env ] || { echo "Missing .env (cp .env.example .env)"; exit 1; }

echo "Downloading $URL"
curl -fsSL -o deploy/easy-call.tmp "$URL"
curl -fsSL -o deploy/easy-call.sha256 "$URL.sha256"
expected="$(cut -d' ' -f1 deploy/easy-call.sha256)"
actual="$(sha256sum deploy/easy-call.tmp | cut -d' ' -f1)"
[ "$expected" = "$actual" ] || { echo "Checksum mismatch"; rm -f deploy/easy-call.tmp; exit 1; }
chmod 755 deploy/easy-call.tmp
mv deploy/easy-call.tmp deploy/easy-call

PROFILE=""
if [ "${1:-}" = "--turn" ]; then
  for var in TURN_SECRET TURN_EXTERNAL_IP TURN_URLS; do
    grep -Eq "^$var=.+" .env || { echo "Set $var in .env to use --turn"; exit 1; }
  done
  PROFILE="--profile turn"
fi

# shellcheck disable=SC2086
docker compose -f docker-compose.yml -f deploy/prebuilt.yml $PROFILE up -d --build --remove-orphans
docker image prune -f >/dev/null 2>&1 || true

port="$(grep -E '^EASYCALL_PORT=' .env | cut -d= -f2)"
port="${port:-8080}"
for i in 1 2 3 4 5 6 7 8 9 10; do
  if curl -fsS "http://127.0.0.1:$port/healthz" >/dev/null 2>&1; then
    echo "easy-call is up on 127.0.0.1:$port"
    exit 0
  fi
  sleep 1
done
echo "easy-call did not become healthy; see: docker compose logs easy-call"
exit 1