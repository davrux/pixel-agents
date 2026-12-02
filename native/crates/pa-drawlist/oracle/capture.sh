#!/usr/bin/env bash
# Re-records tests/fixtures/geometry (the TypeScript client's quads and screenshots, render.md 8.3) from the
# real client build in headless Chromium, against a FRESH isolated server.
#
#   native/crates/pa-drawlist/oracle/capture.sh                  # every scene
#   native/crates/pa-drawlist/oracle/capture.sh uponu-static     # only these scenes
#   PA_PORT=2741 native/crates/pa-drawlist/oracle/capture.sh
#
# Needs playwright-core and a Chromium headless shell (see native/tools/fixtures.sh, which installs the first under
# native/target/tools/playwright; PA_CHROMIUM names another browser). Writes only below this crate and
# native/target/test-data/<port>; refuses to start if the port is taken (that would not be our server) and stops
# the server it started by the PID that owns the port, never by pattern. Never talks to anything but 127.0.0.1.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/../../.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
PORT="${PA_PORT:-2732}"
DATA="$NATIVE/target/test-data/$PORT"
LOG="$NATIVE/target/test-data/$PORT.log"
ADMIN="nativetest12"   # the isolated instance's admin token; it protects nothing real

port_pid() { ss -ltnpH "sport = :$PORT" 2>/dev/null | sed -n 's/.*pid=\([0-9]*\).*/\1/p' | head -1; }
if [ -n "$(port_pid)" ]; then
  echo "port $PORT is already in use (pid $(port_pid)); refusing to touch it. Set PA_PORT." >&2
  exit 1
fi
stop_server() {
  local pid; pid="$(port_pid)"
  if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; for _ in $(seq 1 50); do [ -z "$(port_pid)" ] && break; sleep 0.2; done; fi
  if [ -n "$(port_pid)" ]; then kill -9 "$(port_pid)" 2>/dev/null || true; fi
}
trap stop_server EXIT

rm -rf "$DATA"; mkdir -p "$DATA"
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
echo "[capture] isolated server up on $PORT (pid $(port_pid)), data $DATA"

PA_PORT="$PORT" PIXEL_ADMIN_TOKEN="$ADMIN" node "$HERE/capture-geometry.mjs" "$@"
