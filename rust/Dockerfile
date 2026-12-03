# syntax=docker/dockerfile:1
#
# Release image for the Rust world server (headless Bevy + lightyear) and the WASM web client it
# serves — the port under rust/, run BESIDE the Node server on the same pixel.db (see
# deploy/docker-compose.prod.yml, service pixel-agents-rs, and PIXEL_RS_SHARED_DB below).
#
# Build (from the repository root — the image needs assets/ and client/public as well):
#   docker build -f rust/Dockerfile -t pixel-agents-rs .
# Run:
#   docker run --rm -p 2620:2620 -v pixel-data:/data -e PIXEL_RS_SHARED_DB=1 pixel-agents-rs
#
# One port (PIXEL_RS_PORT, default 2620): sign-in, art, the web client and its game socket (/ws).
# The server runs in the foreground as PID 1 and logs to stdout; SIGTERM (docker stop) saves every
# connected player's spot and exits cleanly.
#
# Env (the Node server's names wherever they mean the same thing):
#   PIXEL_STREAM_DATA_DIR   pixel.db (default /data, mount the volume the Node server uses)
#   PIXEL_RS_SHARED_DB=1    guest on a database the Node server owns: no migrations, no world reset,
#                           no boot housekeeping, no seeding; refuses to start on a schema missing
#                           what it needs; refuses changes to state Node caches (zones, rights,
#                           gallery, users)
#   PIXEL_ADMIN_TOKEN, LIVEKIT_URL/_API_KEY/_API_SECRET, ARCADE_TURN_URLS/_SECRET, ARCADE_CONTENT_DIR
#
# Stages: the Node workspace only provides what the web client loads beside its WASM (livekit-client)
# and the arcade's EmulatorJS engine, exactly as the Node image vendors them; cargo-chef keeps the
# dependency build in its own cached layer, so a change to our crates does not rebuild Bevy.

# ── Node: livekit-client's UMD bundle and the vendored EmulatorJS engine ─────────────────────────
FROM node:24-slim AS node
WORKDIR /app
RUN corepack enable
COPY . .
RUN pnpm install --frozen-lockfile && pnpm run vendor:emulatorjs \
 && cp "$(ls -d node_modules/.pnpm/livekit-client@*/node_modules/livekit-client/dist/livekit-client.umd.js | sort -V | tail -1)" \
      /app/livekit-client.umd.js

# ── Rust toolchain + tools (rust-toolchain.toml pins the exact compiler and the wasm32 target) ───
FROM rust:slim-trixie AS chef
RUN apt-get update \
 && apt-get install -y --no-install-recommends clang lld cmake pkg-config make perl binaryen ca-certificates \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app/rust
COPY rust/rust-toolchain.toml ./
RUN rustup show active-toolchain || rustup toolchain install
COPY rust/Cargo.lock ./
RUN cargo install --locked cargo-chef \
 && cargo install --locked wasm-bindgen-cli --version \
      "$(awk '/^name = "wasm-bindgen"$/{getline; gsub(/version = |"/, ""); print; exit}' Cargo.lock)"

FROM chef AS planner
COPY rust/ ./
RUN cargo chef prepare --recipe-path recipe.json

# ── Build: dependencies first (cached), then the server and the web client ──────────────────────
FROM chef AS build
COPY --from=planner /app/rust/recipe.json recipe.json
# [patch.crates-io] points at vendor/: cargo needs the real source there while cooking, and chef never
# rewrites a patch path (it only stubs workspace members).
COPY rust/vendor vendor
RUN cargo chef cook --release -p pa-server --recipe-path recipe.json \
 && cargo chef cook --profile wasm-release --target wasm32-unknown-unknown -p pa-client --recipe-path recipe.json
COPY rust/ ./
# The one thing outside rust/ a crate compiles in: pa-world-render's bubble sprites, read from the
# TypeScript tree so both clients draw the same pixels.
COPY shared/src/office/sprites/bubble-permission.json shared/src/office/sprites/bubble-waiting.json \
     /app/shared/src/office/sprites/
RUN cargo build --release --locked -p pa-server \
 && cargo build --locked -p pa-client --target wasm32-unknown-unknown --profile wasm-release \
 && wasm-bindgen --target web --no-typescript --out-dir web/pkg --out-name pa-client \
      target/wasm32-unknown-unknown/wasm-release/pa-client.wasm \
 && wasm-opt -Os --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
      --enable-mutable-globals --enable-reference-types --enable-multivalue \
      -o web/pkg/pa-client_bg.wasm.opt web/pkg/pa-client_bg.wasm \
 && mv web/pkg/pa-client_bg.wasm.opt web/pkg/pa-client_bg.wasm

# ── Runtime: the binary plus the files it serves, laid out as the repository (PIXEL_REPO_DIR) ───
FROM debian:trixie-slim AS runtime
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --gid 1000 pixel \
 && useradd --uid 1000 --gid 1000 --home /app --no-create-home pixel
WORKDIR /app
COPY --from=build /app/rust/target/release/pa-server /usr/local/bin/pa-server
COPY --from=build /app/rust/web/index.html rust/web/index.html
COPY --from=build /app/rust/web/pkg rust/web/pkg
COPY --from=node /app/assets assets
COPY --from=node /app/client/public/jsdos client/public/jsdos
COPY --from=node /app/client/public/emulatorjs client/public/emulatorjs
COPY --from=node /app/livekit-client.umd.js rust/web/pkg/livekit-client.umd.js
# uid/gid 1000 on purpose: the Node image runs as `node` (1000:1000) and owns pixel.db in the volume
# both containers mount. Under any other uid the database is read-only here, and every sign-in fails
# at "create session: attempt to write a readonly database" (seen on the first deploy).
RUN mkdir -p /data && chown -R pixel:pixel /data assets
ENV PIXEL_REPO_DIR=/app \
    PIXEL_STREAM_DATA_DIR=/data \
    PIXEL_RS_HOST=0.0.0.0 \
    PIXEL_RS_PORT=2620
VOLUME /data
EXPOSE 2620
USER pixel
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s \
  CMD curl -fsS "http://127.0.0.1:${PIXEL_RS_PORT}/health" >/dev/null || exit 1
CMD ["pa-server"]
