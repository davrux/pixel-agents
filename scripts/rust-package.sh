#!/usr/bin/env bash
# Build the release package of the Rust desktop client (pa-client) for THIS operating system.
#
# Usage: scripts/rust-package.sh [--version <v>] [--no-calls] [--no-arcade-host]
#
#   scripts/rust-package.sh                      # this OS's package, version from rust/Cargo.toml
#   scripts/rust-package.sh --version 1.2.3      # stamped (the file name and the app's own version)
#   scripts/rust-package.sh --no-calls           # without the LiveKit call engine (no libwebrtc, no
#                                                #   clang 21 on Linux): a call then shows a notice
#   scripts/rust-package.sh --no-arcade-host     # without the arcade web view: a cabinet opens in
#                                                #   the system browser instead
#
# Output, in rust/target/package/:
#
#   Linux    pixel-agents-rs-<v>-linux-x86_64.AppImage
#   Windows  pixel-agents-rs-<v>-windows-x64.zip       (run from Git Bash)
#   macOS    pixel-agents-rs-<v>-macos-<arm64|x64>.dmg  (the runner's own architecture)
#
# The names cannot collide with the Electron packages (`pixel-agents-<v>-…`) in one release.
# .github/workflows/rust-desktop.yml runs this on each OS and publishes the files.
#
# What a package holds, beside the client binary (`pixel-agents-rs`):
#   * `pixel-arcade-host` — the arcade's web view (rust/crates/pa-ui-arcade/webhost, its own
#     workspace: WebKitGTK on Linux, WebView2 on Windows, WKWebView on macOS), next to the binary,
#     which is where the client looks (pa-ui-arcade `helper_path`). On Linux it needs the WebKitGTK
#     4.1 development files to build and WebKitGTK on the user's machine to run (it cannot be
#     bundled). Without the -dev files a local run leaves it out and says so; under CI (CI=true)
#     that is an error, because CI ships the package.
#   * `arcade-engine/emulatorjs/` — the hash-pinned EmulatorJS (scripts/rust-vendor-emulatorjs.sh)
#     next to the binary; in the macOS bundle Contents/Resources/arcade-engine, since codesign
#     treats everything in Contents/MacOS as code (pa-ui-arcade `packaged_engine_dirs`).
#   * Linux: libopus.so.0 in the AppImage's usr/lib (the one library a stock desktop may lack).
#     GLib (linked by the call engine by SONAME) and WebKitGTK come from the host on purpose.
#
# The call engine (`--features calls`, the default here) links the prebuilt libwebrtc, fetched
# once and hash-pinned by scripts/rust-fetch-webrtc.sh and handed over as LK_CUSTOM_WEBRTC. On Linux
# webrtc-sys compiles its bridge with clang++ >= 21 (libwebrtc's own libc++ refuses older ones): CXX
# if set, else clang++-2x or a clang++ that is new enough. Windows builds it with MSVC and a static
# CRT (libwebrtc's is static, and it spares the user the VC++ redistributable); macOS with Xcode's
# clang.
#
# Signing: none. The AppImage and the zip are unsigned, the macOS app is ad-hoc signed (an unsigned
# arm64 binary does not start at all) and not notarized, like the Electron packages. There is no
# self-updater: a client that meets a server with another protocol links the release page.
#
# Environment: CARGO_BUILD_JOBS limits cargo's parallelism (cargo's own variable).
set -euo pipefail
self="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUST="$ROOT/rust"
export PATH="$HOME/.cargo/bin:$PATH"

version="" calls=1 host=1
while [ $# -gt 0 ]; do
  case "$1" in
    --version) version="${2:?--version needs a value}"; shift ;;
    --no-calls) calls=0 ;;
    --no-arcade-host) host=0 ;;
    -h|--help) sed -n '2,/^set -e/p' "$self" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option $1 (see: scripts/rust-package.sh --help)" >&2; exit 2 ;;
  esac
  shift
done
[ -n "$version" ] || version="$(awk -F'"' '/^version *=/{print $2; exit}' "$RUST/Cargo.toml")"
case "$version" in *[!A-Za-z0-9._+-]*|"") echo "not a usable version: '$version'" >&2; exit 2 ;; esac

