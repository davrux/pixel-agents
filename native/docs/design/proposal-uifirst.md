# Proposal: UI-first native client (Slint owns the window, the world is a wgpu viewport)

Status: architecture proposal, 2026-11-27. **Nothing here is implemented.** Every crate version
below was checked against crates.io on 2026-11-27 (`cargo search` / `cargo info` / the crates.io
API); claims about crate internals marked *(read)* come from reading the downloaded 2026-11 source,
claims marked *(unverified)* are acceptance tests, not facts. Specs referenced as `wire.md` etc. are
`native/docs/spec/*.md`.

## 1. The thesis, and where it hurts

**Most of this client is not a game.** Measured on the TypeScript tree (non-test `.ts` lines):

| area | lines | what it is |
|---|---:|---|
| `matrix/` | 15 863 | chat client with E2EE, threads, media |
| `voice/` | 4 767 | Mumble panel, settings, mic graph |
| `ui/` + `screens/` | 4 730 | chrome, dialogs, sign-in |
| `conference/` + `meet/` + `media/` | 3 307 | LiveKit call UI, TV picture packer |
| `editor/` + `admin/` | 4 260 | pixel editor, admin overlay |
| `arcade/`, `timetracking/`, `desktop/` | 1 872 | panels |
| `desktop/src` (Electron main) | 4 659 | shell |
| **world**: `render/` + `art/` + `net/` + `shared/` + `scenes/OfficeScene.ts` | 9 990 | of which OfficeScene is partly chrome |

The world is about **a fifth** of the code. The specs say the same: of 802 inventoried features,
render (55) + scene (60) + sharedlogic (39) = 154 are the world; the other 648 are wire/HTTP plumbing,
panels, chat, voice, calls, editors, arcade and shell. A game engine that owns the window would make
the 80 % second-class (hand-rolled widgets, text input, scrolling lists, IME, accessibility). A GUI
toolkit that owns the window makes the 20 % a single custom element — and the world is the part
whose rendering rules are already fully specified (render.md) and need custom code under *any*
architecture, because Phaser's depth-sort history, premultiplication and culling formulas must be
reproduced by hand whatever draws them.

Where this stance hurts, stated up front and carried into the risk list (§17):

1. **Every world frame is also a UI frame.** The world is composited by the toolkit, so an
   animating world repaints the chrome too. Render-on-demand keeps this to the world's own
   cadence (3.3 Hz for a typing agent, display rate only while something moves), but at display
   rate the chrome's repaint cost is on top of the world's. Must be measured in phase 0 (§16).
2. **Positioned overlays at world coordinates** (name labels, bubbles, tooltip, kart prompt) are DOM
   overlays in the TS; here they are toolkit elements re-positioned on camera moves. Hundreds of
   them, moved every panning frame, is a cost the toolkit was not built for. Mitigation: cull to the
   viewport, and fall back to drawing labels in wgpu if the measurement says so.
3. **The toolkit's weakest widget is our biggest panel.** A Matrix timeline (variable-height rows,
   anchor-on-prepend, stick-to-bottom, rich inline text, text selection) is hard in every Rust
   toolkit. It is hard in Slint too (§4.3).
4. **The arcade and in-world iframe pages need a browser engine** no toolkit provides (§11).

## 2. Toolkit choice: Slint 1.19.1

Three candidates, judged on what the specs demand of chrome (ui.md, matrix.md §7): bidi
(`dir=auto` on remote text), colour emoji, IME, accessibility, render-on-demand, wgpu interop.

| | Slint 1.19.1 (2026-11-24) | egui/eframe 0.37.0 (2026-10-15) | iced 0.14.0 (2025-12-07) |
|---|---|---|---|
| model | retained, property bindings; redraws only when a property changes | immediate: every repaint re-runs all UI code and re-lays out all text | retained (Elm), redraw on message |
| text | parley 0.12 with `complex-scripts` *(read: i-slint-core Cargo.toml)* → bidi, shaping, font fallback | harfrust shaping and colour glyphs, but **no bidi**: `epaint/src/text/unicode.rs` says `TODO(emilk): heed bidi characters` *(read)* | cosmic-text (bidi ok) |
| IME | winit preedit/commit handled *(read: winitwindowadapter.rs:1672-1681)* | yes | yes |
| accessibility | accesskit dependency *(read)* | accesskit | not in a release |
| wgpu interop | `unstable-wgpu-30` feature: share our `wgpu 30` device, import a `wgpu::Texture` as an `Image`, rendering notifier *(read: graphics/wgpu_30.rs, api.rs:303)* | `egui_wgpu` paint callback, draws straight into the pass (best of the three) | `shader` widget |
| occlusion | backend skips drawing while `Occluded` *(read: winitwindowadapter.rs:994-1018, 1808)*; raw winit events via `unstable-winit-030` | eframe repaints on request | — |
| licence | GPL-3 **or** royalty-free desktop licence 2.0: requires the `AboutSlint` widget in an About screen, or a badge on the download page | MIT/Apache | MIT |
| maintenance | release two days ago | monthly-ish | **last release almost a year old** |

**Decision: Slint**, `renderer-femtovg-wgpu` + `unstable-wgpu-30` + `unstable-winit-030` +
`accessibility`, pinned with `=1.19.1` because both interop features are explicitly unstable.

