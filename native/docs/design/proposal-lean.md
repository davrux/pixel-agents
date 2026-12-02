# Native client — architecture proposal "lean"

Status: proposal, 2026-11-27. Nothing in it is implemented. Every crate version below was checked against crates.io on
2026-11-27 (`cargo search` / `cargo info` / the crates.io API). One build was actually run: `aws-lc-rs 1.19.0`
compiled on this machine without CMake (8 s). Everything else is read from crate metadata or crate source, and it says
so where that matters.

Stance: **the fewest moving parts that can meet the budgets.** That means one window library, one GPU API, one UI
toolkit, one async runtime, one TLS stack, one audio engine and one WebRTC stack, each used by every subsystem that
needs it. No game engine and no browser engine in the main process. A component that is heavy, rarely used and needed
only for compatibility (the arcade, in-world iframes) is kept out of the main process and out of the default build.

## 1. The decision in one table

| Concern | Choice | Version (2026-11-27) | Notes |
|---|---|---|---|
| Window, input, event loop | `winit` | 0.30.13 (0.31 is beta.4; not used) | `ControlFlow::WaitUntil` is the render-on-demand primitive |
| GPU | `wgpu` | 30.0.2 | Vulkan/Metal/DX12, plus a GL fallback. `PowerPreference::LowPower` |
| World renderer | **hand-written sprite batcher** on wgpu (crate `pa-render`) | — | about 1.5k lines: one pipeline, one dynamic vertex buffer, atlas pages |
| Atlas allocation | `etagere` | 0.3.0 | shelf packer (the same idea as the TS runtime atlas) |
| PNG / GIF / other images | `png` 0.18.1, `gif` 0.14.2, `image` 0.25.10 (TV picker only) | | no colour management; straight RGBA8 |
| UI chrome | `egui` + `egui-winit` + `egui-wgpu` (not `eframe`) | 0.37.0 | we own the loop. Shaping by `harfrust`, colour fonts through `vello_cpu` (epaint 0.37 deps) |
| Accessibility | `accesskit_winit` (pulled in by egui-winit) | 0.34.2 | AT-SPI / NSAccessibility / UIA |
| Async runtime | `tokio` | 1.54.1 | one runtime, 2 worker threads plus the blocking pool |
| HTTP | `reqwest` (features `rustls-no-provider`, `system-proxy`, `http2`) | 0.13.5 | our own `rustls::ClientConfig` is injected |
| TLS | `rustls` 0.23.46 (0.24 is dev) + `aws-lc-rs` 1.19.0 + `rustls-platform-verifier` 0.7.1 | | one TOFU verifier for every connection we own (§5.4) |
| WebSocket | `tokio-tungstenite` | 0.30.0 | no permessage-deflate: a recorded deviation (§5.2); `yawc` 0.5.0 is the drop-in if needed |
| Colyseus + schema v5 | **written here** (`pa-wire`) | — | `colyseus-schema` 0.2.0 targets `@colyseus/schema@4` and has 117 recent downloads, so it is not usable |
| MessagePack | `rmpv` | 1.3.1 | value-level decoding, so any number encoding is accepted (WIRE-50) |
| Matrix + E2EE | `matrix-sdk` + `matrix-sdk-ui` (sqlite store, rustls) | 0.20.0 (released 2026-11-25) | Timeline / RoomListService / SyncService; the UI is egui |
| LiveKit | `livekit` (+ `libwebrtc` 0.4.2, `webrtc-sys` 0.3.55) | 0.12.1 | prebuilt libwebrtc is downloaded at build time |
| Audio I/O | `cpal` | 0.18.2 | ALSA on Linux (PipeWire through its ALSA plugin), CoreAudio, WASAPI |
| AEC / NS / AGC / HPF | **libwebrtc's `AudioProcessingModule`** (`libwebrtc::native::apm`) | 0.4.2 | the same APM Chromium ran under `getUserMedia`; we link it anyway for LiveKit |
| Opus (Mumble) | `opus` | 0.4.0 | system libopus through pkg-config on Linux (1.6.1 present); a static build on macOS (§10) |
| Neural denoise (Mumble "Noise filter") | `deep_filter` behind feature `dfn` | 0.2.5 (last release 2022) | weakly maintained, so it is gated; §7.2 |
| Resampling | `rubato` | 5.1.0 | only where a device will not open at 48 kHz |
| Real-time rings | `rtrb` | 0.4.1 | lock-free SPSC between the audio callbacks and the rest |
| Mumble protocol | **written here** (`pa-mumble`) with `prost` 0.14.6, code generated once and committed | | `mumble-protocol` (2021) and `-2x` (2025-01) are stale and do not match the legacy-tunnel subset we need |
| Camera | `nokhwa` | 0.10.11 | V4L2 / AVFoundation / MediaFoundation |
| Screen capture | libwebrtc `desktop_capturer` (feature `glib-main-loop` for the Wayland portal) | 0.4.2 | cfg-gated to macOS and Linux in the crate source; Windows needs `xcap` 0.9.10 later |
| Global hotkeys | `global-hotkey` (X11/macOS/Windows) + `ashpd` GlobalShortcuts portal (Wayland) | 0.10.0 / 0.14.3 | `global-hotkey` has no Wayland backend (only `x11`, `macos`, `windows` in its source) |
| Tray | `ksni` on Linux (pure D-Bus, no GTK); `tray-icon` on macOS/Windows | 0.3.8 / 0.27.0 | `tray-icon`'s Linux default pulls GTK3 + libappindicator |
| Notifications | `notify-rust` | 4.19.0 | zbus on Linux, `mac-notification-sys` on macOS |
| Keychain | `keyring` | 4.2.0 | Secret Service via zbus / Keychain / Credential Manager |
| D-Bus (tray probe, portals, a11y) | `zbus` | 6.5.0 (pulled in transitively; one version pinned) | pure Rust |
| Clipboard, file dialog | `arboard` 3.7.0, `rfd` 0.18.0 (xdg portal backend) | | |
| Paths, single instance | `directories` 6.0.0, `fd-lock` 4.0.4 | | |
| Embedded web content (arcade, iframe actions) | `wry` 0.58.2 in a **separate helper binary**, feature `web` | | WebKitGTK 4.1 on Linux (present here), WKWebView on macOS |
| Packaging | shell scripts in `native/scripts/` (appimagetool, `.app` layout, `hdiutil`/`genisoimage`) | — | `cargo-packager` 0.11.8 had its last release on 2025-11-27, so we do not depend on it |
| Updater | `self_update` (AppImage only) | 1.3.3 | macOS: never, as today (unsigned builds) |

