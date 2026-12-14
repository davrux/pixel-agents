#!/usr/bin/env bash
# CPU and memory of the Rust desktop client (pa-client), measured the way it is used: an isolated
# Rust server on a copy of the dev world, a bench account, the client signed in on it, its window
# floating on monitor DP-9 at 2548x1384. What the numbers mean is in rust/README.md, section Status.
#
#   scripts/rust-bench.sh                          # scenarios still and agents8, one 60 s window each
#   scripts/rust-bench.sh --scenario agents8 --agents 30
#   scripts/rust-bench.sh --gate                   # the daily scenario: three valid 60 s windows, medians,
#                                                  # PASS/FAIL, exit 0 only on PASS
#   scripts/rust-bench.sh --scenario hidden        # the daily state, window on a workspace that is not shown
#   scripts/rust-bench.sh --picture DIR            # four deterministic screenshots + meta.json into DIR
#   scripts/rust-bench.sh --picture-compare A B    # share of differing pixels and bounding box per picture
#   scripts/rust-bench.sh --attach <pid>           # read-only: the same sampling on a pa-client already running
#   scripts/rust-bench.sh --no-build ...           # skip the cargo build (cargo is a no-op when fresh anyway)
#   scripts/rust-bench.sh --build-only             # just build
#   scripts/rust-bench.sh -h | --help
#
# Options:  --scenario a,b   --agents N   --settle S (50: pa-mem's upkeep passes run at 20 s and 45 s;
#           0 with --attach)   --window S (60)   --windows N (valid ones; 1, 3 with --gate)   --retries N (3: invalid windows measured again)
#           --busy-limit PCT (800)   --size WxH (2548x1384)   --label NAME (a timestamp)   --keep (keep the scratch world and logs)
#           --no-audio   --picture-tolerance N (2)   --picture-threshold PCT (0.05)
#
# Scenarios (scenarios are data plus small hooks in rust/tools/bench/bench.py):
#   still    standing in uponu, the world's pets (the dev world's uponu has none selected; the copy gets
#            the default selection), no agents
#   agents8  as still, with 8 agents kept in a working pose over /feed (rust/tools/bench/feed.mjs)
#   daily    agents8 with Mumble connected and Matrix signed in and syncing, every panel closed, the window
#            shown and not focused: the owner's day. Mumble is a fixture server (nobody talks, four other
#            users, the microphone off) that the client reaches through the files it reads itself
#            (mumble.json, comms-prefs.json, trusted-certs.json); Matrix is a fixture homeserver (40 rooms,
#            ten of them direct chats and ten encrypted, 250 events each, a new message every 20 s) that the client signs in to with its own login command (PIXEL_RS_MATRIX_LOGIN,
#            rust/crates/pa-client/src/stats.rs). The audio engine is on, as in the owner's day; the
#            result lists what it opened of the sound system (`audio` in the JSON).
#   hidden   daily with the window on a workspace that is not shown (informational)
#
# Gate (--gate): CPU of the whole process (all threads, user + system) under 2.0 % of ONE core and RSS
# under 200 MB, both as the median of the windows, and the window must be the daily state: a window is
# valid:false unless the client itself reported "mumble": "connected" and "matrix": "syncing" at both
# ends of it (the client writes them to PIXEL_RS_STATS=<file>, stats.rs), whatever scenario --scenario
# names. Before each window the bench waits up to two minutes for a calmer machine (under 3 cores busy
# elsewhere); a window is invalid above --busy-limit, and records what it was taken under.
#
# Pictures (--picture DIR): (a) the still world, (b) with Settings open, (c) with the chat open after a
# chat line, (d) after a scripted walk, each at a fixed second of the client's own clock (furniture animates by it), in a world copy
# where nothing moves by itself (no pets, no agents, no sound, no Mumble or Matrix), through the client's
# own probe (PIXEL_RS_PROBE). (d) is proven: the figure starts on a seeded tile and the server's own
# record of where it stands after the client left must be the target tile. --picture-compare says, per
# picture, the share of pixels that differ by more than the tolerance in a channel and their bounding
# box, and exits 1 above the threshold, on a missing or differently sized picture, or on a walk that
# did not arrive. Two runs of one binary differ a little (a clock, a timestamp): that self-difference
# is the floor every other comparison is read against.
#
# Per window: cpu_pct, cpu by thread name, thread counts by name, frames the client drew and
# main-schedule passes it ran (the client writes both when PIXEL_RS_STATS=<file> is set, which the bench
# does; there is no overlay), the pace tier, rss / pss / uss (smaller than rss: Private_Clean +
# Private_Dirty), pss anon / file / shmem, the 15 largest mappings by PSS, threads, voluntary context
# switches a second, machine_busy_pct (every process but the ones the bench started, as % of one core),
# and mumble / matrix as the client reported them. A window is valid:false, with the reason, when the
# session is locked, a monitor is off (dpms), the client's window is not shown (hidden: is), the rest of
# the machine used more than --busy-limit, or a connection the scenario needs is not up: a vsynced
# window then draws about one frame a second and the numbers are not the client's.
#
# Output: a table on stdout (progress on stderr) and rust/target/perf-work/bench/<label>.json, one object
# per window plus the medians, the fixtures' addresses and certificate, the sound-system streams the
# client holds, and the client's own log lines about Mumble and Matrix.
#
# Safety. Everything it starts is stopped by PID in a trap; nothing is ever killed by name. The server
# and the two fixtures (rust/crates/pa-bench-fixtures, loopback only) are on ports in 27200-27299 nothing
# listens on (held by lock files, so two runs cannot take the same one); the server's world is a COPY
# of tmp/data/pixel.db (opened read-only), below rust/target/perf-work. The client
# gets PIXEL_RS_CONFIG_DIR and XDG_{CONFIG,DATA,CACHE}_HOME below rust/target/perf-work and a dead
# session bus: it never reads ~/.config/pixel-agents-rs or ~/.local/share/pixel-agents-rs. The window
# is placed by PID without moving the pointer, and the window that had the focus gets it straight back.
# cargo builds into rust/target/perf, never rust/target/release.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
for a in "$@"; do
  case "$a" in -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;; esac
done
PYTHONDONTWRITEBYTECODE=1 exec python3 "$REPO/rust/tools/bench/bench.py" "$@"