- egui loses on bidi alone (Matrix messages and names are arbitrary remote text) and on cost
  structure: in immediate mode a world repaint at 60 Hz re-runs the Matrix timeline's layout code
  60 times a second. That is the opposite of the budget. Its paint-callback integration is better
  than Slint's, which is the one thing it would win.
- iced is attractive technically but a year without a release and no shipped accessibility is a
  maintenance bet this project should not take.
- Slint's retained model is the natural home for the `.pa-*` skin: the tokens in CLAUDE.md
  ("UI — one look for all chrome") become one `global Pa { … }` in `.slint`, and `.pa-btn`,
  `.pa-panel`, `.pa-seg`, `.pa-chip`… become components. `rem` = 20 px (ui.md) is a length constant.
- Licence: the repository is MIT. We take the royalty-free licence and show `AboutSlint` in
  Settings → About. That is an owner decision; it goes to OPEN.md before code depends on it.

## 3. The world viewport (wgpu 30.0.2)

### 3.1 Integration

The app creates the wgpu instance/adapter/device itself and hands them to Slint
(`BackendSelector::require_wgpu_30(WGPUConfiguration::Manual{…})`), so world and chrome share one
device and one queue. The world renders into an **offscreen `wgpu::Texture`** sized to the viewport
element in physical pixels; that texture is set as the `source` of an `Image` element filling the
world area. Slint composites it under the chrome. Cost: one extra full-viewport textured quad per
frame — negligible on any GPU; the real cost is item 1 of §1.

The world never sees Slint types: `pa-world` exposes `render(&mut self, &wgpu::Device, &Queue,
&TextureView, now_ms) -> Option<Deadline>`; the `app` crate owns the glue.

### 3.2 Renderer

A purpose-built sprite batcher, not a game engine: instanced quads, one pipeline for NEAREST
sampling and one for LINEAR (markers and TV, render.md §7), per-sprite tint multiply, premultiplied
blending, a REPEAT-addressed texture for the Matrix-rain/beam tile, a stable depth sort that keeps
the previous frame's order as Phaser does (render.md RENDER-25 correction), viewport culling with
the exact formula of RENDER-26 (placed images and text labels never culled). Atlas pages are
1024², packed at runtime exactly as `sprites.ts` does, including the mirror and 28 % seated shift
(render.md §3.8). PNG decode: `png 0.18.1` to straight RGBA8, then the premultiply-quantise step the
oracle settles (render.md §8.4 item 1). TV pictures: one texture per picture, LINEAR.

World-space text (map signs) and emoji markers (☕ 💧 💤 🏆 💫) are rasterised once per string
into the atlas with `swash 0.2.10` from two bundled fonts: `FSPixelSansUnicode-Regular.ttf` (from
`client/public/fonts`) and one colour-emoji font. Same glyph art on every OS — the TS cannot claim
that (render.md §7).

### 3.3 Render on demand

The TS keeps Phaser's loop awake while any pose animates (sharedlogic.md HIGH RISK; scene.md: "a
selected character keeps the render loop busy forever"). Native **deviates in scheduling, not in
pixels**: after each frame the world returns the earliest future instant at which any visible pixel
changes — next pose-frame boundary (`poseFrameMs`), furniture animation boundary, TV frame delay,
sip/warp/flicker clocks while active, interpolation still converging, kart motion (render.md §7
"Budget implications"). The app arms one `slint::Timer` (single-shot) for that instant and calls
`window.request_redraw()` when it fires. Input and room patches request a redraw directly. With
nothing animating the event loop blocks in the OS: **0 wakeups**. A typing agent at 300 ms cadence
costs 3.3 frames/s. Pixel output at any frame time equals the TS at that time, which is what the
oracle compares; the deviation (fewer frames) goes to OPEN.md.

Hidden: minimised or `Occluded` (winit event, available through `on_winit_window_event`) → the
world schedules nothing; Slint already skips drawing *(read)*. Networking, workStatus heartbeat,
Matrix sync and voice keep running (shell.md SHELL-55, §4.11). The two client clocks of render.md
§3.18 (raw frame time for phases, smoothed delta for accumulators) are reproduced; the smoothing
input is the real gap between rendered frames, clamped to 0.1 s (scene.md §7).

### 3.4 What lives in the viewport, what lives in Slint

The split copies the TS split, which is the point: whatever the TS draws on the canvas is wgpu;
whatever it draws as DOM over the canvas is Slint.

- wgpu: floor, walls, decals, furniture, characters, pets, effects, karts, TV pictures, placed
  images, map text, emoji markers, pet badges.
- Slint overlay layer (one `Rectangle` above the `Image`, children positioned from world→screen per
  scene.md §3.10 and sharedlogic.md §3.22): name labels, speech bubbles, tooltip, kart prompt,
  race HUD, perf overlay, loading overlay, curtains. The overlay model is a `VecModel` updated by
  the app only for visible entities and only when a screen position or text changed (the same
  "write text nodes, not innerHTML" lesson CLAUDE.md records for the race HUD).

If phase-0 measurement shows the label overlay over budget while panning, labels and bubbles move
into wgpu (text rasterised by swash) and only interactive overlays stay in Slint. That fallback is
designed in: overlays are produced by `pa-world` as plain data either way.

### 3.5 Input

Slint delivers pointer events on the viewport element via a `TouchArea`/`FocusScope`; the app
converts with the camera transform. Requirements from scene.md §7 that Slint does not give directly
and that the app handles from raw winit events (`unstable-winit-030`): physical key codes
(`KeyboardEvent.code` parity), button identity on release, repeat filtering by pressed-state
tracking, focus-loss key release, horizontal-only wheel quirk. "Typing in a text field blocks
hotkeys" is `FocusScope` ownership: the world's scope has focus only when no `TextInput` does.

