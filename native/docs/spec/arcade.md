# Arcade — compatibility spec for the native client

Status: spec, written 2026-11-26 from the TypeScript sources. Nothing here has been implemented.
Completeness review 2026-11-26: corrected 3.1 (CORS, measured), 6.7 (`started`), 7 (version strings),
8 (fixture content); added ARCADE-50..60. Items marked "measured" were checked against an isolated
server (port 2719, `ARCADE_CONTENT_DIR` holding `keen.jsdos` + a two-entry `catalog.json`, headless
Colyseus clients); everything else is read from code.
Line references are `path:line` against the tree at commit `e830e13b`. "UNVERIFIED" marks a claim
that was read from minified third-party code or inferred, and that a fixture (section 8) must settle.

Sources read: `client/src/arcade/{ArcadeUI,emulatorjs,jsdos,zip}.ts`, `shared/src/arcade/games.ts`,
`scripts/vendor-emulatorjs.mjs`, `scripts/build-shareware-bundles.mjs`, `server/src/arcade*.ts`,
the arcade routes in `server/src/index.ts` and `adminApi.ts`, the gate in `server/src/auth.ts`,
the wiring in `client/src/scenes/OfficeScene.ts` and `server/src/rooms/SimRoom.ts`, and (for the
two things the repo does not spell out) the vendored `client/public/jsdos/` build.

---------------------------------------------------------------------------------------------------

## 1. Purpose and boundaries

The Arcade is an in-world game cabinet. A furniture piece carrying the tile action `arcade` opens a
game picker; the player picks a title from a server-provided catalog; the title runs inside the
client in an emulator. Two emulator families exist: **js-dos** (DOSBox compiled to WASM) for DOS
games, and **EmulatorJS** (libretro cores compiled to WASM) for NES and arcade (FBNeo) ROMs. DOS
titles can have per-account server-stored savegames and an IPX multiplayer mode brokered by the
zone room. Everything else about a game (its code, ROM, sound, input handling) lives in the
emulator, not in this code.

What a native client must provide, in one list:

1. The world-side trigger: tile action `arcade` -> `actionReady` message -> open the picker (ARCADE-01, 02).
2. Catalog and per-cabinet allow-list retrieval and filtering (ARCADE-03..07).
3. The picker, lobby and cabinet UI behaviour (ARCADE-08..16, 32..38).
4. Authenticated download of game files from the server (ARCADE-17..20).
5. A DOSBox-compatible DOS runtime that boots a `.jsdos` bundle, accepts overlay files, exposes a
   "changed files" snapshot, and speaks IPX (ARCADE-21..25, 40..45).
6. A libretro host for the `nes` and `arcade` systems (ARCADE-26, 27).
7. The savegame protocol, byte-compatible with the web client (ARCADE-28..31).
8. The lobby protocol and the match launch sequence (ARCADE-32..39, 56, 57).
9. The click that starts it all and the dialog/input rules around the cabinet (ARCADE-50..53, 58).
10. The failure and lifetime rules the oracle has but never states: save size, reloads, download
    cancellation, hidden windows (ARCADE-54, 55, 59, 60).

In scope: all client behaviour above, and the server contract it depends on (section 3).
Out of scope, and why:

* The admin curation UI (`/admin/arcade/*`, admin panel) is part of the admin panel spec, not of the
  cabinet. The routes are listed in 3.1 because they decide what `allowed-games` answers.
* The js-dos and EmulatorJS internals. They are third-party and minified; this spec states the
  *interface the client uses* and the *observable results*, and leaves the emulator choice to the
  implementer, with two compatibility constraints that are NOT free choices (savegame format,
  multiplayer wire) called out in section 7 and recorded in `OPEN.md` terms there.
* Building game content (`scripts/build-shareware-bundles.mjs`) is operator tooling. Its *output*
  (bundle layout, `catalog.json`) is a contract the client consumes and is described in 3.7.
* The server is fixed. No server change is proposed anywhere here.

---------------------------------------------------------------------------------------------------

## 2. Feature inventory

IDs are stable. "Wire" = visible on the network; "UI" = user-visible only.

### World trigger and input capture
* **ARCADE-01** (wire) A tile action `{kind:'arcade'}` on furniture is activated by walking the avatar to it; on arrival the server sends that one client `m {type:'actionReady', kind:'arcade', col, row}`; the client opens the cabinet menu for cabinet key `"col,row"` in the current zone.
* **ARCADE-02** (UI) While the arcade is open the world must not receive keyboard input (Phaser keyboard disabled, chat gives up its keys); input is restored when the menu is cancelled or the cabinet closes. Re-entry while the cabinet overlay is open is ignored.

### Catalog and picker
* **ARCADE-03** (wire) Fetch the catalog from `GET /arcade/catalog` (public, no auth), `cache: no-store`, parse with the shared validator, cache the result for the life of the process. A failure is cached as the empty list (see ARCADE-47).
* **ARCADE-04** (wire) Fetch the cabinet's allow-list from `GET /arcade/allowed-games?zone=<zone>&cabinet=<col,row>` on every menu open (never cached). Any failure means "no restriction".
* **ARCADE-05** (UI) The picker shows catalog games, in catalog order, restricted to the allow-list when one was obtained.
* **ARCADE-06** (UI) Two empty states with fixed wording: no games at all, and games exist but none are enabled for this cabinet.
* **ARCADE-07** (UI) Each picker row shows title (bold), blurb, and ` · up to <maxPlayers>P` when the game is multiplayer; a row can carry up to two extra buttons.
* **ARCADE-08** (UI) Choosing a row closes the picker and boots the game single-player.
* **ARCADE-09** (UI) A multiplayer button (people emoji) appears on a row only if the game is multiplayer AND the room transport is wired AND a cabinet key is known; it opens the lobby instead of booting.
* **ARCADE-10** (UI+wire) A delete-save button appears on every row when savegame hooks are wired; it needs two clicks within 2.5 s and then sends `arcadeSaveReset`.
* **ARCADE-11** (UI) Dismissing the picker without choosing calls the close callback (input restored); choosing does not.
* **ARCADE-12** (UI) Re-entrancy: the menu refuses to open if the cabinet or any modal dialog is already open, and re-checks both after its network awaits.

### Cabinet overlay
* **ARCADE-13** (UI) The cabinet overlay: header (title, subtitle, status text), emulator stage with a message layer, bottom bar (hint, Fullscreen, Leave). Exact strings in 3.8.
* **ARCADE-14** (UI) Fullscreen toggle: the overlay (not the window chrome) goes fullscreen and back; closing the cabinet leaves fullscreen.
* **ARCADE-15** (UI) Leave closes the cabinet: hides it immediately, snapshots+uploads the save, stops the emulator, tears down multiplayer, calls the close callback.
* **ARCADE-16** (UI) `open()` while a launch is in progress is ignored.

### Content download and validation
* **ARCADE-17** (wire) Game file URL: `/arcade/content/<encodeURIComponent(file)>` plus `?v=<encodeURIComponent(version)>` when the catalog entry has a version; root-relative URLs resolve against the connected server origin.
* **ARCADE-18** (wire) Authenticated fetch: the content route is login-gated. Desktop sends `Authorization: Bearer <token>` and downloads the whole file; the browser relies on the session cookie. A native client uses the bearer.
* **ARCADE-19** (UI) js-dos files must begin with the ZIP magic `0x50 0x4B` ("PK"); anything else is refused with a specific message and never handed to the emulator.
* **ARCADE-20** (UI) Distinct failure messages for: 401 (sign in required), not-ok/network (not installed), non-bundle 200 (server outdated), engine exception (failed to load). Table in 3.8.

### DOS runtime (js-dos)
* **ARCADE-21** (UI) Boot a `.jsdos` bundle with a fixed option set (3.4), autostart, kiosk (no emulator chrome), mouse capture on.
* **ARCADE-22** (UI) Filesystem overlay order at boot: caller seeds, then the saved changes bundle (if any), then a generated `NET.BAT` as a stored ZIP. Later layers overwrite earlier ones; all overwrite the bundle.
* **ARCADE-23** (UI) `NET.BAT` is always re-asserted last for multiplayer-capable games: `@echo off\r\nDOOM.EXE\r\n` for single player, or the IPXSETUP command for a match.
* **ARCADE-24** (UI) Emulator lifecycle events drive the status text: `emu-ready` -> "… starting", `ci-ready` -> "● running" + message layer hidden + the command interface retained for saving.
* **ARCADE-25** (UI) Mouse capture: pointer lock for mouselook; Esc releases it; the bar hint says so.

### Console/arcade runtime (EmulatorJS)
* **ARCADE-26** (UI) For `emulator:"emulatorjs"` games: boot the ROM in the libretro core named by `core` (default `nes`), no savegame/IPX plumbing, status "● running" on the core's start callback.
* **ARCADE-27** (UI) The vendored core set is `fceumm` (nes) and `fbneo` (arcade) by default; other systems need other cores (operator choice at vendoring time). Cores are loaded lazily, only when such a game is played.

### Savegames
* **ARCADE-28** (wire) Load: `arcadeSaveGet {game}` -> `arcadeSaveData {game, data|null}`; 8 s client timeout resolves to "no save"; a newer load for the same game supersedes an older one.
* **ARCADE-29** (wire) Save: on cabinet close, for js-dos games only, upload the "changed files" snapshot via `arcadeSavePut {game, data}` (fire-and-forget); an empty snapshot is not sent.
* **ARCADE-30** (wire) Reset: `arcadeSaveReset {game}`; the server deletes the row.
* **ARCADE-31** (wire) Server rules: save is keyed by authenticated (userId, game); game must be in the catalog; unknown game, anonymous user, empty or over 4 MiB payload are silently ignored.

### Multiplayer lobby and match
* **ARCADE-32** (wire) Open lobby: client sends `arcadeLobbyJoin {game, cabinet}`, shows "Connecting to the lobby…" until the first `arcadeLobby` message.
* **ARCADE-33** (wire) Server brokers one match per cabinet per room instance; first joiner is host; match has game id, mode (`dm` default, or `coop`), alias, members, max, started.
* **ARCADE-34** (UI) Lobby view: member list with count, host's mode toggle (Deathmatch / Co-op) and Start button; non-hosts see the mode as text and wait.
* **ARCADE-35** (wire) Busy notice: joining a cabinet whose match is running or is for another game yields `arcadeLobby {busy:true, reason}` and a notice with a Close button.
* **ARCADE-36** (wire) Closed notice: `arcadeLobby {closed:true}` (host left before start) closes the lobby dialog.
* **ARCADE-37** (wire) Leave: closing the lobby dialog before launch sends `arcadeLobbyLeave {cabinet}`; closing a launched match's cabinet sends it too; a disconnect removes the player from the first match (in creation order) that lists the session (see ARCADE-56 for why "first" matters).
* **ARCADE-38** (wire) Start (host only, >= 2 members): server marks the match started and sends each member `arcadeLaunch {cabinet, game, alias, nodes, mode, host, iceServers}`.
* **ARCADE-39** (UI+net) On `arcadeLaunch` the client boots the game networked: host starts an IPX server, joiners connect to the alias, NET.BAT runs `IPXSETUP -nodes <n> [-deathmatch]`, ICE servers are handed to the emulator's WebRTC layer if non-empty.
* **ARCADE-40** (net) The host must advertise the alias itself, after the emulator's network layer comes up: poll first after 200 ms, then every 100 ms, up to 600 attempts (~60 s), then give up with a warning.
* **ARCADE-41** (net) On cabinet close the match's network layer is torn down: host unregisters the alias; the net is shut down and the global handle dropped, so the next match builds a fresh one.

