#!/usr/bin/env bash
# Re-cuts assets/fonts/NotoColorEmoji.ttf (the emoji the kit's widgets, dialogs and tests draw)
# from the full font, with pa-text's subsetter pointed at this crate's sources and tests.
# Usage: subset-emoji.sh <path to the full NotoColorEmoji.ttf>
# Needs the python venv pa-text's script installs (native/target/tools/pyvenv, build-time download).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
crate="$(dirname "$here")"
src="${1:?usage: subset-emoji.sh <full NotoColorEmoji.ttf>}"
venv="$crate/../../target/tools/pyvenv"
if [ ! -x "$venv/bin/python" ]; then
  python3 -m venv "$venv"
  "$venv/bin/pip" install -q fonttools
fi
tmp="$(mktemp)"
"$venv/bin/python" -I "$crate/../pa-text/oracle/subset-emoji.py" "$crate" "$src" "$tmp"
chmod 644 "$tmp"
mv "$tmp" "$crate/assets/fonts/NotoColorEmoji.ttf"
