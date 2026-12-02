# Proposal: native client on Bevy

Status: proposal, 2026-11-27. Nothing in it is built; no line of code exists yet. Every crate version
below was looked up on crates.io on 2026-11-26/27 (`cargo search`, `cargo info`, the crates.io API).
"Verified" means I read the published source of that exact version (unpacked from the cargo cache,
path:line cited). "Unverified" means it is an assumption that a named spike must settle before any code
depends on it.

Stance: **Bevy 0.20 is the engine for the world and for all chrome.** The world is ECS entities drawn by
Bevy's 2D renderer; the chrome is `bevy_ui` + `bevy_ui_widgets` with our own skin kit. `bevy_egui` is
allowed only behind a `dev-tools` feature (inspector), never for user-facing text. The argument for that
split, and where it hurts, is in §3.

---

## 0. The decision in one table

| Area | Choice (version verified 2026-11-26/27) | Notes |
|---|---|---|
| Engine, ECS, 2D renderer | `bevy` 0.20.1 (wgpu 30, winit 0.30.13) | features: `2d`, `ui`, `x11`, `wayland`, no 3D, no audio, no gilrs |
| Render-on-demand | `bevy_winit` `UpdateMode::Reactive` driven by our `FrameScheduler` | verified `bevy_winit-0.20.0/src/winit_config.rs:84-135` |
| Chrome | `bevy_ui` + `bevy_ui_widgets` 0.20.1 + own `pa-kit` | headless widgets incl. `text_input`, `menu`, `modal`, `dialog`, `popover`, `tabs`, `slider`, `scrollarea` (verified file list) |
| Text | `bevy_text` 0.20 = `parley` 0.11 + `swash` | bidi, colour glyphs, IME preedit, selection (verified, §3) |
| Dev overlay only | `bevy_egui` 0.43.1 (egui 0.36) | feature `dev-tools`; never for user text (no bidi, verified) |
| Async runtime | `tokio` 1.54.1 | one multi-thread runtime, 2 workers, off the Bevy thread |
| HTTP | `reqwest` 0.13.5 on `rustls` 0.23.46 | 0.24 is only a `-dev` pre-release; stay on 0.23 |
| TLS trust | own TOFU verifier wrapping `rustls-platform-verifier` 0.7.1 | one `ClientConfig` for every connection (§5.3) |
| WebSocket | `yawc` 0.5.0 (RFC 7692 permessage-deflate) | `tokio-tungstenite` 0.30.0 has no deflate feature (verified feature list) |
| MessagePack | `rmpv` 1.3.1 (decode to `Value`), `rmp` 0.8.15 (encode) | any numeric encoding accepted per field (WIRE-50) |
| Colyseus client + schema v5 | **written here** (`pa-colyseus`) | no usable Rust client exists (§5.1) |
| Matrix | `matrix-sdk` 0.20.0 + `matrix-sdk-ui` 0.20.0 (Timeline) + `matrix-sdk-sqlite` 0.20.0 | sync v2, not `RoomListService` (§6) |
| HTML / regex for Matrix | `html5ever` 0.40.1, `fancy-regex` 0.20.2 | JS look-around semantics |
| LiveKit | `livekit` 0.12.1 / `libwebrtc` 0.4.2 / `webrtc-sys` 0.3.55 | prebuilt libwebrtc downloaded at build (§7) |
| Camera | `nokhwa` 0.10.11 → `NativeVideoSource` | V4L2 / AVFoundation / MSMF |
| Screen share | libwebrtc `DesktopCapturer` (PipeWire portal allowed) | verified `webrtc-sys-0.3.55/src/desktop_capturer.cpp:49` |
| Echo cancel / NS | libwebrtc APM (`libwebrtc::native::apm`) | same APM Chromium used; also used for Mumble |
| Audio I/O | `cpal` 0.18.2 | ALSA (PipeWire/Pulse through ALSA), CoreAudio, WASAPI |
| Opus (Mumble) | `opus` 0.4.0 (libopus via `opusic-sys`), fallback `opus-rs` 0.1.42 | bundled libopus needs `cmake`, absent here (§8) |
| Neural denoise | DeepFilterNet3 ONNX via `tract-onnx` 0.23.10; fallback `nnnoiseless` 0.5.2 | `deep_filter` 0.2.5 last released 2022: rejected |
| Mumble protocol | **written here** (`pa-mumble`), `prost` 0.14.6 | `mumble-protocol` 0.4.1 last released 2021: rejected |
| Global hotkeys | `global-hotkey` 0.10.0 (X11, macOS, Windows) + `ashpd` 0.14.3 `global_shortcuts` portal (Wayland) | verified portal module present |
| Tray | `tray-icon` 0.27.0 (uses `ksni` on Linux, no libappindicator) | verified dep list includes `ksni` 0.3.6 |
| Notifications | `notify-rust` 4.19.0 | D-Bus; macOS via `mac-notification-sys` |
| Keychain | `keyring` 4.2.0 (Secret Service over zbus, macOS Keychain, Windows) | |
| Clipboard, files, URLs | `arboard` 3.7.0, `rfd` 0.18.0 (portal), `ashpd` `open_uri` | |
| Images | `image` 0.25.10, `png` 0.18.1, own GIF decoder port (TV + Matrix use `gif` 0.14.2 for display only) | TV packer must be byte-exact → port `gifDecode.ts` |
| Web content (arcade, iframe actions) | `wry` 0.58.2 + `tao` 0.38.0 in a **separate helper process** | webkit2gtk-4.1 on Linux (present here, system lib → feature-gated) |
| Electron data import | `rusty-leveldb` 4.0.2, `aes` 0.9.4, `cbc` 0.2.1, `pbkdf2` 0.13.0, `sha2` 0.11.2 | §11 |
| Single instance, locks | `fs4` 1.1.0 | |
| Packaging | AppImage (`appimagetool`), `.app`+dmg via `cargo-bundle` 0.12.0 on a macOS runner | `cargo-packager` 0.11.8 untouched for a year: not relied on |
| Updater | `self_update` 1.3.3 against a native-only GitHub release asset | must not read the Electron feed (SHELL-26) |