### Server-provided data (consumed, not produced, by the client)
* **ARCADE-42** (wire) TURN/STUN: the server mints an ICE list per match (3.3). The client forwards it verbatim.
* **ARCADE-43** (wire) Per-cabinet allow-list resolution rules (override -> global default -> every catalog game; stale ids dropped).
* **ARCADE-44** (net) Rendezvous is by alias through the emulator's signaling broker (default `https://net.dos.zone`, token `js-dos`, secret `fallback`), not through the Pixel server.
* **ARCADE-45** (net) Joiners resolve the alias by polling the broker until the host has registered; the host must not itself set a connect address.

### Error handling (cross-cutting)
* **ARCADE-46** (UI) Closing during any async step aborts the boot at the next checkpoint (every await is followed by an "is it still open" test).
* **ARCADE-47** (UI) Catalog failure is cached as empty for the process lifetime (quirk, see 6.1).
* **ARCADE-48** (UI) A failed save never blocks teardown; a failed save load boots without a save.
* **ARCADE-49** (UI) Escaping: titles, blurbs and member names are HTML-escaped before display (a native UI must simply render them as plain text, never interpret markup).

### Added by the completeness review (2026-11-26)
* **ARCADE-50** (wire) The trigger before ARCADE-01: a click on furniture whose effective action is `arcade` (an `isClickAction` kind, `shared/src/office/types.ts`) sends `actionApproach {col, row}` with the furniture's ANCHOR tile (`f.col, f.row`, `OfficeScene.ts:1549, 2291`). The server walks the avatar to a computed approach tile; if it cannot, it answers `m {type:'system', text:"Can't reach that — walk up to it first."}` (`SimRoom.ts:1320-1328`) and no `actionReady` follows. The `col,row` in `actionReady` and therefore the cabinet key are that anchor, which is also the key `/arcade/allowed-games` and the admin overrides use. The walking itself belongs to the scene spec; the arcade only consumes `actionReady`.
* **ARCADE-51** (UI) The picker, the lobby and the busy notice are standard house modal dialogs (`openPaDialog`, `buttons: []`): each gets an automatic `Cancel` button bottom-right and a `✕` in the header (tooltip `Cancel (Esc)`); Esc and a click on the backdrop dismiss too. Every one of those paths runs the dialog's close callback exactly once. Only one modal exists at a time: opening ANY other modal (a portal picker, a TV dialog, …) closes the picker or lobby through the same close path, which for the lobby means `arcadeLobbyLeave` is sent and the world keyboard restored. Dismissing the busy notice also runs the lobby close path, so the client sends `arcadeLobbyLeave {cabinet}` for a match it never joined; the server ignores it (non-member). A native client may skip that no-op Leave.
* **ARCADE-52** (UI) World-keyboard restoration, where the oracle is wrong. `openArcade` disables the world keyboard BEFORE `openMenu`'s guards (`OfficeScene.ts:1715-1725`), and three paths then never call the restoring callback: (a) `openMenu` returns at guard 1 or guard 2 because a dialog is open (an `actionReady` that arrives while any modal is up); (b) `arcadeLobby {closed:true}` sets `lobby = null` before `closePaDialog()`, so the dialog's close callback sees no lobby and skips `onClose` (every non-host member of a dissolved lobby); (c) a pick whose `open()` is swallowed by the `opening` flag (ARCADE-59). In the oracle the world keyboard then stays dead until some later arcade session ends. The native client must restore input on all three paths. Deliberate deviation: parity tests must not assert the dead keyboard.
* **ARCADE-53** (UI) What the cabinet does and does not block. Keyboard: Phaser keyboard disabled, every bare-key world hotkey refused while `isOpen` (`OfficeScene.ts:2396`), chat refuses focus while `isOpen` (`canFocus`, `:5641`). Pointer: NOTHING. The overlay has no backdrop and only covers `min(94vw,64rem) x min(90vh,44rem)`; a click on the visible world around it is a normal world click (it can walk the avatar away while the game runs; the game keeps running and the server does not care). The HUD outside the overlay (zone menu etc.) stays usable, with the ARCADE-55 consequence. A native client reproduces "world stays visible and clickable around the cabinet" unless the owner decides otherwise; record such a decision in OPEN.md.
* **ARCADE-54** (wire) Save size, end to end. The server drops a save over `ARCADE_SAVE_MAX_BYTES = 4*1024*1024` silently (ARCADE-31). A message larger than the WebSocket `maxPayload` (`MAX_WS_PAYLOAD_BYTES` = 12 MiB, `index.ts:433`) is not dropped but closes the socket, which the client treats as a lost connection (`handleDisconnect`, then a full reload; ARCADE-55). The web client sends whatever `persist(true)` returned, unchecked. The native client must not send a save over 4 MiB (it can never be stored, and over 12 MiB it costs the player the session); log it locally instead. No observable parity difference below 4 MiB.
* **ARCADE-55** (UI) The running game does not survive the app. A zone switch (`goToZone` writes the URL and calls `reloadApp()`), a dropped connection (auto-reconnect reloads), an update, or quitting the app discards the emulator without `persist` (no save uploaded) and without `arcadeLobbyLeave` (the server's `onLeave` removes the session from its first match, ARCADE-37). Only `Leave` (`close()`) saves. The native client must at least match this; it SHOULD persist and upload on an orderly zone switch or quit while the socket is still up (an improvement, not a parity item: the server accepts a `arcadeSavePut` at any time).
* **ARCADE-56** (wire) Leave is per SESSION, not per cabinet (measured). `arcadeLobbyLeave {cabinet}` only checks that the sender is a member of THAT cabinet's match, then calls `leave(sessionId)`, which removes the session from the first match in the room's `Map` (creation order) that contains it. Measured: client D hosting `1,1` (with E) and also `2,2`, sending Leave for `2,2`, dissolved `1,1` (`{cabinet:'1,1',closed:true}` to D and E) and left D in `2,2`. The web UI cannot be in two lobbies at once (one modal, ARCADE-51), so the rule for the native client is: be a member of at most one match; send Leave for the current one before any Join at another cabinet.
* **ARCADE-57** (wire) `started:true` is reachable (measured). A Join from a session that is ALREADY a member of a started match skips the busy branch and re-runs `sendLobby` to every member with `started:true` (and the current members/mode). Launched clients have `lobby = null` and ignore it. Native: ignore every `arcadeLobby` whose cabinet is not the open lobby's, exactly like the oracle; never render a lobby for a started match.
* **ARCADE-58** (input) Physical keys reach DOS as set-1 scancodes (`usescancodes=true`), and the shipped DOOM-family bundles depend on it: their `DEFAULT.CFG` (`assets/cfg/doom-default.cfg`) binds by scancode `key_up 17` (W), `key_down 31` (S), `key_strafeleft 30` (A), `key_straferight 32` (D), `key_fire 29` (left Ctrl), `key_use 57` (Space), `key_strafe 56` (left Alt), `key_speed 54` (right Shift), `key_right 77` / `key_left 75` (arrows, extended), `use_mouse 1` with `mouseb_fire 0`, `mouseb_strafe 1`, `mouseb_forward 2`. So with the cabinet focused the native client must hand Ctrl, Alt, Shift and Space to the emulator untouched on every OS: no Alt menu activation (Windows), no app shortcuts on Ctrl+W/Ctrl+Q while a game has focus, and a stated policy for Cmd on macOS (recommended: Cmd+Q / Cmd+Tab stay with the OS, Cmd never reaches DOS). Conformance: pressing physical W on a QWERTZ, AZERTY and QWERTY layout yields scancode `0x11` in all three.
* **ARCADE-59** (UI) Concurrency the oracle gets wrong, and what native does instead. (a) `close()` during the download/save-load/engine-load phase does not abort anything: the desktop `fetch` continues to completion and `opening` stays `true` until that await returns, so a `Leave` followed quickly by a pick from a reopened picker makes the second `open()` return silently (no overlay, keyboard left disabled, ARCADE-52c). Native: abort the download on Leave and accept the new open. (b) Reopening the SAME game right after Leave races the save: the new boot's `arcadeSaveGet` can be answered before the previous `persist` finished and its `arcadeSavePut` was sent, restoring the older save. Native: send the pending `arcadeSavePut` (or decide it is empty) before issuing the next `arcadeSaveGet` for that game; messages on one socket are ordered, so that is sufficient.
* **ARCADE-60** (UI) Hidden or minimised window with a game running. Not specified by Pixel code; Electron's default background throttling applies to the page, and js-dos runs its emulator in a Worker with Web Audio, so a hidden Electron window most likely keeps emulating and playing sound (UNVERIFIED, fixture W1). Native rule: in a multiplayer match the emulator must keep running while hidden (IPXSETUP DOOM is lockstep, so one paused node stalls every player); in single player the client may pause emulation and audio while hidden, and if it does that is a deliberate, recorded deviation.

---------------------------------------------------------------------------------------------------

## 3. Contracts

### 3.1 HTTP routes

All paths are relative to the server HTTP origin. The gate is `server/src/auth.ts:644-680`: a GET
is allowed anonymously only if `isPublicGet(path)` is true; otherwise it needs a valid cookie
session or `Authorization: Bearer <session token>`. A refused GET answers `401` with JSON
`{"error":"unauthorized"}` unless the request's `Accept` contains `text/html`, in which case it
answers `200` with the login page HTML (`auth.ts:668-677`). A native client must therefore NOT send
`Accept: text/html` on content requests, and must treat a 200 whose body is not a bundle as an error
(ARCADE-19).

| Route | Method | Auth | Answer |
|---|---|---|---|
| `/arcade/catalog` | GET | none (registered before the gate, `index.ts:252`) | `200 {"games": ArcadeGame[]}`; `{"games":[]}` when no content dir or no `catalog.json` |
| `/arcade/allowed-games?zone=<id>&cabinet=<col,row>` | GET | none (`index.ts:258-263`) | `200 {"gameIds": string[]}` |
| `/arcade/content/<file>[?v=<ver>]` | GET (and HEAD, ranged GET) | session or bearer (`auth.ts:629`, `index.ts:346-348`) | `express.static` of `ARCADE_CONTENT_DIR`: `200`/`206` with `Accept-Ranges: bytes`, `ETag`, `Last-Modified`, `Cache-Control: public, max-age=0` (measured: full GET 200 with 317 647 bytes for keen, `Range: bytes=0-1` 206 with `50 4B`); a missing file falls through to the next handler (measured: `404` with an HTML body); no session/bearer: `401 {"error":"unauthorized"}` (measured) |
| `/arcade/catalog` JSON detail | | | measured: `version` is absent (not `null`) when the entry has none; `multiplayer` and `maxPlayers` are always present because the server serves the PARSED catalog |
| `/admin/arcade/default-games` | GET, PUT | global admin | out of scope here (adminApi.ts:372-383) |
| `/admin/zone/:id/arcade-cabinets`, `/admin/zone/:id/arcade-cabinet` | GET, PUT | global admin | out of scope (adminApi.ts:410-440) |

Details that matter:

* `allowed-games`: `zone` is any string, `cabinet` must match `^\d+,\d+$` (`index.ts:261`), else the
  override is `null` and the answer is the global default (measured: `cabinet=-3,4` answers the same
  list as a cabinet with no override). Like the catalog it is registered before the login gate and
  needs no credentials; the web/desktop client fetches both with a plain `fetch` (no bearer, no cookie
  on desktop). Answer = `resolveAllowedGames(override)`
  (`arcadeDefaults.ts:28-32`): `override ?? globalDefault ?? every catalog id`, then filtered to ids
  that still exist in the catalog, preserving the list's own order (NOT catalog order; the client
  re-orders, see ARCADE-05). Global default is `settings` key `arcadeDefaultGames`
  (`arcadeDefaults.ts:11`); override is table `arcade_cabinet_games(zone_id, cabinet_key, game_ids JSON)`
  (`zoneStore.ts:61`).
