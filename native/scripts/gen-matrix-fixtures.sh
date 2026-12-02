#!/usr/bin/env bash
# Regenerate native/fixtures/matrix and the unhomoglyph table of pa-matrix-model from the unchanged TypeScript client
# and the real matrix-js-sdk 42.2 (client/src/matrix/store.ts and media.ts executed from source over recorded /sync
# bodies and a fake fetch; no server and no network are involved). Writes only below native/.
#
#   native/scripts/gen-matrix-fixtures.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
mkdir -p "$NATIVE/crates/pa-matrix-model/src/compat"
node "$NATIVE/tools/gen-matrix-unhomoglyph.mjs"
# The generator writes the table unformatted; the committed file is rustfmt's output, so regenerating
# must not dirty the tree or fail `cargo fmt --check`.
rustfmt --edition 2024 --config-path "$NATIVE" "$NATIVE/crates/pa-matrix-model/src/compat/unhomoglyph_data.rs"
cd "$REPO/server"
node --import tsx "$NATIVE/tools/gen-matrix.mts"
