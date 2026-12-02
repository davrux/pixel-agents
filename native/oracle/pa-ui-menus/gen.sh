#!/usr/bin/env bash
# Regenerate pa-ui-menus's golden fixtures (crates/pa-ui-menus/tests/fixtures/ui-menus.json) from
# the TypeScript original: OfficeScene.renderHelpPanel itself is sliced out of its source and run
# against a fake panel body, and the sections it writes are parsed back out of the HTML it made.
# Reads the repo, writes only under native/. Needs no server.
#   native/oracle/pa-ui-menus/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
mkdir -p "$REPO/native/crates/pa-ui-menus/tests/fixtures"
cd "$REPO/server"
TZ=UTC exec node --import tsx "$HERE/gen.mts"
