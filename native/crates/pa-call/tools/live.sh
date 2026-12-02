#!/usr/bin/env bash
# Live acceptance of pa-call (package acceptance 3): two headless participants join a local
# livekit-server through pa-conference, driven by a CallController, and CallWindow shows two tiles
# and a two-row people list.
#
#   native/crates/pa-call/tools/live.sh [extra cargo test args...]
#
# Starts on loopback an isolated MOCK=8 world server (port 2731, data under
# native/target/test-data/2731, LIVEKIT_* pointing at the SFU below) and `livekit-server --dev`
# (27311 signalling, 27312 TCP, 27313 UDP), mints two viewers' tokens through the room protocol
# (pa-conference/tools/mint-token.mts), runs tests/live.rs, and stops both servers by the PID that
# was started here (never by pattern). Needs libwebrtc at native/target/tools/webrtc/current.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/../../.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
CONF="$NATIVE/crates/pa-conference/tools"
WORLD_PORT="${PA_CALL_WORLD_PORT:-2731}"
LK_PORT=27311
ADMIN=nativetest12
DATA="$NATIVE/target/test-data/$WORLD_PORT"
OUT="$NATIVE/target/test-data/pa-call-live"
mkdir -p "$DATA" "$OUT"
LK="$("$CONF/fetch-livekit-server.sh")"

cat > "$OUT/livekit.yaml" <<YAML
port: $LK_PORT
bind_addresses: ["127.0.0.1"]
rtc:
  tcp_port: $((LK_PORT + 1))
  udp_port: $((LK_PORT + 2))
  use_external_ip: false
  node_ip: 127.0.0.1
keys:
  devkey: secret
YAML

WORLD_PID=""; LK_PID=""
cleanup() {
  for p in $LK_PID $WORLD_PID; do
    if [[ -n "$p" ]] && kill -0 "$p" 2>/dev/null; then kill "$p" 2>/dev/null || true; fi
  done
  for p in $LK_PID $WORLD_PID; do
    if [[ -n "$p" ]]; then for _ in $(seq 20); do kill -0 "$p" 2>/dev/null || break; sleep 0.2; done; kill -9 "$p" 2>/dev/null || true; fi
  done
}
trap cleanup EXIT

"$LK" --dev --config "$OUT/livekit.yaml" >"$OUT/livekit.log" 2>&1 &
LK_PID=$!
( cd "$REPO/server" && exec env PIXEL_STREAM_PORT="$WORLD_PORT" PIXEL_STREAM_HOST=127.0.0.1 \
    PIXEL_STREAM_DATA_DIR="$DATA" PIXEL_ADMIN_TOKEN="$ADMIN" MOCK=8 \
    LIVEKIT_URL="ws://127.0.0.1:$LK_PORT" LIVEKIT_API_KEY=devkey LIVEKIT_API_SECRET=secret \
    node --import tsx src/index.ts ) >"$OUT/world.log" 2>&1 &
WORLD_PID=$!

for _ in $(seq 120); do
  curl -fsS "http://127.0.0.1:$WORLD_PORT/health" >/dev/null 2>&1 && curl -fsS "http://127.0.0.1:$LK_PORT" >/dev/null 2>&1 && break
  sleep 0.5
done
curl -fsS "http://127.0.0.1:$WORLD_PORT/health" >/dev/null || { echo "world server did not start; see $OUT/world.log" >&2; exit 1; }

( cd "$REPO/server" && node --import tsx "$CONF/mint-token.mts" --url "http://127.0.0.1:$WORLD_PORT" \
    --token "$ADMIN" --names calla,callb ) >"$OUT/tokens.json"

cd "$NATIVE"
PA_CALL_TOKENS="$OUT/tokens.json" \
  cargo test -p pa-call --features livekit --test live "$@" -- --include-ignored --nocapture
