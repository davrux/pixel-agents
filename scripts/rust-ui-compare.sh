#!/usr/bin/env bash
# Pictures of the original client and of the Rust client over ONE world, side by side, with numbers,
# so the Rust client can be made to look exactly like the original (the Phaser bundle the Electron
# shell shows). The original is the truth and is never changed to make a comparison pass.
#
#   scripts/rust-ui-compare.sh                      # every shot, both clients, then compare
#   scripts/rust-ui-compare.sh bar settings         # only these shots (shell patterns: 'menus-*')
#   scripts/rust-ui-compare.sh --rust bar           # only the Rust side (reuses the original's pictures)
#   scripts/rust-ui-compare.sh --reference bar      # only the original's side
#   scripts/rust-ui-compare.sh --compare            # no servers, no windows: recompare what is on disk
#   scripts/rust-ui-compare.sh --list               # every shot: reference? recipe? last result
#   scripts/rust-ui-compare.sh --build ...          # cargo build -p pa-client -p pa-server (debug) first
#   scripts/rust-ui-compare.sh --reseed ...         # rebuild the seeded world (normally kept)
#   scripts/rust-ui-compare.sh --port 27410 ...     # the Node server's port; the Rust server is +1,
#                                                   # the seeding server +2 (default 27400, range 27400-27499)
#   scripts/rust-ui-compare.sh --threshold 16 ...   # a pixel differs above this per-channel distance (24)
#   scripts/rust-ui-compare.sh zoom <shot> <x,y,w,h> [--window] [--scale 4]
#                                                   # that region of both pictures, magnified, with the
#                                                   # difference: rust/target/ui-compare/zoom/<shot>-<x>_<y>_<w>_<h>.png
#   scripts/rust-ui-compare.sh -h | --help
#
# One world for both. A fresh Node server (isolated data directory, MOCK=0: no agents) is joined once
# per compared zone by the account `shots` (admin; password nativepass-12345), which creates its avatar
# and where it stands. That database is the SEED. Pets are switched off in it (zones.pets = '[]') and
# nothing random moves: that is how pets, agents and idle wandering are kept out of the comparison, not
# out of the product. Each side then starts from its own fresh copy: the Node server for the reference
# half, and the Rust server (PIXEL_RS_ZONE = the shot's zone, PIXEL_VERSION = the Node server's so the
# bar's version label reads alike) for every Rust client start. Both resume the avatar on the stored
# tile. What still animates (fountain, flags) is masked: two pictures of each side a moment apart say
# which pixels change, and `masked_share` in the report says how much was left out.
# The seed is checked every run: each furniture placement must sit where its map file puts it. A seed
# that fails (a Node server imports its bundled maps before it knows any piece's height, so taller
# pieces land too low; the tool pushes the maps again once a room exists to correct that) is rebuilt,
# and rust/target/ui-compare/STALE-REFERENCES then says the reference pictures still show the old
# world until a full run retakes them.
#
# Reference. native/tools/ui-compare/electron.mts photographs ~140 named shots of the unchanged client
# bundle in headless Chromium, 1600x900, device scale 1, Electron bridge stubbed: rust/target/ui-compare/
# electron/<shot>.png (the element: a popover, the bar; or the window), <shot>.boxes.txt (rectangle, type
# size, colours of every element), <shot>.window.png (the whole window at that moment) and <shot>.rect.json
# (where the element sits in it). New shots are files under native/tools/ui-compare/shots/ (world.mts has
# world-uponu, world-raceway, world-monza: the whole window in the world, bar closed, nothing hovered).
#
# Rust side. rust/tools/ui-compare/recipes.json has one entry per shot: the `session` it shares a client
# start with, probe `steps` that bring pa-client into the same state, how to `crop` the window to the
# surface the reference photographed, and `dynamic` for shots with animation. The tool runs pa-client
# (debug build) floating at 1600x900 on the monitor PIXEL_BENCH_MONITOR names (Hyprland; a connector name or a
# part of the monitor's description such as its serial; unset, the Rust half starts nothing; the window is
# found by PID) with PIXEL_RS_PROBE, then
# crops rust/target/ui-compare/rust/<shot>.png out of <shot>.window.png. The crop rectangle comes from
# <shot>.dump.json, which the probe step `dump` writes: every text, rectangle, image and area egui drew
# that frame (see rust/crates/pa-client/src/probe_dump.rs), so the Rust surface is found by what it drew
# ("the smallest area holding these texts") and not by offsets. Steps: the probe's own (open, close, hover,
# walk, zone, ...), the added click <label>, click @x,y, hoverui <label>, key <name>, scroll <points>,
# text <typed>, closeall, mark <name>, and the tool's own `wait <seconds>`.
#
# Compare. rust/target/ui-compare/side/<shot>.png is the original left, Rust right, same scale;
# diff/<shot>.png shows where they differ (red; blue = masked as animated; magenta = a picture lacks it).
# Both exist as <shot>.window.png too, for surfaces whose POSITION matters. report.json has, per shot:
# status (compared | missing-recipe | missing-reference | rust-failed, with `reason`), sizes of both,
# size_match, diff_share (share of pixels that differ by more than the threshold in any channel; pixels
# outside the smaller picture count as differing), mean_dist (mean Euclidean RGB distance, 0..442), bbox
# [x,y,w,h] of the differing region, masked_share, rect_ref / rect_rust (where the surface sits in each
# window), offset, crop (how the Rust rectangle was found: window | area | texts | rect | ref), and a
# `window` block with the same numbers for the whole window.
#
# Safety. Everything it starts is stopped by PID. It never touches the user's own server or client,
# their data directory or ~/.config (the client gets PIXEL_RS_CONFIG_DIR and XDG_CONFIG_HOME under
# rust/target/ui-compare/data and a dead session bus, so no keyring). It takes a lock: two runs never
# overlap. Ports 27400-27499 only. The Rust server also opens one random loopback port internally (its
# lightyear endpoint); that is the server's own and is not configurable.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/.." && pwd)"
TOOL="$REPO/rust/tools/ui-compare"
OUT="$REPO/rust/target/ui-compare"
export PATH="$HOME/.cargo/bin:$PATH"

case "${1:-}" in
  -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
  zoom) shift; exec python3 "$TOOL/zoom.py" "$@" ;;
esac
for a in "$@"; do
  case "$a" in -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;; esac
done

mkdir -p "$OUT"
# --list and --compare start nothing; everything else holds the lock for the whole run.
if ! printf '%s\n' "$@" | grep -qxE -- '--list|--compare'; then
  exec 9>"$OUT/.lock"
  flock -n 9 || { echo "another rust-ui-compare run holds $OUT/.lock" >&2; exit 1; }
fi
exec python3 "$TOOL/ui_compare.py" "$@"
