# pa-webhost

The `pixel-webhost` helper: arcade cabinets (js-dos 8.4.0, EmulatorJS) and https iframe pages in a
wry web view, in a process of their own. Not a member of the `native/` workspace (own `Cargo.lock`,
tao pinned to 0.38.0: see ARCHITECTURE.md A2).

```
cargo build  --manifest-path native/crates/pa-webhost/Cargo.toml
cargo test   --manifest-path native/crates/pa-webhost/Cargo.toml     # also runs the Node tests
native/tools/gen-webhost.sh                                          # re-record fixtures/page.json
```

| path | what |
|---|---|
| `src/ipc.rs`, `ipc-fixtures/` | the wire contract with pa-arcade (copy of its `ipc` module; fixtures pin both) |
| `PROTOCOL.md` | what the messages mean, ordering, paths, limits: read before touching pa-arcade's side |
| `src/session.rs` | every decision (what an `Open` may be, what waits for the page, when to hide and say `Closed`), testable without a window |
| `src/assets.rs` | what the custom protocol serves and refuses |
| `src/host.rs` | the process: socket, window, web view (needs a display; not exercised here) |
| `page/core.js` | the cabinet logic, a port of `ArcadeUI.ts`, `zip.ts`, `jsdos.ts`, `emulatorjs.ts`; no DOM |
| `page/boot.js` | binds `core.js` to the DOM, js-dos, EmulatorJS and Rust; the iframe window |
| `page/test/` | `world.mjs` (fake js-dos, HumbleNet, clock; the scenarios), `page.test.mjs`, `boot.test.mjs` |
| `fixtures/page.json` | the trace of every scenario as recorded from the REAL `ArcadeUI.ts` by `native/tools/gen-webhost.mts`, plus `zip.ts` output and the DOOM cfg scancodes |
| `vendor/jsdos/` | js-dos 8.4.0, a byte copy of `client/public/jsdos` (a test compares) |

Feature IDs: ARCADE-13/14 (overlay, fullscreen) `page/cabinet.*`, `boot.js`, `session.rs`; 21/22/23
(boot options, overlay order, NET.BAT) `core.js` `open`; 24 status; 25 mouse capture (js-dos's own,
`mouseCapture: true`); 26/27 EmulatorJS; 39/40/41/44/45 networked boot, alias poll, teardown;
58 scancode table and key policy; UI-38 iframe window.
