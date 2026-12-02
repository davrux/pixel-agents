#!/usr/bin/env bash
# Regenerates pa-editor's golden fixtures (crates/pa-editor/tests/fixtures/*.json) from the TypeScript
# original. Every function is sliced out of client/src/editor/CharacterEditor.ts (and its neighbours) and
# executed as written (native/tools/lib/extract.mts); the canvas-dependent parts (the sheet encoder and
# the nearest-neighbour cell scaling) run in headless Chromium when one is installed.
#   editor_spec.json        deriveSpecTracks / specSlots / frameLabelFor / poseFrames / previewFrameMs
#   editor_ops.json         scripted edit sessions: load, resize, tracks, left row, pet config, copy, paste,
#                           save (header + sheet), export, import character; a state snapshot after each step
#   sheet_cells.json        sheetCellPixels / sheetTemplate over 1..4 row sheets
#   pixel_selection.json    rectFromCorners / copyRegion / pasteRegion
#   avatar_compose.json     composeAvatar for every skin x hair x outfit, hashed (+ a few in full)
#   sheet_encode.json       encodeSheetPng geometry and decoded pixels (Chromium)
#   import_cell.json        importCell's drawImage scaling (Chromium)
# Reads the repo, writes only under native/.
#   native/oracle/pa-editor/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$HERE/gen.mts"
