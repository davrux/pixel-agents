#!/usr/bin/env bash
# Records a 60 s join of `uponu` with the JS SDK (native/oracle/pa-wire/record.mts) against a FRESH
# isolated MOCK=8 server, for pa-wire's `sixty_second_transcript` test:
#   native/oracle/pa-wire/record.sh                 # port 2719
#   RECORD_PORT=27108 RECORD_SECONDS=30 native/oracle/pa-wire/record.sh
# The server is the one this script starts, and it is stopped by the PID that owns the port, never
# by pattern. Nothing but 127.0.0.1:<port> is contacted; data goes to native/target/test-data/<port>.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/../.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
PORT="${RECORD_PORT:-2719}"
DATA="$NATIVE/target/test-data/$PORT"
LOG="$NATIVE/target/test-data/$PORT.log"
port_pid() { ss -ltnpH "sport = :$PORT" 2>/dev/null | sed -n 's/.*pid=\([0-9]*\).*/\1/p' | head -1; }
if [ -n "$(port_pid)" ]; then echo "port $PORT is in use (pid $(port_pid)); refusing to touch it" >&2; exit 1; fi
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
  PIXEL_ADMIN_TOKEN=nativetest12 MOCK=8 \
  nohup node --import tsx src/index.ts > "$LOG" 2>&1 &
)
for _ in $(seq 1 120); do curl -fsS "http://127.0.0.1:$PORT/health" >/dev/null 2>&1 && break; sleep 0.5; done
curl -fsS "http://127.0.0.1:$PORT/health" >/dev/null || { echo "server did not come up; see $LOG" >&2; exit 1; }
echo "[record] isolated server on $PORT (pid $(port_pid))"
cd "$REPO/server"
FIXTURE_PORT="$PORT" node --import tsx "$HERE/record.mts"