Engines that were considered and rejected (§3.1): `macroquad` 0.4.16, `ggez` 0.10.0, `fyrox` 1.0.1. UI toolkits that
were considered and rejected (§4.1): `iced` 0.14.0, `slint` 1.19.1, and hand-rolled UI on `glyphon` 0.12 /
`cosmic-text` 0.19.

## 2. Budgets, and the mechanism behind each

| Budget | Mechanism | How it is checked |
|---|---|---|
| Still world ≈ 0 % CPU | No continuous loop. `winit` waits until the earliest **deadline** the scheduler reports (§3.4). With no deadline and no event, the process is blocked in `epoll`/`kevent`. Network patches wake it through `EventLoopProxy`. | render.md §8.3 resource oracle (i): 60 s, `pidstat`, must be < 0.5 % |
| Animated zone ≤ 5 % of one core at 2560×1440 | Redraws happen only at animation frame boundaries and while interpolation converges. Per redraw: cull, then one draw call per atlas page. At about 0.25 ms CPU per frame (the hand-written WebGL measurement of this scene) and a 60 Hz cap while anything moves, that is about 1.5 % for the batch, plus egui and driver overhead. | resource oracle (ii) and (iii) |
| Hidden/occluded ≈ 0 % | On `WindowEvent::Occluded(true)` or minimise, render deadlines are dropped. Network, heartbeat, Matrix sync and voice keep running. | resource oracle (iv) |
| < 150 MB with the world alone | No JS heap and no Chromium. Art stays packed in GPU atlas pages and is never held as `SpriteData` (the CLAUDE.md lesson). Matrix, LiveKit and Mumble state is created only when used. | `smem`/PSS after 60 s in a zone |

Where it hurts: the GPU driver's own resident memory (Mesa Vulkan typically costs tens of MB) is outside our control
and is the most likely thing to break the 150 MB line. If measurement shows that, the fallback is
`wgpu::Backends::GL`, chosen at runtime through an environment or settings switch. This is unmeasured.

## 3. World rendering

### 3.1 Why a hand-written batcher on winit + wgpu and not an engine

The world is a 2D sprite scene: a few thousand textured quads from a handful of atlas pages, a stable depth sort,
per-sprite tint and alpha, NEAREST sampling (LINEAR for markers and TV), one `GL_REPEAT` tiling texture for the rain
and beam effects, and camera zoom and clamp. render.md §7 lists exactly that and nothing more. A batcher for it is one
shader pair and one vertex layout. Any engine brings a scene graph, a loop and a resource system that we would then
have to bend so that they reproduce Phaser 4.2.1's rules: the depth sort with history-dependent ties (RENDER-25),
`roundPixels` snapping (§3.3), the cull formula (RENDER-26), and the delta smoother (§3.18).

- **macroquad 0.4.16**: has a global immediate-mode loop paced by `next_frame().await`, GL only (deprecated on macOS),
  no accessibility, and no maintained egui integration at 0.37. It does not beat 0.25 ms in any way that matters, and
  it takes control of the loop that render-on-demand depends on.
- **ggez 0.10.0**: is built on wgpu, but its `EventHandler` loop is frame-driven, and it would add a second
  abstraction over the wgpu we need for egui and video anyway.
- **Fyrox 1.0.1**: is a full 3D engine with an editor. Its build time and binary size are an order of magnitude above
  the problem, and it has 7.7k recent downloads, so its long-term health is the risk.

So none of them is lighter where it counts (idle power, memory, build time, owning the loop), and each one is another
major dependency to keep building on three operating systems. wgpu is what egui-wgpu, video frames and the world all
share, so there is exactly one GPU abstraction.

### 3.2 Batcher design (`pa-render`)

- Each atlas page is a 1024² `Rgba8Unorm` texture. Every sheet cell, furniture frame, ref image and rasterised marker
  or label goes into a page through `etagere`. Two textures are standalone, as in the TS: the rain/beam tile (repeat
  sampler) and each TV picture (LINEAR, one texture per picture hash, released when no television shows it).
- One vertex format: position (f32×2, already snapped), uv (f32×2), tint (rgba8), and a flags byte (premultiplied or
  straight, NEAREST or LINEAR). Two samplers are bound together and the shader picks one by flag, so a frame is one
  pipeline and one bind group per page.
- The CPU builds the vertex list each redraw from the culled, depth-sorted display list. A persistent `Vec<Sprite>` is
  resorted with a **stable merge sort on the previous order**, which is exactly what Phaser does, so equal-depth ties
  behave identically (render.md 3.6) unless the owner signs off on the "kind then id" tie-break (render.md 8.4 item
  9).
- Statics are culled with the exact formula in RENDER-26. As in the TS, the visible/hidden flag is recomputed only
  when the camera rectangle crosses the quantisation boundary.
- Colour: PNGs are decoded straight with no gamma, ICC or sRGB handling. Whether to emulate Chromium's
  `createImageBitmap` colour handling and the 8-bit premultiply quantisation of the 2D canvas (render.md §7) is
  decided by the oracle's semi-transparent-pixel test. Both paths are a flag in the upload function, not a design
  change.
- The fonts are `FS Pixel Sans` (read from `client/public/fonts/` at build time and embedded) and one bundled colour
  emoji font. Map labels and the five marker glyphs are rasterised **once** through epaint's font system (the same
  text stack as the UI) into atlas pages, so the world needs no second text engine.

### 3.3 Camera, DPR, snapping

