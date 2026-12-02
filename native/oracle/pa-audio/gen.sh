#!/usr/bin/env bash
# Regenerate the pa-audio golden buffers from the TypeScript original, in headless Chromium.
#
#   native/oracle/pa-audio/gen.sh            # synth buffers: sound.ts / raceSound.ts rendered offline
#   native/oracle/pa-audio/gen.sh dfn3       # DeepFilterNet3: df_bg.wasm under Node on the fixture input
#   native/oracle/pa-audio/gen.sh limiter    # the mic safety limiter: Chromium DynamicsCompressorNode on fixed inputs
#
# Needs playwright-core under native/target/tools/playwright (native/tools/fixtures.sh installs it)
# and a Chromium under ~/.cache/ms-playwright (or PA_CHROMIUM). It writes only below
# native/crates/pa-audio/fixtures; client/, server/ and shared/ are read. It never opens a window
# and never makes a sound (offline contexts, --mute-audio).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
what="${1:-synth}"
cd "$REPO/server"
case "$what" in
  synth) exec node --import tsx "$HERE/gen-synth.mts" ;;
  dfn3)  exec node --import tsx "$HERE/gen-dfn3.mts" ;;
  limiter) exec node --import tsx "$HERE/gen-limiter.mts" ;;
  *) echo "usage: gen.sh [synth|dfn3|limiter]" >&2; exit 2 ;;
esac
