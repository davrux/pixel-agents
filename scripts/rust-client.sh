#!/usr/bin/env bash
# Run the native Bevy client against a Rust server (scripts/rust-server.sh).
#
# Usage: scripts/rust-client.sh [--release] [--calls] [--build] [--no-arcade-host] [cargo args…]
#
#   --release         a release build (target/release) instead of a debug one
#   --calls           with the video-call engine and the camera (LiveKit + nokhwa; the packages
#                     always have both). Fetches the pinned libwebrtc once and, on Linux, needs
#                     clang++ 21 or newer (scripts/lib/rust-calls.sh); without it a meeting area
#                     says calls are not available in this build
#   --build           build the client, the arcade helper and the EmulatorJS engine, and stop
#   --no-arcade-host  neither build nor look for the arcade helper (a machine without WebKitGTK)
#
# The window opens on the boot screen: pick the server, then sign in (password, two-factor code,
# or "Sign in with <provider>" in the system browser). The server, the bearer and the last zone
# are remembered in ~/.config/pixel-agents-rs/session.json (0600; PIXEL_RS_CONFIG_DIR moves it),
# so the next start goes straight into the world. Settings → Change server / Log out forget them.
#
# The arcade helper (`pixel-arcade-host`, the web view arcade cabinets run in) is a separate
# program from its own workspace (rust/crates/pa-ui-arcade/webhost: WebKitGTK must never enter the
# client's lock). The client looks for it next to its own binary, so it is built into the same
# target directory, which puts it exactly there; a missing one is built before the client starts.
# On Linux it needs the WebKitGTK 4.1 development files — without them this says which package,
# and the client starts anyway: a cabinet then opens in the system browser. PIXEL_RS_ARCADE_HOST
# names a helper elsewhere. The EmulatorJS engine console games run on is fetched once and
# hash-pinned by scripts/rust-vendor-emulatorjs.sh and handed over as PIXEL_RS_ARCADE_ENGINE_DIR.
#
# Development shortcuts: PIXEL_RS_URL picks the server; PIXEL_RS_USER + PIXEL_RS_PASSWORD (plus
# PIXEL_RS_TOTP when two-factor is on) or PIXEL_RS_TOKEN sign in without the screen.
# Probes: PIXEL_RS_SCREENSHOT=<file.png> saves a frame and quits, PIXEL_RS_AUTOWALK=<col>,<row>
# sends one walk request, PIXEL_RS_PROBE='<s>:<step> <arg>;…' scripts a run (see
# rust/crates/pa-client/src/probe.rs).
set -e
self="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")" # --help reads this file after the cd below
cd "$(dirname "$0")/../rust"
export PATH="$HOME/.cargo/bin:$PATH"

profile=debug build_only=0 host=1 calls=0 args=()
for a in "$@"; do
  case "$a" in
    --release) profile=release; args+=(--release) ;;
    --build) build_only=1 ;;
    --calls) calls=1 ;;
    --no-arcade-host) host=0 ;;
    -h|--help) sed -n '2,/^set -e/p' "$self" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) args+=("$a") ;;
  esac
done

# What the helper needs before it can be built, said in words instead of a page of pkg-config
# errors from a build script. Linux only: macOS and Windows use the system web view.
arcade_host_prerequisites() {
  [ "$(uname -s)" = Linux ] || return 0
  if ! command -v pkg-config >/dev/null || ! pkg-config --exists webkit2gtk-4.1; then
    echo "the arcade helper (pixel-arcade-host) needs the WebKitGTK 4.1 development files (pkg-config: webkit2gtk-4.1)." >&2
    echo "install them (Debian/Ubuntu: libwebkit2gtk-4.1-dev, Fedora: webkit2gtk4.1-devel, Arch: webkit2gtk-4.1)," >&2
    echo "or leave the helper out: --no-arcade-host" >&2
    return 1
  fi
}

# Built from its own manifest and lock into THIS target directory, so the binary lands next to
# pa-client's (target/<profile>/pixel-arcade-host), the one place the client looks.
build_arcade_host() {
  local flag=()
  [ "$profile" = release ] && flag=(--release)
  arcade_host_prerequisites || return 1
  echo "building the arcade helper (pixel-arcade-host)…" >&2
  cargo build --manifest-path crates/pa-ui-arcade/webhost/Cargo.toml --target-dir target --locked "${flag[@]}"
}

if [ "$host" = 1 ] && [ -z "${PIXEL_RS_ARCADE_HOST:-}" ] \
  && { [ "$build_only" = 1 ] || [ ! -x "target/$profile/pixel-arcade-host" ]; }; then
  build_arcade_host \
    || echo "warning: no arcade helper: an arcade cabinet will open in the system browser instead" >&2
fi

# The engine is downloaded, not committed; a failed download (offline) is not a reason to stay
# closed: the client then fetches the engine from the server.
if ! ../scripts/rust-vendor-emulatorjs.sh --verify >/dev/null 2>&1; then
  ../scripts/rust-vendor-emulatorjs.sh \
    || echo "warning: EmulatorJS not vendored: the arcade fetches it from the server's /emulatorjs/" >&2
fi
if [ -z "${PIXEL_RS_ARCADE_ENGINE_DIR:-}" ] && [ -f target/tools/arcade-engine/emulatorjs/data/.patched ]; then
  export PIXEL_RS_ARCADE_ENGINE_DIR="$PWD/target/tools/arcade-engine"
fi

if [ "$calls" = 1 ]; then
  case "$(uname -s)" in Linux) os=linux ;; Darwin) os=macos ;; *) os=windows ;; esac
  # shellcheck source=lib/rust-calls.sh
  . ../scripts/lib/rust-calls.sh
  rust_calls_env "$os" || exit 1
  # `camera` implies `calls`: a call without the camera is audio and screen only.
  args+=(--features camera)
fi

if [ "$build_only" = 1 ]; then
  exec cargo build -p pa-client "${args[@]}"
fi
exec cargo run -p pa-client "${args[@]}"
