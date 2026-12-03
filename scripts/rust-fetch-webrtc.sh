#!/usr/bin/env bash
# Fetch the prebuilt libwebrtc the desktop call engine (`pa-client --features calls`) links, ONCE
# and hash-pinned, and print the directory to hand the build as LK_CUSTOM_WEBRTC.
#
# Usage: scripts/rust-fetch-webrtc.sh [--verify] [triple]
#
#   scripts/rust-fetch-webrtc.sh                      # this machine's triple; prints the directory
#   scripts/rust-fetch-webrtc.sh --verify             # no network: fail unless it is in place
#   scripts/rust-fetch-webrtc.sh mac-x64-release      # another triple (linux-x64-release,
#                                                     #   mac-arm64-release, mac-x64-release,
#                                                     #   win-x64-release)
#
# Pins: rust/crates/pa-ui-comms/webrtc.lock (size + sha256 per triple; a mismatch deletes the
# download and fails). Output: rust/target/tools/webrtc/<tag without "webrtc-">/<triple>, e.g.
# rust/target/tools/webrtc/a545de4/linux-x64-release (about 0.7-2.4 GB unpacked, per platform).
#
# Why not let webrtc-sys download it: its build script fetches the same archive with no checksum
# into the build's OUT_DIR, i.e. once per target directory and profile, and from inside `cargo
# build`. This is fetched once, checked, and reused (and cacheable in CI); the build is then offline.
#
# Building with it, by hand:
#   LK_CUSTOM_WEBRTC="$(scripts/rust-fetch-webrtc.sh)" cargo build --release -p pa-client --features calls
# (on Linux webrtc-sys also needs clang++ >= 21 — the libc++ inside libwebrtc says so; CXX picks one.)
# scripts/rust-package.sh does all of this.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOCK="$ROOT/rust/crates/pa-ui-comms/webrtc.lock"
TOOLS="$ROOT/rust/target/tools/webrtc"

verify=0
case "${1:-}" in
  --verify) verify=1; shift ;;
  -h|--help) sed -n '2,/^set -e/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
esac

triple="${1:-}"
if [ -z "$triple" ]; then
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) triple=linux-x64-release ;;
    Darwin-arm64) triple=mac-arm64-release ;;
    Darwin-x86_64) triple=mac-x64-release ;;
    MINGW*-x86_64|MSYS*-x86_64|CYGWIN*-x86_64) triple=win-x64-release ;;
    *) echo "no prebuilt libwebrtc is pinned for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
  esac
fi

tag="$(awk '$1=="tag"{print $2}' "$LOCK")"
read -r size sha < <(awk -v t="$triple" '$1==t{print $2" "$3}' "$LOCK") || true
[ -n "${sha:-}" ] || { echo "$triple is not pinned in $LOCK" >&2; exit 1; }

dest="$TOOLS/${tag#webrtc-}/$triple"
in_place() { [ -f "$1/args.gn" ] && [ -d "$1/lib" ] && [ -d "$1/include" ]; }

if in_place "$dest"; then
  echo "$dest"; exit 0
fi
if [ "$verify" = 1 ]; then
  echo "libwebrtc ($triple) is not in place: run scripts/rust-fetch-webrtc.sh" >&2; exit 1
fi

sha256_of() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | awk '{print $1}'; else shasum -a 256 "$1" | awk '{print $1}'; fi
}
file_size() { wc -c < "$1" | tr -d ' '; }

mkdir -p "$TOOLS"
zip="$TOOLS/webrtc-$triple.zip"
url="https://github.com/livekit/rust-sdks/releases/download/$tag/webrtc-$triple.zip"
if [ ! -f "$zip" ] || [ "$(file_size "$zip")" != "$size" ]; then
  echo "downloading $url ($size bytes)" >&2
  curl -fsSL --retry 3 -o "$zip.part" "$url"
  mv "$zip.part" "$zip"
fi
got="$(sha256_of "$zip")"
if [ "$got" != "$sha" ]; then
  rm -f "$zip"
  echo "sha256 mismatch for $triple: got $got, pinned $sha; the download was deleted" >&2
  exit 1
fi

stage="$TOOLS/.unpack-$triple"
rm -rf "$stage"; mkdir -p "$stage"
unzip -q "$zip" -d "$stage"
inner="$stage/$triple"
[ -d "$inner" ] || inner="$stage"
in_place "$inner" || { rm -rf "$stage"; echo "the archive did not unpack into args.gn, lib/, include/" >&2; exit 1; }
rm -rf "$dest"; mkdir -p "$(dirname "$dest")"
mv "$inner" "$dest"
rm -rf "$stage" "$zip"
echo "libwebrtc $tag ($triple) unpacked" >&2
echo "$dest"
