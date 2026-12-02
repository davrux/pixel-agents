#!/usr/bin/env bash
# Regenerates the pa-admin fixtures that live beside the crate (native/crates/pa-admin/tests/fixtures):
#   admin_lint.json   checkQuotes (client/src/admin/main.ts), the quotes lint, executed as written
# The function is sliced out of its TypeScript file (native/tools/lib/extract.mts), so "ported exactly" is
# testable and regenerating after a change is one command. Needs no server and no network.
#   native/oracle/pa-admin/gen.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO/server"
node --import tsx "$HERE/gen.mts"
