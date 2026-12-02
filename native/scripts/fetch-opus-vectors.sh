#!/usr/bin/env bash
# Fetch the IETF Opus test vectors (RFC 6716 / RFC 8251) into native/target/tools/opus-testvectors, checking a pinned
# sha256 (a build-time download, not part of any cargo build). The pa-audio opus test compares the decoder's samples
# with the reference decodes there when they are present; the .bit streams themselves are committed under
# native/crates/pa-audio/fixtures/opus.
#
#   native/scripts/fetch-opus-vectors.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DEST="$(cd "$HERE/.." && pwd)/target/tools/opus-testvectors"
URL="https://opus-codec.org/static/testvectors/opus_testvectors-rfc8251.tar.gz"
SHA256="6b26a22f9ba87b2b836906a9bb7afec5f8e54d49553b1200382520ee6fedfa55"
mkdir -p "$DEST"
if [ ! -f "$DEST/x/opus_newvectors/testvector12.dec" ]; then
  curl -fsSL -o "$DEST/vectors.tar.gz" "$URL"
  echo "$SHA256  $DEST/vectors.tar.gz" | sha256sum -c -
  mkdir -p "$DEST/x"
  tar -xzf "$DEST/vectors.tar.gz" -C "$DEST/x"
fi
echo "$DEST/x/opus_newvectors"