The camera maths and Phaser's `roundPixels` rule are ported as pure functions into `pa-shared` (fixtures: render.md
8.1 "Clamp/follow" and snapping). Phaser works in CSS pixels and lets the browser upscale with nearest-neighbour.
Native renders at the **physical** surface size with a projection scaled by the scale factor, and snaps in CSS pixels
first and then multiplies. That gives the same image at integer DPR and is sharper at fractional DPR. It is recorded
as a deviation candidate (render.md 8.4 item 2) and compared by the geometry oracle in CSS units.

### 3.4 Render on demand: the scheduler

`pa-render::Scheduler::next_deadline(now) -> Option<Instant>` is the minimum over:

1. the next pose-frame boundary of every **visible** entity whose `poseFrameMs > 0`;
2. the next furniture-animation boundary (`animationFrameAt`) of visible animated pieces;
3. the next frame boundary of each visible TV;
4. the sip, warp and flicker clocks while one is active;
5. "now + 1/60 s" while any interpolation has not converged, a kart is moving, the camera follow easing has not
   settled, or a fade is running;
6. egui's `repaint_delay` from the last `FullOutput` (cursor blink, tooltips, animations).

The event loop does `set_control_flow(WaitUntil(deadline))` or `Wait`. These wake it: input, `UserEvent::Net` (state
patch or message), `UserEvent::Asset` (an image finished decoding), `UserEvent::Audio` (the talking-dot level changed
past a threshold, at most 10 Hz), and resize. Every wake runs `update`. A redraw is requested only if `update` reports
a visible change, and the redraw is presented with `Fifo`.

The deliberate conflict, flagged in sharedlogic.md: the TS keeps its loop awake forever while any character has a pose
with a cadence (typing, walk, sit), and a selected character keeps it busy. Native shows **the same frame at the same
time**, because the frame index is a pure function of the accumulated timer, but it wakes only when that index
changes. A typing agent at 300 ms costs 3.3 redraws/s, not 60. With N agents whose phases differ, redraws reach at
most min(60, Σ cadences) per second, which is within budget at about 0.3 ms each. The "grace 6 / sleep at 120 frames"
machine (render.md 8.2 trace 5) is ported only as an **observable**, meaning when the TS would still be drawing, for
oracle comparison. It is not ported as the power policy. This needs one line in OPEN.md: "native sleeps between frame
boundaries; the TS sleeps only after 120 idle frames".

Phaser's two clocks (raw frame time for animation phases, smoothed delta for accumulators, render.md 3.18) are ported
as is. With event-driven redraws the "frame time" sequence is irregular, so the smoother's gap rule (resetting after
long gaps) must hold. That is trace 7, and it is the most delicate port in the renderer.

### 3.5 Video frames

LiveKit delivers `VideoFrame<I420>` on its own threads. The conference module converts the frame to RGBA with
`libwebrtc`'s `yuv_helper` (libyuv) into a per-track staging buffer and sends `UserEvent::VideoFrame(track)`. The main
thread uploads the newest buffer per track at most once per display frame into an egui-registered wgpu texture
(`egui_wgpu::Renderer::register_native_texture`). An I420 three-plane shader would save the CPU conversion. It is an
optimisation to make only after a measurement shows it is needed.

## 4. UI chrome

### 4.1 Toolkit: egui 0.37 driven by hand (egui-winit + egui-wgpu)

Why egui:
- **Idle**: an immediate-mode UI that draws only when we ask it to, and it tells us when it next wants to
  (`repaint_delay`). That is the render-on-demand contract with no adapter layer.
- **One GPU path**: it renders into the same wgpu pass after the world, with no second surface, compositor or toolkit
  loop.
- **Text** in 0.37 is shaped (`harfrust`), with colour-font support (`color_fonts` → `vello_cpu`) for emoji, IME
  through winit, and AccessKit built in.
- **Portability**: pure Rust on all three operating systems. It is the most-used Rust GUI (11M recent downloads),
  which matters for "buildable for years".

Where it hurts, honestly:
- The chrome spec (ui.md) is CSS: `rem` = 20 px, flex layouts, z-index, 2 px borders, bevel insets. egui has none of
  that. Each `.pa-*` class becomes a Rust widget function (`pa_btn`, `pa_panel`, `pa_seg`, ...) that paints the bevel
  with `Painter` rectangles from the tokens in CLAUDE.md. Pixel parity of chrome is achievable for boxes and colours.
  Text metrics will differ from Chromium's, so ui.md's geometry oracle needs a tolerance per text run. That is a real,
  permanent cost of not using a browser.
- **Bidi**: epaint 0.37 shapes text, but I did not find bidi reordering in its dependency list (`unicode-bidi` is
  absent). Mixed RTL text in Matrix messages may render in logical order. The mitigation is a small reorder pass with
  `unicode-bidi` 0.3.18 in our label helper, verified with a Hebrew/Arabic fixture. Unverified.
- **IME on Wayland** depends on winit 0.30's `text-input-v3` support and on the compositor. GNOME and KDE implement
  it, but it is unverified here.
- `<dialog>` top-layer semantics (ui.md §7) are ours to implement: a modal stack in `pa-ui` where only the top modal
  gets input, and window-level Enter confirms (a documented quirk to reproduce).

Rejected:
- **iced** 0.14 (last release 2025-12): its retained, Elm-style runtime owns the loop, and wiring a custom wgpu world
  plus our scheduler means a custom shell anyway.
- **slint** 1.19: a good toolkit, but it adds a DSL compiler to every build, its software or femtovg renderer is a
  second GPU path, and it is licensed GPL/royalty-free/commercial, which needs a licensing decision.
- **hand-rolled UI on glyphon**: fewer dependencies, but about 120 widgets' worth of focus, IME, selection and
  accessibility to write ourselves. That is not "fewer moving parts", it is more of our own.

### 4.2 Views

`pa-ui` is a set of pure `fn(&mut Ui, &ViewModel) -> Vec<Intent>` functions. Intents go to the app core, which turns
them into room messages and HTTP calls. Views never touch the network. This keeps "the client forwards input"
structurally true, and every view can be tested headlessly, because egui runs without a window, so ui.md's string
fixtures can be asserted against `Context` output.

## 5. Networking

### 5.1 Colyseus client and schema v5 decoder (`pa-wire`, sans-IO)