---

## 1. Why Bevy, argued properly

The world is the part that costs Electron 48 % of a core, and it is a 2D sprite world with a depth
sort, a runtime atlas, tinting, culling, karts, effects and TV textures. Bevy gives us, out of the box:

1. **A batched wgpu 2D renderer** with per-sprite `rect` into shared atlas images, colour tint
   (multiply), alpha blending, frustum culling of sprites, and NEAREST/LINEAR sampler choice per
   image. That is exactly the "native requirement" column of render.md §7 except two items we must
   write (repeat-sampled tile for rain/beam: a tiny `Material2d` with `AddressMode::Repeat`; history-
   dependent depth ties: §2.4).
2. **An ECS that matches the data.** RoomState collections (`characters`, `pets`, `karts`,
   `furnitureOn`, `tvScreens`, …) map to entities with components; `onAdd/onChange/onRemove` from the
   schema decoder become spawn / `Changed<T>` / despawn. Change detection is what makes an idle frame
   cheap: systems that read `Changed<CharacterSync>` do nothing when nothing arrived.
3. **Reactive scheduling exists in the engine** (`UpdateMode::Reactive { wait, … }`, plus a
   `WinitUserEvent::WakeUp` proxy, `bevy_winit-0.20.0/src/lib.rs:198-227`) — we do not fight the engine
   to stop rendering, which is the whole budget.
4. **One text engine for world and chrome**: parley + swash, i.e. bidi, shaping, font fallback via
   fontique, colour emoji, IME. Labels in the world, bubbles, chat, the admin overlay and Matrix all go
   through it. That is the strongest argument for `bevy_ui` over egui (§3).
5. **Headless rendering to an `Image`** without a window, which is how the pixel oracle runs (§12)
   without ever opening a window on the user's session.
6. **Cross-platform today**: Vulkan on Linux, Metal on macOS, DX12 on Windows through wgpu; winit for
   X11/Wayland/macOS/Windows; no system graphics package beyond the driver.

Where it hurts (said up front, each one is in the risk list §14):

- **Bevy releases break API every ~4 months.** We pin 0.20 and upgrade deliberately, at most once per
  release, behind the full oracle. Our own code must stay thin over Bevy (render and UI adapters only);
  everything that is protocol, shared logic or state lives in Bevy-free crates.
- **`bevy_ui` is not a mature widget toolkit.** `bevy_ui_widgets` is headless; its `EditableText`
  explicitly lacks placeholder, undo/redo, password masking, rich text and AccessKit for the field
  (verified in the module doc, `bevy_text-0.20.0/src/editing.rs:40-66`). We write those. ui.md has 92
  features and matrix.md 103; the chrome is the bulk of the work regardless of engine, and on Bevy we
  build more of the widget layer ourselves than we would on a desktop toolkit.
- **Memory baseline is unmeasured.** wgpu + a Vulkan driver + Bevy's world is plausibly 70–110 MB RSS
  before our data; the 150 MB budget is reachable only with discipline (§4.5). Gate M0 measures it in
  week one; if an empty Bevy 2D app with `bevy_ui` exceeds 90 MB PSS on Intel/Mesa, this proposal
  loses its main argument and should be reconsidered.
- **Every update renders.** Bevy has no "nothing changed, skip the GPU frame" — each reactive wake runs
  extract + render. So a wake must be rare and justified; pointer motion is the one frequent wake and
  we coalesce it (§4.3).
- **The webview cannot be avoided entirely** (arcade with HumbleNet byte compatibility, iframe actions);
  it lives in a helper process that only exists while used (§10).

---

## 2. The world on Bevy

### 2.1 Data flow
`pa-colyseus` (tokio) decodes patches into a Bevy-free `pa-state::World` mirror and emits
`StateEvent { collection, key, kind: Add|Change|Remove, fields }` over a crossbeam channel, then calls
`EventLoopProxy::send_event(WakeUp)`. A Bevy system `drain_net` (first in `PreUpdate`) applies events to
components. Room messages `'m'` go the same way as `RoomMessage` events. Nothing in Bevy talks to a
socket; nothing in the net layer knows Bevy.

### 2.2 Entities
| Wire thing | Bevy entity | Components |
|---|---|---|
| CharacterSync | 1 root + child sprites (body, helmet, marker, label, bubble) | `Pawn`, `CharacterView`, `Interp {x,y,tx,ty}`, `PoseClock`, `Sprite`, `DepthKey` |
| PetSync | same shape | `PetView`, scuffle partner link |
| Kart | sprite + skid-mark pool | `KartView`, `SnapAt` |
| Furniture placement (from `layoutLoaded`) | one sprite per placement | `Placement`, `AnimGroup?`, `OnState`, `TvScreen?` |
| Ground cells, decals, walls | static chunks (§2.5) | `Static` |
| Placed images, map text labels | sprites / `Text2d` | never culled (render.md RENDER-26) |
| Warp, scuffle cloud, badges | child sprites with `Material2d` where tiled | `EffectClock` |

### 2.3 Atlas, sampling, colour
- Runtime atlas pages are Bevy `Image`s (1024², `Rgba8Unorm`, **not** sRGB, NEAREST); sheet cells and
  SpriteData go in via our port of `render/sprites.ts` packing so the mirror and the 28 % clipped
  seated shift are reproduced exactly (render.md 3.8). Sprites reference `(page handle, rect)`.
