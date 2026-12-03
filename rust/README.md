# pixel-agents in Rust

The port of the whole stack to Rust: a **Bevy** client that runs natively and in the browser (WASM),
and a **headless Bevy** server, joined by **lightyear** over WebSocket. Decided 2026-12-02. The
Node server and the Phaser client stay live until this reaches parity. Both read the same
`pixel.db` and the same Tiled tilesets, so they can run side by side over one world.

The native client in `native/` (wgpu + egui, Colyseus protocol) is **not** the base of this port.
It is the template for the Mumble and Matrix integration (`pa-mumble`, `pa-matrix-*`).

## Run it

```sh
scripts/rust-server.sh            # everything on http://127.0.0.1:2620
scripts/rust-client.sh --release  # native window: boot screen (server), then sign in
scripts/rust-web.sh --release     # build the WASM client, then open http://127.0.0.1:2620/
```

`scripts/rust-client.sh` also builds the desktop arcade's web view (`pixel-arcade-host`, its own
workspace in `crates/pa-ui-arcade/webhost`) into the same target directory, next to the client,
when it is missing, and fetches the hash-pinned EmulatorJS engine
(`scripts/rust-vendor-emulatorjs.sh`, pins in `crates/pa-ui-arcade/emulatorjs.lock`); `--build`
builds all three and stops. On Linux the helper needs the WebKitGTK 4.1 development files: without
them the script names the package and starts the client anyway, and a cabinet opens in the system
browser.

**Packages.** `scripts/rust-package.sh` builds the desktop package for the OS it runs on — an
AppImage on Linux, a zip on Windows, an ad-hoc signed `.app` in a dmg on macOS — with the call
engine (`--features calls`; libwebrtc hash-pinned by `scripts/rust-fetch-webrtc.sh`, pins in
`crates/pa-ui-comms/webrtc.lock`), `pixel-arcade-host` next to the binary and EmulatorJS in
`arcade-engine/` (`Contents/Resources/arcade-engine` in the macOS bundle). On Linux the call engine
needs clang++ 21 or newer (`--no-calls` without it). `.github/workflows/rust-desktop.yml` runs it
on four runners and publishes `pixel-agents-rs-latest-<os>-<arch>.<ext>` on the rolling prerelease
`rs-latest` (master) or `pixel-agents-rs-<v>-…` on the `v*` release Electron also uses. There is no
self-updater: a client whose server speaks another protocol does not connect and offers the
`rs-latest` page instead.

Accounts are the Node server's: the same `users`, `sessions` and `user_totp` rows and the same
cookie, so whoever can sign in there can sign in here, and a session from either server is valid on
both.

**Signing in.** The browser uses the server's own `/login` page (session cookie). The desktop opens
on its boot screen: a server URL (checked with `/health`), then login id + password at
`/desktop/token`, a TOTP step with the server's ticket when two-factor is on, "Create an account"
with the server's admin token, or "Sign in with <provider>" (`/desktop/oauth/start`, the system
browser, `/desktop/oauth/token` polled). The server, the bearer and the last zone are remembered in
`~/.config/pixel-agents-rs/session.json` (0600; `PIXEL_RS_CONFIG_DIR` moves it), so the next start
goes straight into the world; a revoked bearer brings the sign-in screen back. Log out and
Settings → Change server forget them. `PIXEL_RS_URL`, `PIXEL_RS_USER` + `PIXEL_RS_PASSWORD`
(+ `PIXEL_RS_TOTP`) and `PIXEL_RS_TOKEN` remain as a development shortcut past the screen.

