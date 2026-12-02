# Native client: architecture

Status: decided 2026-11-27. This is the architecture every work package builds against. Nothing
in it is implemented yet: no crate, no fixture and no measurement exists. Every crate version was
confirmed on crates.io on 2026-11-27; claims marked **(read)** were checked in the published
source of that exact version under `~/.cargo/registry/src`, with the path given in §2. Claims
marked **(spike)** are not facts yet; they are the first acceptance tests, and §12 says what
happens if one fails.

**Finalised 2026-11-27 after the dependency spikes** ([`SPIKES.md`](SPIKES.md)): amendments A1-A12
in §16 resolve every blocker and major objection; the plan table is [`PLAN.md`](PLAN.md). The
spikes built, linked and partly ran the riskiest crates on this machine; they did not compile
anything for macOS or Windows, and they ran nothing against a live server of any kind.

Inputs: the three proposals in `native/docs/design/` (Bevy, UI-first/Slint, lean/egui), all
twelve specs in `native/docs/spec/` (802 feature IDs), CLAUDE.md, and the task's ground rules.
Deviations from the TypeScript client and owner decisions are recorded in
[`OPEN.md`](OPEN.md). None of them needs a server change.

---

## 0. The decision in one paragraph

**The lean proposal is the base: winit 0.30.13 owns the window and the loop, wgpu 30.0.2 draws the
world through a sprite batcher written here, egui 0.37.0 draws the chrome in the same pass, and
one tokio runtime does all I/O.** Four things are grafted onto it. From the Bevy and Slint
proposals: **a real text stack (parley 0.13 + swash) for every string a user or a server wrote**,
because egui still has no bidi (**read**, `epaint-0.37.0/src/text/unicode.rs:15`); the **virtual
60 Hz game clock** that keeps Phaser's accumulators exact while frames are skipped; **yawc** for
permessage-deflate; and **classic /sync v2** for Matrix. Two things are new, found while checking
the proposals: **egui replay** (a frame where only the world changed re-submits the previous
egui primitives instead of re-running the UI) and **redraw backpressure**, because winit reports
no occlusion on Wayland or Windows (**read**, `winit-0.30.13/src/event.rs:421`), which all three
proposals assumed it did.

| Layer | Choice (crates.io, 2026-11-27) |
|---|---|
| Window, input, loop | `winit` 0.30.13, `ControlFlow::WaitUntil` driven by our scheduler |
| GPU | `wgpu` 30.0.2 (Vulkan / Metal / DX12; runtime switch to GL) |
| World renderer | `pa-render` (ours): one pipeline, 1024² atlas pages (`etagere` 0.3.0), stable depth sort, RENDER-26 cull |
| Chrome | `egui` + `egui-winit` + `egui-wgpu` 0.37.0, house skin in `pa-kit`; `accesskit_winit` 0.34.2 |
| User-content text | `parley` 0.13.0 + `swash` 0.2.10 in `pa-text`, painted into egui and into world atlas pages |
| Headless UI tests | `egui_kittest` 0.37.0 (AccessKit queries, wgpu snapshots) |
| Async | `tokio` 1.54.1, 2 workers + blocking pool |
| TLS | `rustls` 0.23.46 on `aws-lc-rs`, `rustls-platform-verifier` 0.7.1, one TOFU verifier for every connection |
| HTTP / WebSocket | `reqwest` 0.13.5; `yawc` 0.5.0 (permessage-deflate, our `TlsConnector`) |
| Colyseus + schema v5 | written here (`pa-wire`), msgpack via `rmpv` 1.3.1 |
| Matrix | `matrix-sdk` + `matrix-sdk-ui` 0.20.0, features `e2e-encryption, sqlite, bundled-sqlite, rustls-aws-lc-rs, automatic-room-key-forwarding`, classic /sync v2 |
| LiveKit | `livekit` 0.12.1 (`default-features = false`) / `libwebrtc` 0.4.2, prebuilt libwebrtc fetched once by `fetch-webrtc.sh` and passed through `LK_CUSTOM_WEBRTC` |
| Audio | `cpal` 0.18.2, libwebrtc APM (fallback `sonora` 0.3.0), Opus via `opusic-sys` 0.7.7 (system libopus on Linux, `bundled` on macOS/Windows), `rtrb` 0.4.1 |
| Background filters | `tract-tflite` 0.23.10 on the bundled model with its one custom op cut off and computed in Rust (`pa-media::segment`) |
| Mumble | written here (`pa-mumble`), `prost` 0.14.6, `tokio-rustls` 0.26.6, `p12-keystore` 0.4.1 |
| Platform | `ksni` 0.3.8 (Linux) / `tray-icon` 0.27.0 (macOS, Windows), `global-hotkey` 0.10.0 + `ashpd` 0.14.3 (Linux), `notify-rust` 4.19.0, `keyring` 4.2.0, `arboard` 3.7.0, `rfd` 0.18.0 (xdg-portal), `std::fs::File::try_lock`, `interprocess` 2.4.10, `zbus` 6.5.0 |
| Arcade and iframe pages | `wry` 0.58.2 + `tao` 0.38.0 in `pixel-webhost`, a separate process from a separate Cargo workspace, alive only while used |
| Updater | `self_update` 1.3.3 (`github, reqwest, rustls, archive-tar, compression-tar-gz`), AppImage only, native feed |

---

## 1. How the proposals scored

Each proposal was judged through the three lenses the task names. Scores are 1 (fails the lens) to
5 (meets it with margin). The common parts (Colyseus decoder written here, the TOFU verifier,
matrix-sdk, livekit, an own Mumble crate, a webview helper for the arcade) are the same in all
three and do not separate them.

| Lens | Bevy 0.20 (engine for world + bevy_ui) | UI-first (Slint 1.19 + wgpu viewport) | Lean (winit + wgpu + egui) |
|---|---|---|---|
| **Resource use** | **2**. Idle is fine (reactive mode, 0 wakes). But every wake runs the whole schedule, extract and render; the proposal's own arithmetic puts one walker at 60 Hz at ~6 % of a core, over budget, and whether a pointer wake can skip the GPU frame needs a Bevy patch (unverified). Baseline memory 70-110 MB before data, unmeasured. | **3**. Idle is fine (retained, one timer). But the world is an image inside the Slint scene, so every world frame repaints all chrome through femtovg with no partial redraw, and world-anchored labels and bubbles are toolkit elements moved on every pan frame. At 60 Hz the budget is 0.83 ms per frame for everything; that is the stance's main unmeasured bet. Memory light. | **4**, **5 with the grafts**. A hand batcher at ~0.25 ms per frame, nothing runs when nothing changes, lowest memory. As proposed, egui would still re-run all UI code on every world frame; egui replay (§4.3) removes that. |
| **Compatibility** | **3**. Proper text (bevy_text = parley + swash: bidi, colour emoji, IME). But the widget layer is mostly ours (placeholder, masking, undo, rich-text selection, virtual lists, a11y for fields), on a UI API that changes every release. | **4**. Best text and widgets of the three: parley with complex scripts, TextInput with password mode and undo (**read**, `i-slint-core-1.19.1/items/text.rs:2231, 2685`), accesskit. Weak where we need most: the Matrix timeline (StyledText is fed through a markdown parser, no cross-message selection) and the licence needs AboutSlint and owner sign-off. | **3**, **4 with pa-text**. egui has IME, AccessKit, cross-label selection, but **no bidi** (**read**, `epaint-0.37.0/src/text/unicode.rs:15`, `text_layout.rs:1500`). The proposed fix (a unicode-bidi reorder pass) breaks wrapping, caret and selection. Replaced by pa-text (§5). |
| **Delivery and upkeep by parallel AI agents** | **2**. API churn every ~4 months, agents' Bevy knowledge is several releases old, slow clean builds, and the idle behaviour depends on engine internals that have changed shape before. | **3**. A `.slint` tree compiles into one component per window and the generated Rust types live in the crate that compiled it, so feature crates cannot own their views without a central glue crate that every UI package must edit; unstable interop features pinned to `=1.19.1`. | **4**. Pure Rust; a view is a function in whatever crate owns the feature; `egui_kittest` gives headless AccessKit-driven tests and wgpu snapshots; fast builds; egui is the Rust UI agents know best. The batcher is ours, but it is ~1.5k lines against a fully specified contract (render.md). |
| **Total** | 7 | 10 | 11 (13 with grafts) |

**Base: lean.** Grafted, and why:

- **From UI-first and Bevy: a proper text stack.** Both argued egui loses on bidi and both were
  right (re-checked in 0.37). Rather than swapping the toolkit, every user- or server-originated
  string goes through `pa-text` (parley does bidi, shaping, fallback; swash rasterises, including
  colour bitmap emoji). egui keeps our own fixed chrome strings.
- **From Bevy: the virtual 60 Hz game clock** (§4.2). Lean flagged irregular frame intervals as its
  most delicate parity risk; Bevy's clock removes the risk instead of testing around it.
- **From Bevy and UI-first: yawc** for the WebSocket, because the join payload is 923 KB raw vs
  47 KB deflated on a race map (CLAUDE.md). Lean had chosen tungstenite without deflate.
- **From Bevy: classic /sync v2 for Matrix**, not `RoomListService` (lean and UI-first), because
  RoomListService needs simplified sliding sync on the homeserver while the TS client works with
  any homeserver over /sync v2.
- **From Bevy: CSS-pixel world rendering with a NEAREST upscale** (Electron's own behaviour,
  RENDER-53), instead of lean's physical-pixel rendering. Exact parity, and cheaper at 2560×1440.
- **From UI-first: background filters on `tract-tflite`** with the very `.tflite` the client
  bundles (`client/public/mediapipe/selfie_segmenter.tflite`), instead of hiding the filter menu.
  The spike showed tract-tflite cannot load that file as it is (one MediaPipe custom op); §16 A1
  keeps the same model and runtime by computing that one final operator in Rust.

---

## 2. What was verified for this decision

Read in the published crate source (paths under `~/.cargo/registry/src/index.crates.io-*/`):

| # | Fact | Where |
|---|---|---|
| V1 | egui/epaint 0.37 has no bidi: `TODO(emilk): heed bidi characters`; RTL "once RTL/bidi support is added" | `epaint-0.37.0/src/text/unicode.rs:15`, `text_layout.rs:1500` |
| V2 | egui-wgpu 0.37 targets wgpu 30 and winit 0.30.13; egui-winit 0.37 uses accesskit_winit 0.34 | `egui-wgpu-0.37.0/Cargo.toml:120-131`, `egui-winit-0.37.0/Cargo.toml:94-135` |
| V3 | `Renderer::render(&self, pass, paint_jobs, screen)` is separate from `update_buffers`, so cached paint jobs can be drawn again without re-running egui | `egui-wgpu-0.37.0/src/renderer.rs:506, 964` |
| V4 | winit 0.30 does not emit `Occluded` on Wayland, Windows or Android | `winit-0.30.13/src/event.rs:421` |
| V5 | tray-icon 0.27 defaults to libappindicator (GTK3); a `ksni` feature exists | `tray-icon-0.27.0/Cargo.toml:38-48, 98-110` |
| V6 | yawc 0.5 takes a caller's `tokio_rustls::TlsConnector`; its default features pull ring and webpki-roots; `zlib` is a feature, flate2 is always present | `yawc-0.5.0/src/native/builder.rs:132`, `Cargo.toml:63-93` |
| V7 | LiveKit signalling and HTTP go through pluggable process-wide transports (`set_ws_client`, HTTP client) | `livekit-net-0.2.0/src/lib.rs:44-53`, `livekit-signaling-0.3.0/src/lib.rs:1247` |
| V8 | matrix-sdk accepts our reqwest client | `matrix-sdk-0.20.0/src/client/builder/mod.rs:497` |
| V9 | matrix-sdk-ui's Timeline is built on the event cache, not on sliding sync; classic `/sync` is `Client::sync` | `matrix-sdk-ui-0.20.0/src/timeline/builder.rs:165-172`, `matrix-sdk-0.20.0/src/client/mod.rs:3788` |
| V10 | `opus` 0.4.0 depends on opusic-sys with default features, and opusic-sys's default `bundled` needs cmake; without `bundled` it links the system library (`OPUS_LIB_DIR`, `OPUS_LIB_STATIC`) | crates.io dependency API; `opusic-sys-0.7.7/build.rs` |
| V11 | Slint 1.19.1 has `unstable-wgpu-30`, `renderer-femtovg-wgpu`, parley 0.12 with `complex-scripts`; TextInput has password mode and undo | `slint-1.19.1/Cargo.toml:158-230`, `i-slint-core-1.19.1/Cargo.toml:422`, `items/text.rs:2231, 2685` |
| V12 | parley 0.13.0 (2026-11-12) is current; parley ships a `PlainEditor` | crates.io; `parley-0.12.0/src/editing/editor.rs` |
| V13 | `selfie_segmenter.tflite` has 246 operators: 110 DEQUANTIZE, 43 CONV_2D, 22 RELU, 14 ADD, 11 DEPTHWISE_CONV_2D, 11 HARD_SWISH, 11 LOGISTIC, 10 AVERAGE_POOL_2D, 10 MUL, 3 RESIZE_BILINEAR and one custom `Convolution2DTransposeBias` at index 244 (1x128x128x16 in, 1x2x2x16 weights, bias [1], out 1x256x256x1), followed only by LOGISTIC into the output | a flatbuffer walk of the bundled file (Node, 2026-11-27) |
| V14 | tract-tflite registers every builtin above; its registry is private, so a custom-op hook cannot be added from outside, while the generated flatbuffer types (`tract_tflite::tflite`) are public | `tract-tflite-0.23.10/src/lib.rs`, `src/ops/{cnn,math,nn,element_wise}.rs` |
| V15 | libwebrtc's build reads `LK_CUSTOM_WEBRTC` before downloading | `webrtc-sys-build-0.3.21/src/lib.rs:81` |
| V16 | aws-lc-rs has a `prebuilt-nasm` feature (Windows without NASM); opusic-sys's `bundled` = `dep:cmake` | `aws-lc-rs-1.19.0/Cargo.toml:88`, `opusic-sys-0.7.7/Cargo.toml:32` |
| V17 | rfd 0.18.0 defaults to `xdg-portal` + `wayland` (no GTK unless `gtk3`), MSRV 1.92 | `cargo info rfd@0.18.0` |

Built, linked or run on this machine in throwaway spike crates (`native/spikes/`, details in
[`SPIKES.md`](SPIKES.md)): the gfx stack including an egui_kittest snapshot; yawc with our
`TlsConnector`; matrix-sdk with the feature set of A7; livekit with `default-features = false`
plus libwebrtc's APM; opus round trip, sonora, cpal enumeration; tract-onnx loading all three
DFN3 models; ksni/ashpd/global-hotkey/tray-icon with target-split manifests; wry with tao 0.38;
self_update with the A4 feature set. Not done by the spikes: any `--target` compile, any live
server, any window.

Checked on this machine with `pkg-config` and `which` (nothing installed):

- Present: `opus` 1.6.1 (the pkg-config name is `opus`; the Bevy proposal's "libopus absent" was
  the wrong name), `webkit2gtk-4.1` 2.54.3, glib/gio 2.90.1, `libpipewire-0.3` 1.6.11, alsa
  1.2.16.1, dbus 1.16.4, x11, xkbcommon, wayland-client, libva, libdrm, gbm, Mesa EGL; `protoc`,
  `ninja`, `clang`, node 24.11.
- Absent: `cmake`, `meson`, a lavapipe Vulkan ICD (wgpu sees only RADV Vulkan and radeonsi GL), Xvfb, weston,
  `murmurd`, `livekit-server`, any Matrix homeserver.
- The client bundle carries `deepfilter/DeepFilterNet3_onnx.tar.gz` and
  `mediapipe/selfie_segmenter.tflite`, so the native client can run the same models.
- The server reads `LIVEKIT_URL`, `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET`, `MUMBLE_HOST`,
  `MUMBLE_PORT`, `MUMBLE_CHANNEL`, `TIMETRACKING_URL` from its environment, so a test can point an
  isolated server at a local LiveKit without changing it.

Corrections to the proposals that came out of this: all three assumed `Occluded` works
everywhere (V4); Bevy said tray-icon uses ksni (only with a feature, V5); lean said tungstenite
was acceptable (it costs 20x on the join payload); Bevy named `opus` 0.4.0 with a cmake build (V10)
when the system library is present and reachable without cmake.

---

## 3. Decisions

Every disagreement between the proposals, and every choice the specs leave open, resolved.

