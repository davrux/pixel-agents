#!/usr/bin/env bash
# The resource oracle (ARCHITECTURE.md section 8, pa-app acceptance), headless.
#
#   native/scripts/resource-check.sh [port]            # default 27130, 60 s windows
#
# Drives `pixel-agents-native --perf-probe` (the REAL loop and scheduler, an offscreen 2560x1440
# target, no window) against ISOLATED servers it starts and stops by PID, and checks the budgets:
#
#   (i)   still world           : no frames at all and < 0.5 % of one core over the window
#   (ii)  MOCK=8, 6 typing agents + 2 pets : <= 5 % of one core
#   (iii) the same, window hidden           : near 0 % (< 1 %) and no frames
#   PSS of the world alone (no Matrix, no call, no Mumble) < 150 MB in every scenario
#
# Then the CONNECTED scenarios (reported, NOT gated: the gate comes when the budget is reachable).
# The probe also signs in a Matrix session against a fixture homeserver and connects Mumble to a
# fixture server, each its own process on 127.0.0.1 (crates/pa-app/examples/mock_homeserver.rs and
# mock_murmur.rs), with the audio engine on NULL devices; the isolated game server is on port 27141:
#
#   (a) connected, world still, window shown
#   (b) connected, animated world (MOCK=8, 6 typing agents + 2 pets), window shown
#   (c) connected, window hidden
#
# The owner's budget for these is under 1 % of one core and under 100 MB PSS.
#
# Windowed numbers (a real surface, a compositor) are NOT measured here: CI under a headless
# compositor and the owner's machine produce them. This script says so in its last line.
#
#   native/scripts/resource-check.sh                 # the gated scenarios, then the connected ones
#   ONLY=connected native/scripts/resource-check.sh  # only the connected ones (about 5 minutes)
#   ONLY=gated     native/scripts/resource-check.sh  # only the gated ones
#   ONLY=attribution native/scripts/resource-check.sh # the connected ones, then the still world with
#                                                      # Mumble and Matrix switched off one at a time
#                                                      # (ATTRIBUTION=1 adds that to a normal run)
#
# Environment: BIN (default target/release/pixel-agents-native; a debug build is refused, it is not
# what the budget is about), WINDOW_SECONDS (window, default 60), SETTLE (default 10), SIZE (2560x1440),
# ONLY (gated|connected), CONNECTED_PORT (27141), EXAMPLES (default target/release/examples: where
# `cargo build --release -p pa-app --examples` puts the two fixture servers), SPEECH_ON / SPEECH_OFF
# (seconds the fixture Mumble user talks and is quiet, default 4 and 8), MATRIX_MESSAGE_EVERY
# (seconds between new messages in the open room, default 0: an idle account), MIC=1 (Mumble
# microphone on).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
port="${1:-27130}"
bin="${BIN:-$NATIVE/target/release/pixel-agents-native}"
secs="${WINDOW_SECONDS:-60}"
settle="${SETTLE:-10}"
size="${SIZE:-2560x1440}"
only="${ONLY:-all}"
cport="${CONNECTED_PORT:-27141}"
examples="${EXAMPLES:-$NATIVE/target/release/examples}"
mock_pids=()
[ -x "$bin" ] || { echo "no release binary; run: cargo build --release -p pa-app" >&2; exit 1; }

stop() {
  "$HERE/test-server.sh" stop "$port" >/dev/null 2>&1 || true
  "$HERE/test-server.sh" stop "$cport" >/dev/null 2>&1 || true
  stop_mocks
}
# The fixture servers are stopped by the PID this script started, never by name.
stop_mocks() {
  local p
  for p in "${mock_pids[@]:-}"; do
    [ -n "$p" ] && kill -0 "$p" 2>/dev/null && kill "$p" 2>/dev/null || true
  done
  mock_pids=()
}
trap stop EXIT
fail=0
results="$NATIVE/target/resource-check.jsonl"; : > "$results"

