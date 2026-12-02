# Workspace conventions (for every package owner)

The Cargo workspace is `native/Cargo.toml`: 29 member crates under `native/crates/`, plus
`crates/pa-webhost`, which is **excluded** and has its own `Cargo.lock` (A2). Scope, public API and
acceptance per package are in [ARCHITECTURE.md](ARCHITECTURE.md) §11 and [PLAN.md](PLAN.md).

## State (2026-11-30, after the integration round)

Every crate is implemented and wired into the one binary (`crates/pa-app`): the world (scene, assets,
draw list, renderer), the chrome (boot, HUD, menus, admin, the time clock), the arcade (helper process),
Mumble voice and its dock, calls (the engine is the `livekit` feature, on by default), the editors, and Matrix.
What is proven and what is not is in [OPEN.md](OPEN.md): `OPEN-APP-1` (no window has ever been opened:
no compositor on the development machine), `DEV-APP-22` (what the Matrix host does not execute) and
`OPEN-APP-7` (calls are in the default build, and what that costs).

Front doors, from the repository root: `scripts/build-native.sh` (`--check`, `--package`, `--no-calls`, `--no-webhost`; the arcade helper `pixel-webhost` is built with it and put next to the binary)
and `scripts/run-native.sh` (`--smoke` for the headless proof). The checks they run:
`cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --no-fail-fast`,
`native/scripts/check-tls.sh` (one TLS provider, no GTK), `native/scripts/smoke.sh` (an isolated server,
30 s of decoding, a PNG), `native/scripts/resource-check.sh` (the budgets) and
`native/scripts/measure-smoke.sh` (CPU and PSS of a smoke run from /proc).

## Rules

- **Versions live only in `[workspace.dependencies]`.** A crate writes `foo.workspace = true` and
  may add features. Every dependency named in §11 is already pinned there (most are not used yet;
  `cargo::unused_workspace_dependencies` is allowed for that reason). Confirm a crate's current
  version before bumping a pin. `cargo::unused_dependencies` stays on: do not keep a dependency
  "for later" in a crate manifest; add it when you use it (each manifest's comment says which).
- **Lints** come from `[workspace.lints]`: `unsafe_code = "forbid"` except in pa-audio, pa-platform
  and pa-render (`deny`, local `#[allow]` with a `// SAFETY:` comment); `missing_docs` warns.
- **Platform code** lives only in pa-platform's `cfg` modules behind its traits, each with a `Null`
  implementation. tray-icon is never an unconditional dependency (it does not build on Linux).
- **Event streams** of async subsystems are `tokio::sync::mpsc::UnboundedReceiver<T>` (each crate's
  `EventRx<T>` alias); pa-audio uses `std::sync::mpsc` because its threads are not tokio's.
- **Views are pure** and return their crate's `Intent` enum. Every UI `Intent` has a
  `Kit(pa_kit::KitIntent)` variant; room sends travel as `Send(pa_wire::ClientMsg)` (re-exported
  by pa-net as `pa_net::ClientMsg`). Only pa-app executes intents; no view touches the network.
- **Server and user strings** are drawn through `pa_kit::user_text` (pa-text), never `ui.label`.
- **pa-arcade ↔ pa-webhost**: no Cargo dependency. The IPC types exist twice
  (`pa-arcade/src/lib.rs` `ipc`, `pa-webhost/src/ipc.rs`) and both test against
  `crates/pa-webhost/ipc-fixtures/*.json` byte-identically. Change all three together.
- **pa-app features**: `default = ["matrix", "conference", "voice", "webhost"]`;
  `cargo check -p pa-app --no-default-features` is the inner loop. `pa-conference/livekit` is not
  switched on by pa-app until the engine exists and `fetch-webrtc.sh` has run;
  `.cargo/config.toml` points `LK_CUSTOM_WEBRTC` at `target/tools/webrtc/current`.
- **Fixtures** come from the TypeScript (`native/oracle/<crate>/*.mts`), never by hand; a test that
  claims a feature ID has the ID in its name (`fn wire_12_...`).
- **TS defects are fixed, not reproduced**; each fix gets a DEV row in [OPEN.md](OPEN.md) in the
  same change (DEV-27 was added while scaffolding pa-admin's password generator).
- `rust-toolchain.toml` (1.100, rustfmt, clippy) is read only where rustup exists (CI); this
  machine uses the system toolchain 1.100.0. `rustfmt.toml` and `clippy.toml` (MSRV 1.95) apply
  everywhere; run `cargo fmt --all` before handing a crate over.
- No git commit or push from package work; never edit anything outside `native/`.