- Colour handling follows render.md §7: decode PNG to straight RGBA8 (honouring `gAMA`/`iCCP`/`sRGB`
  the way `createImageBitmap` does — the fixture generator lists which served PNGs carry them), then
  apply Chromium's 8-bit premultiply round-trip `round(c·a/255)` and divide back before upload, then
  blend straight-alpha. Settled against the oracle (render.md 8.4 item 1), not by argument.
- Camera: `Camera2d` with `OrthographicProjection { scale = 1/zoom }`, scroll not rounded, background
  `#171514`. Phaser's `pixelArt` canvas upscale at DPR>1 is reproduced by rendering at logical size
  into an offscreen target and blitting NEAREST to the swapchain (DPR decided explicitly, render.md
  3.3 item 4: snapping is in CSS px = logical px).
- Markers (☕ 💧 💤 🏆 💫) and labels: `Text2d` with the bundled `FS Pixel Sans` and a bundled colour
  emoji font; parity target is size/position/halo, not glyph pixels (render.md §7).

### 2.4 Depth order
Bevy's `Transparent2d` phase sorts by `z`. We never let it break ties: `DepthKey` computes the TS depth,
and a `DepthOrder` system ports Phaser's stable sort **including its history** — it keeps the previous
frame's order and re-sorts it stably, exactly as `sortByDepth` does on the display list (render.md
3.6, RENDER-25). The resulting rank becomes `z = rank * 1e-4`, unique per entity. Cost: one sort of
the visible set when any depth changed; skipped otherwise.

### 2.5 Static world and culling
Ground, wall and decal cells are up to 19 360 objects on Monza. Two options, chosen by measurement in
spike R1:
- **(a)** one sprite entity per cell with Bevy's visibility culling. Simple; visibility iterates all
  entities each awake frame (~20k AABB tests).
- **(b)** bake each 32×32-cell chunk of *flat* layers into a chunk texture at build time (exactly
  integer positions, NEAREST, same blending → pixel-identical, proven by the pixel oracle) and keep
  depth-sorted cells (`occludes` decals, walls) as sprites. Draw calls fall to tens.
We start with (a) and keep (b) as the planned optimisation, because (a) is the obvious port and (b)
must be proven identical. The ref-image repaint (render.md 4.3) rebuilds affected chunks and, unlike
the TS, **wakes** the loop (documented deviation that only removes a stale picture).

### 2.6 Clocks (render.md 3.18) — the part that interacts with render-on-demand
Two clocks, ported exactly:
- **Wall clock** (`Instant` → ms): every *phase* (furniture animation, scuffle frame, sip loop, TV
  frame, skid marks, kart carry age). Pure function of time → can be evaluated at any frame.
- **Game clock** (Phaser's smoothed delta): every *accumulator* (character `animTimer`, warp timer,
  interpolation `k`, kart catch-up, drive-zoom ease). In the TS this clock advances only while the
  loop is awake, at ≤1000/60 ms per frame when unfocused.
The trick that makes parity compatible with the budget: in the TS a scene with any accumulator running
is *busy* and therefore renders at display rate, so its game clock equals wall time at 60 Hz steps. We
keep a **virtual 60 Hz game clock**: while the TS would be busy, `game_time` advances by the number of
whole 1000/60 ms steps elapsed (smoother ported verbatim, fed those steps), whether or not we drew in
between; while the TS would be asleep (≥120 idle frames, hidden), it is frozen. Accumulators are then
evaluated in closed form (`frame = floor(acc / cadence)`) at the next draw. The traces in render.md
8.2 compare tick by tick against this clock, not against our draw times.

---

## 3. Chrome: why `bevy_ui`, not egui, and how chat lives in it

### 3.1 The disqualifier for egui
egui 0.36 (what `bevy_egui` 0.43.1 pins; egui 0.37 is out but not yet supported by `bevy_egui`) now
shapes with harfrust, but **has no bidi**: `epaint-0.36.0/src/text/font.rs:829` reads
`// TODO(emilk): heed bidi characters`, and `text_layout.rs:1366` says RTL needs "script-aware
splitting once RTL/bidi support is added". Chat, Matrix, display names and room names are user
content; the current client renders them with `dir="auto"` (matrix.md §7). Shipping a chat that
renders Arabic or Hebrew in reverse is a correctness failure, not a polish item. Two text stacks would
also mean two font atlases (memory) and two fallback behaviours.

### 3.2 What `bevy_text` 0.20 gives (verified)
- Layout by parley 0.11, glyph raster by swash with `Source::ColorOutline(0)`, `ColorBitmap`, then
  `Outline` (`bevy_text-0.20.0/src/font_atlas.rs:200-205`) → colour emoji from COLR and CBDT/sbix fonts.
- Generic `Emoji` family mapping (`parley_context.rs:139`), fontique system font collection → CJK
  fallback from installed fonts.
- `EditableText`: IME preedit with selection (`text_edit.rs: PreeditCursor`), bidi, grapheme-aware
  delete, word moves, multi-click select, clipboard, max length, filters, read-only mode with selection
  (`editing.rs:10-31, 323`).
- `complex_script_segmentation` feature for Thai/Khmer line breaking.

### 3.3 What we write (`pa-kit`), with sizes honestly estimated
| Piece | Why | Estimate |
|---|---|---|
| Skin: `.pa-*` tokens as Bevy components/bundles (panel, head, button variants, seg, chip, menurow, list-row, thumb), 2 px borders, bevels as nine-slice images | ui.md tokens, one look | 1 week |
| Modal stack with inert lower layers, Esc/backdrop/window-level Enter semantics (ui.md 3.15) | `<dialog>` top layer | 3 days |
| Text field on `EditableText`: placeholder, password mask (render masked string, keep real text in a component), undo/redo ring, AccessKit `TextInput` node | missing upstream | 1.5 weeks |
| **Rich static text with selection and links** (§3.4) | chat, Matrix timeline | 3 weeks |
| Virtualised list (fixed + variable height, stick-to-bottom, anchor on prepend) | chat log, Matrix timeline, admin tables | 2 weeks |
| Tooltip, popover, menu positioning, resize grips, docking variables | ui.md 3.11/3.16 | 1 week |
| Animated image node (GIF/APNG/WebP frames scheduled through `FrameScheduler`) | Matrix pictures, TV preview | 3 days |

