#!/usr/bin/env bash
# Fetches the self-hosted EmulatorJS engine ONCE, hash-pinned (owner decision 3), for the native
# arcade (ARCADE-26/27). The Electron client has no engine in its checkout either; this is the
# native counterpart of scripts/vendor-emulatorjs.mjs, pinned to a release instead of `stable`.
#
#   native/scripts/vendor-emulatorjs.sh            # download + verify + patch loader.js
#   native/scripts/vendor-emulatorjs.sh --verify   # no network: only checks the tree is in place
#   native/scripts/vendor-emulatorjs.sh --record   # (maintainers) rewrite emulatorjs.lock from upstream
#
# Output: native/target/tools/emulatorjs/ (what lib-bundle.sh copies to resources/emulatorjs, and what
# PIXEL_WEBHOST_EMULATORJS may point at). Every upstream file's sha256 is in emulatorjs.lock; a
# mismatch deletes the download and fails. The patch (loader.js loads emulator.min.js only once per
# page, because its top-level let/const cannot be re-declared on a second launch) is applied AFTER
# verification, so the lock pins upstream bytes, and its result is marked by a stamp file.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
LOCK="$HERE/emulatorjs.lock"
OUT="$NATIVE/target/tools/emulatorjs"
mode=fetch
case "${1:-}" in --verify) mode=verify ;; --record) mode=record ;; "") ;; *) echo "usage: $0 [--verify|--record]" >&2; exit 2 ;; esac

VERSION="4.2.3"
BASE="https://cdn.emulatorjs.org/$VERSION/data"
CORES="fceumm fbneo"
FILES="loader.js emulator.min.js emulator.min.css version.json
compression/extract7z.js compression/extractzip.js compression/libunrar.js compression/libunrar.wasm
localization/en-US.json"
for c in $CORES; do FILES="$FILES cores/$c-wasm.data cores/$c-legacy-wasm.data cores/reports/$c.json"; done

sha256_of() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | awk '{print $1}'; else shasum -a 256 "$1" | awk '{print $1}'; fi
}

if [ "$mode" = verify ]; then
  [ -f "$OUT/data/.patched" ] || { echo "EmulatorJS is not vendored: run native/scripts/vendor-emulatorjs.sh" >&2; exit 1; }
  for f in $FILES; do [ -s "$OUT/data/$f" ] || { echo "missing $f" >&2; exit 1; }; done
  echo "EmulatorJS $VERSION in place at $OUT"; exit 0
fi

mkdir -p "$OUT/data"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
[ "$mode" = record ] && { echo "version $VERSION" > "$tmp/lock"; }
for f in $FILES; do
  dest="$OUT/data/$f"
  mkdir -p "$(dirname "$dest")" "$tmp/$(dirname "$f")"
  if [ "$mode" = record ]; then
    curl -fsSL --retry 3 -o "$tmp/$f" "$BASE/$f"
    echo "$f $(sha256_of "$tmp/$f")" >> "$tmp/lock"; continue
  fi
  want="$(awk -v f="$f" '$1==f{print $2}' "$LOCK")"
  [ -n "$want" ] || { echo "$f is not in $LOCK" >&2; exit 1; }
  # A patched loader.js no longer matches its upstream hash: re-download it rather than trust it.
  if [ -s "$dest" ] && [ "$f" != loader.js ] && [ "$(sha256_of "$dest")" = "$want" ]; then continue; fi
  if [ "$f" = loader.js ] && [ -f "$OUT/data/.patched" ] && [ -s "$dest" ]; then continue; fi
  curl -fsSL --retry 3 -o "$tmp/$f" "$BASE/$f"
  [ "$(sha256_of "$tmp/$f")" = "$want" ] || { echo "sha256 mismatch for $f" >&2; exit 1; }
  mv "$tmp/$f" "$dest"
done
if [ "$mode" = record ]; then cp "$tmp/lock" "$LOCK"; echo "wrote $LOCK"; exit 0; fi

if [ ! -f "$OUT/data/.patched" ]; then
  perl -0pi -e 's/        await loadScript\("emulator\.min\.js"\);\n        await loadStyle\("emulator\.min\.css"\);/        if (typeof EmulatorJS === "undefined") {\n            await loadScript("emulator.min.js");\n            await loadStyle("emulator.min.css");\n        }/ or die "loader.js patch needle not found (upstream changed)\n"' "$OUT/data/loader.js"
  echo "$VERSION" > "$OUT/data/.patched"
fi
echo "EmulatorJS $VERSION vendored at $OUT"