There is no maintained Rust client for `@colyseus/schema` 5.0.19 (see §1), so it is written here as a **sans-IO**
crate: bytes in, events out, no tokio. It contains:
- the protocol framing of SDK 0.18.2 (JOIN_ROOM, ROOM_STATE, ROOM_STATE_PATCH, ROOM_DATA, ROOM_DATA_BYTES, LEAVE_ROOM,
  ERROR, the reconnect token), from wire.md §3;
- the reflection handshake decoded into a **type table bound by field name** (WIRE-49). The generated Rust state
  structs declare the fields they want by name. An unknown field is decoded and dropped, and a missing field keeps its
  default. A decode error is reported and that patch is dropped. It never closes the session.
- the schema operations (ADD, REPLACE, DELETE, DELETE_AND_ADD, CLEAR, MOVE, refId tracking, the `$changes` children of
  maps and arrays), with refcounted refIds as in the JS `ReferenceTracker`;
- messages through `rmpv`. Numeric fields accept any msgpack number form, including float64 for epoch-ms (WIRE-50 and
  the §3.8 correction). The `D4 00 00` undefined marker is mapped to `Value::Nil` plus a flag. Outgoing message types
  come from **one enum** whose `Serialize` is pinned by fixture, so an unregistered type (which gets the socket closed
  with 4002) cannot be constructed.

Proof: wire.md §8.1 fixtures (handshake bytes → type table; scripted mutation sequences → `toJSON()` after each patch)
are generated by a Node script in `native/oracle/wire/` that imports `@colyseus/schema` 5.0.19 and `shared/src/schema`
read-only. The decoder is also fuzzed (`cargo fuzz` corpus seeded from the fixtures) for "never panics, never closes".

### 5.2 Transport (`pa-net`)

- `tokio-tungstenite` 0.30 with our rustls config. Pong is automatic. Tungstenite has **no permessage-deflate**, so
  the native client does not offer it. The cost is the join payload (about 465 KB uncompressed instead of tens of KB),
  once per join. Patches are below the server's 4 KiB threshold either way. This is recorded as a deviation in
  OPEN.md. If join time on slow links matters, the transport trait lets `yawc` 0.5.0 (which has the `zlib` feature)
  replace it without touching `pa-wire`.
- **No timeouts** on the matchmake POST, the WS connect or the wait for JOIN_ROOM, to match WIRE-51. The one native
  deviation proposed is a 30 s connect timeout that shows the same "connecting" state as the TS. It is recorded in
  OPEN.md.
- Reconnect, close-code classification (4002, 4010, 1000 shows nothing) and the full-session restart that replaces
  `reloadApp()` are an explicit `Session::restart(reason)`. It drops every per-zone cache unless RENDER-52
  revalidation is chosen, and then rebuilds.

### 5.3 HTTP

One `reqwest::Client` per server origin (bearer attached by a middleware closure, never a relative URL) and one for
third-party hosts (Matrix homeserver, LiveKit, TimeTracking). The `system-proxy` feature restores Chromium's proxy
behaviour (HTTP-42). Request order during loading (HTTP-39) and the retry policy per resource class (HTTP-44) are
ported as a small state machine in `pa-net::loading`, tested against a mock server across the 24 orderings (render.md
8.2 trace 6). Native adds per-fetch timeouts as the documented deviation 8.4(c).

### 5.4 Certificate trust (TOFU), one verifier for everything we own

`pa-net::trust::TofuVerifier` implements `rustls::client::danger::ServerCertVerifier`:
1. Delegate to `rustls-platform-verifier` (macOS Keychain, Windows store, Linux system roots).
2. On **any** failure (expired, wrong name, unknown issuer), compute Chromium's `sha256/<base64>` fingerprint of the
   leaf (the exact form and input are pinned by shell.md fixture F-15 before coding). If `trusted-certs.json` has it
   for this **hostname**, accept.
3. Otherwise return a typed error that the UI turns into the prompt (CN-only subject and issuer). A decline is not
   remembered.
4. `verify_tls12_signature` / `verify_tls13_signature` **always** delegate to the crypto provider. The TOFU override
   only ever replaces the chain-and-name decision, never the handshake signature check. This is the HIGH RISK in
   http.md, and it gets its own test matrix: expired, wrong-name, self-signed, wrong-key-with-trusted-fingerprint (the
   last must fail).

The same `Arc<ClientConfig>` goes into reqwest, tungstenite, Mumble's `tokio-rustls` and the Matrix SDK
(`matrix_sdk::ClientBuilder` accepts a custom reqwest/http client; to be confirmed in the first spike). **LiveKit
signalling is the exception**: `livekit` 0.12.1 builds its own tungstenite connector from features
(`rustls-tls-native-roots`). Whether a custom verifier can be injected is unverified. If it cannot, a self-signed
LiveKit host will not work in native. That goes in OPEN.md, and the workaround is the OS trust store.

The crypto provider is `aws-lc-rs` everywhere: reqwest 0.13's rustls default and matrix-sdk's default both pull it in,
so choosing `ring` would add a second provider rather than remove one. It built here without CMake. Its symbols are
prefixed, so it does not clash with the BoringSSL inside libwebrtc. That last point is an expectation, not something I
verified.

## 6. Matrix (`pa-matrix`, feature `matrix`, on by default)

- `matrix-sdk` 0.20 (`e2e-encryption`, `sqlite`, `rustls`) for login, sync, crypto (vodozemac), key backup,
  cross-signing and media, and `matrix-sdk-ui` 0.20 for `SyncService`, `RoomListService` and `Timeline`.
- **Timeline UI**: each open room's `Timeline::subscribe()` yields `VectorDiff` batches on a tokio task. They are
  applied to a `Vec<TimelineItemVm>` (a plain struct, with HTML already parsed into our own small rich-text AST for
  the formatting subset in MATRIX-103) and sent to the main thread coalesced at most every 50 ms (matrix.md §4.3's
  signal coalescing). egui renders it with `ScrollArea::show_rows` over **measured row heights cached per event id**,
  so a 10k-event backlog costs one layout per visible row.
