#!/usr/bin/env bash
# cargo-fuzz over pa-wire's three entry points (frame parsing + messages, schema frames against
# the real handshake, handshake parsing), in parallel, for N seconds each (default 600):
#   native/oracle/pa-wire/fuzz.sh            # 10 minutes
#   native/oracle/pa-wire/fuzz.sh 60         # a smoke run
# cargo-fuzz is built into native/target/tools/cargo-fuzz on first use (from crates.io, --locked).
# This repo builds with the stable toolchain and has no rustup, so RUSTC_BOOTSTRAP=1 lets it take the
# sanitizer flags cargo-fuzz passes. Corpora and logs go to native/target; a crash would be written
# to native/crates/pa-wire/fuzz/artifacts/<target>/ and this script exits non-zero.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/../.." && pwd)"
SECS="${1:-600}"
TOOLS="$NATIVE/target/tools/cargo-fuzz"
if [ ! -x "$TOOLS/bin/cargo-fuzz" ]; then
  cargo install cargo-fuzz --locked --root "$TOOLS"
fi
export PATH="$TOOLS/bin:$PATH" RUSTC_BOOTSTRAP=1
cd "$NATIVE/crates/pa-wire"
mkdir -p "$NATIVE/target/fuzz-corpus"
pids=()
for t in frame schema_patch handshake; do
  mkdir -p "$NATIVE/target/fuzz-corpus/$t"
  cargo fuzz run "$t" --target-dir "$NATIVE/target/fuzz-wire" "$NATIVE/target/fuzz-corpus/$t" \
    -- -max_total_time="$SECS" -rss_limit_mb=2048 > "$NATIVE/target/fuzz-wire-$t.log" 2>&1 &
  pids+=($!)
done
rc=0
for p in "${pids[@]}"; do wait "$p" || rc=1; done
for t in frame schema_patch handshake; do echo "== $t"; tail -n 3 "$NATIVE/target/fuzz-wire-$t.log"; done
exit $rc
