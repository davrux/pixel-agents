#!/usr/bin/env bash
# The headless smoke test of the native client (ARCHITECTURE.md section 9, pa-app acceptance).
#
#   native/scripts/smoke.sh [port]          # default 27130
#
# Starts an ISOLATED server (MOCK=8, native/target/test-data/<port>, stopped by its PID), creates an
# account through /desktop/token, runs `pixel-agents-native --smoke` for 30 seconds against it, writes
# a 1400x813 PNG and fails on any non-zero exit. Then it proves the failure exit: a garbage bearer
# must exit 3 (a refused join), and a scripted room that sends one garbage patch must exit 2.
#
# Environment: BIN=<path to the binary> (default target/release, else target/debug);
#              SMOKE_SECONDS (default 30); KEEP_SERVER=1 leaves the server running.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
port="${1:-27130}"
secs="${SMOKE_SECONDS:-30}"
bin="${BIN:-}"
if [ -z "$bin" ]; then
  for c in "$NATIVE/target/release/pixel-agents-native" "$NATIVE/target/debug/pixel-agents-native"; do
    if [ -x "$c" ]; then bin="$c"; break; fi
  done
fi
[ -x "${bin:-}" ] || { echo "no pixel-agents-native binary; run: cargo build -p pa-app" >&2; exit 1; }
out="$NATIVE/target/smoke"; mkdir -p "$out"

stop() { if [ "${KEEP_SERVER:-0}" != 1 ]; then "$HERE/test-server.sh" stop "$port" >/dev/null 2>&1 || true; fi; }
trap stop EXIT
"$HERE/test-server.sh" start "$port" 8

token="$("$HERE/test-server.sh" token "$port" smokeuser)"
[ -n "$token" ] || { echo "no bearer from /desktop/token" >&2; exit 1; }

echo "== smoke: $secs s against 127.0.0.1:$port"
PIXEL_SMOKE_TOKEN="$token" "$bin" --smoke --server "http://127.0.0.1:$port" --zone uponu \
  --seconds "$secs" --png "$out/smoke-1400x813.png" --size 1400x813
test -s "$out/smoke-1400x813.png" || { echo "no PNG written" >&2; exit 1; }
echo "ok: exit 0, PNG at $out/smoke-1400x813.png"

echo "== a refused join must exit 3"
set +e
PIXEL_SMOKE_TOKEN="not-a-bearer" "$bin" --smoke --server "http://127.0.0.1:$port" --zone uponu \
  --seconds 8 --png "$out/refused.png" --size 400x300
code=$?
set -e
[ "$code" = 3 ] || { echo "expected exit 3 for a refused join, got $code" >&2; exit 1; }
echo "ok: exit 3"
echo "== a corrupt state patch must exit 2 (a scripted room, no server: the test drives run_report_with)"
if [ "${SKIP_CORRUPT:-0}" != 1 ]; then
  (cd "$NATIVE" && cargo test -p pa-app --test corrupt_patch --quiet)
  echo "ok: exit 2"
fi
echo "smoke: PASS"
