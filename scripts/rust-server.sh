#!/usr/bin/env bash
# Run the Rust world server (Bevy headless + lightyear) beside — or instead of — the Node server.
# It reads the same pixel.db and the same tilesets, so both can run over one dev world.
#
# Usage: scripts/rust-server.sh [--release]
#
# One port, http://127.0.0.1:2620: sign-in (/login, /desktop/token), the art (/assets, gated),
# the WASM web client (/, see scripts/rust-web.sh) and the game socket (/ws). Accounts and sessions
# are the Node server's own rows, so a sign-in on either server is valid on both.
#
# Environment: PIXEL_RS_ZONE (default uponu), PIXEL_RS_HOST (default 127.0.0.1), PIXEL_RS_PORT
# (default 2620), PIXEL_STREAM_DATA_DIR (default tmp/data, like the Node server).
set -e
cd "$(dirname "$0")/../rust"
export PATH="$HOME/.cargo/bin:$PATH"
exec cargo run -p pa-server "$@"
