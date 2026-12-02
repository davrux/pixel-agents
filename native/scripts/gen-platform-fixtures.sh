#!/usr/bin/env bash
# Regenerate native/fixtures/platform from the TypeScript original (desktop/src: accelerator.ts, tray.ts, main.ts,
# timetracking/settings.ts) and node:crypto for the os_crypt vectors. No server is started; nothing outside native/ is written.
#
#   native/scripts/gen-platform-fixtures.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"
cd "$REPO/server"
node --import tsx "$NATIVE/tools/gen-platform.mts"
