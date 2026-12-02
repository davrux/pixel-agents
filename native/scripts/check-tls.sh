#!/usr/bin/env bash
# One TLS provider, no GTK (ARCHITECTURE.md D15, amendment A4; pa-app acceptance).
#
#   native/scripts/check-tls.sh [crate]              # default pa-app, as it is built by default
#   native/scripts/check-tls.sh --no-calls [crate]   # pa-app WITHOUT the LiveKit engine: no glib at all
#
# For pa-app, "every feature" is the default set (matrix, conference, voice, webhost, livekit). Calls
# are part of the default build since 2026-12-02 (owner decision, OPEN-APP-7), and `livekit` links
# libwebrtc, which on Linux pulls glib in (it is built with `glib-main-loop` for the Wayland portal
# screen capturer). So the default check carries the one exception written down: `glib`, `glib-sys`,
# `gobject-sys` and `gio-sys`, and only while `libwebrtc` is in the graph. gtk, gdk, gio, webkit and
# every TLS provider but aws-lc-rs stay forbidden. `--no-calls` checks the graph of
# `scripts/build-native.sh --no-calls`, where the exception does not apply and glib is an offender
# like the rest. (`--calls` is still accepted and means the default.)
#
# Fails when the RUNTIME dependency graph of the crate, with every feature on, contains `ring`,
# `openssl`, `openssl-sys` or `native-tls` (a second TLS provider next to aws-lc-rs), or a gtk/glib/
# webkit2gtk crate (no GTK in the main process on Linux, A8). `pixel-webhost` is NOT in this graph on
# purpose: it is built from its own manifest (A2), and its WebKit tree is checked there.
#
# Self-test: `check-tls.sh --selftest` feeds the matcher a graph with each forbidden crate planted and
# a clean one, because a grep that stops matching keeps printing PASS.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/.." && pwd)"

FORBIDDEN_TLS='^(ring|openssl|openssl-sys|native-tls)$'
FORBIDDEN_GTK='^(gtk|gtk-sys|gtk3|gdk|gdk-sys|gdk-pixbuf|glib|glib-sys|gio|gio-sys|gobject-sys|webkit2gtk|webkit2gtk-sys|javascriptcore-rs|soup3|soup3-sys|libappindicator)$'

# Reads package names on stdin, prints offenders.
offenders() { grep -E "$FORBIDDEN_TLS|$FORBIDDEN_GTK" || true; }

if [ "${1:-}" = "--selftest" ]; then
  for planted in ring openssl openssl-sys native-tls gtk glib webkit2gtk; do
    got="$(printf 'serde\n%s\ntokio\n' "$planted" | offenders)"
    [ "$got" = "$planted" ] || { echo "selftest FAIL: $planted was not caught" >&2; exit 1; }
  done
  [ -z "$(printf 'serde\naws-lc-rs\nrustls\nreqwest\n' | offenders)" ] || { echo "selftest FAIL: a clean graph was flagged" >&2; exit 1; }
  # The exception of the build with calls lets exactly the glib family through.
  [ -z "$(printf 'glib\nglib-sys\ngobject-sys\ngio-sys\n' | offenders | grep -Ev '^(glib|glib-sys|gobject-sys|gio-sys)$' || true)" ] || { echo "selftest FAIL: the exception is wider than glib" >&2; exit 1; }
  [ "$(printf 'gtk\nglib\n' | offenders | grep -Ev '^(glib|glib-sys|gobject-sys|gio-sys)$')" = gtk ] || { echo "selftest FAIL: gtk is allowed by the exception" >&2; exit 1; }
  echo "selftest ok: every planted crate is caught and a clean graph passes"
  exit 0
fi

calls=1
case "${1:-}" in
  --calls) shift ;;
  --no-calls) calls=0; shift ;;
esac
crate="${1:-pa-app}"
cd "$NATIVE"
if [ "$crate" = pa-app ]; then
  # Named one by one and without the defaults, so the check does not follow a changed default
  # silently: this list is the statement of what is checked.
  feat="--no-default-features -F matrix,conference,voice,webhost"
  [ "$calls" = 1 ] && feat="--no-default-features -F matrix,conference,voice,webhost,livekit"
else
  calls=0
  feat="--all-features"
fi
# shellcheck disable=SC2086
# Offline on purpose (the check must not depend on the network), so the crates have to be in the
# local registry: run `cargo fetch --locked` first on a clean machine. A failure says so instead of
# ending the script without a word (the first CI run did exactly that).
err="$(mktemp)"
if ! tree="$(cargo tree -p "$crate" -e normal $feat --prefix none --offline 2>"$err")"; then
  echo "FAIL: cargo tree did not run for $crate (offline; has \`cargo fetch --locked\` run?):" >&2
  cat "$err" >&2
  rm -f "$err"
  exit 1
fi
rm -f "$err"
names="$(printf '%s\n' "$tree" | awk '{print $1}' | sort -u)"
[ -n "$names" ] || { echo "cargo tree produced nothing for $crate" >&2; exit 1; }
bad="$(printf '%s\n' "$names" | offenders)"
if [ "$calls" = 1 ]; then
  # The one exception: glib's four crates, while libwebrtc is what brings them.
  printf '%s\n' "$names" | grep -qx libwebrtc || { echo "FAIL: the build with calls has no libwebrtc in its graph" >&2; exit 1; }
  bad="$(printf '%s\n' "$bad" | grep -Ev '^(glib|glib-sys|gobject-sys|gio-sys)$' || true)"
fi
if [ -n "$bad" ]; then
  echo "FAIL: $crate's runtime graph contains:" >&2
  printf '  %s\n' $bad >&2
  exit 1
fi
printf '%s\n' "$names" | grep -qx aws-lc-rs || { echo "FAIL: aws-lc-rs is not in the graph; the TLS provider is not the one the plan names" >&2; exit 1; }
if [ "$calls" = 1 ]; then
  echo "ok: $crate ($feat): exactly one TLS provider (aws-lc-rs), no ring/openssl/native-tls, no gtk/webkit2gtk, glib only through libwebrtc"
else
  echo "ok: $crate ($feat): exactly one TLS provider (aws-lc-rs), no ring/openssl/native-tls, no gtk/glib/webkit2gtk"
fi