**Starting zone.** Both clients ask `/rs/connect-token?zone=<last zone>` (the browser's
`localStorage['pa-last-zone']`, the desktop's session file); the server falls back to its default
zone when that one is gone or closed to the account. `PIXEL_RS_ZONE` sets the server's default.

**Probes** (desktop, development): `PIXEL_RS_PROBE='<s>:<step> <arg>;…'` scripts a run — sign in,
screenshots, walk, open/close panels, chat, travel, measure CPU, reload, sign out
(`crates/pa-client/src/probe.rs`).

## Layout

| crate | role | TypeScript counterpart |
|---|---|---|
| `pa-world` | layout model, art catalog, draw list; no engine | `shared/src/office` (data) |
| `pa-sim` | the simulation: engine, FSM, pets' behaviour tree, poses, tables | `shared/src/office` |
| `pa-race` | race, karts, helmets, championship tables | `shared/src/office/race*` |
| `pa-tiled` | Tiled import, furniture props, atlas bake, zone push | `server/src/tiled` |
| `pa-api` | HTTP: auth, OIDC, admin, art, feed, TV, arcade, prefs, stores | `server/src/*Api.ts`, stores |
| `pa-proto` | lightyear protocol: replicated pawn components, join messages, channels | `shared/src/schema`, `protocol.ts` |
| `pa-server` | headless Bevy + lightyear + axum; one room per zone | `server/src/index.ts`, `SimRoom.ts` |
| `pa-client-core` | the contract between client areas: `ServerMsg`/`Outbox`, credentialed HTTP, the house kit and shared widgets, `Panels`, `ViewerSettings`, sound, app control (reload / sign-out / remembered zone), world-click claims, the desktop's audio engine | `net/`, `ui/kit`, `sound.ts` |
| `pa-world-render` | map, pawns, karts, effects, camera, world input | `OfficeScene.ts` (render) |
| `pa-ui-social` | chat and commands, HUD, menus, zones and travel, boards | `ChatUI`, menus, zones |
| `pa-ui-panels` | settings, dialogs, overlays (loading, curtains, version gate, labels), race HUD | `ui/*` |
| `pa-ui-admin` | admin overlay, character/pet editor, assets, TV dialog | `admin/`, `editor/` |
| `pa-ui-comms`, `pa-ui-matrix`, `pa-ui-arcade` | calls + Mumble, Matrix, arcade + time tracking (other owners) | |
| `pa-audio`, `pa-mumble`, `pa-matrix` | audio engine, Mumble and Matrix libraries | `native/` |
| `pa-client` | the app: boot/sign-in screen (desktop), connection, plugin wiring, probes | `main.ts` |

Each UI area depends on `pa-client-core` and on no other area: one area opens another's panel
through `Panels`, plays a sound through `PlaySound`, asks for a reload or sign-out through
`AppControl`, takes the next world click through `WorldClickClaim`, opens Matrix through
`OpenMatrix`.

The architecture invariants of `AGENTS.md` carry over unchanged. The server simulates and the
client renders and presents. Animation frame phase stays client-side. A client sends intent and
never truth. What was a Colyseus schema field is now a replicated component, and
`PROTOCOL_VERSION` is now `pa_proto::PROTOCOL_ID`.

## Status

Measured end to end on 2026-12-02 (release builds, a copy of the dev world, two accounts):
native and browser clients side by side, both seeing each other.

**Works, verified with screenshots:**

- **Sign-in.** Browser: `/login` → the WASM client → connect token with the cookie → `/ws`. Desktop:
  the boot screen (server, password, TOTP step, admin-token register, provider pairing), the
  remembered bearer on the next start, **Log out** revoking the bearer on the server
  (`/desktop/signout`, the old bearer answers 401 afterwards) and restarting into the sign-in screen.
- **The world.** uponu drawn complete (ground, walls, decals, furniture with depth, the map image,
  animated furniture), walking by click/double-click, other players, agents arriving over `/feed`
  and sitting down — their monitor switches on (`FurnitureOn` + the catalog's `on_state`), pets
  wandering, chat bubbles and the chat log, the HUD, menus, Settings, the Space/zone list.
- **Travel** to `raceway` and back without a reconnect (no curtain), and the next start lands in
  the last zone (`pa-last-zone` in the browser, the session file on the desktop).
- **A race**: board a kart, the setup panel, start, the lights, seven karts with the computer
  drivers, standings and the "back on track" rescue; the engine note and the beeps through
  `PlaySound` / `EngineNote`.
- **Admin overlay** for the admin account, the character editor and the Assets panel.
- **Sound.** One gate (`ViewerSettings.sound_on` / `volume`): WebAudio in the browser, the shared
  `pa-audio` engine on the desktop (`pa_client_core::audio::AudioEngineRes`, also the engine the
  Mumble UI uses; `PIXEL_RS_NO_AUDIO=1` leaves it out).

**Server essentials** (unchanged from the earlier steps): one public port (`/ws` relays to
lightyear's loopback endpoint), the GET gate as an allow-list (sign-in routes, `/health`, `/pkg/`),
connect tokens only for a session with the account in the token's encrypted user data and a random
netcode key per process, one lightyear room per zone, components written only when they differ (a
still world replicates nothing).

**Client CPU** (release, `PIXEL_RS_PROBE` `cpu`, `/proc/self/stat`). Every schedule runs on the
single-threaded executor (`SingleThreadedSchedules` in `pa-client/src/main.rs`; rendering stays
pipelined on its own thread): the multi-threaded one woke six compute threads a few hundred times a
frame, which cost more than the systems did. CPU per frame, measured unthrottled
(`PIXEL_RS_NO_VSYNC=1`, so the number is the frame's cost, not the compositor's pace), before →
after: uponu with pets walking **14.4 → 5.3 ms** (63 → 82 frames/s on top), a still zone
(`fliptest`, 10 frames/s idle tier) **14.2 → 6.5 % of a core**, driving a race **16.7 → 9.9 ms**.
(The integration run's vsync'd figure, 52 frames/s at 31-46 % in uponu, was taken before this and
has not been re-measured with vsync: the session's screen was locked, which holds a vsync'd
window at about one frame a second.)
`PIXEL_RS_EXEC_MULTI=1` brings the old executor back for comparing; `--features trace` writes a
Chrome trace of every system. The browser build (headless Chromium, software GL) measured 2.3 %
main-thread busy standing in uponu — not comparable, headless throttles its frames.

**Replication rate.** Every zone replicates at 20 Hz. lightyear 0.31 has ONE send interval per
server (`ReplicationMetadata` is a resource; `ReplicationSender` is a marker with no settings), and
replication only runs when the fixed tick ran, so a per-zone 60 Hz like Node's race rooms would
mean a 60 Hz tick for every zone. It is not needed for smoothness here: the Node client eased
towards the last patch (which decayed the drawn speed 20 times a second), while lightyear
interpolates between two buffered snapshots, so a kart at 20 Hz moves at constant speed. The race
simulation itself steps at 60 Hz on the server.

**Not done / known gaps** (versus the Phaser client):

- **Desktop video calls** need the `calls` feature (off by default): the prebuilt libwebrtc and a
  clang++ at least as new as the one it was built with —
  `LK_CUSTOM_WEBRTC=<dir> cargo build --release -p pa-client --features calls`; GIO is linked by
  SONAME (`pa-client/build.rs`). **Not built yet:** libwebrtc a545de4 ships a hermetic libc++ that
  needs clang 21, and this machine has clang 19 (webrtc-sys refuses at build time). Without the
  feature a desktop call shows a notice. The browser
  build uses `livekit-client`'s UMD bundle, copied next to the WASM by `scripts/rust-web.sh`.
- **The WASM bundle is 46.7 MB** (15.0 MB gzipped), down from 164 MB: `--release` builds the
  `wasm-release` profile (`opt-level = "s"`, fat LTO, one codegen unit, no debug info, panics
  abort) — 80.1 MB out of rustc — and `wasm-opt -Os` takes it to 46.7 (38 MB of it code, 8 MB data).
  `wasm-opt` is not a dependency: the script uses `$WASM_OPT`, one on the PATH or the repo's
  `node_modules/.bin`, and skips the pass without one. The server sends the file uncompressed;
  serving it gzipped/brotli is the next third.
- **No system keyring** for the desktop bearer: a 0600 file in the config directory.
- **No self-update** for the native build, by decision: the connect token carries the server's
  protocol id, a mismatch keeps the client out of the world, and the card links the `rs-latest`
  release page (`pa_client_core::app::RELEASE_PAGE`).
- **Free rotation is not drawn** (quarter turns count for collision only); see the renderer.
- **Wayland** runs through XWayland (`x11` feature only); the clipboard works on both (arboard's
  X11 plus smithay-clipboard with `dlopen`, no Wayland headers needed).
- **The emulator files** (`/jsdos/`, `/emulatorjs/`) are served from `client/public` behind the
  session gate, as Node serves them — not on the public allow-list.