## 4. The UI layer

### 4.1 Structure

One Slint window. Panels are components inside it, docked or floating, with the modal stack of
ui.md §3.15 implemented as an app-level stack (topmost receives input, lower layers inert, Esc and
backdrop semantics, the window-level Enter quirk reproduced). `PopupWindow` is used for menus and
popovers only. The conference "full window", Matrix and editors are panels, as in the TS.
Strings are copied verbatim from the specs into the `.slint` files; ui.md §3.22's payload table is
generated into Rust tests that check every chrome send.

### 4.2 Text, emoji, IME, bidi, accessibility

- Text: Slint's parley path (bidi, shaping, fallback). Fonts: FS Pixel Sans bundled and registered
  at start (ui.md: "load font at startup before the first frame"); colour emoji from the system
  (Noto Color Emoji / Apple Color Emoji) with the bundled emoji font as fallback. *(unverified:
  parley colour-emoji rendering through the femtovg-wgpu renderer — phase-0 test.)*
- `dir=auto` (matrix.md §7): each remote string is its own `Text`, whose paragraph direction parley
  detects; names inside a line are isolated by wrapping them in FSI/PDI (U+2068/U+2069).
- IME: winit preedit/commit through Slint `TextInput` *(read)*; tested with fcitx5/ibus on X11 and
  Wayland and the macOS input sources.
- Accessibility: accesskit via Slint for all chrome; the world viewport is one labelled image, which
  is what the canvas is today.

### 4.3 Matrix timeline (the hard widget)

Slint `ListView` virtualises a `Model`; the timeline model is fed by matrix-sdk-ui's `Timeline`
`VectorDiff` stream mapped 1:1 onto a `VecModel` (insert/remove/set), so a sync touching three
events updates three rows. Inline formatting uses Slint's `StyledText` (emphasis, strong,
strikethrough, code, link, underline, colour, lists, with a `link-clicked` callback *(read:
i-slint-common styled_text.rs, items/text.rs:252)*); block constructs it lacks (block quotes, code
blocks, tables) are composed as Slint blocks around `StyledText` paragraphs. HTML is sanitised with
`html5ever 0.40.1` into our own block/span tree and emitted as StyledText.

Honest gaps: (a) `StyledText` is built from its markdown parser, so our emitter must escape
correctly — a fragile seam; (b) text selection across messages is not available, only per-message
copy; (c) anchor-on-prepend and stick-to-bottom need our own scroll bookkeeping on `ListView`'s
`viewport-y`; (d) variable row heights are measured by Slint, and very long histories need the
model windowed. Each is a phase-2 acceptance test against matrix.md's scroll behaviours. If (c)
cannot be made exact, the timeline becomes a custom virtualised `Flickable` — still Slint.

### 4.4 Editors

The pixel editor's canvas is a second, small wgpu texture (the same batcher in NEAREST mode) inside
Slint, with the tools, palette and dialogs as Slint components. Image import/export: `image 0.25.10`
(PNG, JPEG with EXIF orientation applied by us, WebP, BMP), our own GIF decoder ported from
`gifDecode.ts` (golden fixtures, conference.md §2.K) rather than the `gif` crate, because byte-exact
compositing is a spec requirement. File dialogs: `rfd 0.18.0` (portal on Wayland, NSOpenPanel on
macOS). Clipboard: `arboard 3.7.0` (text + PNG images). QR for TOTP enrolment: `qrcode 0.15.0`.

## 5. Network core

### 5.1 HTTP and TLS — one client, one verifier

`reqwest 0.13.5` on `rustls 0.23.46` (latest stable; 0.24 is a dev pre-release), no cookie store,
bearer on every request, redirects per http.md §7. One `Arc<rustls::ClientConfig>` for the whole
process with a custom `ServerCertVerifier`:

1. delegate to `rustls-platform-verifier 0.7.1` (OS trust store: the system CA bundle on Linux — not NSS, which
   Chromium also consulted, an OPEN.md deviation — Security.framework on macOS, CryptoAPI on Windows — this replaces what Chromium did silently);
2. on **any** failure (expired, wrong name, unknown issuer — http.md §3 TOFU correction), compute
   `sha256/` + base64 of the leaf DER and look it up in the trust store keyed by hostname without
   port (shell.md SHELL-16/60);
3. if absent, block on a prompt delegated to the UI thread (Cancel default, exact text), and only
   remember an accept.

The handshake signature is still verified by rustls (`verify_tls12/13_signature` delegate to the
provider), which is the property http.md's HIGH RISK asks for. The same config is handed to the
WebSocket, Matrix (`ClientBuilder::http_client` with our reqwest client) and LiveKit signalling.
*(unverified: livekit 0.12.1 exposes no injection point for a rustls config in its signalling
client as far as its feature list shows — `rustls-tls-native-roots` / `webpki-roots` only. If none
exists, a self-signed LiveKit host cannot be trusted by fingerprint: OPEN.md item, risk R5.)*
HTTP cache: a small on-disk cache keyed by absolute URL with the three policies of http.md §7.

### 5.2 Colyseus client: written here

There is no maintained Rust Colyseus **client** for schema 5. `colyseus-schema 0.2.0`
(2026-08-28, 164 downloads total) targets `@colyseus/schema@4` and is a server-side port; it is not
used. `pa-colyseus` implements:

