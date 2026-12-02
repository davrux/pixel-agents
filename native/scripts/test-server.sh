#!/usr/bin/env bash
# Starts or stops an ISOLATED game server for native tests (ARCHITECTURE.md section 8).
#
#   native/scripts/test-server.sh start <port> [MOCK-agents, default 8]
#   native/scripts/test-server.sh stop  <port>
#   native/scripts/test-server.sh token <port> <login-id>      # prints a bearer for that account
#
# The server runs from the repository's `server/` with its own data directory under
# native/target/test-data/<port> and the admin token `nativetest12`. Its PID is written to
# native/target/test-data/<port>/server.pid and `stop` kills exactly the PID that owns the port:
# never a pattern, because other agents run servers of their own.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
ADMIN_TOKEN="${PIXEL_ADMIN_TOKEN:-nativetest12}"

cmd="${1:?usage: test-server.sh start|stop|token <port> ...}"
port="${2:?a port is required}"
data="$NATIVE/target/test-data/$port"
pidfile="$data/server.pid"

port_owner() {
  # The PID listening on the port, if any. `ss` is Linux's; macOS has `lsof`. It never fails: an
  # empty answer means nobody listens. Under `set -e -o pipefail` a missing `ss` used to end the
  # script inside `owner="$(port_owner)"`, right after the server had come up, with nothing said
  # (that is how `start` failed on the macOS runners).
  if command -v ss >/dev/null 2>&1; then
    ss -ltnpH "sport = :$port" 2>/dev/null | sed -n 's/.*pid=\([0-9]*\).*/\1/p' | head -n1 || true
  else
    lsof -nP -iTCP:"$port" -sTCP:LISTEN -t 2>/dev/null | head -n1 || true
  fi
}

case "$cmd" in
  start)
    mock="${3:-8}"
    if [ -n "$(port_owner)" ]; then echo "port $port is already in use" >&2; exit 1; fi
    rm -rf "$data"; mkdir -p "$data"
    (
      cd "$REPO/server"
      PIXEL_STREAM_PORT="$port" PIXEL_STREAM_HOST=127.0.0.1 PIXEL_STREAM_DATA_DIR="$data" \
      PIXEL_ADMIN_TOKEN="$ADMIN_TOKEN" MOCK="$mock" \
        nohup node --import tsx src/index.ts > "$NATIVE/target/test-data/$port.log" 2>&1 &
      echo $! > "$pidfile"
    )
    for _ in $(seq 1 300); do
      if curl -fsS "http://127.0.0.1:$port/health" >/dev/null 2>&1; then
        owner="$(port_owner)"; [ -n "$owner" ] && echo "$owner" > "$pidfile"
        echo "server up on $port (pid $(cat "$pidfile"))"; exit 0
      fi
      sleep 0.2
    done
    echo "the server did not come up on $port; see $NATIVE/target/test-data/$port.log" >&2
    exit 1
    ;;
  stop)
    [ -f "$pidfile" ] || { echo "no pid file for $port"; exit 0; }
    pid="$(cat "$pidfile")"
    owner="$(port_owner)"
    if [ -n "$owner" ] && [ "$owner" != "$pid" ]; then pid="$owner"; fi
    if kill -0 "$pid" 2>/dev/null; then
      kill "$pid"
      for _ in $(seq 1 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
      if kill -0 "$pid" 2>/dev/null; then kill -9 "$pid" || true; fi
    fi
    rm -f "$pidfile"
    echo "server on $port stopped"
    ;;
  token)
    login="${3:?a login id is required}"
    curl -fsS -X POST "http://127.0.0.1:$port/desktop/token" -H 'content-type: application/json' \
      -d "{\"username\":\"$login\",\"password\":\"nativepass-12345\",\"token\":\"$ADMIN_TOKEN\"}" \
      | sed -n 's/.*"token":"\([^"]*\)".*/\1/p'
    ;;
  *) echo "unknown command $cmd" >&2; exit 2 ;;
esac
