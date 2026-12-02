#!/usr/bin/env bash
# What a RUNNING native client costs, read from /proc and nothing else: it attaches to nothing,
# signals nothing and changes nothing, so it is safe to point at the client somebody is using.
#
#   native/scripts/live-stats.sh                 # the running pixel-agents-native, 30 s window
#   native/scripts/live-stats.sh 60              # a 60 s window
#   native/scripts/live-stats.sh 30 <pid>        # that process
#
# Prints, for the window: CPU of the whole process in percent of one core, CPU and wake-ups per
# thread name (a thread that wakes 100 times a second to do nothing is where idle CPU goes, and the
# kernel counts every one of them), and memory as PSS split by where it comes from: the heap, the
# executable's own pages, each shared library, everything else anonymous.
#
# The budget this is read against: under 1 % of one core and under 100 MB with Matrix and Mumble
# connected.
set -euo pipefail
secs="${1:-30}"
pid="${2:-$(pgrep -x pixel-agents-na | head -n1 || true)}"
[ -n "$pid" ] && [ -d "/proc/$pid" ] || { echo "live-stats: no running pixel-agents-native (pass a pid)" >&2; exit 2; }

exec python3 - "$pid" "$secs" <<'PY'
import collections, os, re, sys, time

pid, secs = sys.argv[1], float(sys.argv[2])
hz = os.sysconf("SC_CLK_TCK")

def threads():
    out = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            stat = open(f"/proc/{pid}/task/{tid}/stat").read()
            name = stat[stat.index("(") + 1 : stat.rindex(")")]
            f = stat[stat.rindex(")") + 2 :].split()
            ticks = int(f[11]) + int(f[12])
            wakes = 0
            for line in open(f"/proc/{pid}/task/{tid}/status"):
                if line.startswith("voluntary_ctxt_switches"):
                    wakes = int(line.split()[1])
            out[tid] = (name, ticks, wakes)
        except (FileNotFoundError, ProcessLookupError, ValueError):
            pass  # the thread ended between the listing and the read
    return out

def process_ticks():
    stat = open(f"/proc/{pid}/stat").read()
    f = stat[stat.rindex(")") + 2 :].split()
    return int(f[11]) + int(f[12])

a, ta, pa = threads(), time.monotonic(), process_ticks()
time.sleep(secs)
b, tb, pb = threads(), time.monotonic(), process_ticks()
window = tb - ta

cpu = collections.Counter()
wake = collections.Counter()
count = collections.Counter()
for tid, (name, ticks, wakes) in b.items():
    count[name] += 1
    if tid in a:
        cpu[name] += ticks - a[tid][1]
        wake[name] += wakes - a[tid][2]
born = len([t for t in b if t not in a])
died = len([t for t in a if t not in b])

print(f"pid {pid}, {window:.0f} s window")
print(f"cpu      {100.0 * (pb - pa) / hz / window:6.2f} % of one core   (budget < 1 %)")
print(f"threads  {len(b)} now, {born} started and {died} ended during the window")
print(f"{'thread':<18}{'n':>3}{'cpu %':>8}{'wake-ups/s':>12}")
for name in sorted(count, key=lambda n: (-cpu[n], -wake[n])):
    print(f"{name:<18}{count[name]:>3}{100.0 * cpu[name] / hz / window:>8.2f}{wake[name] / window:>12.1f}")

pss = collections.Counter()
name = None
for line in open(f"/proc/{pid}/smaps"):
    m = re.match(r"^[0-9a-f]+-[0-9a-f]+ \S+ \S+ \S+ \S+\s*(.*)$", line)
    if m:
        name = os.path.basename(m.group(1).strip()) or "[anon]"
    elif line.startswith("Pss:"):
        pss[name] += int(line.split()[1])
rollup = {}
for line in open(f"/proc/{pid}/smaps_rollup"):
    p = line.split()
    if len(p) >= 2 and p[0].endswith(":") and p[1].isdigit():
        rollup[p[0][:-1]] = int(p[1])
mb = lambda kb: f"{kb / 1024:7.1f} MB"
print()
print(f"memory   {mb(rollup.get('Pss', 0))} PSS   (budget < 100 MB)   RSS {mb(rollup.get('Rss', 0)).strip()}")
print(f"         {mb(rollup.get('Pss_Anon', 0))} anonymous (heap, thread stacks, driver memory)")
print(f"         {mb(rollup.get('Pss_File', 0))} file-backed (the executable and libraries)")
for n, kb in pss.most_common(8):
    print(f"         {mb(kb)}   {n}")
PY
