# pixel-webhost: what pa-arcade must know

`pixel-webhost --socket <name> --kind cabinet|iframe` hosts one thing and exits. The message
shapes are fixed by `ipc-fixtures/*.json` (both crates test them byte for byte). This file is the
part the fixtures cannot say: what the fields mean, in what order, and what the helper refuses.

## Starting it

- The host **listens** on the local socket, then spawns the helper; the helper **connects**. A
  `--socket` value with a `/` or `\` is a file path (`GenericFilePath`); anything else is a
  namespaced name (`GenericNamespaced`: an abstract socket on Linux). Frames are
  `[u32 LE length][JSON]`, at most 16 MiB; a frame that is not a message is skipped, a length over
  the cap ends the connection.
- Exit codes: 0 normal, 2 bad arguments, 3 the socket could not be reached, 4 no window or web view
  could be created (no display, no WebKitGTK; the helper says so with an `Error` then `Closed` first
  when it can; if the dynamic loader cannot find WebKitGTK the process never starts and the host
  sees only the exit status).
- The host closing its end of the socket makes the helper exit at once, without a word.

## Host -> helper

| message | meaning |
|---|---|
| `Launch {launch}` | The server's `arcadeLaunch` payload, verbatim. **Send it BEFORE `Open`** (it is held until the boot). One sent after the boot began is ignored: a game that started single-player cannot become a match. Fields read: `host` (bool), `alias`, `nodes`, `mode` (`dm`/anything else), `iceServers`; `cabinet` and `game` are ignored (the host handles `arcadeLobbyLeave` when it sees `Closed`). |
| `Open {kind, target, title}` | Once per helper. `kind` must equal `--kind` or the helper answers `Error` + `Closed` and exits. **cabinet**: `target` is a bare game id (a js-dos bundle named `<id>.jsdos`) **or the catalog entry as JSON** (`{"id","title","blurb","emulator","file","version","multiplayer","core"}`, what a host that has the catalog should send: the page needs `emulator`, `file`, `version`, `multiplayer`, `core` and `blurb`). `title` is the window title, at most 200 characters. **iframe**: `target` must be an `https://` URL (checked here too, whatever the host checked). The window appears at `Open`, before anything is fetched. |
| `Content {id, path, status, bodyB64, more?}` | The answer to a `ContentRequest`. `status` is passed to the page as the HTTP status; a status under 200 becomes 502. The content type is chosen from the extension of `path`. A body too big for one frame is sent as several `Content` frames with the same `id`: all but the last carry `more: true` (the field is absent when false), the helper concatenates the decoded bodies in order and answers the page once, with the `status` of the last frame. The total is capped at 256 MiB; a bad base64 piece makes the whole answer a 502. |
| `SaveSnapshotRequest {id}` | Answered with `SaveSnapshot {id, dataB64}`: the js-dos changes ZIP, or `dataB64: ""` when there is nothing (not booted yet, no changes, or over 4 MiB). |
| `Close` | Same as the user pressing Leave: the window hides at once, the changes are snapshotted, the emulator is stopped, then `Closed`. The helper leaves anyway 10 s after it was asked. |

## Helper -> host

| message | meaning |
|---|---|
| `Status {text}` | The cabinet's status line, as it changes (`… loading`, `… starting`, `● running`, `not installed`, `sign in required`, `server outdated`, `failed to load`). The error ones are the red ones. At most 256 characters. |
| `ContentRequest {id, path}` | The page wants bytes. `path` is relative and **verbatim** (percent-encoding and any `?v=` query kept; the helper refuses `..`, `%2e`, backslashes and anything over 1 KiB before it gets here). The host answers with a `Content` carrying the same `id`. Paths: `games/<encodeURIComponent(file)>[?v=<version>]` is the game file (`/arcade/content/<file>` on the server, with the bearer, which never leaves the host); `saves/<game id>` is the player's save row, **any non-2xx or an empty body means "no save"** (the host's save broker keeps its 8 s timeout and answers 404 then; the page itself gives up after 12 s). |
| `SaveSnapshot {id, dataB64}` | The answer to a request, or **`id: 0`: the closing snapshot**, unasked, sent after Leave/`Close` and before `Closed`. Never over 4 MiB (ARCADE-54), never empty. The host uploads it as `arcadeSavePut`. |
| `Closed` | Sent once, last. The window is gone and the process exits next. The host sends `arcadeLobbyLeave` for a launched match and restores the world keyboard on this, not before. |
| `Error {message}` | Something the user should be told (`only https pages can be opened`, `no display is available for the web helper`, `cannot create the web view: …`). Usually followed by `Closed`. |

## What the helper serves its page (custom protocol `pixel://localhost/`, `http://pixel.localhost/` on Windows)

Compiled in: the two pages, `core.js`, `boot.js`, the stylesheets, FS Pixel Sans and the vendored
js-dos 8.4.0 (`/jsdos/…`, equal to `client/public/jsdos`, a test compares them). `/content/<path>`
and `/rom/<file>` (EmulatorJS needs a URL ending in the file name; it asks the host for
`games/<file>`; a `HEAD` of it is the page's status probe and its body is kept for the next `GET`, so the host sees ONE `ContentRequest` per launch) are questions for the host. `/emulatorjs/<path>` is read from the directory in
`PIXEL_WEBHOST_EMULATORJS`, else `resources/emulatorjs` beside the executable (the engine is
downloaded by `scripts/vendor-emulatorjs.mjs`, never committed); where it is missing the cabinet
says `failed to load` and why, instead of waiting forever.
Everything else is a 404. Only GET is answered.

The webview has no profile (`incognito`): nothing outlives the process, so there is no local bundle
cache and no local save, the server row being the only save source. Dev tools are off, new windows
are denied, and the page cannot be navigated away from `pixel://`.

## Not verified here (needs a window; CI under `weston --backend=headless`)

Everything in `host.rs` and the page inside a real WebKitGTK/WKWebView: that js-dos boots a
`.jsdos`, that WebKit grants pointer lock for mouselook and what Esc then does (arcade.md I1), that
WebRTC data channels work for IPX (the helper switches `enable-webrtc` on, Linux only), that the
changes ZIP comes back from `persist(true)`, and the iframe window. See `README.md`.
