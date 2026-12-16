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

**Looking exactly like the original** (`scripts/rust-ui-compare.sh`, parts in `tools/ui-compare/`, output in
`target/ui-compare/`; usage in the script's header). One world feeds both clients: a fresh Node server with no
agents, joined once per zone by the account `shots`, is the seed (pets off in it); the Phaser bundle runs against
a copy in headless Chromium (`native/tools/ui-compare/shots/*.mts`, 1600x900, scale 1) and `pa-client` (debug
build) runs against the Rust server on another copy, floating at 1600x900 on the monitor `PIXEL_BENCH_MONITOR` names, with
`WINIT_X11_SCALE_FACTOR=1` (XWayland would otherwise scale it by this desktop's Xft.dpi). Each shot has a recipe in
`tools/ui-compare/recipes.json` (probe steps, how to crop, `dynamic` for animation); the surface's rectangle on the
Rust side comes from the `dump` probe step, which writes every text, rectangle, image and egui area of that frame
(`probe_dump.rs`; it also adds `click <label>`, `hoverui`, `key`, `scroll`, `text`, `closeall`, `mark`; `probe.rs` adds `bevykey F8` — a key to bevy's keyboard input, which `key` does not reach — and `docks <left>,<right>`, the dock widths the bar is laid out inside, for `bar-tight`/`bar-squeezed`). A session that needs a state the others would change gets its own entry under `sessions` (`world-*`, `race-*`, `window`, `perf`, `bar-docks`). The result Crops: a popover whose position does not depend on its content uses `{"rect":[x,y,w,h]}` (the settings shots, because the text-based crop picked a wrong egui area once the popover was scrolled); a centred dialog has no `crop` at all, so it is cut like the reference (the browser's element screenshot rounds outwards, and egui snaps a window to whole pixels where the browser lays it out at fractions); an `area` crop within 1 px of the reference's rectangle is cropped as the reference. A popover now opens at the top like the original (`display:none` throws the scroll position away). A shot taken right after a rebuilt binary's first start can come back with the world instead of the popover (the click arrives before the panel exists): run it again.
is `side/<shot>.png` (original left), `diff/<shot>.png` and `report.json` (share of differing pixels, mean colour
distance, bounding box of the difference, sizes and positions), plus `compare.py zoom`/`rust-ui-compare.sh zoom` for
a magnified region of both.
The original draws its icons with the browser's colour emoji font, which egui cannot; `scripts/rust-emoji.sh` bakes
the emoji used in `rust/crates/**` (plus a few text symbols whose fallback glyph differs) into PNGs
(`pa-client/assets/emoji`, `pa-client-core/src/emoji_table.rs`) that `pa_client_core::emoji` draws as images. Rerun it
when a new emoji appears in the sources. Under the probe each picture also leaves an invisible text of its glyph, so
`click 💬` still finds it.

The admin sessions (`admin`, `admin-live`, `admin-unset`) seed the Rust side's own copy of the world with the rows the
original's page stub fakes (`admin_fixture` in `ui_compare.py`: accounts, the Vault/Lobby zones with their access lists and
zone admins, kate's two-factor, the arcade catalog via `ARCADE_CONTENT_DIR`, the sign-in override, and for `admin-live` rooms that
have not expired); the sign-in environment is a complete provider, because a real server answers nothing else. The `-live`
shots (`native/tools/ui-compare/shots/admin_live.mts`) change only what the stub states and no server can. `click` also
matches a text by substring as a last resort; `key` takes `ctrl+`/`shift+`/`alt+` prefixes and `text` turns a literal `\n` into
Enter. Known data differences that no seed can remove: the stub's cabinets (a real zone layout has none) and its owner row for an
ownerless zone.

## Layout

| crate | role | TypeScript counterpart |
|---|---|---|
| `pa-world` | layout model, art catalog, draw list; no engine | `shared/src/office` (data) |
| `pa-sim` | the simulation: engine, FSM, pets' behaviour tree, poses, tables | `shared/src/office` |
| `pa-race` | race, karts, helmets, championship tables | `shared/src/office/race*` |
| `pa-tiled` | Tiled import, furniture props, atlas bake, zone push | `server/src/tiled` |
| `pa-api` | HTTP: auth, OIDC, admin, art, feed, reports and messages of the Claude Code mod (`agent_mail`, which the Node server does not have), TV, arcade, prefs, stores | `server/src/*Api.ts`, stores |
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

**Client CPU and RAM, second pass** (release, `bench-rs.sh`, 30 s windows, 1280x800 window; cpu is
% of one core, run-to-run noise +-0.3 standing still and several points when figures move, so shares
and repeated runs count, not one number). Six changes kept, one dropped. Standing still, before ->
after: **7.5 -> 3.6-4.5 % cpu, 220 -> 129 MB PSS, 202 -> 114 MB private (USS), 60 -> 35 threads,
969 -> 270 wake-ups/s**; agents8 17.6 -> 8.8-9.6 %, agents30 18.3 -> 9.6-12.2 % (the first bench of
this tree, same binary, read 14.4 and 13.3 %); PSS 225 -> 134. RSS only falls 284 -> 206 MB: what is
left is library pages other processes map too, which PSS counts by share. (1) Task pools sized to need (`TaskPoolPlugin`,
compute 1, io 2, async 1; native only): threads 60 -> 49, still 7.5 -> 5.4 %; `par_iter` runs inline
with one compute thread. (2) Reactive pacing: `pace.rs` builds `reactive_low_power` (device events
such as raw pointer motion no longer wake the loop; nothing here reads them), and `vendor/bevy_winit`
is bevy_winit 0.20.1 with ONE line changed (header of its `lib.rs`): in reactive mode the
`RedrawRequested` that follows our own `request_redraw` no longer counts as a received window event.
It used to start a second full update and render 2-3 ms after every timer wake. Continuous mode still
counts it (on Linux it is what drives it), and so does the redraw that answers a `RequestRedraw` the
app sent itself: that is how bevy_egui delivers `request_repaint_after`, and without the exception a
mic meter, a GIF or the editor preview would tick at the idle tier's 10 Hz. Still 5.4 -> 4.4 %,
agents8 15.8 -> 9.1 % in that run. (3) One `ws-io` worker for aeronet's tokio runtime: 16 idle
workers gone. A cap on the `blocking` pool (`BLOCKING_MAX_THREADS=4`, 22 threads in all) was tried
and taken out again: every desktop HTTP request runs there and ureq has no timeouts by default, so
four hung requests would have stalled all the others. Without the cap the client idles at about 35
threads, 17 of them parked `blocking-` workers. (4) Art on the GPU only: the tiled sheets and every fetched character, pet,
effect and vehicle sheet use `RenderAssetUsages::RENDER_WORLD`, so the decoded RGBA is not kept in
`Assets<Image>`; the only CPU pixel readers (helmet down-sample, avatar picker) work on their own
images. PSS 218 -> 201 MB. (5) `pa-mem`: `early_process_setup` first in `main`, `spawn_upkeep` before
`app.run()` (glibc arena tunables, heap trim and page-out of clean executable pages at 20 s, 45 s,
then every 60 s): PSS 201 -> 164 MB. The page-out is `MADV_PAGEOUT`, not `MADV_DONTNEED`: the ranges
come from a `/proc/self/smaps` read a moment earlier, and PAGEOUT cannot lose data if a library was
loaded into such a range in between. (7) `[profile.release]` with thin LTO, no debug info, unwinding
panics (the server's tick guard needs them): still-scene PSS 164 -> 118 in every run against the
pre-LTO binary (3 runs each; 129 with PAGEOUT in (5)), cpu inside noise (still 3.6-4.5 against
3.7-4.1). Kept for the resident pages, not for speed. The symbol table stays (`strip = "debuginfo"`):
it is a third of the file (client 329 MB, 219 without) but is never loaded, so it costs no memory
(128.9 MB with it against 129.5 without), and without it a caught panic logs bare addresses. Not kept: (6) writing pawn sprites
only on change (`characters.rs`, `pets.rs`, `karts.rs`): A/B against the same binary gave
agents8 8.5 -> 9.2 %, agents30 11.2 -> 10.6 %, i.e. noise, so the edit was undone.
**The still scene draws 12.5 frames/s now, not 20.** The 20 were an echo: each timer wake ran one
update and then a second one 2-3 ms later, so about 8 of 20 frames were the same picture drawn twice
(about 212 intervals under 10 ms in 20 s). The real cadence is the idle tier's 10 Hz plus the
furniture-animation boundary frames, which is what the pace contract says; nothing that moves is
drawn less often (agents8 stays at 30-40 frames/s) and input is not late: window events still wake
the loop and a scripted `walk` moved the figure in the next shot. A panel that asks egui for timed
repaints still runs at the display's rate, as it did before (measured with the character editor
open: 12.4 frames/s and 3.8 % closed, 59.9 and 19.5 % open, 12.6 closed again); feeding egui's
requested delay into `pace.rs` instead is the next saving and is not built. Unverified for wasm: the
`pace.rs` change (shared code) and the vendored `bevy_winit` (the change is cfg'd out on wasm); the
wasm target is not installed here.

**Client CPU and RAM, third pass** (release, `scripts/rust-bench.sh --gate` and `--walk`, 2026-12-14, a 60 Hz
monitor under XWayland; cpu is % of the WHOLE machine, 16 cores, with % of one core in brackets; memory is RSS).
In day-to-day use the client had held 373-421 MB and rising, and a focused window drew 70-190 frames/s on a 60 Hz
output. Measured now against before (daily's "before" is the unchanged binary; the other three states had no
scenario yet and were first measured once (5) was in, so their "before" already includes it):

| state | before | now |
|---|---|---|
| daily (shown, not focused) | 1.12 % (17.9), 213 MB | 0.70 % (11.2), 136 MB |
| active (focused, avatar walking) | 2.67 % (42.8) at 92 frames/s, 153 MB | 1.58 % (25.3) at 60 frames/s, 137 MB |
| real session, 8 rooms, 10 min | 322 MB | 177-179 MB at every mark, 2.03 % (32.5) |
| 60 rooms opened in 25 min | 647 MB, rising | 206 MB, level from minute 15, 2.09 % (33.4) |

So the 2 % / 200 MB gate holds for daily and active, the real session passes on memory and sits ON the cpu line
(1.9-2.03 % across runs), and the 60-room walk misses memory by 6 MB. What did it: (1) motion is drawn on a
60 Hz wall-clock grid at most, on any monitor (`pace.rs`, `MOTION_HZ`), and input and egui repaints wait for the
armed wake instead of each running an update of their own (vendored `bevy_winit`: `input_waits`, `deferred_wake`).
Under XWayland nothing held a focused window to the refresh rate, and every pointer report ran a frame. (2) Matrix
pictures, avatars and GIF frames are Bevy images that live on the GPU only (`pa-ui-matrix/src/media.rs`); as
egui-managed textures each had two CPU copies and none was released when its room closed. (3) They stay under
`TEXTURE_BUDGET_BYTES` (32 MiB, least recently drawn out first, avatars exempt), timeline pictures are decoded at
1024 px and the viewer asks for the full one, a room's pictures go 30 s after it closes, and a picture is fetched
only near the viewport; the media cache holds 24 MiB and no second decoded copy. (4) A closed room's stream tasks
end with it (`room_vm.rs`); they had kept every room ever opened alive. (5) The mesh slabs are capped (vendored
`offset-allocator`) and `pa-mem` discards loader-owned pages.
**Open, none of it decided:** `pa-mem` also releases the executable's pages one by one (`MADV_RANDOM` plus
`posix_fadvise` in the first two passes), which measures 3 MB less RSS (180-187 against 183-188 MB) for about
3 400 disk reads on a warm start (5 without) and a first frame at 0.21 s instead of 0.12: a candidate for removal.
The heap still climbs about 0.27 MB a minute while NEW rooms keep being opened, which is either state per room
(bounded) or a leak; no run reopens rooms and none is longer than 25 minutes, so no leak is measured and none is
excluded. Dragging at the frame cap was checked by reading and unit tests, not with a real pointer, and no
day-to-day session has been read with `--attach` yet.

**The bench** (`scripts/rust-bench.sh`, engine in `tools/bench/`, replaces the lost `bench-rs.sh`; usage in the
script's header). It builds `pa-server`, `pa-client` and the fixtures in release into `target/perf`, starts a Rust server
on a copy of the dev world (zone uponu gets the default pet selection) and a bench account, starts the client signed in
with all of its data below `target/perf-work`, floats its window at 2548x1384 without taking the focus on the monitor `PIXEL_BENCH_MONITOR` names (a connector, or a
part of the monitor's description such as its serial, because Hyprland renames connectors when one is plugged in
again; unset, or matching no single monitor, the bench starts nothing), and
samples `/proc` over windows: cpu of the whole process and by thread name, frames and main-schedule passes
(the client writes them to `PIXEL_RS_STATS=<file>` once a second: `stats.rs`, no overlay), rss / pss / uss, the
largest mappings, threads, context switches, and how busy the rest of the machine was. A window on a locked session,
a sleeping monitor or a busy machine is marked invalid with the reason. `--gate` judges the process against cpu < 2 % of the WHOLE
machine (16 cores here, so 32 % of one core) and rss < 200 MB in three states. **daily**: agents8 plus Mumble connected (a fixture Murmur, nobody
talking, microphone off) and Matrix signed in and syncing (a fixture homeserver: 40 rooms, ten encrypted, 250 events
each, a new message every 20 s), panels closed, window shown and not focused. **active**: the same, held focused
with the own avatar walking (`PIXEL_RS_ACTIVE`), which must also stay at 62 frames/s or fewer. **real**: a restored
session on an account with 263 rooms (`homeserver --profile real`, a fake secret service so Matrix runs on its
sqlite stores), the Matrix and Mumble docks open, 8 rooms opened one after another (`PIXEL_RS_USE`), rss judged at
every mark of 10 minutes and cpu over the last 3. `--walk` is the long memory check: 60 rooms in 25 minutes, rss at
every mark. The fixtures are
`crates/pa-bench-fixtures` (nothing depends on it; its own processes, so their memory is not the client's). Mumble
reaches its server through the files the client reads (`mumble.json`, `comms-prefs.json`, `trusted-certs.json`),
Matrix through `PIXEL_RS_MATRIX_LOGIN`, because its access token lives in the OS keyring, which a bench has none of.
Nothing about the state is taken on trust: the client writes `mumble` and `matrix` into the stats file from its own
models, and a window is invalid unless both held at both ends of it; `--gate` refuses any scenario that is not
that state. `--scenario hidden` is daily on a workspace that is not shown. `--picture <dir>` takes four
deterministic pictures (the still world, Settings open, chat open after a chat line, after a scripted walk that
the server's own record of the figure's tile must confirm) and `--picture-compare <a> <b>` says per picture how
many pixels differ and where; `--attach <pid>` reads a running client and touches nothing.

**Server CPU and RAM** (release, `bench-rs.sh`, 30 s windows, % of one core). Five changes, each
kept only where its number moved past the +-0.3 noise. (1) Every Bevy task pool has one thread and
every schedule runs on the single-threaded executor (`one_thread_pools`, `SingleThreadedSchedules`
in `pa-server/src/main.rs`; nothing on the server uses a pool, the net systems are `.chain()`ed over
one `ResMut<WorldRes>`): the 8 compute threads woke 2900-4400 times a second for nothing. Server
alone, nobody connected: **3.53 → 0.93 %**, **4960 → 63 wake-ups/s**, 38 → 25 threads.
`PIXEL_RS_EXEC_MULTI=1` brings the old executor back. (2) aeronet's websocket runtime has one worker
(`ws-io`) instead of one per core: threads 25 → 13, no cpu change. (3) The loop sleeps 1/20 s instead
of 1/60 s (`LoopRate`, `run_loop`: Bevy's sleep-the-remainder runner, wait read per frame), and 1/60 s
only while a race zone is loaded; lightyear replicates only on its 20 Hz fixed tick, so the two extra
frames did nothing. 0.93 → **0.40 %**, 63 → 23 wake/s. Sim steps and lightyear fixed ticks now line up
in the same frame (`TickStats.mismatched`, logged at debug every 60 s): 8 mismatched frames in
2400 at 20 Hz (all at start-up) against 4791 in 7175 at 60 Hz (`PIXEL_RS_LOOP_HZ=60` pins the old
rate for comparing). (4) With no zone, no session and no link handshaking the loop idles at 10 Hz
(never lower: the tick clamps dt to 0.25 s): 0.40 → **0.20 %**, 13 wake/s; thirty fed agents with
nobody watching cost the same 0.20 %. (5) `pa-mem` (copied from `native/crates/pa-platform`):
glibc arena/mmap/trim tunables at start, and a pass at 20 s, 45 s and every 60 s that trims the heap
and drops clean file-backed pages of the executable (they return as minor faults). After the first
pass the server holds **PSS 52-58 → 19-27 MB, RSS 60 → 21-28 MB**, with a client connected and 30
agents fed 20.5 MB; a sample window that contains the 20 s pass averages the two. CPU did not rise
(client rows 0.9-1.2 %). Not kept: skipping the per-frame net systems when idle (run conditions on
`receive_commands`, `mirror`, `deliver`, `unlink_due`) measured 0.20-0.23 % empty against 0.17 %
without — inside noise.

Server rows with a client connected, before → after: still 4.76 → 0.90 %, agents8 4.63 → 1.20 %,
agents30 5.63 → 1.20 %, 57.7 → 27 MB PSS once the pass has run (the first 20 s keep the full
56 MB), threads 41 → 14, wake-ups 5600 → ~100/s. The world is unchanged: the same agents place and
walk in the shots, and a race zone still steps and takes input at 60 Hz (`tests.rs`). The
race-loop switch itself (`LoopRate` at 60 Hz while a race zone is loaded) is covered by the zone's
`tick_hz` test but was not driven with a real kart.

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