| # | Topic | Choice | Why | Rejected |
|---|---|---|---|---|
| D1 | Who owns the window and loop | `winit` 0.30.13 directly; `ControlFlow::WaitUntil(next_deadline)` | Render on demand is the budget; nothing else may own the loop | Bevy (`UpdateMode::Reactive` still runs extract+render per wake), Slint (owns loop and full-window repaint), eframe, macroquad, ggez, Fyrox |
| D2 | World renderer | Our sprite batcher on wgpu 30 (`pa-render`) | render.md §7 asks for exactly a batcher plus Phaser's sort, cull and snapping, which any engine would have to be bent to reproduce | Bevy 2D renderer; Slint image viewport |
| D3 | UI toolkit | egui 0.37 via egui-winit/egui-wgpu, skin in `pa-kit` | Views as functions in any crate (parallel work), headless tests with egui_kittest, fastest builds, best agent familiarity | bevy_ui (young, churn), Slint (single compilation unit, licence, timeline), iced 0.14 (no release in a year, no a11y) |
| D4 | Text for user content | `pa-text`: parley 0.13 + swash 0.2.10, bundled FS Pixel Sans + a bundled CBDT colour-emoji font; painted as egui meshes and into world atlas pages | Bidi, shaping, fallback and colour emoji that egui lacks (V1) | egui text + unicode-bidi reorder (breaks wrapping and selection); swapping the whole toolkit for text alone |
| D5 | Text inputs | egui `TextEdit` wrapped by `pa-kit::TextField` (IME, undo, password, AccessKit) | Ships the input behaviours today; only bidi *while editing* is wrong, recorded in OPEN.md | A parley `PlainEditor` field now (kept as the upgrade path if the owner wants it, open question Q7) |
| D6 | Render scheduling | `FrameScheduler` in `pa-motion`: next pose/furniture/TV boundary, effect clocks, interpolation only while a quantised screen position still changes, egui `repaint_delay`; None means block | 0 wakes in a still world, 3.3 draws/s per typing agent, display rate only while something visibly moves | Phaser's always-awake loop with 120-frame grace (deviation in OPEN.md) |
| D7 | Accumulator clock | Virtual 60 Hz game clock fed to the ported Phaser delta smoother | Frame indices equal the TS at a 60 Hz display even when we draw only at boundaries | Smoothing the irregular real frame gaps (lean): untestable drift |
| D8 | Chrome cost on world-only frames | egui replay: keep the last `ClippedPrimitive`s and buffers, call `render` again without `Context::run` (V3) | A walker in view must not re-run the Matrix timeline 60 times a second | Re-running egui every frame |
| D9 | World-anchored text (names, bubbles, kart prompt, map labels, markers) | Rasterised through pa-text into world atlas pages and drawn by the batcher | A following camera moves them every frame; in egui that would defeat D8 | DOM-like overlays in the toolkit (UI-first) |
| D10 | Hidden window | Occluded/minimised where reported; elsewhere redraw backpressure: a requested redraw not delivered within 1 s means hidden; stop arming animation deadlines until a redraw, input or focus arrives; patches still applied, coalesced to 4 Hz so chimes still fire | V4: Wayland and Windows report no occlusion; Wayland stops frame callbacks for hidden surfaces | Trusting `Occluded` (all three proposals) |
| D11 | DPR | World rendered at CSS-pixel size into an offscreen texture, NEAREST-blitted to the swapchain; egui at physical resolution on top | Exactly what Electron shows (RENDER-53), and the same path serves headless rendering | Physical-pixel world (lean) |
| D12 | Static world | Ground cells in one persistent vertex buffer drawn first; walls, standing decals, furniture, pawns and effects in one display list stable-sorted each frame over the previous order; cull per RENDER-26 | Ground is always lowest; the sort stays small; Phaser tie behaviour kept | Chunk baking (only if a measurement demands it, and only pixel-proven) |
| D13 | Depth ties | Deterministic tie-break: depth, then kind, then id (owner decision 2026-11-27, Q1) | Bug-for-bug parity is not wanted; a deterministic order is simpler and testable | Reproducing Phaser's history-dependent stable sort |
| D14 | WebSocket | `yawc` 0.5.0, `default-features = false`, features `tls` + `zlib`, our `TlsConnector` (V6) | permessage-deflate (20x on the join), same trust | tokio-tungstenite 0.30 (no deflate) |
| D15 | TLS provider | rustls 0.23.46 on aws-lc-rs everywhere (reqwest, yawc, tokio-rustls, matrix-sdk via `rustls-aws-lc-rs`, LiveKit transports, self_update via `reqwest`+`rustls`); a script check (`cargo tree -e normal`) fails on `ring`, `openssl` or `native-tls` in the runtime graph | One provider; aws-lc-rs builds here without cmake (spike). Windows MSVC needs cmake + NASM or the `prebuilt-nasm` feature (V16), set in CI | ring (yawc default, self_update via ureq) as a second provider |
| D16 | Certificate trust | One TOFU verifier: platform verifier first; on any failure accept a stored `sha256/<base64>` for the hostname; else a typed prompt error; signatures always verified | http.md §3.16 and its high risk; shell.md SHELL-60 | Separate stores per subsystem |
| D17 | LiveKit trust | Register our WS and HTTP transports with `livekit-net` (V7) | Self-signed LiveKit hosts work with the stored fingerprint | Accepting "LiveKit uses native roots only" (UI-first R5, lean) |
| D18 | Matrix sync | Classic /sync v2 via `Client::sync`, Timeline from matrix-sdk-ui (V9); JS-SDK names, unread and UTD codes ported in `pa-matrix-model::compat`; matrix-sdk 0.20 with `default-features = false` and `e2e-encryption, sqlite, bundled-sqlite, rustls-aws-lc-rs, automatic-room-key-forwarding` (A7) | Works with any homeserver, like the TS; visible algorithms match the TS; that feature set built and linked in the spike with aws-lc-rs only; bundled sqlite because Windows has none | `RoomListService`/`SyncService` (needs sliding sync); the non-existent `rustls-tls` feature; system libsqlite3 |
| D19 | Opus | `opusic-sys` 0.7.7 target-split (A6): Linux `default-features = false` linking the system libopus 1.6.1 (no pkg-config probe; `OPUS_LIB_DIR` honoured); macOS and Windows `features = ["bundled"]`, built with cmake on their CI runners; our 250-line safe wrapper | No cmake here (V10); no system libopus on macOS/Windows; round trip ran in the spike | `opus` 0.4.0 (forces cmake everywhere), `opus-rs` 0.1.42 (pure Rust, interop unproven), `audiopus` (2021) |
| D20 | Echo cancellation / NS | libwebrtc's AudioProcessingModule when libwebrtc is linked; `sonora` 0.3.0 when built without `conference`; both behind one trait, both must pass the ERLE test (gate S8) before either is the default; the libwebrtc binding exposes only aec/agc/hpf/ns switches, so nothing is tuned | The same APM Chromium ran; voice and calls share one capture chain; both ran in the spike, quality unmeasured | `webrtc-audio-processing` (needs meson or system lib), `aec3`, patching libwebrtc for tuning |
| D21 | DeepFilterNet3 | `tract-onnx` 0.23.10 with the bundled ONNX models and a port of libDF's DSP, feature `dfn3` | Same model as the TS | `deep_filter` 0.2.5 (2022), `nnnoiseless` (different model) |
| D22 | Background filters | `tract-tflite` 0.23.10 on the bundled `selfie_segmenter.tflite` after in-memory surgery: the one custom op (`Convolution2DTransposeBias`, operator 244 of 246) and the LOGISTIC after it are cut off, its input becomes the model output, and those two operators are computed in ~40 lines of Rust (V13, V14); in `pa-media::segment`, wave 1, feature `segment`/`bgfilter`; gate S7 | Same model and same weights as the TS, no converter, no Python, no extra runtime; the spike's failure was that single op | Converting to ONNX offline (no converter here, a committed derived model); a full hand-written runner (all 246 ops); onnxruntime (tens of MB); hiding the menu (only if S7 fails, then DEV-21) |
| D23 | Tray on Linux | `ksni` 0.3.8 directly under `cfg(target_os = "linux")`; `tray-icon` 0.27.0 only under `cfg(not(target_os = "linux"))` | No GTK in the process (V5); tray-icon without features does not compile on Linux (spike) | tray-icon default features |
| D24 | Global hotkeys | `global-hotkey` on X11/macOS/Windows, `ashpd` GlobalShortcuts portal on Wayland | global-hotkey has no Wayland backend | — |
| D25 | Arcade and iframe actions | `wry` 0.58.2 + `tao` 0.38.0 helper binary `pixel-webhost` in its own package and its own Cargo workspace (`pa-webhost`, A2), spawned on demand, killed on close; same vendored js-dos 8.4.0; iframe pages in a helper window; IPC types duplicated on both sides and pinned by shared fixtures | Saves and HumbleNet stay byte-compatible by construction; ~150 MB of WebKit never resident in the world; wry resolves only with tao 0.38 and its GTK tree must never meet the main lock | A native DOSBox/libretro frontend (fixtures N1, S2 do not exist); an embedded child webview (needs GTK in-process on Wayland); the helper as a member of the main workspace |
| D26 | Electron import | Read-only, once, per shell.md §5.6: config, trusted certs, TimeTracking address/user; secrets only if os_crypt decryption succeeds; never the Chromium profile or localStorage | The spec's rule; failure degrades to "sign in again" | LevelDB localStorage import (Bevy) |
| D27 | Native data directory and identity | `pixel-agents-native`, app id `org.pixelagents.native`, window title `pixel-agents · MetroCity` | shell.md §5.6 requires a different directory and lock | Sharing the Electron directory |
| D28 | Join-path timeouts | 30 s on the matchmake POST, the WebSocket connect and the wait for JOIN_ROOM, each ending in a stated error with a retry (owner decision 2026-11-27: fix defects, DEV-22) | A join that can hang forever is a defect | None, as the TS (WIRE-51) |
| D29 | Loading-phase fetch timeout | 30 s per fetch (TS has none and can hang forever, render.md 8.4 item 8c) | A defect the native client does not copy | Hanging forever |
| D30 | Packaging | Shell scripts in `native/scripts/` (appimagetool, `.app` layout, `hdiutil`, ad-hoc `codesign -s -`) | Small, inspectable, no stale tool | `cargo-packager` 0.11.8 (a year without a release), `cargo-bundle` |
| D31 | Updater | `self_update` 1.3.3, `default-features = false, features = ["github", "reqwest", "rustls", "archive-tar", "compression-tar-gz"]` (A4) against a native-only release feed; AppImage only; never on macOS | SHELL-26 and CLAUDE.md invariant 10; that feature set resolved to reqwest 0.13 on aws-lc-rs with no ring (spike) | Reading the Electron feed; the `ureq` route (pulls ring) |
| D32 | Single instance | `std::fs::File::try_lock` on a lock file in the native data dir (stable since 1.89, MSRV 1.95) + `interprocess` local socket forwarding "reveal"; the Matrix store lock uses the same call (A9) | SHELL-03; never the Electron lock; fs4 1.1.0 renamed its API and adds nothing std lacks | `fs4`, `fd-lock` |
| D33 | Threading | Main thread: winit, wgpu, egui, scene, draw list. tokio 2 workers: every socket. Blocking pool: decodes, packing, sqlite. Audio: cpal callbacks + one DSP thread, rtrb rings. libwebrtc's own threads. Helper process for web content | Main never blocks; audio never shares a lock | A Bevy multi-threaded executor |
| D34 | Crate boundaries | 30 packages in 8 waves (§11): 29 workspace crates plus `pa-webhost` in its own workspace; only `pa-render`, `pa-kit` and UI crates touch wgpu/egui; `pa-shared`, `pa-wire`, `pa-motion`, `pa-scene`, `pa-text` are GPU-free and need no system library | Parallel ownership, headless tests; cross-target compile is a CI job, locally only resolution (A11) | Fewer, larger crates (exceed 4k lines, block parallel work) |
| D35 | Ported logic | One Rust module per TS module, names kept, doc comment naming TS path and spec ID; JS semantics in `pa_shared::js` | Reviewable against the original | Re-deriving behaviour from the specs alone |

---

## 4. The world: rendering on demand

### 4.1 Frame pipeline

```
net patch ─► pa-wire decode (tokio) ─► StateEvent batch ─► EventLoopProxy wake (coalesced)
                                                              │
main thread, per wake:                                        ▼
  1 apply StateEvents and ServerMsgs to pa-scene          (always, cheap)
  2 pa-motion: GameClock.advance(now), interpolation
  3 pa-drawlist: rebuild dynamic sprites if anything visible changed
  4 pa-render: stable sort (previous order), cull if camera crossed the quantum, upload dirty
     atlas rects, draw world into the CSS-px offscreen texture   (skipped if world unchanged)
  5 egui: Context::run only if UI input, UI state change or egui asked; else replay (D8)
  6 present: NEAREST blit + egui pass; window.pre_present_notify(); queue.submit
  7 FrameScheduler::next_deadline() → ControlFlow::WaitUntil / Wait
```

### 4.2 Clocks (render.md §3.18, RENDER-51)

- **Wall clock**: one monotonic ms clock; every *phase* (furniture animation, TV frames, scuffle,
  sip loop, skid age, kart carry) is a pure function of it and is evaluated at draw time.
- **Game clock**: while the TS would be busy, it advances in whole 1000/60 ms steps through the
  ported smoother whether or not we drew in between; while the TS would sleep (hidden, or 120 idle
  frames) it is frozen. Accumulators (character `animTimer`, warp timer, interpolation `k`, kart
  catch-up, drive-zoom ease) are evaluated in closed form at the next draw. Traces in render.md
  §8.2 are compared against this clock, not against our draw times.

### 4.3 Budget arithmetic (to be measured at gate G1, not believed)

At 60 Hz the 5 % budget is **0.83 ms of CPU per frame for everything**. The target split for a
world-only frame at 2560×1440: interpolation + dynamic draw list 0.10 ms, sort of ~2 000 mid-layer
sprites 0.02 ms, vertex upload 0.05 ms, egui replay 0.02 ms, encoder/submit/present 0.10-0.20 ms;
about 0.35 ms, i.e. ~2 % of a core while something walks, less while only typing agents animate
(≤ Σ cadences per second). A still world has no deadline and no wake: 0 %. These are design
targets; the resource oracle (§8) decides.

If G1 shows the animated budget missed, the levers in order are: a 30 Hz cap for
interpolation-only frames (a presentation deviation, owner question Q11), the GL backend switch,
then chunk-baking the ground layer.

### 4.4 Memory plan (< 150 MB with the world alone)

Art lives on the GPU only: atlas pages are written with sub-rect uploads and no CPU copy is kept
(the CLAUDE.md lesson about SpriteData). Glyph atlases are bounded. Nothing Matrix, LiveKit or
Mumble is created unless used or configured. The webview helper is a separate process. The GPU
driver's own resident memory is the unknown (risk 3); the lever is the GL backend switch.
"World alone" is measured with no stored Matrix session, no call and Mumble disabled; the other
configurations are reported separately.

---

## 5. Chrome and text

- **One look**: `pa-kit` turns the CLAUDE.md tokens into constants and every `.pa-*` class into a
  widget function; colours, borders and bevels are asserted against the token list. `rem` is
  20 px (ui.md). Text metrics will never equal Chromium's, so chrome geometry is compared with a
  per-text-run tolerance (OPEN.md).
- **Two text paths, one rule**: our fixed strings (labels, buttons, menu items, help text) go
  through egui. **Every string that came from a user or a server** (chat, names, zone names,
  room names, Matrix bodies, quotes, tooltips' names) is shown through `pa_kit::user_text`,
  which lays it out with pa-text (bidi with first-strong direction = `dir="auto"`, shaping,
  fallback, colour emoji), paints glyph quads as an egui mesh from pa-text's glyph atlas
  (registered as an egui texture), supports selection within and across blocks, link clicks,
  copy, and exposes an AccessKit label. A review checklist item and a grep test in each UI crate
  ("no `ui.label(&` on a `String` field of a server type") keep the rule.
- **Inputs**: `pa_kit::TextField` wraps egui `TextEdit` (IME preedit and commit through winit,
  undo, password masking, AccessKit). Bidi while editing is a recorded deviation (D5).
- **Modal stack**: `<dialog>` semantics are ours: only the top modal gets input, lower layers are
  inert, Esc and backdrop per ui.md §3.15, and the window-level Enter quirk reproduced.
- **Views are pure**: `fn show(ui, &View, &mut State) -> Vec<Intent>`. Each UI crate defines its
  own `Intent` enum; room sends travel inside it as `pa_wire::ClientMsg`. Only `pa-app` executes
  intents, so no view touches the network and "the client forwards input" stays structural.
- **Accessibility**: AccessKit via egui for all chrome; the world is one labelled region, as the
  canvas is today. Screen-reader parity with Chromium's DOM is a recorded deviation with a floor:
  every control named (MATRIX-97), new chat lines announced.

---

## 6. Network, protocol and trust

- `pa-wire` is sans-IO: bytes in, typed events out. The schema decoder binds fields **by name**
  from the handshake (WIRE-49), accepts any msgpack number encoding including float64 epoch-ms
  (WIRE-50), drops a patch it cannot decode, reports it once and never closes the session. All
  outgoing message types are one closed enum, so an unregistered type (close 4002) cannot be
  built.
- `pa-net` runs the room session on tokio over yawc (D14), with no join-path timeouts (D28), SDK
  reconnect behaviour, the 4100 kick, the /health poll and deliberate teardown on restart. A
  session restart (zone change, reconnect, re-sign-in) replaces `reloadApp()`: the room task tree
  is cancelled, every per-zone cache is dropped (RENDER-52), the window stays.
- One `Arc<rustls::ClientConfig>` with the TOFU verifier (D16) goes to reqwest (also handed to
  matrix-sdk, V8), yawc, Mumble's tokio-rustls and LiveKit's transports (V7). Not covered and
  recorded: TURN-over-TLS inside libwebrtc (BoringSSL with its own roots) and the TimeTracking
  client, which the spec says uses OS trust only. Linux OS trust is the system CA bundle via
  rustls-platform-verifier, not Chromium's NSS user database: a certificate a user trusted only
  in NSS falls through to the TOFU prompt (OPEN.md).

## 7. Matrix, voice, calls, platform, web content

- **Matrix** (four crates, §11): matrix-sdk 0.20 with sqlite stores per namespace, the
  single-writer lock via `std::fs::File::try_lock`, classic /sync v2 (D18); the visible algorithms from matrix-js-sdk
  42.2 ported in `compat` and fixture-tested. The Electron IndexedDB crypto store cannot be
  imported: the first native login is a new device (OPEN.md). Nothing Matrix starts before an
  identity and a stored session exist (MATRIX-03).
- **Audio** (`pa-audio`): one capture stream and one playback stream, 48 kHz; capture chain APM →
  gain → limiter → meter, tapped as 960-sample frames for Mumble and 10 ms frames for LiveKit;
  one mixer for Mumble speakers, call participants, chimes and race sound, whose output is the
  APM's reverse stream.
- **Mumble**: strict port, TCP tunnel only (the TS never used UDP), legacy voice packets, jitter
  ring and timing exactly as MumbleVoice.
- **LiveKit**: livekit 0.12.1 with the livekit-client 2.22.0 defaults set explicitly
  (adaptive_stream and dynacast default to false in the Rust SDK); video frames are converted
  I420→RGBA on a worker into latest-frame slots and uploaded on the main thread only for visible
  tiles. The prebuilt libwebrtc archive (about 2.4 GB unpacked) is fetched once by
  `native/scripts/fetch-webrtc.sh` (sha256-pinned) and handed to the build through `LK_CUSTOM_WEBRTC`, so
  `cargo build` never touches the network and all target dirs share one copy (A5). Everything LiveKit sits behind feature `conference`, so
  `--no-default-features` builds the world without it.
- **Platform** (`pa-platform`): one trait per service, cfg modules per OS, a Null impl each;
  Windows starts as "compiles, does nothing".
- **Web content** (`pa-arcade` in the main process, the `pixel-webhost` binary from `pa-webhost`, its own Cargo workspace, A2): talks length-prefixed JSON over
  an `interprocess` local socket; the main process keeps the bearer, downloads content and serves
  it to the page through a custom protocol; saves and lobby messages go through the room as
  today. Linux needs WebKitGTK at runtime; when it is missing the cabinet says so and iframe
  actions open in the system browser (OPEN.md).

---

## 8. Proof: oracle, fixtures, test servers, budgets

- **Fixtures come from the TypeScript, never by hand.** Generators live in
  `native/oracle/<crate>/*.mts`, run with `node --import tsx` from the repo root, import
  `shared/`, `client/`, `desktop/` and the repo's `node_modules` read-only (a module that imports
  `electron` at load is re-extracted by the generator, as shell.md F-03 describes), and write to
  `native/crates/<crate>/tests/fixtures/` (shell.md §8 convention). `native/scripts/oracle.sh
  [--check|--diff] <crate>` regenerates and diffs; a changed fixture is a reviewed change, and a
  changed shared/ module fails the suite until regenerated.
