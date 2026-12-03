#!/usr/bin/env bash
# Fetch the EmulatorJS engine the desktop arcade runs console games with, ONCE and hash-pinned.
#
# Usage: scripts/rust-vendor-emulatorjs.sh            # download + verify + patch (a no-op when in place)
#        scripts/rust-vendor-emulatorjs.sh --verify   # no network: only check the tree is in place
#
# Output: rust/target/tools/arcade-engine/emulatorjs/data, which scripts/rust-client.sh hands the
# client as PIXEL_RS_ARCADE_ENGINE_DIR (a package puts the same tree in `arcade-engine/` next to
# the binary). The version and every file's sha256 are pinned in
# rust/crates/pa-ui-arcade/emulatorjs.lock — the same pins as native/scripts/emulatorjs.lock, kept
# as the port's own copy because the port may not depend on native/; a mismatch deletes the
# download and fails. The one patch (loader.js loads emulator.min.js only once per page: its
# top-level let/const cannot be declared a second time on a second launch) is applied AFTER the
# check, so the lock pins upstream bytes, and a stamp file marks the result.
#
# Without it the desktop arcade still works: the client fetches the engine from the server's
# /emulatorjs/ (client/public, vendored there by scripts/vendor-emulatorjs.mjs).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOCK="$ROOT/rust/crates/pa-ui-arcade/emulatorjs.lock"
OUT="$ROOT/rust/target/tools/arcade-engine/emulatorjs"
mode=fetch
case "${1:-}" in
  --verify) mode=verify ;;
  "") ;;
  -h|--help) sed -n '2,/^set -e/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
  *) echo "usage: $0 [--verify]" >&2; exit 2 ;;
esac

VERSION="$(awk '$1=="version"{print $2; exit}' "$LOCK")"
[ -n "$VERSION" ] || { echo "no version line in $LOCK" >&2; exit 1; }
BASE="https://cdn.emulatorjs.org/$VERSION/data"
FILES="$(awk '$1!="version"{print $1}' "$LOCK")"

sha256_of() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | awk '{print $1}'; else shasum -a 256 "$1" | awk '{print $1}'; fi
}

if [ "$mode" = verify ]; then
  [ -f "$OUT/data/.patched" ] || { echo "EmulatorJS is not vendored: run scripts/rust-vendor-emulatorjs.sh" >&2; exit 1; }
  for f in $FILES; do [ -s "$OUT/data/$f" ] || { echo "missing $f" >&2; exit 1; }; done
  echo "EmulatorJS $VERSION in place at $OUT"; exit 0
fi

mkdir -p "$OUT/data"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
for f in $FILES; do
  dest="$OUT/data/$f"
  want="$(awk -v f="$f" '$1==f{print $2}' "$LOCK")"
  # A patched loader.js no longer matches its upstream hash: the stamp says it was checked.
  if [ "$f" = loader.js ] && [ -f "$OUT/data/.patched" ] && [ -s "$dest" ]; then continue; fi
  if [ "$f" != loader.js ] && [ -s "$dest" ] && [ "$(sha256_of "$dest")" = "$want" ]; then continue; fi
  mkdir -p "$(dirname "$dest")" "$tmp/$(dirname "$f")"
  curl -fsSL --retry 3 -o "$tmp/$f" "$BASE/$f"
  [ "$(sha256_of "$tmp/$f")" = "$want" ] || { echo "sha256 mismatch for $f" >&2; exit 1; }
  mv "$tmp/$f" "$dest"
done

if [ ! -f "$OUT/data/.patched" ]; then
  perl -0pi -e 's/        await loadScript\("emulator\.min\.js"\);\n        await loadStyle\("emulator\.min\.css"\);/        if (typeof EmulatorJS === "undefined") {\n            await loadScript("emulator.min.js");\n            await loadStyle("emulator.min.css");\n        }/ or die "loader.js patch needle not found (upstream changed)\n"' "$OUT/data/loader.js"
  echo "$VERSION" > "$OUT/data/.patched"
fi
echo "EmulatorJS $VERSION vendored at $OUT"