- matchmake POST (reqwest), WebSocket join with `_authToken`, JOIN_ROOM / ROOM_DATA / ROOM_STATE /
  ROOM_STATE_PATCH / LEAVE framing, reconnect token and close-code classification (wire.md);
- **a table-driven schema v5 decoder built from the handshake reflection**, binding fields by name
  (WIRE-49), never closing the session on a decode error, emitting per-collection
  add/change/remove as the scene needs (scene.md §7);
- messages via `rmpv 1.3.1` values, with a numeric accessor that accepts every msgpack number form
  including float64 for epoch-ms timestamps (WIRE-50); the `D4 00 00` undefined marker and map16
  handled explicitly; outgoing types are a closed Rust enum so an unregistered type (close 4002)
  cannot be sent;
- no timeouts on matchmake/connect/join, matching WIRE-51; any timeout we add is an OPEN.md
  deviation.

WebSocket: `yawc 0.5.0` (2026-10-22) because it implements **permessage-deflate**, which
`tungstenite`/`tokio-tungstenite 0.30.0` do not (their feature lists have no compression).
Deflate is not a correctness issue (the server only uses it if offered) but `layoutLoaded` is
923 KB raw vs 47 KB deflated on a race map (CLAUDE.md table). Fallback: tokio-tungstenite without
deflate. *(unverified: yawc client mode with a custom rustls config — phase-0 test.)*

Proof: an oracle harness in `native/tools/oracle` (Node, read-only imports of `@colyseus/schema`
from the repo's `node_modules`) records real handshake + patch bytes from an isolated server
(`MOCK=8`, `wire-load.mts` pattern) and the JS-decoded state after each patch; Rust tests decode the
same bytes and diff the state. Probes 13-17 of wire.md are run here, not assumed.

## 6. Matrix: matrix-sdk 0.20.0 + matrix-sdk-ui 0.20.0 (2026-11-25)

- `matrix-sdk` with `e2e-encryption`, `sqlite` (crypto + state + event cache stores),
  `automatic-room-key-forwarding`; our reqwest client injected so TOFU applies. The store lives in
  the native profile; the per-store exclusive lock of matrix.md §7 is an `fs4 1.1.0` file lock.
- `matrix-sdk-ui`'s `SyncService`, `RoomListService` and `Timeline` feed the Slint models.
- matrix.md §3.8 requires the **JS SDK's** visible algorithms (room and member names, UTD codes,
  unread recount, receipt `thread_id` from the target event, the two-request /threads behaviour).
  Those are ported from matrix-js-sdk into `pa-matrix::compat` and proven against fixtures recorded
  from the TS; the Rust SDK's own answers are not shown where they differ. Regex semantics with
  look-around use `fancy-regex 0.20.2`; collation `icu_collator 2.4.0`; NFKD
  `unicode-normalization 0.1.26`.
- **Not importable**: the Electron crypto store is IndexedDB inside Chromium's profile. A native
  client is a new Matrix device; the user recovers keys via 4S/backup. This is a compatibility
  deviation for OPEN.md, not a bug.
- Video attachments: no in-app player in v1; "open externally" is the specified failure path
  (matrix.md MATRIX-77).

## 7. LiveKit: livekit 0.12.1 (2026-11-24), libwebrtc 0.4.2

- Signalling, simulcast, adaptive stream, dynacast, data channel with destination identities and
  token refresh are acceptance tests from conference.md §8, not assumptions.
- `webrtc-sys` **downloads a prebuilt libwebrtc** from the LiveKit GitHub releases at build time
  *(read: webrtc-sys-build lib.rs:101-229)* (`LK_CUSTOM_WEBRTC` overrides it). On Linux it needs
  glib/gio headers and lazy-loads drm/gbm/X11 libraries for capture *(read: build.rs)*; all present
  here (pkg-config). Builds offline only with a pre-fetched archive: packaging pins it.
- **Video into the renderer**: each remote `NativeVideoStream` yields I420 frames on a LiveKit
  thread; `yuv_helper` converts to RGBA *(read: libwebrtc native/yuv_helper.rs)* into a
  double-buffered staging buffer; the UI thread uploads to a per-track wgpu texture shown by a Slint
  `Image` in the conference grid, and requests a redraw. Frames for tiles not visible (minimised
  window, popup closed) are dropped before conversion. Adaptive stream is fed the real tile sizes.
- **Camera**: `nokhwa 0.10.11` (V4L2 / AVFoundation / MSMF) → `NativeVideoSource`.
  **Screen share**: libwebrtc's own `DesktopCapturer` (it has a macOS ScreenCaptureKit system
  picker option, `set_sck_system_picker` *(read)*). Whether the prebuilt Linux libwebrtc includes
  the PipeWire/portal capturer is *unverified*; fallback is `ashpd 0.14.3` ScreenCast portal +
  `pipewire 0.10.1` → frames → `NativeVideoSource`. X11 via libwebrtc. No share audio (parity:
  LiveKit default `audio:false`, conference.md).
- Background filters (MediaPipe selfie segmenter): phase 4, feature-gated, via `tract-tflite
  0.23.10` (pure Rust) with the same `.tflite`; until then the picker is disabled with a stated
  reason, which conference.md §7.5 allows.

## 8. Mumble: written here

