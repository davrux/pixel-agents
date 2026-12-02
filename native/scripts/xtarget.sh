#!/usr/bin/env bash
# Cross-target dependency evidence for one crate (ARCHITECTURE.md amendments A8 and A11).
#
#   native/scripts/xtarget.sh pa-platform
#
# What it PROVES, from `cargo tree --target <triple>` alone (no other-target std is installed here, so nothing is
# compiled for them):
#   * the macOS (aarch64-apple-darwin) and Windows (x86_64-pc-windows-msvc) dependency trees RESOLVE;
#   * the Linux tree contains no GTK, glib, gio, gdk, pango, cairo or appindicator crate (amendment A8: no GTK in the
#     main process), and the macOS/Windows trees carry tray-icon where the Linux one carries ksni instead;
#   * no tree contains `ring`, `openssl` or `native-tls` (one TLS provider, aws-lc-rs).
# What it does NOT prove: that the macOS or Windows modules COMPILE. That is the CI job's (native/ci/*.yml), and a crate
# is reported "resolves here, compiles in CI, unverified until run" until it has run there.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"
crate="${1:?usage: xtarget.sh <crate>}"
cd "$NATIVE"

linux=x86_64-unknown-linux-gnu
mac=aarch64-apple-darwin
win=x86_64-pc-windows-msvc
fail=0

names() { cargo tree -p "$crate" --target "$1" -e normal,build --prefix none --offline 2>/dev/null | awk '{print $1}' | sort -u; }

for t in "$linux" "$mac" "$win"; do
  if out="$(names "$t")" && [ -n "$out" ]; then
    echo "resolves  $t  ($(echo "$out" | wc -l) packages)"
    eval "pk_${t//[-.]/_}=\"\$out\""
  else
    echo "FAIL      $t does not resolve" >&2; fail=1
  fi
done

has() { local v="pk_${1//[-.]/_}"; echo "${!v:-}" | grep -qx "$2"; }

bad_gtk='^(gtk|gtk-sys|gtk3|gdk|gdk-sys|gdk-pixbuf|glib|glib-sys|gio|gio-sys|gobject-sys|atk|pango|cairo-rs|libappindicator|libappindicator-sys|appindicator3|muda|tray-icon)$'
if echo "${pk_x86_64_unknown_linux_gnu:-}" | grep -E "$bad_gtk" >/dev/null; then
  echo "FAIL      the Linux tree contains GTK/appindicator crates:" >&2
  echo "${pk_x86_64_unknown_linux_gnu}" | grep -E "$bad_gtk" | sed 's/^/            /' >&2; fail=1
else
  echo "ok        Linux tree: no gtk, glib, gio, gdk, pango, cairo, appindicator, muda or tray-icon"
fi

for t in "$linux" "$mac" "$win"; do
  v="pk_${t//[-.]/_}"
  if echo "${!v:-}" | grep -xE 'ring|openssl|openssl-sys|native-tls' >/dev/null; then
    echo "FAIL      $t tree contains a second TLS provider" >&2; fail=1
  fi
done
echo "ok        no ring, openssl or native-tls in any tree"

# Target-split crates named by the manifest: present exactly where they belong (skipped for crates without them).
if [ "$crate" = "pa-platform" ]; then
  has "$linux" ksni      && echo "ok        Linux: ksni present"        || { echo "FAIL      Linux: ksni missing" >&2; fail=1; }
  has "$linux" ashpd     && echo "ok        Linux: ashpd present"       || { echo "FAIL      Linux: ashpd missing" >&2; fail=1; }
  for t in "$mac" "$win"; do
    has "$t" tray-icon   && echo "ok        $t: tray-icon present"      || { echo "FAIL      $t: tray-icon missing" >&2; fail=1; }
    has "$t" ksni        && { echo "FAIL      $t: ksni must be Linux-only" >&2; fail=1; } || true
  done
fi

if [ "$fail" -ne 0 ]; then exit 1; fi
echo "xtarget: $crate resolves for $mac and $win; compiling them is CI-only and UNVERIFIED until it has run"