* A missing file on `/arcade/content/<file>` falls through the middleware chain (the client build is
  mounted after it, `index.ts:390`). On this checkout it measured `404` with an HTML body; a deployment
  with a different fallback, or a stale/misrouted proxy, can answer `200` with HTML. Either way this
  is why the ZIP magic check exists (`ArcadeUI.ts:554-557`). A native client must apply the same check
  for jsdos files; for ROMs there is no content check beyond status.
* Content CORS (CORRECTED, measured): the server runs the open `cors()` middleware on every response
  (`index.ts:222`), so every `/arcade/*` answer carries `Access-Control-Allow-Origin: *`, and the
  Colyseus listener answers every preflight itself with the request's Origin echoed and
  `Access-Control-Allow-Headers: Origin, X-Requested-With, Content-Type, Accept, Authorization, x-pixel-sheet, x-pixel-tv`
  (measured: `OPTIONS /arcade/content/keen.jsdos` from `Origin: app://pixel` -> 204). No
  `Access-Control-Allow-Credentials` is sent, which is harmless because the desktop path uses a bearer.
  So the Electron renderer's cross-origin catalog, allow-list and bearer content fetches all work, and
  Electron IS a valid oracle for the catalog path. (An earlier draft of this spec claimed the opposite
  from `DESKTOP_CORS_PATHS` alone; that set only adds origin echo for its own paths.) A native client
  has no CORS either way.
* The `?v=` value is a cache-buster only. The server ignores it.
* Request header the client sends on the browser probe: `Range: bytes=0-1`, `cache: 'no-store'`
  (`ArcadeUI.ts:557`). On the desktop path: `Authorization: Bearer <token>` (when a token exists),
  `cache: 'no-store'` (`ArcadeUI.ts:536-539`).

### 3.2 Room messages (Colyseus, the zone `SimRoom`)

Binary values travel as Colyseus binary (msgpack `bin`). The savegame blob is one.

Client -> server (`SimRoom.ts:548-549` registers both groups; handlers are per room instance):

| type | payload | server rule |
|---|---|---|
| `arcadeSaveGet` | `{game:string}` | ignored if `game` not in catalog; else replies `arcadeSaveData` (`arcadeSaveRoom.ts:23-28`) |
| `arcadeSavePut` | `{game:string, data:bin}` | ignored if game not in catalog, if `data` is not a Uint8Array/ArrayBufferView, if empty, if `> 4*1024*1024` bytes, or if userId is empty (`arcadeSaveRoom.ts:29-36`, `arcadeSaveStore.ts:18,28-31`) |
| `arcadeSaveReset` | `{game:string}` | ignored if game not in catalog; else deletes the row (`arcadeSaveRoom.ts:37-39`) |
| `arcadeLobbyJoin` | `{game:string, cabinet:string}` | see 3.3; silently dropped if game unknown, not `multiplayer`, or cabinet malformed |
| `arcadeLobbyLeave` | `{cabinet:string}` | acts only if the sender is a member of that cabinet's match |
| `arcadeLobbyMode` | `{cabinet:string, mode:string}` | host only, before start; `mode === 'coop' ? 'coop' : 'dm'` |
| `arcadeLobbyStart` | `{cabinet:string}` | host only, not started, `members.length >= 2` |

Cabinet key validator (lobby): `^-?\d+,-?\d+$` (`arcadeLobby.ts:44`). The allow-list route is
stricter (`^\d+,\d+$`, no minus). Cabinet keys are the anchor tile of the furniture, so they are
non-negative in practice.

Server -> client:

| type | payload |
|---|---|
| `arcadeSaveData` | `{game:string, data: bin \| null}` |
| `arcadeLobby` | state: `{cabinet, game, mode:'dm'\|'coop', members:string[], host:string, youAreHost:boolean, max:number, started:boolean}` |
| `arcadeLobby` | busy: `{cabinet, busy:true, reason:'running'\|'othergame', game}` |
| `arcadeLobby` | closed: `{cabinet, closed:true}` |
| `arcadeLaunch` | `{cabinet, game, alias:string, nodes:number, mode:'dm'\|'coop', host:boolean, iceServers: IceServer[]}` |
| `m` (the generic channel) | `{type:'actionReady', kind:'arcade', col, row}` (ARCADE-01; sent only to the arriving client, `SimRoom.ts:2334-2340`) |

`arcadeSaveData.data` when the server has bytes is a Uint8Array; the web client accepts
`Uint8Array | ArrayBuffer` and wraps with `new Uint8Array(data)` (`OfficeScene.ts:1998`). The
`arcadeSaveGet` reply is sent only for a known game; for an unknown game there is no reply (the
client times out after 8 s). Measured: `arcadeSaveGet {game:'nothere'}` -> nothing;
`arcadeSaveGet {game:'keen'}` on a fresh account -> `{game:'keen', data:null}`; after
`arcadeSavePut {game:'keen', data:Uint8Array[50 4B 01 02 03]}` the next get returns exactly those five
bytes, decoded by the SDK as a `Uint8Array`. The put has no acknowledgement of any kind.

All arcade messages except `actionReady` are their own Colyseus message types (`arcadeLobby`,
`arcadeLaunch`, `arcadeSaveData`), NOT entries on the generic `m` channel.

`members[]` are display names: `auth.username || auth.userId || 'Player'` (`arcadeLobby.ts:38-41`).
Message size ceiling is `MAX_WS_PAYLOAD_BYTES = 12 MiB` (`shared/src/protocol.ts:253`); the 4 MiB save
cap is below it.

### 3.3 Lobby state machine on the server (`arcadeLobby.ts`)

State per room instance: `Map<cabinet, Match>`; `Match = {game, cabinet, mode, alias, hostSession, members[{sessionId,name}], maxPlayers, started}`.

* **Join** (`:93-127`). Validate `getArcadeGame(game)` exists and `.multiplayer`, and cabinet shape.
  If a match exists, the sender is not already a member, and (`m.game !== game.id` or `m.started`):
  reply `{cabinet, busy:true, reason: started?'running':'othergame', game: m.game}` and stop. If no
  match: create `{game:id, mode:'dm', alias:'ar-'+12 lowercase hex chars (6 random bytes), hostSession:sender, members:[], maxPlayers: game.maxPlayers ?? 4, started:false}`. If sender is not a member: if
  `members.length >= maxPlayers` silently return (full), else append. Then `sendLobby` to every member.
  A join by an existing member just re-sends state.
* **sendLobby** (`:51-66`): per member, one `arcadeLobby` with `youAreHost` set for the host's own copy.
* **Leave** (`:75-91`, called from `arcadeLobbyLeave` and from `onLeave(sessionId)` on disconnect, `SimRoom.ts:764`): find the match containing the session. If `started`: remove the member; if the match is now empty delete it; NO message to anyone. Else if the sender is the host: dissolve (delete match, send each member `{cabinet, closed:true}`). Else remove and `sendLobby` to the rest.
* **Mode** (`:135-140`): host, not started -> set mode, `sendLobby`.
* **Start** (`:142-161`): host, not started, `>= 2` members -> `started = true`; `nodes = members.length`; one `arcadeIceServers()` call for the whole match; each member gets `arcadeLaunch` with its own `host` flag.
* A started match persists until all its members have left (it blocks new joiners with `busy/running`).
* `leave(sessionId)` acts on the FIRST match in `Map` insertion order whose members include the
  session, whatever cabinet the Leave message named (ARCADE-56, measured).
* A Join from an existing member of a started match re-broadcasts the state with `started:true` to
  every member (ARCADE-57, measured).
* Dissolve sends `{cabinet, closed:true}` to every member still listed, including the host who caused
  it when the cause was the host's own `arcadeLobbyLeave` (the host's client has already cleared its
  lobby and ignores it).
* Measured sequence for two clients A (first) and B at cabinet `3,4` of a multiplayer game: A gets
  state `{members:[a], youAreHost:true, mode:'dm', max:4, started:false}`; after B joins both get
  `members:[a,b]` (A `youAreHost:true`, B `false`); `arcadeLobbyMode coop` from A -> both get
  `mode:'coop'`; `arcadeLobbyStart` -> both get `arcadeLaunch {cabinet:'3,4', game, alias:'ar-4493030cdcfa', nodes:2, mode:'coop', host:<true for A only>, iceServers:[]}`;
  a third client C then gets `{cabinet:'3,4', busy:true, reason:'running', game}`; a Join for a game id
  not in the catalog, or for a non-multiplayer game, gets no reply at all. Member names are the
  account's `username`, which for an account created through `/desktop/token` is the lower-cased
  login id (`arcA` -> `arca`).
* There is no timeout, no cap on matches, and no per-message rate limit.
* The lobby checks neither that the cabinet exists in the zone's layout, nor that the sender stands at
  it, nor that the game is on that cabinet's allow-list; the content route does not check the
  allow-list either. Curation is enforced only by what the client's picker offers, so the native
  picker must apply ARCADE-04/05 itself; nothing on the server will catch a native client that does not.
* `max` is the catalog's `maxPlayers` unclamped; IPXSETUP accepts at most 4 nodes, so a catalog entry
  above 4 yields matches that cannot start their network. Operator error, not a client concern; the
  client passes `nodes` through unchanged.

