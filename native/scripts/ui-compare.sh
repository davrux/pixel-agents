#!/usr/bin/env bash
# Pictures of the same chrome in the ORIGINAL client and in the native one, side by side, so the
# native look can be matched against the real thing instead of against a description of it.
#
#   native/scripts/ui-compare.sh                         # every surface of every crate
#   native/scripts/ui-compare.sh mumble-off bar          # only these shots
#   native/scripts/ui-compare.sh --crate pa-ui-hud       # only that crate's native shots
#   native/scripts/ui-compare.sh --native ...            # reuse the reference pictures
#   native/scripts/ui-compare.sh --reference ...         # only (re)take the reference pictures
#   native/scripts/ui-compare.sh --port 2763 ...         # the isolated server's port (default 2760)
#
# What it does:
#   1. starts an ISOLATED server (native/scripts/test-server.sh; stopped again at the end unless it
#      was already running);
#   2. opens the unchanged client bundle in headless Chromium against it, with the Electron bridge
#      stubbed so the desktop-only surfaces render, and photographs each shot defined in
#      native/tools/ui-compare/shots/*.mts into native/target/ui-compare/electron/<shot>.png. Next
#      to every picture it writes <shot>.boxes.txt: the rectangle, type size and colours of every
#      element of that surface, which is what to lay the native code out against;
#   3. renders the same shots with the native code, offscreen: every crate that has an example
#      `ui_shots` (crates/*/examples/ui_shots.rs, built on pa_kit::testing::picture) writes
#      native/target/ui-compare/native/<shot>.png;
#   4. writes native/target/ui-compare/side/<shot>.png, original on the left, native on the right.
#
# A shot exists on both sides under the same name. Nothing opens a window and nothing touches a
# real server, keychain or Mumble.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
PORT="${UI_COMPARE_PORT:-2760}"
OUT="$NATIVE/target/ui-compare"

do_reference=1 do_native=1
shots=() crates=()
while [ $# -gt 0 ]; do
  case "$1" in
    --native) do_reference=0 ;;
    --reference) do_native=0 ;;
    --port) PORT="$2"; shift ;;
    --crate) crates+=("$2"); shift ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) echo "unknown option $1 (see: native/scripts/ui-compare.sh --help)" >&2; exit 2 ;;
    *) shots+=("$1") ;;
  esac
  shift
done
mkdir -p "$OUT/electron" "$OUT/native" "$OUT/side"

if [ "$do_reference" = 1 ]; then
  started=0
  if ! curl -fsS "http://127.0.0.1:$PORT/health" >/dev/null 2>&1; then
    "$HERE/test-server.sh" start "$PORT" 8
    started=1
  fi
  stop() { if [ "$started" = 1 ]; then "$HERE/test-server.sh" stop "$PORT" >/dev/null 2>&1 || true; fi; }
  trap stop EXIT
  token="$("$HERE/test-server.sh" token "$PORT" shots)"
  [ -n "$token" ] || { echo "no bearer from the isolated server" >&2; exit 1; }
  # From server/, where tsx lives.
  (cd "$REPO/server" && node --import tsx "$NATIVE/tools/ui-compare/electron.mts" "$PORT" "$token" "$OUT/electron" "${shots[@]}") || true
fi

if [ "$do_native" = 1 ]; then
  if [ "${#crates[@]}" = 0 ]; then
    for f in "$NATIVE"/crates/*/examples/ui_shots.rs; do
      [ -f "$f" ] && crates+=("$(basename "$(dirname "$(dirname "$f")")")")
    done
  fi
  for c in "${crates[@]}"; do
    # A crate's tool knows only its own shots: names that are another crate's are skipped by it.
    (cd "$NATIVE" && cargo run -q -p "$c" --example ui_shots -- "$OUT/native" "${shots[@]}") || true
  done
fi

for ref in "$OUT"/electron/*.png; do
  name="$(basename "$ref" .png)"
  case "$name" in *.FAILED) continue ;; esac
  nat="$OUT/native/$name.png"
  [ -f "$nat" ] || continue
  if [ "${#shots[@]}" -gt 0 ] && ! printf '%s\n' "${shots[@]}" | grep -qx "$name"; then continue; fi
  magick "$ref" "$nat" -background '#ff00ff' +append "$OUT/side/$name.png"
  echo "side $name"
done
echo "pictures: $OUT/side"
