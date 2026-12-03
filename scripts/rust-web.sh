#!/usr/bin/env bash
# Build the Bevy client for the browser (WASM) into rust/web/pkg, where the Rust server serves it:
# open http://127.0.0.1:2620/ once scripts/rust-server.sh runs.
#
# Usage: scripts/rust-web.sh [--release]
#
# Needs the wasm32 target (rust/rust-toolchain.toml installs it) and wasm-bindgen-cli at the
# version Cargo.lock pins; the script installs that on first use. The browser calls use
# livekit-client's UMD bundle (`window.LivekitClient`), copied from the repo's node_modules (the
# version pnpm-lock pins, so the Phaser client and this one load the same build) next to the WASM.
# `--no-default-features` (or any other cargo flag after --release) is passed to cargo.
#
# --release builds with the `wasm-release` profile (rust/Cargo.toml: size-optimised, fat LTO, no
# debug info) and then runs `wasm-opt -Os` when one is found: $WASM_OPT, `wasm-opt` on the PATH, or
# the repo's node_modules (`pnpm add -D binaryen` provides one). Without it the step is skipped.
set -e
cd "$(dirname "$0")/../rust"
export PATH="$HOME/.cargo/bin:$PATH"
profile=debug
args=()
if [ "$1" = "--release" ]; then profile=wasm-release; args+=(--profile wasm-release); shift; fi
args+=("$@")
want=$(awk '/^name = "wasm-bindgen"$/{getline; gsub(/version = |"/, ""); print; exit}' Cargo.lock)
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')
if [ "$have" != "$want" ]; then
  echo "installing wasm-bindgen-cli $want (have: ${have:-none})"
  cargo install -q --locked wasm-bindgen-cli --version "$want"
fi
cargo build -p pa-client --target wasm32-unknown-unknown "${args[@]}"
wasm-bindgen --target web --no-typescript --out-dir web/pkg --out-name pa-client \
  "target/wasm32-unknown-unknown/$profile/pa-client.wasm"
if [ "$profile" != debug ]; then
  opt=${WASM_OPT:-$(command -v wasm-opt || ls ../node_modules/.bin/wasm-opt 2>/dev/null || true)}
  if [ -n "$opt" ]; then
    echo "wasm-opt -Os ($opt)"
    "$opt" -Os --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
      --enable-mutable-globals --enable-reference-types --enable-multivalue \
      -o web/pkg/pa-client_bg.wasm.opt web/pkg/pa-client_bg.wasm
    mv web/pkg/pa-client_bg.wasm.opt web/pkg/pa-client_bg.wasm
  else
    echo "note: no wasm-opt found — skipping the size pass (see the header)"
  fi
fi
lk=$(ls -d ../node_modules/.pnpm/livekit-client@*/node_modules/livekit-client/dist/livekit-client.umd.js 2>/dev/null | sort -V | tail -1)
if [ -n "$lk" ]; then
  cp "$lk" web/pkg/livekit-client.umd.js
else
  echo "warning: livekit-client not installed (pnpm install) — browser calls will only show a notice"
fi
echo "built rust/web/pkg — open http://127.0.0.1:2620/"
