#!/usr/bin/env bash
# Fetches the LiveKit SFU used by pa-conference's gate S3 into native/target/tools/livekit-server/.
#
#   native/crates/pa-conference/tools/fetch-livekit-server.sh
#
# Hash-pinned (Q16): the release archive is checked against the sha256 below before it is unpacked,
# and nothing is installed system-wide. Run once per version; every later test run is offline.
# The server is `livekit-server --dev` (key `devkey`, secret `secret`), a test double only: the
# client never talks to anything but the world server and the LiveKit URL its token names.
set -euo pipefail
VERSION="1.13.11"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  ASSET="livekit_${VERSION}_linux_amd64.tar.gz";  SHA="1e9ee90ca301e1842b2887fc77cb122759756a9c8aeb4334ee91de3325ec43fb" ;;
  *) echo "no pinned livekit-server archive for $(uname -s)-$(uname -m); add its sha256 here" >&2; exit 2 ;;
esac
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/../../.." && pwd)"
DEST="$NATIVE/target/tools/livekit-server/$VERSION"
if [[ -x "$DEST/livekit-server" ]]; then echo "$DEST/livekit-server"; exit 0; fi
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
curl -fsSL "https://github.com/livekit/livekit/releases/download/v${VERSION}/${ASSET}" -o "$TMP/$ASSET"
got="$(sha256sum "$TMP/$ASSET" | cut -d' ' -f1)"
if [[ "$got" != "$SHA" ]]; then echo "sha256 mismatch for $ASSET: $got (pinned $SHA)" >&2; exit 1; fi
mkdir -p "$DEST"
tar -xzf "$TMP/$ASSET" -C "$DEST" livekit-server
chmod +x "$DEST/livekit-server"
echo "$DEST/livekit-server"
