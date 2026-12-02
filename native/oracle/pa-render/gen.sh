#!/usr/bin/env bash
# Regenerate pa-render's golden fixtures (crates/pa-render/tests/fixtures/*.json) from the TypeScript
# original and Phaser 4.2.1. Reads the repo, writes only under native/. Needs no server.
#   native/oracle/pa-render/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$HERE/gen.mts"
