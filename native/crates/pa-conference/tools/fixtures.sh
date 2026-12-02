#!/usr/bin/env bash
# Regenerates pa-conference's recorded fixtures from the unchanged TypeScript original.
#
#   native/crates/pa-conference/tools/fixtures.sh            # the oracle: tests/fixtures/oracle.json
#   native/crates/pa-conference/tools/fixtures.sh composite  # the compositor and the generated backgrounds
#                                                            #   (headless Chromium): tests/fixtures/composite/
#   native/crates/pa-conference/tools/fixtures.sh all
#
# The generators are TypeScript run through the server's tsx, importing the repo's own modules
# (LiveKitConference, videoFilters, livekit-client's publishUtils, @livekit/track-processors) and
# never re-implementing them. The composite stage needs headless Chromium and playwright-core under
# native/target/tools/playwright (see native/tools/fixtures.sh). Nothing talks to a server; only
# files below native/crates/pa-conference are written.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../../.." && pwd)"
stage="${1:-oracle}"
run() { (cd "$REPO/server" && node --import tsx "$HERE/$1.mts"); }
[[ "$stage" == oracle || "$stage" == all ]] && run oracle
[[ "$stage" == composite || "$stage" == all ]] && run oracle-composite
exit 0
