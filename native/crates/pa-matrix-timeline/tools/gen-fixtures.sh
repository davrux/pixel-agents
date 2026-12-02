#!/usr/bin/env bash
# Regenerate tests/fixtures/*.json and src/emoji_data.rs of pa-matrix-timeline from the unchanged TypeScript client
# (markdown.ts, mentions.ts, richHtml.ts, timeline.ts, emojiData.ts executed from source; jsdom stands in for DOMParser).
# Writes only inside this crate.
#
#   PA_JSDOM=/path/to/node_modules/jsdom native/crates/pa-matrix-timeline/tools/gen-fixtures.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE="$(cd "$HERE/.." && pwd)"
REPO="$(cd "$CRATE/../../.." && pwd)"
cd "$REPO/server"
node --import tsx "$HERE/gen-fixtures.mts"
rustfmt --edition 2024 "$CRATE/src/emoji_data.rs"
