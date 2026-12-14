#!/usr/bin/env bash
# Bakes every emoji into PNGs for the Rust client, drawn as the original client's browser draws them
# (rust/crates/pa-client/assets/emoji + pa-client-core/src/emoji_table.rs): the ones the chrome
# names, and all the others, because a channel name or a chat line holds whatever its author typed.
# Run again after a new emoji appears in rust/crates/**, or after the machine's colour emoji font
# gained characters; extra emoji can be given as arguments.
#   scripts/rust-emoji.sh [emoji ...]
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO/server"
exec node --import tsx "$REPO/rust/tools/ui-compare/emoji.mts" "$@"
