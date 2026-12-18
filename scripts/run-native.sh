#!/usr/bin/env bash
# Run the native (Rust) desktop client.
#
# Usage: scripts/run-native.sh [options] [-- client-args…]
#
#   scripts/run-native.sh                     # build what changed, open the window
#   scripts/run-native.sh --smoke             # headless: an isolated server, 30 s, a PNG of the world
#   scripts/run-native.sh --smoke --seconds 10 --port 2790
#
#   --smoke        no window. Starts an ISOLATED server (MOCK=8, native/target/test-data/<port>), creates
#                  an account, joins the bundled zone, decodes for --seconds, renders the world to
#                  native/target/smoke/smoke-1400x813.png and stops the server by the PID that owns the
#                  port. The exit code is the smoke contract (0 ok, 2 decode, 3 refused, 4 render, 5 loading).
#   --seconds <n>  with --smoke: how long to run (default 30)
#   --port <p>     with --smoke: the isolated server's port (default 27130)
#   --gl           use the GL backend instead of Vulkan/Metal/DX12
#
# Anything after `--` goes to the client unchanged. The window talks to whatever server you type into
# its connection screen; it never starts one. Windowed runs use the per-user directory
# pixel-agents-native (its own, never the Electron client's).
set -e

self="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")" # --help reads this file after the cd below
cd "$(dirname "$0")/../native"

smoke=0 seconds=30 port=27130 gl=() rest=()
while [ $# -gt 0 ]; do
  case "$1" in
    --smoke) smoke=1 ;;
    --seconds) seconds="$2"; shift ;;
    --port) port="$2"; shift ;;
    --gl) gl=(--gl) ;;
    -h|--help) sed -n '2,/^set -e/p' "$self" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    --) shift; rest=("$@"); break ;;
    *) echo "unknown option $1 (see: scripts/run-native.sh --help)" >&2; exit 2 ;;
  esac
  shift
done

bin=target/release/pixel-agents-native
# Always ask cargo, never just "is there a binary": it rebuilds only what changed and is a no-op
# otherwise. Checking for existence alone kept a two-week-old binary running after the fix for the
# crash it then had (2026-12-17), because nothing ever rebuilt it.
# The call engine is part of the build and links the prebuilt libwebrtc, which a cargo build never
# downloads: this fetches it once (hash-pinned) and does nothing when it is in place.
scripts/fetch-webrtc.sh
[ -x "$bin" ] || echo "building the release binary first…" >&2
cargo build --release -p pa-app # set -e: a failed build never starts the old binary

if [ "$smoke" = 1 ]; then
  SMOKE_SECONDS="$seconds" SKIP_CORRUPT=1 BIN="$PWD/$bin" exec scripts/smoke.sh "$port"
fi

# The arcade helper (cabinets and in-world web pages) is found next to the binary and nowhere else.
# A checkout that was built before the helper was part of the build, or with cargo alone, has none:
# build it now. A machine that cannot (no WebKitGTK headers) still gets its window.
if [ -z "${PIXEL_WEBHOST:-}" ] && [ ! -x "${bin%/*}/pixel-webhost" ]; then
  echo "building the arcade helper first…" >&2
  (. scripts/lib-bundle.sh && install_webhost release >/dev/null) \
    || echo "warning: no arcade helper: a cabinet will say \"the web helper is not installed\"" >&2
fi
# The engine console games run on is downloaded, not committed (scripts/build-native.sh fetches it).
# A package has it under resources/; from a checkout the helper is told where it is.
if [ -z "${PIXEL_WEBHOST_EMULATORJS:-}" ] && [ ! -d "${bin%/*}/resources/emulatorjs" ] && [ -d target/tools/emulatorjs/data ]; then
  export PIXEL_WEBHOST_EMULATORJS="$PWD/target/tools/emulatorjs"
fi

# A release binary looks for its resource bundle (fonts, character parts, the audio and segmenter
# models, js-dos) next to itself, which is where a package puts it. Run from a checkout there is
# no such directory, so point it at the checkout's own copy unless the caller chose one.
if [ -z "${PIXEL_NATIVE_RESOURCES:-}" ] && [ ! -d "${bin%/*}/resources" ] && [ -d ../client/public/fonts ]; then
  export PIXEL_NATIVE_RESOURCES="$PWD/../client/public"
fi

exec "$bin" "${gl[@]}" "${rest[@]}"