ICE list (`arcadeTurn.ts:55-79`), type `IceServer = {urls: string|string[], username?, credential?}`:
STUN entry `{urls:[...]}` first (from `ARCADE_STUN_URLS`, else derived by rewriting each
`turn:`/`turns:` URL to `stun:` with the same host:port), then, only if both `ARCADE_TURN_URLS` and
`ARCADE_TURN_SECRET` are set, `{urls: turnUrls, username: String(floor(now/1000)+ttl), credential: base64(HMAC-SHA1(secret, username))}` with `ttl = Number(ARCADE_TURN_TTL) || 43200`. With nothing configured the list is `[]`.

### 3.4 DOS runtime option surface (the contract with the emulator)

From `ArcadeUI.ts:611-623` (js-dos v8 `Dos(element, options)`):

| option | value |
|---|---|
| `url` | the bundle URL (a blob URL of already-downloaded bytes on desktop) |
| `pathPrefix` | `/jsdos/emulators/` (the packaged WASM files) |
| `backend` | `'dosbox'` (not `dosboxX`) |
| `initFs` | array of ZIP byte arrays, in the order in ARCADE-22, or omitted when empty |
| `autoStart` | `true` |
| `kiosk` | `true` |
| `mouseCapture` | `true` |
| `startIpxServer` | `true` for the match host, else unset |
| `connectIpxAddress` | alias string for a joiner, else unset (host must NOT set it) |
| `net` | `{iceServers: () => IceServer[]}` only when the launch carried a non-empty list, else unset |
| `onEvent(event, ci?)` | see below |

Events consumed: `'emu-ready'` -> status "… starting"; `'ci-ready'` (with the command interface
`ci`) -> store `ci`, status "● running", hide the message layer. All other events are ignored.
The command interface is used for exactly one call: `ci.persist(true)` -> `Promise<Uint8Array|null>`,
the changes-only snapshot (ARCADE-29). `persist(true)` is implemented in the vendored build by
posting `wc-pack-fs-to-bundle {onlyChanges:true}` to the emulator worker and resolving with the
returned bundle bytes (`emulators.js`, `persist(e){const t=e??!0 … sendClientMessage("wc-pack-fs-to-bundle",{onlyChanges:t})`).
The js-dos "changes bundle" is a ZIP (the same container type `initFs` accepts and `.jsdos` uses);
the vendored `js-dos.js` itself relies on that, treating a `persist(true)` result whose first bytes are
not `50 4B` as "saved in the middle of a sockdrive write" (read from the minified save handler).
UNVERIFIED: which entries it contains (changed/new files only; whether deleted files and `.jsdos/*`
metadata appear). Fixture S2 in section 8 pins this.

`initFs` accepts only real ZIP byte arrays. The client's own writer, `storeZip` (`zip.ts`), emits a
STORED-only ZIP (3.5).

Other DOSBox facts that the *bundles* fix (so the runtime must honour `dosbox.conf` inside the bundle):
`machine=svga_s3`, `memsize=16`, `cpu core/cputype/cycles=auto`, mixer 44100 Hz blocksize 1024
prebuffer 20, `sbtype=sb16 irq=7 dma=1 hdma=5 oplmode=auto oplrate=44100`, `mpu401=intelligent`,
`pcspeaker=true`, `frameskip=0 aspect=false scaler=none`, `[sdl] autolock=true usescancodes=true`,
`[ipx] ipx=true`, and an autoexec `mount c .`, `c:`, then either the exe, or `NET.BAT` for net-capable
games (`build-shareware-bundles.mjs:143-165`). `usescancodes=true` means keyboard input is delivered
as physical scancodes, not as characters; layout independence is part of the contract.

### 3.5 Byte layouts

**Stored ZIP written by the client** (`zip.ts:31-100`, all little-endian). Per entry, a local header
then data, followed after all entries by the central directory and EOCD.

Local file header (30 bytes + name + data): `u32 0x04034B50`, `u16 20` (version needed), `u16 0` flags,
`u16 0` method (stored), `u16 0` time, `u16 0x0021` date, `u32 crc32(data)`, `u32 len` (compressed),
`u32 len` (uncompressed), `u16 nameLen`, `u16 0` extra, name (UTF-8), data.
Central header (46 bytes + name): `u32 0x02014B50`, `u16 20` made-by, `u16 20` needed, `u16 0` flags,
`u16 0` method, `u16 0` time, `u16 0x0021` date, `u32 crc`, `u32 len`, `u32 len`, `u16 nameLen`,
`u16 0` extra, `u16 0` comment, `u16 0` disk, `u16 0` internal, `u32 0` external, `u32 localOffset`, name.
EOCD (22 bytes): `u32 0x06054B50`, `u16 0`, `u16 0`, `u16 n`, `u16 n`, `u32 centralSize`,
`u32 centralOffset`, `u16 0`. CRC-32 is the standard reflected polynomial `0xEDB88320`, init and final
xor `0xFFFFFFFF`. The only entry the client ever writes is `NET.BAT` (ARCADE-22); the file is not
required to be byte-identical to be accepted, but reproducing it exactly makes it testable (fixture Z1).
Note the build script's `makeZip` (`build-shareware-bundles.mjs:168-194`) is a near-identical writer
with a different date word (`DD = ((1997-1980)<<9)|(1<<5)|1`) and made-by 20/20; it is operator
tooling, not client behaviour.

**NET.BAT contents** (CRLF, ASCII, trailing CRLF):
* Single player (multiplayer-capable game): `@echo off\r\nDOOM.EXE\r\n` (`ArcadeUI.ts:605`). Note the
  literal `DOOM.EXE` regardless of game id: the build packages every DOOM-family engine under that name.
* Match: `@echo off\r\nIPXSETUP -nodes <nodes>` + (`mode==='dm' ? ' -deathmatch' : ''`) + `\r\n`
  (`ArcadeUI.ts:381`). `mode` other than `'dm'` (incl. `'coop'`) adds no flag. `nodes = Number(m.nodes) || 2`.
* Games with `multiplayer:false` and no `opts.netBat`: no `NET.BAT` overlay at all.

### 3.6 Shared catalog schema (`shared/src/arcade/games.ts`)

`ArcadeGame = {id, title, blurb, emulator:'jsdos'|'emulatorjs', file, version?, multiplayer?, maxPlayers?, core?}`.
`parseArcadeCatalog(raw)` (`:41-67`), executed by BOTH server (reading `catalog.json`, then serving it)
and client (parsing the response): returns `[]` unless `raw` is an array; skips non-objects; `id` and
`file` must be strings, trimmed, non-empty; `emulator` must be one of the two literals; duplicates by
`id` are dropped keeping the first. Output record: `title` = `e.title` if a non-empty string else `id`;
`blurb` = string else `''`; `version` = string else `undefined`; `multiplayer = (e.multiplayer === true)`;
`maxPlayers = Number.isFinite(e.maxPlayers) ? max(1, floor(e.maxPlayers)) : 1`; `core` = string else
`undefined`. Note `title` and `blurb` are NOT trimmed, `file` IS. `Number.isFinite` on a non-number is
false, so a string `"4"` yields `1`.

A native port must reproduce this function exactly (golden fixture C1).

### 3.7 Content directory and bundle layout (consumed)

`ARCADE_CONTENT_DIR` (server env; dev fallback `<repo>/tmp/arcade-content`, `arcadeCatalog.ts:19-24`)
holds `catalog.json` plus the files. The server re-reads `catalog.json` whenever its mtime changes
(`arcadeCatalog.ts:30-48`); a parse error logs and yields `[]`.

`.jsdos` bundle = ZIP with the game files at the root (names upper-cased) plus
`.jsdos/dosbox.conf` and `.jsdos/jsdos.json` (`{"version":8}`) (`build-shareware-bundles.mjs:239-240,298-299`).
DOOM-family bundles additionally carry `NET.BAT` (single-player default), `DEFAULT.CFG` (WASD
bindings) and `IPXSETUP.EXE`. `version` in the catalog = first 10 hex chars of SHA-1 of the file.
Observed example in this checkout: `client/public/jsdos/bundles/keen.jsdos` (36 entries, ends with
the two `.jsdos/` entries).

ROMs for EmulatorJS are raw files in the content dir (`nova.nes`, and FBNeo romset zips named by
romset id: `phoenix.zip`, `arkgcbla.zip`, `pacman.zip`, `galagao.zip`, `tetris.zip`, `dkongj.zip`).
FBNeo keys the romset off the ZIP's file name, so the downloaded file name must be preserved when
handing it to the core (see 6.5). Systems used by the shipped catalog: `core: "nes"` and
`core: "arcade"`; the EmulatorJS system-name -> libretro-core mapping the vendor script documents is
nes->fceumm, snes->snes9x, gb->gambatte, arcade->fbneo, mame->mame2003_plus
(`vendor-emulatorjs.mjs:11-12`).

### 3.8 UI strings (exact)

Picker dialog title `🕹 Arcade`. Empty states: `No games are enabled for this cabinet.` (catalog
non-empty, allow-list empties it) and `No games are installed.` + line break + `Add content to the server's ARCADE_CONTENT_DIR (see docs/design.md).`
(catalog empty). Row subtitle: `<blurb>` then ` · up to <maxPlayers>P` iff multiplayer. Buttons: `👥`
(tooltip `Multiplayer — up to <maxPlayers> players`), `↺` (tooltip `Delete this game’s saved data`),
armed state `⚠` in `#f0a0a0`, done state `✓` in `#7fbf6a`.

Cabinet: title `🕹 <title>`, subtitle `· <blurb>`, hint `Mouse look · Esc releases the mouse`, buttons
`⛶ Fullscreen`, `Leave`. Status strings (right of header; red when error): `… loading`, `… starting`,
`● running`, `not installed`, `sign in required`, `server outdated`, `failed to load`. Message layer:
`Loading emulator…` initially; `“<title>” isn't installed on the server.`; `“<title>” needs you to be
signed in on this server.`; `“<title>” can't start: the server returned something that isn't a game
bundle.`; `Could not start the game.\n<error message>`.

Lobby: dialog title `👥 <title> — Multiplayer`; connecting `Connecting to the lobby…`; list header
`Players (<n>/<max>):` with `• <name>` lines or `—`; host sees `Deathmatch` and `Co-op` buttons (the
active one has a coloured border: dm `#e2585a`, coop `#6fae5c`); non-host sees `Mode: Deathmatch|Co-op — waiting for the host to start…`;
Start button `Start (<n>P)` enabled iff `n >= 2`, else `Waiting for players…` disabled; busy notices
`A match is already running at this cabinet.\nWait for it to finish, then try again.` and
`This cabinet is busy with another game.` with a full-width `Close` button.

Colours and CSS are the house UI tokens (AGENTS.md "UI"); the visual shell is covered by the UI spec,
not here. The cabinet window size is `min(94vw,64rem) x min(90vh,44rem)`, black stage, centered, z-index
above chat.

---------------------------------------------------------------------------------------------------

## 4. State machines and ordering rules

### 4.1 Opening a cabinet (client)

