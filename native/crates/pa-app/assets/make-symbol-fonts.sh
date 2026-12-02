#!/usr/bin/env bash
# Re-cuts fonts/NotoSansSymbols-Text.ttf and fonts/NotoSansSymbols2-Text.ttf from src-fonts/ (the
# unmodified OFL sources) without the emoji-by-default code points. Needs the python venv pa-text's
# script installs (native/target/tools/pyvenv, build-time download).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
venv="$here/../../../target/tools/pyvenv"
if [ ! -x "$venv/bin/python" ]; then
  python3 -m venv "$venv"
  "$venv/bin/pip" install -q fonttools
fi
"$venv/bin/python" -I "$here/make-symbol-fonts.py" "$here/src-fonts" "$here/fonts/NotoColorEmoji.ttf" "$here/fonts"