### 3.4 The chat and timeline widget
- **A message is one `Text` node with `TextSpan` children** (bold, italic, code, link colour,
  mention pill colour). Formatted bodies go through `html5ever` → our sanitiser (port of the
  `DOMParser` path, matrix.md §7) → spans. Emoji are ordinary characters in the span text; fallback
  to the bundled emoji font happens in parley.
- **Direction:** per message, `unicode-bidi`-style first-strong detection (port of `dir="auto"`)
  sets the paragraph base direction; parley does the rest.
- **Links:** after layout, `TextLayoutInfo` gives positioned glyphs with their span index and byte
  range; a pointer hit maps to a span; spans carry a `Link(url)` component. Click opens via the
  platform `open_uri`. Hover sets the cursor and tooltip.
- **Selection across a message (and across messages):** our own `TextSelection {anchor, focus}` in
  (message entity, byte offset) space, hit-tested with the same glyph data, highlighted by drawing
  rects behind the text node, copied as plain text (and as the HTML subset for Matrix copy). Selection
  across messages is a pa-kit feature, not a parley one; this is the single largest custom widget.
- **Images inline:** an `ImageNode` row below/after the text, decoded off-thread by `image`, size-
  capped thumbnails cached per mxc URI, bounded LRU (memory contract), revoked on sign-out.
- **IME:** when a field gains focus we set `Window::ime_enabled = true` and `ime_position` to the caret
  rect every time it moves; winit 0.30 delivers `Ime::Preedit/Commit` on Wayland (text-input-v3), X11
  (XIM) and macOS (NSTextInputClient). Enter while `is_composing` does not submit.
- **Accessibility:** Bevy's AccessKit adapter (`bevy_a11y`, `accesskit` 0.25.2) exposes nodes from
  `bevy_ui_widgets` (buttons, checkbox, slider, tabs, list, text_input carry `AccessibilityNode`); we add
  labels (MATRIX-97 accessible names) and live-region nodes for new messages. Honest limit: Chromium's
  DOM accessibility tree is richer than anything we will build; screen-reader parity is a stated
  deviation to record in OPEN.md, with a minimum bar (every control named, chat lines announced).

---

## 4. Reaching the idle budgets

### 4.1 Mechanism
`WinitSettings { focused_mode: Reactive { wait, react_to_device_events: false, … }, unfocused_mode: same }`
and a `FrameScheduler` resource that, at the end of every update, computes the **next deadline** and
writes it into `wait`:

```
next = min over visible things of:
  next pose-frame boundary of each animating character/pet (cadence from pose_cadence port)
  next furniture animation boundary (animationFrameAt)
  next TV frame boundary (only TVs inside the view)
  sip / scuffle / warp / flicker clocks while active
  bubble / tooltip expiry (`until`)
  "now + 1/refresh" while any interpolation is converging or a kart moves, or the camera eases
  caret blink in a focused text field (500 ms)
  animated image frame in visible chrome
  Duration::MAX if none
```
Network events, input and timers in tokio wake the loop through `WakeUp`; window events wake it
natively. `PipelinedRenderingPlugin` is removed (it exists to overlap frames we do not want, and
adds a render thread). Present mode `Fifo`.

### 4.2 Budget arithmetic (to be measured, not believed)
- **Still world:** no deadline → `wait = MAX` → 0 updates/s. CPU ≈ 0 apart from tokio idling on
  sockets and the 15 s Mumble ping. Matches the budget by construction.
- **Animated zone:** a typing agent is a 300 ms cadence → 3.3 draws/s; ten seated agents with
  unsynchronised phases → up to ~33 draws/s, each draw culled to the viewport. Walkers interpolate,
  so while somebody walks we draw at display rate (TS parity for smoothness), capped at 60 Hz.
  A draw at 2560×1440 with ~2k visible sprites should cost ≈0.5–1 ms CPU (extract + batch + submit);
  at 33/s that is ~3 % of a core. With one walker at 60 Hz it is ~6 %, which is **over budget** — the
  mitigation is a configurable 30 Hz cap for interpolation-only frames when nothing is under the
  pointer, recorded as a presentation deviation if adopted. Spike R2 measures both.
- **Hidden/occluded/minimised:** on `WindowOccluded(true)` or minimise we set the camera inactive and
  `wait = MAX`; patches still arrive and are applied to the Bevy-free mirror only (no wake, no ECS
  run) — the `drain_net` channel is drained in bulk on the next wake. Matrix sync, Mumble, workStatus
  heartbeat and LiveKit keep running on tokio (shell.md SHELL-55).

### 4.3 Pointer-motion wakes
Every `CursorMoved` is a wake in the TS. We keep it a wake but coalesce: hover hit-testing and tooltip
update run, and we draw only if the hover result changed (tooltip visible, hover target changed).
Bevy still runs its schedule (~0.1–0.3 ms expected with change detection), but skips the GPU frame:
the render app is gated by a `NeedsRedraw` flag via a custom run condition on `RenderApp` extraction.
Whether that gate is possible without patching Bevy is **unverified** (spike R2); fallback is to
accept a GPU frame per pointer event, as Electron does.

### 4.4 Parity notes
The TS keeps the loop awake forever when a selected character exists, when any pose cadence > 0, and
counts grace/sleep in frames (scene.md). We reproduce the *picture* those produce, not the CPU: the
picture only changes at boundaries, so drawing at boundaries is behaviour-identical (sharedlogic.md
high risk is resolved this way, and §2.6 keeps the accumulators exact).