`mumble-protocol` (last release 2021) is not used. `pa-mumble` ports `desktop/src/mumble/*`
exactly: TCP framing `[u16][u32]` with the 8 MiB cap, protobuf via `prost 0.14.6` from the
upstream `Mumble.proto`, legacy voice packet format with Mumble varints, Opus only, **always
tunnelled over TCP** — the Electron client never uses UDP, so UDP+OCB2 is a later, feature-gated
improvement, not parity. TLS: `tokio-rustls` with the same verifier logic (accept any chain, pin
leaf SHA-256), client certificates from PKCS#12 via `p12-keystore 0.4.1`.

## 9. Audio, shared by Mumble, LiveKit, chimes and race sound

- Devices: `cpal 0.18.2` (ALSA/PulseAudio/PipeWire via ALSA on Linux, CoreAudio, WASAPI),
  enumeration polled every 2 s while a picker or call is open (the TS fallback rule).
- Echo cancellation and noise suppression — the largest functional gap (mumble.md §7): libwebrtc's
  `AudioProcessingModule` (`new(echo, agc, hpf, ns)`, `process_stream`,
  `process_reverse_stream`, `set_stream_delay_ms` *(read: libwebrtc native/apm.rs)*). We already
  link libwebrtc for LiveKit, so Mumble and calls share **one APM** fed with the mixed playback as
  reverse stream; AGC off per spec. No second WebRTC copy (the `webrtc-audio-processing 2.1.0`
  crate would need the system v2 library, which is missing here, or a meson build; meson is not
  installed).
- Opus: `opus 0.4.0` (2026-08-23) at 48 kHz mono, 20 ms, 32 kbit/s for Mumble. libopus 1.6.1 is on
  this machine; the macOS static build path is *unverified* (cmake is not installed here).
- DeepFilterNet3: `deep_filter 0.2.5` is the upstream crate but its last crates.io release is
  2022-07. Phase 4, feature-gated; if it does not build, `nnnoiseless 0.5.2` is a recorded
  deviation (different model).
- Resampling device rate ↔ 48 kHz: `rubato 5.1.0`. Real-time hand-off: `ringbuf 0.6.0` SPSC,
  jitter ring per peer with mumble.md §3.6's exact push/pull rules.
- Chimes, reaction jingle, race engine/skid: a ~300-line oscillator/gain/biquad synth on the same
  output, ramps linear or exponential as scene.md §7 lists.

## 10. Desktop integration (all behind `pa-platform` traits, cfg-gated per OS)

| need | Linux | macOS | Windows (later) |
|---|---|---|---|
| global hotkeys | X11: `global-hotkey 0.10.0`; Wayland: xdg GlobalShortcuts portal via `ashpd 0.14.3`; in-window fallback mandatory | `global-hotkey` | `global-hotkey` |
| tray | `ksni 0.3.8` (pure-Rust SNI + DBusMenu with checkboxes; keeps GTK out of the process); host probe via `zbus 6.5.0` on `StatusNotifierWatcher` | `tray-icon 0.27.0` + `muda 0.22.0` | `tray-icon` |
| badge | Unity launcher API over zbus, else no-op | dock tile via objc2 | overlay icon (decision) |
| notifications | `notify-rust 4.19.0` (zbus, click via action) | `notify-rust` (mac backend; click-to-focus *unverified*) | toast crate TBD |
| keychain | `keyring 4.2.0` (Secret Service over zbus) | Keychain | Credential Manager |
| single instance | `fs4` lock + `interprocess 2.4.10` local socket forwarding "reveal" | same | same |
| paths | `directories 6.0.0`, constant dir name, never derived from the display name (CLAUDE.md inv. 10) | same | same |
| open URL | `open 5.4.5`, http(s) allow-list | same | same |

Window title `pixel-agents · MetroCity` and the Linux app_id are set explicitly (SHELL-59). macOS
bundle carries `NSMicrophoneUsageDescription`, `NSCameraUsageDescription` (SHELL-56); screen
recording permission is requested by ScreenCaptureKit itself.

**Updater and packaging.** Native feed, never the Electron feed (SHELL-26). `self_update 1.3.3`
with its `signatures` feature (zipsign verification, optional dep confirmed) for download, verify
and in-place replacement of `$APPIMAGE` on Linux; **no self-update on macOS**, which is exactly the
Electron behaviour (CLAUDE.md inv. 10). Packaging: `cargo-packager 0.11.8` produces AppImage,
`.app`/`.dmg`, and later NSIS. Its last release is 2025-11-27 — one year old — so the AppImage and
`.app` layouts are also kept as small scripts in `native/scripts/` (an `.app` is a directory and a
plist) and the crate is only a convenience. The version gate takes the desktop branch
(sharedlogic.md §3.01) and calls the native updater.

## 11. Arcade and in-world iframe pages: a separate webview helper process

The arcade has two constraints that are not free (arcade.md §7): saves must be the js-dos changes
ZIP, and mixed native/Electron multiplayer needs byte-level HumbleNet compatibility (fixture N1 not
captured). A native DOSBox + libretro frontend + our own HumbleNet would be a second project whose
interop cannot be proven. The UI-first answer is the honest one: **run the same js-dos/EmulatorJS
code in a system webview, in a child process, only while a cabinet is open.**

- `pixel-webpane` is a second binary using `wry 0.58.2` (WebKitGTK 2.54 on Linux — present here
  via pkg-config — WKWebView on macOS, WebView2 on Windows) in its own top-level window. GTK and
  WebKit therefore never load into the main process; the helper exits when the cabinet closes, so
  the world-alone memory budget is untouched.
