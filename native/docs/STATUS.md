# Native client: status (2026-11-30)

The honest state of `native/`, the Rust desktop client that talks to the unchanged server. Written
after the final audit round and the integration round. **Headline: everything that can be proven
without a window is proven; no window has ever been opened, so every windowed behaviour, every macOS
behaviour and every real-service interop (Murmur, LiveKit, a real Matrix homeserver) is unverified.**
Nothing was committed or pushed. Nothing outside `native/` was edited, except the two scripts
`scripts/build-native.sh` and `scripts/run-native.sh` and `.github/workflows/native-macos.yml`, which
are new, untracked files.

## 1. Verdict in one table

| Question | Answer |
|---|---|
| Does it build and pass its own checks? | Yes on Linux x86_64: release build, `clippy -D warnings`, `cargo test --workspace` (exit 0 at integration), `check-tls.sh`. Two small edits came after that test run (see 4.3). |
| Does it join the real server and draw the world? | Yes, headless: `--smoke` joined `uponu` on an isolated server, 0 decode reports, frame matches the independent reference build at 1.00000. |
| Does it meet the resource budgets? | Yes, in the **headless** probe (see 3). The windowed loop (`App::wake_cycle`) has not run, so the budgets are **not proven for the shipped path**. |
| Is it at parity with Electron? | 669 of 802 audited feature IDs verified (83 %). 133 are open, partial or need a human; none of the 133 is counted as done. |
| Anything verified on macOS? | No. Not built, not run. CI workflow installed, never run. |
| Calls (LiveKit)? | In the default build since 2026-12-02 (owner decision, OPEN-APP-7); `--no-calls` builds without the engine. The engine passed gate S3 (two native clients in one room of a local `livekit-server`); a call started from the app in a window has never been made. |

## 2. Parity matrix per spec area

Counts are from the final audit (each auditor ran the crate suites and, where useful, an isolated
server). "Verified" means a test, fixture, oracle or run carries the ID and passed. Fixtures come from
the TypeScript original (`native/oracle/*`), including a live differential oracle for `pa-shared`
(23 of 23 at 1000 random cases each).

| Area (spec) | Verified / total | Crates | Evidence | Not verified (summary) |
|---|---:|---|---|---|
| wire (WIRE-01..53) | 39 / 53 | pa-wire, pa-net, pa-scene | SDK-recorded transcripts replayed offline, `session_fake` tests, 84 s live test, smoke | join-failure/kick paths as executed by the window; section 8.2 live probes (SIGTERM, kill -9, 13 MiB close, race patch rate); IDs 09, 23-27, 30, 32, 34-36, 41, 48 have code but no test carrying the ID |
| http (HTTP-01..44) | 39 / 44 | pa-net, pa-assets, pa-ui-boot, pa-shell, pa-platform | routes, TOTP cycle, GET gate, TV tickets, 3 join failures, setPassword 4100, smoke request log through a logging proxy | real OS keychain, TOFU on a real platform, 7-day session, proxy asymmetry (HTTP vs socket), forbidden-route guard only covers pa-net |
| render (RENDER-01..55) | 50 / 55 | pa-render, pa-drawlist, pa-motion, pa-assets | quad-by-quad geometry vs Phaser captures from headless Chromium; 37 + 111 + 78 tests | windowed resize/HiDPI/occlusion/backpressure; perf overlay shows constant zeros (see 5); pixel match at zoom 1.5 is 1.2 % (uponu) to 13.7 % (Monza) off Chromium, not the 0.1 % bound |
| scene (SCENE-01..73) | 49 / 60 | pa-scene, pa-app | behaviour, input and hit fixtures, conference/meeting-area state machines, audio synthesis within -60 dB of Chromium | two input bugs in the window host (5); `--zone` ignored; zone-travel executor path; conference media; windowed idle |
| sharedlogic (SHAREDLOGIC-01..39) | 37 / 39 | pa-shared, pa-media, pa-motion, pa-ui-hud | 96 unit tests, fixture suites regenerated from live TS and re-run (only random placement uids differed), constants compared both ways, 23/23 oracle | editor-only shared deps (36), `locked: null` decoding (39) |
| ui (UI-01..92) | 80 / 92 | pa-kit, pa-ui-*, pa-app | egui_kittest/AccessKit tests across kit, boot, hud, menus; live boot flow | everything that needs a real window (bar, popovers, docks, HiDPI, IME); key-up and pointer-up gating bug; iframe panel is a helper window (DEV-13); self-update on a real release |
| mumble (MUMBLE-01..59) | 50 / 59 | pa-mumble, pa-voice-ui, pa-audio, pa-platform | byte equality with the real TS `MumbleSession` over TLS against a scripted fake; in-process fake server; ERLE 56.5 dB; limiter within 0.3 dB | real Murmur 1.4 / 1.5; real hardware and macOS/Windows audio; global hotkeys and tray on real sessions; several small defects (5) |
| conference (CONFERENCE-01..111) | 84 / 111 | pa-conference, pa-call | controller tests (21/21), scripted capture and screen backends, SFU-level join tests | **calls not in the default build**; real camera, mic, screen capture; audio-panel changes do not reach a running call (5); guest page is a browser surface (DEV-20) |
| matrix (MATRIX-01..103) | 89 / 103 | pa-matrix-session, -model, -timeline, -ui | matrix-sdk mock homeserver, TS-recorded fixtures, kittest | no real Synapse; video player missing; file drop missing; "Unlock/Verify" link in timeline rows is a no-op toast; GIFs not animated |
| editors (EDITORS-01..75) | 58 / 66 | pa-admin, pa-editor, pa-assets, pa-media | 8 scripted editing sessions vs TS, art encoder vs Chromium, live save/refuse/copy/delete, admin live test | editor widget wiring for size/track/canvas has no UI test; TV dialog never run end to end with a real file chooser; one `gif_hostile` test is borderline on time |
| arcade (ARCADE-01..60) | 48 / 60 | pa-arcade, pa-webhost | 15 + 32 + 11 + 14 tests, live lobby/saves/allow-list against a real server, node tests of the page script | **js-dos, EmulatorJS, pointer lock, scancodes and IPX never ran in a real webview**; quit does not save |
| shell (SHELL-01..60) | 46 / 60 | pa-shell, pa-platform, pa-app | private-bus D-Bus tests (tray, notifications, keyring), time-tracking tests, packaging smoke | macOS entirely; window size/min-size differs from spec; Matrix notifications cannot reveal the window |
| **Total** | **669 / 802** | | | |

"Needs a human" is the whole of section 6 plus every row above that says real window, real hardware,
real service or macOS. The 133 non-verified IDs are not all defects; many are exactly that.

## 3. Measured resources against the budgets

Re-measured on 2026-11-30 on this machine (AMD Radeon 780M, Vulkan/RADV, Linux 7.3.5). Release binary
built 14:35. Method: `native/scripts/resource-check.sh` (`--perf-probe`: the real scheduler and loop
into an **offscreen 2560x1440 target**, isolated servers stopped by PID), 30 s windows, and
`native/scripts/measure-smoke.sh` (/proc CPU and PSS).

| Scenario | CPU of one core | PSS | Frames drawn in 30 s | Budget | Result |
|---|---:|---:|---:|---|---|
| Still world, nothing animating in view | 0.0 % | 103.7 MB | 0 | near 0 %, < 150 MB | pass |
| uponu at spawn (fountain animates in view) | 0.2 % | 105.1 MB | 150 | informational | |
| Animated: MOCK=8, 6 typing agents + 2 pets | 1.6 % | 105.3 MB | 1284 | <= 5 % | pass |
| Same, window hidden | 0.07 % | 105.1 MB | 0 | near 0 % | pass |
| `--smoke` (draws every virtual frame; upper bound) | 0.67 % over 15 s | 101.5 MB | 400 | informational | |

Against Electron (figures given by the owner for this machine: about 48 % of one core, about 570 MB
PSS standing in a zone): the native probe is roughly 30x lower on CPU in the animated case and about
5.5x lower on memory. **The Electron figures were not re-measured now**; no Electron instance was
running and starting one was out of scope.

Caveats that matter more than the numbers:

- These runs drive the headless `Driver`, not `App::wake_cycle`. The windowed loop, a real swapchain,
  compositor occlusion, the Wayland 1 s redraw-backpressure rule and a real 2560x1440 surface are
  **unmeasured** (OPEN-APP-1). The budget is therefore **not proven for the shipped path**.
- PSS is the world alone (no Matrix, Mumble or call). A call build links libwebrtc and will be larger;
  not measured.
