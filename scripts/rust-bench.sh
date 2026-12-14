#!/usr/bin/env bash
# CPU and memory of the Rust desktop client (pa-client), measured the way it is used: an isolated
# Rust server on a copy of the dev world, a bench account, the client signed in on it, its window
# floating on the monitor named in PIXEL_BENCH_MONITOR at 2548x1384. What the numbers mean is in
# rust/README.md, section Status.
#
#   scripts/rust-bench.sh                          # scenarios still and agents8, one 60 s window each
#   scripts/rust-bench.sh --scenario agents8 --agents 30
#   scripts/rust-bench.sh --gate                   # the daily and active scenarios: three valid 60 s windows each,
#                                                  # medians; judges daily and active as measured, and the 60 frames/s
#                                                  # cap of active; then the real scenario restored (8 rooms opened,
#                                                  # 10 min) judged by its RSS at every mark and its CPU; PASS/FAIL,
#                                                  # exit 0 only on PASS. About 30 minutes (daily and active 7-8 each,
#                                                  # real 15)
#   scripts/rust-bench.sh --walk                   # the long memory check: the real scenario restored with 60 rooms
#                                                  # opened one after another, 25 min, RSS judged at every mark (about
#                                                  # 30 minutes; combine with --gate for both)
#   scripts/rust-bench.sh --scenario active --no-vsync --windows 1   # cpu per frame presented without vsync
#   scripts/rust-bench.sh --scenario hidden        # the daily state, window on a workspace that is not shown
#   scripts/rust-bench.sh --picture DIR            # four deterministic screenshots + meta.json into DIR
#   scripts/rust-bench.sh --picture-compare A B    # share of differing pixels and bounding box per picture
#   scripts/rust-bench.sh --bin PATH ...           # run THIS pa-client instead of the built one (A/B without a
#                                                  # rebuild; works with --gate, --scenario and --picture; the
#                                                  # server and the fixtures stay the built ones)
#   scripts/rust-bench.sh --attach <pid>           # read-only: the same sampling on a pa-client already running
#   scripts/rust-bench.sh --attach <pid> --gate    # ... judged by the gate's thresholds over three 60 s windows
#   scripts/rust-bench.sh --no-build ...           # skip the cargo build (cargo is a no-op when fresh anyway)
#   scripts/rust-bench.sh --build-only             # just build
#   scripts/rust-bench.sh -h | --help
#
# Options:  --scenario a,b   --agents N   --settle S (50: pa-mem's upkeep passes run at 20 s and 45 s;
#           0 with --attach)   --window S (60)   --windows N (valid ones; 1, 3 with --gate)   --retries N (3: invalid windows measured again)
#           --busy-limit PCT (800)   --size WxH (2548x1384)   --label NAME (a timestamp)   --keep (keep the scratch world and logs)
#           --no-audio   --no-vsync (PIXEL_RS_NO_VSYNC)   --picture-tolerance N (2)   --picture-threshold PCT (0.05)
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
#   Sub-scenarios, one ingredient at a time (what the attribution of the daily state was built from):
#   bare       no pets, no agents: the world standing still
#   pets       the world's pets, no agents (the same world as still; the name the attribution used)
#   ag8        8 agents over /feed, no pets
#   ag8mm      8 agents, Mumble and Matrix as in daily, no pets (daily without the pets)
#   floorbare  the floor only: the uponu map without its furniture, no pets, no agents
#   voidmap    a void map: 25 ground cells around the spawn and nothing else, no pets, no agents
#   active   the owner USING the client: daily, paced as a focused window and with the own avatar walking all the
#            time, so frames are drawn at the client's motion cap (60 a second whatever the monitor, MOTION_HZ in
#            rust/crates/pa-world-render/src/pace.rs). The bench never takes the keyboard
#            focus (it would be the owner's), so the client's PIXEL_RS_ACTIVE (rust/crates/pa-client/src/probe.rs)
#            holds Window::focused true, which is what bevy_winit's runner reads to pick focused_mode over
#            unfocused_mode (pace.rs gives the unfocused window 30 fps at most), and sends the own avatar
#            to two far tiles in turn, a new target every 3 s (it is redirected before it arrives, so it
#            never stands). It is not a step of PIXEL_RS_PROBE, which also stages the app for the pictures
#            (no Mumble from files). A window is valid:false unless the motion tier ("motion" in the
#            stats' tiers) ran on 90 % of its passes.
#   hidden   daily with the window on a workspace that is not shown (informational)
#
# Memory rounds of the gate. --gate ends with the owner's real session as the bench has it: the real scenario, its
# first run signed in and used for 230 s, then stopped and started again on the same stores (a day starts from a
# stored session), followed for 10 minutes with marks at 1, 3, 6 and 10; it passes when the RSS at EVERY mark is
# under 200 MB, the client reports Mumble connected and Matrix syncing at the last mark, and the process is under
# 2.0 % of the whole machine: the median over the last 3 minutes of the 5 s samples taken while the rest of the
# machine used at most --busy-limit (a timeline cannot wait for a quiet machine, so busy samples are dropped, and
# fewer than half left is a FAIL, "too busy to judge"; every point records that load as `busy`, % of one core).
# --walk is the same with PIXEL_RS_USE=60 (a room every 25 s, 60 rooms: pictures, timelines, the event cache),
# restart after 200 s, 25 minutes, marks 3/7/10/15/20/25, judged by RSS and proof only (it opens a room every
# 25 s by design, so its CPU is printed for information). Both are in the JSON under gate.memory (rss_at_marks,
# rss_median_last_3min, cpu_machine_pct_median_last_3min, cpu_judged, pass).
#
# Stalls in a memory round (--timeline MIN, which the two rounds above use): every point also records the major
# page faults so far (majflt: a read from disk on the thread that touched the page; by thread name at each mark),
# the client's late frames and its longest gap between two frames so far; the round ends with the time from the
# client's start to its first frame and the client's last 64 gaps of 50 ms or more (`gaps`, [s since start, ms]).
# --cold drops the client's executable from the page cache before every start of it (posix_fadvise DONTNEED, so
# a cold start of THAT file, the rest of the system untouched); --evict-at S,S drops it again at those seconds
# after the client's start, which is what a second client started from the same file does to the first in its
# first two pa-mem passes. --env PIXEL_RS_OPEN=70:settings opens a panel at that second for 10 s (stats.rs):
# a feature first used late in a session.
#
# The window: every run opens its window floating and pinned on ONE monitor and nowhere else: the one
# PIXEL_BENCH_MONITOR names, by connector ("DP-9") or by a part of its description as `hyprctl monitors` prints
# it (the serial is the sturdy choice: connectors are renamed when a dock reconnects). Unset, matching no
# monitor or matching several, the bench refuses to start; a window that cannot be placed there is closed at
# once and the run ends, because Hyprland maps it tiled and focused on the monitor in use.
#
# Gate (--gate): the process (all threads, user + system) under 2.0 % of the WHOLE MACHINE, i.e. cpu % of one
# core divided by the online cores (16 here: under 32 % of one core), and RSS under 200 MB, both as the median
# of the windows. Every CPU figure is printed and stored in both units (cpu_machine_pct, cpu_pct), the machine
# figure judges. Judged and printed: daily and active, each as measured and on both criteria, and the cap:
# an active window that drew more than 62 frames a second fails the gate, because the client draws motion at
# 60 a second at most on any monitor (a 144 Hz one included), so a faster window means the cap broke. The
# gate also prints how many frames of the active windows came more than 40 ms after the one before
# (late_frames: a stutter while the avatar walks). A window is valid:false unless the client
# itself reported "mumble": "connected" and "matrix": "syncing" at both ends of it (the client writes them to
# PIXEL_RS_STATS=<file>, stats.rs), and an active window unless it ran the motion tier. Before each window
# the bench waits up to two minutes for a calmer machine (under 3 cores busy elsewhere); a window is invalid
# above --busy-limit, and records what it was taken under.
#
# --attach PID --gate judges any running process by the same thresholds over three 60 s windows, read-only.
# Frames/s come from its stats file when its environment names one (PIXEL_RS_STATS), else they are "unknown".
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
# Per window: cpu_machine_pct (% of the whole machine), cpu_pct (% of one core), ms_per_frame (cpu per drawn frame), cpu by thread name AND by thread id
# (cpu_by_tid, with voluntary context switches a second per thread id in vol_ctxt_by_tid_per_s;
# cpu_exited_pct is what threads that ended inside the window used, so the table adds up to cpu_pct),
# thread counts by name, frames the client drew, late_frames (those drawn more than 40 ms after the one
# before) and main-schedule passes it ran (the client writes them when PIXEL_RS_STATS=<file> is set, which the bench
# does; there is no overlay), the pace tier, rss / pss / uss (smaller than rss: Private_Clean +
# Private_Dirty), pss anon / file / shmem, each the MEDIAN of a series read every 2 s inside the window
# (with rss_min_mb / rss_max_mb and the other _min/_max beside them: pa-mem's page-out passes take
# 23-26 MB off the rss for 12-15 s every minute, and one reading at the window's end decided the figure
# by where the window stopped), the 15 largest mappings by PSS, threads, voluntary context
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
