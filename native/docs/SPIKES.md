# Dependency spikes (2026-11-27)

Throwaway crates in `native/spikes/` (`gfx`, `net`, `audio`, `matrix`, `livekit`, `shell`, `webhost`),
each its own workspace with real calls into the riskiest dependencies (not just `cargo check` of unused
deps: most were built, linked and several run). Host: Arch Linux x86_64, Wayland session, rustc/cargo
1.100.0, no cmake, no meson, no rustup. Build output (15 GB) was deleted; sources and `Cargo.lock`
files stay as the pinned reference.

Resolutions of every finding below are amendments A1-A12 in [ARCHITECTURE.md](ARCHITECTURE.md) §16. Item 7 in particular: a later read of the model file showed the custom op is the single last-but-one operator, so the model stays on tract-tflite with that operator computed in Rust (A1).

## Verdict

| Area | Result |
|---|---|
| winit 0.30.13 + wgpu 30.0.2 + egui/egui-winit/egui-wgpu 0.37.0 + parley 0.13 + swash 0.2.10 + egui_kittest 0.37 (wgpu, snapshot) | **Resolves, builds, runs** (wgpu sees RADV Vulkan + GL; kittest test passes after a font fix, see 1) |
| yawc 0.5.0 `tls,zlib` + our rustls 0.23.46 aws-lc-rs + rustls-platform-verifier 0.7.1 + fs4 + interprocess | **Builds**; two corrections (2, 3) |
| self_update 1.3.3 | **Builds only via `reqwest`+`rustls`; the `ureq` route breaks D15** (4) |
| matrix-sdk 0.20.0 + matrix-sdk-ui 0.20.0 (e2e, sqlite) | **Builds and links**; feature name differs from the plan (5); not exercised against a homeserver |
| livekit 0.12.1 + livekit-net 0.2.0 + libwebrtc 0.4.2 | **Builds, links, libwebrtc APM runs**; build needs network (6) |
| cpal 0.18.2, rtrb, opusic-sys 0.7.7 (system libopus 1.6.1), sonora 0.3.0 | **Builds, runs**: opus encode/decode round trip, sonora AEC+NS call, cpal enumerates ALSA devices |
| tract-onnx 0.23.10 + the bundled DeepFilterNet3 ONNX | **Loads and optimises all three models** (`enc`, `erb_dec`, `df_dec`) |
| tract-tflite 0.23.10 + `selfie_segmenter.tflite` | **FAILS to load. D22 is not viable as written** (7) |
| ksni 0.3.8, ashpd 0.14.3, global-hotkey 0.10.0, tray-icon 0.27.0 | **Builds** with target-gated dependencies (8) |
| wry 0.58.2 | **Builds against WebKitGTK 4.1, only with tao 0.38** (9) |

## Findings, each with its fix

1. **egui 0.37 has no fonts unless asked.** `default_fonts` is off by default, and an `egui_kittest`
   harness panics on the first label (`No glyph for "h" ... Installed fonts: []`). Fix: tests install
   the bundled FS Pixel Sans through `FontDefinitions` (or enable `egui/default_fonts` in
   dev-dependencies only). parley's fontique links `libfontconfig`/`libfreetype` on Linux at load time
   (seen in `ldd`): the AppImage must bundle them or use only bundled fonts. winit/egui-winit load
   wayland, xkbcommon and X11 with dlopen, so they are not link-time requirements.
2. **fs4 1.1.0's API is `try_lock`/`lock`/`unlock` (the old `try_lock_exclusive` is gone), and
   Rust 1.89+ has these on `std::fs::File`.** With MSRV 1.95, D32's Matrix store lock and the single
   instance lock need no fs4 at all: use `File::try_lock`. Drop fs4 unless a feature appears that std
   lacks.
3. **yawc `default-features=false, features=[tls,zlib]` plus our own connector works.** The connector
   is `tokio_rustls::TlsConnector` (0.26); we name tokio-rustls ourselves with `aws-lc-rs`. Verified:
   a custom `ServerCertVerifier` wrapping `rustls_platform_verifier::Verifier` (constructed with an
   explicit aws-lc-rs provider) compiles and is accepted by `with_connector`. No live handshake was
   tried (no isolated TLS server).
4. **self_update 1.3.3 with `rustls` + `ureq` pulls ring** through ureq's `_ring` feature, a second
   provider (breaks D15). The same crate with `features = ["github","reqwest","rustls",
   "archive-tar","compression-tar-gz"]` resolves to reqwest 0.13 on aws-lc-rs and no ring. `github`
   must be named explicitly; the default HTTP clients are mandatory (without one it errors "no HTTP
   client selected"). Alternative if the updater should not own a TLS client: download over our
   TOFU-aware client and only use `self_replace`.
5. **matrix-sdk has no `rustls-tls` feature in 0.20.** The TLS provider feature is
   `rustls-aws-lc-rs`. Working set: `default-features=false, features=["e2e-encryption","sqlite",
   "rustls-aws-lc-rs","automatic-room-key-forwarding"]`; `matrix-sdk-ui` needs no feature. Graph:
   aws-lc-rs only, no ring, no openssl, no native-tls. `sqlite` links the system libsqlite3 (present
   here, built-in on macOS, absent on Windows); `bundled-sqlite` also builds here with plain gcc and
   makes the binary self-contained: **use `bundled-sqlite` on every target**. Untested: login, sync
   and timeline against a real homeserver (none available offline), so D18's claim that the Timeline
   works on classic `/sync` rests on the source reading in the architecture, not on this spike.
6. **libwebrtc downloads a prebuilt `libwebrtc.a` during `cargo build`** (about 2.4 GB of target dir,
   from github.com/livekit/rust-sdks releases, into OUT_DIR, so once per target directory). CI and
   offline builds must set `LK_CUSTOM_WEBRTC` to a pre-fetched directory (cache it). With livekit's
   `default-features=false` the resulting binary has no reqwest/tungstenite/ring (ring remains only
   as a build-dependency of `webrtc-sys-build`, which downloads the archive): D15 and D17 hold at
   runtime. With `default-features=false` livekit compiles but has no transport until
   `livekit_net::set_ws_client`/`set_http_client` are called (both exist; D17's trait implementations
   are our work). The release binary has no extra shared libraries (`ldd`: libc, libm, libgcc_s).
   libwebrtc's APM runs (`AudioProcessingModule::new(aec, agc, hpf, ns)` then `process_reverse_stream`
   and `process_stream` on 10 ms chunks) but exposes only those four booleans: D20's "same APM
   Chromium ran" holds, tuning does not. `rustls-tls-native-roots` is unnecessary for us.
