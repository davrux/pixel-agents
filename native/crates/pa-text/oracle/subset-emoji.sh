#!/usr/bin/env bash
# Re-cuts tests/fonts/NotoColorEmoji.ttf from the full font (see subset-emoji.py).
# Usage: subset-emoji.sh <path to the full NotoColorEmoji.ttf>
# Needs python3 with fontTools; one is installed under native/target/tools/pyvenv on first run
# (a build-time download, like Playwright, and never part of a normal build or test).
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
"$venv/bin/python" -I "$here/subset-emoji.py" "$crate" "$src" "$tmp"
chmod 644 "$tmp"
mv "$tmp" "$crate/tests/fonts/NotoColorEmoji.ttf"