case "$(uname -s)" in
  Linux) os=linux; arch=x86_64; exe=""; [ "$(uname -m)" = x86_64 ] || { echo "only x86_64 Linux is packaged" >&2; exit 1; } ;;
  Darwin) os=macos; exe=""; case "$(uname -m)" in arm64) arch=arm64 ;; x86_64) arch=x64 ;; *) echo "unknown Mac $(uname -m)" >&2; exit 1 ;; esac ;;
  MINGW*|MSYS*|CYGWIN*) os=windows; arch=x64; exe=".exe" ;;
  *) echo "no package is defined for $(uname -s)" >&2; exit 1 ;;
esac
in_ci() { [ "${CI:-}" = true ]; }
step() { echo; echo "==> $*"; }
# A path for a native (non-MSYS) program: Windows tools do not read /c/… paths.
native_path() { if [ "$os" = windows ]; then cygpath -m "$1"; else printf '%s' "$1"; fi; }

PKG="$RUST/target/package"
mkdir -p "$PKG"
name="pixel-agents-rs-$version-$os-$arch"
export PIXEL_RS_VERSION="$version" # the client's BUILD_VERSION (pa-client-core app.rs)

# ------------------------------------------------------------------------------------------------
step "pa-client $version for $os-$arch (calls: $calls, arcade helper: $host)"

features=()
if [ "$calls" = 1 ]; then
  features=(--features calls)
  LK_CUSTOM_WEBRTC="$(native_path "$("$ROOT/scripts/rust-fetch-webrtc.sh")")"
  export LK_CUSTOM_WEBRTC
  echo "libwebrtc: $LK_CUSTOM_WEBRTC"
  if [ "$os" = linux ] && [ -z "${CXX:-}" ]; then
    clang_major() { "$1" -dM -E -x c++ /dev/null 2>/dev/null | awk '/__clang_major__/{print $3}'; }
    for c in clang++-23 clang++-22 clang++-21 clang++; do
      command -v "$c" >/dev/null || continue
      m="$(clang_major "$c")"
      if [ -n "$m" ] && [ "$m" -ge 21 ]; then export CXX="$c" CC="${c/++/}"; break; fi
    done
    if [ -z "${CXX:-}" ]; then
      echo "the call engine needs clang++ 21 or newer on Linux (libwebrtc's libc++ refuses older ones)." >&2
      echo "install one (https://apt.llvm.org: llvm.sh 21) or set CXX, or package without calls: --no-calls" >&2
      exit 1
    fi
  fi
  if [ -n "${CXX:-}" ]; then echo "C++ compiler for webrtc-sys: $CXX"; fi
fi
if [ "$os" = windows ]; then
  # Static CRT, for libwebrtc (built /MT) and so that the zip runs without the VC++ redistributable.
  export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="${CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS:-} -C target-feature=+crt-static"
fi
if [ "$os" = macos ]; then
  export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
fi

# `${a[@]+…}`: an empty array under `set -u` is an error in the bash 3.2 macOS ships.
(cd "$RUST" && cargo build --release --locked -p pa-client ${features[@]+"${features[@]}"})
client="$RUST/target/release/pa-client$exe"

# ------------------------------------------------------------------------------------------------
helper=""
if [ "$host" = 1 ]; then
  step "pixel-arcade-host"
  if [ "$os" = linux ] && ! { command -v pkg-config >/dev/null && pkg-config --exists webkit2gtk-4.1; }; then
    msg="the arcade helper needs the WebKitGTK 4.1 development files (Debian/Ubuntu: libwebkit2gtk-4.1-dev libgtk-3-dev)"
    if in_ci; then echo "error: $msg" >&2; exit 1; fi
    echo "SKIPPED: $msg — this package will open arcade cabinets in the system browser (CI does not skip this)." >&2
  else
    (cd "$RUST" && cargo build --release --locked --manifest-path crates/pa-ui-arcade/webhost/Cargo.toml --target-dir target)
    helper="$RUST/target/release/pixel-arcade-host$exe"
  fi
