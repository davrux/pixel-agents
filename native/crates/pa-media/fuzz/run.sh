#!/usr/bin/env bash
# Runs the pa-media fuzz targets (GIF, PNG, packer) with cargo-fuzz; needs a nightly toolchain and
# `cargo install cargo-fuzz`.
#
#   native/crates/pa-media/fuzz/run.sh            # 600 s per target (the CI acceptance run)
#   native/crates/pa-media/fuzz/run.sh 30 gif     # 30 s, one target
#   native/crates/pa-media/fuzz/run.sh --check    # only build the targets with stable cargo
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$HERE"
if [[ "${1:-}" == "--check" ]]; then
  CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HERE/../../../target/fuzz-check}" cargo check --bins
  exit 0
fi
secs="${1:-600}"
targets=("${2:-gif}")
[[ -z "${2:-}" ]] && targets=(gif png pack)
for t in "${targets[@]}"; do
  cargo +nightly fuzz run "$t" -- -max_total_time="$secs" -rss_limit_mb=2048 -max_len=4194304
done
