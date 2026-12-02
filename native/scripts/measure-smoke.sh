#!/usr/bin/env bash
# CPU and PSS of a headless smoke run, measured from /proc (ARCHITECTURE.md section 8).
#
#   native/scripts/measure-smoke.sh [port] [seconds]      # default 27130, 30
#
# Starts an ISOLATED server (MOCK=8, stopped by its PID), runs `pixel-agents-native --smoke` against it
# for <seconds>, samples the client's /proc/<pid>/stat (utime + stime) and smaps_rollup (Pss) once a
# second from the moment the zone is loaded, and prints one JSON line:
#
#   {"seconds":30.0,"cpu_percent_of_one_core":..,"pss_peak_kib":..,"pss_last_kib":..,"samples":..}
#
# What this is NOT: the smoke driver draws every virtual 60 Hz frame (`--smoke` is a proof, not the
# shipped loop), so its CPU is an UPPER bound for the windowed client, which draws on demand; the
# budget numbers are the ones `resource-check.sh` takes from `--perf-probe`. PSS is comparable.
#
# Environment: BIN (default target/release/pixel-agents-native), PA_RENDER_ADAPTER to pick an adapter.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
port="${1:-27130}"
secs="${2:-30}"
bin="${BIN:-$NATIVE/target/release/pixel-agents-native}"
[ -x "$bin" ] || { echo "no release binary; run: scripts/build-native.sh" >&2; exit 1; }
out="$NATIVE/target/smoke"; mkdir -p "$out"

trap '"$HERE/test-server.sh" stop "$port" >/dev/null 2>&1 || true' EXIT
"$HERE/test-server.sh" start "$port" 8 >&2
token="$("$HERE/test-server.sh" token "$port" measureuser)"

PIXEL_SMOKE_TOKEN="$token" "$bin" --smoke --server "http://127.0.0.1:$port" --zone uponu \
  --seconds "$secs" --png "$out/measure-1400x813.png" --size 1400x813 >&2 &
pid=$!

python3 - "$pid" "$secs" <<'PY'
import os, sys, time
pid, secs = int(sys.argv[1]), float(sys.argv[2])
hz = os.sysconf("SC_CLK_TCK")
def ticks():
    with open(f"/proc/{pid}/stat") as f:
        rest = f.read().rsplit(")", 1)[1].split()
    return int(rest[11]) + int(rest[12])          # utime + stime (fields 14 and 15)
def pss():
    with open(f"/proc/{pid}/smaps_rollup") as f:
        for line in f:
            if line.startswith("Pss:"):
                return int(line.split()[1])
    return 0
# Let the zone load (about the first 5 s: art fetch, atlas) before the CPU window opens.
time.sleep(5)
t0, c0 = time.time(), None
peak = last = 0
n = 0
try:
    c0 = ticks()
    while True:
        time.sleep(1)
        last, c1 = pss(), ticks()
        peak = max(peak, last); n += 1
        t1 = time.time()
        end = (t1, c1)
except (FileNotFoundError, ProcessLookupError):
    pass
t1, c1 = end
wall = t1 - t0
print('{"seconds":%.1f,"cpu_percent_of_one_core":%.2f,"pss_peak_kib":%d,"pss_last_kib":%d,"samples":%d}'
      % (wall, 100.0 * (c1 - c0) / hz / wall, peak, last, n))
PY
wait "$pid"