- **What the Rust SDK cannot give for free** (matrix.md §3.8 and HIGH RISK): room and member display-name rules, UTD
  failure codes and the unread recount are matrix-js-sdk algorithms. They are ported in `pa-matrix::compat` as pure
  functions over SDK data and fixture-tested against matrix-js-sdk 42.2 outputs. The SDK's own `display_name()` is not
  trusted to match.
- The Electron client's crypto store lives in IndexedDB and **cannot be imported**. The first native login is a new
  device: it needs verification or a key-backup restore. This is user-visible and recorded in OPEN.md.
- Memory: the sqlite stores are on disk, and the event cache is bounded by the SDK. Nothing Matrix is started until
  the Matrix panel is first opened or a session exists (MATRIX boot order).

## 7. Real-time media: one audio engine, used by Mumble and LiveKit

### 7.1 `pa-audio`

There is one capture stream and one playback stream (cpal, 48 kHz, f32, 10 ms buffers where the device allows), owned
by an audio thread. Both voice systems plug into it:

```
mic ─cpal─► rtrb ─► [APM: AEC(render ref) + NS + HPF, AGC off] ─► gain 0..20 ─► limiter ─┬─► Mumble encoder (960-sample Opus frames)
                                                                                     └─► LiveKit NativeAudioSource
Mumble per-session Opus decode ─► jitter ring (80/250/500 ms) ─► per-user gain ─┐
LiveKit NativeAudioStream per participant ─► per-listener gain ────────────────┼─► mixer ─► master/deafen ─► APM render ref ─► cpal out
chimes (synthesised motifs, alertVolume) ──────────────────────────────────────┘
```

Why the APM is the right AEC: Chromium's `getUserMedia` echo cancellation and noise suppression **are** WebRTC's
AudioProcessingModule. `libwebrtc` 0.4.2 exposes it (`AudioProcessingModule::new(echo, agc, hpf, ns)`, read from the
crate source), and we link libwebrtc anyway for LiveKit. That closes mumble.md's biggest functional gap with zero new
dependencies and the same algorithm the Electron client used. The fallback if the APM cannot be used outside a
PeerConnection: `webrtc-audio-processing` 2.1.0 (`bundled` feature; C++ build) or `aec3` 0.4.0 (pure Rust, young).
Both would be feature-gated.

Arcade audio is not routed here. It stays in the web helper and goes to the default device, as today (arcade.md).

### 7.2 Mumble (`pa-mumble`)

This is a strict port of the TS subset (mumble.md §3): TCP + TLS (`tokio-rustls` with the TOFU config), `[u16
type][u32 len]` framing with the 8 MiB cap, a protobuf codec generated by `prost` from `Mumble.proto` (the generated
`.rs` is committed so builds need no `protoc`), Version `0x00010400`, Authenticate, a 15 s Ping, and the UserState,
PermissionQuery and TextMessage set. Voice uses the legacy format with Mumble's varint, always tunnelled over TCP,
with the sequence advancing by 2 per 20 ms frame and an empty terminator. **No UDP and no OCB2.** This is not
laziness: the TS never used UDP, so parity is TCP. UDP would be an improvement for a later proposal, and the most
likely place for a subtle bug.

Noise filter: DeepFilterNet3 in the TS. `deep_filter` 0.2.5 (tract-based, last release 2022) is the only Rust host for
the same model, so it sits behind feature `dfn`. With the feature off the checkbox stays but uses APM's NS, a recorded
deviation. If `deep_filter` does not build against current tract, the fallback is `nnnoiseless` 0.5.2 (RNNoise): a
different model, so also a deviation.

### 7.3 LiveKit (`pa-conference`, feature `conference`, on by default)

- `livekit` 0.12.1 with `glib-main-loop` on Linux (needed for the Wayland screen-capture portal path in
  `desktop_capturer`). Publish settings are set **explicitly** to the livekit-client 2.22.0 defaults that
  conference.md lists (VP8, h720 with h180/h360 simulcast, Opus 48 kbit/s with DTX and RED, screen 1080p at 15 fps,
  adaptive stream, dynacast). We do not trust the Rust SDK's defaults to match. Each one is checked against a recorded
  SFU-side track description (§8.2 of that spec).
- Camera: `nokhwa` → `NativeVideoSource`. Camera background filters (MediaPipe selfie segmentation) are **not in the
  first release**: there is no light Rust equivalent. `ort` with the same tflite→onnx model is possible but adds
  onnxruntime (tens of MB). The filter menu is hidden, and this is recorded as a deviation.
- Screen share: libwebrtc `DesktopCapturer` (ScreenCaptureKit/CG on macOS; X11, or the portal and PipeWire on
  Wayland). Windows is not in the crate's cfg, so `xcap` 0.9.10 is the later Windows path. Share audio stays off, as
  in every current client (conference.md correction 3).
- Build: `webrtc-sys` 0.3.55 **downloads a prebuilt libwebrtc** in `build.rs` (`webrtc_sys_build::download_webrtc()`).
  That makes the build fast but needs network access and ties us to LiveKit's release artifacts. We vendor the archive
  URL and hash into `native/scripts/fetch-webrtc.sh` so CI can cache it. This is risk #2.

## 8. Platform services (`pa-platform`)

Each service is a trait in `pa-platform`, with one `cfg`-gated module per OS and a `noop` fallback, so Windows starts
as "compiles, does nothing" rather than "does not compile".

| Trait | Linux | macOS | Windows (later) |
|---|---|---|---|
| `Tray` | `ksni` (SNI over zbus); availability from `probeTrayHost`'s D-Bus question (`org.kde.StatusNotifierWatcher` owner), never from construction | `tray-icon` | `tray-icon` |
| `Notifier` | `notify-rust` | `notify-rust` (mac-notification-sys) | `notify-rust` |
| `SecretStore` | `keyring` (Secret Service) | `keyring` (Keychain) | `keyring` |
| `GlobalHotkeys` | X11: `global-hotkey`; Wayland: `ashpd` GlobalShortcuts portal (the user binds keys in the portal dialog, so the accelerator grammar in mumble.md §3.11 becomes a *suggestion*; this is a recorded deviation, Wayland-only) | `global-hotkey` (needs the Accessibility permission) | `global-hotkey` |
| `Attention` / badge | window focus + not hidden (SHELL-54); urgency hint through winit `request_user_attention` | dock badge through `objc2` (NSDockTile) | taskbar overlay |
| `SingleInstance` | `fd-lock` on `<data>/instance.lock` + a Unix socket to forward "show window" | same | named pipe |
| `OpenExternal` | `xdg-open` / portal OpenURI | `open` | `ShellExecute` |
| `MicPermission` | none | AVCaptureDevice authorization, plus `NSMicrophoneUsageDescription`, `NSCameraUsageDescription` and screen-capture keys in Info.plist (SHELL-56) | none |