- The release binary is 819 MB on disk (this machine's profile keeps debug info); the AppImage is
  65 MB. File size was not a budget.
- The binary under test predates later edits to ten `pa-app` source files (Matrix host, dock,
  egui layer, perf, fonts). A rebuild was not done for this document, so the numbers describe the
  14:35 binary.
- The smoke reference match was 0.96 once on a fresh world (first run, 12 s) and 1.00000 on every
  other run (including mine today). Cause unknown, see 5.

## 4. How to build and run

### 4.1 Prerequisites

Linux x86_64 with the system Rust 1.100 toolchain, `pkg-config`, system libopus (Linux uses it; macOS
and Windows use the bundled build via cmake), and for the arcade helper WebKitGTK 2.54 headers at
build time and WebKitGTK at run time. No sudo and no system package is installed by any script.

### 4.2 Commands (from the repository root)

```
scripts/build-native.sh                 # release build -> native/target/release/pixel-agents-native
scripts/build-native.sh --check         # clippy -D warnings, whole test suite, TLS/GTK check
scripts/build-native.sh --package       # Linux AppImage (macOS: .app + .dmg) -> native/target/package
scripts/build-native.sh --no-calls      # without the LiveKit engine (no libwebrtc, no glib)
scripts/run-native.sh --smoke           # headless proof: join, decode 30 s, write a PNG, exit code
scripts/run-native.sh                   # the windowed client (never run here, see 5)
```

Helpers under `native/scripts/`: `smoke.sh`, `resource-check.sh [port]`, `measure-smoke.sh [port] [s]`,
`check-tls.sh [--no-calls]`, `test-server.sh` (isolated server start/stop by PID), `fetch-webrtc.sh`,
`vendor-emulatorjs.sh`, `package-appimage.sh`, `package-macos.sh`, `xtarget.sh`.
Smoke exit codes: 0 ok, 2 corrupt patch, 3 join refused. The smoke PNG is
`native/target/smoke/smoke-1400x813.png`.

### 4.3 State of the checks

- Release build, `clippy --workspace --all-targets -D warnings` (also `pa-app --no-default-features`
  and `--features livekit`), `cargo test --workspace --no-fail-fast` (exit 0), `check-tls.sh` (default
  and `--calls`): green at the integration step.
- Two small edits came after that full test run. The 52 `pa-app` unit tests and clippy were re-run;
  the full workspace suite was not.
- The audit re-ran the crate suites independently (pa-wire, pa-net, pa-assets, pa-scene, pa-arcade,
  pa-call, pa-shared, pa-ui-*, pa-motion and others) and saw them pass, with two exceptions noted in 5
  (a flaky live test and a borderline timing test).
- The AppImage (65 MB, contains `pixel-webhost`) was smoked on the earlier build; it was rebuilt
  afterwards and not re-smoked.
- Server contract: unchanged. No entry in `OPEN.md` asks for a server change.

## 5. Defects and gaps found by the audit (not fixed by this document)

Ordered by how likely a user is to hit them. "Read" means found by reading code, not reproduced,
because no window can be opened.

**Major**

1. **A released key can stick** (read). `pa-app/src/window.rs` gates key-up like key-down, so holding W,
   focusing the chat field and releasing W leaves the avatar walking. The scene is right; the host
   mapping is wrong. Fix: always forward key-up.
2. **A drag can stick** (read). Pointer-up is dropped when it lands over egui or outside the window, so
   the camera keeps panning with no button down.
3. **Audio-panel changes do not reach a running call**: `apply_audio_settings` and `set_threshold`
   have no caller; Volume, Mic sensitivity and Threshold during a call do nothing.
4. **Matrix notification click does not raise the window** on Linux: the Matrix session builds its own
   notifier, whose click flag nothing polls.
5. **Matrix gaps**: no video player (chip click saves instead; the code comment cites a deviation that
   does not cover it); a dropped file does nothing (only the picker sends attachments); the
   "Unlock/Verify" link in an undecryptable row shows "Not available in this build yet".
6. **Join-failure, kick and zone-travel paths have no test through `exec.rs`.** The boot controller
   and the scene both react to the same failure, so `reload()` can run twice; the Kicked card relies on
   the boot controller alone.

**Minor but real**

- Sign-out may not revoke the bearer server-side: the POST task and the local token clear race.
- The disk art cache is opened under the literal account name `"account"`, so all users of one install
  share a cache, contradicting what `pa-assets` promises.
- A bearer whose keychain write failed stays in memory.
- The perf overlay (F8) formats correctly but `perf_numbers` is never written: it would show zeros.
- Two HUD buttons at bottom-left of the smoke PNG draw as tofu boxes (DEV-APP-8 lists emoji as known;
  the cause was not traced).
- Mumble: join/leave notifications are sent silent and tagged (TS: audible, untagged); the own mute
  toggle from tray, hotkey, top bar and M key is not logged; activity-log times are UTC; the volume
  dropdown has a 175 % step that the TS lacks (and a test pins the wrong table); channel and user row
  tooltips are missing; Super cannot be recorded as a hotkey on Linux/Windows.
- The window opens at 1400x813 with a 480x320 minimum; the spec says 1280x800, no minimum, and the
  `#14161c` clear colour is not set.
- `--zone` is parsed and ignored in windowed mode; `pa-viewer-char` is written and never read back.
- The zone-locked status line has an empty message.
- Calls: popup mic/camera icons start off; filter cards have no preview image; the popup position is
  saved and never restored; hot-plug does not refresh device lists; a denied microphone shows no OS
  hint; M does not toggle while a call is still connecting.
- The user's Mumble settings (`mumble.json`) are not imported from the Electron profile.
- Quit does not upload an arcade save (the same as Electron, but DEV-AR-5 overstates it).
- Matrix pictures are first-frame only; the user card opens at a fixed position (the media
  overview's "Load older messages" loads a page since 2026-12-02); `DEV-APP-22` and the `matrix_host.rs` header are stale (the code now
  runs encryption, attachments and downloads).
- `iframe` URL check accepts `HTTPS://`; the TS prefix test does not. No fixture, no DEV row.
- Flaky tests: `pa-ui-menus/tests/live.rs` failed 1 of 5 runs on a decode report (OPEN-NET-1, a server
  race the TS SDK also hits; the test treats it as fatal); `pa-media gif_hostile` 5000-frame bound
  took 10.1 s in a debug build against a 10 s limit; the smoke reference match was 0.96 once.
- Windows: no AppUserModelID is set; no installer. Windows stays "resolves, not compiled".

## 6. What could not be verified on this machine (macOS first)

No compositor exists that is not the owner's session, so **no window has ever been opened**
(OPEN-APP-1). Everything below is unverified for that reason or because the service is absent.

**macOS (nothing has run)**: the build, the Metal path, the `.app`/`.dmg`, ad-hoc signing and
Gatekeeper, Keychain token storage, the dock icon and badge, tray, notifications, TCC prompts for
microphone, camera and screen recording, ScreenCaptureKit, Accessibility for global hotkeys, the
WKWebView arcade helper, IME, Retina, CoreAudio, close-hides-window (DEV-SHELL-1) and the updater
refusal. The checklist to walk through on a Mac is `native/docs/MACOS-CHECKLIST.md`; the CI job
(`.github/workflows/native-macos.yml`) has never run.

**Linux, needs a real session**: winit window, resize, HiDPI, occlusion and the Wayland backpressure
rule, windowed CPU and PSS; egui-winit input, IME and focus; popovers, docks, bar layout; tray hosts
(GNOME with and without the appindicator extension, KDE); XDG portal file picker and global
shortcuts; Secret Service round trip; real audio devices and hot-plug; real camera and screen capture;
the helper window and the js-dos / EmulatorJS engines in WebKitGTK (pointer lock, scancodes, IPX over
WebRTC, mixed native/Electron matches).

**Services**: Murmur 1.4 / 1.5; a real LiveKit call (the default build has no engine); a real Synapse
(thread counters, join by alias, accepting a DM); a real native release for the updater; a real
Electron profile for the import.

**Windows**: only dependency resolution (`xtarget.sh`); nothing compiled.

## 7. Follow-ups that are the owner's call

1. **The repository working agreements still say there is one client.** `CLAUDE.md` (AGENTS.md) states
   "build on the existing stack, Colyseus + Phaser, don't introduce a parallel engine" and
   "keep the client a renderer". `native/` is a second client with its own engine by owner decision; the
   rules need a carve-out or a pointer to `native/docs`, and the `mmo-readiness` skill does not know
   `native/`. This effort edited neither.
2. **Calls are part of the default build** (decided by the owner 2026-12-02; it was off because
   libwebrtc brings glib, glib-sys, gobject-sys and gio-sys, OPEN-APP-7). `check-tls.sh` allows
   exactly those four and only through libwebrtc; `scripts/build-native.sh --no-calls` is the build
   without them. The AppImage takes GLib from the host and does not ship it (the reason is in
   `package-appimage.sh`). Every first build needs `fetch-webrtc.sh`, which the front doors run.
3. **Commit and push**, which also makes the macOS workflow run. Nothing is committed.
4. **A real Mac and a first walk through `MACOS-CHECKLIST.md`**, plus a Windows CI (`ci/windows.yml` is
   a draft).
5. **A release feed for the native updater** (Q9); until one exists the updater is tested only against
   a mock.
6. **Pixel parity at the default zoom** (DEV-DRAWLIST-6): accept, or invest in matching Chromium's
   rasteriser tie-breaks.
7. **The video player and file drop for Matrix**: build them, or record them as deviations.
8. **Vendor the EmulatorJS engine and a pixel-webhost** in the packages (the helper is found only next
   to the executable or via `PIXEL_WEBHOST`). Since 2026-12-02 (owner decision) the ordinary build
   does both: `scripts/build-native.sh` builds `pixel-webhost`, puts it next to the client binary and
   fetches the engine; `scripts/run-native.sh` builds a missing helper and points it at the engine.
   `--no-webhost` builds without. The helper's window has still never been opened by the author.
9. **Ownership of the 133 open IDs and the defects in section 5**: fix, or promote to DEV rows.

## 8. Every entry of OPEN.md

`native/docs/OPEN.md` is the source of truth (301 entries: deviations `DEV-*`, open items `OPEN-*`,
the owner decisions and the server observations in its own sections). The list below carries each
entry's ID and its first clause so nothing is missing from this document; read OPEN.md for the reason,
the spec references and the evidence. Owner decisions of 2026-11-27: no bug-for-bug parity (defects are
fixed and recorded as DEV rows); data directory `pixel-agents-native`, app id `org.pixelagents.native`;
build-time downloads are allowed and hash-pinned into `native/target/tools`; the macOS CI is installed.
Server observations (no change proposed): HEAD requests bypass the GET allow-list; `GET /tv/...` sends
an ETag but never answers 304. Reproduced quirks: none. Owner actions pending: release feed (Q9), a real
Mac, Windows CI, other-target std (Q15), build-prep downloads (Q16).

| ID | Entry |
|---|---|
| DEV-01 | The render loop sleeps between frame boundaries instead of drawing every vsync and sleeping after 120 idle frames; pixels at any drawn instant are the same |
| DEV-02 | Accumulators run on a virtual 60 Hz game clock: frame timing equals the TS on a 60 Hz display, not on 144 Hz |
| DEV-03 | Loading-phase HTTP fetches time out after 30 s (TS: none, can hang forever) |
| DEV-04 | Kart driver's figure origin is reset after driving (TS draws it half a frame low forever) |
| DEV-05 | A late ref image wakes the loop and repaints (TS does not wake a sleeping loop) |
| DEV-06 | No stale pet badge or warp overlay when a pawn's sheet is missing |
| DEV-07 | Art still in flight draws nothing (TS draws Phaser's `__MISSING` placeholder) |
| DEV-08 | Meeting share link is built from the server origin (Electron builds `app://bundle/meet/...`, which is broken) |
| DEV-09 | Text in input fields is shown in logical order while editing (no bidi in egui's TextEdit); everything displayed is bidi-correct |
| DEV-10 | Text metrics and glyph rasterisation differ from Chromium; chrome geometry is compared with a per-text-run tolerance; emoji come from one bundled font on every OS |
| DEV-11 | Screen-reader support is below Chromium's DOM tree; floor: every control named, new chat lines announced |
| DEV-12 | Arcade cabinets run in a separate helper window (`pixel-webhost`), not an in-page overlay; Linux needs WebKitGTK at runtime ... |
| DEV-13 | In-world `iframe` actions open in a helper window (or the system browser when WebKitGTK is missing), not an embedded side panel |
| DEV-14 | First native Matrix login is a new device; the Electron IndexedDB crypto store cannot be imported |
| DEV-15 | Global shortcuts on Wayland are bound through the GlobalShortcuts portal; the accelerator becomes a suggestion; without the portal hotkeys work only while focused |
| DEV-16 | Linux OS trust comes from the system CA bundle (rustls-platform-verifier), not Chromium's NSS user database; a certificate trusted only in NSS reaches the TOFU prompt |
| DEV-17 | TURN-over-TLS inside libwebrtc does not consult the fingerprint store |
| DEV-18 | Native data directory `pixel-agents-native`, app id `org.pixelagents.native`; the Electron directory is read once for import and never written or locked |
| DEV-19 | Hidden window on platforms without occlusion events (Wayland, Windows): hidden is inferred when a requested redraw is not delivered within 1 s ... |
| DEV-20 | The guest meeting page is a browser surface; the native client never shows it |
| DEV-21 | Conditional, only if gate S7 fails: camera background filters are unavailable; the picker disables every card except `none` and states the reason ... |
| DEV-22 | The join path has timeouts: 30 s each on the matchmake POST, the WebSocket connect and the wait for JOIN_ROOM, ending in a stated error with a retry (TS: none ... |
| DEV-23 | Depth ties are broken deterministically (depth, then kind, then id) instead of by Phaser's history-dependent stable sort |
| DEV-24 | A horizontal-only wheel event does not zoom (TS zooms in) |
| DEV-25 | Sprint "Stage %" shows the real percentage (TS divides by 100 twice) |
| DEV-26 | Alert chimes match an agent to the viewer by ACCOUNT id, so an owner whose display name differs from the login id hears their own agents (TS compares the display name ... |
| DEV-27 | The password generator draws each character uniformly (rejection sampling); the TS maps `byte % 56`, so the first 32 characters of the alphabet are slightly more likely |
| DEV-ADM-1 | The meeting-rooms table prints `Created`/`Expires` in UTC (`Nov 27, 2026 14:05 UTC`); the TS uses the host's locale and zone, and the standard library has no zone |
| DEV-ADM-2 | `Copy link` copies `<server origin>/meet/<slug>` (not `location.origin`, which is `app://` on the desktop) ... |
| DEV-ADM-3 | A list answer for a tab the user has since left is dropped (the web client rendered it into whatever tab was open); the role select ... |
| DEV-ADM-4 | The spec text says the password alphabet has 54 characters; `generatePassword.ts` has 56 (`A-Z` without I and O, `a-z` without l and o, `2-9`) ... |
| DEV-SHELL-1 | Closing the window on macOS hides it (the session, the voice connection and the `workStatus` heartbeat keep running and a reveal needs no reload) ... |
| DEV-SHELL-2 | A booking type the API names that happens to be an inherited object property (`constructor`, `toString`) is an unmapped type, i.e. `working` while running ... |
| DEV-SHELL-3 | A date the TimeTracking API sends with a trailing `[Zone/Name]` annotation is read as the date before it. `Date.parse` answers NaN for it ... |
| DEV-SHELL-4 | RESOLVED, no deviation: the zone named in a query parameter is spelled as V8/ICU spells it (`Asia/Calcutta`) through `dates::v8_zone_name` ... |
| DEV-SHELL-5 | `Date.parse`'s legacy spellings outside the ES date-time format (`2017-1-8`, a one-digit hour) are not read (NaN equivalent: no time) ... |
| DEV-SHELL-6 | The 60 s poller does not start a refresh while the previous one still runs (the TS ticks regardless and may overlap two refreshes on a slow VPN) |
| DEV-SHELL-7 | The TimeTracking password is an OS secret-store entry (`timetracking-password`), not the ciphertext file `timetracking-secrets.bin` ... |
| DEV-WH1 | In the cabinet, a 2xx that is not a ZIP (a login page, a proxy error) is `server outdated` with the "isn't a game bundle" message ... |
| DEV-WH3 | An EmulatorJS ROM is downloaded once: the page only probes `HEAD /rom/<file>` for the status, the helper keeps that one download (`romcache.rs`, one entry, 256 MiB cap ... |
| DEV-WH2 | The helper's web view has no profile (incognito): js-dos's OPFS bundle cache never exists, so the Electron growth path (one bundle copy in OPFS per launch ... |
| DEV-PLAT-1 | A left click on the tray icon on Linux reveals the window (`Activate`); the status item does not set `ItemIsMenu`, so a host with a separate menu gesture keeps it ... |
| DEV-PLAT-2 | Notification clicks are routed on Linux only (the `default` action, one waiter thread per notification, at most 16 at a time) ... |
| DEV-PLAT-3 | The TS drops a notification title or body after 120 or 500 UTF-16 units and may leave half a surrogate pair, which the OS shows as U+FFFD ... |
| DEV-PLAT-4 | Importing the Electron token and TimeTracking password works for Linux (`v10` fallback and `v11` through the Secret Service, locked items skipped) and, unverified ... |
| DEV-PLAT-5 | The Linux launcher badge is the Unity `LauncherEntry` signal; the macOS dock badge and the Windows taskbar overlay are not implemented (`DesktopBadge` records the count ... |
| DEV-PLAT-6 | The tray availability probe asks the session bus through zbus instead of running `gdbus` (the answer table is the same; `gdbus` need not be installed) |
| DEV-PLAT-7 | On Wayland the portal has no per-shortcut unbind, so `unregister` stops delivering an id but the compositor keeps the binding until the session ends |
| DEV-TEXT-1 | A tab character is laid out as parley lays it out (a narrow gap), not as CSS `tab-size: 8` (to the next multiple of eight spaces); the oracle corpus leaves tabs out |
| DEV-TEXT-2 | `dir=auto` follows Chromium, not UAX #9 P2: a strong character inside an isolate (LRI/RLI/FSI ... PDI) decides the paragraph direction (recorded on 276 strings) |
| DEV-TEXT-3 | Bold and italic are synthesised from the single regular face (bundled FS Pixel Sans has no bold or italic); strike and underline come from the font metrics |
| DEV-TEXT-4 | Strokes and halos of world labels are drawn by swash (a 1 px outline stroke; a gaussian halo with sigma = blur/2) and not by canvas ... |
| DEV-TEXT-5 | The glyph atlas holds four 1024-square pages; when full it is cleared and every layout made before must be refreshed (`TextSystem::is_stale`/`refresh`) |
| DEV-TEXT-6 | Map text labels in the `sans-serif` and `serif` families resolve through the system collection; the shipped bundle has no such face ... |
| DEV-TEXT-7 | World text is rasterised by swash, not Skia: against Chromium's canvas the box is identical and the ink within a pixel (centroid within 1 px ... |
| DEV-RENDER-1 | The cull reads the camera of the frame being drawn; the TS reads `worldView` as left by the PREVIOUS `preRender` (at most one frame stale) ... |
| DEV-RENDER-2 | A static whose depth ties a furniture piece is drawn BELOW it, always (first-load order). The TS flips that tie after a live `buildStatic` (pushed map ... |
| DEV-RENDER-3 | Semi-transparent texels are stored premultiplied as `round(c*a/255)`, blended `ONE, ONE_MINUS_SRC_ALPHA` ... |
| DEV-DRAWLIST-1 | Name labels, chat bubbles and the kart prompt are rasterised once through pa-text into standalone textures and drawn by the world batcher 1:1 on screen (whole-pixel ... |
| DEV-DRAWLIST-2 | The name label's halo is pa-text's marker halo (gaussian, sigma = 0.1 x font px, two passes) standing in for `text-shadow: 0 0 3px #000` twice ... |
| DEV-DRAWLIST-3 | Two placed images with the same `imageId` and different `src` each show their own file; the TS texture key is `img_<imageId>` ... |
| DEV-DRAWLIST-4 | A character whose sheet is not registered draws nothing at all: no body ... |
| DEV-DRAWLIST-5 | `marker_resolution(NaN)` is 1 where `Math.max(1, Math.min(16, Math.ceil(NaN)))` is NaN |
| DEV-DRAWLIST-6 | OPEN, measured, not a defect of either side. Where a texel boundary falls EXACTLY on a pixel centre, which neighbour the rasteriser samples is a float tie ... |
| DEV-DRAWLIST-7 | RESOLVED. The geometry capture of render.md 8.3 exists: `crates/pa-drawlist/oracle/capture-geometry.mjs` drives the real client build in headless Chromium against an ... |
| DEV-DRAWLIST-8 | A head marker's box is up to one pixel wider than Chromium's at some zooms (pa-text lays the emoji out at 7.5 px with an advance of 10.2 where Chromium measures 9.36 ... |
| DEV-DRAWLIST-9 | A map label in the `monospace`, `sans-serif` or `serif` family is compared by its ANCHOR only (the middle of its bottom edge, within a pixel ... |
| DEV-DRAWLIST-10 | A translucent pixel can differ by one level from the web client's (SwiftShader and the GPU round the product differently; render.md 8.4 item 1, DEV-RENDER-3) ... |
| DEV-DRAWLIST-11 | pa-render finding, not fixable from this crate. Phaser snaps a quad's vertices (`Math.round`) when the COMBINED matrix is an identity (`TransformerImage`: `cmm[0] === 1 ... |
| DEV-DRAWLIST-12 | pa-text finding, worked around here. Phaser 4.2.1 sizes a `Text` from the INK of its test string `/MÉqgy` (`actualBoundingBoxAscent` and `Descent` ... |
| DEV-DRAWLIST-13 | An object whose alpha is EXACTLY 0 is not submitted (Phaser's `willRender`: a spawning pet at timer 0, a bubble at timer 0, a warp overlay at p = 0) ... |
| DEV-DRAWLIST-14 | Not covered by the geometry oracle, said plainly. (1) A 3-row legacy character sheet, and a 16 px wall set: neither is bundled or served by the isolated server ... |
| DEV-SHARED-1 | A wire `CharacterSpec` is read raw (never normalised through `resolveCharacterSpec`, as in the TS) but an entry whose spec has no frame ... |
| DEV-SHARED-2 | `entry_for` answers `None` where the TS builds an entry full of NaN (a turned piece whose extent is not finite, i.e. a NaN or infinite `angle`) ... |
| DEV-SHARED-3 | A ground cell whose `tiles` entry is missing (a layout shorter than `cols*rows`, which the server never sends) is the `#FF00FF` error tile; the TS reads `undefined` |
| DEV-SHARED-4 | `turnedExtent` of an oblique angle differs between V8's fdlibm and the system libm only in the last bit of `cos`/`sin` ... |
| DEV-SHARED-5 | `ArcadeGame::max_players` is a `u32` and saturates at 4 294 967 295 where the TS keeps any finite double |
| DEV-MEDIA-1 | Settles render.md 8.4 item 1. `decode_png` returns STRAIGHT RGBA; the 2D-canvas premultiplied round trip (what the web client's atlas readback shows) is the opt-in ... |
| DEV-MEDIA-2 | The television packer scales a frame with an area average on premultiplied alpha, not the browser's "high quality" smoothing ... |
| DEV-MEDIA-3 | Stills the packer opens: PNG (own decoder), JPEG, WebP, BMP, ICO. Not opened: AVIF, HEIC, TIFF, SVG (the browser does AVIF and SVG) ... |
| DEV-MEDIA-4 | PNG colour chunks follow Skia's rules as measured in Chromium 156 (iCCP > sRGB > cHRM+gAMA > gAMA alone, a gAMA of 43182..=47727 left untouched, cHRM alone ignored ... |
| DEV-MEDIA-5 | The GIF decoder is cost- and memory-bounded where the TS is not. The TS allocates `w*h` of the image DESCRIPTOR before decoding (4 GiB for a hostile 65535x65535 ... |
| DEV-MEDIA-6 | The segmenter's golden masks are MediaPipe's float confidence (CPU/XNNPACK delegate, IMAGE mode, 256x256 input) of the vendored tasks-vision 1.0.1 ... |
| DEV-MEDIA-7 | `tv_frame_rect(i, frame_w, frame_h, cols)` takes `usize`/`u32`, so the TS's `cols = 0` (which yields `NaN` coordinates ... |
| DEV-MEDIA-8 | The 50 MiB picture gate also exists on the PATH: `pack_picture_file` refuses on the file's length before reading and caps the read at the limit + 1 (the TS refuses on ... |
| DEV-AUDIO-1 | Chimes, reaction jingles and race one-shots sound each note at its own pitch from its first frame ... |
| DEV-AUDIO-2 | The microphone safety limiter is a feed-forward compressor shaped after Chromium's `DynamicsCompressorNode` at `micGraph.ts`'s settings (threshold -6 dBFS, hard knee ... |
| DEV-AUDIO-3 | On Linux the device pickers list ALSA's `default`, `sysdefault:*`, `hdmi:*` (and PipeWire/Pulse names where present), not the raw `hw:`, `plughw:`, `front:` ... |
| DEV-MOTION-1 | The virtual game clock never feeds Phaser's smoother a zero raw delta. In the TS a window focus (or the document becoming visible) calls `TimeStep.focus`/`resume` ... |
| DEV-MOTION-2 | When the world is settled the application may call `Loop::settle` instead of running the ~114 empty idle frames the TS runs between the 6-frame grace and the sleep at ... |
| DEV-MOTION-3 | A character's animation phase equals the TS's but its discrete frame can change one 1000/60 ms step earlier or later at a boundary that is an exact multiple of the step ... |
| DEV-MOTION-4 | A ref image that lands after its first draw wakes a slept loop (`WakeSource::RefImage`); the TS schedules the 50 ms repaint without waking ... |
| DEV-MOTION-5 | OPEN, not a deviation: at a zoom other than 1 the scheduler stops asking for frames when a pawn is within 1/16 screen px of its target (`interp::visible_change`) ... |
| DEV-MOTION-6 | `anim::WarpPhase` carries any non-empty `matrixEffect` string (`Other`), as the TS does: it holds the loop busy, runs the timer and re-seeds on change ... |
| DEV-MOTION-7 | `sceneBusy` lives in pa-motion (`idle::BusyInputs`, `scene_busy`); the scene folds its entities in with `note_*` ... |
| DEV-KIT-1 | A dialog primitive answers Enter only when it is the TOPMOST modal. `ui/dialog.ts` puts one window-level Enter listener per open primitive ... |
| DEV-KIT-2 | The `.pa-x` close chip's cross is drawn as two strokes, not typed as U+2715: FS Pixel Sans has no U+2715 (nor U+2630, U+2605 and the other symbols CLAUDE.md names) ... |
| DEV-KIT-3 | Docked windows change width at once when opened, closed or dragged; the 0.18 s ease of the game area (`index.html`) is not reproduced ... |
| DEV-KIT-4 | The emoji eye on the password reveal button is written with VS16 (`👁` + U+FE0F). A bare U+1F441 is text-default ... |
| DEV-WIRE-1 | When a collection field is replaced as a whole (`state.pets = new MapSchema()`) ... |
| DEV-WIRE-2 | An array position above 2^18 (262 144) in a patch drops the frame. The JS decoder would assign into a sparse array of any length; pa-wire allocates the gap ... |
| DEV-WIRE-3 | A frame the decoder cannot read (truncated value, a primitive type it cannot decode, an array index out of range) is dropped whole ... |
| DEV-WIRE-4 | A second `ROOM_STATE` on a decoder that already holds a state (a resync) replaces the tree and returns the events between the old and the new mirror (`Removed` for what ... |
| DEV-WIRE-5 | `ViewerIdentity` gained `protocol_known: bool` (additive). The version gate does nothing when `viewerIdentity.protocol` is not a number (wire.md 4.4) ... |
| DEV-WIRE-6 | `StateEvent::Changed` names only the fields this build reads, so it can carry an empty list (the JS `onChange` fires for any change ... |
| DEV-NET-1 | A 403 (disabled account, registration off) and a 429 on `/desktop/token` show the server's own text (`This account has been disabled.` ... |
| DEV-NET-2 | A drop with a reconnectable code (1001/1005/1006/4010) makes ONE immediate attempt with the reconnection token and then ends in the overlay and the `/health` poll ... |
| DEV-NET-3 | The bearer is attached only to URLs on the configured origin. `serverFetch` adds it to ANY absolute `http(s)` URL it is handed ... |
| DEV-NET-4 | Request timeouts, chosen (the TS sets none): connect 15 s, idle read 60 s (a slow steady transfer or a patient poll is never cut off, only silence) ... |
| DEV-NET-5 | A client message whose frame would exceed the server's 12 MiB limit is not sent; the session reports `SessionEvent::SendRefused` and stays up ... |
| DEV-NET-6 | A room socket that delivers nothing, not even the server's ping (every 3 s), for 20 s is dropped as an abnormal close and takes the drop path (one reconnect attempt ... |
| DEV-NET-7 | HTTP is HTTP/1.1 only (ALPN `http/1.1`) with no `Accept-Encoding` and the user agent `pixel-agents-native/<version>` ... |
| DEV-NET-8 | Proxies: reqwest reads `HTTP(S)_PROXY`/`ALL_PROXY`/`NO_PROXY` (and the OS settings on macOS and Windows) ... |
| DEV-NET-9 | `trusted-certs.json` is written atomically (temp file, rename) with the hosts in sorted order; Electron overwrote in place in insertion order. The same file loads in both |
| DEV-NET-10 | An SSO disconnect whose request throws shows `Could not disconnect.`; the TS lets the rejection go unhandled and shows nothing |
| DEV-NET-11 | The decoded room state is shared, not copied: the session task decodes under a lock and publishes `SessionEvent::State(events)` ... |
| DEV-NET-12 | `JoinOptions.arrive` is a `bool` (the matchmake body's `arrive`), not the zone string pa-scene's `Restart` intent carries ... |
| DEV-ASSETS-1 | A sheet URL in `characterSpritesLoaded`, `petSpritesLoaded` or `playerAvatar` is fetched only when it is an absolute path on the server (`/art/...`) ... |
| DEV-ASSETS-2 | A re-announced sheet whose `?v=<hash>` URL is already registered is not fetched again (the TS refetched every entry of every re-broadcast, through the browser cache) ... |
| DEV-ASSETS-3 | The runtime atlas has a page cap (8 pages of 1024^2; the TS had 4 and shared none of them with text). Past it a frame is not packed and its piece is not drawn ... |
| DEV-ASSETS-4 | Art that a message carries as pixel rows instead of a URL (`characterSpritesLoaded` entries without `url`, a `playerAvatar` with `data` ... |
| DEV-ASSETS-5 | A ref image whose path is the furniture atlas's image or the file of a registered tileset is that picture and is not fetched a second time (the TS fetched ... |
| DEV-ASSETS-6 | Packing is deduplicated by content for every picture (the TS did it only for pixel arrays: a sheet cell packed from an image consumed a fresh rectangle every time the ... |
| DEV-ASSETS-7 | A fetched picture that declares more than 8 Mpx is refused before any decoder sees it (the TS decoded whatever the browser could); the largest art in the repo is 2000x367 |
| DEV-ASSETS-8 | A placed image whose fetch failed is not asked for again within a second (the TS asked at every static rebuild ... |
| DEV-ASSETS-9 | The coalesced 50 ms repaint after a ref or placed image lands is silent while the loading phase runs: the phase draws once ... |
| DEV-ASSETS-10 | A sheet frame size outside 1..=4096 in a message falls back to the 16x32 default (the TS would divide by a zero frame width and cut `Infinity` columns) |
| DEV-ASSETS-11 | The disk cache is new: `/art/<kind>/<id>?v=` is used without a request, everything else under `/assets/tiled`, `/art/effect` ... |
| DEV-SCENE-1 | `silence_race` also forgets the previous synced kart position. The TS keeps `soundPrev` ... |
| DEV-SCENE-2 | The start-light beep fires on the pair (lamps, green), not on the lamp count alone. In the TS the third red lamp and the green both read `lit == 3` ... |
| DEV-SCENE-3 | The arrival pick (`editZone {id, arrive}`) names the zone the room RESOLVED (`zoneList.current`, `SceneView::zone`). The TS reads `currentZone()` ... |
| DEV-SCENE-4 | `meetingRoomToken` and `meetingRoomLeave` carry `{source?, col, row}` and no `name` key. The TS spreads the stored conference record, so `name` rides along ... |
| DEV-SCENE-5 | A double click is the 350 ms / 20 px rule unless the host supplies a click count (`InputEvent::PointerUp::click_count`, 0 = none; winit gives none) ... |
| DEV-SCENE-6 | The pointer leaving the world view clears the hover (`InputEvent::PointerLeave`); the TS has no leave handler and clears on the next in-canvas move |
| DEV-SCENE-7 | `chat` with an empty `from` is shown as `?` (the TS: `from ?? "?"`, and the decoder cannot say "absent" from "empty") ... |
| DEV-SCENE-8 | The scene owns the camera and the host gives it no `&Camera`: `Scene::on_input(ev)` replaces the scaffold's `on_input(ev, &Camera)` ... |
| DEV-AR-1 | The world keyboard comes back on EVERY path that ends the arcade: a refused `open` never took it, a dissolved lobby (`closed:true`) restores it ... |
| DEV-AR-2 | Leave aborts the download (`Intent::AbortContent`), forgets pending save loads and accepts a new open at once ... |
| DEV-AR-3 | A save over 4 MiB is never sent (logged); the server could not store it and over 12 MiB it would cost the session |
| DEV-AR-4 | Dismissing a busy notice sends no `arcadeLobbyLeave` (the server ignores a Leave from a non-member) |
| DEV-AR-5 | `Arcade::persist_all` asks every running js-dos cabinet for a snapshot so an orderly zone switch or quit saves; the TS discards the game |
| DEV-AR-6 | The host answers a helper's content request only for the file of the game that cabinet was opened for and for that game's own save row ... |
| DEV-AR-7 | The armed (`⚠`) and done (`✓`) delete buttons keep the kit's icon-button glyph colour; the TS tints the glyph `#f0a0a0` / `#7fbf6a` ... |
| OPEN-AR-1 | RESOLVED: a game file over about 11.9 MiB was refused with 413. `Content` now has an optional `more` flag (absent on the wire when false ... |
| OPEN-AR-2 | Not verified: mixed native/Electron multiplayer (N1) and cross-device saves (S2) need captured fixtures; the window itself (js-dos in WebKitGTK, pointer lock, scancodes ... |
| DEV-HUD-1 | A chat `http(s)://` match that is only a scheme plus trailing punctuation (`http://.`) stays plain text ... |
| DEV-HUD-2 | A chat line stamped with a time `Date` cannot hold (NaN, beyond +-8.64e15 ms) shows the current time; the TS prints `NaN:NaN` |
| DEV-HUD-3 | Online list: a roster entry with a missing text field reads empty where the TS prints `undefined` ... |
| DEV-HUD-4 | Boards (`raceSeason`, `raceRecords`, `petScores`): a value that is not a finite number reads 0 where the TS prints `NaN` |
| DEV-HUD-5 | Timestamps are local time through `ChatState::local_hhmm` (a function the host installs; default UTC): this crate has no time-zone database. pa-app must set it ... |
| DEV-HUD-6 | The chat timestamp is the same size as the text (a rich-text span has no size); the TS draws it at 0.82 em. The sender is bold in the link colour as in the TS ... |
| DEV-HUD-7 | The television file chooser filters by extension (`tv_dialog::PICTURE_EXTENSIONS`: what pa-media decodes) where the TS asks for `image/*,.gif` ... |
| DEV-HUD-8 | The race panel's key help is a `keys ▸` / `keys ▾` toggle row, folded by default, instead of an HTML `<details>` ... |
| DEV-HUD-9 | Race HUD buttons name what they do for a screen reader (`More laps`, `Fewer computer drivers`, the tooltip of the gadget and speaker buttons) ... |
| DEV-BOOT-1 | Sign-out and "Change server" leave the room with a consented close BEFORE the sign-in screen shows (`Intent::SignOut` / `Intent::ChangeServer` carry the order: leave ... |
| DEV-BOOT-2 | A failed join that is not an auth failure or a private-zone fallback takes the loading overlay down at once ... |
| DEV-BOOT-3 | Field labels and the `or sign in with a password` separator are drawn as written; the TS draws them upper-case through CSS `text-transform` |
| DEV-BOOT-4 | `Developer tools` is kept on the sign-in screen and emits `Intent::ToggleDevTools`; pa-app decides what that opens natively (there is no web inspector) ... |
| DEV-BOOT-5 | The loading overlay and both curtains take the game-column rectangle as an argument (`views::show(ctx, c, column)`); the TS derived it from the docks' CSS variables ... |
| DEV-BOOT-6 | The version chip's click path needs an updater: `Intent::Update(UpdateRequest)` answers `Event::Update(UpdateEvent)`. Until pa-shell/pa-app provide one ... |
| DEV-BOOT-7 | One bearer key (`secrets::TOKEN_KEY`), as the TS has one token; the scaffold's per-origin `token_key` was dropped. Changing server through Settings clears it ... |
| OPEN-ASSETS-1 | Not compared with a recorded Electron request log: none exists. The fixtures hold the served art and the recorded routes ... |
| OPEN-ASSETS-2 | The store keeps the decoded source of every registered tileset, sheet and atlas (about 15 MB for `uponu`: the two wall sheets alone are 7.7 MB each when named) because ... |
| OPEN-ASSETS-3 | The pixels of an atlas page (gutter included) are checked against the source images here, not against Chromium's output ... |
| OPEN-ASSETS-4 | `TvLayer` is tested against a mock server only (bearer present, one request per picture, freed when unwanted, stale URL 404 retried by the next reconcile) ... |
| OPEN-ASSETS-5 | `providerCapabilities` (WIRE-21) is not art and is left to pa-scene; `AssetBridge` ignores it |
| DEV-MUMBLE-1 | In the running client each speaker's ring is the one in pa-audio's mixer source (80/250/500 ms, same constants) ... |
| DEV-MUMBLE-2 | A profile with no stored mic gain is marked as lifted at once (`pa-mb-gain-v2`), so lowering the boost below 4 is not undone on the next launch |
| DEV-MUMBLE-3 | An unreadable identity file shows its message ("certificate file could not be read — connecting as a guest") as a notice that stays ... |
| DEV-MUMBLE-4 | A user name, channel or host cut to its length ends before a half surrogate pair instead of with one (a Rust string cannot hold it) ... |
| DEV-MUMBLE-5 | A channel `position` is read as an `int32`; a negative one arrives as a 64-bit two's complement varint, which the TS read as 1.8e19 |
| DEV-MUMBLE-6 | A server that closes the TCP connection without a TLS close_notify is a close (and a reconnect), not a failure with the rustls message |
| DEV-MUMBLE-7 | The channel the ServerSync already answered permissions for is not queried again. The TS asks it too ... |
| DEV-MUMBLE-8 | A packet the Opus decoder refuses is skipped; the TS rebuilt that speaker's decoder, which cost the rest of the talk spurt |
| DEV-MUMBLE-9 | The terminator is queued on the same ordered queue as the frames, so it can never overtake one and a reopening gate cannot reset the sequence mid-spurt |
| DEV-MUMBLE-10 | A `Reject` whose type waiting cannot change stops the automatic reconnects: Murmur's `RejectType` 1 (wrong version), 2 (invalid user name), 3 (wrong user password) ... |
| DEV-MUMBLE-11 | The register hint is attached only to the refusal that answers the register request (the first one after it, cleared by a join, an ear, a notice clear ... |
| DEV-MUMBLE-12 | Audio from a session the roster does not know is dropped before it costs a decoder and a mixer source ... |
| DEV-MUMBLE-13 | NOT changed, recorded: the TS texts for `Reject` types 2-9 are off by one against Murmur's `RejectType` (it calls 2 "name already taken" ... |
| DEV-MUMBLE-14 | A burst that does not fit the mixer source's ring (more than its capacity, 500 ms, queued between two callbacks, e.g ... |
| DEV-CONF-1 | The voice threshold gates the microphone. `micGraph.ts` computed the gate (open while `threshold <= 0 \/\/ level >= threshold` ... |
| DEV-CONF-2 | A settings change no longer undoes an in-call device choice. `applyAudioSettings` compared the STORED device with what the call is on ... |
| DEV-CONF-3 | A screen share the OS or capture backend ended by itself is reported: `screen_on` becomes false and the button says `Share` ... |
| DEV-CONF-4 | The reconnect schedule of CONFERENCE-130 (`0, 300, 1200, 2700, 4800, 7000 x5 ms` ... |
| DEV-CALL-1 | The expiry line of a meeting room (`expires <date>`) is `YYYY-MM-DD` in the viewer's time zone; the browser's `toLocaleDateString` pattern has no native equivalent |
| DEV-CALL-2 | An unrequested disconnect reads `○ disconnected` in the call window and the popup; the TS said `… connecting` (state `connected:false` ... |
| DEV-CALL-3 | Expand and minimise keep the chat log, the People rows, the toast and the reaction effects ... |
| DEV-CALL-4 | The `· N people` subtitle follows the participant list and is empty with none; the TS kept the last count across calls |
| DEV-CALL-5 | `joinMeetingAreaVideo` also tears down a still-running call of ANOTHER area before starting the new one ... |
| DEV-CONF-5 | `backupCodec: true` has no counterpart (the Rust `TrackPublishOptions` has no such field) ... |
| DEV-CONF-6 | Camera list: V4L2 lists one device several times (a capture node, a metadata node, sometimes a second capture node, all under one name) ... |
| DEV-CONF-7 | The in-call speaker choice moves pa-audio's ONE output device, so Mumble, the chimes and the race sound follow it ... |
| DEV-CONF-8 | A remote video frame is converted to RGBA only when the slot is shown and the UI took the previous picture (`VideoSlot::wants_frame` ... |
| DEV-MXS-01 | A local error (a cancelled password prompt `Cancelled.`, `That message is no longer loaded.` ... |
| DEV-MXS-02 | Wording that speaks of a browser, a page, a tab or a reload says window, session or restart: the HTTPS-required refusal, `LOCKED_OUT`, the pending-wipe refusal ... |
| DEV-MXS-03 | The progress percentage of backup restore and key import is rounded to a whole percent (`33%`); the TS prints the float (`33.33333333333333%`) |
| DEV-MXS-04 | The device id a soft logout leaves behind is kept on disk (`device-id` marker beside the crypto store) ... |
| DEV-MXS-05 | matrix-sdk 0.20 has no bulk "restore everything from backup with totals" call and its key import reports the imported and total counts but not which keys it could not ... |
| DEV-MXS-06 | `Set up recovery` decides whether cross-signing needs uploading by asking the HOMESERVER, not the local store ... |
| DEV-MXS-07 | The SDK's own transient-error retry (up to 15 minutes inside a request) is switched off for the session's client ... |
| DEV-MENU-1 | The two Settings re-fetches (`GET /auth/oauth/link/status`, `GET /account/totp`) are issued when Settings OPENS and when an identity or settings application lands while ... |
| DEV-MENU-2 | The two-factor QR is drawn from the `otpauth://` URI the setup answer carries (`qrcode` 0.15.0, modules as rectangles) ... |
| DEV-MENU-3 | The zone settings dialog, once open for a zone, refreshes IN PLACE when `zoneMembers` arrives again (the answer to add/remove), keeping the drafts the owner was typing ... |
| DEV-MENU-4 | `ClientMsg::SetPlayerName` (anonymous viewers) is sent only when the viewer has no account; the native client has no anonymous mode ... |
| DEV-MENU-5 | `qrcode` brings the `image` crate with its default features (the workspace pin keeps them on); the QR is not drawn through it ... |
| DEV-ED-1 | Pixels are read and written EXACTLY. The TS reads a sheet through a canvas and writes it through one, and a canvas stores premultiplied 8-bit ... |
| DEV-ED-2 | The browser controls are house widgets: the Active, Rest, Feed & drink, Talk, Chase, Flee and Onion checkboxes are toggle chips (primary red when on) ... |
| DEV-ED-3 | `Edit pixels` opens the editor on the COMPOSED data (`Editor::open_composed`, after the quiet save) ... |
| DEV-ED-4 | The Assets panel's `Copy` names an unnamed skin by its id (the TS sent an empty name, which the server refuses ... |
| DEV-ED-5 | A template with no frame at all selects frame 0 (the TS computes `min(frame, -1)` = -1 and then reads `frames[-1]`) |
| DEV-ED-6 | `Export` is one intent carrying the sheet and the optional manifest (`Intent::Export {stem, png, manifest}`); pa-app asks where to write `<stem>.png` and `<stem>.json` ... |
| DEV-ED-7 | The reload after a successful save happens when the asset message that carries the new art has been applied (`assets_changed`), or after 250 ms at the latest ... |
| DEV-ED-8 | Only the primary button paints, erases, picks or selects on the canvas. The TS let a right or middle press paint exactly like a left one ... |
| DEV-ED-9 | The gallery view (`Editor::open_gallery`: tabs, cards, `＋ New`, the copy-from dialog, Delete with its confirmation and Reset without one) is built and tested ... |
| OPEN-ED-1 | Server defect, no change proposed. `avatarFromTemplate` answers with a `playerAvatar` whose sheet is not a URL: the stored row went through `cloneCharacterData` ... |
| OPEN-ED-2 | Not verified against Electron: pixel appearance. The house widgets are the kit's and the layout follows `#pa-chars` (26 rem, top right) ... |
| OPEN-ED-3 | The Export and Import dialogs, the clipboard and the window placement are pa-app's: the crate returns intents and has no file or window code |
| OPEN-ED-4 | A non-admin account's 403 on `POST /art/asset/...` is not exercised live: the only way to create a local account is the admin token, which makes every account an admin ... |
| DEV-MXM-01 | `compat::collate` is the root collation (UCA, three levels) for ASCII punctuation, digits, Latin letters with their accents, `ß` and case (lower before upper) ... |
| DEV-MXM-02 | A cut at a UTF-16 unit count (the 80-unit preview, the 120-unit file name) never splits a surrogate pair: it stops before the pair. The TS `slice` left half a pair ... |
| DEV-MXM-03 | The media cache is bounded (default 64 MiB, pictures counted as their pixels) with least-recently-used eviction; what leaves downloads again ... |
| DEV-MXM-04 | An undecryptable row's JS failure code is derived from the timeline's `UtdCause` (the Debug name of the variant) ... |
| DEV-MXM-05 | matrix-sdk 0.20 discards `unread_thread_notifications` of the sync response ... |
| DEV-MXM-05b | The counters merge as `sync.js:1105-1135` does, but stateless: an unencrypted room shows the server's counts (room and threads) ... |
| DEV-MXM-06 | `m.mentions.user_ids` goes out sorted (ruma holds a set), not in first-occurrence order. A set on the wire |
| DEV-MXM-07 | `is_falling_back: false` and an empty `m.mentions.user_ids` are left out by ruma; absent means the same by the spec |
| DEV-MXM-08 | Back-pagination of a room goes through matrix-sdk's event cache, which pages without `filter={"lazy_load_members":true}`; the TypeScript's `GET /messages` carries it ... |
| DEV-MXM-09 | A summary with `m.heroes: []` cannot be told from no summary (matrix-sdk keeps only a non-empty hero list), so an empty list falls through to the member-based name ... |
| DEV-MXM-10 | The names of departed members in `Empty room (was ...)` come in the store's order; matrix-js-sdk uses the order the member events arrived in ... |
| DEV-MXM-11 | A thread counts as participated when we wrote in it or the server says so. The TS read only the server's bundled flag and said `false` for a thread we had answered in |
| DEV-MXM-12 | The server's thread list uses the stable path `/_matrix/client/v1/rooms/{room}/threads` ... |
| DEV-MXM-13 | The room list preview ignores our own pending thread echoes (the TS counted them as thread candidates) and reads the event cache's loaded events, not the full timeline ... |
| DEV-MXM-14 | Names inside timeline rows refresh when the timeline changes, not when a member's name changes on its own |
| DEV-MXM-15 | Rooms with the same non-zero last timestamp order by room id; the TypeScript keeps the SDK's `getRooms` order, which this store does not have ... |
| DEV-MXM-16 | The names of the others typing are ordered by user id; the TypeScript uses `room.getMembers()` order (the order the member events arrived in) ... |
| DEV-MXM-17 | The own avatar (`OwnAvatar::resolve`) reads the presence event the state store holds for our own user ... |
| DEV-MXM-18 | The threads list without server list support creates both filters (`All`, `My`) with the stable names `related_by_rel_types` / `related_by_senders` ... |
| DEV-MXM-19 | The room list recomputes a room's row only when its part of a sync carries something a row shows (events, state, account data, a receipt, a changed counter) ... |
| DEV-TL-01 | `markdown::to_html` terminates on a line that is a block start but matches no block rule (a fence opener with words after the language ... |
| DEV-TL-02 | A formatted body that survives the sanitiser but has nothing visible in it (`<p> </p>`, only `<br>`) falls back to the plain body. The TypeScript draws an empty bubble |
| DEV-TL-03 | Enter does not send while an IME composition is running (nor in the frame that commits one) ... |
| DEV-TL-04 | pa-text spans carry bold, italic, code, strike, colour, link and mention only, so a formatted body is drawn without `<u>`, `<sup>` ... |
| DEV-TL-05 | Block structure of a formatted body is text, not boxes: paragraphs and `<div>`s are separated by one line break (the CSS has 0.4 rem margins) ... |
| DEV-TL-06 | The tooltip of a group time is `YYYY-MM-DD HH:MM` in local time; the TypeScript prints `toLocaleString()`, which depends on the browser locale |
| DEV-TL-07 | Text being typed in the composer is drawn by egui's own layout (DEV-09), so an emoji or a script FS Pixel Sans lacks shows as a box until it is sent ... |
| DEV-TL-08 | A text selection that spans rows is dropped when the set of drawn rows changes (a row scrolled in or out). The list is virtualised ... |
| DEV-TL-09 | The picture lightbox, the attachment confirm dialog and the delete confirmation are asked for by intent (`Intent::SavePicture`, `Intent::ConfirmAttachment` ... |
| DEV-MXU-01 | Join input that starts with neither `#` nor `!` is answered in the panel with `Enter an address like #room:server.`; the TypeScript shows the CORS sentence for it |
| DEV-MXU-02 | Accepting an invitation and joining by room id go through matrix-sdk's `POST /rooms/{id}/join`, not `POST /join/{id}` ... |
| DEV-MXU-03 | `createRoom` for a private group leaves `visibility` out (it is `private` by default; ruma skips the default). The body is otherwise the one of §3.3 |
| DEV-MXU-04 | The member snapshot is `Room::sync_members` then the joined and invited members of the store, not the one request `GET /members?at=<token>&not_membership=leave` |
| DEV-MXU-05 | A room whose name is empty or only white space is listed, labelled and drawn under its room id |
| DEV-MXU-06 | Escape belongs to the panel while keyboard focus is inside it, or while nothing holds the focus and the pointer is over it. The TypeScript listens on the panel element ... |
| DEV-MXU-07 | The compact layout switches at 460 px of panel width (23 rem at the 20 px rem of the house tokens), and `owns_focus` is only true while the window is docked |
| DEV-MXU-08 | The navigation frame (`pa-mx-view`) is held by the host as a JSON string (`nav::snapshot_json`) and survives zone travel (the process lives on) but not a restart |
| DEV-MXU-09 | The room list builds only the rows in view (one measured row height for the rest); the accessibility tree therefore holds the visible rows |
| DEV-MXU-10 | `Leave <name>?`, the file chooser of the profile picture and the room picture download are asked for by intent (`ConfirmLeave`, `ChangePicture` ... |
| DEV-APP-1 | `--smoke`'s "equals the pa-drawlist reference" is checked against an INDEPENDENT second build: a fresh `DrawBuilder` and `Renderer` draw the same scene snapshot and ... |
| DEV-APP-2 | `--perf-probe` is configured by environment (`PIXEL_PROBE_*`, see `probe.rs`), not by flags |
| DEV-APP-3 | The oracle's "still world" is `monza` with the camera dragged away from the spawn (`PIXEL_PROBE_DRAG=-1500,0`), not `uponu` at the spawn ... |
| DEV-APP-4 | Change in pa-drawlist (`furniture.rs`): an animated piece that is outside the camera's world view no longer asks the scheduler to wake the loop for its next frame ... |
| DEV-APP-5 | The updater reads the NATIVE feed only: GitHub releases of `davrux/pixel-agents` whose tag starts with `native-` (`updater::TAG_PREFIX`), through the LISTING endpoint ... |
| DEV-APP-6 | The updater's own HTTPS (self_update's reqwest) does not go through the TOFU verifier: it talks to GitHub with the system roots ... |
| DEV-APP-7 | One 1 s timer serves what cannot wake the loop: the tray's event queue, the notifier's click and a second launch's request to reveal the window ... |
| DEV-APP-8 | RESOLVED 2026-11-30: the app bundles the full Noto Color Emoji, Noto Sans Symbols, Symbols 2 and Math (OFL, `pa-app/assets/fonts`) ... |
| DEV-APP-9 | The `libwebrtc` pins in `scripts/webrtc.lock` are digests computed on 2026-11-30 from the release assets themselves; upstream publishes none ... |
| DEV-APP-10 | A hidden window (occluded, minimised, or a redraw not delivered within 1 s) applies patches at most every 250 ms and draws nothing ... |
| DEV-APP-11 | The viewer's `workStatus` and `voiceChannel` are remembered by the app (`hooks::Presence`) and re-sent after every join INCLUDING a restart into another zone ... |
| DEV-APP-12 | The Electron one-time import (SHELL-02, D26) runs at the first start of a window, before the boot flow reads what was saved: `import.rs` ... |
| DEV-APP-13 | The updater refuses to install a file whose release publishes no `sha256:` digest, or a digest of another algorithm (before: it installed unverified) ... |
| DEV-APP-14 | HTTP calls that fail on an untrusted certificate open the TOFU dialog like a room join does: the connection screen's probe, sign-in, register, TOTP, pairing ... |
| DEV-APP-15 | The tray's "Update to <v>?" is a two-button kit modal (`Update and restart` / `Later`; Esc and a click outside are `Later`) ... |
| DEV-APP-16 | The time clock panel (UI-87) is an egui window anchored to the top right, not a right-hand dock panel as in the TypeScript ... |
| DEV-APP-17 | The admin overlay (`/admin-site`, the Settings button) is hosted by `panels.rs`: calls run through `pa_admin::run_call` with the bearer ... |
| DEV-APP-18 | The arcade (UI-77) is hosted by `arcade_host.rs` over the `webhost` feature: catalog (public: no bearer, by the server's design) ... |
| DEV-APP-19 | `--smoke`'s picture check no longer rests on the reference build alone: the live world frame must also look like a world (at least 16 distinct colours ... |
| DEV-APP-20 | HTTP-38's seventh class, `emulatorjs/`, is located and reported (`Resource::EmulatorJs`), but it is optional in `Resources` (`missing` lists required classes ... |
| DEV-APP-21 | Voice preferences live in their own file, `voice-prefs.json` in the data directory (string to string, atomic write, bounded) ... |
| DEV-APP-22 | Matrix scope of this build. Executed: the session (login, discovery, soft and hard logout with the confirmation, retry now, strip, warning, crypto state), the room list ... |
| DEV-APP-23 | The world is the window minus the docks. The left (Matrix) and right (Mumble) dock take their width from the window and the world is resized to what remains and blitted ... |
| DEV-APP-24 | One flow decides about calls, and it is `pa-call`'s. `pa-scene` carries a call state machine of its own (it sends `meetingRoomToken`, `meetingRoomLeave` ... |
| DEV-APP-25 | `pa-conference`'s engine is behind the `livekit` feature (OPEN-APP-7). That feature now also enables `pa-conference/camera` (nokhwa ... |
| OPEN-APP-1 | The window has never been opened. `window.rs` compiles and its decisions are tested where they live (`sched`, `egui_layer`, `world`, `exec`, the key and size mapping) ... |
| OPEN-APP-2 | Wired in round 2 (2026-11-30), every one of them unverified in a window: Mumble voice and its right dock, the Audio popover, calls (controller, windows, kiosk dialogs ... |
| OPEN-APP-3 | The updater has run only against a mock feed that speaks the GitHub API over a socket. No real release exists to read, and the AppImage replace has run on a temp file ... |
| OPEN-APP-4 | `scripts/build-native.sh --package` produced `native/target/package/pixel-agents-native-0.1.0-x86_64.AppImage` (65 MB) on 2026-11-30 after the integration round ... |
| OPEN-APP-5 | Resolved by DEV-APP-12 (the import runs at start-up). Open: it has not been run against a real Electron profile with a keyring on this machine |
| OPEN-APP-6 | Resolved: Settings `Create` and `Edit` open the generator and the avatar editor (`editor_host.rs`). Open: the editors have not been seen in a window ... |
| OPEN-APP-7 | Decided 2026-12-02: calls are in the default build, glib is allowed through libwebrtc only, `--no-calls` builds without the engine; the AppImage uses the host's GLib |
| DEV-APP-26 | Hide to tray minimises on Wayland. winit 0.30.13 implements `Window::set_visible(false)` as a no-op on Wayland, so the hide did nothing visible there ... |
| OPEN-NET-1 | intermittent `unknown-ref` / `truncated` / `definition-mismatch` decode reports are a SERVER race, not a pa-net ordering or pa-wire decoder bug ... |
| DEV-APP-26 | The in-window hotkey fallback matches only accelerators the OS did not take ... |
| DEV-APP-27 | The Noise filter checkbox cannot be disabled by `pa-app` (`pa_voice_ui::MumbleView` has no "model not in the build" input, and that crate is not this one's) ... |
| DEV-APP-28 | The audio engine is started with `deepfilter_model` = the bundle's `deepfilter/DeepFilterNet3_onnx.tar.gz` when that file exists (`exec::engine_config`) ... |
| DEV-APP-29 | Per-member call volumes are stored in `prefs.json` as the JSON OBJECT `pa-conf-peervol` (name, else identity, to 0..1) ... |
| DEV-APP-30 | "Another modal is open" is a predicate of the application (`App::other_modal_open`): the modal stack (television, boards, confirmations, alerts, Matrix confirmations) ... |
| DEV-APP-31 | `Start fresh` bumps the namespace generation and then reboots the session by setting the identity to the anonymous one and back ... |
| DEV-APP-32 | The threads list (`LoadThreads`) runs `ThreadsVm::load` (once per room per run) and `ThreadsVm::threads` on a `ThreadsVm` built when the session is ready ... |
| DEV-APP-33 | The stored `Let others see when I'm typing` is handed to the open room model when it is attached and whenever the preference changes ... |
| DEV-APP-34 | A hidden window (DEV-APP-10) silences a sounding engine tone at once: `World::on_window_hidden` is the one place that puts the loop to sleep and returns the scene's ... |
| DEV-APP-35 | `SceneIntent::Reconnecting` executes nothing: the boot chrome's `Closed(ServerGone)` already shows the curtain and the session polls `/health` itself (first probe 1500 ... |
