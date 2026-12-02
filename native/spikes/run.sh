#!/bin/sh
# usage: spikes/run.sh <crate>
# `cargo check` of one dependency spike (see ../docs/SPIKES.md), built under target/spike-build.
set -e
here=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR="$here/../target/spike-build/$1"
cd "$here/$1"
cargo check --all-targets
