#!/usr/bin/env bash
# Bakes the colour emoji the original client's chrome shows into PNGs for the Rust client
# (rust/crates/pa-client/assets/emoji + pa-client-core/src/emoji_table.rs). Run again after a new
# emoji appears in rust/crates/**; extra emoji can be given as arguments.
#   scripts/rust-emoji.sh [emoji ...]
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$REPO/rust/tools/ui-compare/emoji.mts" "$@"