### 4.5 Memory plan for < 150 MB
Bevy `2d`+`ui` only; no `bevy_audio`, `bevy_gilrs`, `bevy_pbr`, `bevy_gltf`; image formats `png` only in
Bevy (our own decoders elsewhere); atlas pages created on demand; furniture atlas kept as one image;
TV pictures one texture each, freed when unreferenced (memory contract); Matrix media LRU with a byte
cap; matrix-sdk stores in SQLite on disk; the webview never resident unless the arcade/iframe is open;
LiveKit/WebRTC (~40 MB) only during a call — "the world alone" budget excludes calls. Gate M0 (empty
app) and M1 (uponu + 300 MOCK agents) measure PSS with `smem`-equivalent `/proc/<pid>/smaps_rollup`.

---

## 5. Network, Colyseus, TLS

### 5.1 Colyseus: written here
There is no maintained Rust Colyseus *client*. `colyseus` 0.3.0 / `colyseus-schema` 0.2.0 are a
server port that targets "@colyseus/schema@4 binary wire format" via derive macros (fixed field
indices; 117 recent downloads). The server here speaks schema 5.0.19 and WIRE-05/49 require decoding
by the reflection handshake, bound **by field name**. So `pa-colyseus` contains:
- matchmake POST (`reqwest`), WS connect with `_authToken` (`yawc`, permessage-deflate negotiated),
  JOIN_ROOM ack, ROOM_STATE / PATCH / DATA / LEAVE codes, ping auto-reply, close-code classification,
  no timeouts except those recorded in OPEN.md (WIRE-51);
- a table-driven schema v5 decoder: reflection → `TypeTable`; refs, `MapSchema`/`ArraySchema`
  operations, `DELETE_AND_ADD`, refId GC; numeric fields accept any msgpack number (WIRE-50 — `rmpv`
  yields `Integer|F32|F64`, we convert per declared type; epoch-ms timestamps arrive as float64 0xCB);
  never closes the session on a decode error (WIRE-49: log once, keep rendering, raise the version chip);
- typed send API generated from one table of the 59 client→server types so an unknown type cannot be
  sent (wire.md high risk: an unregistered type closes with 4002).