- The main process keeps the bearer: it downloads content and serves it to the helper over a custom
  protocol on a local IPC channel (`interprocess`); save and lobby messages are relayed to the room
  by the main process. js-dos 8.4.0, its WASM and (when vendored) EmulatorJS ship inside the native
  bundle, never fetched from the server (http.md §3.21).
- Parity this buys for free: the same `persist(true)` ZIP, the same `webrtcnet.wasm` HumbleNet wire,
  the same DOSBox build. Cost: a webview process (~100-200 MB, *unverified*) while playing, and a
  separate window rather than an in-world overlay — recorded as a deviation.
- The same helper renders `iframe` actions (https only, sandboxed; http.md §3.18a), which today are
  embedded side panels. A native-DOSBox path is explicitly out of scope until N1 and S2 exist.

## 12. Importing the Electron client's settings

On first start, if the Electron userData (`~/.config/pixel-agents`, `~/Library/Application
Support/pixel-agents`, `%APPDATA%\pixel-agents`) exists, `pa-import` reads (never writes) per
shell.md §5.1: `pixel-config.json` (server URL, close-to-tray), `trusted-certs.json` (including the
array-of-arrays → host `"0"` quirk, http.md), `timetracking.json`, `mumble.json`. The two `.bin`
safeStorage files are decrypted with Chromium's os_crypt format: Linux `v10`/`v11` — PBKDF2-SHA1
(1 iteration, salt `saltysalt`) of the Secret Service password, AES-128-CBC with a 16-space IV;
macOS — 1003 iterations, Keychain item `<name> Safe Storage`; Windows — DPAPI key from `Local
State`, AES-GCM. Crates: `pbkdf2 0.13.0`, `aes 0.9.4`, `cbc 0.2.1`, `sha2 0.11.2` (+`sha1`). The
keyring item identity is *unverified* (shell.md P-07): failure degrades to "sign in again", never to
plaintext. `localStorage` (`pa-zv-*`, `pa-last-zone`, Mumble prefs) lives in Chromium's LevelDB and
is not imported (shell.md §5.1); optional later via `rusty-leveldb 4.0.2`.

## 13. Verifying macOS from a Linux-only machine

This machine cannot build or run macOS binaries (libwebrtc and Apple frameworks rule out
cross-compiling from Linux in practice). So:

1. Everything that can be platform-neutral is: shared logic, wire, decoder, renderer and UI logic
   are tested on Linux headless (§16) and are the same code on macOS.
2. CI on hosted macOS runners builds the bundle, runs the unit, golden and oracle tests, runs the
   world renderer offscreen on Metal and diffs screenshots against the Linux lavapipe/Vulkan images
   with the oracle's tolerance, and runs Slint UI tests on the testing backend
   (`i-slint-backend-testing 1.19.1`). This needs the repository to be pushed somewhere with macOS
   runners — an owner decision, OPEN.md.
3. What no CI can verify — TCC prompts (mic, camera, screen recording), the tray, notifications
   click-through, IME, Keychain import, `.app` launch from Finder — is a written smoke checklist run
   by a human on a real Mac per release. Until that checklist has passed once, macOS is
   **unverified**, and the result reports say so.

## 14. Workspace layout (`native/`)

```
native/Cargo.toml                 workspace, [workspace.dependencies] pins every version above
native/crates/
  pa-shared      pure port of shared/ logic the client uses (poses, cadence, orientation, effects,
                 tvScreen, commands, race clock…); no I/O, no async; the golden-tested core
  pa-wire        msgpack value access, message enum (both directions), protocol constants
  pa-colyseus    matchmake, WebSocket session, schema v5 reflection decoder, reconnect
  pa-http        reqwest client, TOFU verifier, trust store, HTTP cache, auth/session/TOTP/OIDC calls
  pa-world       world state from decoded patches, interpolation, scene logic (scene.md), camera,
                 overlay model as plain data, frame-deadline scheduler — no GPU, testable headless
  pa-render      wgpu batcher, atlas, depth sort, cull, textures, swash rasterisation
  pa-audio       cpal devices, APM, mixers, jitter rings, synth (chimes, race)
  pa-mumble      protocol, session, voice pipeline (uses pa-audio)
  pa-conference  LiveKit room, capture, video-frame hand-off (feature `livekit`)
  pa-matrix      matrix-sdk glue + `compat` ports of matrix-js-sdk algorithms
  pa-media       GIF decoder port, TV packer, image decode/encode
  pa-platform    traits + cfg modules: tray, hotkeys, notify, keychain, badge, single instance
  pa-import      Electron profile import
  pa-ui          .slint files + Rust models/controllers; the only crate that names Slint
  pa-app         binary `pixel-agents`: wiring, runtime, event-loop glue
  pa-webpane     binary `pixel-webpane`: wry helper for arcade and iframe pages
native/tools/oracle   Node scripts (read-only imports from ../shared, node_modules) that emit
                      golden fixtures and record wire traces from an isolated server
native/scripts/       *.sh front doors: gen-fixtures.sh, oracle-record.sh, package-*.sh
native/docs/          specs, design, OPEN.md
```

Features: `livekit`, `matrix`, `mumble`, `webpane`, `deepfilter`, `bgfilter` are cargo features so
the core (world + chrome + wire) always builds even when a heavy or system-dependent piece does not.

## 15. Threading and async model

