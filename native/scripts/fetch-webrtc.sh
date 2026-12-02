#!/usr/bin/env bash
# Fetches the prebuilt libwebrtc ONCE, hash-pinned, so that `cargo build` never downloads anything
# (ARCHITECTURE.md amendment A5, owner decision 3).
#
#   native/scripts/fetch-webrtc.sh [triple]        # default: this machine's
#   native/scripts/fetch-webrtc.sh --verify [triple]   # no network: only checks that it is in place
#
# The archive is `webrtc-<triple>.zip` of livekit's `webrtc-a545de4` release. Its sha256 is pinned in
# native/scripts/webrtc.lock; a mismatch deletes the download and fails. It is unpacked into
# native/target/tools/webrtc/<tag>-<triple>/ and `native/target/tools/webrtc/current` points at the
# unpacked `<triple>` directory, which is what `native/.cargo/config.toml` hands to the build as
# LK_CUSTOM_WEBRTC (relative to native/). Every target directory of the workspace shares that one copy
# (about 2.4 GB unpacked).
#
# After it has run, `CARGO_NET_OFFLINE=true cargo build -p pa-app` must succeed: no build script
# reaches the network because webrtc-sys-build finds the library through LK_CUSTOM_WEBRTC.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
LOCK="$HERE/webrtc.lock"
TOOLS="$NATIVE/target/tools/webrtc"

verify_only=0
if [ "${1:-}" = "--verify" ]; then verify_only=1; shift; fi

triple="${1:-}"
if [ -z "$triple" ]; then
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) triple=linux-x64-release ;;
    Darwin-arm64) triple=mac-arm64-release ;;
    Darwin-x86_64) triple=mac-x64-release ;;
    MINGW*|MSYS*|CYGWIN*) triple=win-x64-release ;;
    *) echo "no prebuilt libwebrtc is pinned for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
  esac
fi

tag="$(awk '$1=="tag"{print $2}' "$LOCK")"
read -r size sha < <(awk -v t="$triple" '$1==t{print $2" "$3}' "$LOCK")
[ -n "${sha:-}" ] || { echo "$triple is not in $LOCK" >&2; exit 1; }

dest="$TOOLS/$tag-$triple"
current="$TOOLS/current"

in_place() { [ -f "$1/args.gn" ] && [ -d "$1/lib" ] && [ -d "$1/include" ]; }

if in_place "$current"; then
  echo "libwebrtc is in place: $(readlink -f "$current")"
  [ "$verify_only" = 1 ] || exit 0
  exit 0
fi
if [ "$verify_only" = 1 ]; then
  echo "libwebrtc is NOT in place; run native/scripts/fetch-webrtc.sh" >&2
  exit 1
fi

mkdir -p "$TOOLS"
zip="$TOOLS/webrtc-$triple.zip"
url="https://github.com/livekit/rust-sdks/releases/download/$tag/webrtc-$triple.zip"

if [ ! -f "$zip" ] || [ "$(stat -c %s "$zip" 2>/dev/null || stat -f %z "$zip")" != "$size" ]; then
  echo "downloading $url ($size bytes)"
  curl -fL --retry 3 -o "$zip.part" "$url"
  mv "$zip.part" "$zip"
fi

if command -v sha256sum >/dev/null; then got="$(sha256sum "$zip" | awk '{print $1}')"; else got="$(shasum -a 256 "$zip" | awk '{print $1}')"; fi
if [ "$got" != "$sha" ]; then
  rm -f "$zip"
  echo "sha256 mismatch for $triple: got $got, pinned $sha; the download was deleted" >&2
  exit 1
fi
echo "sha256 ok"

rm -rf "$dest"; mkdir -p "$dest"
unzip -q "$zip" -d "$dest"
inner="$dest/$triple"
[ -d "$inner" ] || inner="$dest"
in_place "$inner" || { echo "the archive did not unpack into the expected layout (args.gn, lib/, include/)" >&2; exit 1; }
ln -sfn "$inner" "$current"
rm -f "$zip"
echo "libwebrtc unpacked: $inner  (current -> $inner)"