fi

step "EmulatorJS (pinned)"
"$ROOT/scripts/rust-vendor-emulatorjs.sh"
engine="$RUST/target/tools/arcade-engine/emulatorjs"
[ -f "$engine/data/.patched" ] || { echo "EmulatorJS is not in place at $engine" >&2; exit 1; }

# Copies the engine tree (data/ only: what the bridge serves) into <dest>/arcade-engine.
stage_engine() {
  mkdir -p "$1/arcade-engine/emulatorjs"
  cp -R "$engine/data" "$1/arcade-engine/emulatorjs/"
}

# ------------------------------------------------------------------------------------------------
package_linux() {
  local tool_url="https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage"
  local tool_sha="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"
  local tool="$RUST/target/tools/appimagetool-1.9.1-x86_64.AppImage"
  if [ ! -x "$tool" ]; then
    mkdir -p "$(dirname "$tool")"
    curl -fsSL --retry 3 -o "$tool.part" "$tool_url"
    [ "$(sha256sum "$tool.part" | awk '{print $1}')" = "$tool_sha" ] || { rm -f "$tool.part"; echo "appimagetool: sha256 mismatch; deleted" >&2; exit 1; }
    chmod +x "$tool.part"; mv "$tool.part" "$tool"
  fi

  local app="$PKG/AppDir" out="$PKG/$name.AppImage"
  rm -rf "$app" "$out"; mkdir -p "$app/usr/bin" "$app/usr/lib"
  cp "$client" "$app/usr/bin/pixel-agents-rs"
  strip "$app/usr/bin/pixel-agents-rs"
  if [ -n "$helper" ]; then cp "$helper" "$app/usr/bin/pixel-arcade-host"; strip "$app/usr/bin/pixel-arcade-host"; fi
  stage_engine "$app/usr/bin"

  local opus
  # The copy the binary itself resolves (ldconfig is not on a user's PATH on Debian).
  # Only when the client links it dynamically: a build with calls gets opus statically (libwebrtc
  # and audiopus' bundled copy), and there is then nothing to bundle.
  opus="$(ldd "$client" | awk '$1=="libopus.so.0"{print $3}')"
  if [ "$opus" = "not" ]; then
    echo "the client needs libopus.so.0 and this machine has none to bundle (Debian/Ubuntu: libopus0)" >&2; exit 1
  elif [ -n "$opus" ]; then
    cp -L "$opus" "$app/usr/lib/libopus.so.0"
  else
    echo "note: libopus is linked statically — nothing to bundle"
  fi

  # Everything else must resolve from usr/lib or the host; one that resolves nowhere here would be
  # a package that starts on no machine.
  local missing
  missing="$(LD_LIBRARY_PATH="$app/usr/lib" ldd "$app/usr/bin/pixel-agents-rs" | awk '/not found/{print $1}')"
  [ -z "$missing" ] || { echo "the packaged binary needs libraries that do not resolve: $missing" >&2; exit 1; }

  cp "$ROOT/desktop/build/icon.png" "$app/pixel-agents-rs.png"
  cat > "$app/pixel-agents-rs.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Pixel Agents
Comment=Pixel Agents desktop client
Exec=pixel-agents-rs
Icon=pixel-agents-rs
Categories=Network;
StartupWMClass=pixel-agents-rs
X-AppImage-Version=$version
DESKTOP
  # usr/lib holds only libopus, so the LD_LIBRARY_PATH that children inherit (the arcade helper on
  # the host's WebKitGTK, xdg-open) cannot shadow a host library they need.
  cat > "$app/AppRun" <<'APPRUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export LD_LIBRARY_PATH="$HERE/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
exec "$HERE/usr/bin/pixel-agents-rs" "$@"
APPRUN
  chmod +x "$app/AppRun"

  # APPIMAGE_EXTRACT_AND_RUN: appimagetool is an AppImage itself, and CI has no FUSE.
  APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$tool" --no-appstream "$app" "$out"
  rm -rf "$app"
  echo "built $out ($(du -h "$out" | cut -f1))"
}