- **Browser-side recordings** (geometry capture, WebAudio renders, Chromium text positions,
  MediaPipe masks, livekit-client publish parameters) use Playwright installed under
  `native/target/tools` with `PLAYWRIGHT_BROWSERS_PATH` there: no system install, headless only,
  no window on the user's session.
- **Isolated servers**: `native/scripts/test-server.sh start|stop <port>` runs
  `cd server && PIXEL_STREAM_PORT=<port> PIXEL_STREAM_HOST=127.0.0.1
  PIXEL_STREAM_DATA_DIR=native/target/test-data/<port> PIXEL_ADMIN_TOKEN=nativetest12 MOCK=8
  node --import tsx src/index.ts`, writes the PID to `native/target/test-data/<port>/server.pid`
  and stops exactly that PID. Each package that needs a server has its own fixed port in the 271xx range, named in its
  acceptance (27108, 27111-27113, 27115, 27117, 27119, 27121-27123, 27126, 27129, 27130), so
  parallel agents never collide. Accounts are created through
  `/desktop/token` with the admin token, the way `server/scripts/wire-load.mts` does.
- **External test services** are downloaded, hash-pinned, into `native/target/tools`
  (`livekit-server`, `appimagetool`); none is a system install. Murmur and a Matrix homeserver
  are CI-only (containers).
- **Pixels**: offscreen wgpu rendering with no window and no surface. Here that is the AMD GPU
  through RADV (Vulkan; radeonsi GL also present); CI must install lavapipe (`vulkan-swrast`), the only way a GPU-less runner gets an adapter. A test that needs an adapter and finds none fails loudly; it
  never skips silently.
- **Traceability**: each feature ID is claimed by at least one test whose name contains it
  (`fn wire_49_binds_fields_by_name()`); `native/scripts/features.sh` lists IDs with no passing
  test. A package is done when that list is empty for its IDs, not when its code compiles.
- **Resource oracle** (`native/scripts/resource-check.sh`): CPU from `/proc/<pid>/stat` deltas and
  PSS from `/proc/<pid>/smaps_rollup` over 60 s for (i) still zone, (ii) 6 typing agents + 2
  pets, (iii) busy zone at 2560×1440, (iv) hidden. Locally it drives the headless mode (no
  window); windowed numbers come from CI under a headless compositor and from the owner.

## 9. Headless smoke mode

`pixel-agents-native --smoke --server <origin> --zone <zone> --seconds <n> --png <file> [--size
1400x813]`, token from the environment variable `PIXEL_SMOKE_TOKEN`:

1. creates no window and no surface: a headless wgpu device and an offscreen target;
2. joins the room exactly as the windowed client does (same pa-net, pa-wire, pa-scene, pa-assets,
   loading phase);
3. decodes state and messages for `n` seconds, with the real scheduler driving draws;
4. renders the final frame (world, plus the HUD through egui offscreen) to the PNG;
5. exits **0** on success, **2** on any decode error or decode report, **3** on a refused join or
   authentication failure, **4** on a render failure, **5** if the loading phase never finished.

`native/scripts/smoke.sh [port]` wraps it: starts an isolated server, creates an account, runs the
binary, stops the server by PID, and fails on a non-zero exit. `--smoke` is not a cargo feature: it
is in every build, so CI smokes the very binary it packages (Linux with lavapipe, macOS on Metal).
The smoke run does not start Matrix, a call or Mumble (none is configured for the fresh account),
so it proves the world path; those subsystems have their own headless acceptance in §11.

## 10. macOS and Windows

Amended (A11): the spikes found that this machine has only the `x86_64-unknown-linux-gnu` std
and no rustup, so **no `cargo check --target` for macOS or Windows is possible here**, and the
earlier claim that GPU-free crates are cross-checked locally is withdrawn. What each place proves:

- **On this Linux machine**: `native/scripts/xtarget.sh [crate]` runs `cargo tree --target
  aarch64-apple-darwin`, `--target x86_64-apple-darwin` and `--target x86_64-pc-windows-msvc`
  for the workspace and for `pa-webhost`, and fails if a tree does not resolve, if a Linux-only
  crate (ksni, ashpd, zbus, gtk, glib, webkit2gtk) appears in a macOS or Windows tree, or if a
  GPU-free crate gains a `links =` (system library) dependency. This proves **resolution**, never
  compilation; every package that touches cfg-gated code says so in its acceptance. Installing a
  std for other targets is an owner decision (Q15), not something this effort does.
- **macOS CI** (drafted at `native/ci/macos.yml`; `.github/` is outside `native/`, so installing
  it and pushing the repository is an owner action, Q4): `macos-14` (arm64) and `macos-15`
  runners run `fetch-webrtc.sh` (archive cached by hash), build with opusic-sys `bundled` (cmake
  is on the runner image; the workflow installs it if missing), run every test, run the
  offscreen render oracle on Metal, start an isolated server on the runner and run `smoke.sh`,
  build the `.app`/`.dmg` with ad-hoc signing and `pixel-webhost` inside it, and finally run the
  smoke test against the packaged app.
- **A human checklist on a real Mac** (`native/docs/MACOS-CHECKLIST.md`, written by `pa-app`)
  covers what no runner can: TCC prompts for microphone, camera and screen recording;
  Accessibility permission for hotkeys; tray; notifications and click-through; dock badge;
  Keychain import of the Electron secret; IME with Kotoeri and Pinyin; ScreenCaptureKit share;
  a cabinet in the WKWebView helper. Until the CI workflow has run green **and** the checklist
  has passed once, macOS is reported **unverified** in every result.
- **Windows** (drafted at `native/ci/windows.yml`): `windows-latest`, `cargo check` of the whole
  workspace with default features plus `cargo test` of the GPU-free crates, until the owner
  schedules Windows. The job installs cmake and NASM for aws-lc-sys and opusic-sys `bundled`;
  if NASM is unavailable, aws-lc-rs's `prebuilt-nasm` feature is switched on for that target
  (V16). Known gaps: screen capture (libwebrtc's capturer is cfg'd to macOS/Linux), DPAPI
  import, tray probing. Until that job has run green, Windows is "resolves", not "compiles".
- **Dependency rule** kept from the ground rules: every dependency must support all three OSes;
  `xtarget.sh` is the local evidence, the two CI jobs the real one.

---

## 11. Work packages

Rules: one crate directory under `native/crates/<name>` per package, one owner at a time; a
package depends only on lower waves; about 4 000 lines of Rust at most; every feature ID of every
spec is owned by exactly one package; acceptance runs without a display. Workspace conventions:
`native/Cargo.toml` pins every version in `[workspace.dependencies]` and `Cargo.lock` is kept;
edition 2024; `rust-toolchain.toml` pins stable 1.100 with MSRV 1.95 (egui_kittest's); crates are
`#![forbid(unsafe_code)]` except `pa-audio` (FFI) and `pa-render`/`pa-platform` where an API
requires it; heavy subsystems are features of `pa-app` (`default = ["matrix", "conference",
"voice", "webhost"]`), and `cargo build -p pa-app --no-default-features` (world + chrome + room)
is the inner-loop build. The root `Cargo.toml` lists `crates/pa-webhost` under `exclude` (A2): it is built from its own manifest and lock. `native/.cargo/config.toml` sets `LK_CUSTOM_WEBRTC` (A5). The plan table is generated from this section by `native/scripts/plan.sh`, which also fails if a feature ID is unowned or owned twice.

| wave | package (crate dir) | difficulty | depends on | features | server |
|---:|---|---|---|---:|---|
| 1 | `pa-audio` | hard | - | 9 | no |
| 1 | `pa-media` | hard | - | 15 | no |
| 1 | `pa-platform` | routine | - | 14 | no |
| 1 | `pa-render` | hard | - | 7 | no |
| 1 | `pa-shared` | routine | - | 37 | no |
| 1 | `pa-text` | hard | - | 0 | no |
| 1 | `pa-webhost` | routine | - | 16 | no |
| 2 | `pa-kit` | routine | pa-text | 3 | no |
| 2 | `pa-motion` | hard | pa-shared | 24 | no |
| 2 | `pa-wire` | hard | pa-shared | 14 | yes |
| 3 | `pa-net` | hard | pa-shared, pa-wire | 44 | yes |
| 3 | `pa-scene` | hard | pa-shared, pa-wire, pa-motion | 47 | yes |
| 4 | `pa-admin` | routine | pa-kit, pa-net | 26 | yes |
| 4 | `pa-arcade` | routine | pa-kit, pa-net, pa-wire, pa-shared, pa-webhost | 48 | yes |
| 4 | `pa-assets` | hard | pa-shared, pa-media, pa-wire, pa-net | 25 | yes |
| 4 | `pa-conference` | hard | pa-audio, pa-net, pa-media | 40 | yes |
| 4 | `pa-matrix-session` | hard | pa-net, pa-kit, pa-platform | 36 | no |
| 4 | `pa-mumble` | hard | pa-audio, pa-net | 30 | no |
| 4 | `pa-shell` | routine | pa-platform, pa-net, pa-kit, pa-wire | 41 | no |
| 4 | `pa-ui-boot` | routine | pa-kit, pa-net, pa-platform | 29 | yes |
| 4 | `pa-ui-hud` | routine | pa-kit, pa-scene, pa-media, pa-shared, pa-wire | 35 | no |
| 5 | `pa-call` | routine | pa-kit, pa-conference, pa-wire, pa-shared, pa-platform, pa-text | 63 | yes |
| 5 | `pa-drawlist` | hard | pa-shared, pa-motion, pa-scene, pa-assets, pa-render, pa-text | 33 | yes |
| 5 | `pa-editor` | routine | pa-kit, pa-assets, pa-net, pa-media, pa-shared | 27 | yes |
| 5 | `pa-matrix-model` | hard | pa-matrix-session, pa-media | 20 | no |
| 5 | `pa-ui-menus` | routine | pa-kit, pa-scene, pa-net, pa-admin, pa-shared, pa-wire | 33 | yes |
| 5 | `pa-voice-ui` | routine | pa-kit, pa-mumble, pa-audio, pa-platform | 24 | no |
| 6 | `pa-matrix-timeline` | routine | pa-matrix-model, pa-kit, pa-text, pa-media | 23 | no |
| 7 | `pa-matrix-ui` | routine | pa-matrix-timeline, pa-matrix-model, pa-matrix-session, pa-kit, pa-platform | 24 | no |
| 8 | `pa-app` | hard | pa-shared, pa-media, pa-platform, pa-audio, pa-text, pa-render, pa-wire, pa-kit, pa-motion, pa-net, pa-scene, pa-assets, pa-mumble, pa-conference, pa-matrix-session, pa-ui-boot, pa-shell, pa-admin, pa-ui-hud, pa-arcade, pa-drawlist, pa-editor, pa-matrix-model, pa-voice-ui, pa-call, pa-matrix-timeline, pa-matrix-ui, pa-ui-menus, pa-webhost | 15 | yes |

Total: 30 packages (29 in the workspace, `pa-webhost` in its own), 802 feature IDs, each owned exactly once (checked by `native/scripts/plan.mjs --check` against every ID the twelve specs define); generated table, see [PLAN.md](PLAN.md).

### `pa-audio` (wave 1, hard)

Crate: `native/crates/pa-audio`. Depends on: nothing in the workspace. Specs: mumble.md, conference.md, scene.md, ui.md.

The single audio engine shared by Mumble, LiveKit, chimes and race sound: cpal 0.18.2 capture and playback at 48 kHz (rubato 5.1.0 only where a device refuses 48 kHz), device enumeration, hot-plug (750 ms settle + 2 s poll), live input switch and output selection; the capture chain (APM behind a trait: libwebrtc AudioProcessingModule when feature `apm-webrtc` links libwebrtc, sonora 0.3.0 otherwise; AEC on, NS on unless DeepFilterNet3, AGC off; gain 0..20; limiter; level meter); DeepFilterNet3 via tract-onnx 0.23.10 with the bundled ONNX models and a port of libDF's DSP (feature `dfn3`); a thin safe Opus wrapper over opusic-sys 0.7.7, whose build script only emits `-lopus` (honouring `OPUS_LIB_DIR`/`OPUS_LIB_STATIC`) and does not probe pkg-config, so the manifest is target-split (amendment A6): on Linux `default-features = false` against the system libopus 1.6.1, and under `[target.'cfg(any(target_os = "macos", target_os = "windows"))'.dependencies]` the same crate with `features = ["bundled"]`, which builds libopus with cmake (the macOS and Windows CI jobs install cmake; macOS runners ship it); on Linux the AppImage carries the host's `libopus.so.0` (it is not on the AppImage excludelist), so the binary needs no libopus on the target system; the mixer with per-source gain, master, deafen and the reverse stream into the APM; rtrb 0.4.1 rings, no locks or allocation in callbacks; the synth for chimes, notes, the reaction jingle and race engine/skid/lamp sounds (ports of sound.ts and raceSound.ts).

Public API: pa_audio::{AudioEngine::start(cfg) -> (EngineHandle, events), Devices, CaptureChain{set_gain, set_noise_filter}, MicTap (960-sample frames for Mumble, 10 ms frames for LiveKit), Mixer::add_source(id) -> SourceHandle, opus::{Encoder, Decoder, packet_duration}, synth::{chime, note, race::RaceSound}}

Acceptance (all headless):
- Offline (no devices): synth buffers for every sound.ts/raceSound.ts program match OfflineAudioContext renders recorded by a Playwright harness installed under native/target/tools (no system install) within -60 dB error.
- Echo test with a synthetic far-end signal and a 40 ms echo path (gate S8): ERLE >= 20 dB for both APM backends; NS lowers a noise fixture by >= 10 dB. libwebrtc's APM exposes only four switches (aec, agc, hpf, ns) through the Rust binding, so nothing is tuned: if it misses 20 dB with our reverse-stream timing, sonora becomes the default backend and the result is logged in §12, rather than patching libwebrtc.
- Opus round trip and TOC duration parsing against libopus test vectors; Mumble 960-sample framing exact.
- DeepFilterNet3 output on a fixture WAV is within 40 dB SNR of df_bg.wasm run under Node on the same input.
- Device code runs against ALSA's `null` PCM in CI: enumerate, open, hot-plug simulation, live input switch without a gap longer than one block.
- assert_no_alloc in debug tests proves the cpal callbacks never allocate.
- `native/scripts/xtarget.sh pa-audio` shows opusic-sys with `bundled` (and cmake as its build dependency) in the macOS and Windows trees and without it in the Linux tree; the bundled build itself is compiled only in those CI jobs and reported unverified until they run.

Features (9): MUMBLE-27, MUMBLE-31, MUMBLE-38, MUMBLE-39, MUMBLE-40, CONFERENCE-67, SCENE-53, SCENE-65, UI-91

### `pa-media` (wave 1, hard)

Crate: `native/crates/pa-media`. Depends on: nothing in the workspace. Specs: sharedlogic.md, conference.md, editors.md, render.md.

Image bytes in and out: PNG decode to straight RGBA8 with the colour handling the oracle settles (gAMA/iCCP/sRGB as createImageBitmap applies it, Chromium's 8-bit premultiply round trip as a flag), a byte-exact port of client/src/media/gifDecode.ts (LZW, palettes, interlace, transparency, disposal 0-3, 'GIF ends early'), the television picture packer (50 MiB cap, fitFrame, thinFrames to 48 frames with summed delays, tvGrid, delays, EXIF orientation, PNG output and the X-Pixel-Tv header) and the television geometry helpers. And, behind feature `segment` (amendment A1, D22), the person segmenter for camera background filters: the bundled `selfie_segmenter.tflite` is loaded by tract-tflite 0.23.10 after an in-memory surgery of the flatbuffer: the model has 246 operators of which exactly one is the MediaPipe custom op `Convolution2DTransposeBias` (operator 244: input 1x128x128x16, weights 1x2x2x16 stored as f16 behind a DEQUANTIZE, bias [1], stride 2, output 1x256x256x1), followed only by LOGISTIC into the model output (read from the file with a flatbuffer walk, 2026-11-27). The loader copies the buffer, shortens the subgraph's operator vector to the first 244 entries and points the subgraph output at the custom op's input tensor (two integer writes on a copy, then the flatbuffers verifier), so tract runs only builtin operators, every one of which (CONV_2D, DEPTHWISE_CONV_2D, DEQUANTIZE, ADD, MUL, RELU, HARD_SWISH, AVERAGE_POOL_2D, RESIZE_BILINEAR, LOGISTIC) is in tract-tflite's registry (read in `tract-tflite-0.23.10/src/ops/*.rs`); the last two operators (the 2x2 stride-2 transposed convolution of 16 channels to 1 plus bias, then the sigmoid) are about 40 lines of Rust over that output, with the weights read from the model's own buffers. No converted model is committed and no Python tool is needed. If the gate S7 (§12) fails, `segment` is not built by default and the picker shows the documented unsupported reason (OPEN.md DEV-21).

Public API: pa_media::{png::{decode_png, DecodeOpts{premultiply_quantise}}, gif::{decode_gif, GifError}, tv::{pack_picture(bytes, mime) -> Result<PackedTv>, tv_grid, tv_frame_rect, tv_frame_delay, tv_screen_world_rect}, encode_png, segment::{SelfieSegmenter::load(&[u8]) -> Result<Self>, SelfieSegmenter::mask(&RgbaImage) -> Mask256}}

Acceptance (all headless):
- GIF fixtures (conference.md §8.1 item 14: interlaced, disposal 0-3, transparent, local palettes, truncated inside a block, missing trailer, 4096 px edge) decode to byte-identical RGBA frames and delays compared with gifDecode.ts run under Node.
- Packer fixtures: for each input file the decoded pixels of the produced grid, the frame size, the delays and the upload header equal the TS packer's (PNG bytes themselves are not compared, Chromium's encoder differs).
- tvGrid/tvFrameRect/tvFrameDelay/tvScreenWorldRect/parseTvScreenRect fixtures from render.md §8.1 (0, 10, 11, 10000, 10001, NaN, strings) match exactly.
- A semi-transparent pixel test on smoke.png and scuffle.png matches the oracle's captured RGBA under the chosen premultiply setting.
- cargo-fuzz runs the GIF and PNG decoders for 10 minutes in CI with no panic and no allocation over the documented bounds.
- Segmenter (feature `segment`, gate S7): the patched model loads in tract with no unsupported operator; for 20 fixture frames (people, empty room, two people, backlit) the 256x256 mask has IoU >= 0.98 (threshold 0.5) and a mean absolute difference <= 0.02 against the masks recorded from MediaPipe's WASM selfie segmenter in headless Chromium (Playwright under native/target/tools); the hand-written tail equals tract running a reference ConvTranspose on the same tensor to 1e-5; one frame costs <= 8 ms on one core in release (measured and logged, the gate fails above 15 ms).

Features (15): SHAREDLOGIC-23, SHAREDLOGIC-24, CONFERENCE-120, CONFERENCE-121, CONFERENCE-122, CONFERENCE-123, CONFERENCE-124, CONFERENCE-125, CONFERENCE-126, CONFERENCE-127, CONFERENCE-128, CONFERENCE-129, EDITORS-62, EDITORS-63, EDITORS-64

### `pa-platform` (wave 1, routine)

Crate: `native/crates/pa-platform`. Depends on: nothing in the workspace. Specs: shell.md, http.md, mumble.md.

One trait per operating-system service with cfg(linux|macos|windows) modules and a Null implementation, so the workspace builds and tests headless: SecretStore (keyring 4.2.0; refuse plaintext; token file at rest), Tray (ksni 0.3.8 on Linux, tray-icon 0.27.0 on macOS/Windows) with the StatusNotifierWatcher probe over zbus, Notifier (notify-rust 4.19.0, click -> reveal), GlobalHotkeys (global-hotkey 0.10.0 on X11/macOS/Windows, ashpd 0.14.3 GlobalShortcuts portal on Wayland) with the accelerator grammar, SingleInstance (`std::fs::File::try_lock` on a lock file in the native data dir, stable since Rust 1.89, + interprocess 2.4.10 socket forwarding reveal; no fs4, amendment A9), OpenExternal (http/https only), FileDialog (rfd 0.18.0), Clipboard (arboard 3.7.0), Badge, Attention, AppPaths (native directory name constant), and the one-way, read-only Electron profile import of shell.md §5.6 including Chromium os_crypt v10/v11 decryption (pbkdf2/aes/cbc/sha1). Manifest shape (amendment A8, resolved in the spike): `[target.'cfg(target_os = "linux")'.dependencies]` carries ksni 0.3.8 and ashpd 0.14.3 with `default-features = false, features = ["tokio", "global_shortcuts"]`; `[target.'cfg(not(target_os = "linux"))'.dependencies]` carries tray-icon 0.27.0 (with default features off it refuses to compile on Linux, so it must never be an unconditional dependency); rfd uses its xdg-portal backend on Linux, so no GTK is linked into the main process.

Public API: pa_platform::{Platform (bundle of Box<dyn ...>), SecretStore, Tray{set_menu, set_unread, events}, Notifier, GlobalHotkeys{register(Accelerator)}, accelerator::parse, SingleInstance::acquire, open_external, FileDialog, Clipboard, Badge, Attention, AppPaths, import::{ElectronProfile::read(path) -> ImportReport}}

Acceptance (all headless):
- All traits have Null impls; `cargo test -p pa-platform` passes on Linux; `native/scripts/xtarget.sh pa-platform` proves the aarch64-apple-darwin and x86_64-pc-windows-msvc trees resolve and that the Linux tree contains no gtk, glib or appindicator crate; compiling the macOS and Windows modules happens in the CI jobs of §10 and is reported unverified until they have run.
- Tray, notifications and the SNI probe are tested against a private dbus-daemon session started by the test with fake org.kde.StatusNotifierWatcher and org.freedesktop.Notifications services written with zbus: menu structure equals shell.md fixture F-11, notify truncation equals F-10, a click reveals.
- Accelerator grammar fixtures generated from desktop/src/mumble/accelerator.ts pass exactly.
- os_crypt: v10 ('peanuts') and v11 test vectors produced by a Node script that runs Chromium's documented algorithm decrypt correctly; when the real Electron fixture F-15 exists it decrypts too; any failure yields 'sign in again', never a partial token.
- Import of a fixture userData directory yields serverUrl, closeToTray, trusted-certs (including the array-of-arrays -> host "0" quirk) and TimeTracking fields, and the source files' hashes and mtimes are unchanged afterwards.
- Two processes in a temp dir: the second SingleInstance::acquire forwards reveal and returns Secondary.

Features (14): SHELL-02, SHELL-03, SHELL-13, SHELL-14, SHELL-19, SHELL-20, SHELL-23, SHELL-24, SHELL-51, SHELL-52, SHELL-54, MUMBLE-47, HTTP-12, HTTP-33

### `pa-render` (wave 1, hard)

Crate: `native/crates/pa-render`. Depends on: nothing in the workspace. Specs: render.md.

The GPU core on wgpu 30.0.2, knowing nothing about the game: adapter selection (Vulkan/Metal/DX12, LowPower, a runtime switch to the GL backend), 1024x1024 RGBA atlas page textures with sub-rect uploads, standalone textures (TV pictures LINEAR, the rain/beam tile with REPEAT), one pipeline with per-vertex NEAREST/LINEAR and blend flags, tint multiply, a persistent ground-layer buffer, a display list re-sorted every frame with a stable merge sort over the previous frame's order (Phaser's history-dependent ties), the RENDER-26 cull with its quantised recompute, the roundPixels snapping rule, the camera projection, rendering at CSS-pixel size into an offscreen texture that is NEAREST-blitted to the swapchain or read back to PNG, the frame guard, clear colour #171514, and a geometry capture (depth, texture rect, quad corners, alpha, tint, flips) for the oracle.