probe() { # scenario hidden pets [zone] [drag]   (game server on $gport, default $port)
  local scenario="$1" hidden="$2" pets="$3" zone="${4:-uponu}" drag="${5:-}" token
  token="$("$HERE/test-server.sh" token "${gport:-$port}" oracle)"
  PIXEL_PROBE_SERVER="http://127.0.0.1:${gport:-$port}" PIXEL_SMOKE_TOKEN="$token" PIXEL_PROBE_SIZE="$size" \
  PIXEL_PROBE_SECONDS="$secs" PIXEL_PROBE_SETTLE="$settle" PIXEL_PROBE_SCENARIO="$scenario" \
  PIXEL_PROBE_HIDDEN="$hidden" PIXEL_PROBE_PETS="$pets" PIXEL_PROBE_ZONE="$zone" PIXEL_PROBE_DRAG="$drag" "$bin" --perf-probe | tee -a "$results"
}

num() { python3 -c 'import json,sys; v=json.loads(sys.argv[1]).get(sys.argv[2]); print("nan" if v is None else v)' "$1" "$2"; }
check() { # description json field op limit
  local v; v="$(num "$2" "$3")"
  if python3 -c "import sys; sys.exit(0 if float('$v') $4 float('$5') else 1)"; then
    echo "  ok   $1: $3 = $v ($4 $5)"
  else
    echo "  FAIL $1: $3 = $v (want $4 $5)"; fail=1
  fi
}

if [ "$only" = all ] || [ "$only" = gated ]; then
echo "== (i) still world: no mock agents, monza looked at where nothing animates (the camera dragged"
echo "       away from the spawn, where a fountain and two flags are), $secs s at $size"
"$HERE/test-server.sh" start "$port" 0
out="$(probe still 0 "" monza "-1500,0")"
check "still world" "$out" frames "==" 0
check "still world" "$out" cpu_percent_of_one_core "<" 0.5
check "still world" "$out" pss_kib "<" 153600
echo "== (i-b) for the record, not gated: uponu at the spawn has an animated fountain IN VIEW, so it draws"
echo "        its frames (about five a second) and costs next to nothing"
probe uponu-spawn 0 "" uponu "" >/dev/null
stop

echo "== (ii) MOCK=8 with typing agents and 2 pets"
"$HERE/test-server.sh" start "$port" 8
out="$(probe animated 0 "dog_0,cat_0")"
check "animated" "$out" cpu_percent_of_one_core "<=" 5
check "animated" "$out" pss_kib "<" 153600
check "animated" "$out" typing_agents ">=" 6
echo "== (iii) the same, hidden"
out="$(probe hidden 1 "dog_0,cat_0")"
check "hidden" "$out" frames "==" 0
check "hidden" "$out" cpu_percent_of_one_core "<" 1
stop

fi

# ---- the connected scenarios: reported, not gated ------------------------------------------------

# Starts a fixture server of its own (a process of its own, so its memory is not counted as the
# client's) and sets the named variable to the 127.0.0.1:port it listens on.
start_mock() { # variable binary args...
  local var="$1" name="$2" log
  shift 2
  [ -x "$examples/$name" ] || { echo "no $examples/$name; run: cargo build --release -p pa-app --examples" >&2; exit 1; }
  log="$NATIVE/target/test-data/$name.$$.out"
  mkdir -p "$NATIVE/target/test-data"
  "$examples/$name" --port 0 "$@" > "$log" 2> "$log.err" &
  mock_pids+=("$!")
  local i addr=""
  for i in $(seq 1 100); do
    addr="$(sed -n 's/^listening //p' "$log" | head -n1)"
    [ -n "$addr" ] && break
    sleep 0.1
  done
  [ -n "$addr" ] || { echo "$name did not start; see $log.err" >&2; exit 1; }
  printf -v "$var" '%s' "$addr"
}