7. **tract-tflite cannot load `selfie_segmenter.tflite`.** It stops at operator 9, the MediaPipe custom
   op `Convolution2DTransposeBias` (the only custom op in the file), and tract-tflite has no hook to
   register custom ops and no transpose-convolution operator at all, so the model would likely fail on
   more than one op. Fix, in order of preference: (a) convert the model once, offline, to ONNX with the
   custom op rewritten as `ConvTranspose` plus bias, commit the ONNX under `assets/`-equivalent native
   resources, run it on tract-onnx (already needed for DFN3), and prove it against golden masks
   produced by the TS/WASM original; (b) a hand-written Rust runner for this one small
   model; (c) mark `bgfilter` as not delivered and hide the menu (the lean proposal's fallback). No
   Python converter (onnx, tflite, tf2onnx, flatbuffers) is installed on this machine, so (a) was not
   attempted. D22 must be re-decided before the audio/video package starts.
8. **Tray and hotkeys.** `tray-icon` with default-features off refuses to compile on Linux ("either
   `libappindicator` or `ksni` feature must be enabled"), which is expected: it must be a
   `[target.'cfg(not(target_os="linux"))'.dependencies]` entry, with ksni 0.3.8 under
   `cfg(target_os="linux")`. With that split the Linux tree has no gtk/glib/appindicator
   (grep confirmed) and the macOS/Windows trees resolve (`cargo tree --target aarch64-apple-darwin`
   and `x86_64-pc-windows-msvc`: muda/objc2 and windows-sys, no Linux crates). ashpd needs
   `default-features=false, features=["tokio","global_shortcuts"]` for the portal; ksni's default is
   tokio. `global-hotkey` created its manager under this Wayland session through XWayland without an
   error, but that proves nothing about Wayland-native binding, which is why D24 routes Wayland to the
   portal (portal presence was not tested, only the proxy object).
9. **wry 0.58.2 conflicts with tao 0.34-0.37** (`gdk-sys` links `gdk-3` twice). It resolves and builds
   with **tao 0.38.0** (webkit2gtk 4.1 present). The helper binary is therefore its own workspace
   member with its own lock; it must never share a dependency graph with a gtk 0.18 crate. The window
   was not opened (user session).

## Cross-platform status

* Only `x86_64-unknown-linux-gnu` is installed and there is no rustup, so **no `cargo check --target`
  for macOS or Windows was possible**; "supports macOS/Windows" here means `cargo tree --target ...`
  resolved without error for gfx, net, audio, matrix, livekit and shell, and the manifests carry the
  platform backends (cpal: coreaudio-rs, WASAPI via `windows`; tray-icon/global-hotkey: objc2, muda,
  windows-sys). Compilation on those targets stays unproven until a macOS runner exists.
* **opusic-sys without `bundled`** only emits `-lopus` (honouring `OPUS_LIB_DIR`/`OPUS_LIB_STATIC`);
  there is no pkg-config probe. Linux works because libopus is on the default linker path. macOS and
  Windows have no system libopus, so those targets must enable the bundled build, which needs cmake
  (absent here): make `opus-bundled` the default on macOS and Windows in `pa-audio`'s manifest and
  have the macOS CI install cmake.
* **aws-lc-rs** builds here with gcc and no cmake. On Windows MSVC aws-lc-sys uses cmake and NASM
  (or its `prebuilt-nasm` objects); unverified, record in CI notes.
* `rustls-platform-verifier` caps `windows-sys` below 0.62, while wgpu/egui use 0.61 and tray-icon
  0.27 pulls 0.59: Cargo carries several `windows-sys` copies, harmless but visible in build time.
* Linux GPU: this host has RADV (Vulkan) and radeonsi (GL) only; no lavapipe (`vulkan-swrast`) ICD
  is installed, so headless wgpu snapshot tests need a software adapter on CI machines without a GPU.

## Not tested by the spikes

Live Matrix login/sync, a LiveKit room connect, a TLS handshake through the TOFU verifier, opening a
winit window or a wgpu surface, wry rendering, cpal capture/playback (devices were only listed),
GlobalShortcuts portal binding, sonora/libwebrtc echo-cancellation quality (the ERLE test of D20),
and everything on macOS and Windows.