- **UI thread** (main; required by macOS): Slint event loop, `pa-ui` models, `pa-world` state and
  `pa-render` drawing. It never blocks on I/O. It wakes only for input, a posted closure, or the one
  scheduled frame timer.
- **tokio multi-thread runtime, 2 worker threads** (`tokio 1.54.1`): room session, HTTP, Matrix
  sync, LiveKit signalling, Mumble TCP, updater, timetracking. Idle sockets cost nothing.
- **Hand-off**: network tasks decode on the runtime (schema patches → `Vec<WorldChange>`), then
  `slint::invoke_from_event_loop` posts one closure per patch window; the UI thread applies and
  re-schedules. UI → network is `tokio::sync::mpsc` of typed commands. Messages that must keep
  order with patches (wire.md §4) travel in the same per-room channel.
- **Blocking work** (`spawn_blocking`): PNG/JPEG/GIF decode, atlas packing preparation, TV packing,
  sqlite. Art arrives on the UI thread as ready RGBA buffers; only the GPU upload happens there.
- **Real-time audio**: cpal callback threads, lock-free rings in and out, APM and Opus on a
  dedicated audio worker thread (never on the cpal callback, never on tokio).
- **libwebrtc** runs its own signalling/worker/network threads; video frames cross to the UI
  thread through a latest-frame slot per track (older frames overwritten, never queued).
- Session restart (zone change, reconnect, re-sign-in — the TS `reloadApp()`) is an explicit
  teardown of the room task and every origin-scoped cache, then a fresh connect; the window stays.

## 16. Porting shared logic, and proving it

1. **Inventory** = sharedlogic.md's 39 IDs (≈120 symbols from 29 modules). Each Rust function names
   its TS origin and spec ID in a doc comment.
2. **Port by hand**, keeping JS semantics where they leak: `ToInt32 & 7` masks, `NaN` propagation,
   `toFixed`, JS `trim`'s whitespace set, `Math.round` half-up, float64 everywhere the TS uses
   `number`.
3. **Golden fixtures**: `native/tools/oracle/gen-shared.mts` imports the real modules from
   `shared/src` (read-only) under `node --import tsx`, sweeps the spec's recorded vectors plus
   generated grids (every pose × direction × frame, every orientation mask, every bundled sheet,
   every catalog entry from `loadAssetBundle`), and writes JSON under `native/fixtures/shared/`.
   Rust tests load them; a mismatch is a failing test, not a tolerance.
4. **Render oracle**: the TS client driven headless (Chromium, `--disable-gpu`, fixed clock) and the
   native renderer on lavapipe render the same recorded world trace; screenshots are compared per
   render.md §8, first pixel-exact on the fixed scenes, then with the oracle's stated tolerance where
   premultiplication or emoji glyphs differ.
5. **Wire oracle**: §5.2. **UI**: string and payload tables from ui.md asserted in Slint testing-
   backend tests; screenshot diffs are not a goal for chrome (fonts and AA differ), geometry is.
6. Fixtures are regenerated by `native/scripts/gen-fixtures.sh`, never edited, and a changed shared
   module fails the suite until regenerated — which is how a server/shared change is noticed.

Budgets are verified, not trusted: an `--perf-probe` flag logs frames rendered, wakeups and frame
CPU; a script measures CPU % and PSS of the native process standing in an isolated zone (still,
animated with MOCK=8, hidden) at 2560×1440 under Xvfb/headless Wayland with lavapipe, for
comparison with the 48 %/570 MB Electron baseline. lavapipe inflates GPU-side cost, so absolute CPU
numbers on it are an upper bound.

## 17. Risks, ordered by how likely each is to sink the project

1. **R1 LiveKit Rust stack parity** (conference.md HIGH RISK). Prebuilt libwebrtc download, VP8 +
   h180/h360 simulcast, DTX/RED, adaptive stream, dynacast, destination identities, token refresh,
   Wayland screen share. If it fails, the fallback is a webview for calls (the webpane helper could
   host `/meet`), which breaks the memory budget only while in a call. Phase-0 spike decides.
2. **R2 Scope.** 802 features, ~50 kLOC of TS plus Electron. The UI-first stance makes the 648
   non-world features cheaper, not free. Without strict phasing (§18) this never ships.
3. **R3 Composited world repaint cost** (§1 item 1). If femtovg-wgpu chrome repaint at display rate
   while walking costs more than the budget's headroom at 2560×1440, options are: cap chrome
   repaints by caching it (Slint has no partial redraw on this renderer), move labels into wgpu, or
   give the world its own child surface — the last one is the "engine owns the window" architecture
   this proposal argues against. Phase-0 measurement decides; it is the stance's main technical bet.
4. **R4 Matrix timeline in Slint** (§4.3): scroll anchoring, rich text via StyledText's markdown
   seam, no cross-message selection. Could cost a custom widget.
5. **R5 One trust store for everything**: livekit signalling and possibly yawc may not accept an
   injected rustls config. A self-signed server would then work for the world but not for calls.
6. **R6 Echo cancellation quality and wiring** through libwebrtc's APM with cpal device timing
   (delay estimation, reverse stream from our own mixer). Without it, Mumble and calls leak.
7. **R7 Slint unstable interop features** (`unstable-wgpu-30`, `unstable-winit-030`) can change in
   any minor release; pinned `=1.19.1`, upgrades deliberate.