```
actionReady(arcade) -> openArcade
  if cabinet overlay open: return
  disable world keyboard
  openMenu:
    if overlay open or dialog open: return                       (guard 1)
    games = catalog()            -- GET /arcade/catalog, cached
    allowed = zone&&cabinet ? GET /arcade/allowed-games : null   -- uncached
    if dialog open or overlay open: return                       (guard 2, after the awaits)
    show picker  -- empty state if none
    choose row -> closePicker, launched=true, open(game)
    choose 👥  -> closePicker, launched=true, openLobby
    cancel     -> if !launched: onClose (restore keyboard)
```
Order: catalog first, THEN allow-list (sequential, not parallel). The allow-list is requested only if
both `zone` and `cabinet` are known. Intersection keeps catalog order and ignores allow-list order.
The keyboard is disabled BEFORE guard 1; both guard returns leave it disabled in the oracle
(ARCADE-52a; native restores it). There is no loading indicator between `actionReady` and the
picker: nothing is shown while the two GETs run.

### 4.2 `open(game, opts)` boot sequence (strict order)

1. If `opening`, return. Set `opening`, remember `game`, clear `ci`, remember `onClose`.
2. Set header texts, status `… loading` (not error), message `Loading emulator…`, show overlay. The overlay is visible BEFORE anything is fetched.
3. Build URL (ARCADE-17). If the overlay was closed meanwhile: abort.
4. Fetch/validate the file (desktop: whole file with bearer; browser: 2-byte ranged probe). Re-check overlay after each await. Failures stop here, leaving the overlay open with the error message and an error status; the user leaves with Leave.
5. If `emulator === 'emulatorjs'`: clear the stage, lazily load the EmulatorJS module, re-check, boot (ARCADE-26). END (no save, no initFs, no multiplayer).
6. DOS: scrub the emulator's own bundle cache of non-ZIP entries (ARCADE-19 b). Re-check.
7. Build `initFs`: caller seeds, then saved bytes via `loadSave(game.id)` if hooks exist and the result is non-empty (failure -> none), re-check after the await.
8. Compute `netBat = opts.netBat ?? (game.multiplayer ? single-player NET.BAT : null)`; if non-null append a stored ZIP with just that file LAST.
9. Load the js-dos engine (once per process), re-check, clear the stage, start the emulator with the 3.4 options.
10. If this launch is a match host (`registerAlias` present), start alias registration AFTER `this.dos` is assigned (the registration loop's liveness check compares against the instance).
11. `finally`: clear `opening`. (So `open()` can run again as soon as step 9 returns; it does not wait for the game to be running.)
12. Any thrown error in 4..10: status `failed to load` (error), message `Could not start the game.\n<message>`.

A match launch runs the same sequence, save load included: every member restores its own save and
may wait up to 8 s for it before booting, and the host only begins alias registration after its boot
(step 10). Joiners that boot first are covered by the broker polling (4.5).

Why NET.BAT goes last: a previous networked match's NET.BAT (IPXSETUP) is persisted into the save
(the save is "all changed files"), and then restored on the next single-player boot; re-asserting
NET.BAT after the restore is what keeps single-player single-player (`ArcadeUI.ts:601-606`).

### 4.3 Closing (`close()`), ordering

```
leave fullscreen if the overlay is fullscreen
snapshot refs: dos instance, ci, game, saveHooks; null the fields
if launched MP match: send arcadeLobbyLeave {cabinet: mpCabinet}; clear
teardownNet()                       -- unregister alias if host, shutdown net, drop global, clear alias/host
revoke any held blob URL
hide message layer, hide overlay    -- user sees it close immediately
(async) persistThenStop:            -- order is mandatory: persist needs the worker alive
    if ci && game && hooks: changes = ci.persist(true); if changes non-empty: hooks.save(game.id, changes)
    finally: instance.stop()        -- errors swallowed on both
call onClose()                      -- restores world keyboard; does not wait for the async tail
```
Consequences a port must keep: the overlay disappears and `onClose` fires before the save finishes;
a new `open()` can begin while the previous instance is still persisting/stopping; a save failure
never prevents `stop()`; closing a game that never reached `ci-ready` (so `ci` is null) saves nothing;
EmulatorJS games never save.

### 4.4 Save load ordering (client side, `OfficeScene.ts:1996-2027`)

`load(game)`: if a load for that game is pending, resolve it with `null` first (supersede); register a
resolver; arm an 8000 ms timer that resolves `null`; send `arcadeSaveGet {game}`. On `arcadeSaveData`
for that game, resolve with `new Uint8Array(data)` or `null` if `data` is null. The resolver clears its
timer and its map entry (only if it is still the registered one). The map is keyed by game id, so two
concurrent loads for different games do not interfere. The boot waits for this: **a missing reply costs
up to 8 s before the game starts without a save.**

### 4.5 Multiplayer launch ordering (client)

```
lobby open: lobby={game,cabinet,onClose}; send Join; render "Connecting…"
  arcadeLobby msgs: ignored unless lobby set AND msg.cabinet === lobby.cabinet
     closed -> lobby=null, close dialog
     busy   -> render busy notice
     else   -> render lobby
  arcadeLaunch: ignored unless lobby set AND cabinet matches
     take game/onClose from lobby; lobby=null            -- BEFORE closing the dialog, so the dialog's
     mpCabinet, mpAlias, mpHost = msg fields                onClose does NOT send Leave
     close dialog
     open(game, {startIpxServer:host, connectIpxAddress: host?undefined:alias,
                 registerAlias: host?alias:undefined, net: iceServers?.length ? {iceServers:()=>list} : undefined,
                 netBat, onClose})
```
Dialog close callback (every dismissal path, ARCADE-51): `if lobby != null { send arcadeLobbyLeave {cabinet}; cb = lobby.onClose; lobby = null; cb() }`.
So: dismissing the lobby or the busy notice sends Leave and restores input; the `closed` path and the
launch path clear `lobby` first and therefore send nothing and (closed path only) restore nothing
(ARCADE-52b).

Host start: `Start` sends `arcadeLobbyStart {cabinet}`; mode buttons send `arcadeLobbyMode {cabinet, mode}` where
`mode` is the button's `data-mode` (`dm` or `coop`). The lobby dialog's re-render replaces its whole
body on every `arcadeLobby` message.

Rendezvous (emulator-internal, ARCADE-44/45): host = IPX server, registers `alias` with the broker once
its net layer is up (client-driven, 4.6); joiner passes `connectIpxAddress=alias` and the emulator polls
the broker (`queryAliases`) until the alias resolves. The joiner may start before the host has
registered; that is expected and handled by the polling.

### 4.6 Host alias registration (`registerHostAlias`, `ArcadeUI.ts:409-431`)

Capture `staleNet = <current global net handle>` (the previous match's, possibly already stopped).
First poll after **200 ms**, then every **100 ms**, at most **600** further attempts (the counter is
`tries++ < 600`, so ~60.2 s total). On each poll: if the instance has changed (cabinet closed or
reopened) stop silently; else if a net handle exists, is not `staleNet`, has a non-zero `peerId` and a
`registerAlias` function, call `registerAlias(alias)` once and stop (log success or failure; a failure is
NOT retried). If the budget runs out, log `IPX net never came up`. Equivalent native requirement: "after
the emulator's network layer has a local peer id different from any previous match's, register the
alias exactly once".

### 4.7 Net teardown (`teardownNet`, `ArcadeUI.ts:438-455`)

If a net handle exists: if hosting and alias known, `unregisterAlias(alias)`; then `shutdown()`;
errors are logged, not thrown; the global handle is cleared. Alias and host flag are always cleared.
This runs on every `close()`, including single-player closes (then it is a no-op unless a stale handle
exists). Reason recorded by the code: without it the dead session lingers on the broker and every later
match hangs at "looking up address".

---------------------------------------------------------------------------------------------------

## 5. Persistent data

### 5.1 Server side (fixed, shown so the client's expectations are explicit)

* Table `arcade_saves(user_id TEXT REFERENCES users ON DELETE CASCADE, game TEXT, data BLOB NOT NULL, updated INTEGER NOT NULL, PRIMARY KEY(user_id, game))` (`schema/tables.ts:99-110`). One row per account per game; whole-blob replace on write (`ON CONFLICT … DO UPDATE`), `updated = Date.now()` ms. Saves follow the account across devices and across client kinds, so a native save and a web save of the same game are the same row. Size cap 4 MiB.
* Table `arcade_cabinet_games(zone_id, cabinet_key, game_ids JSON)` and settings key `arcadeDefaultGames` (admin-curated).
* `catalog.json` and content files under `ARCADE_CONTENT_DIR`.

### 5.2 Client side

The web client keeps nothing of its own persistent EXCEPT, implicitly, js-dos's OPFS bundle cache
(`jsdos/caches/bundles`, keyed by URL including `?v=`; replayed before any network fetch) and
EmulatorJS's own storage (disabled with `EJS_disableDatabases = true`). Everything else is memory:
catalog cache (process lifetime), pending-load map, the held blob URL.

Two js-dos stores the TypeScript never names, read from the vendored `js-dos.js` 8.4.0 (minified, so
treat the details as UNVERIFIED until fixture S4):
* **Bundle cache.** Every bundle js-dos fetches is written to OPFS `jsdos/caches/bundles/<key>`, where
  `key = url` minus a leading `http(s)://`, every char outside `[A-Za-z0-9._-]` replaced by `_`, cut to
  200 chars; it is read back before any network fetch. On the desktop path the URL is a fresh
  `blob:app://…/<uuid>` per launch, so it never hits and, as far as the code shows, adds one full
  bundle copy to OPFS per launch with nothing ever deleting it (`pruneCorruptBundleCache` removes only
  non-`PK` entries). Do not copy this; it is an Electron growth path worth confirming (S4) and noting
  in OPEN.md as an oracle defect, not a contract.
* **Local "changes".** Without an `fsChanges` option (Pixel passes none) js-dos looks for a local save
  at OPFS `jsdos/saves/<key(url + ".changes")>` at boot and layers it, and writes there from its own
  save action. In kiosk mode Pixel hides the UI that triggers that save, and on desktop the key is the
  per-launch blob URL, so in practice this store is empty and the server row is the only save source.
  The native client must have exactly one save source: the server row (plus the in-memory overlay
  layers of ARCADE-22). It must not invent a local per-bundle changes store.

A native client should:
* keep the catalog in memory only, same lifetime as the web client (but see 6.1 on the failure-cached quirk, which it should NOT copy);
* optionally keep a downloaded-bundle cache on disk keyed by `(server origin, file, version)`. Behaviour to preserve: a changed `version` must miss the cache; an entry whose first two bytes are not `PK` (for a jsdos game) must be discarded and re-fetched, never run. This is the native counterpart of `pruneCorruptBundleCache`.
* never persist savegames locally as the source of truth: the server row is the truth; a local copy, if any, is a cache and must lose to the server on load.
* not write emulator-internal persistent state for EmulatorJS games (no save RAM, no states): the web client has none (databases disabled), so persisting would be a feature the oracle does not have.

---------------------------------------------------------------------------------------------------

## 6. Edge cases and error handling the current client actually has

### 6.1 Catalog and allow-list
* **Failure is sticky.** `loadCatalog` stores `[]` on any exception, and also on a non-OK response (`body = null` -> `parseArcadeCatalog(undefined)` -> `[]`), and the cache test is `if (this.catalog)`, where `[]` is truthy. So one failed fetch (server down, 401, CORS, non-JSON) shows "No games are installed" for every later open until the process restarts; an operator adding content while the client runs is also invisible. This is almost certainly unintended. The native client should retry on the next menu open when the last attempt failed or returned an empty list. This is a deliberate improvement; do not count it as a parity item and do not let a parity test assert the sticky behaviour.
* A non-array body, `games` missing, or malformed entries degrade to fewer/no games, never to an error.
* Allow-list: non-OK, non-array `gameIds`, network error, or JSON error -> `null` -> show all. Non-string ids are dropped from the set. An empty array is a valid restriction (everything hidden, message "No games are enabled…").
* If `zone` or `cabinet` is missing from the open call, the allow-list is not requested at all.
* The catalog's title/blurb are admin input and were escaped for innerHTML; a native UI renders plain text.

### 6.2 Picker
* The delete button is two-step: first click arms (`⚠`, red) and starts a 2500 ms timer that disarms (`↺`); second click within the window cancels the timer, sends `arcadeSaveReset`, shows `✓` (and stays `✓`; there is no further reset of the icon). The click does not propagate to the row's start button.
* If the room transport is not wired (no save hooks / no lobby hooks), the corresponding buttons are simply absent; no error.
* The `↺` button is on EVERY row once hooks are wired, including EmulatorJS rows that can never have a save; clicking it twice still sends `arcadeSaveReset` (a no-op delete). The armed timer is per row and per picker instance; closing the picker while armed leaves a timer that fires on a detached button (harmless).
* The hooks are re-wired on every room connect (`wireArcade`, `OfficeScene.ts:873`); since a zone switch is a full reload (ARCADE-55), in practice they are wired once per process. The pending-load map is not cleared on a reconnect.
* A multiplayer game with `maxPlayers` 1 (the parse default when the catalog omits it) shows `up to 1P` and the lobby can never start (Start requires 2 members, join caps at `maxPlayers`). The shipped DOOM entries set 4.
* Picker row text is not truncated; long text wraps.

### 6.3 Content
* Desktop path: network error or non-OK -> `not installed` (or `sign in required` iff status is exactly 401); a body that is not a ZIP for a jsdos game -> same treatment (status chosen by 401 only, so a non-ZIP 200 shows `not installed`, NOT `server outdated`). The browser path differs: any non-OK probe -> `not installed` (even 401); non-ZIP 200 -> `server outdated`. A native client has one path and should use: 401 -> sign in required; other non-OK/network -> not installed; 2xx but not a ZIP (jsdos) -> server outdated. That last mapping is a DELIBERATE DEVIATION from the Electron oracle (which says `not installed` there); a parity test against Electron must expect the difference on exactly that case. If the desktop has no token at all, the oracle sends no `Authorization` header and lands on 401 -> `sign in required`; native does the same.
* The ROM path (emulatorjs) has no content check beyond HTTP status.
* The file name is percent-encoded as a single path segment; names with `/` therefore become `%2F` and will 404 on express.static. Do not "fix" by splitting.
* The error leaves the overlay open (status red). Nothing auto-closes. `Leave` closes it. `onClose` is only called from `close()` (or from the picker/lobby dismissal paths), so the world keyboard stays disabled until the player leaves.
* Memory: the desktop path holds the whole bundle (up to 13 MB for duke3d) in memory as a blob and revokes it on close.
* No progress is shown during the download: the message layer says `Loading emulator…` until the whole file is in (desktop) or js-dos shows whatever loading view it keeps under `kiosk` (browser; UNVERIFIED what that is). A native progress indication is allowed (UI only).
* Nothing aborts the download on Leave (no `AbortController`); see ARCADE-59 for the consequence and the native rule.

### 6.4 Emulator boot/stop
* `emu-ready` and `ci-ready` are the only events used. If `ci-ready` never fires the status stays `… starting`/`… loading` and the message layer stays visible; there is no timeout in the client.
* Closing while the engine script is still loading: the post-await `isOpen` check prevents booting. A close that arrives between `Dos(...)` returning and `ci-ready` leaves `ci` null, so no save is uploaded.
* `stop()` errors are swallowed. The js-dos net layer is NOT stopped by js-dos itself (see 4.7).
* js-dos asks for `autolock=true` in the bundle's own conf; the client also passes `mouseCapture:true`.
* The initial stage is cleared (`innerHTML=''`) before each boot because the previous game's canvas was only hidden.
* `close()` tears the net down (`teardownNet`) BEFORE the async `persist`/`stop` tail, so in a match the network is gone while the emulator is still being snapshotted. Harmless; keep the order (persist does not need the net).
* Leave while `opening` is still true (download, save load or engine load in flight) does not reset `opening`; it is reset only when the in-flight await returns and hits its `isOpen` check. Until then a new `open()` is swallowed (ARCADE-59a).

### 6.5 EmulatorJS specifics
* Globals set per launch: `EJS_player='#ejs-mount'`, `EJS_pathtodata='/emulatorjs/data/'`, `EJS_core=<core>`, `EJS_gameUrl=<url>`, `EJS_gameName=<title>`, `EJS_startOnLoaded=true`, `EJS_language='en-US'`, `EJS_disableDatabases=true`, `EJS_onGameStart=()=>onStart()`. `core` defaults to `'nes'` when the catalog entry has none or an empty one.
* The loader script is re-injected on every launch so it re-reads the globals; the heavy script is loaded once and the vendor script patches `loader.js` to skip re-loading it (a SyntaxError otherwise). A native host has no such issue; the behavioural point is "a second game after the first must work".
* Stop: best effort `callEvent('exit')`, remove the player element, remove the loader, clear the handle, clear the stage.
* The EmulatorJS engine is NOT present in this checkout: `client/public/emulatorjs/` does not exist, it is produced by `scripts/vendor-emulatorjs.mjs` (downloads from `https://cdn.emulatorjs.org/stable/data`, `stable` is not a pinned version) and is gitignored. A build made without running it ships no EmulatorJS, and then `loader.js` 404s; the injected `<script>` has no `onerror`, so the cabinet stays at `… loading` / `Loading emulator…` forever with no error. That is the oracle's actual behaviour for `emulatorjs` titles in any build that skipped the vendor step. The native client must instead fail visibly (`failed to load`, ARCADE-20) when its libretro core is missing.
* The vendor script fetches, per core, `cores/<core>-wasm.data` (threaded), `cores/<core>-legacy-wasm.data` (used without cross-origin isolation per the script's own comment; neither the server's `securityHeaders` nor the Electron `app://` handler sets COOP/COEP, so the legacy build is presumably what runs) and `cores/reports/<core>.json`, plus `compression/extract7z.js`, `extractzip.js`, `libunrar.js/.wasm` and `localization/en-US.json`. It patches `loader.js` so `emulator.min.js` loads once (ARCADE-27).
* Desktop + FBNeo is UNVERIFIED and probably broken in the oracle: on the desktop path `EJS_gameUrl` is a `blob:` URL with no file name, while FBNeo identifies the romset by the ZIP's file name (`arkgcbla.zip` etc.). Whether EmulatorJS falls back to `EJS_gameName` (the TITLE, e.g. `Arkanoid`, not the romset id) or to the blob's uuid, neither is a romset name. Fixture L2 must run an FBNeo title in the Electron build before Electron is taken as the oracle for arcade ROMs. The native client hands the core the catalog `file` name (no query string), which is what the browser path effectively does.
* `EJS_disableDatabases = true` turns off EmulatorJS's IndexedDB ROM/state caching; EmulatorJS's own in-player menu (save state, load state, controls, …) is presumably still rendered, and whatever it saves can then live only in that page session (UNVERIFIED, L3). Not specified by Pixel code; native need not offer it.
* The ROM's identity matters for FBNeo: the romset is chosen by the file name inside the URL path (`arkgcbla.zip`, etc.). The query `?v=` must not leak into the name the core sees.
* EmulatorJS has its own on-screen menu, its own key mapping and gamepad support. Those are the core host's behaviour, not specified by Pixel code. A native libretro host should map keyboard + gamepad to RetroPad in the standard way. UNVERIFIED which keys EmulatorJS binds by default; fixture L3 records it.

### 6.6 Savegames
* Only js-dos games save. The client does not look at `game.emulator` when wiring hooks, but `ci` only exists for js-dos, so the effect is the same.
* `persist(true)` is requested on close even if the player did nothing; an empty or null result is not uploaded. A non-empty result is uploaded even if identical to the stored one.
* The upload is `room.send` and is not awaited for delivery. If the connection is down at close time the save is lost silently.
* A save is the delta against the bundle, so it only makes sense layered over the SAME bundle version. The web client does not check this: a new `version` of the bundle layered with an old save is accepted. Preserve (do not invent a version check; the server stores no version).
* The restored save can contain a stale `NET.BAT`; it is overwritten last (4.2 step 8).
* `reset` deletes server-side only; there is no confirmation reply, and the picker does not refresh. A running game's cabinet is not affected.
* Server drops over-4-MiB/empty/unknown-game saves without any reply, so the client cannot tell. A native client should not retry, and should not send an over-4-MiB save at all (ARCADE-54).
* Two clients of the same account (for example Electron and native side by side) share one row per game; the last `arcadeSavePut` to arrive wins, whole-blob, with no merge and no conflict signal. Native must not try to detect this.
* A save is stored per (user, game id), not per cabinet or zone: the same game at another cabinet, in another zone, or in a match restores the same save.

### 6.7 Lobby/match
* **Silent drops leave "Connecting…" forever.** Join rejected for non-multiplayer game, malformed cabinet, or a full match gets no reply; the client dialog keeps `Connecting to the lobby…` until the player cancels.
* **Late launch is lost.** If the player dismisses the lobby between the host's Start and their own `arcadeLaunch` arriving, the client has already sent `arcadeLobbyLeave` and then ignores `arcadeLaunch` (lobby is null). The server marked them a member of a started match with `nodes` counting them, so the host runs IPX with a node that never joins.
* **Departures from a started match are silent** to the others (no message; the match is deleted when empty).
* CORRECTED: `started` is `false` on almost every `arcadeLobby` state message, but not all. Start does not call `sendLobby`, and a NEW joiner of a started match gets `busy/running`; however a Join from a session that is already a member of the started match re-sends the state, with `started:true`, to every member (ARCADE-57, measured). The client ignores `started`, `game` and `host` fields entirely, and launched clients ignore the message anyway (`lobby` is null).
* `closed` leaves the dissolved lobby's non-host members with the world keyboard disabled (ARCADE-52b). Native restores it.
* The lobby's `max` defaults to 4 and `members` to `[]` if the fields are missing or malformed; `mode` anything but `'coop'` renders as Deathmatch.
* A match is keyed by cabinet within one room instance (zone). Two zones with a cabinet at the same tile are unrelated.
* `arcadeLobbyLeave` after a match has launched also happens from `close()` (`mpCabinet`), which is what frees the started match for the next group; without it a stale match blocks the cabinet (`busy/running`).
* Host's own `connectIpxAddress` must stay unset: setting it makes the host wait for its own never-registered alias at "Creating server".
* No ICE servers (`[]`): `net` is left unset and js-dos falls back to five hardcoded Google STUN servers (`stun.l.google.com:19302`, `stun1…stun4`). Same-machine/LAN play only.
* If the host's net never comes up within ~60 s the alias is never registered and joiners wait indefinitely (the emulator's own polling has no visible timeout in the client).

### 6.8 Input and window
* Fullscreen toggling swallows errors (`.catch(()=>{})`); an unsupported/refused request just does nothing.
* While the overlay is open `isOpen` is true and callers use it to guard world input. The overlay's open/close is purely display on/off; there is no animation.

---------------------------------------------------------------------------------------------------

## 7. What depended on a browser or Electron API, and what it was doing

| API | Where | What it did for the arcade | Native counterpart required |
|---|---|---|---|
| WebAssembly + `Worker` (js-dos `wdosbox.wasm`, EmulatorJS cores) | engines | Ran DOSBox and libretro cores sandboxed off the UI thread | Native DOSBox-compatible emulator + libretro cores, each on its own thread, with a frame/audio hand-off to the renderer |
| Dynamic `<script>` injection, `window.Dos`, `window.EJS_*` globals | `jsdos.ts`, `emulatorjs.ts` | Loaded engines and passed options | Not needed; replace with direct API calls. The option set in 3.4 and 6.5 is the behaviour to reproduce |
| `fetch` + `Authorization` (desktop), cookies (browser) | `ArcadeUI.open` | Authenticated content download | HTTPS client with the bearer from the desktop auth flow; no cookies |
| `Blob` / `URL.createObjectURL` / `revokeObjectURL` | desktop path | Gave the emulator a URL to bytes already fetched | Hand bytes to the emulator directly; free on close |
| `ReadableStream` reader + `Range: bytes=0-1` | browser path probe | Cheap magic-byte check | One HTTP GET; check the first two bytes before use (or `Range` if wanted) |
| OPFS (`navigator.storage.getDirectory`) | `pruneCorruptBundleCache` | js-dos's own bundle cache lived here; poisoned entries (HTML login pages cached as bundles) crashed boots | An on-disk bundle cache validated by magic bytes (section 5.2) |
| Fullscreen API | `toggleFullscreen`, `close` | Fullscreen of the cabinet element | Window fullscreen of the render surface, per platform windowing (behind the platform trait) |
| Pointer Lock (js-dos `mouseCapture`, `autolock`) | emulator | Relative mouse for mouselook; Esc released it (browser behaviour) | Relative mouse mode: grab+hide the cursor and deliver relative motion; release on Esc (the host must give the player a way out) |
| Keyboard events, `usescancodes` | emulator | Physical-key input to DOS | Raw scancode delivery (layout-independent) |
| Gamepad API | EmulatorJS | Pad input for libretro games | OS gamepad input -> RetroPad (UNVERIFIED defaults) |
| Web Audio | engines | 44.1 kHz mixed audio from DOSBox/cores, to the system DEFAULT output: the conference speaker choice (`setSinkId`, `LiveKitConference.ts`) is not applied to the arcade, and Pixel offers no arcade volume or mute | Native audio output to the default device; DOSBox mixer settings per bundle conf. Routing it through the app's chosen output device would be an improvement, not parity |
| WebRTC (`RTCPeerConnection`, data channels) | HumbleNet (`webrtcnet.wasm` + `.mjs`) | The IPX transport between match players, with the server-minted ICE list | A WebRTC stack and an implementation of the HumbleNet/js-dos IPX framing and signaling (see below) |
| WebSocket to the signaling broker | HumbleNet | Alias registry + signaling at `https://net.dos.zone` (token `js-dos`, secret `fallback`, js-dos defaults, `jsdos.js` option defaults `net.peerServer/token/secret`) | Same broker, same protocol |
| `Esc` key captured by the browser's pointer lock | UX | Release mouse | Equivalent explicit release key. Conflict to decide and record: Esc is also DOOM's menu key (and the menu/back key of most DOS titles). Whether the browser ALSO delivers the Esc that ends pointer lock to the game is UNVERIFIED (fixture I1). Native rule: copy what I1 records. If the oracle swallows it, then: Esc while captured only releases the mouse; Esc while not captured goes to the game; a click on the stage recaptures. Do not use a Ctrl/Alt chord as the release, since both keys are DOOM controls (ARCADE-58) |
| `window.net` global | `registerHostAlias`, `teardownNet` | The only handle to the live HumbleNet instance, so Pixel could register/unregister alias and shut it down | An explicit handle to the native net layer with `peer_id()`, `register_alias()`, `unregister_alias()`, `shutdown()` |
| Colyseus `room.send/onMessage` | `OfficeScene.wireArcade` | Transport for save and lobby messages | The native room client from the net spec; the arcade only needs `send(type,payload)` and per-type handlers |
| `Electron preload bridge: desktop().getToken()`, `isDesktop()` | `ArcadeUI.open` | Bearer token for content download | The native auth module's token |
| `window.setTimeout` | many | 2.5 s armed button, 8 s save-load timeout, alias polling | Timers on the UI/app event loop |

**The two compatibility constraints that are not free choices** (record both in OPEN.md when work
starts; neither can be solved on the server, which is fixed):

1. **Savegame container.** The save row is the js-dos "changes bundle". For a native save to load in
   the web or Electron client (same account, other device) and vice versa, the native DOSBox runtime
   must read the web client's blobs into its virtual C: and must produce a ZIP the js-dos engine
   accepts as an `initFs` entry. js-dos applies `initFs` ZIP entries onto the emulator filesystem with
   later bundles overwriting earlier files (`zip.ts` header comment, js-dos `initFs` handling). What a
   `persist(true)` ZIP contains is not documented in the repo; fixture S2 settles it. If a native
   emulator cannot interoperate, the fallback is to key native saves under a different game id, which
   would need a catalog entry and therefore a server change, so it is NOT available: interoperate.
2. **IPX multiplayer wire.** A match mixing a native player with a web/Electron player requires the
   native client to be a HumbleNet peer: connect to the broker with the js-dos defaults, register and
   look up aliases, exchange WebRTC signaling and carry IPX packets in the data channel exactly as
   `webrtcnet.wasm` does. The wire protocol of that layer is third-party and compiled to WASM in this
   repo; this spec cannot describe it and has not verified it. Until fixture N1 is captured, state
   the honest position: **a native-only match is feasible with any IPX-over-WebRTC implementation,
   but a mixed match is unproven**. The alternative is to embed the vendored `webrtcnet.wasm` in a
   WASM runtime inside the native client (it is the reference implementation of the wire).

Also not free: the DOS emulator must behave like DOSBox 0.74-class with the bundle confs in 3.4 (S3
`machine=svga_s3`, SB16 at 7/1/5, OPL, `ipx=true`). Any DOSBox-derived native core (dosbox-staging
etc.) should boot these bundles but that is a fixture (D1), not a claim. CORRECTED: `3.30.0` is the
version of the bundled core-js polyfill (`emulators.js` registers it in core-js's `versions` list with
the core-js licence URL), not of any emulator component. The js-dos player identifies itself as
`8.4.0` (`js-dos.js`: the UI string `js-dos/emu: 8.4.0` and the `jsdos:"8.4.0"` field), and
`wdosbox.wasm` carries upstream DOSBox's `DOSBox version %s` banner (the value is filled at run time,
so the exact DOSBox revision is still UNVERIFIED; read it from the DOSBox console in fixture D1). FBNeo needs the same core
version family as the ROMs were built for ("matching the vendored fbneo core",
`build-shareware-bundles.mjs:86`); a different FBNeo build can reject a romset. Licensing: FBNeo and
some libretro cores carry non-commercial or GPL terms that must be reviewed before they ship in a
native binary; the web build sidesteps this by fetching them at runtime from the operator's vendor
step.

