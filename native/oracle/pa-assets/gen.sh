#!/usr/bin/env bash
# Regenerates pa-assets' golden fixtures (crates/pa-assets/tests/fixtures/*.json) from the TypeScript
# original. Every function is sliced out of its own file and executed as written
# (native/tools/lib/extract.mts), so "ported exactly" is testable. Needs no server and no network.
#   cells.json         sheetCellFrame / sheetRowFrame (client/src/art/sheetStore.ts): the rect handed to
#                      atlasFromImage, the mirror flag, the seated shift, and the sheet's cols and rows
#   sheet_frame.json   sheetFrame (client/src/render/sprites.ts): a tileset cell's rect, margin and spacing
#   prefetch.json      the ids runLoadingPhase prefetches for each real map, and the ref images they need
# Reads the repo, writes only under native/.
#   native/oracle/pa-assets/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$HERE/gen.mts"