Public API: pa_render::{Gpu::{headless(), for_surface(...)}, AtlasPages::{alloc_page, upload(page, rect, rgba)}, Texture{Linear, Nearest, Repeat}, Sprite{tex, src, quad, depth, tint, alpha, flags}, DisplayList{statics, sorted}, Camera, Renderer::render(&DisplayList, &Camera, Target) -> FrameStats, capture_geometry(), read_back_png()}

Acceptance (all headless):
- Sort, snap and cull fixtures (render.md §8.1 'Cull visibility', 'Clamp/follow' projection part) exact; equal-depth ties keep the previous frame's order under a scripted move sequence identical to Phaser's sortByDepth replayed in Node.
- Headless offscreen render (no window, no surface) of synthetic scenes is byte-identical to committed PNGs at zoom 1 and 2 on any adapter present (the local AMD GPU through RADV Vulkan on this machine, the spike's finding; lavapipe `vulkan-swrast` in CI, a documented CI requirement because this machine has no software adapter); a missing adapter fails the test loudly instead of skipping.
- The same scene with the cull forced off renders byte-identical (render.md §8.3 scene o).
- Release benchmark: building and submitting a 20 000-sprite frame with 2 000 visible costs <= 0.3 ms CPU.
- A panic injected into frame building skips that frame and the next frame renders normally (RENDER-47).

Features (7): RENDER-01, RENDER-07, RENDER-25, RENDER-26, RENDER-47, RENDER-53, RENDER-54

### `pa-shared` (wave 1, routine)

Crate: `native/crates/pa-shared`. Depends on: nothing in the workspace. Specs: sharedlogic.md, wire.md.

Pure, I/O-free port of the shared/ modules the client uses outside media, in two module trees (amendment A3 folded the former `pa-layout` package in, to make room for `pa-webhost` within the 30-package cap; the two trees stay separate modules so the merge costs nothing but the crate boundary). `pa_shared::*`: wire constants and the version gate, cleanName, identity helpers, the slash-command registry, work status, the arcade catalog parser, closed enums with tolerant decoding, the species relation, pose-to-column, CharacterSpec/PetConfig resolution, the template store, cadence tables, pose selection, warp styles, overlay constants, fuel gauge, bubble sprites, race tables and HUD derivations, editor constants, ZoneConfig; plus a `js` module holding the JS semantics the ports need (ToInt32, toFixed, Math.round, parseInt prefix parsing, UTF-16 lengths, the ECMAScript trim set). `pa_shared::layout::*` (the map side): OfficeLayout v3 model and its version-3-or-ignore gate, the default 20x11 layout, the sheet-grid registry, ground-cell resolution, the orientation algebra (8-entry table, quarter turns, turnedExtent, turnFacing), decal and wall instances, the furniture catalog built from furnitureAssetsLoaded, entryFor, placement behaviour resolvers, the on-state overlay, furniture instance building and z-ordering, animationFrameAt, and the client tile queries. Expected size about 4 300 lines (about 2 500 + 1 800), at the soft cap; if it passes 4 500 the layout tree is split back out as its own package and something else is merged, never left oversized.

Public API: pa_shared::{consts, js, names::clean_name, commands::{REGISTRY, lookup, may_run}, enums::*, pose::{pose_frame, pose_playback_length, sheet_row_for_dir, stand_column}, spec::{resolve_character_spec, resolve_pet_config}, cadence::pose_frame_ms, warp::{warp_style, warp_progress, matrix_rain_dim}, race::{race_clock, kart_specs, ...}, zones::ZoneConfig, layout::{OfficeLayout, accept_layout(v) -> Option<OfficeLayout>, SheetGrids, ground_cell_ref, orientation_of, decal_instances, wall_edge_instances, wall_face_instances, Catalog::from_message, entry_for, resolvers::*, resolve_on_state, furniture_instances, animation_frame_at, tile_queries::*}}; no async, no GPU, no system libraries.

Acceptance (all headless):
- Golden fixtures generated from shared/src by native/oracle/pa-shared/*.mts (node --import tsx, read-only imports) are committed under crates/pa-shared/tests/fixtures and `cargo test -p pa-shared` matches them exactly (f64 compared bit for bit; the one documented Math.pow ulp tolerance is written next to its fixture).
- Every recorded vector in sharedlogic.md §8.3 passes verbatim (turnedExtent, tvFrameDelay, resolveCharacterSpec/resolvePetConfig, matrixRainDim, raceClock, toFixed).
- Differential proptest against a long-lived Node sidecar (feature `oracle`, run by native/scripts/oracle.sh --diff) finds no mismatch in 10 000 cases per exported function.
- Layout: render.md §8.1 rows for layoutToFurnitureInstances, layoutToDecalInstances, wall instances, latticeMask, groundCellRef, wallCell, sheetFrame and cellOrientation are generated from the TS over every assets/tiled/zones/*.tmj (through the real importer) plus the synthetic cases listed there, and match exactly (order, zY, sizes, flags).
- The catalog built from the real loadAssetBundle output (1805 rows, 6 animation groups, 2 onState pairs) yields the same index, groups and refs as the TS.
- A layout whose version is not 3 is rejected and the default layout stays in effect (WIRE-20), tested with versions 1, 2, 4, missing.
- Mask/angle edge cases of sharedlogic.md 3.13 (ToInt32 & 7, NaN/Infinity angles) reproduce the TS results.
- Cross-target: `native/scripts/xtarget.sh pa-shared` proves locally that the crate resolves for aarch64-apple-darwin and x86_64-pc-windows-msvc (`cargo tree --target`) and has no system-library dependency; the compile for those targets runs in the macOS and Windows CI jobs (§10) and is reported unverified until they have run (this machine has no std for those targets and no rustup).

Features (37): SHAREDLOGIC-01, SHAREDLOGIC-02, SHAREDLOGIC-03, SHAREDLOGIC-04, SHAREDLOGIC-05, SHAREDLOGIC-06, SHAREDLOGIC-07, SHAREDLOGIC-08, SHAREDLOGIC-09, SHAREDLOGIC-10, SHAREDLOGIC-11, SHAREDLOGIC-12, SHAREDLOGIC-13, SHAREDLOGIC-14, SHAREDLOGIC-15, SHAREDLOGIC-16, SHAREDLOGIC-17, SHAREDLOGIC-18, SHAREDLOGIC-19, SHAREDLOGIC-20, SHAREDLOGIC-21, SHAREDLOGIC-22, SHAREDLOGIC-25, SHAREDLOGIC-26, SHAREDLOGIC-27, SHAREDLOGIC-28, SHAREDLOGIC-29, SHAREDLOGIC-30, SHAREDLOGIC-31, SHAREDLOGIC-32, SHAREDLOGIC-33, SHAREDLOGIC-34, SHAREDLOGIC-35, SHAREDLOGIC-36, SHAREDLOGIC-38, SHAREDLOGIC-39, WIRE-20

### `pa-text` (wave 1, hard)

Crate: `native/crates/pa-text`. Depends on: nothing in the workspace. Specs: ui.md, matrix.md, render.md.

The text stack for every string that comes from a user or a server (chat, names, Matrix, zone names, map labels): parley 0.13.0 layout with bidi and shaping, fontique fallback over the bundled FS Pixel Sans and a bundled CBDT colour-emoji font, swash 0.2.10 rasterisation into CPU glyph-atlas pages with dirty rects, rich spans (bold, italic, code, strike, colour, link, mention), first-strong paragraph direction (the dir=auto rule), hit testing, a selection model within and across consecutive blocks, link spans, and a one-shot rasteriser for world labels, markers and map text (1 px stroke). Font discovery (amendment A10): the bundled fonts are registered first and always win; fontique's system collection (fontconfig on Linux, loaded at run time, as the spike's `ldd` showed for fontconfig and freetype) is kept only as the fallback for scripts the bundled fonts do not cover (CJK, Indic, ...), the way Chromium falls back. Both libraries are on the AppImage excludelist and come from the host, which every desktop has; when fontconfig cannot be loaded, pa-text runs with the bundled fonts alone and logs once. Tests construct the TextSystem with system fonts disabled so their output is the same on every machine. Owns no spec IDs; it is the infrastructure the decision "a proper text stack" needs.

Public API: pa_text::{TextSystem::new(FontSet), RichText{spans}, TextSystem::layout(&RichText, max_width, align) -> Layout, Layout::{hit(point) -> Cursor, selection_rects(range), glyph_quads(), links()}, GlyphAtlas::take_dirty(), base_direction(&str), rasterize_label(&str, LabelStyle) -> RgbaImage}

Acceptance (all headless):
- Bidi fixtures (Hebrew, Arabic, mixed with digits and Latin, nested quotes) produce the same visual run order and per-character x positions (+-1 px) as Chromium with the same fonts, captured by a Playwright harness via Range.getClientRects.
- First-strong direction equals Chromium's dir=auto on a 200-string corpus.
- Colour emoji from the bundled font rasterise as colour bitmaps; a ZWJ sequence and a flag render as one glyph.
- Selection across three blocks copies the logical text; hit testing at every glyph boundary round-trips to the same byte offset.
- Label rasterisation of the five marker glyphs and a map label matches committed reference PNGs.

Features (0): none; infrastructure required by a decision (see Decisions).

### `pa-webhost` (wave 1, routine)

Crate: `native/crates/pa-webhost`. Depends on: nothing in the workspace (it is **not a member** of the `native/` workspace: the root `Cargo.toml` lists it under `exclude`, and it has its own `Cargo.lock`). Specs: arcade.md, ui.md.

The `pixel-webhost` helper binary (amendment A2): wry 0.58.2 with **tao pinned to 0.38.0** (wry fails to resolve with tao 0.34-0.37 because `gdk-sys` would be linked twice; verified in the spike), WebKitGTK 4.1 on Linux, WKWebView on macOS. It must never share a dependency graph or a lock file with the main workspace: a Cargo.lock covers every target, so tray-icon's GTK 0.18 tree (pulled for its Linux target even though we only use it on macOS and Windows) would meet wry's GTK tree in one resolution. Spawned by pa-arcade on cabinet open and killed on close; it exists only while used. It runs the vendored js-dos 8.4.0 bundle (copied from client/public/jsdos into the native bundle) and owns everything that happens inside the page: the cabinet overlay window (header, status line, stage, message layer, bottom bar), fullscreen of the overlay, mouse capture and its release on Esc, the emulator status lifecycle, the filesystem overlay order and the generated NET.BAT, the networked boot (IPX server or client by alias), HumbleNet alias advertisement and polling (200 ms then every 100 ms, up to 600 attempts) and teardown, the EmulatorJS path with the vendored cores, set-1 scancodes, and the https-only, sandboxed iframe action window. The page-side script is JavaScript ported from ArcadeUI.ts and actionIframe.ts (it drives js-dos APIs, which only exist in the page). It speaks length-prefixed JSON over an `interprocess` 2.4.10 local socket and receives game content from the host through a custom protocol, never fetching with a credential itself. The crate defines the IPC message types and owns the committed fixtures `ipc-fixtures/*.json` that both sides test against.

Public API: binary `pixel-webhost --socket <name> --kind cabinet|iframe`; IPC messages HostMsg {Open, Content, SaveSnapshotRequest, Close, Launch} / HelperMsg {Status, SaveSnapshot, Closed, Error}, documented and fixture-backed in ipc-fixtures/.

Acceptance (all headless):
- `cargo build --manifest-path native/crates/pa-webhost/Cargo.toml` resolves with tao 0.38.0 and builds on Linux; `native/scripts/xtarget.sh pa-webhost` proves the macOS tree resolves; the root workspace's `cargo metadata` does not list pa-webhost or any gtk/webkit2gtk crate in its Linux graph.
- IPC codec round-trips every fixture byte-identically; malformed and over-long frames are rejected without panic.
- The page script runs under Node against a fake js-dos and a fake HumbleNet broker: filesystem overlay order (ARCADE-22), the generated NET.BAT (ARCADE-23), status texts per lifecycle event (ARCADE-24), the alias poll schedule and teardown (ARCADE-40, 41, 44, 45) and the scancode table (ARCADE-58) equal fixtures generated from ArcadeUI.ts.
- Booting a fixture .jsdos bundle, taking a save ZIP and opening an iframe page run only in CI under a headless compositor (weston --backend=headless); they need a window, cannot run on this machine and are reported unverified until CI runs them.

Features (16): ARCADE-13, ARCADE-14, ARCADE-21, ARCADE-22, ARCADE-23, ARCADE-24, ARCADE-25, ARCADE-26, ARCADE-27, ARCADE-39, ARCADE-40, ARCADE-41, ARCADE-44, ARCADE-45, ARCADE-58, UI-38

### `pa-kit` (wave 2, routine)

Crate: `native/crates/pa-kit`. Depends on: `pa-text`. Specs: ui.md.

The house look on egui 0.37: CLAUDE.md tokens as constants, FS Pixel Sans font setup, widget functions for .pa-btn, .pa-panel/.pa-head/.pa-body/.pa-x, .pa-b (+primary/danger/wide), .pa-seg, .pa-chip, .pa-menurow, .pa-list-row, .pa-thumb with 2 px borders and bevels; the modal stack with <dialog> semantics (only the top gets input, lower layers inert, Esc, backdrop, the window-level Enter quirk); dialog primitives (alert, confirm, prompt, password prompt with reveal and generate, form dialog); the docked-window layout (left Matrix, right Mumble); a virtualised list (variable heights, stick-to-bottom, anchor on prepend); popover and tooltip placement; user-content widgets that paint pa-text layouts as egui meshes with selection, link clicks, copy and AccessKit labels; a text-field wrapper over egui TextEdit (placeholder, max length, masking); the Intent type every view returns. egui 0.37 ships no fonts unless `default_fonts` is on, and an egui_kittest harness panics on the first label without one (spike): `install_fonts` installs the bundled FS Pixel Sans through `FontDefinitions`, and `pa_kit::testing::harness()` is the one constructor every UI crate's tests use, so no test depends on `default_fonts` (amendment A10).

Public API: pa_kit::{tokens::*, install_fonts(&egui::Context), btn/panel/seg/chip/menurow/list_row/thumb(...), ModalStack::{push, show}, dialogs::{alert, confirm, prompt, password_prompt, form}, Dock::{left, right}, VirtualList, user_text(ui, &RichText) -> Response, TextField, Intent}

Acceptance (all headless):
- egui_kittest 0.37 headless tests drive every dialog primitive through AccessKit queries: strings, button order, initial focus, Esc/backdrop/Enter behaviour per ui.md §3.15 and UI-68.
- egui_kittest wgpu snapshots of each widget match committed PNGs (offscreen, no window).
- Token colours asserted equal to the CLAUDE.md hex list; no deprecated colour appears in the crate (grep test).
- VirtualList lays out 10 000 variable-height rows in <= 1 ms per frame and keeps the anchor row's screen position unchanged on prepend.
- An RTL fixture rendered through user_text selects and copies the logical string and exposes it as an AccessKit label.

Features (3): UI-37, UI-68, UI-78

### `pa-motion` (wave 2, hard)

Crate: `native/crates/pa-motion`. Depends on: `pa-shared`. Specs: render.md, scene.md, sharedlogic.md, ui.md.

Everything shaped by time and the camera, as pure functions and small state machines: Phaser's camera (zoom about the centre, clamp formula, bounds rule, follow with detach and re-attach, drive camera look-ahead and speed zoom, one wheel step per event incl. the deltaY==0 quirk, first-layout framing, clear colour), the two client clocks (raw frame time; Phaser's delta smoother) and the virtual 60 Hz game clock that keeps accumulators exact while frames are skipped, the per-character animation clock, interpolation for characters, pets and karts, the frame update order, the busy/idle/sleep machine as an observable, the 20 Hz overlay cadence, and the FrameScheduler that returns the next deadline (pose, furniture and TV frame boundaries, effect clocks, interpolation only while a quantised position still changes, egui's repaint delay) or None.

Public API: pa_motion::{Camera{zoom, scroll, follow}, camera::{clamp, bounds, look_ahead, speed_zoom, wheel_step}, clock::{DeltaSmoother, GameClock}, anim::CharClock, interp::{ease_k, Kart}, idle::IdleMachine, sched::{FrameScheduler::next_deadline(now, &Inputs) -> Option<Instant>}}

Acceptance (all headless):
- render.md §8.1 fixtures for clamp/follow, interpolation k, the delta smoother, speedFraction/lookAheadPoint/speedZoom/easeTowards/cameraBounds and carriedPoint match exactly.
- render.md §8.2 traces 1, 2, 5 and 7 reproduce tick by tick on the virtual game clock.
- Scheduler properties: a still world returns None; one typing agent yields deadlines exactly at its 300 ms frame boundaries; a walker yields display-rate deadlines only while its quantised screen position changes; a hidden window returns None.
- Scene.md §3.10 wheel and follow rules (a horizontal-only wheel event does not zoom — owner decision, DEV-24; follow undoes zoom-toward-pointer; drag detaches) covered by table tests.

Features (24): RENDER-02, RENDER-03, RENDER-04, RENDER-05, RENDER-06, RENDER-29, RENDER-30, RENDER-46, RENDER-50, RENDER-51, SCENE-18, SCENE-26, SCENE-30, SCENE-31, SCENE-38, SCENE-41, SCENE-42, SCENE-43, SCENE-60, SCENE-61, SCENE-62, SCENE-63, SHAREDLOGIC-37, UI-74

### `pa-wire` (wave 2, hard)

Crate: `native/crates/pa-wire`. Depends on: `pa-shared`. Specs: wire.md, ui.md.

Sans-IO Colyseus 0.18 protocol: frame codes (JOIN_ROOM, ROOM_STATE, ROOM_STATE_PATCH, ROOM_DATA, ROOM_DATA_BYTES, LEAVE_ROOM, ERROR), an @colyseus/schema 5.0.19 reflection decoder (type table bound by field name, refIds with refcounts, Map/Array operations incl. DELETE_AND_ADD, CLEAR, MOVE; a decode error drops that patch, reports once and never closes the session), the typed RoomState mirror (characters, pets, karts, race, furnitureOn, slicks, tvScreens) emitting add/change/remove events, the ROOM_DATA msgpack codec on rmpv 1.3.1 accepting every number encoding and the D4 00 00 undefined marker, and closed Rust enums for every client->server (59) and server->client message with tolerant decoding of unknown subtypes, fields and legacy shapes.

Public API: pa_wire::{Frame::parse(&[u8]), SchemaDecoder::{from_handshake, apply_full, apply_patch} -> Vec<StateEvent>, RoomState (typed, by-name), ClientMsg (enum, encode), ServerMsg::decode(type, payload), DecodeReport}

Acceptance (all headless):
- Codec fixtures (wire.md §8.1) produced by @colyseus/schema 5.0.19 and msgpackr 2.0.6 under Node decode to identical JSON, including float64 epoch-ms timestamps and every integer width.
- Live transcript: native/oracle/pa-wire/record.mts joins an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27108 with the JS SDK and records raw frames plus the JS toJSON() after every patch for 60 s; pa-wire decoding the same bytes yields identical JSON at every step.
- cargo-fuzz on the decoder for 10 minutes in CI: no panic, every error surfaces as DecodeReport.
- Every ClientMsg variant serialises byte-identical to msgpackr for its fixture payload; a test walks ui.md §3.22 and finds a variant with the same payload presence for every row; an unregistered type cannot be constructed.
- A synced dir outside 0..3 decodes as 0 and sets the mismatch flag once (WIRE-12).

Features (14): WIRE-05, WIRE-06, WIRE-07, WIRE-08, WIRE-09, WIRE-10, WIRE-12, WIRE-37, WIRE-38, WIRE-41, WIRE-47, WIRE-49, WIRE-50, UI-92

### `pa-net` (wave 3, hard)

Crate: `native/crates/pa-net`. Depends on: `pa-shared`, `pa-wire`. Specs: http.md, wire.md, ui.md, editors.md, scene.md.

The network core on tokio 1.54.1. TLS: one rustls 0.23.46 ClientConfig on aws-lc-rs with the TOFU verifier (rustls-platform-verifier 0.7.1 first; on any failure accept a stored sha256/<base64> leaf fingerprint for the hostname; otherwise a typed TrustPrompt error; handshake signatures always verified) and the trusted-certs.json store. Clients: a reqwest 0.13.5 factory (bearer, system proxy, no cookie store) also handed to matrix-sdk; a tokio-rustls TlsConnector for yawc and Mumble; livekit-net WsClient/HttpClient adapters so LiveKit signalling uses the same trust. Routes: origin normalisation, health probe, sign-in/register/TOTP, OIDC pairing, sign-out, TOTP and SSO-link settings, art save, TV upload/clear, /mumble/config, /timetracking/config, /arcade/*, /admin/* typed clients with the exact result interpretation. Room session: matchmake, WebSocket via yawc 0.5.0 with permessage-deflate and ping replies, JOIN_ROOM ack, close-code classification, kick, SDK-like reconnect, server-gone health poll, the 10-message send buffer, the 12 MiB frame limit, deliberate teardown, no join-path timeouts.

Public API: pa_net::{tls::{TrustStore, tofu_client_config(&TrustStore) -> Arc<ClientConfig>, TrustPrompt}, Http::{new(origin, token_source)}, auth::{normalize_login_id, sign_in, register, totp, oidc_pair, sign_out}, routes::{art, tv, account, admin, arcade, mumble_config, timetracking_config}, livekit_transports(), RoomSession::{connect(zone, arrive, password) -> (SessionHandle, Stream<SessionEvent>)}, SessionHandle::{send(ClientMsg), close()}}

Acceptance (all headless):
- TOFU matrix against a local rustls test server with rcgen certificates: valid OS-trusted (via a test root), expired, wrong name, unknown self-signed (prompt), self-signed with stored fingerprint (accept), wrong key presenting a trusted fingerprint's certificate without the key (fail), bad handshake signature (fail).
- trusted-certs.json loader fixtures (http.md §3.16, incl. array of arrays -> host "0") and fingerprint format equal Chromium's sha256/<base64> for fixture certificates.
- Headless session against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27111: create an account through /desktop/token with the admin token, sign in, enrol and use TOTP, join uponu, receive ROOM_STATE and 60 s of patches; setPassword ends the session with 4100 classified as kick; killing the server starts the health poll at 1.5 s then every 2 s; auth/forbidden/zone-locked join failures classified per WIRE-13.
- Art save and TV upload return the server's refusal reasons verbatim; request bodies and headers equal the fixtures recorded from the Electron client (http.md §8).
- yawc negotiates permessage-deflate with the server (layoutLoaded arrives compressed) and the same session works with deflate disabled.

Features (44): WIRE-01, WIRE-02, WIRE-03, WIRE-04, WIRE-13, WIRE-14, WIRE-15, WIRE-16, WIRE-39, WIRE-40, WIRE-45, WIRE-46, WIRE-51, HTTP-01, HTTP-02, HTTP-05, HTTP-06, HTTP-07, HTTP-08, HTTP-09, HTTP-10, HTTP-11, HTTP-13, HTTP-14, HTTP-15, HTTP-19, HTTP-20, HTTP-24, HTTP-25, HTTP-27, HTTP-28, HTTP-29, HTTP-30, HTTP-31, HTTP-34, HTTP-37, HTTP-41, HTTP-42, UI-15, EDITORS-54, EDITORS-55, EDITORS-65, EDITORS-66, SCENE-71

### `pa-scene` (wave 3, hard)

Crate: `native/crates/pa-scene`. Depends on: `pa-shared`, `pa-wire`, `pa-motion`. Specs: scene.md, wire.md, http.md, render.md, ui.md, editors.md.

OfficeScene without drawing and without chrome: room-message dispatch, viewerIdentity/settingsLoaded adoption and the version-gate state, zone selection and restart intents (?zone, last zone, one-shot arrive), state mirrors (characters with dir validation and the warp re-seed rule, pets, karts in hundredths with snapshot time, furniture rebuild from layout+furnitureOn, televisions, slicks, asset side effects), the input model (press, drag-pan threshold, click vs pan, double click, left-click resolution order, right-click warp, keyboard walking and driving, E/Space/C/M, arrival-point picking, focus rules, click-outside), click actions and kiosks, hit tests and selection, the race model, chime triggers with the folderName quirk, kart hit test. It emits SceneIntents (room sends, dialogs to open, restart) and exposes a read-only SceneView for the draw list and the chrome.

Public API: pa_scene::{Scene::new(identity), Scene::{on_state(StateEvent), on_message(ServerMsg), on_input(InputEvent, &Camera) -> Vec<SceneIntent>, tick(&GameClock)}, SceneView (characters, pets, karts, race, tvs, selection, hover, bubbles), SceneIntent}

Acceptance (all headless):
- Scripted state+input sequences (scene.md fixtures 10/11, recorded from the TS scene in headless Chromium by a harness that intercepts room.send) produce identical sent-message transcripts (type and payload) and intents.
- Click-priority fixtures (kart > action > appliance > seat > double-click move, kart ties broken in opposite directions for prompt and hit test) exact.
- dir outside 0..3 draws as 0 and raises the mismatch flag once; RENDER-52 restart clears every per-zone cache (asserted on SceneView).
- Headless with pa-net against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27112: walk, sit, warp, kart board and race start round-trip and the mirrored state matches the server's.

Features (47): WIRE-11, WIRE-17, WIRE-18, WIRE-22, WIRE-25, WIRE-26, WIRE-35, WIRE-48, WIRE-53, HTTP-35, HTTP-36, RENDER-48, RENDER-52, SCENE-02, SCENE-03, SCENE-04, SCENE-05, SCENE-06, SCENE-07, SCENE-08, SCENE-10, SCENE-11, SCENE-12, SCENE-13, SCENE-14, SCENE-15, SCENE-16, SCENE-20, SCENE-21, SCENE-22, SCENE-23, SCENE-24, SCENE-25, SCENE-27, SCENE-28, SCENE-29, SCENE-32, SCENE-33, SCENE-37, SCENE-39, SCENE-45, SCENE-50, UI-24, UI-25, UI-67, UI-73, EDITORS-68

### `pa-admin` (wave 4, routine)

Crate: `native/crates/pa-admin`. Depends on: `pa-kit`, `pa-net`. Specs: editors.md, ui.md.

The admin overlay for global admins: six tabs (Users, Zones, Meetings, Arcade, Quotes, Sign-in) over /admin/*, uniform 401/403 handling, user table actions (role, reset password, disable/enable, reset 2FA, delete), zones accordion (owner, privacy, entry password, zone admins, access list, cabinets), meetings, arcade defaults, quotes with the live lint (ECMAScript trim set), the OIDC connection and presentation cards and the read-only deployment card, login-id autocomplete, the password generator (crypto RNG, unambiguous alphabet), the desktop sign-out path of EDITORS-71; it also exports the zone entry-password and zone-admins widgets the Space panel embeds.

Public API: pa_admin::{AdminOverlay::show(ui, &mut AdminState, &Http) -> Vec<Intent>, widgets::{zone_password(ui, ...), zone_admins(ui, ...), login_autocomplete}, gen_password()}

Acceptance (all headless):
- egui_kittest flows against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27119 with an admin account: every action issues the request recorded from the TS admin overlay (method, path, body) and shows the documented strings and errors.
- Quotes lint fixtures produced by the TS linter match exactly (precedence, duplicates over accepted lines, trim set).
- Password generator: 12 characters from the documented alphabet, property-tested.

Features (26): EDITORS-01, EDITORS-02, EDITORS-03, EDITORS-04, EDITORS-05, EDITORS-06, EDITORS-07, EDITORS-08, EDITORS-09, EDITORS-10, EDITORS-11, EDITORS-12, EDITORS-13, EDITORS-14, EDITORS-15, EDITORS-16, EDITORS-17, EDITORS-18, EDITORS-19, EDITORS-20, EDITORS-21, EDITORS-22, EDITORS-23, EDITORS-24, EDITORS-71, UI-86

### `pa-arcade` (wave 4, routine)

Crate: `native/crates/pa-arcade`. Depends on: `pa-kit`, `pa-net`, `pa-wire`, `pa-shared`; contract only, not a Cargo dependency: `pa-webhost` (its IPC fixtures). Specs: arcade.md, wire.md, scene.md, http.md, ui.md.

The host side of the arcade and of in-world web pages, in the main process (the page side is `pa-webhost`, amendment A2): picker, lobby and busy notice as kit dialogs, catalog and allow-list fetch, content download with the bearer and the ZIP-magic check, the distinct failure messages, the save broker (8 s timeout, a newer load supersedes), save put/reset and sizes, lobby messages, world-keyboard gating and restoration, re-entrancy and abort-on-close, the cabinet lifecycle as seen from the host (spawn the helper on open, kill it on close or on app exit, hidden-window behaviour), the https-only iframe URL rule, and the host half of the IPC protocol. pa-arcade has **no Cargo dependency on pa-webhost** (their dependency graphs must never meet, see A2): the IPC message types are written in both crates and each side's tests decode and encode the same committed fixtures in `native/crates/pa-webhost/ipc-fixtures/`. The helper binary is located next to the main executable (or through `PIXEL_WEBHOST` in tests); when it is missing, or WebKitGTK is absent at runtime, the cabinet explains why it cannot start and iframe actions open in the system browser (DEV-12, DEV-13).

Public API: pa_arcade::{Arcade::{open(cabinet), on_server_msg, show(ui) -> Vec<Intent>}, SaveBroker, ipc::{HostMsg, HelperMsg}, Webhost::spawn(kind) -> Result<WebhostHandle, WebhostUnavailable>}

Acceptance (all headless):
- Wire flows with two headless sessions against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27121: lobby join, busy, closed, start, launch, leave per session (ARCADE-56), the started:true echo (ARCADE-57), save put/get/reset and the 4 MiB / 12 MiB limits.
- The save broker's timeout and supersede rules under a fake clock; abort-on-close at every async checkpoint (ARCADE-46) under a scripted fake helper.
- The host IPC codec encodes and decodes every fixture in pa-webhost/ipc-fixtures byte-identically; a fake helper process (a test binary speaking the fixtures) drives open, status, save snapshot and close, and a killed helper is detected and cleaned up.
- egui_kittest: picker, empty states, lobby and busy notice strings and button order (ARCADE-05..12, 34, 51); a missing helper yields the documented "cannot start" notice.
- Mixed native/Electron multiplayer (fixture N1) and cross-device saves (S2) are reported unverified until those fixtures are captured.

Features (48): ARCADE-01, ARCADE-02, ARCADE-03, ARCADE-04, ARCADE-05, ARCADE-06, ARCADE-07, ARCADE-08, ARCADE-09, ARCADE-10, ARCADE-11, ARCADE-12, ARCADE-15, ARCADE-16, ARCADE-17, ARCADE-18, ARCADE-19, ARCADE-20, ARCADE-28, ARCADE-29, ARCADE-30, ARCADE-31, ARCADE-32, ARCADE-33, ARCADE-34, ARCADE-35, ARCADE-36, ARCADE-37, ARCADE-38, ARCADE-42, ARCADE-43, ARCADE-46, ARCADE-47, ARCADE-48, ARCADE-49, ARCADE-50, ARCADE-51, ARCADE-52, ARCADE-53, ARCADE-54, ARCADE-55, ARCADE-56, ARCADE-57, ARCADE-59, ARCADE-60, WIRE-36, SCENE-72, HTTP-43

### `pa-assets` (wave 4, hard)

Crate: `native/crates/pa-assets`. Depends on: `pa-shared`, `pa-media`, `pa-wire`, `pa-net`. Specs: render.md, http.md, wire.md, scene.md, ui.md, editors.md.

All art: the loading-phase machine (request order of HTTP-39, the 15 s deadline on the websocket waits, the per-fetch timeout recorded as a deviation), sets.json, tileset sheets (only the sets the layout names; never replaced within a visit), the furniture atlas manifest and image with the dimension check, ref images (3 attempts, 50 ms coalesced repaint), the character/pet/effect/vehicle sheet store over /art/<kind>/<id>?v=hash with ETag, the asset messages (register, replace, forget), CPU-side runtime atlas packing that reproduces sprites.ts (gutter, left-row mirror for three-row sheets, the 28 % clipped seated shift, bounded pages, never evict) producing page uploads for pa-render, missing-art rules, hot paths (pushed map, catalog reload, late ref image, new tileset), and TV picture fetch and decode with per-picture lifetime.

Public API: pa_assets::{Loader::run(&Http, waits) -> LoadOutcome, ArtStore::{on_asset_msg, sheet(id), cell(id, row, col) -> AtlasRef, tileset(set), furniture_frame(id), ref_image(id)}, AtlasPacker -> Vec<PageUpload>, TvPictures::{reconcile(&tvScreens) -> Vec<TexUpload>}}

Acceptance (all headless):
- render.md §8.2 trace 6: a mock HTTP server delays each channel in all 24 orderings; the final static build happens after all channels or the deadline; ref-image retry counts and the 50 ms coalescing match.
- Sheet cell rects, mirror flag and shiftY (render.md §8.1 row 2) exact for 4 directions x columns x 3/4-row sheets x seated.
- Packing the same pixels twice returns the same frame; pages are bounded and nothing is evicted (RENDER-14).
- Against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27113: loading uponu fetches exactly the tilesets the layout names, in the order of HTTP-39 (request log compared with the Electron client's recorded log), and a 304 revalidation path is exercised.

Features (25): RENDER-08, RENDER-09, RENDER-10, RENDER-11, RENDER-12, RENDER-13, RENDER-14, RENDER-15, RENDER-43, RENDER-44, HTTP-21, HTTP-22, HTTP-23, HTTP-26, HTTP-39, HTTP-44, WIRE-19, WIRE-21, SCENE-01, UI-23, EDITORS-50, EDITORS-51, EDITORS-52, EDITORS-53, EDITORS-67

### `pa-conference` (wave 4, hard)

Crate: `native/crates/pa-conference`. Depends on: `pa-audio`, `pa-net`, `pa-media`. Specs: conference.md, shell.md.

Build (amendment A5): `livekit` with `default-features = false` (no reqwest, tungstenite or ring in the runtime graph; verified in the spike) and our transports registered through `livekit_net::set_ws_client`/`set_http_client` from pa-net; the prebuilt libwebrtc is never downloaded by `cargo build`: `native/scripts/fetch-webrtc.sh` fetches the archive for the target once, checks its pinned sha256 and unpacks it to `native/target/tools/webrtc/<version>-<target>/`, and `native/.cargo/config.toml` sets `LK_CUSTOM_WEBRTC` (relative) to that directory, so builds are offline and every target directory shares one copy. A build with `conference` on and the archive absent fails with the fetch command in the message.

LiveKit engine behind feature `conference`: livekit 0.12.1 / libwebrtc 0.4.2 room connect with explicit options (adaptive_stream and dynacast true, VP8 h720 with h180/h360 simulcast, Opus 48 kbit/s with DTX and RED, screen 1080p encoded at 15 fps) matching livekit-client 2.22.0's defaults; signalling over pa-net's transports; token replies incl. not-configured and video:false; best-effort publish of camera (nokhwa 0.10.11) and the processed microphone from pa-audio; screen share through libwebrtc's DesktopCapturer (PipeWire portal on Wayland) with the one-shot screen: source rule; remote audio into the pa-audio mixer with per-participant volume; remote video I420 -> RGBA via yuv_helper into latest-frame slots; the data channel (chat, reaction, mute packets, destination identities, malformed packets ignored); device lists, active-device reporting and live switches; background filters (feature `bgfilter`): the mask comes from `pa_media::segment` (D22 as amended), the compositor (blur radius 10/25 in MediaPipe units, cover-fit image backgrounds) runs here on the published camera track, and when the segmenter is unavailable the picker is disabled with the reason and every failure falls back to `none` (conference.md §7.5); teardown and reconnect semantics. Publishes a CallState stream.

Public API: pa_conference::{Call::connect(TokenReply, &AudioEngine, opts) -> (CallHandle, Stream<CallEvent>), CallHandle::{set_mic, set_camera, set_screen(source), send_chat, send_reaction, request_mute, set_volume(identity, v), switch_device, set_filter}, VideoSlot::latest() -> Option<RgbaFrame>, DataPacket codec}

Acceptance (all headless):
- Data-packet codec fixtures equal livekit-client's JSON for chat, reaction and mute (CONFERENCE-60..65).
- Headless join with no devices (null audio, synthetic video source) to a local `livekit-server --dev` downloaded into native/target/tools (hash-pinned, not a system install), with tokens minted by an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27115 started with LIVEKIT_URL/LIVEKIT_API_KEY/LIVEKIT_API_SECRET; the SFU-side track info shows the simulcast layers, codecs, DTX/RED and dynacast settings of conference.md §8.2.
- Two native clients exchange chat, reactions and a mute request; a malformed packet is ignored without error.
- Filter compositing: for fixture frames and the masks pa-media produces, blur and image-replace output is within SSIM 0.98 of the @livekit/track-processors output recorded in headless Chromium; a forced segmenter failure falls back to `none`, persists it and leaves the published track and audio untouched (CONFERENCE-92).
- `cargo build -p pa-conference` with `LK_CUSTOM_WEBRTC` set and the network disabled (`CARGO_NET_OFFLINE=true`, no proxy) succeeds; `cargo tree -p pa-conference -e normal` contains no `ring`, `reqwest` or `tungstenite`.
- Screen share on Wayland and macOS is a manual checklist item; it cannot be verified headless and is reported unverified until checked.

Features (40): CONFERENCE-03, CONFERENCE-09, CONFERENCE-10, CONFERENCE-11, CONFERENCE-40, CONFERENCE-41, CONFERENCE-42, CONFERENCE-43, CONFERENCE-44, CONFERENCE-45, CONFERENCE-46, CONFERENCE-47, CONFERENCE-48, CONFERENCE-49, CONFERENCE-56, CONFERENCE-60, CONFERENCE-62, CONFERENCE-64, CONFERENCE-65, CONFERENCE-70, CONFERENCE-73, CONFERENCE-80, CONFERENCE-82, CONFERENCE-83, CONFERENCE-84, CONFERENCE-86, CONFERENCE-90, CONFERENCE-91, CONFERENCE-92, CONFERENCE-93, CONFERENCE-94, CONFERENCE-110, CONFERENCE-111, CONFERENCE-112, CONFERENCE-113, CONFERENCE-130, CONFERENCE-131, CONFERENCE-132, CONFERENCE-133, SHELL-25

### `pa-matrix-session` (wave 4, hard)

Crate: `native/crates/pa-matrix-session`. Depends on: `pa-net`, `pa-kit`, `pa-platform`. Specs: matrix.md.

matrix-sdk 0.20.0 client lifecycle and E2EE. Manifest (amendment A7, built and linked in the spike): `matrix-sdk = { version = "0.20.0", default-features = false, features = ["e2e-encryption", "sqlite", "bundled-sqlite", "rustls-aws-lc-rs", "automatic-room-key-forwarding"] }` (0.20 has no `rustls-tls` feature; `bundled-sqlite` on every target because Windows has no system libsqlite3; the graph then has aws-lc-rs only, no ring, openssl or native-tls), `matrix-sdk-ui` 0.20.0 with no extra feature. Scope: identity resolution, background auto-start, teardown, homeserver normalisation, well-known discovery, login-flow probe (SSO-only refused), password login, session persistence per paUserId with secrets in SecretStore, error wording and routing, soft and hard logout, manual sign-out, deferred DM, the single-writer store lock (`std::fs::File::try_lock`, no fs4), pending wipe and Start fresh, the sqlite crypto store with the per-namespace 32-byte key, classic /sync v2 (timeline limit 20, lazy-loaded members, threads) with /versions discovery, the connection strip; crypto state, unlock with recovery key or phrase, the secret-storage broker, set up recovery, key backup, room-key export/import in the Megolm key-file format, the read-only device panel, incoming verification (toast, never accepted), undecryptable rows and late keys, encryption indicators and the outbound policy (the encryption dialogs are egui views here); the notification pipeline (live events only, sanitised title/body capped at 120/500, invites) through Notifier and Attention.

Public API: pa_matrix_session::{MatrixSession::{start(pa_user_id, &Http, &Platform) -> (SessionHandle, Stream<SessionSignal>)}, SessionHandle::{login, logout, client() -> &matrix_sdk::Client, crypto() -> CryptoState}, views::{connection_strip, encryption_dialogs}, notify::NotificationPipeline}

Acceptance (all headless):
- matrix-sdk's MatrixMockServer (testing feature) scenarios: well-known, login flows, password login, soft and hard logout, sync with limit 20 and lazy members; the HTTP requests equal those recorded from the TS client in matrix.md §8.2 (ignoring SDK background requests listed in §3.3).
- Room-key export from native decrypts with matrix-js-sdk 42.2 under Node and vice versa for a fixture passphrase.
- Error routing per surface (MATRIX-101) and wording (MATRIX-13) asserted by table tests.
- A second process opening the same store gets the locked-out refusal.
- Classic `/sync` v2 feeding a matrix-sdk-ui Timeline (D18, so far only read in the source) is the first test written: MatrixMockServer serves a /sync with timeline limit 20 and the Timeline yields the expected items; if it cannot, the event cache is driven from our own sync loop (gate S5).
- E2EE interop with Element against a real homeserver is a CI job with a downloaded homeserver binary; it cannot run here and is reported unverified until it does.

Features (36): MATRIX-02, MATRIX-03, MATRIX-07, MATRIX-08, MATRIX-09, MATRIX-10, MATRIX-11, MATRIX-12, MATRIX-13, MATRIX-14, MATRIX-15, MATRIX-16, MATRIX-17, MATRIX-18, MATRIX-19, MATRIX-20, MATRIX-21, MATRIX-22, MATRIX-23, MATRIX-24, MATRIX-25, MATRIX-26, MATRIX-27, MATRIX-28, MATRIX-29, MATRIX-30, MATRIX-31, MATRIX-32, MATRIX-33, MATRIX-34, MATRIX-35, MATRIX-90, MATRIX-91, MATRIX-92, MATRIX-101, MATRIX-102

### `pa-mumble` (wave 4, hard)

Crate: `native/crates/pa-mumble`. Depends on: `pa-audio`, `pa-net`. Specs: mumble.md.

Mumble client, a strict port of desktop/src/mumble plus the voice half of MumbleVoice: TLS over tokio-rustls with leaf SHA-256 trust on first use and the SNI rule, PKCS#12 client identity (p12-keystore 0.4.1), [u16 type][u32 len] framing with the 8 MiB cap, prost 0.14.6 messages generated once from Mumble.proto and committed, Version 1.4.0, Authenticate, 15 s Ping, 10 s handshake timeout, channel/user roster merge, auto-join on ServerSync, reconnect with backoff forever except a rejected certificate, suspend/resume around meetings, a session independent of world restarts and window visibility, permission discovery, self-register, stored text and welcome, legacy voice packets (Mumble varint, sequence +2 per 20 ms frame, empty terminator), always tunnelled over TCP, per-speaker Opus decode and jitter ring (128-frame blocks, 80/250/500 ms), TOC-based packet timing, talking indicators, the VAD gate, the mic-gain migration, diagnostics, and the settings store where Save always reconnects.

Public API: pa_mumble::{MumbleService::start(settings, &AudioEngine, tls) -> (MumbleHandle, Stream<MumbleEvent>), MumbleHandle::{set_mic, set_deaf, join(channel), listen(channel, on), register_self, suspend, resume, reconnect}, Roster, Settings::{load, save}}

Acceptance (all headless):
- Framing, varint and voice-packet fixtures generated from desktop/src/mumble TS round-trip byte-identical.
- The session state machine runs against an in-process fake Murmur (rustls with an rcgen certificate) replaying recorded server scripts (Reject, ServerSync, ChannelState/UserState deltas, PermissionDenied, UDPTunnel); outgoing frames are byte-equal to what the TS session sends for the same script.
- Jitter-ring and talking-indicator traces equal MumbleVoice's under a fake clock and recorded packet timing.
- Interop with a real Murmur runs in CI only (container); it cannot run on this machine (no murmurd) and is reported unverified until it does.

Features (30): MUMBLE-03, MUMBLE-04, MUMBLE-05, MUMBLE-06, MUMBLE-07, MUMBLE-08, MUMBLE-09, MUMBLE-10, MUMBLE-11, MUMBLE-12, MUMBLE-13, MUMBLE-14, MUMBLE-15, MUMBLE-16, MUMBLE-19, MUMBLE-22, MUMBLE-25, MUMBLE-26, MUMBLE-28, MUMBLE-29, MUMBLE-30, MUMBLE-32, MUMBLE-33, MUMBLE-34, MUMBLE-37, MUMBLE-52, MUMBLE-53, MUMBLE-55, MUMBLE-56, MUMBLE-57

### `pa-shell` (wave 4, routine)

Crate: `native/crates/pa-shell`. Depends on: `pa-platform`, `pa-net`, `pa-kit`, `pa-wire`. Specs: shell.md, http.md, ui.md, mumble.md.

Desktop shell behaviour inside the one process: app identity, title and app_id, window policy (1280x800, no menu bar), start-up order, reveal, close-to-tray (forced off without an SNI host), the quit sequence, macOS activate, the navigation allow-list, window-control calls, pixel-config.json (validated, serialised read-modify-write), the state directory, probeServer, the TOFU trust dialog (Cancel default; only an accept is remembered), the tray menu model, unread count and badge, the tray mic/deafen mirror, liveness while hidden, no in-app permission prompts, the desktop-only HUD controls, the prefs file that replaces localStorage (ui.md §5 keys); and the TimeTracking subsystem: settings normalisation, keystore-encrypted password, login with refresh fallback and 401 retry, status refresh and snapshot derivation, booking, the 60 s poller, the getStatus cache, events, the HTTP contract (10 s timeout, OS trust only), the clock panel and the workStatus heartbeat.

Public API: pa_shell::{Shell::new(&Platform, paths) -> Shell, Shell::{on_close_requested, reveal, quit, tray_model(&State) -> TrayMenu}, Config::{read, write(patch)}, Prefs, TrustDialog, timetracking::{TimeTracking::start(&Http) -> (TtHandle, Stream<WorkSnapshot>), views::clock_panel}}

Acceptance (all headless):
- shell.md fixtures F-01..F-12 generated from desktop/src TS pass (statusFromEntry, bookingForAction, normalizeBaseUrl, date helpers across DST zones, query encoding, token expiry, entry parsing, snapshot derivation, formatWorkedTime, notify/unread normalisation, tray menu cross product, config merge bytes).
- TimeTracking against a mock HTTP server that implements the documented contract: the recorded request transcript (paths, headers, bodies, query strings) equals the TS client's for login, refresh, status and every booking action.
- Clock panel strings and states via egui_kittest; workStatus heartbeat and reconnect re-send timing under a fake clock.
- Close-to-tray with no SNI host on the private test bus is forced off.

Features (41): SHELL-01, SHELL-04, SHELL-05, SHELL-06, SHELL-07, SHELL-08, SHELL-09, SHELL-10, SHELL-11, SHELL-12, SHELL-15, SHELL-16, SHELL-17, SHELL-18, SHELL-21, SHELL-22, SHELL-33, SHELL-34, SHELL-35, SHELL-36, SHELL-37, SHELL-38, SHELL-39, SHELL-40, SHELL-41, SHELL-42, SHELL-43, SHELL-44, SHELL-45, SHELL-46, SHELL-47, SHELL-48, SHELL-49, SHELL-55, SHELL-56, SHELL-58, SHELL-59, HTTP-32, UI-76, UI-80, MUMBLE-46

### `pa-ui-boot` (wave 4, routine)

Crate: `native/crates/pa-ui-boot`. Depends on: `pa-kit`, `pa-net`, `pa-platform`. Specs: ui.md, http.md, scene.md, shell.md.

Boot and session chrome as egui views plus a controller: font ready before the first frame, boot routing (saved server URL, saved token), the connection screen, the sign-in overlay (signin/register/totp, labels and order, provider button with the pairing wait), the change-server detour, re-auth, sign-out, the status line strings, join-failure messages, the connection-lost and kicked curtains, the version-gate chip states (which ask pa-app's updater), the undecodable-state report, and the loading overlay panel.

Public API: pa_ui_boot::{BootController::{new(&Http, &Platform), step(Event) -> Vec<Intent>}, views::{connection, sign_in, curtains, version_chip, loading_overlay, status_line}}

Acceptance (all headless):
- egui_kittest scripts drive every screen against a mock of pa-net's traits and assert the exact strings, element order, enabled states and emitted intents of ui.md §3.1-3.4 and SCENE-66.
- The same flows against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27117 end with a token in a test SecretStore and a joined room; wrong password, 429 and an unreachable server show the specified texts.
- Version chip: server protocol below, equal to and above 31 produce the three specified states.

Features (29): UI-01, UI-02, UI-03, UI-04, UI-05, UI-06, UI-07, UI-08, UI-09, UI-10, UI-11, UI-12, UI-13, UI-14, UI-16, UI-17, UI-18, UI-19, UI-20, UI-21, UI-22, UI-89, HTTP-03, HTTP-04, HTTP-16, HTTP-17, HTTP-18, SCENE-66, SHELL-53

### `pa-ui-hud` (wave 4, routine)

Crate: `native/crates/pa-ui-hud`. Depends on: `pa-kit`, `pa-scene`, `pa-media`, `pa-shared`, `pa-wire`. Specs: ui.md, wire.md, scene.md, editors.md, render.md.

In-world chrome: the chat panel (log, input with the 200 UTF-16 cap, history, draft, resize grip, idle fade, unread dot), slash parsing, the client-side commands (help, admin-site, reload, matrix) and registry filtering, chat line rendering with linkify through pa-text, ambient furnitureSay lines, history replay, the online list, the bottom-left HUD strip, the hover tooltip, the portal picker, the television dialog (file chooser, packer, upload intent, switch off), the race HUD (lights, banner, standings, practice panel, item slot, result board, setup panel, speaker = account sound setting) with per-block change guards, the race/season/pet-score boards, and the perf overlay (F8, ?perf=1).

Public API: pa_ui_hud::{Hud::show(ctx, &SceneView, &mut HudState) -> Vec<Intent>, chat::{ChatState, parse_slash}, race_hud, boards, tv_dialog, perf_overlay}

Acceptance (all headless):
- egui_kittest scripts with SceneView fixtures assert strings, order and emitted messages (type and payload per ui.md §3.22) for chat, online list, portal picker, TV dialog, race HUD and boards.
- Command routing table of WIRE-43 exact, incl. unknown and admin-only names for non-admins.
- The 200-unit cap with surrogate pairs and the 120-unit bubble cap match the TS.
- The TV dialog packs fixture GIFs through pa-media and emits an upload intent with the exact header.

Features (35): UI-26, UI-52, UI-53, UI-54, UI-55, UI-56, UI-57, UI-59, UI-60, UI-61, UI-62, UI-63, UI-64, UI-70, UI-71, UI-72, UI-75, UI-83, UI-90, WIRE-23, WIRE-24, WIRE-30, WIRE-43, WIRE-44, SCENE-09, SCENE-34, SCENE-46, SCENE-51, SCENE-52, SCENE-54, SCENE-64, SCENE-73, EDITORS-60, EDITORS-61, RENDER-49

### `pa-call` (wave 5, routine)

Crate: `native/crates/pa-call`. Depends on: `pa-kit`, `pa-conference`, `pa-wire`, `pa-shared`, `pa-platform`, `pa-text`. Specs: conference.md, wire.md, ui.md, http.md.

Call control and call UI: monitor join and leave, the walk-in area roster (tile source), one call at a time, Mumble suspend coordination, token request rules, titles from the layout, click routing, the meeting-room kiosk dialogs (list/manage, create with TTL and password, result, delete arming, share link built from the server origin), the guest-page facts (browser-only; native shows no guest page), the full call window (grid, focus, theatre; tiles, screen-share tiles, black tile for a muted camera, speaking highlight, mic-off badge, people panel, chat with maxlength 500, reactions with particles and the jingle, toasts, window controls, device popover, filter picker and notices), the meeting-area mini popup, per-participant volume persistence by display name, and the M key.

Public API: pa_call::{CallController::{on_server_msg, on_scene_intent, state()}, CallWindow::show(ctx, &CallView) -> Vec<Intent>, MiniPopup, MeetingDialogs}

Acceptance (all headless):
- Recorded meetingRoomMembers sequences (incl. walking A -> B and same-named areas) drive the controller to the TS client's message transcript.
- Grid column choice (CONFERENCE-102) and toast timing fixtures exact; dialog strings and order via egui_kittest.
- With pa-conference against the local livekit-server and an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27126: two headless participants produce two tiles and a people list in CallView (no window).

Features (63): CONFERENCE-01, CONFERENCE-02, CONFERENCE-04, CONFERENCE-05, CONFERENCE-06, CONFERENCE-07, CONFERENCE-08, CONFERENCE-12, CONFERENCE-13, CONFERENCE-14, CONFERENCE-15, CONFERENCE-16, CONFERENCE-17, CONFERENCE-20, CONFERENCE-21, CONFERENCE-22, CONFERENCE-23, CONFERENCE-24, CONFERENCE-25, CONFERENCE-26, CONFERENCE-27, CONFERENCE-28, CONFERENCE-29, CONFERENCE-30, CONFERENCE-31, CONFERENCE-32, CONFERENCE-33, CONFERENCE-34, CONFERENCE-35, CONFERENCE-50, CONFERENCE-51, CONFERENCE-52, CONFERENCE-53, CONFERENCE-54, CONFERENCE-55, CONFERENCE-57, CONFERENCE-58, CONFERENCE-59, CONFERENCE-61, CONFERENCE-63, CONFERENCE-66, CONFERENCE-71, CONFERENCE-74, CONFERENCE-75, CONFERENCE-81, CONFERENCE-85, CONFERENCE-95, CONFERENCE-96, CONFERENCE-100, CONFERENCE-101, CONFERENCE-102, CONFERENCE-103, CONFERENCE-104, CONFERENCE-105, CONFERENCE-106, CONFERENCE-107, CONFERENCE-108, CONFERENCE-109, CONFERENCE-135, WIRE-27, WIRE-42, UI-69, HTTP-40

### `pa-drawlist` (wave 5, hard)

Crate: `native/crates/pa-drawlist`. Depends on: `pa-shared`, `pa-motion`, `pa-scene`, `pa-assets`, `pa-render`, `pa-text`. Specs: render.md, scene.md, ui.md, editors.md.

Turns SceneView + ArtStore + clocks into pa-render display lists: ground cells (16x16 at -100000, rect formula, error tile, flat fill), tile orientation, decals, placed images, walls, map text labels, furniture (size, angle, flips, opacity, animation frames, ON state), character bodies (pose column, sit synthesis, typing offset, borrow chain), the two glyph bubbles, head markers (rasterised per zoom bucket, sip loop), the six warp styles (tiled REPEAT rain/beam, frame overlays, body transforms), pet bodies, fades, scuffle cloud and badges, karts (two halves, depth steps), generated helmets, skid marks and slicks, hidden-state rules, televisions (contain-fit, #050505 letterbox, LINEAR, glass geometry), name labels, speech bubbles, the kart prompt and the pre-layout fallback world. World-anchored text is rasterised through pa-text into atlas pages so a moving camera never re-runs the UI. Reports next-change hints to the scheduler.

Public API: pa_drawlist::{DrawBuilder::new(&ArtStore, &TextSystem), DrawBuilder::build(&SceneView, &Camera, &Clocks) -> (DisplayList, NextChange)}

Acceptance (all headless):
- Geometry capture (render.md §8.3) of scenes a-o recorded from the TS client in headless Chromium against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27122 with a pinned clock: the native sorted sprite list equals the TS list (ids mapped by frame rect and source; equal-depth runs with moving objects compared as sets).
- Pixel diffs of the same scenes: byte-identical non-text content at zoom 1 and 2, <= 1 level / 0.1 % at 1.5, markers/TV/text SSIM >= 0.98 within 0.5 px.
- render.md §8.1 fixtures for warp curves, sipOffset, derivedHelmet + paint, markerResolution and warpStyle/vehicleArt/helmetStyle exact.
- TS defects listed in OPEN.md as not copied are whitelisted by name in the oracle, nothing else.

Features (33): RENDER-16, RENDER-17, RENDER-18, RENDER-19, RENDER-20, RENDER-21, RENDER-22, RENDER-23, RENDER-24, RENDER-27, RENDER-28, RENDER-31, RENDER-32, RENDER-33, RENDER-34, RENDER-35, RENDER-36, RENDER-37, RENDER-38, RENDER-39, RENDER-40, RENDER-41, RENDER-42, RENDER-45, RENDER-55, SCENE-35, SCENE-36, SCENE-40, UI-58, UI-65, UI-66, EDITORS-69, EDITORS-70

### `pa-editor` (wave 5, routine)

Crate: `native/crates/pa-editor`. Depends on: `pa-kit`, `pa-assets`, `pa-net`, `pa-media`, `pa-shared`. Specs: editors.md, ui.md.

The character and pet editor (categories, new-character dialog, edit session model, name sanitising per keystroke, W/H, tracks, four direction rows with a real left row, frame strip, canvas tools, onion skin, marquee clipboard, live preview at previewFrameMs, pet spawn config with labels from CHASES, save as PNG + X-Pixel-Sheet, export png+json, import character, import frames, delete/reset, copy to the next free char_<n>, close on outside press), the avatar generator from the bundled charparts, the Settings 'Your avatar' block, template and agent-skin swatch rows, Start from a template, Save as template, and the Assets panel. The canvas is an egui-managed NEAREST texture updated on edit; no wgpu code of its own.

Public API: pa_editor::{Editor::{open(category, template), show(ui) -> Vec<Intent>}, generator::Generator, avatar_block(ui, ...), assets_panel(ui, ...), model::EditSession}

Acceptance (all headless):
- Edit-session fixtures from the TS (normalisation, resize crop/pad, track operations, left-row materialisation on save/export, name sanitising) exact.
- Exported PNG decodes to the same pixels and the JSON manifest equals the TS export for fixture sessions; generator composites equal the TS for every part combination.
- Save, delete/reset and copy round-trip against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27123 and the refusal reasons are shown verbatim.
- Dialog strings and the discard prompt on outside press via egui_kittest.

Features (27): EDITORS-30, EDITORS-31, EDITORS-32, EDITORS-33, EDITORS-34, EDITORS-35, EDITORS-36, EDITORS-37, EDITORS-38, EDITORS-39, EDITORS-40, EDITORS-41, EDITORS-42, EDITORS-43, EDITORS-44, EDITORS-45, EDITORS-46, EDITORS-47, EDITORS-48, EDITORS-49, EDITORS-72, EDITORS-73, EDITORS-74, EDITORS-75, UI-46, UI-47, UI-81

### `pa-matrix-model` (wave 5, hard)

Crate: `native/crates/pa-matrix-model`. Depends on: `pa-matrix-session`, `pa-media`. Specs: matrix.md.

View models over matrix-sdk-ui 0.20.0's Timeline and the event cache, with matrix-js-sdk's visible algorithms ported in a `compat` module: the room set and sort, previews, room and member names, avatars, unread counts and recount, read receipts (thread_id from the target event), typing, local echo and retry, replies, edits, reactions, picture and file upload (sniffing, thumbnails, encrypted attachments), media download with a bounded LRU, threads (summary, thread view model, sending in a thread, the two-request /threads list, thread receipts and unread); signals coalesced per tick.

Public API: pa_matrix_model::{RoomList::subscribe() -> Stream<Vec<RoomRowVm>>, RoomVm::{timeline() -> Stream<VectorDiff<RowVm>>, send_text, reply, edit, react, redact, upload, mark_read}, ThreadsVm, MediaCache, compat::{room_name, member_name, unread_count}}

Acceptance (all headless):
- compat fixtures: room names, member names, unread recount and receipt targets computed by matrix-js-sdk 42.2 under Node over recorded sync JSON equal ours exactly.
- MatrixMockServer scenarios for send, edit, react, redact, upload (plain and encrypted), thread list and receipts issue the requests recorded from the TS client (matrix.md §8.2).
- MediaCache stays under its byte cap and frees on sign-out.

Features (20): MATRIX-36, MATRIX-38, MATRIX-42, MATRIX-43, MATRIX-44, MATRIX-45, MATRIX-53, MATRIX-54, MATRIX-55, MATRIX-61, MATRIX-62, MATRIX-63, MATRIX-71, MATRIX-72, MATRIX-73, MATRIX-74, MATRIX-80, MATRIX-81, MATRIX-82, MATRIX-83

### `pa-ui-menus` (wave 5, routine)

Crate: `native/crates/pa-ui-menus`. Depends on: `pa-kit`, `pa-scene`, `pa-net`, `pa-admin`, `pa-shared`, `pa-wire`. Specs: ui.md, wire.md, scene.md.

The top bar and its exactly-one-popover state machine, click-outside, the menu panel, zone quick travel, the Space panel (zone table by role), zone admin actions, the zone settings dialog (privacy, access list, invite, entry password through pa-admin's widget), the invite flow on both sides, the help panel, the settings panel (structure and visibility, identity and settings application, display name, password, agent token, SSO link block, TOTP block with a QR code via qrcode 0.15.0, sound/volume/names/follow/iframe toggles, warp style, helmet picker, Check for updates), the zone pets editor, login-id autocomplete, settings defaults and the SSO/TOTP re-fetch, and every room message these panels send.

Public API: pa_ui_menus::{TopBar::show(ctx, &MenuView, &mut MenuState) -> Vec<Intent>, SpacePanel, SettingsPanel, HelpPanel}

Acceptance (all headless):
- egui_kittest against SceneView fixtures and a mock pa-net: strings, enabled states, popover exclusivity and emitted messages equal ui.md §3.22 rows.
- Against an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27129 with two headless sessions: create a zone, make it private, invite the second session, accept -> travel intent; zoneList refresh points per WIRE-52.

Features (33): UI-27, UI-28, UI-29, UI-30, UI-31, UI-32, UI-33, UI-34, UI-35, UI-36, UI-39, UI-40, UI-41, UI-42, UI-43, UI-44, UI-45, UI-48, UI-49, UI-50, UI-51, UI-82, UI-84, UI-85, UI-88, WIRE-28, WIRE-29, WIRE-32, WIRE-33, WIRE-34, WIRE-52, SCENE-17, SCENE-70

### `pa-voice-ui` (wave 5, routine)

Crate: `native/crates/pa-voice-ui`. Depends on: `pa-kit`, `pa-mumble`, `pa-audio`, `pa-platform`. Specs: mumble.md, conference.md.

The Mumble panel (right dock) and the shared audio settings panel: enable toggle, mic and deafen, channel tree and row menu (join, listen), self-register, refusal notice, per-user volume and mute, master volume, activity log, join/leave notifications, status line, settings view (server suggestion from /mumble/config, PKCS#12, keychain warning), hotkey recorder, device pickers, docked persistence, control ranges, and the voiceChannel report to the world.

Public API: pa_voice_ui::{MumblePanel::show(ui, &MumbleView) -> Vec<Intent>, AudioSettingsPanel::show(ui, &AudioView) -> Vec<Intent>, HotkeyRecorder}

Acceptance (all headless):
- egui_kittest against a fake MumbleService fed by recorded roster scripts: strings, sort order and emitted commands per mumble.md §3.
- The hotkey recorder produces the accelerator strings of mumble.md §3.11 fixtures.
- voiceChannel is sent on channel change and re-sent after a room reconnect only when non-empty (MUMBLE-50).

Features (24): MUMBLE-01, MUMBLE-02, MUMBLE-17, MUMBLE-18, MUMBLE-20, MUMBLE-21, MUMBLE-23, MUMBLE-24, MUMBLE-35, MUMBLE-36, MUMBLE-41, MUMBLE-42, MUMBLE-43, MUMBLE-44, MUMBLE-45, MUMBLE-48, MUMBLE-49, MUMBLE-50, MUMBLE-51, MUMBLE-54, MUMBLE-58, MUMBLE-59, CONFERENCE-72, CONFERENCE-76

### `pa-matrix-timeline` (wave 6, routine)

Crate: `native/crates/pa-matrix-timeline`. Depends on: `pa-matrix-model`, `pa-kit`, `pa-text`, `pa-media`. Specs: matrix.md.

The room timeline and composer views: layout and row kinds, scrolling (24 px at-bottom rule, anchor on prepend), back-pagination triggers, status gutter, delete, copy, the message menu, formatted body rendering (html5ever 0.40.1 -> sanitiser -> pa-text spans, Element features flattened as specified), plain-text linkify, picture rows and the lightbox (animated frames through the scheduler), file rows, video opened externally, thread summaries on roots, time-driven redraws, and the composer (auto-grow, Enter rules, the markdown subset, mention autocomplete and mentions on send, the 422-entry emoji picker copied verbatim, attachment intake incl. paste, keyboard quirks).

Public API: pa_matrix_timeline::{TimelineView::show(ui, &mut TimelineState, &RoomVm) -> Vec<Intent>, Composer::show(...), richhtml::to_spans(&str) -> RichText, markdown::to_formatted_body, mentions}

Acceptance (all headless):
- Formatted-body corpus (Element-generated HTML incl. spoilers, colours, maths, permalinks, ol start) converts to the same span tree the TS richHtml produces (serialised and compared).
- markdown -> formatted_body and mention autocomplete fixtures exact; the emoji table equals emojiData.ts.
- egui_kittest scroll tests on a mock model: prepend keeps the anchor row's position exactly; stick-to-bottom holds within the 24 px rule.

Features (23): MATRIX-48, MATRIX-49, MATRIX-50, MATRIX-51, MATRIX-52, MATRIX-56, MATRIX-57, MATRIX-58, MATRIX-59, MATRIX-64, MATRIX-65, MATRIX-66, MATRIX-67, MATRIX-68, MATRIX-69, MATRIX-70, MATRIX-75, MATRIX-76, MATRIX-77, MATRIX-79, MATRIX-99, MATRIX-100, MATRIX-103

### `pa-matrix-ui` (wave 7, routine)

Crate: `native/crates/pa-matrix-ui`. Depends on: `pa-matrix-timeline`, `pa-matrix-model`, `pa-matrix-session`, `pa-kit`, `pa-platform`. Specs: matrix.md.

The Matrix panel shell (left dock): the panel handle API, unread badge reporting, the /matrix command, Escape and focus rules, People/Groups tabs, filter, invitations, room rows, header, rail, user card, profile picture, members, media overview, room info, new chat / new group / join dialogs, preferences, the navigation stack and restore, toasts, unsupported-feature behaviour, tooltips and accessible names, and the compact layout.

Public API: pa_matrix_ui::{MatrixPanel::{new(handles), show(ui) -> Vec<Intent>, open_dm(mxid), unread() -> u32}}

Acceptance (all headless):
- egui_kittest flows over a MatrixMockServer-backed model: tab counts, sort order, filter, invitations, navigation restore and dialog strings per matrix.md §3.
- Every control exposes the accessible name listed in MATRIX-97 (AccessKit query).

Features (24): MATRIX-01, MATRIX-04, MATRIX-05, MATRIX-06, MATRIX-37, MATRIX-39, MATRIX-40, MATRIX-41, MATRIX-46, MATRIX-47, MATRIX-60, MATRIX-78, MATRIX-84, MATRIX-85, MATRIX-86, MATRIX-87, MATRIX-88, MATRIX-89, MATRIX-93, MATRIX-94, MATRIX-95, MATRIX-96, MATRIX-97, MATRIX-98

### `pa-app` (wave 8, hard)

Crate: `native/crates/pa-app`. Depends on: `pa-shared`, `pa-media`, `pa-platform`, `pa-audio`, `pa-text`, `pa-render`, `pa-wire`, `pa-kit`, `pa-motion`, `pa-net`, `pa-scene`, `pa-assets`, `pa-mumble`, `pa-conference`, `pa-matrix-session`, `pa-ui-boot`, `pa-shell`, `pa-admin`, `pa-ui-hud`, `pa-arcade`, `pa-drawlist`, `pa-editor`, `pa-matrix-model`, `pa-voice-ui`, `pa-call`, `pa-matrix-timeline`, `pa-matrix-ui`, `pa-ui-menus`; contract only, not a Cargo dependency: `pa-webhost` (built from its own manifest by the packaging scripts). Specs: shell.md, http.md, ui.md, wire.md.

The `pixel-agents-native` binary and everything that only exists once all parts are wired: the winit 0.30.13 event loop on the main thread, the wgpu surface, egui-winit/egui-wgpu with replay of the cached egui primitives on world-only frames, FrameScheduler -> ControlFlow::WaitUntil, redraw backpressure where winit reports no occlusion (Wayland, Windows), the tokio runtime (2 workers) and channels, session restart (replaces reloadApp), intents -> sends and HTTP calls, workStatus/voiceChannel re-send after every (re)connect, hooks to subsystems, the frame guard, the one TLS config handed to every client, the updater (self_update 1.3.3 with `default-features = false, features = ["github", "reqwest", "rustls", "archive-tar", "compression-tar-gz"]`, which the spike resolved to reqwest 0.13 on aws-lc-rs with no ring in the graph (the `ureq` route pulls ring and is forbidden by D15); `github` must be named, and an HTTP client feature is mandatory; AppImage only, native feed, the version-gate automatic check, the tray flow, install and relaunch), bundle resources (fonts, sounds, charparts, deepfilter, mediapipe, jsdos), packaging scripts (AppImage; .app/.dmg ad-hoc signed) which also build `pa-webhost` from its own manifest and place `pixel-webhost` next to the main binary, `native/scripts/fetch-webrtc.sh` and `native/scripts/xtarget.sh` (amendments A4, A5), the CI drafts `native/ci/macos.yml` and `native/ci/windows.yml`, the `--smoke` headless mode, `--perf-probe` and the resource oracle script.

Public API: binary pixel-agents-native [--smoke --server URL --zone Z --seconds N --png OUT --size WxH] [--perf-probe] [--gl]; native/scripts/{smoke.sh, resource-check.sh, package-appimage.sh, package-macos.sh}

Acceptance (all headless):
- `native/scripts/smoke.sh` starts an isolated server (native/scripts/test-server.sh start <port>, MOCK=8, PIXEL_ADMIN_TOKEN=nativetest12, data dir native/target/test-data/<port>, stopped by its PID) on port 27130, creates an account through /desktop/token, runs `pixel-agents-native --smoke` for 30 s: it connects, decodes every patch with zero decode errors, completes the loading phase, renders an offscreen 1400x813 PNG equal to the pa-drawlist reference for that state within the oracle tolerance and exits 0; an injected corrupt patch or a refused join exits non-zero.
- Resource oracle in headless mode at 2560x1440 (offscreen target driven by the real scheduler): still world 0 frames and < 0.5 % CPU over 60 s; MOCK=8 with 6 typing agents and 2 pets <= 5 % of one core; PSS < 150 MB with no Matrix session, no call, no Mumble. Windowed numbers come from CI under a headless compositor and the owner's machine; until then they are reported as unmeasured.
- With egui replay on, a world-only frame does not call egui's run (counter asserted); with any UI input it does.
- Updater: the version-gate automatic check and the tray flow against a mock native release feed; never reads the Electron feed.
- package-appimage.sh produces an AppImage that passes --smoke in CI and contains `pixel-webhost`; package-macos.sh runs on the macOS runner.
- `cargo tree -p pa-app -e normal --all-features` contains exactly one TLS provider (aws-lc-rs): no `ring`, `openssl` or `native-tls` (a script check, run locally and in CI), and no gtk/glib/webkit2gtk crate on Linux.
- A default-features build with `CARGO_NET_OFFLINE=true` succeeds once `fetch-webrtc.sh` has run (no build script downloads anything).

Features (15): SHELL-26, SHELL-27, SHELL-28, SHELL-29, SHELL-30, SHELL-31, SHELL-32, SHELL-50, SHELL-57, SHELL-60, HTTP-38, UI-77, UI-79, UI-87, WIRE-31


---

## 12. Phases and gates

Waves are the build order; gates are measurements that can stop the plan early. Nothing counts as
passed until its numbers are written into this section's log. The dependency spikes of
2026-11-27 (SPIKES.md) already settled resolution, build and link on Linux for every risky crate;
the G0 items below are what they did **not** settle, each now the first acceptance test of the
package named in brackets.

| Gate | When | What must hold | If it fails |
|---|---|---|---|
| G0 first tests | inside the first commits of the named packages | (S1, pa-render) a headless wgpu device + one 1024² page: PSS recorded on RADV; (S2, pa-kit) egui replay works with egui-wgpu 0.37 (V3) and a world-only frame costs ≤ 0.4 ms CPU at 2560×1440 offscreen; (S3, pa-conference) a headless join to a local livekit-server with our transports and the pre-fetched libwebrtc; (S4, pa-kit) pa-text RTL + colour emoji painted as an egui mesh in an egui_kittest snapshot; (S5, pa-matrix-session) classic sync + a matrix-sdk-ui Timeline against MatrixMockServer; (S6, pa-net) a TLS handshake through the TOFU verifier and yawc against an isolated server, deflate negotiated; (S7, pa-media) the patched segmenter loads and meets the IoU/time bounds; (S8, pa-audio) ERLE ≥ 20 dB for each APM backend | S1 over ~90 MB: try the GL backend before anything else; S2 fails: re-run egui per frame and re-measure, then cap interpolation frames; S3 fails: `conference` stays off by default and calls are an owner decision; S4 fails: Slint for text-heavy panels only after the owner agrees; S5 fails: drive the event cache from our own sync loop; S6 fails: tokio-tungstenite without deflate (deviation); S7 fails: `bgfilter` off, picker disabled with the reason (DEV-21); S8 fails for one backend: the other is the default, for both: owner decision with the numbers |
| G1 world | end of wave 5 (`pa-drawlist`) with `pa-app --smoke` | all golden fixtures of waves 1-5 green; wire transcript identical for 60 s; geometry oracle on scenes a-o; resource oracle in headless mode: still 0 frames/min and < 0.5 % CPU, animated ≤ 5 % at 2560×1440, < 150 MB PSS | the architecture is wrong for the budget: stop before any media or Matrix UI work and revisit D1-D12 |
| G2 chrome | waves 4-5 UI packages | ui.md §3.22 payload table equal; every UI feature ID has a passing egui_kittest test | — |
| G3 voice and calls | `pa-mumble`, `pa-conference`, `pa-voice-ui`, `pa-call` | fake-Murmur transcripts equal; S8 passed; headless LiveKit join with the specified publish parameters | — |
| G4 Matrix | the four Matrix packages | compat fixtures exact; MatrixMockServer request transcripts equal | — |
| G5 cross-platform | as soon as the owner installs the CI drafts (Q4) | macOS job green (build with `bundled` opus, tests, Metal oracle, smoke, `.app`); Windows job green (check + GPU-free tests) | macOS/Windows stay "unverified"/"resolves only" in every report |
| G6 ship | `pa-app` | smoke on Linux and macOS CI; AppImage and `.dmg` built; the real-Mac checklist run once; single-TLS-provider check green | macOS stays "unverified" in every report |

## 13. Risks, ordered by how likely each is to sink the project

1. **Chrome volume.** About 450 features across ui, scene, editors, matrix and conference are
   DOM-styled surfaces rebuilt in egui. Mitigation: `pa-kit` first, views as pure functions with
   egui_kittest from the first commit, strings copied verbatim from the specs, the Matrix and call
   UIs split across six packages.
2. **LiveKit Rust parity and the prebuilt libwebrtc download** (conference.md high risk): simulcast
   layers, DTX/RED, dynacast, destination identities, token refresh, PipeWire screen share, and a
   build that depends on LiveKit's release artifacts forever (2.4 GB). Mitigation:
   G0/S3, the archive fetched once by `fetch-webrtc.sh`, hash-pinned and passed through
   `LK_CUSTOM_WEBRTC` so builds are offline (A5), `conference` a feature the world never depends on,
   APM fallback to sonora so voice survives without libwebrtc.
3. **GPU driver memory vs 150 MB.** Outside our code; measured at G0/S1 and G1; the GL backend
   switch is the only lever.
4. **Render-on-demand vs Phaser parity.** Frame indices must match while we draw only at
   boundaries; the virtual game clock (D7) and traces 1, 2, 5, 7 are the defence.
5. **Two text paths.** A server string slipping into egui's text would render RTL wrongly;
   mitigated by `user_text`, the grep test and review. Bidi while editing is a deviation.
6. **Schema v5 decoder written here** (~2k lines of refId/refcount logic): JS-decoder fixtures,
   the 60 s live transcript and fuzzing are gates, not extras.
7. **Arcade through a system WebKit**: js-dos, OPFS and HumbleNet's WebRTC under WebKitGTK and
   WKWebView are unproven; WebKitGTK cannot be bundled into an AppImage; mixed native/Electron
   multiplayer may not work. Contained by the helper process.
8. **TOFU verifier mistakes** weaken all TLS or break self-hosted servers; covered by the
   certificate matrix in `pa-net`'s acceptance, including the must-fail cases.
9. **Matrix**: JS-algorithm ports must match daily-visible behaviour (names, unread); the first
   native login is a new device.
10. **Wayland**: no occlusion events (handled by D10), global shortcuts only through the portal,
    tray only with an SNI host, IME through text-input-v3 and the compositor.
11. **Echo cancellation quality** with cpal timing (delay estimate, reverse stream from our mixer)
    cannot be proven without real speakers and microphones; the synthetic ERLE test is necessary,
    not sufficient.
12. **macOS cannot be verified here**; it depends on the owner installing the CI workflow and
    running the checklist.
13. **Weakly maintained leaves**: `nokhwa` (May 2026), `self_update`, the young `sonora`, and
    tract-tflite's private registry that A1 works around by graph surgery; each sits
    behind a trait or a feature.
14. **Cross-target compile is unproven** until the CI drafts run (A11): resolution is checked
    locally, compilation of every cfg-gated module, aws-lc-sys on MSVC and opus `bundled` are not.
    Mitigation: target-split manifests resolved in the spike, Null impls, and G5.

## 14. Open questions for the owner (defaults taken)

Each has a default that the plan already follows; changing one is a one-line decision, not a
redesign. They are mirrored in OPEN.md.

| # | Question | Default taken |
|---|---|---|
| Q1 | Depth ties between moving objects: Phaser's history-dependent order, or "kind then id" (render.md 8.4 item 9)? | **Decided 2026-11-27: kind then id** |
| Q2 | A horizontal-only wheel event zooms in (deltaY == 0): reproduce? | **Decided 2026-11-27: no — a horizontal-only wheel event does not zoom** |
| Q3 | Native data directory and app id | **Confirmed 2026-11-27:** `pixel-agents-native`, `org.pixelagents.native` |
| Q4 | macOS CI: install `native/ci/macos.yml` into `.github/` and push to a host with macOS runners? | **Decided 2026-11-27: install it** as `.github/workflows/native-macos.yml` (the integration step does; nothing is committed or pushed by this effort). macOS stays unverified until it has run |
| Q5 | Arcade and iframe pages in a separate helper window, with WebKitGTK as a runtime dependency on Linux | Accepted as the design; without WebKitGTK the cabinet explains and iframes open in the browser |
| Q6 | First native Matrix login is a new device needing verification or key-backup restore | Accepted |
| Q7 | Bidi while editing in text inputs (display is correct everywhere) | Not in v1; parley `PlainEditor` field is the upgrade path |
| Q8 | TS defects: kart origin after driving, ref-image repaint not waking, stale badge/warp overlay, loading fetches without timeout, Electron meeting share link | Fix all five; in-flight ref images draw nothing instead of Phaser's `__MISSING`; **decided 2026-11-27: every TS defect found is fixed, none is reproduced** — including the sprint "Stage %" ÷100 and the chime display-name/login-id mismatch; each fix is a DEV row in OPEN.md |
| Q9 | Native release feed and asset names for the updater | GitHub releases, `pixel-agents-native-<version>-x86_64.AppImage`, separate from Electron's feed |
| Q10 | Bundle the DeepFilterNet3 and MediaPipe models and an emoji font (Noto Color Emoji, OFL) in the native package | Bundle them, as the Electron package does for the models |
| Q11 | If G1 shows walking over budget: cap interpolation-only frames at 30 Hz? | Only if measured over budget; 60 Hz otherwise |
| Q12 | Windows | Compile and GPU-free tests in CI only, until scheduled |
| Q13 | Matrix over classic /sync v2 instead of sliding sync | /sync v2 |
| Q14 | Self-signed TURN-over-TLS servers cannot use the fingerprint store (libwebrtc's own TLS) | Accept the limitation |
| Q15 | Install rustup and the macOS/Windows std targets on this machine, so `cargo check --target` can run locally? (no SDK either way; it only catches non-cfg errors earlier) | Not installed; resolution checked locally, compilation in CI (A11) |
| Q16 | Network at build-prep time: `fetch-webrtc.sh` downloads the 2.4 GB libwebrtc archive, Playwright and `livekit-server` go to `native/target/tools`; allowed? | **Confirmed 2026-11-27:** allowed once per version, hash-pinned; every later build is offline |

## 15. What cannot be verified on this machine

- Anything macOS: build, link, Metal rendering, TCC prompts, Keychain, tray, dock badge,
  notifications, IME, ScreenCaptureKit (no SDK; needs the CI runners and a real Mac).
- Any compile for macOS or Windows: no std for those targets and no rustup here, so only
  `cargo tree --target` resolution is checked locally (A11); Windows beyond that needs the CI job.
- Anything that needs a window: windowed CPU/PSS numbers, IME on Wayland/X11, tray and
  notification appearance, the webview helper (WebKitGTK needs a display; no Xvfb or headless
  compositor is installed and none may be installed; the user's session must not get a window).
- Wayland portals: GlobalShortcuts and ScreenCast picker behaviour on GNOME/KDE.
- Mumble against a real Murmur (no murmurd), Matrix against a real homeserver and Element (none
  installed), LiveKit until `livekit-server` is downloaded into `native/target/tools`.
- Echo-cancellation quality with real speakers and microphones; camera capture.
- Electron secret import against a real Electron profile's os_crypt files (fixture F-15).
- Mixed native/Electron arcade multiplayer (fixture N1) and cross-device saves (S2), and the
  external HumbleNet broker.
- Software Vulkan (lavapipe) is not installed; local offscreen tests use the AMD GPU (RADV), so
  pixel references must also pass on lavapipe in CI.

## 16. Amendments after the dependency spikes, and objections

The spikes (SPIKES.md) and the review raised one blocker, five major and six minor objections,
plus the computed coverage check (no problems). Each blocker and major objection is resolved by an
amendment that is already applied to the sections above; the minor ones are answered here.

### Amendments

| # | Objection (severity) | Resolution | Where |
|---|---|---|---|
| A1 | tract-tflite cannot load `selfie_segmenter.tflite` (blocker) | Read the file (V13): of 246 operators exactly one is custom, the last-but-one, a 16→1-channel 2×2 stride-2 transposed convolution, followed only by a sigmoid. The loader cuts those two off by patching two integers in a copy of the flatbuffer, tract-tflite runs the remaining all-builtin graph (V14), and the tail is computed in Rust from the model's own weights. Same model, same runtime, no converter, no Python. Moved out of the call engine into `pa-media::segment` (wave 1) so it is decided before any audio/video package starts; gate S7 with MediaPipe-WASM golden masks; if S7 fails the filter menu shows the unsupported reason (DEV-21), which conference.md §7.5 already allows | D22, §11 pa-media, pa-conference, §12 S7 |
| A2 | wry builds only with tao 0.38 and must not share a graph with GTK 0.18 (minor, but it changes the package list) | The helper becomes its own package `pa-webhost`, excluded from the workspace with its own `Cargo.lock` and tao pinned to 0.38.0 (a lock file covers every target, so tray-icon's Linux GTK tree would otherwise meet it). pa-arcade keeps the host side with no Cargo dependency on it; the IPC contract is pinned by fixtures both crates test. 16 ARCADE/UI IDs moved from pa-arcade to pa-webhost | D25, §7, §11 pa-webhost, pa-arcade |
| A3 | A2 would make 31 packages, over the cap of 30 | The former `pa-layout` is folded into `pa-shared` as the `layout` module tree (both are routine, pure ports of shared/ and had one implementer profile); estimated ~4 300 lines, with a rule to split it back out if it passes 4 500 | §11 pa-shared |
| A4 | self_update with `rustls`+`ureq` pulls ring (major) | `default-features = false, features = ["github", "reqwest", "rustls", "archive-tar", "compression-tar-gz"]`, verified ring-free; a script check fails the build on ring/openssl/native-tls in the runtime graph | D15, D31, pa-app |
| A5 | livekit's build downloads 2.4 GB at `cargo build` (major) | `fetch-webrtc.sh` fetches once, sha256-pinned, into `native/target/tools/webrtc/`; `native/.cargo/config.toml` sets `LK_CUSTOM_WEBRTC` (V15); livekit with `default-features = false` and our transports; an offline build is an acceptance check | §0, §7, pa-conference, pa-app |
| A6 | opusic-sys has no pkg-config probe; macOS/Windows have no system libopus (major) | Target-split manifest: system libopus on Linux, `bundled` (cmake) on macOS and Windows; the CI jobs provide cmake; the AppImage carries libopus.so.0 | D19, pa-audio, §10 |
| A7 | matrix-sdk 0.20 has no `rustls-tls`; system sqlite missing on Windows (major) | `default-features = false`, `e2e-encryption, sqlite, bundled-sqlite, rustls-aws-lc-rs, automatic-room-key-forwarding` (built and linked in the spike); the Timeline-on-classic-sync claim stays a first test (S5) | D18, pa-matrix-session |
| A8 | tray-icon and ashpd need target-split, explicit features (minor) | ksni and ashpd (`tokio`, `global_shortcuts`) under `cfg(target_os = "linux")`, tray-icon under `cfg(not(target_os = "linux"))`, rfd on xdg-portal (V17); xtarget.sh asserts no GTK in the Linux tree | D23, pa-platform |
| A9 | fs4 1.1.0 renamed its API; std has `File::try_lock` since 1.89 (minor) | fs4 dropped; std locking for single instance and the Matrix store | D32, pa-platform, pa-matrix-session |
| A10 | egui 0.37 has no fonts by default; fontique loads fontconfig/freetype (minor) | `pa_kit::testing::harness()` installs FS Pixel Sans for every UI test; pa-text registers bundled fonts first, keeps system fonts only as script fallback, works without fontconfig; both libraries come from the host (AppImage excludelist) | pa-kit, pa-text |
| A11 | Nothing could be compiled for macOS or Windows here (major) | The claim of local `cargo check --target` is withdrawn. Locally: `xtarget.sh` proves resolution and the absence of Linux-only crates in other trees. Compilation: the macOS and Windows CI drafts (G5), with cmake and NASM/prebuilt-nasm for Windows. Every package acceptance that touched cross-target checks now says "resolves here, compiles in CI, unverified until run" | §10, §12 G5, pa-shared, pa-platform, Q15 |
| A12 | No software Vulkan adapter here; GPU-less CI would have none (minor) | lavapipe (`vulkan-swrast`) is a written CI requirement; local pixel tests use RADV and fail loudly without an adapter; references must pass on both | §8, pa-render, §15 |

### Answers to the remaining minor objection

- **Untested by the spikes (live Matrix, LiveKit connect, TOFU handshake, window/surface, wry
  rendering, cpal capture/playback, the GlobalShortcuts portal, ERLE; APM has only four
  switches).** Each is now the first acceptance test of the package that depends on it, listed as
  G0 S1-S8 in §12 with a stated fallback: Matrix S5 (pa-matrix-session), LiveKit S3
  (pa-conference), TOFU handshake S6 (pa-net, against a local rustls server and the isolated
  game server), ERLE S8 (pa-audio, decides the default APM backend; no tuning attempted). cpal
  capture/playback is tested on ALSA's null PCM (pa-audio). Opening a window or surface, wry
  rendering and portal binding need a display: they are CI-only (headless compositor) or the
  owner's machine, and stay in §15 as unverified.

### Package changes in one place

30 packages (29 in the workspace, `pa-webhost` in its own): `pa-layout` removed (merged into
`pa-shared`, A3), `pa-webhost` added (A2), `pa-conference` now depends on `pa-media` (A1), and
`pa-scene`, `pa-assets`, `pa-drawlist`, `pa-app` depend on `pa-shared` where they named
`pa-layout`. Difficulty unchanged elsewhere; `pa-webhost` is routine (glue, a JSON IPC and a
ported page script; nothing byte-level, cryptographic, real-time or concurrent beyond one socket).
