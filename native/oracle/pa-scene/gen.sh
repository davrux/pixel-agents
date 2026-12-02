#!/usr/bin/env bash
# Regenerate pa-scene's golden fixtures (crates/pa-scene/tests/fixtures/*.json) from the TypeScript
# original: OfficeScene's own methods are sliced out of its source and run against a fake `this`, the
# real Phaser 4.2.1 camera, the real shared modules and the recorded maps and catalog. Reads the
# repo, writes only under native/. Needs no server.
#   native/oracle/pa-scene/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
mkdir -p "$REPO/native/crates/pa-scene/tests/fixtures"
cd "$REPO/server"
exec node --import tsx "$HERE/gen.mts"
