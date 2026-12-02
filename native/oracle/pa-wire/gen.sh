#!/usr/bin/env bash
# Regenerates the pa-wire fixtures that live beside the crate (native/crates/pa-wire/tests/fixtures):
#   client-messages.json       what msgpackr writes for every client -> server message
#   name-binding-variant.json  the WIRE-49 variant schema, encoded and decoded by @colyseus/schema 5.0.19
#   ops.json                   ops the real server tree never emits today (REVERSE, TYPE_ID, collection replace...)
# Needs no server. Reads the repo, writes only under native/.
#   native/oracle/pa-wire/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
node --import tsx "$HERE/gen-name-binding.mts"
node --import tsx "$HERE/gen-client.mts"
node --import tsx "$HERE/gen-ops.mts"
