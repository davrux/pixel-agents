#!/usr/bin/env bash
# Regenerate pa-drawlist's golden fixtures (crates/pa-drawlist/tests/fixtures/*.json) from the TypeScript
# original. Reads the repo, writes only under native/. Needs no server.
#   native/oracle/pa-drawlist/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$HERE/gen.mts"
