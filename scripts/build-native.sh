#!/usr/bin/env bash
# Build the native (Rust) desktop client, or check it, or package it. Everything lives in native/;
# this is the front door that the rest of the repository's scripts have (see scripts/push-zones.sh):
# what it runs underneath is the wrapper's business.
#
# Usage: scripts/build-native.sh [options]
#
#   scripts/build-native.sh                # release build  → native/target/release/pixel-agents-native
#   scripts/build-native.sh --check        # clippy -D warnings, the whole test suite, the TLS/GTK check
#   scripts/build-native.sh --package      # AppImage on Linux, .app + .dmg on macOS (native/target/package)
#   scripts/build-native.sh --no-calls     # without the LiveKit engine: no libwebrtc, no glib
#   scripts/build-native.sh --no-webhost   # without the arcade helper: no WebKitGTK headers needed
#
# Calls are part of the build (owner decision 2026-12-02, native/docs/OPEN.md OPEN-APP-7). The call
# engine links libwebrtc: about 150 MB of archive, fetched ONCE and hash-pinned by
# native/scripts/fetch-webrtc.sh, which this script runs first (it does nothing when the library is in
# place). On Linux libwebrtc pulls glib in.
#
#   --no-calls    build without the call engine. A call then connects to nothing and says so. Nothing
#                 is downloaded and the binary has no glib in it.
#   --calls       accepted and ignored: it is the default now.
#   --check       run the checks instead of only building
#   --package     build the package for this OS after the release build
#   --no-webhost  build without the arcade helper, and with --package leave it out of the package. An
#                 arcade cabinet or an in-world web page then says "the web helper is not installed".
#   --debug       a debug build instead of a release one
#
# The arcade helper is part of the build too (owner decision 2026-12-02): `pixel-webhost`, the separate
# process that shows arcade cabinets and in-world web pages. It is built from its own manifest
# (native/crates/pa-webhost) and put next to the client binary, where the client looks for it. On
# Linux it needs the WebKitGTK 4.1 development files at build time and WebKitGTK at run time; a
# machine without them builds with --no-webhost. The EmulatorJS engine the helper runs console games
# with is fetched once and hash-pinned by native/scripts/vendor-emulatorjs.sh (19 MB, a no-op when
# it is in place).
#
# The server and the Electron client are untouched by all of this; the native client talks to the
# unchanged server (PROTOCOL_VERSION is the contract).
set -e

self="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")" # --help reads this file after the cd below
cd "$(dirname "$0")/../native"

check=0 package=0 calls=1 debug=0 webhost=()
for a in "$@"; do
  case "$a" in
    --check) check=1 ;;
    --package) package=1 ;;
    --calls) calls=1 ;;
    --no-calls) calls=0 ;;
    --debug) debug=1 ;;
    --no-webhost) webhost=(--no-webhost) ;;
    -h|--help) sed -n '2,/^set -e/p' "$self" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option $a (see: scripts/build-native.sh --help)" >&2; exit 2 ;;
  esac
done

# What pa-app is built with. The default set is the manifest's; without calls it is that set minus
# `livekit`, named here because cargo cannot subtract a feature.
app=()
if [ "$calls" = 1 ]; then
  scripts/fetch-webrtc.sh
else
  app=(--no-default-features --features matrix,conference,voice,webhost)
  # The packaging scripts build with the same set.
  export PA_BUILD_FLAGS="${app[*]}"
fi

if [ "$check" = 1 ]; then
  scripts/check-tls.sh --selftest
  # With calls, glib is in the graph on purpose and only through libwebrtc (OPEN-APP-7); without them
  # the check is the strict one. Both are always run: the build that is not being made must not rot.
  scripts/check-tls.sh pa-app
  scripts/check-tls.sh --no-calls pa-app
  if [ "$calls" = 1 ]; then
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace --no-fail-fast
  else
    # Per package: in one workspace build cargo unifies features, and pa-app's defaults would switch
    # the engine back on for everything.
    cargo clippy -p pa-app --all-targets "${app[@]}" -- -D warnings
    cargo test -p pa-app --no-fail-fast "${app[@]}"
    cargo clippy --workspace --exclude pa-app --all-targets -- -D warnings
    cargo test --workspace --exclude pa-app --no-fail-fast
  fi
  exit 0
fi

if [ "$debug" = 1 ]; then
  profile=debug
  cargo build -p pa-app "${app[@]}"
else
  profile=release
  cargo build --release -p pa-app "${app[@]}"
fi

if [ "${#webhost[@]}" = 0 ]; then
  # In a subshell: lib-bundle.sh is written to be sourced and sets its own shell options.
  (. scripts/lib-bundle.sh && install_webhost "$profile" >/dev/null)
  scripts/vendor-emulatorjs.sh
fi

if [ "$package" = 1 ]; then
  case "$(uname -s)" in
    Linux) scripts/package-appimage.sh --no-build "${webhost[@]}" ;;
    Darwin) scripts/package-macos.sh --no-build ;;
    *) echo "no package is defined for $(uname -s)" >&2; exit 1 ;;
  esac
fi
