#!/usr/bin/env bash
# Re-records tests/fixtures/chromium.json (layout, dir=auto) and chromium-world.json plus
# tests/refs/chromium/*.png (head markers and map labels) from headless Chromium (Playwright,
# installed once under native/target/tools/playwright). Needs no network and writes nothing outside
# this crate.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
node "$here/capture.mjs"
node "$here/capture-world.mjs"
