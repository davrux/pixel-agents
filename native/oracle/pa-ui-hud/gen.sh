#!/usr/bin/env bash
# Regenerate pa-ui-hud's golden fixtures (crates/pa-ui-hud/tests/fixtures/ui.json) from the
# TypeScript original: chatUI.ts's own `linkify`, `fmtTime`, `navHistory`, `pushHistory`,
# `autocomplete` and `allCommands` are sliced out of its source and run against a fake `this`, and
# the REAL `RaceHud` class of raceHud.ts runs against a fake DOM. Reads the repo, writes only under
# native/. Needs no server.
#   native/oracle/pa-ui-hud/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
mkdir -p "$REPO/native/crates/pa-ui-hud/tests/fixtures"
cd "$REPO/server"
TZ=UTC exec node --import tsx "$HERE/gen.mts"
