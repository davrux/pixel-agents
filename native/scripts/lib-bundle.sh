#!/usr/bin/env bash
# Shared by package-appimage.sh and package-macos.sh: what goes next to the binary (HTTP-38) and the
# helper process (amendment A2). Sourced, not run.
#
#   stage_resources <dest-dir>      copies the client-bundle resources the native client needs
#   build_webhost <release|debug>   builds pixel-webhost from ITS OWN manifest and prints the path
#
# Resources come from the repository's `client/public` (read-only reference): the pixel font, the
# character-generator part sheets, the DeepFilterNet3 model archive, the selfie segmenter model, the
# sounds and js-dos. The DeepFilter wasm/glue and MediaPipe wasm are browser-only and not copied: the
# native client runs those models through tract (D21, D22).

set -euo pipefail
_LB_HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$_LB_HERE/.." && pwd)"
REPO="$(cd "$NATIVE/.." && pwd)"

stage_resources() {
  local dest="$1" src="$REPO/client/public"
  [ -d "$src/fonts" ] || { echo "client/public is missing; run from a full checkout" >&2; return 1; }
  mkdir -p "$dest/fonts" "$dest/charparts" "$dest/deepfilter" "$dest/mediapipe" "$dest/sounds" "$dest/jsdos"
  cp "$src"/fonts/*.ttf "$dest/fonts/"
  cp "$src"/charparts/*.png "$dest/charparts/"
  cp "$src/deepfilter/DeepFilterNet3_onnx.tar.gz" "$src"/deepfilter/LICENSE-* "$dest/deepfilter/"
  cp "$src/mediapipe/selfie_segmenter.tflite" "$dest/mediapipe/"
  cp "$src"/sounds/*.ogg "$dest/sounds/" 2>/dev/null || true
  # js-dos without its arcade bundles (those come from the server at runtime, as in the Electron package).
  cp "$src"/jsdos/js-dos.js "$src"/jsdos/js-dos.css "$dest/jsdos/"
  [ -d "$src/jsdos/emulators" ] && cp -r "$src/jsdos/emulators" "$dest/jsdos/"
  # EmulatorJS data (HTTP-38's seventh class): the checkout carries none, so the hash-pinned copy
  # from vendor-emulatorjs.sh (native/target/tools/emulatorjs) is bundled; without either, nova.nes
  # and the FBNeo titles show "failed to load" (DEV-APP-20), so say so loudly.
  local ejs="$NATIVE/target/tools/emulatorjs"
  if [ -d "$src/emulatorjs" ]; then
    cp -r "$src/emulatorjs" "$dest/emulatorjs"
  elif "$_LB_HERE/vendor-emulatorjs.sh" --verify >/dev/null 2>&1; then
    mkdir -p "$dest/emulatorjs" && cp -r "$ejs/data" "$dest/emulatorjs/"
  else
    echo "warning: EmulatorJS is not vendored (run native/scripts/vendor-emulatorjs.sh); EmulatorJS games will not start" >&2
  fi
  return 0
}

build_webhost() {
  local profile="${1:-release}" flag=""
  [ "$profile" = release ] && flag="--release"
  # Its own manifest, its own lock, its own target dir (A2): wry's GTK tree never meets the main lock.
  (cd "$NATIVE/crates/pa-webhost" && cargo build $flag --locked >&2)
  echo "$NATIVE/crates/pa-webhost/target/$profile/pixel-webhost"
}

# Prints the version of the main crate.
native_version() {
  awk -F'"' '/^version/{print $2; exit}' "$NATIVE/Cargo.toml"
}

# sha256 of a file, portable between Linux and macOS.
sha256_of() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | awk '{print $1}'; else shasum -a 256 "$1" | awk '{print $1}'; fi
}
