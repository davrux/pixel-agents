#!/usr/bin/env bash
# Gate S3 (ARCHITECTURE.md 12): a headless join to a local livekit-server with our transports and
# the pre-fetched libwebrtc, tokens from an isolated world server.
#
#   native/crates/pa-conference/tools/s3.sh [extra cargo test args...]
#
# Starts, on loopback: an isolated world server (port 2725, MOCK=8, data under
# native/target/test-data/2725, LIVEKIT_* pointing at the SFU below) and `livekit-server --dev`
# (ports 27261 signalling, 27262 TCP, 27263 UDP). Mints two viewers' tokens from the world server
# (mint-token.mts), runs tests/s3_join.rs with them, and stops BOTH servers by the PID that was
# started here (never by pattern). Needs: libwebrtc at native/target/tools/webrtc/current
# (native/scripts/fetch-webrtc.sh) and the server fetched by fetch-livekit-server.sh (run here).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/../../.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
WORLD_PORT="${PA_S3_WORLD_PORT:-2725}"
LK_PORT=27261
ADMIN=nativetest12
DATA="$NATIVE/target/test-data/$WORLD_PORT"
OUT="$NATIVE/target/test-data/s3"
mkdir -p "$DATA" "$OUT"
LK="$("$HERE/fetch-livekit-server.sh")"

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

( cd "$REPO/server" && node --import tsx "$HERE/mint-token.mts" --url "http://127.0.0.1:$WORLD_PORT" \
    --token "$ADMIN" --names s3a,s3b ) >"$OUT/tokens.json"

cd "$NATIVE"
PA_S3_TOKENS="$OUT/tokens.json" PA_S3_LIVEKIT="http://127.0.0.1:$LK_PORT" \
  cargo test -p pa-conference --features livekit,bgfilter --test s3_join --test s3_filter --test s3_resilience "$@" -- --include-ignored --nocapture
