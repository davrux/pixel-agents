#!/usr/bin/env bash
# Builds the native client's AppImage (D30; SHELL-50, SHELL-26).
#
#   native/scripts/package-appimage.sh [--no-build] [--no-webhost]
#
# Produces native/target/package/pixel-agents-native-<version>-x86_64.AppImage. The name is the native
# feed's asset name (updater.rs, ASSET_PREFIX), and it cannot collide with the Electron client's
# `pixel-agents-<version>-x86_64.AppImage` in one release.
#
# The AppDir holds: usr/bin/pixel-agents-native, usr/bin/pixel-webhost (built from its own manifest,
# A2), usr/bin/resources/ (HTTP-38) and libopus.so.0 (A6: the one native library the binary needs that
# a stock desktop may lack). It does NOT hold WebKitGTK: that cannot be bundled, so the arcade helper
# needs it on the host, and without it the cabinet says so (OPEN.md).
#
# It does NOT hold GLib either, although the call engine (in the default build since 2026-12-02,
# OPEN-APP-7) links libgio/libgobject/libglib: they come from the HOST, deliberately. AppRun puts
# usr/lib on LD_LIBRARY_PATH for the whole process tree, and pixel-webhost loads the host's WebKitGTK,
# which must get the host's GLib; a second, older GLib ahead of it on the path is the documented way
# to "undefined symbol: g_module_open_full". GLib has no symbol versions and what libwebrtc's portal
# capturer calls is GDBus of 2010, so any host GLib serves. A host WITHOUT GLib cannot start this
# binary at all; a desktop session with a portal or WebKitGTK always has one. The script fails if the
# packaged binary needs a library this machine cannot resolve, so a new dependency is noticed here.
#
# appimagetool 1.9.1 is downloaded once into native/target/tools and checked against a pinned sha256.
# `--no-webhost` skips the helper (a machine without WebKitGTK headers cannot build it); the result then
# says so, and is not what CI ships.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=lib-bundle.sh
. "$HERE/lib-bundle.sh"

build=1; webhost=1
for a in "$@"; do
  case "$a" in
    --no-build) build=0 ;;
    --no-webhost) webhost=0 ;;
    *) echo "unknown option $a" >&2; exit 2 ;;
  esac
done

TOOLS_URL="https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage"
TOOLS_SHA="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"
tool="$NATIVE/target/tools/appimagetool-1.9.1-x86_64.AppImage"
if [ ! -x "$tool" ]; then
  mkdir -p "$NATIVE/target/tools"
  curl -fL --retry 3 -o "$tool.part" "$TOOLS_URL"
  [ "$(sha256_of "$tool.part")" = "$TOOLS_SHA" ] || { rm -f "$tool.part"; echo "appimagetool: sha256 mismatch; deleted" >&2; exit 1; }
  chmod +x "$tool.part"; mv "$tool.part" "$tool"
fi

version="$(native_version)"
app="$NATIVE/target/package/AppDir"
out="$NATIVE/target/package/pixel-agents-native-$version-x86_64.AppImage"
rm -rf "$app"; mkdir -p "$app/usr/bin" "$app/usr/lib"

if [ "$build" = 1 ]; then
  # The default build links the call engine, so the prebuilt libwebrtc has to be in place (a no-op
  # once it is). PA_BUILD_FLAGS carries what `scripts/build-native.sh --no-calls` builds with.
  "$HERE/fetch-webrtc.sh"
  # shellcheck disable=SC2086
  (cd "$NATIVE" && cargo build --release -p pa-app ${PA_BUILD_FLAGS:-})
fi
cp "$NATIVE/target/release/pixel-agents-native" "$app/usr/bin/"
strip "$app/usr/bin/pixel-agents-native" 2>/dev/null || true

if [ "$webhost" = 1 ]; then
  cp "$(build_webhost release)" "$app/usr/bin/pixel-webhost"
else
  echo "WARNING: building WITHOUT pixel-webhost; arcade cabinets and iframe pages will open the system browser" >&2
fi

stage_resources "$app/usr/bin/resources"

# libopus.so.0 (opusic-sys links the system library on Linux, A6).
opus="$(ldconfig -p 2>/dev/null | awk '/libopus\.so\.0 /{print $NF}' | sed -n 1p || true)"
[ -n "$opus" ] && cp -L "$opus" "$app/usr/lib/libopus.so.0" || echo "WARNING: no libopus.so.0 found to bundle" >&2

# Everything else the binary links must resolve: from usr/lib (libopus) or from the host (GLib, see
# the header). A library that resolves nowhere here would be a package that starts on no machine.
missing="$(LD_LIBRARY_PATH="$app/usr/lib" ldd "$app/usr/bin/pixel-agents-native" 2>/dev/null | awk '/not found/{print $1}')"
[ -z "$missing" ] || { echo "FAIL: the packaged binary needs libraries that do not resolve: $missing" >&2; exit 1; }

cp "$REPO/desktop/build/icon.png" "$app/pixel-agents-native.png"
cat > "$app/org.pixelagents.native.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Pixel Agents (native)
Comment=Pixel Agents desktop client
Exec=pixel-agents-native
Icon=pixel-agents-native
Categories=Network;
StartupWMClass=org.pixelagents.native
DESKTOP
cat > "$app/AppRun" <<'APPRUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export LD_LIBRARY_PATH="$HERE/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export PIXEL_NATIVE_RESOURCES="$HERE/usr/bin/resources"
exec "$HERE/usr/bin/pixel-agents-native" "$@"
APPRUN
chmod +x "$app/AppRun"

# APPIMAGE_EXTRACT_AND_RUN: appimagetool is itself an AppImage and CI has no FUSE.
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$tool" "$app" "$out"
echo "built $out ($(du -h "$out" | cut -f1))"
if [ "$webhost" = 1 ]; then
  (cd "$NATIVE/target/package" && "$out" --appimage-extract usr/bin/pixel-webhost >/dev/null 2>&1 && test -x squashfs-root/usr/bin/pixel-webhost) \
    && echo "ok: the AppImage contains pixel-webhost" || { echo "FAIL: pixel-webhost is not in the AppImage" >&2; exit 1; }
  rm -rf "$NATIVE/target/package/squashfs-root"
fi
echo "smoke the package:  BIN=\"$out\" native/scripts/smoke.sh   (the AppImage passes --smoke through AppRun)"
