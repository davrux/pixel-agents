#!/usr/bin/env bash
# Regenerate pa-motion's golden fixtures (crates/pa-motion/tests/fixtures/*.json) from the TypeScript
# original and Phaser 4.2.1: BaseCamera/Camera/TimeStep are loaded from node_modules, OfficeScene's
# update loop is sliced from its own source. Reads the repo, writes only under native/. Needs no server.
#   native/oracle/pa-motion/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$HERE/gen.mts"
