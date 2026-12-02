#!/usr/bin/env bash
# Regenerate native/crates/pa-webhost/fixtures/page.json from the real client/src/arcade/ArcadeUI.ts.
#
#   native/tools/gen-webhost.sh
#
# Needs no server and no window: ArcadeUI runs under Node against fakes (see gen-webhost.mts). Writes
# only below native/. server/, client/, assets/ are read.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$HERE/gen-webhost.mts" "$@"