# One line per connected scenario: CPU of one core, PSS split, threads, what connected.
report() { # json
  python3 - "$1" <<'PY'
import json, sys
j = json.loads(sys.argv[1])
mb = lambda k: (j.get(k) or 0) / 1024
print(f"  {j['scenario']}: CPU {j['cpu_percent_of_one_core']:.2f} % of one core, PSS {mb('pss_kib'):.1f} MB "
      f"(anonymous {mb('pss_anon_kib'):.1f}, file-backed {mb('pss_file_kib'):.1f}), {j['threads']} threads, "
      f"{j['wakes']} loop wakes and {j['frames']} frames in {j['seconds']:.0f} s")
top = sorted(j['threads_by_name'].items(), key=lambda kv: -kv[1]['cpu_percent'])[:4]
print("    busiest threads: " + ", ".join(f"{n} x{v['n']} {v['cpu_percent']:.2f} % {v['wakes_per_s']:.1f} wake/s" for n, v in top))
if j.get('mumble'):
    m = j['mumble']
    print(f"    mumble: connected={m['connected']} {m['channels']} channels {m['users']} users, "
          f"{m['events_in_window']} events and {m['talking_events_in_window']} talking updates in the window")
if j.get('matrix'):
    m = j['matrix']
    print(f"    matrix: signed_in={m['signed_in']} {m['rooms']} rooms, room_open={m['room_open']} "
          f"({m['timeline_rows_at_open']} rows), {m['events_in_window']} events in the window")
print(f"    budget (not gated yet): < 1 % and < 100 MB: "
      f"{'CPU ok' if j['cpu_percent_of_one_core'] < 1 else 'CPU over'}, "
      f"{'memory ok' if mb('pss_kib') < 100 else 'memory over'}")
PY
}

connected_probe() { # scenario hidden pets [zone] [drag]
  local scenario="$1" hidden="$2" pets="$3" zone="${4:-uponu}" drag="${5:-}" out
  out="$(PIXEL_PROBE_MUMBLE="${use_mumble-$mumble_addr}" PIXEL_PROBE_MATRIX="${use_matrix-http://$matrix_addr}" \
         PIXEL_PROBE_MUMBLE_MIC="${MIC:-}" probe "$scenario" "$hidden" "$pets" "$zone" "$drag" \
         2> "$NATIVE/target/resource-check-$scenario.err")"
  report "$out"
  echo "    (the probe's stderr, which carries matrix-sdk's own log lines, is in target/resource-check-$scenario.err)"
}

if [ "$only" != gated ]; then
  [ "$only" = attribution ] && secs="${WINDOW_SECONDS:-40}"
  echo "== connected scenarios (reported, NOT gated): Mumble and Matrix up against fixture servers,"
  echo "   the audio engine on null devices; game server on $cport; $secs s windows at $size"
  gport="$cport"
  start_mock mumble_addr mock_murmur --speech-on "${SPEECH_ON:-4}" --speech-off "${SPEECH_OFF:-8}"
  start_mock matrix_addr mock_homeserver --hold 30 --message-every "${MATRIX_MESSAGE_EVERY:-0}"
  echo "   fixture Mumble on $mumble_addr, fixture homeserver on $matrix_addr"
  echo "== (a) connected, world still (monza, camera away from the animated spawn), window shown"
  "$HERE/test-server.sh" start "$cport" 0
  connected_probe connected-still 0 "" monza "-1500,0"
  "$HERE/test-server.sh" stop "$cport" >/dev/null 2>&1 || true
  if [ "$only" != attribution ]; then
    echo "== (b) connected, animated world (MOCK=8, typing agents, 2 pets), window shown"
    "$HERE/test-server.sh" start "$cport" 8
    connected_probe connected-animated 0 "dog_0,cat_0"
    echo "== (c) connected, window hidden"
    connected_probe connected-hidden 1 "dog_0,cat_0"
    "$HERE/test-server.sh" stop "$cport" >/dev/null 2>&1 || true
  fi
  if [ "$only" = attribution ] || [ "${ATTRIBUTION:-0}" = 1 ]; then
    # Who costs what: the still world (a) again with one half disconnected at a time. An empty
    # variable disconnects it (the probe treats empty as unset).
    echo "== attribution: (a) again, with Mumble and Matrix switched off one at a time"
    "$HERE/test-server.sh" start "$cport" 0
    use_mumble="" use_matrix="" connected_probe attrib-world-only 0 "" monza "-1500,0"
    use_matrix="" connected_probe attrib-mumble-only 0 "" monza "-1500,0"
    use_mumble="" connected_probe attrib-matrix-only 0 "" monza "-1500,0"
    "$HERE/test-server.sh" stop "$cport" >/dev/null 2>&1 || true
  fi
  stop_mocks
  gport=""
fi

echo "numbers are in $results"
if [ "$fail" -ne 0 ]; then echo "resource-check: FAIL"; exit 1; fi
echo "resource-check: PASS (headless, offscreen). Windowed CPU/PSS: UNMEASURED here (CI or the owner)."
