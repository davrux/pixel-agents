#!/usr/bin/env bash
# Regenerates pa-media's recorded fixtures from the unchanged TypeScript original.
#
#   native/crates/pa-media/tools/fixtures.sh gif        # GIF corpus  -> tests/fixtures/gif.json
#   native/crates/pa-media/tools/fixtures.sh png        # Chromium PNG oracle -> tests/fixtures/png_oracle.json
#   native/crates/pa-media/tools/fixtures.sh tv         # real packTvPicture in Chromium -> tests/fixtures/tv_pack.json
#   native/crates/pa-media/tools/fixtures.sh segment    # MediaPipe WASM masks -> tests/fixtures/segment/
#   native/crates/pa-media/tools/fixtures.sh            # all
#
# The generators are TypeScript run through the server's tsx (so the repo's own modules are
# imported, never re-implemented). Browser stages need headless Chromium and playwright-core 1.63.0
# under native/target/tools/playwright (installed by native/tools/fixtures.sh). Nothing here talks
# to a server; only files below native/ are written.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../../.." && pwd)"
stage="${1:-all}"
run() { (cd "$REPO/server" && node --import tsx "$HERE/$1.mts"); }
[[ "$stage" == all || "$stage" == gif ]] && run gen-gif-fixtures
[[ "$stage" == all || "$stage" == png ]] && run oracle-png
[[ "$stage" == all || "$stage" == tv ]] && run oracle-tv
[[ "$stage" == all || "$stage" == segment ]] && run oracle-segment
exit 0