8. **R8 Schema v5 decoder**: written from scratch; mitigated by the byte-level oracle.
9. **R9 Arcade via webpane**: acceptable only if the owner accepts a separate window and a webview
   process while playing; otherwise arcade parity is a project of its own (N1, S2 unknown).
10. **R10 macOS unverifiable here** (§13): needs CI runners and a human with a Mac.
11. **R11 Electron secret import** (os_crypt formats, keyring item identity): degrades to sign-in.
12. **R12 Stale dependencies**: `deep_filter` (2022), `cargo-packager` (2025-11) — both optional.
13. **R13 Licence**: Slint royalty-free terms (AboutSlint) need owner sign-off; FBNeo/libretro
    licensing matters only if the arcade goes native.

## 18. Phasing (each phase ends with measured budgets and passing fixtures, or it is not done)

0. **Spikes (decide R1, R3, R5)**: Slint + femtovg-wgpu window with a wgpu texture viewport drawing
   10 000 sprites; measure CPU/PSS still/animated/walking/hidden at 2560×1440. livekit 0.12.1 build
   + join an isolated LiveKit with simulcast. yawc and livekit with the custom verifier. Colour emoji
   and bidi through parley in Slint.
1. **World + wire**: pa-shared with goldens, pa-colyseus with the oracle, pa-world, pa-render,
   sign-in, bar, chat, zone travel, TOFU, keychain, Electron import. This alone replaces the
   Electron client for people who only stand in the world.
2. **Chrome**: settings, dialogs, admin, editors, TV dialog, race HUD, timetracking, tray,
   notifications, updater, packaging.
3. **Voice and calls**: pa-audio, pa-mumble, pa-conference.
4. **Matrix**, then arcade via webpane, background filters, DeepFilterNet.

## 19. Crates named in this proposal (checked 2026-11-27)

| crate | version | last release | used for |
|---|---|---|---|
| slint | 1.19.1 | 2026-11-24 | window, chrome, text, IME, a11y |
| wgpu | 30.0.2 | 2026-11-12 | world renderer, video and editor textures |
| swash | 0.2.10 | — | world text/emoji rasterisation |
| png / image / gif(not used: own decoder) | 0.18.1 / 0.25.10 | 2026 | decode/encode |
| tokio | 1.54.1 | — | async runtime |
| reqwest | 0.13.5 | — | HTTP |
| rustls / rustls-platform-verifier | 0.23.46 / 0.7.1 | 2026-11-12 / — | TLS, OS trust |
| yawc (fallback tokio-tungstenite 0.30.0) | 0.5.0 | 2026-10-22 | WebSocket with deflate |
| rmpv | 1.3.1 | — | msgpack |
| matrix-sdk / matrix-sdk-ui | 0.20.0 | 2026-11-25 | Matrix + E2EE |
| html5ever / fancy-regex / icu_collator | 0.40.1 / 0.20.2 / 2.4.0 | 2026 | Matrix compat |
| livekit / libwebrtc | 0.12.1 / 0.4.2 | 2026-11-24 / 2026-11-18 | calls, APM, desktop capture |
| nokhwa | 0.10.11 | 2026-05-15 | camera |
| ashpd / pipewire | 0.14.3 / 0.10.1 | 2026-11-21 / — | Wayland portals, screencast fallback |
| tract-tflite | 0.23.10 | 2026-11-24 | background segmentation (phase 4) |
| prost / tokio-rustls / p12-keystore | 0.14.6 / 0.26.6 / 0.4.1 | — | Mumble |
| cpal / opus / rubato / ringbuf | 0.18.2 / 0.4.0 / 5.1.0 / 0.6.0 | 2026 | audio |
| deep_filter / nnnoiseless | 0.2.5 / 0.5.2 | 2022-07 / 2025-12 | denoise (optional) |
| global-hotkey | 0.10.0 | 2026-11-09 | hotkeys X11/macOS/Windows |
| ksni / tray-icon / muda | 0.3.8 / 0.27.0 / 0.22.0 | 2026-11-26 / 2026-11-25 / — | tray |
| zbus | 6.5.0 | 2026-11-20 | D-Bus probes, badge |
| notify-rust | 4.19.0 | 2026-11-08 | notifications |
| keyring | 4.2.0 | 2026-08-29 | secrets |
| rfd / arboard / open / qrcode | 0.18.0 / 3.7.0 / 5.4.5 / 0.15.0 | 2026 | dialogs, clipboard, links, TOTP QR |
| directories / fs4 / interprocess | 6.0.0 / 1.1.0 / 2.4.10 | — | paths, locks, single instance |
| pbkdf2 / aes / cbc / sha2 | 0.13.0 / 0.9.4 / 0.2.1 / 0.11.2 | — | Electron secret import |
| rusty-leveldb | 4.0.2 | — | optional localStorage import |
| self_update | 1.3.3 | 2026-10-27 | Linux AppImage self-update |
| cargo-packager | 0.11.8 | 2025-11-27 | packaging (with script fallback) |
| wry | 0.58.2 | — | webpane helper (arcade, iframe pages) |
| i-slint-backend-testing | 1.19.1 | 2026-11-24 | headless UI tests |

Rejected: egui/eframe 0.37.0 (no bidi), iced 0.14.0 (stale, no a11y), colyseus-schema 0.2.0
(schema v4, server-side), mumble-protocol 0.4.1 (2021), webrtc-audio-processing 2.1.0 (needs system
v2 lib or meson; libwebrtc's APM already linked), tray-icon on Linux (GTK in process).
