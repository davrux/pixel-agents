#!/usr/bin/env bash
# Regenerates the pa-mumble golden fixtures (native/crates/pa-mumble/tests/fixtures) from the
# TypeScript original: varint, protocol codec, the real MumbleSession against a scripted TLS server,
# the jitter ring, the meter and gate, the talking indicator, opus durations, settings, the mic-gain
# lift. Every function is imported or sliced out of its TypeScript file and executed as written
# (native/tools/lib/extract.mts). Needs `openssl` (a throwaway self-signed certificate for the TLS
# server on 127.0.0.1) and no network. Writes only under native/.
#   native/oracle/pa-mumble/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
node --import tsx "$HERE/gen.mts"
