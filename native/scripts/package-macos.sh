#!/usr/bin/env bash
# Builds the native client's macOS app bundle and disk image (D30; SHELL-50). RUNS ON macOS ONLY: it
# needs `codesign`, `hdiutil`, `iconutil` and `sips`. It has never been run (this repository's
# development machine is Linux): it is exercised by native/ci/macos.yml on the macOS runner and is
# UNVERIFIED until that job has run green (ARCHITECTURE.md section 10).
#
#   native/scripts/package-macos.sh [--no-build] [--arch arm64|x86_64]
#
# Produces native/target/package/Pixel Agents Native.app and
# native/target/package/pixel-agents-native-<version>-<arch>.dmg, ad-hoc signed (`codesign -s -`): an
# unsigned arm64 binary does not launch at all, and a Developer ID signature is an owner decision
# (nothing here has a certificate). No updater runs on macOS (SHELL-26: the OS refuses updates that
# are not signed), so there is no feed to publish to for this package.
#
# Layout: Contents/MacOS/{pixel-agents-native,pixel-webhost}, Contents/Resources/resources (HTTP-38),
# Contents/Info.plist with the two usage descriptions the OS needs in order to ask for the microphone
# and the camera at all (pa-shell MACOS_USAGE_DESCRIPTIONS).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib-bundle.sh
. "$HERE/lib-bundle.sh"

[ "$(uname -s)" = Darwin ] || { echo "package-macos.sh runs on macOS only" >&2; exit 1; }

build=1; arch="$(uname -m)"
while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) build=0 ;;
    --arch) arch="$2"; shift ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
  shift
done

version="$(native_version)"
name="Pixel Agents Native"
app="$NATIVE/target/package/$name.app"
dmg="$NATIVE/target/package/pixel-agents-native-$version-$arch.dmg"
rm -rf "$app" "$dmg"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

if [ "$build" = 1 ]; then
  # The default build links the call engine, so the prebuilt libwebrtc has to be in place (a no-op
  # once it is). PA_BUILD_FLAGS carries what `scripts/build-native.sh --no-calls` builds with.
  "$HERE/fetch-webrtc.sh"
  # shellcheck disable=SC2086
  (cd "$NATIVE" && cargo build --release -p pa-app ${PA_BUILD_FLAGS:-})
fi
cp "$NATIVE/target/release/pixel-agents-native" "$app/Contents/MacOS/"
cp "$(build_webhost release)" "$app/Contents/MacOS/pixel-webhost"
stage_resources "$app/Contents/Resources/resources"

# The icon: an .icns from the repository's 512-ish PNG.
iconset="$NATIVE/target/package/icon.iconset"
rm -rf "$iconset"; mkdir -p "$iconset"
for s in 16 32 64 128 256 512; do
  sips -z "$s" "$s" "$REPO/desktop/build/icon.png" --out "$iconset/icon_${s}x${s}.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/icon.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>org.pixelagents.native</string>
  <key>CFBundleName</key><string>$name</string>
  <key>CFBundleDisplayName</key><string>$name</string>
  <key>CFBundleExecutable</key><string>pixel-agents-native</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.social-networking</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Pixel Agents uses the microphone for voice chat and calls.</string>
  <key>NSCameraUsageDescription</key><string>Pixel Agents uses the camera when you turn it on in a call.</string>
</dict>
</plist>
PLIST

# Ad-hoc signature, helper first (a nested executable is signed before its container).
codesign --force -s - "$app/Contents/MacOS/pixel-webhost"
codesign --force -s - "$app/Contents/MacOS/pixel-agents-native"
codesign --force --deep -s - "$app"
codesign --verify --deep --strict "$app"

stage="$NATIVE/target/package/dmg-stage"
rm -rf "$stage"; mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -volname "$name" -srcfolder "$stage" -ov -format UDZO "$dmg"
rm -rf "$stage"
echo "built $app and $dmg"
echo "UNVERIFIED on a real Mac: run native/docs/MACOS-CHECKLIST.md once"
