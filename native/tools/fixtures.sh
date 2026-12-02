#!/usr/bin/env bash
# Regenerate the golden fixtures in native/fixtures from the TypeScript original and an isolated server.
#
#   native/tools/fixtures.sh                 # everything, against a FRESH isolated server on port 2700
#   native/tools/fixtures.sh wire http       # only these stages (still against a fresh server)
#   FIXTURE_PORT=2711 native/tools/fixtures.sh
#
# Stages, in the order they must run on one server (each later stage may read what an earlier one wrote):
#   wire         raw + decoded WebSocket sessions                      -> fixtures/wire
#   wire-codec   offline codec fixtures (needs `wire` first)           -> fixtures/wire-codec
#   sharedlogic  golden tables of every shared pure function           -> fixtures/sharedlogic, fixtures/inputs
#   render       golden tables of the renderer's pure functions (warp curves, helmets, markers)  -> fixtures/render
#   art          served art files, hashes, reference scenes (headless Chromium)  -> fixtures/art
#   http         recorded HTTP routes (mutates server state: accounts, an art save, last)  -> fixtures/http
#
# What it touches: only native/ (fixtures, target/test-data/<port>). server/, shared/, client/, assets/ are READ.
# It never talks to anything but 127.0.0.1:<port>, and refuses to start if the port is already in use (that would
# not be our server). The server it starts is stopped by the PID that owns the port, never by pattern.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
PORT="${FIXTURE_PORT:-2700}"
DATA="$NATIVE/target/test-data/$PORT"
LOG="$NATIVE/target/test-data/$PORT.log"
ADMIN="nativetest12"   # the isolated instance's admin token; it protects nothing real

stages=("$@")
[ ${#stages[@]} -eq 0 ] && stages=(wire wire-codec sharedlogic render art http)

port_pid() { ss -ltnpH "sport = :$PORT" 2>/dev/null | sed -n 's/.*pid=\([0-9]*\).*/\1/p' | head -1; }

if [ -n "$(port_pid)" ]; then
  echo "port $PORT is already in use (pid $(port_pid)); refusing to touch it. Stop it or set FIXTURE_PORT." >&2
  exit 1
fi

SERVER_PID=""
stop_server() {
  local pid; pid="$(port_pid)"
  if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; for _ in $(seq 1 50); do [ -z "$(port_pid)" ] && break; sleep 0.2; done; fi
  if [ -n "$(port_pid)" ]; then kill -9 "$(port_pid)" 2>/dev/null || true; fi
}
trap stop_server EXIT

rm -rf "$DATA"
mkdir -p "$DATA"
(
  cd "$REPO/server"
  PIXEL_STREAM_PORT="$PORT" PIXEL_STREAM_HOST=127.0.0.1 PIXEL_STREAM_DATA_DIR="$DATA" \
  PIXEL_ADMIN_TOKEN="$ADMIN" MOCK=8 \
  nohup node --import tsx src/index.ts > "$LOG" 2>&1 &
)
for _ in $(seq 1 120); do
  curl -fsS "http://127.0.0.1:$PORT/health" >/dev/null 2>&1 && break
  sleep 0.5
done
curl -fsS "http://127.0.0.1:$PORT/health" >/dev/null || { echo "server did not come up; see $LOG" >&2; exit 1; }
echo "[fixtures] isolated server up on $PORT (pid $(port_pid)), data $DATA"

export FIXTURE_PORT="$PORT" PIXEL_ADMIN_TOKEN="$ADMIN"
# playwright-core is pinned by native/tools/browser/package-lock.json and installed (ignore-scripts) under target/tools.
ensure_browser() {
  local dir="$NATIVE/target/tools/playwright"
  if [ ! -f "$dir/node_modules/playwright-core/index.mjs" ]; then
    mkdir -p "$dir"
    cp "$HERE/browser/package.json" "$HERE/browser/package-lock.json" "$dir/"
    (cd "$dir" && npm ci --ignore-scripts --no-audit --no-fund) || echo "[fixtures] could not install playwright-core; scenes will be skipped" >&2
  fi
}
run_ts() { ( cd "$REPO/server" && node --import tsx "$HERE/$1" ); }

for s in "${stages[@]}"; do
  case "$s" in
    wire)        run_ts record-wire.mts ;;
    wire-codec)  run_ts gen-wire-codec.mts ;;
    sharedlogic) run_ts gen-sharedlogic.mts ;;
    render)      run_ts gen-render-pure.mts ;;
    art)         ensure_browser; run_ts record-art.mts ;;
    http)        run_ts record-http.mts ;;
    *) echo "unknown stage: $s" >&2; exit 2 ;;
  esac
done
echo "[fixtures] done: $NATIVE/fixtures"