Proof: byte transcripts recorded from an isolated server (port from the task's command line, MOCK=8)
by the JS SDK and by us, decoded into the same JSON; plus fuzzed patches through both decoders
(Node oracle in a sidecar, §12).

### 5.2 Threading of the net layer
One tokio runtime (2 workers) owns: room socket, art/TV HTTP, Matrix, LiveKit signalling, Mumble TCP,
updater, TimeTracking. Results reach Bevy through bounded crossbeam channels + `WakeUp`. Large decodes
(PNG sheets, TV pictures, GIF) run in `tokio::task::spawn_blocking`, never on the Bevy main thread.

### 5.3 One TLS policy for everything (http.md 3.16, shell.md SHELL-60)
`pa-tls` builds a single `Arc<rustls::ClientConfig>` with a custom `ServerCertVerifier`:
1. delegate to `rustls-platform-verifier` (OS trust store incl. NSS on Linux, Keychain on macOS);
2. on **any** failure, compute Chromium's `sha256/<base64>` fingerprint of the leaf exactly as
   http.md 3.16 defines it and accept if `trusted-certs.json` lists it for the *hostname*;
3. otherwise surface a TOFU prompt (CN-only subject/issuer as the dialog shows) and fail the handshake;
4. `verify_tls12_signature`/`verify_tls13_signature` always run through the crypto provider — the
   handshake signature is never skipped (http.md high risk).
Consumers: reqwest (`use_preconfigured_tls`), yawc (rustls connector), matrix-sdk
(`ClientBuilder::http_client(reqwest::Client)` verified at `matrix-sdk-0.20.0/src/client/builder/mod.rs:497`),
LiveKit signalling (pluggable `livekit_net::WsConnection` transport, verified
`livekit-signaling-0.3.0/src/signal_stream.rs:70` — we register our yawc transport), Mumble TCP.
Not covered: TURN-over-TLS inside libwebrtc (BoringSSL with its own roots) — recorded in OPEN.md.

---

## 6. Matrix with E2EE
- `matrix-sdk` 0.20.0 (`e2e-encryption`, `sqlite`, rustls) for sync v2, crypto (vodozemac), 4S,
  key backup, cross-signing, media; `matrix-sdk-ui` 0.20.0 `Timeline` for per-room event
  aggregation (edits, reactions, threads, UTDs, read receipts).
- **Not** `RoomListService`: it needs simplified sliding sync on the homeserver, and the JS client
  uses `/sync` v2 against whatever homeserver the user has. Room list, names and unread counts are our
  port of the JS algorithms (matrix.md §3.8 high risk: room/member naming, UTD codes and unread
  recount must come from matrix-js-sdk, not Rust SDK defaults). `pa-matrix` is a Bevy-free
  view-model: it turns SDK streams into `RoomListModel`, `TimelineModel` (diffs), `Signals` coalesced
  per tick (port of `queueMicrotask` batching).
- Store: SQLite per namespace with the 32-byte storage key; single-writer lock with `fs4`
  (MATRIX-18 `locked-out` refusal). The Electron IndexedDB crypto store cannot be imported, so the
  first native login is a **new device**: the user verifies it or restores from key backup. That is
  a visible deviation in OPEN.md, not a bug.
- UI: room list and timeline are `pa-kit` virtualised lists (§3.4); composer is the pa-kit text field
  with mention completion; attachments via `rfd`, paste via `arboard` (image → PNG), uploads with
  progress through matrix-sdk's send-attachment progress stream.
- Notifications: `pa-platform::notify` with the 120/500 truncation and click-to-focus; attention =
  focused and not occluded (SHELL-54).

---

## 7. LiveKit (conference)
- **Build:** `webrtc-sys` 0.3.55 downloads a prebuilt libwebrtc when absent
  (`build.rs:113`); on Linux it needs only glib/gobject/gio headers (present: glib 2.90.1) and
  lazy-loads X11/drm/gbm for capture; libva is used if found. So no system install, but **the build
  needs network** the first time (cache it under `native/target`). macOS links system frameworks only.
- **Options must be set**: `RoomOptions { adaptive_stream: true, dynacast: true }` — both default to
  false in 0.12.1 (`livekit-0.12.1/src/room/mod.rs:469-470`) while livekit-client 2.22 as used here
  turns them on. Publish defaults (VP8, h720 with h180/h360 simulcast, Opus 48 kbit/s DTX+RED, screen
  1080p15) are set explicitly per conference.md and checked against a recorded JS publish.
- **Video into the renderer:** each subscribed track → `NativeVideoStream` on tokio → I420 frames.
  v1: `yuv_helper::i420_to_abgr` (libyuv SIMD) on a blocking task into a reused buffer → Bevy `Image`
  update (only the newest frame is kept; older ones dropped) → `WakeUp`. v2 (if CPU shows): three R8
  plane textures + a `UiMaterial` doing YUV→RGB on the GPU. Tiles are `ImageNode`s in the call window;
  a video frame is a wake source but only for a visible tile.
- **Camera:** `nokhwa` 0.10.11 captures (V4L2, AVFoundation) → `NativeVideoSource::capture_frame`.
  macOS needs `NSCameraUsageDescription` (SHELL-56).
- **Screen share:** libwebrtc `DesktopCapturer` with `set_allow_pipewire(true)` — on Wayland this goes
  through the xdg-desktop-portal ScreenCast picker; on X11 and macOS the source list feeds our own
  picker (conference.md 2.J). Unverified until spike L2 runs on GNOME/KDE Wayland and macOS 14+.
- **Mic path:** cpal capture → libwebrtc APM (AEC on, NS on unless DFN3, AGC off) → gain 0..20 →
  limiter → `NativeAudioSource`. Remote audio: per-participant `NativeAudioStream` → gain → our mixer
  → cpal output device chosen at runtime (setSinkId equivalent).
- **Filters (blur/background):** MediaPipe selfie segmenter as ONNX on `tract-onnx`, applied before
  `capture_frame`. Late phase; until then the menu entries are hidden (stated deviation).

## 8. Mumble
- `pa-mumble`: framing `[u16 type][u32 len]` with the 8 MiB cap, `prost` messages from the vendored
  `Mumble.proto`, Mumble varint, the legacy voice packet (Opus, target 0, seq += 2 per 20 ms frame,
  empty terminator), **TCP tunnel only** — the current client has no UDP and no OCB2; UDP is a later
  optional improvement, not parity. TLS through `pa-tls` (Mumble servers are usually self-signed →
  the shared TOFU store).
- Opus: `opus` 0.4.0 links libopus (`opusic-sys` 0.7.7, `bundled` = cmake build). This machine has no
  `cmake` and no system libopus (`pkg-config libopus` fails) → feature `opus-c` off by default here;
  `opus-rs` 0.1.42 (pure Rust, released 2026-11-10) is the default **only after** an interop test
  decodes/encodes against libopus test vectors and a Murmur round trip. Recorded in OPEN.md.
- Capture/playback: cpal; APM from libwebrtc for AEC/NS (the largest functional gap named in
  mumble.md, closed by reusing the same APM Chromium used). If the `conference` feature is off, APM
  is unavailable → fallback `sonora` 0.3.0 (pure-Rust WebRTC APM port), gated by an echo test.
- DFN3: the ONNX model run by `tract-onnx`, 48 kHz, 10 ms hops; fallback `nnnoiseless` as a recorded
  deviation if tract's latency is above 10 ms per frame.
- Jitter ring (128-frame blocks, 80/250/500 ms), per-user gain, deafen and talking dots: ported 1:1
  from MumbleVoice; pure logic in `pa-mumble`, tested with recorded packet traces.

## 9. Platform services (`pa-platform`, one trait per service, cfg-gated modules)
| Trait | Linux | macOS | Windows (later) |
|---|---|---|---|
| `Hotkeys` | X11: `global-hotkey`; Wayland: `ashpd` GlobalShortcuts portal (user binds in the portal UI; the accelerator grammar maps to a suggestion) | `global-hotkey` | `global-hotkey` |
| `Tray` | `tray-icon` (ksni SNI); availability via the same D-Bus probe as `probeTrayHost` | `tray-icon` (NSStatusItem) | `tray-icon` |
| `Notify` | `notify-rust` (D-Bus), action → focus | `notify-rust`/`mac-notification-sys` | `notify-rust` (WinRT) |
| `Secrets` | `keyring` Secret Service; refuse plaintext | Keychain | Credential Manager |
| `Badge` | SNI tooltip/overlay; `com.canonical.Unity.LauncherEntry` | dock badge (`objc2-app-kit` 0.3.2) | taskbar overlay |
| `Files/Clipboard/OpenUri` | `rfd`+portal, `arboard`, `ashpd::open_uri` | `rfd`, `arboard`, `NSWorkspace` | same crates |
| `Attention` | window focused && !occluded | same | same |
| `SingleInstance` | `fs4` lock in the data dir + local socket to raise the window | same | same |
Each trait has a `Null` implementation so the workspace builds and tests headless.

## 10. Arcade and other web content
js-dos 8.4.0 (DOSBox WASM + HumbleNet IPX-over-WebRTC) and EmulatorJS are the content. Mixed
native/Electron multiplayer and cross-device saves require byte compatibility with js-dos's broker and
its `persist(true)` ZIP (arcade.md high risks). Re-implementing DOSBox+HumbleNet natively cannot
promise that. So: **`pa-webview`, a separate helper binary** (`wry` 0.58.2 + `tao` 0.38.0) started on
cabinet open and killed on close. It loads the same vendored js-dos bundle from the app package
(HTTP-38: client files come from the bundle), receives the authenticated arcade URLs and the bearer
over a stdin/stdout JSON channel, and returns save ZIPs to the main process, which uploads them as
the TS does. A separate process keeps GTK's main loop away from winit, frees the ~150 MB of WebKit
the moment the cabinet closes, and isolates crashes. The same helper hosts HTTP-43 `iframe` actions
(https only, sandboxed). Linux needs webkit2gtk-4.1 (present here: 2.54.3; a system library → feature
`webview`, and without it the cabinet shows "Arcade needs WebKitGTK" — recorded in OPEN.md). The world
budget is defined "with the world alone", so the helper is outside it, and documented as such.

## 11. Importing the Electron client's settings
On first start, if the Electron `userData` (`DATA_DIR` constant from `desktop/src/appPaths.ts`) exists:
- `trusted-certs.json` → copied with the loader quirk preserved (array-of-arrays → host "0").
- `mumble.json` → mapped field by field.
- `localStorage`: Chromium LevelDB under `Local Storage/leveldb`, read with `rusty-leveldb` 4.0.2,
  origin `app://bundle`, the keys listed in ui.md §5 / matrix.md §5.1 / conference.md §5.
- `pixel-token.bin`, `mumble-secrets.bin`, `timetracking-secrets.bin`: Electron `safeStorage`.
  Linux: `v10`/`v11` prefix, AES-128-CBC, key = PBKDF2-SHA1(password, "saltysalt", 1 iter, 16 B),
  password from the Secret Service item the Electron app created (via `keyring`/`oo7`), `v10` with
  "peanuts". macOS: Keychain "<app> Safe Storage", 1003 iterations. Windows: DPAPI + `Local State`.
  All unverified against real files (shell.md high risk) → fixture F-15 first; on any failure the
  import degrades to "sign in again", never to a crash or a partial token.
- Never written back; the Electron app keeps working side by side.

## 12. Porting and proving shared logic
- `pa-shared` is a Bevy-free, I/O-free crate: pose→column, cadence, `poseChain`, orientation table,
  `turnedExtent`, `entryFor`, `resolveOnState`, `animationFrameAt`, TV frame delay/grid, warp styles,
  race clock, commands registry, zone-id rules, CharacterSpec/PetConfig resolution, `toFixed`, the
  Phaser smoother, camera clamp, GIF decoder, TV packer. One Rust module per TS module, names kept.
- **Fixture generator** `native/tools/fixtures/` (TypeScript, run with `node --import tsx`, imports
  `shared/` and selected `client/` modules read-only) writes JSON/PNG goldens under
  `native/fixtures/`; Rust tests load them. Exact equality for integers and strings; for floats the
  TS `Number` → f64 path compared bit-for-bit (we port JS `Math.round`, `toFixed`, ToInt32 semantics
  explicitly).
- **Differential fuzzing**: `proptest` 1.12.0 generates inputs, a long-lived Node sidecar evaluates the TS on
  them, mismatches shrink to a minimal case. Runs in CI, not on every `cargo test`.
- **Frame traces** (render.md 8.2): scripted state sequences replayed in the TS with a fake clock and
  in Bevy headless; per-tick pose column, frame index, depth rank compared.
- **Pixel oracle** (render.md 8.3): Bevy renders headless to an `Image` (no window); the TS renders
  through Phaser in headless Chromium (Playwright, installed locally under `native/tools`, no system install), same
  state + camera → PNG diff, required byte-identical for ground/sprites, tolerance only for text and
  emoji glyphs.
- **Wire**: transcripts from an isolated server, decoded by the JS SDK and by `pa-colyseus` into the
  same JSON; arcade/meeting/admin flows driven by headless clients (no windows).

## 13. Workspace layout and threading

```
native/
  Cargo.toml                 workspace, [workspace.dependencies] pins every version in §0
  crates/
    pa-shared/               ported shared logic (no deps beyond std, serde)
    pa-state/                Bevy-free mirror of RoomState + message model + scene logic (input rules,
                             click priority, camera follow, pending conference, race HUD model)
    pa-colyseus/             matchmake, WS, schema v5 reflection decoder, typed sends
    pa-tls/                  TOFU verifier, trusted-certs.json, shared ClientConfig
    pa-http/                 reqwest client, bearer, art/TV/admin/account routes, retry policy (http.md 3.10b)
    pa-art/                  PNG decode + premultiply quantisation, atlas packer, sheet store, GIF, TV packer
    pa-matrix/               matrix-sdk wrapper + JS-algorithm view models
    pa-livekit/              feature `conference`: livekit wrapper, capture, video frame bridge
    pa-audio/                cpal I/O, APM, mixer, chimes/race synth (port of sound.ts/raceSound.ts)
    pa-mumble/               protocol, voice packets, jitter ring, session service
    pa-platform/             traits + cfg(linux|macos|windows) impls + Null impls
    pa-import/               Electron userData import
    pa-render/               Bevy plugin: world entities, atlas images, depth, cull, effects, scheduler
    pa-ui/                   Bevy plugin: pa-kit widgets, panels, chat, Matrix UI, editors, dialogs
    pa-app/                  binary: wiring, boot/auth state machine (http.md 4.1), settings, updater
    pa-webview/              helper binary (feature `webview`)
  tools/fixtures/            TS generators (read-only imports of shared/, client/)
  fixtures/                  committed goldens
  docs/                      specs, design, OPEN.md
```
Rule: only `pa-render`, `pa-ui`, `pa-app` depend on Bevy. Everything testable runs without a GPU.

Threads: **main** = winit + Bevy schedule (single-threaded executor: the world is small and the
multi-threaded executor's parking costs idle CPU; measured choice in R2); **tokio** 2 workers for all
I/O; **blocking pool** for decodes; **cpal** callback threads (lock-free SPSC rings to/from the
Mumble/LiveKit tasks); **libwebrtc** internal threads during calls; **helper process** for web content.
Bevy ↔ rest: crossbeam channels in, `EventLoopProxy` wake; commands out through an unbounded
`tokio::mpsc` (sends never block the frame).

## 14. Verifying macOS from a Linux-only machine
What can be done here: `cargo check --target aarch64-apple-darwin` for the pure-Rust crates
(rustup target only; crates with C build scripts — `webrtc-sys`, `opusic-sys` — need the SDK and are
excluded via features), cfg-gated code compiled by CI, and every Bevy-free test. What cannot: linking,
running, Metal rendering, permissions, Keychain, tray, notifications. So macOS verification is
**a GitHub Actions `macos-14` (arm64) and `macos-13` (x64) runner** running: build, unit tests, the
headless pixel oracle on Metal, a scripted smoke run that joins an isolated server started on the
runner, and `cargo-bundle` + `hdiutil` packaging with ad-hoc signing (`codesign -s -`, matching the
Electron `identity: "-"`). Interactive checks (IME with Kotoeri/Pinyin, camera/mic/screen permission
prompts, tray, notifications) are a written manual checklist run on real hardware by the owner before
each release; until done they are reported as unverified, not passed.

## 15. Phases and gates
| Phase | Content | Gate (all measured, numbers recorded) |
|---|---|---|
| S0 spikes (2 wk) | M0 memory of empty Bevy 2D+UI; R1 static world strategy; R2 reactive scheduler + render gating; T1 parley chat widget with Arabic/Hebrew/CJK/emoji + IME on Wayland/X11; L1 livekit build+join; O1 opus-rs interop | M0 ≤ 90 MB PSS; R2 still world 0 wakes/min; T1 correct bidi + IME preedit; L1 joins a LiveKit room headless |
| P1 world (6 wk) | pa-shared + fixtures, pa-colyseus, pa-tls, pa-http, pa-art, pa-render, minimal chrome (connect, sign-in, chat line) | golden fixtures green; wire transcripts equal; pixel oracle green on uponu/raceway; budgets: still 0 %, animated ≤5 % @2560×1440, hidden ≈0 %, ≤150 MB |
| P2 chrome (8 wk) | pa-kit, all ui.md/scene.md panels, editors, admin overlay, TV dialog + packer | ui.md 3.22 payload table equal; packer byte-exact |
| P3 voice/video (8 wk) | Mumble, LiveKit, devices, hotkeys, tray, notifications | Murmur interop; mixed native/Electron call; echo test |
| P4 Matrix (8 wk) | pa-matrix + UI | matrix.md fixtures; E2EE with Element; new-device flow |
| P5 shell (4 wk) | import, updater, packaging, arcade helper, macOS CI | F-15 import; AppImage + dmg run on clean machines |

---

## 16. Risks, ordered by how likely each is to sink the project

1. **Chrome volume on a young UI stack.** ~400 features across ui/scene/editors/matrix/conference
   specs, on `bevy_ui` where we write rich-text selection, virtual lists, undo, masking and
   accessibility ourselves, and where each Bevy release may change UI APIs. Most likely failure mode:
   the world ships in months and the chrome takes a year. Mitigation: pa-kit isolates Bevy UI APIs;
   upgrade Bevy at most once per release; phase P2 is sized honestly; if T1 fails, the fallback is a
   different UI layer (not egui, see §3.1) — which would mean leaving this proposal.
2. **LiveKit Rust parity** (conference.md high risk): adaptive stream/dynacast/simulcast layers,
   data-channel `destinationIdentities`, token refresh, PipeWire screen share, prebuilt libwebrtc
   download at build time. If spike L1/L2 fails, the only fallback is the webview helper for calls,
   which breaks the call-time budget (not the world budget).
3. **Memory budget with Bevy + wgpu** (M0). If the baseline is ~100 MB, 150 MB with a populated world,
   atlas pages, fonts (CJK fallback, emoji) and matrix-sdk caches is tight. A failure here undermines
   the reason for the rewrite.
4. **Render gating inside Bevy (§4.3).** If a wake cannot skip the GPU frame without patching Bevy,
   pointer motion costs a full frame per event; acceptable (Electron does the same) but erodes the
   animated budget at 2560×1440.
5. **Arcade byte compatibility** needs the webview; WebKitGTK's WebRTC/WASM behaviour differs from
   Chromium's (HumbleNet uses WebRTC data channels). Unverified; might force "arcade multiplayer only
   between Electron clients" as a recorded deviation.
6. **Electron secret import** (safeStorage formats, keyring item identity): may only ever degrade to
   "sign in again". Low impact, high likelihood.
7. **Matrix: new device on first login** and JS-algorithm ports (room names, unread counts): users see
   "unverified session" once; mismatched unread counts would be visible daily.
8. **Opus without cmake**: `opus-rs` interop unproven; libopus needs a build tool not on this machine.
9. **Wayland global shortcuts** depend on the compositor's portal (KDE yes, GNOME recent versions, wlroots
   varies); where missing, hotkeys work only while focused — recorded deviation.
10. **TOFU verifier mistakes** (accept-on-any-failure while still checking signatures) — small code,
    catastrophic if wrong; covered by a test matrix with expired, wrong-name, self-signed and
    bad-signature certificates.
11. **TURN-over-TLS trust inside libwebrtc** bypasses our store; only matters for self-signed TURN.
12. **Bevy reactive mode regressions across releases** (it has changed shape before); pinned and
    covered by an idle-CPU test in CI (count updates over 60 s of a still world = 0).