Close-to-tray stays opt-in and is forced off when no SNI watcher exists (CLAUDE.md invariant 10).

## 9. Web content: arcade and iframe actions, kept out of the main process

The arcade has to be byte-compatible with js-dos 8.4.0. That means the same emulator WASM, the same `persist(true)`
save ZIP, and HumbleNet's IPX-over-WebRTC for mixed native/Electron matches. The iframe actions (HTTP-43) need a
sandboxed web view. A native DOS core (DOSBox in Rust or C) would reproduce neither the save format nor the HumbleNet
wire without first capturing them (fixtures S2 and N1 do not exist). The lean answer is to **reuse the vendored js-dos
bundle in a system web view**, but not in our process:

- `pa-webhost` is a separate binary (feature `web`, on by default on Linux/macOS) using `wry` 0.58.2 (WebKitGTK 4.1 /
  WKWebView). The main process spawns it when a cabinet or iframe panel opens and kills it on close. They talk over a
  Unix socket with length-prefixed JSON: open game, save blob up, load save down, close, key focus. Saves still go
  through the room (`pa-wire`).
- So the 100+ MB of a web engine costs nothing while you stand in the world, and a WebKit crash cannot take the world
  down.
- Honest cost: WebKitGTK is a system dependency. It is present on this machine (2.54.3), but an AppImage cannot
  reasonably bundle it. When it is missing at runtime, the cabinet shows "Arcade needs WebKitGTK" and iframe actions
  open in the system browser. Both are recorded deviations. WebKit vs Chromium behaviour for js-dos (OPFS, WebRTC in
  WebKitGTK) is **unverified**. WebKitGTK's WebRTC support depends on how the distribution built it, which makes
  multiplayer in particular a real risk (#4).

## 10. Packaging, updater, build

- **Linux**: `native/scripts/package-appimage.sh` (appimagetool, downloaded and hash-pinned into
  `native/target/tools/`). The binary links glibc, libasound and libdbus (both are on every desktop), and libopus,
  which is linked statically through the `opus` static feature. That needs a libopus.a, so when no system static
  library exists the script builds it with `cc` from a vendored tarball. **CMake is not installed here**, and
  audiopus_sys's bundled build uses CMake, so the script avoids it. libwebrtc comes in statically from the prebuilt
  archive.
- **macOS**: `native/scripts/package-macos.sh` assembles the `.app` (Info.plist with the usage keys, icns, ad-hoc
  `codesign -s -`) and a `.dmg`. Universal binaries come later. There is no auto-update, as today: unsigned updates
  are refused.
- **Windows** (later): an NSIS script. Nothing in the design blocks it. The blockers are listed in OPEN.md (screen
  capture, tray probing semantics, os_crypt with DPAPI).
- **Updater**: `self_update` 1.3.3 against the project's GitHub releases. It is Linux AppImage only, user-triggered
  only, and offered by the version gate exactly as SHELL-32 and SHELL-57 describe. It does **not** replace the
  Electron updater feed, because the native app has its own release assets.
- **Build-time policy**: `default = ["matrix", "conference", "voice", "web"]`. `cargo build --no-default-features`
  (world + chrome + room only) must stay under about 90 s clean on this machine and is the inner-loop build. CI builds
  both. The workspace sets `opt-level = 1` for dev dependencies and 3 for `pa-render` and `pa-wire` in dev, so
  debugging stays usable. Expect the full default build to be dominated by matrix-sdk and libwebrtc linking. The time
  is not measured yet.

## 11. Importing the Electron client's settings

This is one-shot, read-only and runs at first start (shell.md §5.3, O-03). It reads `<config>/Pixel Agents/`
(`APP_NAME` in `desktop/src/appPaths.ts`; the directory name constant is taken from there and pinned by test):
- `pixel-config.json` (serverUrl, closeToTray: re-validated), `trusted-certs.json` (including the "array of arrays
  loads as host 0" quirk: reproduce on read, never write it back), `mumble.json`.
- Secrets (`pixel-token.bin`, `mumble-secrets.bin`, `timetracking-secrets.bin`): Chromium `os_crypt`. On Linux: `v11`
  uses the key from the Secret Service item, `v10` uses the fixed key, then AES-128-CBC with PBKDF2-SHA1 (1 iteration,
  `saltysalt`). On macOS: the Keychain item `<app> Safe Storage` with 1003 iterations. Implemented with
  `aes`/`cbc`/`pbkdf2`/`sha1` (RustCrypto). **Any failure degrades to "sign in again"**, which is the spec's
  recommendation Q-02. The import never writes into the Electron directory and never takes its lock.
- Chromium `Local Storage` (`pa-zv-*`, `pa-last-zone`) is **not** imported, per shell.md. No LevelDB dependency.

## 12. Workspace layout

```
native/
  Cargo.toml                 workspace, [workspace.dependencies] pins every version above
  rust-toolchain.toml        pinned stable (MSRV policy: stable − 2)
  crates/
    pa-shared/      pure port of shared/ (no IO, no deps beyond serde): poses, cadence, orientation,
                    layout→instances, walls, warp curves, tv maths, race clock, commands, camera,
                    delta smoother, ZoneConfig rules
    pa-wire/        sans-IO Colyseus protocol + schema v5 decoder + msgpack messages + RoomState types
    pa-net/         tokio: HTTP, TOFU trust, WS transport, room session/reconnect, auth/TOTP/OIDC
                    pairing, art + TV fetch/upload, loading-phase machine, TimeTracking client
    pa-render/      wgpu batcher, atlas, textures, display list, cull, camera, scheduler
    pa-scene/       OfficeScene port minus drawing: state mirror, interpolation, input→intents,
                    bubbles, markers, race HUD model, selection, follow camera
    pa-ui/          egui chrome: pa-* widgets, panels, dialogs, chat, settings, editors, admin, HUD
    pa-audio/       cpal I/O, rings, mixer, APM wrapper, chimes
    pa-mumble/      Mumble protocol + session (feature voice)
    pa-conference/  LiveKit glue, video upload path (feature conference)
    pa-matrix/      matrix-sdk glue, compat algorithms, timeline VMs (feature matrix)
    pa-platform/    traits + cfg(linux|macos|windows) + noop; Electron import
    pa-app/         binary: event loop, wiring, settings file, session restart
    pa-webhost/     helper binary (wry), feature web
  oracle/           Node/tsx fixture generators importing ../../shared, ../../client read-only
  fixtures/         committed JSON/PNG goldens, one dir per spec
  scripts/          *.sh front doors (build, oracle, package, fetch-webrtc, resource-check)
  docs/             spec/, design/, OPEN.md
```

Dependency direction: `pa-shared` ← `pa-wire` ← `pa-net`; `pa-shared` ← `pa-render`; `pa-scene` depends on shared +
wire types, not on net or render (it emits draw lists and intents); `pa-ui` depends on `pa-scene` view models;
`pa-app` alone knows everything. `pa-shared`, `pa-wire` and `pa-scene` build and test on any target with no system
libraries, and that is what cross-checking macOS and Windows starts from.

## 13. Threading and async model

| Thread | Owns | Talks via |
|---|---|---|
| **main** (winit) | window, wgpu device/queue, egui `Context`, `pa-scene` state, the display list | receives `UserEvent` via `EventLoopProxy`; sends `Command` over `tokio::mpsc` |
| **tokio workers ×2** | room session, HTTP, Matrix sync, LiveKit signalling, Mumble TCP, platform D-Bus | `mpsc` to the session tasks, proxy to main |
| tokio blocking pool | PNG/GIF decode, TV picture packing, sqlite (inside matrix-sdk), os_crypt import | results returned as `UserEvent::Asset` |
| **audio** (cpal callbacks + one DSP thread) | APM, Opus encode/decode, jitter rings, mixer | `rtrb` rings only; parameters through `arc-swap`; no locks or allocation in callbacks |
| libwebrtc internal threads | PeerConnection, capture | LiveKit SDK streams → tokio tasks |
| `pa-webhost` process | WebKit | Unix socket |

Rules:
- **State patches are decoded on the room task**, which owns the `pa-wire` decoder. They are sent to main as
  already-typed `StateChange` batches, one per patch, so main never parses bytes and the room task never touches
  rendering state.
- Main never blocks on the network. A `Command` is fire-and-forget, and any answer comes back as a `UserEvent`.
- Every task is spawned under the session's `CancellationToken`. `Session::restart` cancels the tree and rebuilds it:
  this replaces `reloadApp()`, and that is what makes "every per-zone cache starts empty" true.

## 14. Porting shared logic and proving it

1. **Inventory first**: sharedlogic.md lists about 120 symbols from 29 modules. Each one gets a Rust function in
   `pa-shared` with a doc comment naming the TS source file and line.
2. **Golden fixtures come from the TypeScript original, never hand-written**: `native/oracle/<spec>/*.mts` scripts run
   with `node --import tsx` from the repo root, import `shared/src/**` (and pure client helpers through small
   harnesses) read-only, sweep the inputs the specs name (render.md 8.1, sharedlogic.md 8.4, ui.md 8.2, wire.md 8.1,
   ...), and write JSON to `native/fixtures/`. `native/scripts/oracle.sh --check` regenerates and diffs. A changed
   fixture is a reviewed change.
3. **Rust tests are table-driven** over those files. Numbers are compared bit-exactly as f64, except for the
   `Math.pow`/`powf` last-ulp case named in render.md 8.1, where the tolerance is written down next to the fixture.
4. **JS semantics are ported deliberately**: `ToInt32 & 7` for masks, `NaN` propagation for angles, `parseInt` prefix
   parsing, `toFixed` rounding, UTF-16 lengths (chat cap 200, bubble 120), the ECMAScript trim set. A `pa-shared::js`
   module holds these helpers, each with its own fixture.
5. **Behaviour over time** (character clock, warp re-seed, delta smoother, idle machine, loading order) is proven by
   recorded traces from a stub-clock harness (render.md 8.2).
6. **Pixels**: the geometry capture (render.md 8.3) is the main oracle. A list of `(depth, texture rect, quad corners,
   alpha, tint, flip)` from a patched headless Chromium run of the real client against an isolated `MOCK=8` server,
   compared against `pa-render`'s draw list from an offscreen wgpu run (lavapipe/llvmpipe in CI). Pixel diffs are
   second, at integer zoom.
7. **Known TS defects** (kart origin, stale badge, sprint-percentage ÷100, chime name mismatch, Electron meeting link)
   each get a decision and an OPEN.md line. Anything not decided is reproduced.

## 15. Verifying macOS (and later Windows) from a Linux-only machine

- **Compile-check on Linux**: the pure crates (`pa-shared`, `pa-wire`, `pa-scene`, `pa-ui`) build and test for
  `x86_64-unknown-linux-gnu`; `cargo check --target aarch64-apple-darwin` works for them without an SDK. Crates with C
  or Objective-C dependencies cannot be checked that way, and this proposal does not pretend otherwise.
- **CI on real macOS runners** is the actual verification. A workflow file is drafted at `native/ci/macos.yml`. It
  cannot be placed in `.github/` by us (outside `native/`), so installing it is an owner action, recorded in OPEN.md.
  It runs the fixture suites, an offscreen wgpu (Metal) render of the geometry oracle scenes, a headless room join
  against an isolated server started in the job, and the packaging script, and uploads the `.dmg`.
- **A human pass on a real Mac** is still needed for what cannot run headless: microphone and camera permission
  prompts, Accessibility permission for hotkeys, the tray, notifications, the dock badge, Keychain import of the
  Electron secret, and screen capture. These are listed as a release checklist (shell.md 3.11–3.13 items), and no
  macOS feature counts as done without it.
- **Windows**: the same CI shape with `windows-latest`, starting as compile plus pure tests only.

## 16. Order of work (each step ends with something measurable)

1. `pa-shared` + oracle generators for render/sharedlogic 8.1. **Gate**: all goldens green.
2. `pa-wire` + codec fixtures + fuzz. **Gate**: a headless join to an isolated `MOCK=8` server decodes 60 s of patches
   identically to the JS decoder's `toJSON()` dump.
3. `pa-render` + `pa-scene` + `pa-app` (no-default-features build). **Gate**: geometry oracle on the 15 scenes, plus
   the resource oracle (still world < 0.5 %, animated ≤ 5 % at 2560×1440, hidden ≈ 0 %, < 150 MB). **If the budgets
   fail here, the architecture is wrong, and we find out before any media work.**
4. `pa-ui` chrome + HTTP/auth/TOFU, then Electron import.
5. `pa-audio` + `pa-mumble`, then `pa-conference`, then `pa-matrix`, then `pa-webhost`.
6. Packaging, macOS CI, real-Mac checklist.

## 17. Risks, ordered by how likely each is to sink the project

1. **UI chrome volume and parity in egui.** ui.md (92 features), editors.md (66), matrix.md (103) and conference.md
   (111) describe hundreds of DOM-styled surfaces. This is the largest body of work, and text metrics can never match
   Chromium exactly. Likelihood high, impact schedule. Mitigation: pa-* widget functions first, a per-run text
   tolerance in the oracle agreed up front, and the editors/admin views last.
2. **libwebrtc via `webrtc-sys` prebuilt downloads.** The build fetches a binary from LiveKit's releases. If an
   artifact disappears or lags a toolchain, conference, screen share **and the APM** stop building. Because Mumble's
   AEC also relies on it (§7.1), this risk reaches voice too. Mitigation: hash-pinned cache via `fetch-webrtc.sh`,
   `aec3` / `webrtc-audio-processing` as a gated fallback for the APM, and LiveKit behind a feature so the world never
   depends on it. Whether its defaults (simulcast layers, DTX/RED, dynacast) can all be set as listed is unverified
   (conference.md HIGH RISK).
3. **Render-on-demand vs. behavioural parity.** Matching the TS frame index exactly while waking only at boundaries
   depends on porting the delta smoother and accumulator semantics under irregular redraw intervals (render.md 3.18).
   A mismatch shows as animations drifting by a frame. Interpolation at 60 Hz while 20 Hz patches flow may on its own
   approach the 5 % budget on slow GPUs/drivers (unmeasured; the ceiling depends on driver present cost, not our 0.25
   ms).
4. **Arcade compatibility through a system WebKit.** js-dos in WebKitGTK/WKWebView instead of Chromium (OPFS, WASM
   threads, WebRTC for HumbleNet) is unproven, and WebKitGTK can't be bundled in an AppImage. Mixed native/Electron
   multiplayer may simply not work. Impact is contained by the helper process and the feature flag, and the world is
   unaffected.
5. **Schema v5 decoder written here.** It is about 2k lines of subtle refId and refcount logic with no upstream to
   lean on. It is well-fixturable (the JS decoder is the oracle), which keeps the likelihood moderate. A bug shows up
   as a corrupted world, so fuzzing and the 60 s live comparison are gates, not extras.
6. **GPU driver memory and the 150 MB line.** It is outside our code. The GL-backend switch is the only lever.
   Unmeasured.
7. **TOFU verifier correctness and coverage.** Wrong in one direction it weakens TLS; wrong in the other it breaks
   self-hosted servers. LiveKit signalling may not accept our verifier at all. The test matrix in §5.4 is mandatory.
8. **Matrix parity of JS-SDK algorithms and the forced re-verification.** Room naming and unread counts come from our
   compat port, not the SDK. Users will see a new device on first native login.
9. **Wayland specifics.** Global shortcuts become portal-bound (a user-visible deviation), the tray depends on an SNI
   host, and IME and occlusion events depend on the compositor.
10. **Weakly maintained leaves**: `deep_filter` (2022), `nokhwa`, `self_update`. Each is feature-gated or swappable
    behind a trait, so the cost is contained.
11. **Bidi rendering in egui** (unverified). It is confined to text-heavy views, and the mitigation is small.

## 18. Honest status, and what goes into OPEN.md

Done: this document, and crate existence/version checks for every crate named. Verified by running code: only that
`aws-lc-rs` 1.19.0 builds here without CMake. Verified by reading crate source: libwebrtc 0.4.2 exposes
`AudioProcessingModule` and a `DesktopCapturer` (macOS/Linux, Wayland via `glib-main-loop`); `webrtc-sys` downloads
prebuilt libwebrtc in `build.rs`; `global-hotkey` 0.10.0 has no Wayland backend; epaint 0.37 depends on `harfrust`,
`skrifa` and `vello_cpu`; tungstenite 0.30 has no deflate feature. Everything else, including every budget number for
native, is a plan, not a result.

Candidates for `native/docs/OPEN.md` (none of them asks for a server change):
- No permessage-deflate offered (tungstenite). Join payload uncompressed.
- A native connect timeout of 30 s (WIRE-51 deviation), and per-fetch timeouts in the loading phase (render 8.4(c)).
- Native sleeps between animation frame boundaries instead of the 120-frame grace (sharedlogic HIGH RISK).
- Physical-pixel rendering at fractional DPR (render 8.4 item 2).
- Wayland global shortcuts are bound in the portal UI, so the accelerator grammar is advisory.
- Camera background filters are absent in v1.
- DeepFilterNet only with feature `dfn`; otherwise APM NS.
- Matrix: a new device on first native login; the IndexedDB crypto store cannot be imported.
- LiveKit signalling may not honour the TOFU store.
- Arcade/iframe need WebKitGTK at runtime on Linux; without it there is a message, or the system browser for iframes.
- The macOS CI workflow must be installed by the owner (`.github/` is outside `native/`).
- Windows: screen capture (`xcap`), os_crypt DPAPI import, tray semantics. Compile-only at first.