---------------------------------------------------------------------------------------------------

## 8. Parity oracle

The reference implementation is the current web client in a real browser (Chromium/Firefox) against
an isolated server (`cd server && PIXEL_STREAM_PORT=<p> PIXEL_STREAM_HOST=127.0.0.1 PIXEL_STREAM_DATA_DIR=<repo>/native/target/test-data/<p> PIXEL_ADMIN_TOKEN=nativetest12 ARCADE_CONTENT_DIR=<dir> MOCK=8 node --import tsx src/index.ts`).
Browser and Electron fixtures run under a virtual display or headless mode (Xvfb, `--headless`),
never on the user's desktop session. Create accounts with the headless path in `server/scripts/wire-load.mts`. Content for tests: the
repo's `client/public/jsdos/bundles/*.jsdos` (shareware keen/wolf3d/duke/duke3d and doom) plus a
`catalog.json`; no licensed content is needed for most fixtures (use `keen` for single-player).
CORRECTED: that directory is gitignored (`.gitignore:38`), is a LEGACY copy (it has a
`manifest.json` from the pre-catalog layout and is not what `/arcade/content` serves), and its
`doom.jsdos` is the freely distributable SHAREWARE DOOM 1.9 (`DOOM1.WAD`, 4 196 020 bytes, plus
`IPXSETUP.EXE`, `SERSETUP.EXE`, `DEFAULT.CFG`), not the licensed one. Its `dosbox.conf` autoexec runs
`DOOM.EXE` directly and it has no `NET.BAT`, so it is NOT net-capable: a `NET.BAT` overlay is never
executed, and it cannot serve S3 or N1 as is. For multiplayer fixtures build a test bundle under
`native/target/` from it (same files, a `NET.BAT` containing `@echo off\r\nDOOM.EXE\r\n`, and the
`net` autoexec of `build-shareware-bundles.mjs:dosboxConf(exe, true)`), catalogue it with
`multiplayer:true, maxPlayers:4`, and keep it out of git. Bundle SHA-1 prefixes in this checkout:
doom `f887b717d2`, duke3d `99556f8089`, duke `7dd5923138`, keen `9a6f7507ed`, wolf3d `9dfdaabd8e`
(they match the legacy `manifest.json`). Note that `wire-load.mts`'s account path (`POST /desktop/token`
with the admin token) creates accounts only SQL can remove; use a scratch data dir.

