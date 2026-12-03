# Sourced, not run: the environment the Rust client's call engine (`--features calls`, LiveKit's
# webrtc-sys) builds in. Shared by scripts/rust-package.sh and scripts/rust-client.sh so the two
# cannot drift.
#
#   rust_calls_env <os>    os: linux | macos | windows
#
# Exports LK_CUSTOM_WEBRTC — the hash-pinned prebuilt libwebrtc from scripts/rust-fetch-webrtc.sh,
# fetched once — and on Linux CXX/CC: webrtc-sys compiles its bridge against libwebrtc's own
# libc++, which refuses clang older than 21 (macOS uses Xcode's clang, Windows MSVC). Respects a
# CXX that is already set. Returns 1 with the reason on stderr when no usable compiler exists.
# The caller may define native_path (e.g. cygpath on Windows); otherwise paths pass unchanged.

rust_calls_env() {
  local os="$1" here webrtc c m
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  webrtc="$("$here/rust-fetch-webrtc.sh")" || return 1
  if declare -F native_path >/dev/null; then webrtc="$(native_path "$webrtc")"; fi
  export LK_CUSTOM_WEBRTC="$webrtc"
  echo "libwebrtc: $LK_CUSTOM_WEBRTC" >&2
  if [ "$os" = linux ] && [ -z "${CXX:-}" ]; then
    for c in clang++-23 clang++-22 clang++-21 clang++; do
      command -v "$c" >/dev/null || continue
      m="$("$c" -dM -E -x c++ /dev/null 2>/dev/null | awk '/__clang_major__/{print $3}')"
      if [ -n "$m" ] && [ "$m" -ge 21 ]; then export CXX="$c" CC="${c/++/}"; break; fi
    done
    if [ -z "${CXX:-}" ]; then
      echo "the call engine needs clang++ 21 or newer on Linux (libwebrtc's libc++ refuses older ones)." >&2
      echo "install one (https://apt.llvm.org: llvm.sh 21) or set CXX — or build without calls." >&2
      return 1
    fi
  fi
  if [ "$os" = linux ] && ! { command -v pkg-config >/dev/null && pkg-config --exists glib-2.0 gio-2.0; }; then
    # webrtc-sys links GLib/GIO (screen capture) and asks pkg-config for them; say so in words
    # instead of a build-script panic.
    echo "the call engine needs the GLib development files (pkg-config: glib-2.0, gio-2.0)." >&2
    echo "install them (Debian/Ubuntu: libglib2.0-dev, Fedora: glib2-devel, Arch: glib2) — or build without calls." >&2
    return 1
  fi
  if [ -n "${CXX:-}" ]; then echo "C++ compiler for webrtc-sys: $CXX" >&2; fi
}