package_macos() {
  local bundle="Pixel Agents RS.app" app out stage iconset
  app="$PKG/$bundle"; out="$PKG/$name.dmg"
  rm -rf "$app" "$out"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp "$client" "$app/Contents/MacOS/pixel-agents-rs"
  strip -x "$app/Contents/MacOS/pixel-agents-rs"
  if [ -n "$helper" ]; then cp "$helper" "$app/Contents/MacOS/pixel-arcade-host"; fi
  stage_engine "$app/Contents/Resources"

  iconset="$PKG/icon.iconset"
  rm -rf "$iconset"; mkdir -p "$iconset"
  for s in 16 32 128 256 512; do
    sips -z "$s" "$s" "$ROOT/desktop/build/icon.png" --out "$iconset/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    if [ "$d" -le 512 ]; then sips -z "$d" "$d" "$ROOT/desktop/build/icon.png" --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null; fi
  done
  iconutil -c icns "$iconset" -o "$app/Contents/Resources/icon.icns"
  rm -rf "$iconset"

  # Bundle id and folder name differ from the Electron app's ("Pixel Agents.app"), so both can sit
  # in /Applications; the name shown in the menu bar is "Pixel Agents".
  cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>org.pixelagents.rs</string>
  <key>CFBundleName</key><string>Pixel Agents</string>
  <key>CFBundleDisplayName</key><string>Pixel Agents</string>
  <key>CFBundleExecutable</key><string>pixel-agents-rs</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.social-networking</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Pixel Agents uses the microphone for voice chat and calls.</string>
  <key>NSCameraUsageDescription</key><string>Pixel Agents uses the camera when you turn it on in a call.</string>
</dict>
</plist>
PLIST

  # Ad-hoc, innermost first: the helper, the client, then the bundle that seals Resources.
  if [ -n "$helper" ]; then codesign --force -s - "$app/Contents/MacOS/pixel-arcade-host"; fi
  codesign --force -s - "$app/Contents/MacOS/pixel-agents-rs"
  codesign --force -s - "$app"
  codesign --verify --deep --strict "$app"

  stage="$PKG/dmg-stage"
  rm -rf "$stage"; mkdir -p "$stage"
  cp -R "$app" "$stage/"
  ln -s /Applications "$stage/Applications"
  # hdiutil fails now and then with "Resource busy" on CI runners; a retry is the known remedy.
  local try
  for try in 1 2 3; do
    hdiutil create -volname "Pixel Agents" -srcfolder "$stage" -ov -format UDZO "$out" && break
    [ "$try" = 3 ] && { echo "hdiutil create failed three times" >&2; exit 1; }
    sleep 5
  done
  rm -rf "$stage" "$app"
  echo "built $out ($(du -h "$out" | cut -f1))"
}

package_windows() {
  local dir="$PKG/Pixel Agents RS" out="$PKG/$name.zip"
  rm -rf "$dir" "$out"; mkdir -p "$dir"
  cp "$client" "$dir/pixel-agents-rs.exe"
  if [ -n "$helper" ]; then cp "$helper" "$dir/pixel-arcade-host.exe"; fi
  stage_engine "$dir"
  cat > "$dir/README.txt" <<README
Pixel Agents (Rust client) $version

Start pixel-agents-rs.exe. Keep the folder together: pixel-arcade-host.exe (the arcade's web view,
needs Microsoft Edge WebView2, which Windows 10 and 11 ship) and arcade-engine\\ are found next to it.
The program is not signed: SmartScreen warns about an unknown publisher ("More info" -> "Run anyway").
Settings and the sign-in live in %APPDATA%\\pixel-agents-rs; delete the folder to uninstall.
README
  if command -v 7z >/dev/null; then
    (cd "$PKG" && 7z a -tzip -mx=9 "$(native_path "$out")" "Pixel Agents RS" >/dev/null)
  else
    powershell -NoProfile -Command "Compress-Archive -Path '$(native_path "$dir")' -DestinationPath '$(native_path "$out")'"
  fi
  rm -rf "$dir"
  echo "built $out ($(du -h "$out" | cut -f1))"
}

step "package"
"package_$os"