### 8.1 Pure-function golden fixtures (checkable without a UI)

| ID | Subject | How to record | Check |
|---|---|---|---|
| C1 | `parseArcadeCatalog` | Run the TS function over a corpus: non-array inputs, missing/blank `id`/`file`, bad `emulator`, duplicate ids, `title`/`blurb` absent/empty/whitespace, `maxPlayers` as `0`, `2.9`, `-3`, `"4"`, `NaN`, `Infinity`, `4`; `multiplayer` as `true`, `1`, `"true"`; whitespace in `id`/`file`; extra fields | Native output equals TS output field by field, including `undefined` vs absent |
| C2 | Allow-list intersection | Catalog [a,b,c], allowed [c,a,z], [] and null | Native order = catalog order; empty -> empty message; null -> all |
| C3 | URL builder | Games with `file` containing space, `/`, `%`, unicode; `version` with `&`, `?`, space; server origin with and without trailing slash | Exact string equality with `/arcade/content/<encodeURIComponent(file)>[?v=<encodeURIComponent(version)>]` |
| Z1 | `storeZip` | Run the TS `storeZip` for entries `[]`, `[NET.BAT single]`, `[NET.BAT match dm]`, `[two files]`, a 0-byte file, a name with a multibyte character | Byte-identical output (a hash per case); plus `unzip -t` clean |
| N1b | NET.BAT text | Generate for nodes `1,2,4,"x"`, mode `dm`, `coop`, missing | Byte-identical to the 3.5 templates (nodes `Number(x)||2`) |
| L1 | Lobby server | Drive the real server with scripted Colyseus clients (the harness the server's own `arcadeLobby` tests would use): sequences of join/leave/mode/start from 1-5 clients, disconnects, a full match, a second game on the same cabinet | Native client's *view* (the rendered state it derives from each message) matches the recorded message sequence; the server is the oracle for the messages themselves |
| T1 | ICE list | Not a client behaviour; verify the client forwards `iceServers` untouched and that `urls` as string vs array and absent credentials are accepted | No transformation, no crash |

Also dump from a live server: `GET /arcade/catalog`, `/arcade/allowed-games` for cabinets with no
override, an override, a stale id, an invalid cabinet, an empty override; `HEAD` and `Range: bytes=0-1`
on `/arcade/content/keen.jsdos` with a session, with a bearer, and with neither (expect 401 JSON, and
200 login HTML with `Accept: text/html`). Record status, headers, first bytes.

### 8.2 Protocol fixtures (record from the browser client's traffic)

* **P1 Save round trip.** Fresh account. Play `keen` a few seconds, change something (a setting or a level key), Leave. Capture: the `arcadeSaveGet` + `arcadeSaveData {data:null}` pair at boot, the `arcadeSavePut` on Leave (size, first bytes), then reopen and capture `arcadeSaveGet` -> `arcadeSaveData` with the bytes. Assert the stored row (sqlite `arcade_saves`) equals the uploaded bytes and `updated` advanced.
* **P2 Reset.** Click `↺` twice; capture `arcadeSaveReset`; assert the row is gone; assert the first click alone sends nothing and that after 2.5 s the icon returns to `↺`.
* **P3 Save-load timeout.** Make the server not answer (point the game at an id not in the catalog is not possible from the UI; instead drop the reply with a proxy or test against a stub room). Assert the game starts at 8.0 s +- 0.1 with no save.
* **P4 Lobby.** Three headless clients plus the page: join, mode change, start, leave, host leave, busy-with-running, busy-with-other-game, full match, join to a non-multiplayer game (expect no reply). Record each `arcadeLobby`/`arcadeLaunch` payload verbatim; assert `alias` matches `^ar-[0-9a-f]{12}$`, `nodes` = member count, `host` true only for the first joiner, `iceServers` equals `[]` or the 3.3 shape depending on env.
* **P5 Allow-list.** Set an override and a default via the admin routes; capture `allowed-games` responses; assert the picker contents.

### 8.3 Emulator behaviour fixtures (these are the hard ones; record, then compare)

* **S1 Boot parity.** For each shipped `.jsdos` bundle record: time to `ci-ready`, first-frame hash (after a fixed number of emulated seconds with no input), the emulated resolution, audio present (RMS > 0 after 10 s on titles with intro music). Native must reach the same title screen; frame hashes may differ by scaler, so compare after normalising to the game's native resolution, not the window size.
* **S2 Save container.** After a play session, capture the exact `persist(true)` bytes (hook the web page's `ci.persist` via the dev tools or a patched page). Record `unzip -l` and per-entry hashes. Pins: which paths appear, whether `.jsdos/*` and deletions appear, the ZIP method and timestamps. Native must (a) produce a ZIP whose entry set is equal for the same session, and (b) boot cleanly from the web-produced bytes, and the web client must boot cleanly from the native-produced bytes (cross-load test in both directions, observed by reaching the same in-game saved state: the proof is a game file, e.g. a Keen/Wolf save slot, appearing).
* **S3 NET.BAT overlay.** Boot `doom` single-player after a recorded networked match; assert the game runs the engine and not IPXSETUP (screenshot / process behaviour). This is the regression the re-assert exists for.
* **L2 Libretro boot.** For `nova` (nes/fceumm) and one FBNeo set (operator ROM; skip if absent): frames at t=5 s, status transition at `onGameStart`, second launch in the same process after the first.
* **L3 Input map.** Record EmulatorJS's default keyboard bindings for `nes` and `arcade` (read from `emulator.min.js` defaults or by pressing keys against the page): this is the only place the key map is defined. Native copies it.
* **D1 DOS audio/timing.** SB16/OPL on, 44.1 kHz; compare a 10 s recording of the Keen intro by spectral similarity, not byte equality.
* **S4 js-dos local stores.** In Chromium and in the Electron build, list OPFS `jsdos/caches/bundles` and `jsdos/saves` (DevTools -> Application -> Storage, or `navigator.storage.getDirectory()` in the console) before and after three launches of `keen`. Expected from the code: browser keeps one entry per `url?v=`, Electron adds one per launch (blob URL key), `saves` stays empty in both. Native has neither store; this fixture only decides how 5.2 is worded and whether OPEN.md records an Electron growth defect.
* **I1 Esc under pointer lock.** In Chromium, Firefox and Electron, boot `doom` (or keen), click to capture, press Esc once. Record whether the DOS game reacted (DOOM opens its menu) and whether the capture ended; then press Esc again uncaptured. ARCADE-25 and the Esc row of section 7 follow the Electron result.
* **W1 Hidden window.** Electron build, `keen` running with intro music: minimise for 10 s and occlude for 10 s. Record audio continuity and the emulated time advanced (DOS clock via a game timer). In a two-player match, minimise the host and record whether the joiner stalls. Decides ARCADE-60's single-player rule; the match rule is fixed regardless.
* **N1 Multiplayer wire.** Capture the real session: (a) the WebSocket traffic to `https://net.dos.zone` (HTTPS upgrade, frames, token `js-dos`, secret `fallback`, `registerAlias`, `queryAliases`), (b) the WebRTC data-channel payloads of a two-player `doom` match with the IPX header visible, (c) the ICE usage. Native conformance test: a native host with a web joiner reaches the start of the same map, and the converse. Until N1 exists, ARCADE-39/40/44/45 are NOT verifiably implemented.

### 8.4 Observable UI outputs (state, not pixels)

Assert as data, from a test hook in the native client, after each step: menu rows (title, blurb,
whether `👥`/`↺` present), empty-state text, overlay visible flag, header strings, status text and
error flag, message-layer text and visibility, lobby member list, mode, Start enabled/label, busy
notice text, `isOpen`, whether world keyboard is enabled. The set of strings in 3.8 is the contract;
compare equality. Sequence tests: open -> cancel (onClose fired once), open -> pick -> Leave (onClose
once; save sent once if changes), open -> pick -> Leave -> immediate open (second open not blocked),
MP launch -> Leave (`arcadeLobbyLeave` sent once, net torn down), lobby dismissed before launch
(Leave sent once, no net teardown call needed), `arcadeLaunch` after dismissal (ignored).
Added by the review: `arcadeLobby {closed}` while in a lobby (dialog closed, NO Leave sent, world
keyboard restored: deviation ARCADE-52b); busy notice -> Close (keyboard restored; Leave optional);
another modal opening over the picker (picker closed, keyboard restored) and over the lobby (Leave
sent once); `actionReady` while a modal is open (nothing shown, keyboard still enabled: deviation
ARCADE-52a); Leave during the download then an immediate new pick (second game boots: deviation
ARCADE-59a); Leave then immediate reopen of the same game (the `arcadeSavePut` precedes the new
`arcadeSaveGet` on the wire: ARCADE-59b); a 5 MiB persist result (nothing sent: ARCADE-54).

### 8.5 Performance budget for this feature

Not in the web client's contract, but part of why the native client exists: with the cabinet closed,
the arcade contributes 0 CPU and no timers (the web client also has none until opened); the picker is
idle; with a game running, CPU belongs to the emulator and is bounded by the emulator, not by the
app. The 5% budget in the effort's ground rules applies to the animated *world*, not to a running DOS
game; do not count a DOS/libretro core's CPU against it, but do require the world to render on demand
(not per vsync) while the cabinet is open and the world behind it is still. With the window hidden the world must drop
to near 0 %; the emulator follows ARCADE-60 (keeps running in a match; may pause in single player).
With the cabinet closed, nothing of the emulator may remain resident: the core, its audio stream, its
threads and any downloaded bundle bytes are released on `stop` (the oracle revokes its blob and drops
the instance), so the 150 MB "world alone" budget is measured after a game has been played and left.

---------------------------------------------------------------------------------------------------

## 9. Honest status and open questions

* Verified live (2026-11-26, isolated server, headless clients): the CORS answer for `/arcade/*` (3.1,
  the earlier claim was wrong), content auth/Range/404 behaviour, the save get/put/unknown-game
  behaviour, the lobby sequence including busy/silent drops, ARCADE-56 and ARCADE-57.
* Not verified live: the contents of a `persist(true)` ZIP (S2), the HumbleNet wire (N1), EmulatorJS
  default key map (L3), the js-dos OPFS stores (S4), Esc under pointer lock (I1), hidden-window
  behaviour (W1), whether the Electron build can run any FBNeo title (L2), the exact DOSBox revision
  inside `wdosbox.wasm` (D1). `3.30.0` is settled: core-js, not an emulator.
* Deliberate deviations from the oracle (parity tests must expect them): sticky catalog failure
  (6.1), the three dead-keyboard paths (ARCADE-52), the desktop non-ZIP status (6.3), swallowed
  `open()` and the save race (ARCADE-59), no over-4-MiB send (ARCADE-54), visible failure when a
  libretro core is missing (6.5).
* Quirks reproduced deliberately: the 8 s save-load wait, the sticky-failure aside (NOT reproduced,
  see 6.1), the silent drops of 6.7, the non-awaited upload of 6.6.
* Not covered by this spec because the sources do not define it: the gamepad mapping, the EmulatorJS
  on-screen menu, DOSBox cycles tuning (`cycles=auto`), audio latency.
* Facts the implementer must decide and record in `native/docs/OPEN.md` (not changed here): the DOS
  runtime to use and its licence; whether to host `webrtcnet.wasm` for wire compatibility; which
  libretro cores to ship and their licences; the per-OS fullscreen/pointer-grab implementation
  behind the platform trait; the Esc/mouse-release rule after I1; whether single player pauses when
  hidden (ARCADE-60); whether the world stays clickable around the cabinet (ARCADE-53); the
  Electron OPFS bundle-copy growth (5.2) as an oracle defect.
