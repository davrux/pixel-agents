# Compatibility spec: UI chrome, screens, settings and commands

Status: written 2026-11-26 from the TypeScript as of `master` (PROTOCOL_VERSION 31).
Scope owner: the native client's "chrome" layer. Everything here is observed behaviour of the Electron
client (`desktop/` + `client/`) against the unchanged server. Where this file says "the client", it
means the TypeScript client. File:line references are to the repo root.

Completeness review, 2026-11-26: the code was re-inventoried independently and compared with this
file. Added UI-81..UI-92 (2.8, 3.20-3.22); corrected the race-HUD speaker (it sends
`setSoundEnabled`, it is not local), the unread-dot size and its lighting by history replay, the
meeting-room dialog title for zero rooms, the payload-less `raceStart`/`raceStop`, the update chip's
progress label, the Matrix-button enable rule, and dialog Enter semantics; filled in the z-order,
chat look/resize, input-binding details, perf overlay, assets panel, zone pets editor, autocomplete,
zone-admins widget, settings defaults and network side effects. Still not read for this file (owned
elsewhere, unchanged): Matrix, Mumble, conference/meeting area, arcade, time clock internals, audio
settings panel, editors, admin overlay, race HUD DOM.

Reading guide. Section 2 is the inventory (IDs `UI-NN`). Section 3 is the exact contract (routes,
messages, constants, strings). Section 4 is ordering. Section 5 is persistence. Section 6 is edge
cases. Section 7 maps browser/Electron APIs to what they were doing. Section 8 is the parity oracle.

---------------------------------------------------------------------------------------------------

## 1. Purpose and boundaries

Purpose: let someone who never reads the TypeScript build a native client whose menus, screens,
dialogs, chat, settings, slash commands, status text, and connection lifecycle behave identically,
and prove it against recorded fixtures.

In scope (this file):

* Boot flow, desktop connection screen, sign-in screen (password / register / TOTP / identity
  provider), token storage contract, sign-out, change server.
* Joining the world room as a client (the auth-bearing parts only), the loading phase and its
  overlay, the status line, reconnect and kicked curtains, the protocol-version gate.
* The top menu bar and every popover, the docked-window layout model, the action iframe panel.
* Settings panel and everything it sends, including account security (password, agent token, SSO
  link, TOTP) and the avatar/skin/warp/helmet pickers (the UI half only).
* Chat panel, slash-command registry and parsing, chat bubbles, online list, HUD strip, tooltip,
  name labels, kart prompt, notification chimes.
* Dialog primitives and the dialogs that world messages open (zone settings, invite prompt, meeting
  rooms, timing board, scuffle board, television, portal picker).
* The race HUD as a presentation of synced state (section 3.17).
* Input bindings that belong to chrome (keyboard, focus rules, double-click rule) and the
  render-on-demand wake rules that the budget depends on.
* Look: tokens, font, UI scale, z-order.

Out of scope here, owned by other specs. This file only states the hook the chrome exposes to them
(UI-77):

* Colyseus state schema decoding, layout, pawns, interpolation, atlas, sprites, Phaser rendering.
* Matrix chat client (`client/src/matrix/`), Mumble (`client/src/voice/Mumble*`, desktop main
  `desktop/src/mumble/`), LiveKit conference and meeting-area video (`client/src/conference/`,
  `ui/meetingArea.ts` internals), arcade (`client/src/arcade/`), time clock
  (`client/src/timetracking/`, desktop main `desktop/src/timetracking/`), audio settings panel
  (`client/src/voice/AudioSettingsUI.ts`), character editor/creator (`client/src/editor/`), the
  in-game admin overlay (`client/src/admin/main.ts`, 1474 lines), TV picture packing
  (`client/src/media/tvPicture.ts`, `gifDecode.ts`), art HTTP routes.
  **These were NOT read for this spec.** Anything this file says about them is only what
  OfficeScene or `ui/` code shows at the call site.

Hard rules inherited from the task: the server and `PROTOCOL_VERSION` are fixed. Nothing here
proposes a server change. Items that look like they need one are in section 6.3 "open items" and
must be copied to `native/docs/OPEN.md`.

Terminology. "Desktop build" = the Electron renderer where `window.pixelDesktop` exists. The native
client replaces BOTH the Electron main process and the renderer, so it is always "desktop". The
browser code paths (cookie auth, `/login` redirect) are not reproduced except where noted; they are
listed so nobody mistakes them for desktop behaviour.

---------------------------------------------------------------------------------------------------

## 2. Feature inventory

Each item: ID, one-line behaviour, primary reference. "Wire" = something a server can observe.

### 2.1 Boot, connection, sign-in

* **UI-01** Boot order: load pixel font (`document.fonts.load("8px 'FS Pixel Sans'")`, failure
  swallowed) -> desktop boot flow -> create the game scene. `client/src/main.ts:5-41`.
* **UI-02** Desktop boot routing: a stored non-empty server URL skips the Connection screen; a
  stored non-empty token skips Sign-in; unreadable values count as absent.
  `client/src/desktop/boot.ts:24-50`.
* **UI-03** Connection screen: one URL field, "Connect"; validates, probes `GET /health`, persists
  the origin; inline errors, retry in place; never rejects. `client/src/screens/connection.ts`.
* **UI-04** Server URL normalisation to a bare origin (http/https only, host required).
  `connection.ts:32-44`.
* **UI-05** Sign-in screen with three modes `signin | register | totp` in one overlay.
  `client/src/screens/signin.ts:361-385, 559-777`.
* **UI-06** Login-id normalisation identical to the server's (trim, lowercase, strip all but
  0x21-0x7e, cap 32). `signin.ts:57-63`.
* **UI-07** Credential exchange `POST /desktop/token` (wire). `signin.ts:399-436`.
* **UI-08** Second factor `POST /desktop/token/totp` (wire). `signin.ts:443-461, 613-633`.
* **UI-09** Identity-provider sign-in by device pairing: `GET /auth/oauth/config`,
  `POST /desktop/oauth/start`, poll `POST /desktop/oauth/token`, system browser opened (wire).
  `signin.ts:463-550, 697-745`.
* **UI-10** Token storage: after success the bearer is handed to the OS keychain; if that fails the
  screen stays up with a keychain-specific message. `signin.ts:674-695`; storage in
  `desktop/src/main.ts:108-130, 274-300`.
* **UI-11** "Change server" detour from Sign-in returns to the Connection screen and back.
  `signin.ts:751-763`.
* **UI-12** Re-auth: a join rejected as unauthorized clears the token, shows Sign-in, then reloads
  the whole app. `desktop/boot.ts:55-59`, `OfficeScene.ts:1056-1068`.
* **UI-13** Sign-out: best-effort `POST /desktop/signout`, clear token, Sign-in, reload.
  `boot.ts:65-83`; menu entry `OfficeScene.ts:3283-3296`.
* **UI-14** Settings "Change server": confirm, best-effort signout, clear token AND server URL,
  reload (so boot shows Connection). `OfficeScene.ts:5005-5030`.

### 2.2 Joining and connection lifecycle

* **UI-15** Join the `world` room with `{zone, arrive, zonePassword}`, bearer-authenticated, no
  credentials-mode cookies. `client/src/net/room.ts:100-127`.
* **UI-16** Status line: single text element, exact strings in 3.3.
* **UI-17** Join-failure classification: auth / forbidden / zone-locked / other.
  `room.ts:57-88`, `OfficeScene.ts:1054-1093`.
* **UI-18** Dropped connection: "Connection lost — reconnecting…" curtain over the game column,
  poll `/health` 1.5 s then every 2 s, then full app reload. `OfficeScene.ts:5157-5190`.
* **UI-19** Kicked (WebSocket close code 4100): curtain with "Kicked" card and Reload button, no
  auto-reconnect. `OfficeScene.ts:5192-5237`, `shared/src/commands.ts:18`.
* **UI-20** Version-gate chip: compares server `protocol` to this build's number; states
  `behind | ahead | unknown`; desktop self-update flow. `client/src/ui/versionGate.ts`.
* **UI-21** Undecodable-state report: a synced `dir` value outside the four directions raises the
  gate chip with reason `undecodable state: …`. `OfficeScene.ts:192-205`.
* **UI-22** Loading overlay panel with progress bar and note line. `ui/loadingOverlay.ts`.
* **UI-23** Loading phase: waits on catalog, map, characters' art; 15 s deadline; one draw at the end.
  `OfficeScene.ts:744-826`.

### 2.3 Zones and travel

* **UI-24** Zone selection at start: `?zone=` query if it matches `^[a-z0-9-]{1,32}$`, else
  `localStorage pa-last-zone`, else `uponu`. `OfficeScene.ts:239-265`.
* **UI-25** `goToZone`: store last zone, one-shot arrive flag, set URL param, reload app.
  `OfficeScene.ts:5239-5260`.
* **UI-26** Portal picker dialog (server message `portalOptions`), auto-closes when the avatar
  leaves the tile. `OfficeScene.ts:5099-5155, 2595-2608`.

### 2.4 Menus and panels

* **UI-27** Top menu bar: Audio, mic, Mumble, Matrix, divider, Zone, Space, Assets, spacer, update
  chip, status line, ☰, desktop-only DevTools and Close. `OfficeScene.ts:3011-3140`.
* **UI-28** Exactly-one-popover menu state machine `MenuId`. `OfficeScene.ts:2888-2934`.
* **UI-29** Click outside bar/panels/dialogs closes the popover. `OfficeScene.ts:4772-4800`.
* **UI-30** ☰ Menu panel contents (who-am-i, Space/Assets when collapsed, Settings, Help, Admin
  site, Log out, collapse toggle). `OfficeScene.ts:3258-3318`.
* **UI-31** Zone quick-travel list. `OfficeScene.ts:3320-3337`.
* **UI-32** Space panel: zone table with per-row controls by role. `OfficeScene.ts:3641-3736`.
* **UI-33** Zone admin actions: rename, pets editor, delete, zone-admins dialog, take ownership,
  set arrival point. Same region plus `3738-3835`.
* **UI-34** Zone settings dialog: privacy toggle, access list, invite, entry password.
  `OfficeScene.ts:3986-4103`.
* **UI-35** Invite flow: inviter feedback, invitee confirm prompt, accepted -> travel, result line.
  `OfficeScene.ts:4105-4149`.
* **UI-36** Help ("Controls") panel with fixed content (3.9). `OfficeScene.ts:3339-3443`.
* **UI-37** Docked windows model (left Matrix, right Mumble) and the CSS-variable layout contract.
  `ui/dockWindow.ts`, `client/index.html:27-60`.
* **UI-38** Action iframe panel (`actionReady kind:'iframe'`), https only, side column or overlay.
  `ui/actionIframe.ts`.

### 2.5 Settings

* **UI-39** Settings panel structure and visibility rules (3.8). `OfficeScene.ts:4672-4800`.
* **UI-40** Applying `viewerIdentity` and `settingsLoaded`. `OfficeScene.ts:926-980, 4655-4670`.
* **UI-41** Display name edit (logged in -> `setUsername`; anonymous -> `setPlayerName` + local).
* **UI-42** Change password (client floor 6, `setPassword`).
* **UI-43** Agent token show/copy/regenerate.
* **UI-44** SSO link block (connect/disconnect via `/auth/oauth/link/*`). `OfficeScene.ts:5326-5443`.
* **UI-45** Two-factor settings block (`/account/totp*`). `client/src/ui/totpSettings.ts`.
* **UI-46** "Your avatar" section: preview, Create, Edit, Save-as-template.
* **UI-47** Template and agent-skin swatch rows. `OfficeScene.ts:5032-5051, 5099+` (`renderSwatchRow`).
* **UI-48** Sound, volume, player names, camera follow, iframe-overlay toggles.
* **UI-49** Warp style segmented control (6 styles).
* **UI-50** Helmet picker (1 + 60 swatches).
* **UI-51** Desktop "Check for updates" flow. `OfficeScene.ts:4951-5003`.

### 2.6 Chat, commands, social

* **UI-52** Chat panel: log, input, close chip, resize grip, minimised by default, 8 s idle fade.
* **UI-53** Input behaviour: 200-char cap, Enter/Up/Down/Tab/Esc, 100-entry history, draft restore.
* **UI-54** Slash parsing: `/name args`, lowercase name, whitespace split.
* **UI-55** Shared command registry (3.6) filtered by group; `/help` rendering.
* **UI-56** Client-handled commands: `help`, `admin-site`, `reload`, `matrix`.
* **UI-57** Chat line rendering: `HH:MM from: text`, escaping, http(s) linkify with trailing
  punctuation trimmed, 120-line cap, scroll pinning.
* **UI-58** Chat bubbles over avatars (120-char cap, 5-12 s lifetime).
* **UI-59** Furniture speech (`furnitureSay`): bubble over the piece plus an "ambient" chat line.
* **UI-60** Chat history replay on join; `system` lines; joined/left lines come from the server.
* **UI-61** Unread dot on the chat HUD button (not for ambient or system lines).
* **UI-62** Online list panel (server push `onlineUsers`), mutually exclusive with chat.
* **UI-63** Bottom-left HUD strip hosting the toggles.

### 2.7 In-world overlays and dialogs

* **UI-64** Hover/selection tooltip: activity, name, Mumble channel, work-status glyph, token fuel bar.
* **UI-65** Player name labels (only for HUMAN pawns, only when "Show player names" is on).
* **UI-66** Kart prompt "E — get in".
* **UI-67** Notification chimes (done / permission) gated by sound setting and volume.
* **UI-68** Dialog primitives: alert, confirm, prompt, password prompt, form dialog, and the
  `openPaDialog` panel dialog. `ui/dialog.ts`, `ui/paDialog.ts`.
* **UI-69** Meeting-room dialogs: list/manage, create (TTL + password), link-ready.
* **UI-70** Read-only boards: timing (records + season + championship), scuffle board.
* **UI-71** Television dialog (`tvScreenReady`): choose picture, upload, switch off.
* **UI-72** Race HUD: lights, banner, HUD, result board, setup panel, item slot, sound toggle
  (the sound toggle is the account-wide sound setting, UI-90).
* **UI-73** Input bindings and focus rules (3.12).
* **UI-74** Render-on-demand: idle throttle and wake sources (4.5). This is the CPU-budget contract.
* **UI-75** Perf overlay (F8 or `?perf=1`). Line format and placement: UI-83 (3.21).
* **UI-76** Desktop shell integrations the chrome calls: DevTools, close window, reload, notify,
  unread badge, external-link opening.
* **UI-77** Hooks to non-owned subsystems (Matrix, Mumble, time clock, arcade, conference,
  admin overlay, editors, audio panel). Interface only.
* **UI-78** Look: tokens, font, UI scale, z-order, dock variables.
* **UI-79** Frame guard: an exception in one frame must not stop the loop.
* **UI-80** Persistent data (section 5).

### 2.8 Added by the completeness review (2026-11-26)

These were in the TypeScript and missing from (or wrong in) the first draft. Contracts in 3.20-3.22.

* **UI-81** Assets panel (🎨, `assetsAdmin` only): `Avatars` / `Pets` chips, `＋ New avatar`, per-row
  `Edit` / `Copy` / `Delete` or `Reset`; sends `deleteAsset`, copies via `POST /art/asset/character/<id>`.
  `OfficeScene.ts:3485-3604`.
* **UI-82** Zone pets editor (`🐾` in the Space panel): checkbox per pet slot, `All` / `None` / `Close`,
  every change sends `setZonePets {id, pets}`. `OfficeScene.ts:4561-4636`.
* **UI-83** Perf overlay line format and placement (F8 / `?perf`). `OfficeScene.ts:2833-2880`.
* **UI-84** Settings "Check for updates" (voluntary update path, asks before downloading) and the exact
  "Change server" confirm. `OfficeScene.ts:4951-5030`.
* **UI-85** Login-id autocomplete for zone dialogs (`requestUserList` -> `userList`, max 20 matches).
  `client/src/shared/userAutocomplete.ts`.
* **UI-86** Zone-admins widget (REST-backed list, `Grant`, `Revoke`, its error line).
  `client/src/shared/zoneAdminsWidget.ts`, `OfficeScene.ts:3794-3830`.
* **UI-87** Self-reported presence the chrome forwards: `workStatus {status}` (time clock) and
  `voiceChannel {name}` (Mumble), re-sent after every join. `OfficeScene.ts:1750-1773, 874-877`.
* **UI-88** Settings state defaults before `settingsLoaded`, and the SSO/TOTP re-fetch performed by
  every settings sync (network side effect). `OfficeScene.ts:517-523, 5445-5490`.
* **UI-89** Sign-in screen field labels and element order. `signin.ts:181-330`.
* **UI-90** Race HUD speaker = the account-wide "Sound notifications" setting (sends
  `setSoundEnabled`), not a local toggle. `OfficeScene.ts:1353-1366, 2723-2742`.
* **UI-91** Audio unlock on first pointer-down / key-down (browser autoplay rule) and what replaces it
  natively. `OfficeScene.ts:611-613`, `client/src/sound.ts:56`.
* **UI-92** Consolidated list of every room message the chrome sends (3.22), so nothing is forgotten
  when the outgoing-message fixture (8.3 item 4) is generated.

---------------------------------------------------------------------------------------------------

## 3. Contracts

### 3.1 Boot, connection screen, sign-in screen

**Boot** (`boot.ts:24-50`, `main.ts:35-41`):

1. `savedUrl = getServerUrl()`; exception -> treated as null.
2. If `savedUrl` non-null and non-empty: set the in-memory configured origin to it (no validation,
   no probe). Else show the Connection screen and wait.
3. `savedToken = getToken()`; exception -> null. If null or empty: show Sign-in and wait.
4. Create the game. `connect()` reads the token again from storage (`room.ts:111-114`).

**Connection screen** (`connection.ts`). Title "Connect to server"; hint "Enter the address of the
pixel-agents server you want to join."; label "Server URL"; placeholder `https://server.example.com`;
button "Connect" (while busy: "Checking…", input and button disabled). Prefilled from the saved URL if
any; prefilled text is selected. Submit sequence:

1. clear error. `origin = normalizeServerOrigin(input)`. null -> error
   `Enter a valid http(s) server URL`, focus input, stop.
2. remember `previous` configured origin; set busy; set configured origin = `origin` (so the probe
   targets it).
3. `GET {origin}/health` with `cache: no-store`; success iff HTTP 2xx (`res.ok`); any exception ->
   false. false -> restore `previous`, clear busy, error `Server unreachable — check the URL`, focus.
4. persist `origin` through the desktop store; exception -> restore `previous`, same
   "Server unreachable" error.
5. remove screen, resolve.

`normalizeServerOrigin(raw)` (`connection.ts:32-44`): trim; empty -> null; parse as a WHATWG URL
(failure -> null); scheme must be `http:` or `https:`; hostname non-empty; return `URL.origin`.
Consequences the native implementation must reproduce: path, query, fragment and `user:pass@` are
dropped; default ports are elided (`https://x:443` -> `https://x`); scheme and host are lowercased;
IDNA host is punycoded; IPv6 hosts keep brackets. A bare `host:8080` without a scheme parses as
scheme `host:` and is rejected. Use a WHATWG-conformant parser (the `url` crate) and test the vectors in 8.2.

**Sign-in screen** (`signin.ts`). One overlay, three modes. Fields by mode:

| | signin | register | totp |
|---|---|---|---|
| title | `Sign in` | `Create account` | `Two-factor sign-in` |
| hint | `Enter your login id and password.` | `Pick a login id and password, and enter the server's admin token. The account it creates is an admin.` | `Enter the 6-digit code from your authenticator app — or one of your recovery codes.` |
| submit label | `Sign in` | `Create account` | `Verify` |
| submit label while busy | `Signing in…` | `Creating account…` | `Verifying…` |
| toggle button | `Create an account` | `Back to sign in` | `Back to sign in` |
| password placeholder | `password` | `at least 6 characters` | (hidden) |
| password autocomplete | `current-password` | `new-password` | - |
| visible | login id, password, provider button | login id, password, admin token | code only |

Other fixed strings: server line `Signing in to <origin>` / `Creating an account on <origin>`
(origin in a code span); secondary links `Change server`, `Developer tools` (calls toggleDevTools),
separators `·`. Login id input: maxlength 32, placeholder `your login id`. Admin token: password
type, placeholder `the server's admin token`. Code input: maxlength 16, numeric input mode,
placeholder `123456 or a recovery code`. Provider button text `Sign in with <label>`, separator line
`or sign in with a password`.

Constants (`signin.ts:28-47`): `MAX_LOGIN_ID_LEN = 32`, `MIN_PASSWORD_LEN = 6` (display only),
messages:

* network/other failure: `Sign-in failed — check your connection and try again.`
* empty login id: `Enter a login id.`
* register without token: `An admin token is required to create an account.`
* provider start failure: `Could not start the sign-in — check your connection and try again.`
* no keychain: `No system keyring available, so your sign-in cannot be stored securely. On Linux, start a keyring service (gnome-keyring or KWallet) and try again.`

Submission rules (`signin.ts:635-667`): `loginId = normalizeLoginId(login)`; empty -> error, focus
login. In register mode `adminToken = token.trim()`; empty -> error, focus token. The password is sent
**as typed (not trimmed)**. While busy all inputs, submit, change-server and toggle are disabled; the
provider button stays enabled only while waiting for the provider (it is the Cancel button there).
Mode switch (`setMode`): typed login/password carry over; the admin token is cleared when going to
signin; leaving totp clears the ticket and code and re-queries the provider; error text cleared;
focus goes to the code field (totp), the token field (register with a login already typed) or the
login field.

### 3.2 HTTP routes used by chrome

All JSON bodies `Content-Type: application/json`; all `cache: 'no-store'` where marked. Base =
configured server origin. Authenticated routes carry `Authorization: Bearer <token>` (3.4).

| Route | Used by | Request | Response the client reads |
|---|---|---|---|
| `GET /health` | connection probe, reconnect poll | none (no auth header) | HTTP 2xx = up (`{ok:true}` body is ignored). `net/room.ts:48-55` |
| `POST /desktop/token` | UI-07 | `{username, password}` plus `token` ONLY in register mode (presence of `token` = registration; `signin.ts:404-409`) | 200 `{token:string}` non-empty. 401 with `totpRequired===true` and non-empty string `ticket` -> second step. 401 otherwise: show `error` if string, else generic. Any other non-2xx (403 disabled/registration off, 429 throttled, 5xx): generic message, the server's text is NOT shown. Unparseable 200 or empty token: generic. Network exception: generic. `server/src/auth.ts:544-559` |
| `POST /desktop/token/totp` | UI-08 | `{ticket, code}` (ticket string, code string as typed) | 200 `{token}`. Otherwise `{error?, ticketAlive?}`; `restart = res.ok || ticketAlive !== true`. Server statuses: 401 bad code/expired, 429 throttled. `auth.ts:562-568` |
| `POST /desktop/signout` | UI-13, UI-14 | header `Authorization: Bearer <token>`, no body | 204 always; response ignored, errors swallowed. `auth.ts:572-576` |
| `GET /auth/oauth/config` | UI-09 | none | `{enabled:boolean, label:string}`; only `enabled === true` shows the button; label non-empty string else `single sign-on`; any failure or non-2xx -> no button. `oidc/routes.ts:208-210` |
| `POST /desktop/oauth/start` | UI-09 | body `{}` | 200 `{authUrl:string, deviceCode:string, intervalSeconds:number, expiresInSeconds:number, label}`; defaults 2 and 600 when not numbers; non-2xx -> show `error` if string else provider-start message (502 `{error}` when discovery fails). `routes.ts:239-259` |
| `POST /desktop/oauth/token` | UI-09 | `{deviceCode}` | 202 = pending (keep polling); 200 `{token}`; 401 `{error}` (denied/expired); 400 other. Transport exception = keep waiting. `routes.ts:263-274` |
| `GET /auth/oauth/link/status` | UI-44 | auth | `{enabled, label, linked, canDisconnect, disconnectBlockedReason:string|null, connectedAt}`. Any failure hides the block. `routes.ts:289+` |
| `POST /auth/oauth/link/start` | UI-44 | auth, no body | `{authUrl, deviceCode, intervalSeconds?, expiresInSeconds?}`; failure -> alert with `error` or `Could not start the connection — try again.` |
| `POST /auth/oauth/link/poll` | UI-44 | auth, `{deviceCode}` | 202 pending; 200 `{status:'linked'}`; else `{error}` shown as alert (default `The connection did not complete.`) |
| `POST /auth/oauth/link/disconnect` | UI-44 | auth | non-2xx -> alert `error` or `Could not disconnect.`; then re-fetch status |
| `GET /account/totp` | UI-45 | auth, no-store | `{enabled, pending, recoveryCodesLeft, hasPassword}`; failure hides block |
| `POST /account/totp/setup` | UI-45 | auth, `{}` | `{secret:string, qrSvg:string}` |
| `POST /account/totp/enable` | UI-45 | auth, `{code, password}` | 2xx `{recoveryCodes:string[]}`; else `{error}` |
| `POST /account/totp/cancel` | UI-45 | auth, `{}` | ignored |
| `POST /account/totp/disable` | UI-45 | auth, `{code, password}` | 2xx or `{error}` |
| `POST /account/totp/recovery` | UI-45 | auth, `{code, password}` | 2xx `{recoveryCodes}` or `{error}` |
| `POST /tv/screen`, `POST /tv/screen/clear` | UI-71 | see 3.15 | |
| `POST /art/avatar`, `POST /art/asset/<type>/<name>` | UI-46 (via editors) | see 3.8 | |
| `/admin/*` | zone-admin and zone-password widgets | see 3.10 | |

The TOTP and OAuth-link calls go through `serverFetch` (bearer attached). `/desktop/*`,
`/auth/oauth/config` and `/health` use a bare `fetch` with no auth header.

Error text rule for the token exchange: only a **401** body's `error` string is shown (and
`totpRequired` takes precedence over it). The TOTP step shows `error` from any status when present.

### 3.3 Status line

A single text element (`#status`, initially `connecting…`), later moved into the menu bar before ☰,
max-width 16rem, ellipsised. Exact strings and when (`OfficeScene.ts`):

| Text | When |
|---|---|
| `connecting…` | initial HTML |
| `connected` | right after `connect()` resolved and state bound (`:1051`) |
| `connected · <version>` | on `viewerIdentity` with non-empty string `version` (`:955`) |
| `session expired — signing in…` | auth error on join, desktop (`:1061`) |
| `session expired — redirecting to login…` | auth error, browser only (not reproduced natively) |
| `that zone is private — returning to the default zone…` | forbidden on a non-default zone (`:1075`) |
| `this zone is private` | forbidden on the default zone (also alert, see 6) |
| `connection failed: <error.message>` | any other join error (`:1091`) |
| `Click a floor tile to set where players arrive in this zone.` | arming "Set arrival point" (`:3729`) |
| `Arrival point set to (<col>, <row>).` | after the click (`:2219`) |
| `A zone name can’t be empty.` | rename with blank (note typographic apostrophe, `:3745`) |

The status line is never cleared by the client; the last write stays.

### 3.4 Room join contract (auth part only)

(The state schema and the other room messages belong to the wire spec.)

* Endpoint: HTTP origin with `http`->`ws` and `https`->`wss` (`room.ts:17-20`). Colyseus
  `joinOrCreate('world', {zone, arrive, zonePassword})`. `WORLD_ROOM='world'`, default zone
  `uponu` (`shared/src/protocol.ts:7,140`).
* Desktop auth: token read from the store on each `connect()`; if non-empty, `client.auth.token =
  token`, which makes the SDK send `Authorization: Bearer <sid>` on the matchmake POST and
  `_authToken=<sid>` on the WebSocket join query. The matchmake request is made with fetch
  `credentials: 'omit'`. No cookie jar exists or is needed.
* `arrive` is true only when the one-shot `pa-arrive` value equals the zone being joined (3.5).
  `zonePassword` is never supplied by any current call site (see 6.3, item 2).
* Error classification (`room.ts:57-88`), applied to the thrown error's lowercased `message`:
  * `zone-locked` if message contains `zone-locked`.
  * `forbidden` if message contains `forbidden`.
  * `auth` if neither of the above AND (`code == ErrorCode.AUTH_FAILED` (525 on Colyseus 0.17) OR
    `code == 401` OR message contains `unauthorized` OR contains `onauth`).
  * anything else: generic.
* Reaction (`OfficeScene.ts:1054-1093`):
  * auth -> status `session expired — signing in…`, then `desktopReauth()`: clear token, show
    Sign-in, reload app. Return.
  * forbidden and requested zone != `uponu` -> status `that zone is private — returning to the
    default zone…`, set `pa-last-zone = uponu`, set URL `zone=uponu`, reload app.
  * forbidden and zone is `uponu` -> status `this zone is private` and alert `This zone is private
    — ask its owner to add you to the access list or invite you in.`
  * zone-locked and everything else -> status `connection failed: <message>`; console error. No
    password prompt exists in the client.
* Leave handling (`:884-897`): on any room leave, silence race audio first. Close code **4100**
  (`KICK_CLOSE_CODE`) -> mark intentional, show Kicked, no reconnect. Otherwise, if not intentional
  and code != 1000 -> UI-18 reconnect curtain. Colyseus' own codes 4000, 4002, 4010 are NOT kicks.

### 3.5 Zone selection and travel

`currentZone()` (`:255-265`): query param `zone` if it matches `^[a-z0-9-]{1,32}$`; else
`localStorage['pa-last-zone']` if it matches; else `uponu`. Native equivalent: the process holds a
"current zone" that is initialised from a CLI argument, then the persisted last zone, then `uponu`.

`goToZone(zone)` (`:5239-5260`): ignore if not a zone id; set `leavingIntentionally` (so the socket
close is not treated as a drop); persist `pa-last-zone = zone`; write the session flag
`sessionStorage['pa-arrive'] = zone`; write `?zone=zone` into the URL; **reload the whole app** (a
fresh process-level reconnect: every zone is a separate room, state is discarded). The next
`open()` reads and deletes `pa-arrive`; `arrive = (value === zone)`. A native client may implement
this as "tear down the room and rejoin" rather than a process reload, but it must reproduce: Loading
overlay again, chat panel minimised again (chat always starts hidden), chat log empty, online list
closed, transient state reset, `arrive` true exactly once.

`zoneList` message: `{type:'zoneList', zones: ZoneConfig[], current: string}` (`SimRoom.ts:1146`).
Client keeps `zones` if a non-empty array; if `current` is a valid zone id, stores it as
`pa-last-zone` (the server may have resolved an unknown id to the default).
`ZoneConfig` fields the chrome reads: `id`, `label`, `private`, `locked`, `ownerId`, `pets`
(`string[] | null`; null = all), `arrive`. (`shared/src/protocol.ts:148+`)

Messages the zone UIs send (client -> server, name: payload):

| Message | Payload | Sent by |
|---|---|---|
| `requestZones` | none | opening Space panel |
| `editZone` | `{id, label}` or `{id, arrive:{col,row}}` | rename; arrival click |
| `deleteZone` | `{id}` | delete after confirm |
| `zoneSetOwner` | `{id, ownerId}` (ownerId = own id) | take ownership |
| `zoneSetPrivate` | `{id, private:boolean}` | privacy toggle |
| `zoneMembers` | `{id}` | opening zone settings |
| `zoneAclAdd` / `zoneAclRemove` | `{id, userId}` | access list |
| `zoneInvite` | `{id, userId}` | invite |
| `zoneInviteRespond` | `{zoneId, accept:boolean}` | invitee choice |
| `requestUserList` | none | zone settings / zone admins dialogs |
| `portalGo` | `{zone}` | portal picker |
| `setZonePets` | (sent from the pet editor, out of scope) | |

Messages received (all on the single room message type `'m'`, discriminated by `type`): `zoneList`,
`zoneMembers {id, owner, admins[], acl[]}` (Member = `{userId,name,isAdmin}`), `userList {users}`,
`zoneInviteSent {error?|targetUserId}`, `zoneInvitePrompt {zoneId, zoneLabel, fromName}`,
`zoneInviteAccepted {zoneId}`, `zoneInviteResult {byName, zoneLabel, accepted}`, `portalOptions
{zones:[{id,label}]}`, `zoneTransition {zone}` (calls `goToZone`). Unknown `type` values fall into
the asset bridge and are ignored if unrecognised (`OfficeScene.ts:1010-1049`).

### 3.6 Slash commands (UI-54..56) — exact registry

Registry (`shared/src/commands.ts:36-110`), in this order. `group` user/admin; `usage`; `summary`
(summaries use U+2019 in `track’s`; reproduce bytes exactly via fixture, 8.1):

| name | group | usage | summary |
|---|---|---|---|
| help | user | `/help [command]` | List available commands, or show help for one command. |
| race | user | `/race [easy\|medium\|hard\|stop]` | Start a race for everyone in a kart, on a track. Without one, drive around as long as you like. |
| season | user | `/season` | Show this track’s standings and the championship across every track. |
| afk | user | `/afk` | Toggle an "afk" marker over your avatar; it clears when you move or run /afk again. |
| users | user | `/users [all\|online]` | List users in your zone (★ = admin); /users all = every account (with zone/offline); /users online = everyone online. |
| add | admin | `/add <loginid> <password>` | Create a user account (password min 6 characters). |
| delete | admin | `/delete <loginid>` | Delete a user account and its avatar/prefs. |
| set-admin | admin | `/set-admin <loginid>` | Grant a user global admin rights. |
| remove-admin | admin | `/remove-admin <loginid>` | Revoke a user's global admin rights. |
| kick | admin | `/kick <loginid>` | Disconnect an online user (they can log back in). |
| admin-site | admin | `/admin-site` | Open the administration page (users, roles, room passwords). |
| matrix | user | `/matrix [@user:server]` | Open the Matrix chat panel (optionally start a direct chat). |
| reload | user | `/reload` | Reload the app, exactly like the browser's reload — also works in the desktop app. |

`delete`'s summary and `remove-admin`'s use ASCII apostrophe `'`. `findCommand(name)`: strip one
leading `/`, trim, lowercase, exact match. `commandsForGroup(isAdmin)` = all if admin else
`group==='user'`. `mayRunCommand(cmd,isAdmin)` = `cmd.group==='user' || isAdmin`.

Parsing (`chatUI.ts:211-223`), for a submitted line (already trimmed, non-empty):

1. Not starting with `/` -> `sendChat(text)`: room message `chat {text}`.
2. Else `parts = text.slice(1).trim().split(/\s+/)`; `name = parts.shift().toLowerCase()` (empty
   string if none); `args = parts.join(' ')` (**runs of whitespace collapse to one space**).
3. `name === 'help'` -> local help (below), never sent.
4. host `clientCommand(name,args,sys)` returning true -> handled locally.
5. `spec = findCommand(name)`; none -> system line `Unknown command: /<name>. Try /help.`
6. `!mayRunCommand(spec, isAdmin)` -> `/<spec.name> is for admins only.`
7. else room message `command {name: spec.name, args}`.

`isAdmin` for the group gate = `viewerIdentity.isAdmin` (`!!m.isAdmin`); the server re-checks.
The server replies with `{type:'system', text}` lines (e.g. `Unknown command. Try /help.`,
`/<name> is for admins only.`, race and user-admin feedback) which the client appends as system
lines (`:932`). Note the server's own unknown-command text differs from the client's.

`/help` (`chatUI.ts:241-251`): with argument `q` (trimmed, non-empty): `spec = findCommand(q)` (a
leading `/` is accepted); if none or not permitted -> `No such command: /<q without one leading />`;
else `<usage> — <summary>` (em dash U+2014 with spaces). Without argument:
`Commands: /a, /b, … Use /help <command> for details.` listing `commandsForGroup(isAdmin)` in registry
order, then host extras (none are registered by OfficeScene), each as `/name` joined by `, `.

Client-handled commands (`OfficeScene.ts:5640-5680`), evaluated BEFORE the registry check:

* `admin-site`: if not admin -> `/admin-site is for admins only.`; else open the admin overlay.
* `reload`: system line `Reloading…`, then reload the app (never sent to the server).
* `matrix`: if viewer identity not resolved -> `Still connecting — try again in a moment.`; arg
  (trimmed) non-empty and not matching `^@[^:\s]+:[^:\s]+$` -> `Usage: /matrix [@user:server]`;
  else load the Matrix client, open its window, and if an arg was given open a DM with it.
* All others (`race`, `season`, `afk`, `users`, admin user-management) go to the server.

TAB completion (`chatUI.ts:254-274`): only if the input starts with `/` and has no space yet. Prefix
= lowercase text after `/`. `matches` = permitted commands (registry+extras) whose name starts with
the prefix. 0 -> nothing. 1 -> input becomes `/<name> ` (trailing space). Several -> compute the
longest common prefix of the names; if longer than the typed prefix, set input to `/<lcp>`;
otherwise add a system line `Commands: /a, /b`.

### 3.7 Chat panel

Constants (`chatUI.ts`): input `maxLength 200` (UTF-16 units; the server re-truncates with
whitespace collapsed); placeholder `Press Enter to chat…`; history max 100 entries, consecutive
duplicates not re-added; log max 120 lines (oldest removed); idle fade: any activity sets
`activeUntil = now + 8000 ms`, a 250 ms timer sets opacity to 0.1 when idle, 1 when active (hover
and focus-within force 1; transition 0.8 s); at-bottom threshold 24 px for auto-scroll; resize
minimums width 220 px, max 90 % of window width; log height min 64 px, max 80 % of window height;
default width 24rem, log height 13rem; max-width `min(46vw, hud-gap - 1rem)`.

Behaviour:

* Starts **hidden every time** (closed, no persistence of open state). Opened by: the 💬 HUD
  button (toggle), pressing Enter anywhere when no INPUT/TEXTAREA/SELECT has focus and
  `canFocus()` is true (`canFocus` = arcade not open AND Matrix composer not focused). Opening
  clears the unread dot, resets the fade, closes the online list (`onOpen`). Closing: ✕ chip, or
  the HUD button while open.
* Input keys (all stop propagation so the game never sees typing): Enter: trim; if non-empty push
  to history and submit; clear input, reset history index; always `preventDefault`. ArrowUp: older
  history (saving the current text as the draft when starting), clamped at oldest. ArrowDown:
  newer; past the newest restores the draft; ignored at index -1. Tab: autocomplete. Escape: clear
  input, reset index, blur. Focus/blur call host hooks (the host releases pointer capture; native
  equivalent: suspend game key handling while the input has focus).
* Chat line from the server `{type:'chat', from, text, id, at}`: line = `HH:MM` (local time of
  `at`, or now) + ` ` + bold `from:` + ` ` + linkified text; and, if `id` is a number, a bubble
  over that avatar. History `{type:'chatHistory', messages:[{from,text,at,ambient?}]}` replays each
  through the same path (`from` default `?`, text default empty); history lines do NOT create bubbles.
* System line: italic, `HH:MM` + ` ` + text, always scrolls to bottom, never lights the unread dot.
  Text may contain `\n`; the line preserves whitespace (`white-space: pre-wrap`).
* Unread dot: a chat line arriving while the panel is hidden and not ambient adds `unread` to the
  HUD button: a 0.5 rem (10 logical px) yellow `#e7da00` circle with a `2px solid #0a0908` ring,
  offset `top:-4px; right:-4px` (corrected from "8 px"). Cleared on open. **History replay counts**:
  `chatHistory` goes through `addChatLine`, and the panel always starts hidden, so joining a zone
  whose history holds any non-ambient line lights the dot immediately. Native parity keeps that.
* Look (`chatUI.ts:415-452`): log surface `rgba(28,26,25,.72)` with the panel bevel, 1 rem text,
  line-height 1.35; sender name `#4998c0` bold; links `#4998c0` underlined; timestamp `#818586` at
  0.82 em; system line `#adb0b2` italic; input `#262422`, font 1.05 rem, placeholder `#818586`. The box
  is anchored `left: 0.5rem + dockL`, `bottom: --pa-hud-bottom (3.1rem)`, z 55. Hovering the box
  (mouseenter) also counts as activity for the idle fade.
* Resize grip (`chatUI.ts:318-361`): a 1.1 rem square at the box's **top-right** corner (cursor
  `nesw-resize`, `#818586` corner lines, `#4998c0` on hover). Dragging: width = start width + dx,
  log height = start height - dy (dragging up makes it taller); clamps as in the constants above;
  pointer capture on the grip; values written to `pa-chat-w` / `pa-chat-h` on release or cancel
  and re-applied (with `max-width`/`max-height` lifted) at construction.
* Linkify (`chatUI.ts:380-399`): regex `/(https?:\/\/[^\s<]+)/g`; for each match strip a trailing run
  of `[.,!?;:]+` out of the URL (kept as plain text after the link); link opens in the system
  browser, `target=_blank rel="noopener noreferrer nofollow"`. Only http/https. Everything else
  HTML-escaped (`& < > "`). Natively: segment the string the same way and render text spans plus
  clickable URL spans that call "open external" (3.13); never interpret markup.
* Outgoing rate limit and cleaning are the server's (700 ms between lines per client, whitespace
  collapsed, trimmed, 200 cap, `SimRoom.ts:1251-1260`): a client that sends faster is silently
  dropped, the local input still clears.

Bubbles (`OfficeScene.ts:5743-5810`): one bubble per anchor key (`c:<charId>` or `f:<col>,<row>`),
a new line replaces the old; text truncated to 120 chars (`slice(0,119)+'…'` when longer); lifetime
`clamp(2500 + 55*len, 5000, 12000)` ms; drawn max-width 14rem, light surface `#f7f5f2`, text
`#181614`, centred above the anchor (character: `y + sit - 32*h/32`, `sit = 6` when state is
TYPE; furniture: `((col + footprintW/2)*16, row*16 - 2)`); removed when expired or the anchor no
longer exists. `furnitureSay {col,row,text,from?}` requires numeric col/row and non-empty string
text, else ignored; adds an ambient chat line from `from.trim().slice(0,32)` or `Talking object`.

### 3.8 Settings panel

Opened from ☰ -> Settings (`setMenu('settings')`), which re-renders swatches and syncs inputs.
Structure, in order, with ids (a native implementation needs the same rows and rules, not the ids):

1. **User info** (logged-in only): `User ID` + login id code span + red `★ Admin` badge when admin.
2. **Display name**: text, maxlength 32, placeholder `(your login id)`, hint `Shown on your avatar.
   Empty = your login id.` On change: trim + cut to 32; logged in -> send `setUsername {username}`;
   anonymous -> remember in storage `pa-viewer-name` (or remove when empty) and send
   `setPlayerName {name}`; then rebuild name labels. While the field has focus, incoming updates do
   not overwrite it.
3. **Account** (logged-in only; block hidden otherwise):
   * New password (password field, maxlength 64, placeholder `min 6 chars`), button `Change
     password`: if `length < 6` alert `Password must be at least 6 characters.` and stop; else send
     `setPassword {password}`, clear the field, alert `Password changed.` (the server then drops
     all of this user's sessions and kicks them, `SimRoom.ts:1840-1845`: expect the connection to
     end with close code 4100 and a Kicked card, and the stored token to become invalid.)
   * Two-factor block (3.3b below).
   * Agent token: read-only text, `Copy` (clipboard), `Regenerate` (confirm `Regenerate your agent
     token? The old one stops working.` danger, confirm label `Regenerate`; send
     `regenerateAgentToken {}`; the server answers `{type:'agentToken', token}`); hint `Your
     agents authenticate with this token (--token); keep it secret.`
   * SSO link block (UI-44): hidden unless status `enabled`. States: waiting -> label
     `<label>: waiting for your browser…`, button `Cancel`, hint `Finish signing in to <label> in
     the tab that opened, then confirm the connection there.`; else `<label>: connected` /
     `<label>: not connected`; button `Disconnect` (disabled when linked and `!canDisconnect`) or
     `Connect <label>`; hint when linked = `disconnectBlockedReason` or `Signing in with <label>
     signs you in as <userId>.`; unlinked hint `Connect your <label> account and you can sign in
     with it instead of a password. Your avatar, agents and settings stay as they are.` Disconnect
     asks (danger) `Disconnect <label> from this account? You will sign in with your password
     again.` Connect: POST start, open `authUrl` in the system browser, poll `link/poll` every
     `max(1000, intervalSeconds*1000)` ms (default interval 2 s, expiry 600 s) until non-202; a
     transport failure continues; Cancel sets a flag and the pairing just expires server-side.
     Reaching the deadline ends the wait **silently** (no alert): the block simply returns to its
     unlinked state. A non-202 answer ends it; non-2xx shows the alert, then status is re-fetched.
4. **Your avatar**: preview (canvas of the avatar's front standing frame, height 4rem, width scaled
   by aspect), buttons `✨ Create` (closes menus, opens avatar creator), `✏ Edit` (disabled until
   the avatar art exists; opens the pixel editor on `me`; Back returns to Settings), `Save as
   template` (disabled until art exists; hidden unless `assetsAdmin`; prompts `Name for the new
   template:` default display name or `My Avatar`, maxLength 16, label `Save`; sends `avatarToTemplate
   {name}`). Hint `Your avatar is your own copy — editing or deleting a template never changes it.`
5. **Start from a template**: swatch row of every non-owned character skin (owned avatars
   `pa:<user>` are not offered), no random option; click sends `avatarFromTemplate {templateId}`.
6. **Agents' avatar**: swatch row with a leading `🎲` "Default (random skin)" tile; click sets the
   remembered skin (`pa-viewer-char`, or removed for random) and sends `setCharacter {skin, name}`
   (`skin` is `''` for random, `name` the current display name). Hint `Pick a skin to keep your
   agents' look consistent.` Selected swatch has a red border `#e2585a`.
7. Toggles: `Sound notifications` -> `setSoundEnabled {enabled}`; `Volume` slider 0-100, `input`
   applies locally, `change` sends `setAlertVolume {volume}` (0-1); `Show player names` ->
   `setAlwaysShowLabels {enabled}`; `Camera follows you` -> `setCameraFollow {enabled}` (also
   re-engages follow immediately); `Web pages open as an overlay` -> `setIframeOverlay {enabled}`
   (and re-opens a currently open iframe in the new mode). Hint `On: a window over the world. Off:
   a column beside it, and the world makes room.`
8. **How you arrive and leave**: segmented buttons from `WARP_STYLES` in order `Matrix, Beam,
   Phoenix, Implosion, Smoke, Fold` (ids `matrix, beam, phoenix, implode, smoke, fold`); click
   sends `setWarpStyle {style:id}`, local selection updates immediately. Hint `Everyone sees this
   one — it plays on your avatar and on your agents.` (Durations 0.7, 0.8, 1.0, 0.65, 0.55, 0.45 s
   belong to the render spec.)
9. **Your helmet**: first swatch `data-helmet=""` ("Your own colours", dashed), then 60 swatches =
   12 shells x 5 patterns, order shell-major (`shared/src/office/race/helmets.ts:42-73`); id =
   `<shell>-<pattern>`; shells (id, shell, trim): cherry #c51a1b/#f1efec, midnight #26386f/#e7da00,
   sun #e7da00/#141312, moss #5aa348/#f1efec, amber #d47a1e/#141312, plum #8a4cc0/#f1efec, lagoon
   #2fb3c0/#141312, blossom #d6629e/#f1efec, chalk #f1efec/#c51a1b, soot #242220/#e7da00, rust
   #7c2634/#d47a1e, mint #7fbf6a/#26386f; patterns plain, stripe, twin stripe, halves, spots
   (labels `<Shell> <pattern>`, e.g. `Cherry twin stripe`). Swatch backgrounds are CSS gradients:
   stripe = vertical bands shell 0-38 %, trim 38-62 %, shell 62-100 %; twin = shell 0-22, trim
   22-34, shell 34-66, trim 66-78, shell 78-100; halves = bottom half shell, top half trim; spots =
   two trim circles r=22 % at (32 %,32 %) and (70 %,66 %) over shell; plain = shell. Click sends
   `setHelmet {helmet}`. Hint `What everyone sees of you from above once you are in a kart. The
   first one takes the colours of your own avatar.` Geometry (`paSkin.ts:135-141`): the swatches
   wrap in a `#141312` well (padding 0.35 rem, gap 0.3 rem); each is a 1.5 rem circle with the
   standard border; the "own colours" one is `#242220` with a dashed `#818586` border; hover =
   `2px #4998c0` outline, selected = `3px #c51a1b` outline, offset 1 px. Each swatch has
   `title`/accessible name = its label. The warp segmented control is `.pa-seg` (`#141312` well,
   selected segment `#37342f` white text). Swatch rows (items 5-6): 2 rem x 4 rem tiles, pixelated,
   `#141312` background, selected = border `#e2585a`; each tile's tooltip is `skinLabel(c, tpl)`.
10. **Check for updates** (desktop; button + status line; exact flow and strings in 3.20) and
    **Change server** (desktop; confirm text in 3.20) — UI-51, UI-84,
    UI-14. Both buttons are full width; status line hidden until written.

Visibility: whole Account block and User info only when `myUserId` is non-empty. `assetsAdmin =
!myUserId || isAdmin`. `zoneEditAdmin = assetsAdmin || myZoneAdmin`.

`settingsLoaded` (server -> client, `SimRoom.ts:760`): `{type, soundEnabled, alwaysShowLabels,
alertVolume, cameraFollow, iframeOverlay, warpStyle, helmet, kartSpec}`. Apply: `soundOn =
soundEnabled !== false` (so absent = on); `volume = typeof alertVolume === 'number' ? it : 1`;
`alwaysShowLabels = !!`; `cameraFollow = !== false`; `iframeOverlay = === true`; `warpStyle` only if
a known id; `helmet` only if `''` or a known id; `kartSpec` only if non-empty string. Then push into
the audio gate and refresh controls and labels.

`viewerIdentity` (server -> client, `SimRoom.ts:736`): `{type, userId, username, isAdmin, role,
zoneAdmin, agentToken, characterSkin, playerSkin, playerId, version, protocol}`. Apply, in this
order of effect: `myUserId = userId ?? ''`; `identityResolved = true`; kick off Matrix auto-start;
refresh online list ("you" marker); `isAdmin = !!`; `myRole = role ?? 'user'`; `myZoneAdmin = !!`;
`agentToken = agentToken ?? ''`; display name: logged in -> `username ?? ''`, anonymous -> only if no
local override; `playerId` number -> `myPlayerId`; `version` -> status line; **protocol check**
(3.4b); `playerSkin` string -> `myAvatarId`; anonymous with a name -> `setPlayerName`; adopt
`characterSkin` as `mySkin` only when the viewer has none locally; then admin visibility, re-render
the ☰ panel if it is open, sync settings inputs, helmet mark, swatches. Other handlers: `playerSpawned
{playerId}` sets/clears `myPlayerId` (anonymous viewers re-send their name); `agentToken {token}`.

**3.3b TOTP settings block** (`totpSettings.ts`): hidden unless `GET /account/totp` succeeded. Label
`Two-factor sign-in: on|off`; buttons `Set up` (off; disabled when `!hasPassword`), `New recovery
codes` and `Turn off` (on). Hint: no password -> `Set a password first — two-factor protects
signing in with it. Single sign-on uses your provider’s own.`; on -> `Signing in with your password
also asks for a code from your authenticator app. <n> recovery code(s) left.` (singular when n==1);
off -> `Ask for a code from an authenticator app (Aegis, Google Authenticator, 1Password, …) whenever
you sign in with your password.` Setup: POST setup; missing `secret`/`qrSvg` strings -> alert
`error` or `Could not start the setup.`; then loop a form dialog: message `Scan this with your
authenticator app (or type the key below it), then enter the 6-digit code it shows and your
password.`, fields Code (placeholder `123456`) and Password, confirm `Turn on`, extra = QR (200x200
white-backed image rendered from the SVG as an image, never parsed as markup) plus the secret in
groups of four separated by spaces (`replace(/(.{4})/g,'$1 ')`, trimmed); on cancel POST `cancel`
and stop; on success show recovery codes; on failure loop with the server `error` or `That did not
work — try again.` Turn off: `Turn off two-factor sign-in? Your password alone will sign you in
again.` (danger, `Turn off`). New codes: `Replace your recovery codes? The old ones stop working.`
(`Replace`). Recovery-codes dialog: `Your recovery codes — each one works once, if you lose your
phone. Keep them somewhere safe; they will not be shown again.\n\n<codes joined \n>`, buttons
`Copy and close` / `Close`. Field limits: password maxlength 128, code maxlength 16.

### 3.4b Version gate

`checkProtocol(serverProtocol, own=31, serverVersion?)` is called on every `viewerIdentity`
(`versionGate.ts:103-114`). Silent if `serverProtocol` is not a number or equals `own`. Otherwise
the chip is raised once (later calls are ignored while a reason is set) with reason `protocol:
server <S>, this build <O>` plus ` · server <version>` when known, and standing = `behind` if
`serverProtocol > own` (browser: always behind), else `ahead` (desktop only). `reportStateMismatch(what)`
raises it with reason `undecodable state: <what>` and standing `unknown`.

Chip (`pa-btn pa-update`, red primary style, glyph `⬆`, label text) is hidden until raised.
Label/tooltip by state (desktop):

* `ahead` -> label `Server old`; tooltip `The server is running an older protocol than this app (<detail>). Characters and furniture may be drawn wrongly. This app is already the newer build — the server is what needs updating, so there is nothing to install here.` Click does nothing.
* feed said no newer package (`feedHasBuild === false`) -> label `Mismatch`; tooltip `This app and the server speak different protocol versions (<detail>). Characters and furniture may be drawn wrongly. No newer app package is published yet, so there is nothing to install — click to check again.`
* otherwise -> label `Update`; tooltip `This app and the server speak different protocol versions (<detail>). Characters and furniture may be drawn wrongly — click to update and restart.`

On raise with standing != `ahead` (desktop, once): `updates.check()` quietly; `available` ->
`feedHasBuild=true`, `none` -> false, other results leave unset. Click (desktop, not ahead, not
already running): label `Checking…`; `unsupported` -> fail `Not possible here: <reason>`; `error` ->
`Update check failed: <error>`; `none` -> feedHasBuild=false and fail `No newer package published
yet (the feed offers <version>)`; `available` -> label `Downloading…`, which each progress event
then REPLACES with just `<round(percent)> %` (no "Downloading…" prefix; the progress listener is
live from the start of the click), then `download()` (failure `Download failed: <error|unknown error>`), label `Restarting…`,
`install()`. `fail(m)` resets label to `Update` or `Mismatch` (when the feed said none), sets tooltip
`<m> — click to try again.` and re-enables. If the updater API is absent: `This app version cannot
update itself yet`. A thrown exception anywhere in the run is `fail(<error.message>)`. The chip is
`disabled` while a run is in flight (a second click is ignored). `askFeed` (the quiet pre-check) runs
at most once per process (`feedHasBuild !== null` short-circuits) and is skipped for `ahead`; a
thrown check leaves `feedHasBuild` null. Browser build (not reproduced): label always `Update`,
tooltip `This tab is running a different build than the server (<detail>), usually a cached one.
Click to reload.`, click reloads.

Native note: the updater here is electron-updater against a GitHub release feed. The native client
needs its own update source; until one exists the chip's click path must at least show the
`unsupported` explanation. Record this in OPEN.md (6.3 item 5).

### 3.9 Menus, panels, help

**Menu bar** (`#pa-menubar`): fixed, top 0.6rem, left `0.75rem + dockL`, right `0.75rem + dockR +
sidePanelW`, z 60, flex, gap 0.55rem. Order and content (`OfficeScene.ts:3011-3140`):
`🔊 Audio` (with a live dot, `live` while a call is connected), mic button `🎤` (hidden until a call
is connected; `danger` style and title `Unmute your mic` when muted, else `Mute your mic`; contains
a 5-bar equaliser fed by mic level 0..1), `🎧 Mumble` (only when Mumble is supported = desktop),
`✉ Matrix` (disabled with title `Connecting…` until an identity exists, else `Matrix chat`; carries
an unread badge `99+` cap, hidden at 0. "An identity exists" is precisely `matrixIdentity() !== null`:
the server's `viewerIdentity.userId` once it has arrived, OR — before that / during a pixel-server
outage — the single pixel user id that has a stored Matrix session on this device; with zero or two+
stored sessions it stays disabled until `viewerIdentity`. When `viewerIdentity` later names a
different user than the one Matrix was started under, the Matrix client is torn down, the unread
count reset to 0 and it is restarted (re-opened if it was open). The unread count is also pushed to
`setUnreadCount` (3.13) on every change, including before the bar exists), divider,
`🚪 <current zone label> ▾` (text `Zone` until the first `zoneList`; then the label of the current
zone, or the bare zone id if the list does not contain it), `🌐 Space`,
`🎨 Assets` (only if `assetsAdmin` and toolbar not collapsed), spacer, update chip, status line,
`☰` (title `Menu`), and on desktop `🛠` (title `Toggle developer tools`) and `✕` (title `Close
app`, class `pa-close`, hover = danger colours). Space and Assets are hidden while the toolbar is
collapsed.

**`setMenu(menu)`** (`:2888-2934`): `menu ∈ {audio, zone, space, assets, time, more, settings,
help, null}`. (1) if the character editor is open, ask it to confirm leaving unsaved edits; a "no"
aborts the whole change; (2) close the editor; (3) show exactly the matching popover, hide the rest;
(4) button `active` classes: audio, zone, space, assets by id; ☰ is active for `more`, `settings`
and `help`; the time panel's own `setOpen`; (5) side effects: `zone` -> render zone list; `space`
-> send `requestZones` and render; `assets` -> render; `more` -> render; `settings` -> render
swatches and sync inputs. Toggle rule: clicking an active button sets `null`. The ☰ button toggles
`null` if any of `more|settings|help` is current, else `more`. Matrix and Mumble are NOT menus: they
are docked windows that neither close menus nor are closed by them.

**Outside click** (`:4772-4800`): a pointer-down whose target is not inside the bar, any popover panel
(audio, mumble, matrix, zone, space, assets, time, more, settings, help), or the elements
`pa-chars, pa-furn, pa-floor-ed, pa-c-import, pa-modal, pa-dialog-back, pa-zpets, pa-cc` calls
`setMenu(null)`.

**Popover geometry**: `pa-panel` fixed, top 3.7rem, width 24rem, max-height `100vh - 4.7rem`,
scroll, left panels at `0.75rem + dockL`, right panels at `0.75rem + dockR + sidePanelW`, max-width
`max(20rem, min(94vw, hudGap - 1.5rem))`, z 60; docked windows 56; chat/online/HUD strip 55; action
iframe 130; curtains 200 (menu bar and non-window popovers rise to 201 while a curtain is up);
loading overlay 40; dialogs top layer. Complete z list (added by review): perf overlay 300;
curtains 200/201; action iframe 130; zone-pets editor 85; portal picker 80; menu bar and popovers
60; chat resize grip 57; docked windows 56; chat box, online list and HUD strip 55; tooltip 50; chat
bubbles 46; name labels 45; loading overlay 40; the `#status` line 10 before it is moved into the
bar. Bar button states (`paSkin.ts:54-89`): `.active` = white text plus a 3 px `#7fbf6a` bar under
the button (inset 8 px each side); `.danger`/`.warn` overlay the icon with a red circle-and-slash
(that is the muted-mic look, which is why the close button deliberately is not `.danger`); the
Audio live dot is a 0.5 rem circle `#525556`, `#5aa348` with a 6 px glow when live; zone caret
`#7f859c`. Left popovers: Audio, Travel, Space, Assets, Matrix; right:
Menu, Settings, Controls (Help), Mumble, Time Clock.

**☰ panel** (`:3258-3318`): who-am-i (logged in): `<display name or login id>` with `★ Admin` tag,
and `@<login id>`; rows (icon + label + optional right-aligned sub): when collapsed `🌐 Space` /
`Zones`, and (if `assetsAdmin`) `🎨 Assets` / `Chars · Furniture`; `⚙ Settings`; `❓ Help`; if admin
`🛡 Admin site`; if logged in `🚪 Log out` (danger style; desktop -> sign-out flow UI-13); a rule;
`▤ Collapse toolbar` / `▤ Expand toolbar` with sub `tools into ☰` / `show all buttons`. Collapse
state is in-memory only (not persisted).

**Zone list** (`🚪`): one row per zone `🚪 <label>`, current zone highlighted `#e7da00` with sub
`● here`, others sub `Go` and clickable -> `goToZone`.

**Space panel** (`renderZonesPanel`): first line `You: <★ name (admin) | name | anonymous viewer>`;
a row per zone: name (+ ` 🔐` if private) with a small line `<id> · 🐾<n|all>`, then `● here` or a
`Go` button, then controls: `🐾` pets editor and `✎` rename if `assetsAdmin` or (current zone and
`myZoneAdmin`); `✕` delete if same condition and id != `uponu`; `👤` zone admins if `assetsAdmin` or
owner; `⚙` privacy & access if owner (`ownerId === myUserId`); `👑` take ownership if `assetsAdmin`
and the zone has no `ownerId`. Footer button `📍 Set arrival point (this zone)` if `zoneEditAdmin`:
closes menus, arms a one-shot "next floor click sends `editZone {id, arrive:{col,row}}`" and writes
the status line (3.3). Delete confirm: `Delete zone "<label>" and its layouts?` (danger, `Delete`).
Rename prompt: `Rename zone "<label>":` default label, maxLength 32; blank after trim -> status
`A zone name can’t be empty.`; else `editZone {id, label}`. All of these are UX gates; the server is
authoritative.

**Zone settings dialog** (`onZoneMembers`): title `Zone settings — <label>`, no extra buttons. Fields:
Privacy toggle button (`🔐 Private` primary / `🔓 Public`, optimistic, sends `zoneSetPrivate`), hint
`Only the access list above (plus the owner, zone-admins and global admins) may enter.` / `Anyone
can enter.`; Who has access: rows `👑 owner`, `🛠 zone-admin (edits the layout)`, `✓ access list`
(with `Remove` -> `zoneAclRemove`), or `No one has special access yet.`; add input (login id,
maxlength 32, autocomplete) + `Add to access list` (`zoneAclAdd {id,userId}` with `cleanName`);
Invite input + `Invite` -> `zoneInvite`, message `Inviting <id>…`; entry password widget
(`🔒 locked` / `— not locked`; `🔑 Set new password…` opens a password field with 👁/🙈, `🎲
Generate`, `Set`, `Cancel`; `✕ Clear lock` disabled when unlocked) which calls `PUT
/admin/zone/<id>/password {password}` (empty = clear), answer `{locked}`. Errors print `<Action>
failed: <error>.` in `#f0a6a2`. `zoneInviteSent {error}` -> `That user is not online right now.` when
error is `not online`, else `Could not invite: <error>.` (red `#f0a6a2`); success `Invite sent to
<targetUserId>.` (green `#7fbf6a`). Zone-admins dialog (`Zone admins — <label>`): list from `GET
/admin/zone/<id>/admins`, `Revoke`, input + `Grant`; copy `Zone admins may edit this zone's layout`.
Invite prompt for the invitee: confirm `<fromName|Someone> invites you into their zone “<label>”.
Join now?` label `Join`, answer `zoneInviteRespond`. Result line: `<byName|They> joined “<label|your
zone>”.` / `declined your invite to “…”.` (typographic quotes). `cleanName(input,max)`
(`shared/src/protocol.ts:257`): collapse whitespace, trim, cut to `max` UTF-16 units, drop a trailing
lone high surrogate.

**Help panel** (`Controls`): sections in order — Move & camera; Chat; Zones & travel; Voice;
Conferencing & meetings; Arcade; Your account; Menu (☰). Each section: uppercase group label, then
rows of `<kbd key>` (link colour `#4998c0`) and a description, in a 9.5rem / 1fr grid. The complete
text is the literal table at `OfficeScene.ts:3341-3430` and MUST be ported verbatim (it is the
fixture in 8.1). Note: it lists `/race`, `/race stop`, F8, Tab, ↑/↓ and says Esc leaves chat; a
native build that adds or removes a binding must edit this table in the same change.

### 3.10 Admin REST (used by the zone widgets; the full admin overlay is out of scope)

Base `{origin}`; the zone widgets use `adminApi` (`client/src/admin/api.ts:147-231`) with the bearer
(`req()` at `api.ts:147-166`: desktop sends `Authorization: Bearer <token>` from `authHeaders()`, `credentials: 'omit'`, `cache: 'no-store'`, JSON bodies; result `{ok, status, data, error}` with `error` = the body's `error` on non-2xx, and a transport failure gives status 0). Routes used by chrome: `GET /admin/zone/:id/admins` -> `{admins:[{userId,name,isAdmin}]}`;
`POST /admin/zone/:id/admins {userId}`; `DELETE /admin/zone/:id/admins/:userId`; `PUT
/admin/zone/:id/password {password}` -> `{locked}`. The overlay opened by `/admin-site` and the
☰ `🛡 Admin site` row additionally uses `/admin/whoami`, `/admin/users` (GET, POST
`{loginId,password,role}`, PATCH/DELETE `/:id`), `/admin/zones`, `/admin/zone/:id/{private,owner,
members,acl,acl/:userId}`, `/admin/oidc`, `/admin/meeting-rooms`, `/admin/arcade/*`,
`/admin/talking-quotes`. A native admin overlay is a separate deliverable; until it exists
`/admin-site` for an admin must say so (6.3 item 4).

### 3.11 Docked windows, layout variables, action iframe

Three CSS variables define the game column and everything anchored to it (`index.html:27-60`):
`--pa-dock-l`, `--pa-dock-r` (open docked windows' widths in px; unset = 0) and
`--pa-side-panel-w` (open iframe column, in `vw`; unset = 0). Game area: `left = dockL`, `right =
dockR + sidePanelW`, ease 0.18 s. `--pa-hud-gap = 100vw - dockL - dockR - sidePanelW`. Root font
size (UI scale) `--pa-ui-px: 20px`, fixed, not viewport-relative: **1 rem = 20 logical px**.

`DockWindow` (`ui/dockWindow.ts`): side left or right; stored keys `<key>-open` (`'1'`/`'0'`) and
`<key>-w` (px) with keys `pa-mx-win` (Matrix, left, default 26 rem, min 20 rem, `compactBelowRem
23`) and `pa-mb-win` (Mumble, right, default 24 rem, min 18 rem default, `compactBelowRem 21`).
Width = `clamp(desired, min = minRem*rem, max = max(min, 0.34 * windowWidth))`, re-evaluated on
window resize ("reflow" gives width back when the window grows). Drag grip on the inner edge (0.45
rem wide, red on hover/drag); left window: dx grows it, right window: dx shrinks it; width is
stored on release. Open/close sets or removes the variable. A window that was open at last quit is
re-opened at start (`wasOpen`). `compact` class toggles when width < `compactBelowRem`.

Action iframe (`actionReady {kind:'iframe', url}` -> `openActionIframe(url, {overlay})`): refuse
unless `typeof url === 'string' && url.startsWith('https://')`; closes any previous one; Side mode
(default): fixed right column width `clamp(35 default, 15, 70) vw` sets `--pa-side-panel-w`;
overlay mode (setting `iframeOverlay`): centred 80 vw x 80 vh, no variable. Header bar shows the
URL (ellipsised) and `✕ Close`; Esc closes; the page is sandboxed with `allow-scripts
allow-same-origin allow-forms allow-popups`. Toggling the setting while open re-opens the same URL
in the new mode (`reopenActionIframe`). **Needs an embedded web view in the native client**; where
the platform cannot embed one, the documented fallback is opening the URL in the system browser
(record in OPEN.md, 6.3 item 6).

### 3.12 Input bindings owned by chrome

Keyboard (`setupKeyboardMovement`, `OfficeScene.ts:2375-2510`; Help panel is the user-facing copy).
A key is **blocked** (ignored) when Ctrl, Meta or Alt is held; or the viewer has no avatar
(`myPlayerId === null`); or the arcade overlay is open; or the focused element is an input, textarea,
select or contenteditable; or the Matrix client owns focus. Shift does not block. Bindings use
physical key codes (`event.code`), not characters: `KeyW/ArrowUp`, `KeyS/ArrowDown`, `KeyA/ArrowLeft`,
`KeyD/ArrowRight` -> hold-to-move; the most recently pressed key wins, releasing it resumes the
previous; auto-repeat ignored; losing window focus releases everything. In a kart the same keys
send `kartInput {throttle∈{-1,0,1}, steer∈{-1,0,1}}` (W/Up = +1 throttle else S/Down = -1; D/Right =
+1 steer else A/Left = -1); on foot they send `playerDir {dir}` (`dir` a `Direction` number or null
on release); both are sent only when the value changed. `KeyE`: `kartBoard {}`. `Space` (only while
in a kart): `useKartItem {}`. `KeyC`: `playerSit {sit: !currentlySitting}`. `KeyM`: toggle mic of the
active call (only if in a call). `Enter`: opens chat (see 3.7). `F8`: perf overlay. `Escape`: closes
the action iframe; in chat clears and blurs.

Details the first draft left out (review): `keyup` is **never** gated — releasing a held movement key
always removes it and re-flushes, even if a field gained focus meanwhile, so a key can never stick.
`KeyE`, `Space`, `KeyC`, `KeyM` ignore auto-repeat and are gated like movement; `KeyE` also resets the
"last sent" memory of both `playerDir` and `kartInput` so the next movement state is re-sent after
boarding or leaving. "Sitting" for `KeyC` means the own pawn's state is `SIT` (`TYPE` counts as not
sitting). In a kart, flushing sets the last walk direction to unknown so that stepping out re-sends
`playerDir`. `F8` is checked on the window `keydown` listener of the idle-waking code with **no**
repeat filter and no focus gate, except that the chat input stops propagation (F8 does nothing while
typing in chat). `?perf` with any non-empty value turns the overlay on at start (natively: a CLI flag
or environment variable; record which in OPEN.md).

Pointer: wheel zoom = `baseZoom *= (dy>0 ? 0.9 : 1.1)`, clamped `[minZoom, 14]`, pivoting on the
cursor (the world point under it stays under it); left-drag pans the camera (a drag moves the camera
only after the pointer has travelled more than 10 px (Manhattan) from the press, which also marks
the gesture "not a click" and detaches the follow camera; any button drags, the right one too);
hovering a character sets `hoveredId` and the canvas cursor to `pointer` (else `default`); click
rules: clicking a character toggles its selection (single click; works without an avatar), and any
click that hits no character clears the selection; otherwise a left click on an actionable thing (an Action tile, an
appliance, a seat) acts at once (`actionApproach {col,row}`, `applianceApproach {col,row}`,
`playerSitAt {col,row}`; a meeting-room action toggles the conference instead), a left click on
plain floor needs a **double click** to send `playerMove {col,row}`; a double click on something
already acted on is swallowed; a free own kart needs a double click (`kartApproach {kartId}`);
right click sends `playerWarp {col,row}`. Double-click detection: browser `detail >= 2` if present,
else same-spot (Manhattan <= 20 px) within 350 ms. While "set arrival point" is armed the next left
click sends `editZone` and is consumed. Clicking the world blurs any focused HTML field so WASD works
again. Context menu on the canvas is disabled. (World hit testing and the camera belong to the
render/input spec; the above is the UI-visible contract.)

### 3.13 Desktop shell surface the chrome consumes

The preload API (`client/src/desktop/bridge.ts:224-261`, `desktop/src/ipc.ts`). The native client
implements these as internal functions (no IPC):

| API | Behaviour to reproduce |
|---|---|
| `getServerUrl/setServerUrl/clearServerUrl` | persisted in config file key `serverUrl` (5) |
| `getToken/setToken/clearToken/keychainAvailable` | OS keychain; `setToken` refuses (throws) when no keychain, never plaintext; unreadable/undecryptable = absent |
| `probeServer(url)` | declared in the API, **not used by any screen** (the probe is `isServerUp()` from the renderer); implement as `GET /health` |
| `closeWindow` | quits the app, unless the user enabled tray "Close button hides to tray" (config key `closeToTray`, default off) |
| `toggleDevTools` | no direct equivalent natively; map to a log/diagnostics window or make a documented no-op (the 🛠 button may be omitted if so; record in OPEN.md) |
| `reload` | restart the connection flow from the top (boot routing again) |
| `notify({title, body, silent})` | OS notification (used only by Matrix and Mumble, not by the world chat: world chat never raises one) |
| `setUnreadCount(n)` | tray and dock/launcher badge with the Matrix unread count; called on every change including 0 and before the HUD exists |
| `window.open(http(s) url)` | open in the system browser; every other scheme ignored (`openExternalIfWeb`, `main.ts:506-513`); in-window navigation to a non-app origin is likewise sent to the browser |
| `pickScreenSource`, `mumble.*`, `timeTracking.*`, `updates.*` | owned by other subsystems; `updates.*` is described in 3.8 |

Window: initial size 1280x800, background `#14161c` (Phaser canvas colour `#14161c`, scene camera
`#171514`), no native menu bar, single-instance. Linux keychain: Secret Service via libsecret.

### 3.14 Online list and HUD strip

`onlineUsers` (server -> logged-in clients, broadcast on presence change): `{type:'onlineUsers',
users:[{userId, name, zone, zoneLabel, isAdmin, voice}]}` sorted by name then userId. Panel title
`Online (<n>)` (n = count, updates even while closed). Rows: this-zone rows first (stable partition
of the server order); each row: green dot `#7fbf6a` if `zone === currentZone` (tooltip `In this
zone`) else grey `#818586` (`In another zone`); name = `name + ' ★' if isAdmin + ' (you)' if userId
== myUserId` (tooltip userId); optional second line `🎧 <voice>` (tooltip `In Mumble — <voice>`)
when `voice` non-empty; right-aligned dim small zone label (max 7rem, ellipsised). Empty list:
italic `Nobody online.` Panel 18rem wide, list max-height 16rem, hidden by default, 👥 HUD button
(title `Who is online`) toggles; opening re-renders and closes chat; chat opening closes it.
Panel title bar close tooltip `Close online list`. Chat HUD button: `💬`, title `Chat`.

HUD strip: fixed bottom-left, `left = 0.5rem + dockL`, `bottom = 0.5rem`, gap 0.4rem; each button
2.2rem square, `#262422`, border `2px solid #0a0908`, bevel (3.16); `on` = `#37342f` white text;
panels above it at `bottom: 3.1rem` (`--pa-hud-bottom`). Buttons in registration order: chat first,
online second.

### 3.15 Dialogs and world-message dialogs

Primitives (`ui/dialog.ts`) — all modal, centred, backdrop `rgba(0,0,0,.55)`, panel `max-width
24rem`, above every other layer:

* `confirmDialog(message, {confirmLabel='OK', cancelLabel='Cancel', danger})` -> bool. Enter =
  confirm, Esc/backdrop = cancel, initial focus on the confirm button; danger changes confirm
  colours only.
* `alertDialog(message)` -> single `OK`; Enter, Esc, backdrop all dismiss.
* `promptDialog(message, default, {maxLength, confirmLabel})` -> string or null; input focused and
  selected; Enter confirms; empty string is a valid answer.
* `passwordPromptDialog` -> input + 👁 (toggle visibility, title `Show password`/`Hide password`)
  + 🎲 (`generatePassword()`: 12 chars from `ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789`
  using a CSPRNG, byte `% 54`; also shows the text).
* `formDialog(message, fields, {confirmLabel, cancelLabel, danger, error, extra})` -> record or
  null; `error` rendered above the fields in `#f6cdd4`; fields rendered label-left; first field
  focused.

Message text is plain text, `white-space: pre-wrap` (newlines honoured).

Primitive details added by review (`ui/dialog.ts:40-364`):

* Layout order inside the box: message, then (formDialog only) `extra`, then the `error` line, then
  the fields/inputs, then the footer. Footer buttons are right-aligned in the order **Cancel, then
  confirm**. Box: `#1c1a19`, padding 1.1 rem x 1.2 rem, radius 0.6 rem, panel bevel; message 1.05 rem,
  line-height 1.4. Confirm button primary red (`#c51a1b`, bevel `#e2585a`/`#5c0f10`), or with
  `danger` `#7c2634` text `#f1d0d6` (bevel `#b34a5a`/`#45111a`).
* **Enter is a window-level listener**, not a key on the focused button: while a primitive is open,
  Enter anywhere confirms it (with the current input values), even when keyboard focus is on
  Cancel. Escape is the dialog's `cancel` event = dismiss. Backdrop = a click whose target is the
  full-screen element itself.
* Several primitives can be open at once; each registers its own Enter listener, so one Enter
  resolves every open primitive (stacking only happens with the admin overlay or paDialog, both in
  the top layer, where the newest is topmost and the others inert).
* `alertDialog(message, {confirmLabel='OK'})`.
* `promptDialog` input: text, `maxLength` when given, initial value selected; returns the raw,
  untrimmed value.
* `passwordPromptDialog(message, {confirmLabel, cancelLabel, maxLength})`: input `type=password`,
  autocomplete `new-password`; 👁 toggles type and swaps to 🙈 / title `Hide password`; 🎲 (title
  `Generate a password`) fills a generated password AND reveals it (type text, 🙈). Initial focus on
  the input.
* `formDialog` fields: `{name, label, type: text|password, autocomplete, inputMode, placeholder,
  maxLength}`; each row is `label` (muted `#adb0b2`, 0.9 rem) then input; returns `{name: value}` for
  every field, untrimmed.

`openPaDialog({title, body, buttons[], onCancel, onClose, dismissable})` (`ui/paDialog.ts`): one at
a time (opening closes the current); panel 22rem; footer buttons right-aligned, automatic `Cancel`
unless `dismissable:false`; header `✕`; Esc and backdrop-click cancel; a button handler returning
`false` keeps it open, anything else closes; `close` fires `onClose` exactly once; `paDialogOpen()` /
`closePaDialog()` exist for the arcade. Opening a second dialog from a button handler must return
`false` from that handler, else the auto-close kills the new one (meeting-room "+ New room" does).

World-message dialogs:

* **Portal picker** (`portalOptions {zones:[{id,label}]}`; ignored if empty): fixed centred card
  min-width 12rem, `🚪 Travel to…`, one button per zone sending `portalGo {zone:id}` then closing,
  a `Cancel`; replaces any existing one; remembers the avatar tile and closes itself the first
  update where the avatar is no longer on it. Server then sends `zoneTransition {zone}` -> `goToZone`.
* **Meeting rooms** (kiosk Actions; `actionReady kind:'meetingManager'` -> send `meetingRoomList`
  and remember the kiosk tile; `meetingRoomList {rooms:[{slug,label,expiresAt,hasPassword,expired}]}`
  opens `Your meeting rooms (<n>)`; ignored if no kiosk remembered): each row label (or first 8 of
  slug) + `🔒`, `expires <localeDate>` or `expired`, `Copy link` (copies `<origin>/meet/<slug>`; the
  native build must use the **server origin**, `location.origin` in the desktop build would be
  `app://`, a TS bug, see 6.3 item 7; button shows `✓ Copied` 1.5 s), `Delete` (click-to-arm:
  becomes red `Confirm?`, second click sends `meetingRoomDelete {slug}`; `meetingRoomDeleted {slug,
  error?}` removes the row or disarms). `+ New room` opens: select `Expires after` {1 day=1, 7 days
  (default)=7, 14, 30, 3 months=90, 6 months=180}, password (optional, maxlength 128, 👁 and `🎲
  Generate`), client floor 8 characters with inline error `Password must be at least 8 characters
  (or leave it empty).`; `Create` sends `meetingRoomCreate {col,row,ttlDays,password?}`; answer
  `meetingRoomCreated {slug}|{error}`: error -> alert `Could not create the meeting room: <error>.`;
  success dialog `Meeting room ready` with the link in a read-only field and `Copy link` (stays open;
  feedback `✓ Copied to clipboard.` green or the manual-copy hint red).
  Corrections and exact strings added by review (`OfficeScene.ts:1775-1994`):
  * `meetingRoomList` is sent with **no payload**. The manage dialog's title is `Your meeting rooms`
    with ` (<n>)` appended only when n > 0; an empty list shows muted `You have no meeting rooms
    yet.`; a non-empty list scrolls at 16 rem. Its only footer buttons are `+ New room` (primary,
    returns `false`) and the automatic `Cancel`.
  * Row: label (or first 8 chars of slug), ` 🔒` if `hasPassword`, small muted second line `expires
    <Date.toLocaleDateString()>` or `expired`. `Copy link` failure is silent (no feedback); success
    swaps the label to `✓ Copied` for 1500 ms. `Delete` first click arms (label `Confirm?`, `danger`
    class), second click disables it and sends `meetingRoomDelete {slug}`. On `meetingRoomDeleted`
    with `error` the button is re-enabled and disarmed; the server error text is NOT shown. A reply
    for a dialog that is no longer open is ignored.
  * Create dialog title `Create a meeting room`; field labels `Expires after` and `Password
    (optional, min 8 chars)`; select labels exactly `1 day`, `7 days` (selected), `14 days`, `30 days`,
    `3 months`, `6 months`; password placeholder `leave empty for no password`; 👁 toggle (`primary`
    while shown, 🙈, titles `Show password`/`Hide password`); `🎲 Generate` (title `Generate a
    password`) fills `generatePassword()` and shows it. Typing clears the inline error (colour
    `#f1b0ba`). `Create` sends `{col, row, ttlDays: Number(select) || 7}` plus `password` **only when
    non-empty** (the key is absent otherwise, never `""` or null) and then closes.
  * Ready dialog: field label `Share this link`; link `<origin>/meet/<encodeURIComponent(slug)>`; the
    field is focused and selected right after opening; `Copy link` selects the text first; failure
    text `Could not copy automatically — the text above is selected, copy it manually.` in `#f0a6a2`;
    success `#7fbf6a`. A `meetingRoomCreated` without `error` and without a non-empty `slug` is
    ignored.
* **Timing board** (`/season` or walking to the screen; two messages `raceRecords` (held) then
  `raceSeason` (opens)): dialog `Timing — <label|zone>`; `Track records` block (rows grouped by lap
  count: `<n> laps`, then `Best lap`/`Best race` each with `raceTime(ms)` and holder; empty text
  `Nobody has set a time here yet. Get in a car and run /race.`); `On this track — <label>` season
  table (`rank.`, name, `<starts> start(s) · <wins> win(s)`, points in `#e7da00`; empty `No points
  here yet. Finish a race to score.`); `Championship — every track` (adds ` · <tracks> track(s)`;
  empty `No points anywhere yet.`). `raceTime(ms)` = `raceClock`: `—` if falsy or <= 0, else
  `m:SS.cc` (cc = floor((ms mod 1000)/10), rounding total ms first), `shared/.../raceState.ts:347`.
* **Scuffle board** (`petScores {rows:[{name,wins,losses}]}`): dialog `Scuffle board`, rows `<rank>.
  name  wins : losses`, empty `No scuffles here yet.`
* **Television** (`tvScreenReady {ticket, showing}` after arriving at a TV Action): dialog
  `Television`, hint `Put a picture or an animated GIF on this screen. Everyone in this zone will
  see it.`; `Choose picture…` (primary; must run from the click handler so the file chooser is
  allowed; accepts `image/*,.gif`), and `Switch off` (danger, only when `showing`). Choosing: status
  `Preparing…`, pack the file (decode, grid at most 128x96 per frame, at most 48 frames, delays
  clamped, per `shared/src/office/tvScreen.ts`, packing code not read here), status `Uploading
  <n> frames…`/`Uploading…`, then `POST /tv/screen` with headers `content-type: image/png` and
  `x-pixel-tv: {"ticket", "frameW", "frameH", "delays":[ms…]}`, body the PNG; non-2xx -> `Refused:
  <error|HTTP n>` in `#e2585a`; success closes. Switch off: `POST /tv/screen/clear` with header
  `x-pixel-tv: {"ticket"}` (and no body). Ignores input while busy. Exceptions show their message or
  `That did not work.`; clear transport failure `The server did not answer.`
* **Action-ready kinds** (`actionReady {kind, col, row, url?}`, `OfficeScene.ts:984-995`): `arcade`,
  `timeClock` (opens the Time Clock popover), `meetingManager`, `iframe`. A `tvScreenReady`
  message is a separate type.

### 3.16 Look: tokens

Font `'FS Pixel Sans', ui-monospace, monospace` (`client/public/fonts/FSPixelSansUnicode-Regular.ttf`,
1.1 MB, weight 400; needs full Unicode: ✕ ★ ☰ ⬆ ▾ ❓ ⚙ 🛠 appear in labels, emoji falls back to a system
emoji font; a native build must provide an emoji fallback). Surfaces: window/panel `#1c1a19`, raised
`#242220`, inset `#262422`, deep inset `#141312`, segment-on `#37342f`, loading backdrop `#171514`,
connection/sign-in backdrop `#141312`, text `#f1efec`/`#f5f3f0`, muted `#adb0b2`, dim `#818586`,
link `#4998c0`, primary `#c51a1b` (bevel `#e2585a` top, `#5c0f10` bottom; hover `#d42021`), danger
`#7c2634` (`#b34a5a`/`#45111a`), warn `#a86a2e` (`#d0954a`/`#5a3410`), live green `#7fbf6a`/`#5aa348`,
highlight `#e7da00`, error text `#f6cdd4`/`#f0a6a2`/`#e2585a`, separators `#2c2a28`. Border always
`2px solid #0a0908`. Control bevel `inset 0 2px 0 #4a4744, inset 0 -3px 0 #050505`; panel bevel
`inset 0 2px 0 #292725, inset 0 -3px 0 #030303` + `0 12px 28px rgba(0,0,0,.55)`. Radii: buttons
0.35-0.45rem, panels 0.6rem. Scrollbars: thumb `#37342f` (`#4a4744` hover), track `#141312`, 0.6rem.
Speech bubble `#f7f5f2` on `#181614`. Fuel bar colours (tooltip): ok `#44cc44`, warn `#ffcc00`, danger
`#ff8800`, critical `#ff2222` at ratios 0 / 0.6 / 0.8 / 0.95 of `MAX_CONTEXT_TOKENS = 200000`
(`shared/src/office/constants.ts:253-263`). Complete class rules are in `client/src/ui/paSkin.ts` and
`OfficeScene.ts` (CSS block, `injectPaSkin`); a native toolkit may restyle structure but must match
these values (the parity check is pixel-sampled colour probes, 8.4).

### 3.17 Tooltip, labels, prompts, chimes, race HUD

**Tooltip** (`updateTooltip`, `OfficeScene.ts:5833-5885`): shows for `hoveredId ?? selectedId`
(hover wins), else hidden. Anchor = `(x, y + sit - 32*h/32)` with `sit = 6` if TYPE, `h` the skin's
frame height. Content: HUMAN pawns show only the name (no activity line); others show the activity
line: `Needs approval` if `bubbleType === 'permission'`, else `activity` if non-empty, else `Working…`
if active, else `Subtask` if subagent, else `Idle`. Name = `characterLabel`: HUMAN -> `folderName ||
agentName`; RACER -> `folderName`; else owner (`folderName || agentName`) + `-Agent` (empty owner ->
empty); fallback `Player` (HUMAN) or `agent <id>`. Left dot: `#ffcc00` for permission, `#4caf3f` if
active, none otherwise. Optional `🎧 <voiceChannel>` line (muted); work-status glyph by
`workStatus`: working `🟢`, break `⏸`, homeoffice `🏠`, trip `✈`, away `🔴` with title Working / On a
break / Home office / Business trip / Off the clock. Fuel bar (3.25 rem x 0.32 rem) when
`inputTokens + outputTokens > 0`, width `min(ratio,1)*100 %`.

**Name labels**: only for HUMAN pawns, only when `alwaysShowLabels`; text = `characterLabel`; empty
names skipped; positioned at `(x, y + sit - 20*h/32)`, centred above; created/removed with the
pawn; the whole set is dropped and rebuilt when the setting or the viewer's name changes.

**Kart prompt**: while not in a kart, the nearest free kart within `KART_BOARD_REACH_TILES*16 = 80`
world px of the avatar gets a small label `E — get in` above it (y - 16 px); hidden otherwise and
while driving.

**Chimes** (`client/src/sound.ts`): only for the viewer's own agents (`folderName ===
viewerUsername`, or anything if no username): when `bubble` changes to `waiting` play the "done"
chime (E5 659.25 Hz sine 0.18 s vol 0.14 at t=0, then E6 1318.51 Hz at +0.10 s, same dur/vol);
changes to `permission`: "permission" chime (A5 880 Hz at 0, E5 659.25 at +0.12 s, dur 0.15, vol
0.12). Peak = `vol * alertVolume`, exponential decay to 0.001 over dur; gated by `soundEnabled`;
`alertVolume` clamped 0-1. The audio stream must be unlocked by a user gesture on browsers only.

**Race HUD** (`ui/raceHud.ts`, model assembled in `OfficeScene.raceModel`): a pure function of synced
race state plus the viewer's own kart; owns no truth. Elements and rules: lights (3 lamps, only in
`countdown`), banner (priority: `↻ BACK ON TRACK` (warn) > `⟲ WRONG WAY` (bad) > countdown `GO!`
(warn) / `Sprint` / `<laps> laps` > `🏁 FINAL STRETCH` (sprint) or `🏁 FINAL LAP` (warn) while racing),
HUD (practice: `Practice · lap <n>` or `Practice`, last lap clock, `best …`, `record …` or `no record
yet — /race to set one`; race: `P<place><small>/<entries>`, `Lap a/b` or `Stage n%`, clock, `last … ·
best …`, record line, standings table with place, name, gap), gap rule (`finishedMs` -> race time;
leader or no leader -> `you` for me else empty; `behind >= 1` -> `+<n> lap(s)`; else with a lap time
from `d.bestLapMs || leader.bestLapMs || recordLapMs` -> `+<behind*lapMs/1000 to 1 dp>s`), result
board in `done` phase (columns `Time`, `Best lap`, `Pts`, points `+n` from `pointsFor(place)`, bots
0), item slot (`🛡 <n>s` shield or the held gadget glyph + label + `SPACE` key when armed), setup
panel when `here && gridSlots > 0 && phase != 'done'` (steppers laps/bots, difficulty
easy|medium|hard, lights `RACE_COUNTDOWN_CHOICES`, gadgets, `your kart` from `KART_SPECS`, Start
(disabled until a human is in a kart; hint `get in a kart (E)`), `on the grid <n>/<slots>`, sound
toggle, `keys` details; while running: `race under way` + `Call it off`). Messages: `raceSetup
{laps|bots|countdownSec|difficulty|gadgets[]}` (a patch, numbers as numbers; gadgets = the full
list of enabled kinds), `raceStart` and `raceStop` (both with NO payload argument; corrected from `{}`, `raceHud.ts:463-464`), `setKartSpec {spec}` (mirrored locally), and
the `__sound` speaker. **Correction (UI-90):** `__sound` is not a race message, but it is not
local-only either: it calls `toggleSound()` (`OfficeScene.ts:1353-1359`), which flips the SAME
account-wide flag as Settings "Sound notifications" (`soundOn`, which also gates the agent chimes),
silences race audio when turning off, sends `setSoundEnabled {enabled}` and re-syncs the Settings
inputs. The speaker button shows `🔊` / `🔇` with title `Sound effects on` / `Sound effects off` from
that flag (`raceHud.ts:452-457`). Race audio (engine drone, light beeps, finish chime,
`raceSound.ts`) plays only while `soundOn` and the viewer is in a kart, and is stopped on room leave
and on the document becoming hidden. The HUD exists
only when the zone has a race (`phase` etc. present); built lazily; updated before the idle gate
(4.5). Constants/art live with the race tables in `shared/src/office/race/*` and are fixture-driven
(8.1). **Level of detail here is lower than elsewhere: the DOM structure and CSS of the race HUD
(`raceHud.ts` lines 50-287 styles) were not transcribed**; the native implementation takes them from
the TypeScript and verifies by screenshot until a dedicated spec exists (6.3 item 8).

### 3.18 Loading overlay and loading phase

Overlay (`ui/loadingOverlay.ts`): title `Loading the world…`, a bar and a note line; covers the game
column (not the docked windows), backdrop `#171514`, z 40, box min-width 18rem, max-width
`min(28rem, 80vw, hudGap - 1.5rem)`, panel look, bar track `#141312`, fill `#c51a1b`. Progress =
`min(100, round(done/total*100)) %` with `total = max(1, expected)` (initially 5), `expect(n=1)`
adds to total, `advance(label?)` increments done and sets the note, `say(label)` sets the note only,
`finish()` is idempotent: sets `done = total`, fades out over 0.18 s and removes after 200 ms. Width
transition 0.12 s linear.

Phase (`runLoadingPhase`, `OfficeScene.ts:744-826`), started in `create()` before the room joins:

1. note `fetching art`; start the furniture-atlas fetch (advance `furniture atlas`), the effect
   sheets and the vehicle sheets (no advance).
2. note `waiting for the world`; wait for **all three** of: catalog message (advance `catalog`),
   layout (advance `map`), character sheets (advance `characters`), or the **15 s deadline**,
   whichever is first. Each is a one-shot resolved by: `furnitureAssetsLoaded` (catalog),
   `layoutLoaded` applied (layout), `characterSpritesLoaded` after its async art registration
   (characters).
3. await atlas (register if non-null), effects, vehicles; then load the tile sheets the layout names
   (`floorSets`+`wallSets`), advance `tilesets`.
4. timeout -> console warning, world shown as-is. Otherwise: `expect(1)`, note `fetching the art this
   map uses`, prefetch every furniture id (and its ON-state id) and decal id; advance with
   `<n> image(s)` or `nothing left to fetch`.
5. any exception -> warning, continue. `finally`: draw statics once, mark furniture dirty,
   `finish()`, clear the loading flag, wake the loop.

While `loading !== null`, `update()` returns immediately (nothing is drawn, nothing is synced to the
renderer). Live-change paths after that (late art, catalog rebuild) must still repaint.

### 3.19 Reconnect and kicked curtains

Both cover only the game column (`left = dockL`, `right = dockR + sidePanelW`; z 200; the menu bar
and popovers stay above and usable: root class `pa-curtain` is added and never removed, both ends
reload). Reconnect: text `Connection lost — reconnecting…` centred on `rgba(10,12,18,.82)`, font 1.1rem;
first probe after 1500 ms, then every 2000 ms: `GET /health` OK -> reload. One overlay only
(`reconnecting` flag, no stacking). Not shown when `leavingIntentionally` (own zone change, kick).
Kicked: `rgba(10,12,18,.9)` with a panel card titled `Kicked`, body `An admin kicked you out of the
world. Reload to rejoin.`, one primary button `Reload` (disables itself then reloads, focused). If
a reconnect overlay already exists it is reused. Details: the reconnect text colour is `#f4f2ee`,
font 1.1 rem; the Kicked overlay font 1.15 rem, padding 1 rem, card `width: min(24rem, 94vw)`, body
text `#adb0b2` 0.95 rem line-height 1.45, the `Reload` button (`pa-b primary`) is right-aligned and
receives focus. Both curtains slide with the game column (`left/right` transition 0.18 s).

### 3.20 Settings additions (UI-84, UI-88, UI-91)

**Check for updates** (`desktopCheckForUpdates`, `OfficeScene.ts:4951-5003`), the voluntary path. It
is independent of the version-gate chip (3.4b) and has its own in-flight guard.

1. Already running -> ignore. Updater API absent -> status `This build cannot self-update yet —
   update it by hand once, from the release page.` and stop (button stays enabled).
2. Disable the button, hide the status line, subscribe to progress (`Downloading… <round(p)> %` on
   the BUTTON), button text `Checking…`, `check()`:
   * `unsupported` -> status `Self-update is not available here: <reason>.`
   * `error` -> `Update check failed: <error>`
   * `none` -> `You are up to date (published: <version>).`
   * `available` -> confirm `Update to <version>? The app downloads the update and restarts.` with
     confirm label `Update and restart` (not danger). No -> reset silently (no status text).
3. Yes -> button `Downloading…`, `download()`; failure -> `Download failed: <error|unknown error>`.
   Success -> button `Restarting…`, status `Installing <version> — the app restarts itself.`,
   `install()` (the process restarts).
4. Every terminal outcome other than install resets the button to `Check for updates`, enabled; an
   exception's message becomes the status text. The progress subscription is always released.
   The status line is `#818586` 0.8 rem, hidden until written. Natively the updater is OPEN.md item 1:
   until one exists, step 2 must answer `unsupported` with a stated reason.

**Change server** confirm (`desktopChangeServer`): `Disconnect and connect to a different server?
You will need to sign in again.` with confirm label `Change server` (not danger). Then, in order:
read token; if non-empty `POST /desktop/signout` with the bearer (errors ignored); clear token; clear
server URL; reload (boot shows Connection, then Sign-in).

**Defaults before `settingsLoaded`** (UI-88): `soundOn = true`, `volume = 1`, `alwaysShowLabels =
false`, `cameraFollow = true`, `iframeOverlay = false`, `warpStyle` = the default (`matrix`),
`helmet = ''`. The panel shows these until the server's values arrive; a viewer who never receives
`settingsLoaded` (anonymous mode) keeps them.

**Settings sync has a network side effect** (UI-88). `syncSettingsInputs()` runs on: opening
Settings, every `viewerIdentity`, every `agentToken`, every `settingsLoaded`, the race speaker toggle,
and panel creation. For a logged-in viewer each run issues `GET /auth/oauth/link/status` AND `GET
/account/totp` (both `no-store`). Responses re-render their blocks; a failure hides that block only.
A native client may coalesce concurrent identical requests but must re-fetch on each Settings open,
because "is a provider configured / is 2FA on" can change server-side between opens. The display
name field is not overwritten while it has focus; the volume slider shows `round(volume*100)`.

**Display name side effects**: the change handler cuts to 32 after trimming, updates the local name
immediately (labels are dropped and rebuilt next tick), calls the audio unlock, then sends.

**Audio unlock** (UI-91): the browser build creates/resumes its `AudioContext` on the first
`pointerdown` or `keydown` anywhere (once each), on any world pointer-down, on the display-name change
and on the sound toggle. Natively there is no autoplay policy: the audio output may be opened lazily
on the first chime, but chimes and race audio must play without a prior gesture, and opening the
audio device must not happen at startup if no sound is due (it costs idle CPU on some backends).

### 3.21 Panels and widgets added by review (UI-81..UI-83, UI-85..UI-87, UI-89)

**Assets panel** (UI-81, `renderCharAssets`, `OfficeScene.ts:3502-3604`). Bar button visible only when
`assetsAdmin` and not collapsed (or as the ☰ row when collapsed). Rendered on every open. Content:

* Chips `Avatars` / `Pets` (`.pa-chip`, selected = red primary); in-memory tab, default `Avatars`,
  not persisted; clicking re-renders.
* Avatars tab only: a full-width primary button `＋ New avatar` (closes menus, sets the editor's Back
  target to `assets`, opens the character editor on a new `agent` entity; the editor itself is the
  editors spec).
* Items: Avatars = every character template whose id is not an owned avatar (`pa:*`), name = its id;
  Pets = the pet roster, id `<kind>_<variant>`, name = the pet's display name or `<kind> <variant>`.
  Empty list -> group label `None yet.`
* Row (`.pa-list-row`): thumbnail (front standing frame, 1:1), name, `Edit` (closes menus, Back
  target `assets`, opens the editor on that entity), for avatars `Copy`, then `Delete` or `Reset`.
* `Copy`: takes the template's art, allocates the next free `char_<n>` (lowest n not in use; ids are
  never reused), encodes it as a PNG sheet and `POST /art/asset/character/<encodeURIComponent(id)>`
  with `content-type: application/octet-stream` and header `x-pixel-sheet:
  {"name", "spec"?, "petConfig"?}`, body the PNG (failure only logged), then re-renders after 250 ms
  (the new skin appears when the server rebroadcasts the roster).
* `Delete` vs `Reset`: an avatar whose id is NOT in `characterSpritesLoaded.bundledIds` is user-made ->
  `Delete` (danger, title `Delete this custom skin`); a bundled avatar and every pet -> `Reset` (not
  danger, title `Revert to the bundled default`). Confirm `Delete “<name>”?` / `Reset “<name>”?`
  (U+201C/U+201D), confirm label = the action, danger only for Delete; then `deleteAsset {assetType:
  'character'|'pet', name: <id>}` and a re-render after 250 ms.

**Zone pets editor** (UI-82, `showZonePetEditor`, `OfficeScene.ts:4561-4636`). Opened by `🐾` on a
Space-panel row. Replaces any open one. Fixed centred card (`#pa-zpets`, z 85, min-width 14 rem,
max-height 70 vh, scrolls, panel look). Title `🐾 pets — <zone label>`. One checkbox row per pet slot
in roster order, label = display name or `<kind> <variant>`, checked when `zone.pets == null` (all)
or the slot is listed. Empty roster -> `No pet variants loaded.` Buttons `All`, `None`, `Close`.
Every checkbox change and `All`/`None` sends `setZonePets {id, pets}` immediately, where `pets` is the
enabled slots in roster order, or **`null` when every slot is enabled**; `All`/`None` then re-open the
card to repaint. `Close` just removes it (no message). The card does not update from a later
`zoneList`; the server is authoritative. It is not a modal: the world stays interactive and the
outside-click rule exempts it.

**Perf overlay** (UI-83, `recordPerf`/`togglePerf`). Created on first enable, then shown/hidden.
Fixed bottom-centre (`bottom: 6px`), z 300, `pointer-events: none`, background `rgba(10,12,18,.8)`,
text `#8fe`, 0.72 rem monospace with tabular figures, `white-space: pre`. Updated each frame the
update loop runs (so it freezes while the loop sleeps — that is information, not a bug). Text:

`<fps:3> fps · <ms:5> ms · <chars:2> chars · <tex:3> tex/<pages:2>p/<frames:4>f · <cull> cull · <state:6>`
plus ` · <n> err` when the frame guard has skipped any frame. Fields are left-padded with spaces to
the widths shown; `fps` = the loop's measured fps rounded; `ms` = exponential moving average
(alpha 0.1) of the scene's own `update()` time, 2 decimals; `chars` = characters known; `tex` = live
textures; `pages`/`frames` = atlas pages and packed frames; `cull` = `<drawn:5>/<total>` statics
submitted vs owned, or `  —` when there are none; `state` = `asleep` | `idle` (more than
`IDLE_GRACE_FRAMES` idle frames) | `active`, right-padded to 6. A native build keeps the same field
order and meaning; `tex/p/f` maps to its own texture/atlas counters and must be documented as such.

**Login-id autocomplete** (UI-85, `userAutocomplete.ts`). Zone settings and zone-admins dialogs send
`requestUserList` (no payload) on open; the answer `userList {users:[{userId, name, isAdmin}]}` is
cached for the session (no expiry) and the suggestions of the focused input are refreshed when it
arrives. Suggestions are recomputed on focus and every input: query trimmed and lowercased; empty ->
all users; else users whose `userId` or `name` contains it (case-insensitive substring); first **20**
in server order. Each suggestion shows `★ ` (admins) + `name (userId)` and inserts `userId`.

**Zone-admins widget** (UI-86, inside the `Zone admins — <label>` paDialog, no footer buttons except
the automatic Cancel). Label `Zone admins may edit this zone's layout`. List from `GET
/admin/zone/<id>/admins`: rows `★ ` (global admins) + name and a `Revoke` button (`DELETE
/admin/zone/<id>/admins/<userId>`, then re-fetch); empty -> `No zone-admins yet.` (0.85 rem, 70 %
opacity). Input (placeholder `login id`, maxlength 32, autocomplete) + primary `Grant`: trimmed
empty -> nothing; else `POST /admin/zone/<id>/admins {userId}`, on success clear input and re-fetch.
Errors go to the line under the widget, `#f0a6a2`: `<Action> failed: <error>.` or `<Action> failed.`
when the server sent no `error`, with actions `Load zone admins`, `Revoke`, `Grant`. (The zone
settings dialog's password widget uses the same `<Action> failed…` shape.)

**Presence forwarding** (UI-87). The time clock reports `workStatus {status}` with `status ∈ {'',
working, break, homeoffice, trip, away}` (`''` = not configured) on every poll of the time-tracking
backend, which the server treats as a heartbeat; Mumble reports `voiceChannel {name}` (`''` = in no
channel) on every channel change. The chrome remembers the last value of each and re-sends both right
after every successful join (each zone is its own room). Neither is shown locally except through the
synced pawn fields (tooltip, online list). Both are desktop-only sources; natively they come from
the time-clock and Mumble modules through the UI-77 hooks.

**Sign-in element order and labels** (UI-89, `signin.ts:181-330`): title (h1), hint, then a form:
provider button (hidden unless configured), separator `or sign in with a password` (hidden with it),
label `Login id` + input (`autocomplete=username`), label `Password` + input, label `Admin token` +
input (`autocomplete=off`; register only), label `Authentication code` + input (`autocomplete=
one-time-code`; totp only), the error line (`role=alert`, polite live region), the submit button,
the server line, then the link row `<toggle> · Change server · Developer tools` (`Developer tools`
has title `Toggle developer tools`). Enter in any field submits (it is a real form, `noValidate`).

### 3.22 Every room message the chrome sends (UI-92)

All are `room.send(type, payload)`; the payloads are exactly these shapes (numbers as numbers,
booleans as booleans, absent keys absent). `—` = no payload argument at all.

| Type | Payload | Source |
|---|---|---|
| `chat` | `{text}` | 3.7 |
| `command` | `{name, args}` | 3.6 |
| `setUsername` | `{username}` | 3.8 |
| `setPlayerName` | `{name}` | 3.8, `viewerIdentity`/`playerSpawned` for anonymous viewers |
| `setPassword` | `{password}` | 3.8 |
| `regenerateAgentToken` | `{}` | 3.8 |
| `avatarToTemplate` | `{name}` | 3.8 |
| `avatarFromTemplate` | `{templateId}` | 3.8 |
| `setCharacter` | `{skin, name}` (`skin` `''` = random) | 3.8 |
| `setSoundEnabled` | `{enabled}` | 3.8, race speaker (3.17) |
| `setAlertVolume` | `{volume}` 0..1 float | 3.8 |
| `setAlwaysShowLabels` / `setCameraFollow` / `setIframeOverlay` | `{enabled}` | 3.8 |
| `setWarpStyle` | `{style}` | 3.8 |
| `setHelmet` | `{helmet}` (`''` = own colours) | 3.8 |
| `requestZones` | — | 3.9 |
| `editZone` | `{id, label}` / `{id, arrive:{col,row}}` | 3.9, 3.12 |
| `deleteZone` | `{id}` | 3.9 |
| `zoneSetOwner` | `{id, ownerId}` | 3.9 |
| `zoneSetPrivate` | `{id, private}` | 3.9 |
| `zoneMembers` | `{id}` | 3.9 |
| `zoneAclAdd` / `zoneAclRemove` | `{id, userId}` | 3.9 |
| `zoneInvite` | `{id, userId}` | 3.9 |
| `zoneInviteRespond` | `{zoneId, accept}` | 3.9 |
| `requestUserList` | — | 3.21 |
| `setZonePets` | `{id, pets: string[] \| null}` | 3.21 |
| `deleteAsset` | `{assetType: 'character'\|'pet', name}` | 3.21 (and the editors) |
| `portalGo` | `{zone}` | 3.15 |
| `workStatus` | `{status}` | 3.21 |
| `voiceChannel` | `{name}` | 3.21 |
| `meetingRoomList` | — | 3.15 |
| `meetingRoomCreate` | `{col, row, ttlDays, password?}` | 3.15 |
| `meetingRoomDelete` | `{slug}` | 3.15 |
| `raceSetup` | patch of `{laps, bots, countdownSec, difficulty, gadgets[]}` | 3.17 |
| `raceStart` / `raceStop` | — | 3.17 |
| `setKartSpec` | `{spec}` | 3.17 |
| `playerDir` | `{dir: number \| null}` | 3.12 |
| `kartInput` | `{throttle, steer}` each -1/0/1 | 3.12 |
| `kartBoard` / `useKartItem` | `{}` | 3.12 |
| `playerSit` | `{sit}` | 3.12 |
| `playerSitAt` / `playerMove` / `playerWarp` / `actionApproach` / `applianceApproach` | `{col, row}` | 3.12 |
| `kartApproach` | `{kartId}` | 3.12 |

Owned by other specs and only listed so the fixture is complete: `meetingRoomToken`,
`meetingRoomLeave` (conference / meeting area), `arcadeSaveGet`, `arcadeSavePut`, `arcadeSaveReset`
(arcade). Before sending a message whose payload has no argument, note that the Colyseus SDK sends
the type alone; a native encoder must not invent an empty object where the TS sends none, and vice
versa (`regenerateAgentToken`, `kartBoard`, `useKartItem` DO send `{}`; `requestZones`, `requestUserList`,
`meetingRoomList`, `raceStart`, `raceStop` send none).

---------------------------------------------------------------------------------------------------

## 4. State machines and ordering rules

### 4.1 Pre-world (desktop)

```
Start -> [saved URL?] --no--> Connection --(valid + /health ok + persisted)--> [token?]
                       yes -------------------------------------------------> [token?]
[token?] --no--> SignIn --(token stored)--> World(connect)   ;  yes --> World(connect)
World(connect) --auth error--> clear token -> SignIn -> reload -> Start
SignIn --Change server--> Connection(prefill current) --> SignIn(server line refreshed, provider re-queried)
Menu: Log out --> best-effort signout -> clear token -> SignIn -> reload
Settings: Change server --> confirm -> best-effort signout -> clear token + URL -> reload -> Start (Connection)
```

Rules: the Connection and Sign-in screens are promise-returning and never reject; a failure stays on
the screen. The saved-URL path performs **no** probe before showing Sign-in or the world (a dead
server surfaces as a join error: status `connection failed: …`, and no reconnect loop, since the
room was never joined). Sign-in sets the token BEFORE the world is created, so `connect()` always
reads it. Server line and provider button are re-derived after any detour because the origin may have
changed.

### 4.2 Sign-in screen

`signin --submit--> busy --401+ticket--> totp ; --token--> storeToken --ok--> done ;
--error--> signin(error)`. `totp --submit--> busy --token--> storeToken ; --error & restart-->
signin(password cleared, error shown) ; --error & ticketAlive--> totp(code selected)`.
Provider: button -> start pairing (error stays on screen) -> busy with button labelled `Cancel —
waiting for your browser…` -> open `authUrl` externally -> poll: sleep `max(1000, interval*1000)`
THEN check cancel THEN POST (first poll is a full interval after start); stop at `now >= start +
expiresInSeconds*1000` with `The sign-in took too long — try again.`; 202 continue; 200+token ->
store; other -> inline `error` or generic; transport error -> continue; Cancel flips a flag so the
loop returns without a message. After the outcome, the provider button label is restored by
re-querying `/auth/oauth/config`.

### 4.3 World lifecycle ordering

In `create()` (order matters, `OfficeScene.ts:555-742`): start loading phase -> idle waking ->
restore stored viewer name/skin -> audio unlock listeners -> create tooltip, HUD, settings panel,
chat, online list, conference/meeting/arcade UIs, editors -> start Mumble and (if a session is
stored) Matrix **before** the world connects, so they work when the pixel server is down -> input ->
`open()`.

In `open()`: compute zone, persist `pa-last-zone`, consume `pa-arrive`; `connect()`; wire arcade
save handlers; re-send `workStatus` and `voiceChannel` if known; register leave handler; register
state-change wake; register the single `'m'` message handler; bind state; status `connected`. Server
sends on join (in this order, `SimRoom.onJoin`): the asset/catalog/layout messages, `viewerIdentity`,
then `settingsLoaded`. The client MUST tolerate any order between them and the schema state (the
loading phase waits for catalog/layout/characters independently). `viewerIdentity` is idempotent and
may arrive again on reconnect.

### 4.4 Chat/panels exclusivity

Chat and the online list are mutually exclusive: opening either calls the other's `close`. Chat
opens via Enter only if no text field is focused and the arcade/Matrix do not own the keyboard.
Only one popover (`MenuId`) is open; docked windows are independent. A dialog (`pa-dialog-back`,
`pa-modal`) makes the page behind it inert and does not close the popover that raised it
(outside-click handler ignores them).

### 4.5 Render-on-demand (the CPU budget contract)

This is the part the native client's resource budget depends on. The TypeScript behaviour
(`OfficeScene.update`, `sceneBusy`, `setupIdleWaking`, `OfficeScene.ts:2563-2831`):

* `update()` is a no-op without a room or while loading.
* Each frame, **before** the idle gate: kart interpolation, drive-camera and follow-camera update,
  portal-picker auto-close, furniture rebuild if dirty, television layer, kart prompt, race overlay.
* `busy = sceneBusy(now) || furnitureRebuilt || tvChanged`. `sceneBusy` is true when any of: portal
  picker open; any animated furniture; an animating TV picture; tooltip visible; an unexpired chat
  bubble; a character displaced from its target by > 0.4 px, or with a matrix effect, a bubble type,
  or a pose whose cadence `poseFrameMs > 0`; a pet displaced > 0.4 px; race phase index != 0; a
  kart displaced > 0.4 px or turning (`|drawHeading - heading| > 0.02`).
* `idleFrames` resets to 0 when busy, else increments. After `IDLE_GRACE_FRAMES = 6` idle frames the
  per-frame sync and the DOM overlays are skipped. At `SLEEP_AFTER_IDLE_FRAMES = 120` the loop is
  put to **sleep** (no frames at all).
* Interpolation constant `k = 1 - exp(-18 * min(dt, 0.1))`; overlays (tooltip, labels, bubbles) run
  at most every `OVERLAY_INTERVAL_MS = 50` ms, plus once when motion just stopped.
* **Wake sources**: any pointer-down, wheel, key-down (every key, including auto-repeat; `F8` also
  toggles the perf overlay there), window resize, pointer-move **over the
  canvas only**, window focus, document becoming visible, every room state change (`onStateChange`),
  every `'m'` message (`wake()`), a late ref image, a TV image arriving. Pointer-move over side
  panels does not wake. State patches wake only a slept loop; they do not extend an awake one
  (user input resets `idleFrames`, patches do not).
* Hidden document: loop sleeps immediately, race audio is silenced.
* Loop restart `game.loop.wake()`; a native event loop should block on window/network events and
  redraw only on one of the sources above (`ControlFlow::Wait` style), arming a timer only while
  something in `sceneBusy` is true or an overlay interval is due.

---------------------------------------------------------------------------------------------------

## 5. Persistent data

Desktop shell (`desktop/src/main.ts:108-190`, `appPaths.ts`, `userDataDir.ts`): directory = the app's
`userData` (Linux `~/.config/<AppName>`; the TS client pins the directory name separately from the
display name and a one-time move exists for legacy `@pixel/desktop`). The native client must choose
its own directory; if it wants to adopt an existing Electron install it must read these files:

| File | Format | Content |
|---|---|---|
| `pixel-config.json` | UTF-8 JSON object, every key optional, fields validated independently (a bad value does not hide the rest) | `serverUrl:string`, `closeToTray:boolean` |
| `pixel-token.bin` | Electron `safeStorage` ciphertext (OS keychain-backed; NOT portable to another implementation) | the bearer token (opaque session id string) |
| trusted-cert store | (`certTrust.ts`, out of scope) | |

Config writes are read-modify-write serialised through one chain; `undefined` removes a key. Token
read: missing/encryption unavailable/decrypt failure = null. Token write when encryption is
unavailable **throws** (no plaintext fallback). The native token store must be an OS keychain entry
(`keyring` style) with the same three outcomes; it cannot decrypt `pixel-token.bin`, so first start
after migration is a fresh sign-in (document this, 6.3 item 9).

Renderer storage (`localStorage` unless noted; native equivalent: one JSON settings file, all reads
and writes failure-tolerant, defaults when absent):

| Key | Value | Written | Read |
|---|---|---|---|
| `pa-last-zone` | zone id | open(), goToZone, zoneList `current`, forbidden fallback | currentZone() |
| `pa-arrive` (sessionStorage; **per-process memory only** natively) | zone id | goToZone | open() then deleted |
| `pa-viewer-name` | display name (anonymous only) | settings | create() |
| `pa-viewer-char` | skin id `char_<n>`; legacy numeric N migrates to `char_N`; anything else = null | settings | create() |
| `pa-chat-w`, `pa-chat-h` | CSS width / log height, e.g. `"384px"`, `"208px"` | end of chat resize | construction |
| `pa-mx-win-open`/`-w`, `pa-mb-win-open`/`-w` | `'1'`/`'0'`, px | dock windows | construction |
| `pa-meet-pos`, `pa-mb-*`, `pa-conf-peervol`, matrix keys | out of scope | | |

Server-side per-account state the chrome only reads/writes through messages: viewer settings
(`soundEnabled`, `alwaysShowLabels`, `alertVolume`, `cameraFollow`, `iframeOverlay`), warp style,
helmet, kart spec, display name, avatar. The client does not cache them; a reconnect re-fetches via
`settingsLoaded`.

Not persisted (resets every start): chat open state, chat log, online list state, current menu,
toolbar collapse, zoom, selection, anonymous-viewer overrides beyond the two keys above.

---------------------------------------------------------------------------------------------------

## 6. Edge cases and error handling the current client actually has

6.1 Behaviours worth reproducing exactly:

1. Failed token store after a successful exchange shows `NO_KEYCHAIN_MESSAGE` only if
   `keychainAvailable()` is false; if it is true (or the call fails) the generic network message
   is shown. The screen stays up, inputs re-enabled, focus returns to login (or code).
2. A 401 from `/desktop/token` carrying `totpRequired` never shows the server's `error` text (it is
   written for old builds).
3. A 403 (disabled account, registration disabled) and 429 (throttled) from `/desktop/token` show
   the **generic** message, not the server's. Users therefore never see "Too many attempts". Parity
   requires keeping this; OPEN.md may note the improvement opportunity.
4. TOTP step: `restart` goes back to sign-in with the password field cleared and focused; a live
   ticket re-focuses and selects the code.
5. Opening Settings while logged out hides the whole Account and User-info blocks; warp/helmet/toggles
   remain and the server ignores personal writes without a user id for several of them.
6. `viewerIdentity` may arrive twice (reconnect); `checkProtocol` raises at most once per process.
7. `furnitureSay` for an unknown piece still adds the chat line.
8. Chat: a failed Enter on an empty line only clears the input; a history of equal consecutive
   lines stores one.
9. A zone rename to whitespace is stopped client-side with a status message; the server also
   validates.
10. Clipboard and `navigator.clipboard` are optional: `Copy` for the agent token calls
    `writeText` and ignores failure; the meeting link copy shows a manual-copy hint on failure.
11. Every storage read/write is try/caught; the app runs with no storage.
12. `persistPref` / `renderSwatchRow`: owned avatars (`pa:*`) never appear in skin pickers.
13. A kick during loading: the Kicked card is built with `injectPaSkin()` first so it can render
    before the HUD exists.
14. If the Matrix chunk fails to load: system line `Could not load Matrix chat — try reloading.`
    and the button stays dead (not opened empty).
15. A render-frame exception is swallowed and logged (first immediately, then at most once per
    second with a running count) and the loop keeps going (`render/frameGuard.ts`); the perf
    overlay appends ` · <n> err` once non-zero.
16. Anonymous viewers (no accounts / open dev mode): `assetsAdmin` is true for everyone, the
    Account block is hidden, names are local.

6.2 Quirks that are bugs in the TS (do not copy unless noted):

* `meetingRoom` links use `location.origin` (`app://…` on desktop). Use the server origin.
* `desktop().probeServer` is unused.
* In `showSignInScreen` the NO_KEYCHAIN doc comment sits above the wrong constant; no behavioural effect.

6.3 Open items to copy to `native/docs/OPEN.md` (nothing here asks for a server change):

1. **Update channel.** The version-gate chip and Settings "Check for updates" assume
   electron-updater and a GitHub release feed. Native needs another updater; until then both flows
   must report `unsupported`.
2. **Zone password.** The server's `zone-locked` join error exists and `connect()` accepts
   `zonePassword`, but no client UI ever prompts for it: a locked zone shows `connection failed:
   zone-locked`. Parity = same; a native prompt would be an improvement, not parity.
3. **Admin REST authorisation.** `adminApi.req` attaches the bearer (confirmed, `api.ts:140-166`).
   Which routes need global admin vs zone admin vs owner was not enumerated here (server
   `adminApi.ts` not read); re-read it before building the native zone widgets and test against an
   isolated server.
4. **Admin overlay.** `client/src/admin/main.ts` (1474 lines) is not specified. `/admin-site` and
   the ☰ `🛡 Admin site` row need either a native port or a documented fallback (open
   `<origin>/` in the system browser is NOT possible without the cookie; this needs a decision).
5. See item 1 for the chip; also `closeToTray` and tray behaviour are the shell's, not the chrome's.
6. **Embedded web view** for the action iframe (3.11). Fallback: system browser.
7. **DevTools.** `toggleDevTools` has no native analogue.
8. **Race HUD** DOM/CSS not transcribed (3.17).
9. **Token migration** from `pixel-token.bin` is impossible; first run requires sign-in.
10. **Emoji font.** Labels use emoji glyphs the pixel font lacks; the native text stack needs a
    colour-emoji fallback or the glyphs must be replaced with icons (visual parity decision).
11. Chat input uses a browser `<input>`; IME composition and the `maxLength 200` counting unit
    (UTF-16 code units, not graphemes or bytes) must be matched by the native text field.
12. **Perf overlay switch.** `?perf=1` is a URL parameter; the native client needs a CLI flag or
    environment variable for the same start-up toggle. Pick one and document it (UI-83).
13. **Assets `Copy` and avatar saves need the PNG sheet encoder** (`encodeSheetPng`, owned by the
    editors/art spec). Until it is ported, `Copy` in the Assets panel (UI-81) cannot work and must be
    hidden rather than fail silently (the TS only logs the failure).
14. **Settings re-fetch chatter** (UI-88): every settings sync issues two GETs. Parity keeps it; a
    native client may coalesce in-flight duplicates but must not cache across Settings opens.
15. **Dialog Enter semantics** (3.15): Enter confirms the open primitive even with focus on Cancel.
    Parity keeps it; changing it is a UX decision to take deliberately, not an accident of the
    native toolkit's default-button handling.

---------------------------------------------------------------------------------------------------

## 7. Browser / Electron dependencies and what they did

| API | Used for | Native equivalent needed |
|---|---|---|
| DOM + CSS (`.pa-*` skin, `rem`, flex, `position:fixed`, z-index) | All chrome layout; `rem` = 20 px; layout variables for docked windows | A retained or immediate-mode UI layer with the same measurements (3.11/3.16) and hit-testing of overlays above the canvas |
| `<dialog>.showModal()` top layer | Modal stacking: a dialog raised from an open panel is above it and the panel is inert | Modal stack: topmost modal receives all input, lower layers inert; Esc/backdrop semantics (3.15) |
| `localStorage`/`sessionStorage` | 5 | Settings JSON file + in-memory session map |
| `window.location` / `history.replaceState` / reload | Zone selection and "reconnect" | Explicit session restart function (4.3) |
| `fetch` + `AbortSignal`-less calls, `Headers`, JSON | 3.2 | HTTP client (TLS via rustls, honour system roots; Electron also has a cert-trust dialog for self-signed servers (`desktop/src/certTrust.ts`, out of scope, record in OPEN.md if self-signed dev servers must work)) |
| `@colyseus/sdk` `Client.joinOrCreate` | matchmake + WS, `auth.token` bearer, error codes | A Colyseus-compatible client (wire spec); classification in 3.4 |
| `AudioContext`, OscillatorNode | notification chimes | Synthesize the same two motifs into the audio output at `alertVolume` (3.17) |
| `navigator.clipboard.writeText` | copy token, link, codes | OS clipboard |
| `window.open(http(s), '_blank', noopener)` | provider sign-in tab | `open`/`xdg-open` to the system browser |
| `document.fonts.load` | wait for the font before laying out | Load font at startup before the first frame |
| `<input type=file>` + `FileReader`/canvas/`createImageBitmap`/gif decoder | TV picture selection and packing | Native file dialog, image decoders for common formats and GIF, then the same pack |
| `crypto.getRandomValues` | `generatePassword` | OS CSPRNG |
| `PointerEvent` capture, `dblclick` `detail` | Chat resize, dock resize, double-click | OS pointer capture, OS double-click interval (3.12) |
| `document.hidden`, `visibilitychange`, `focus` | Sleep/wake | Window occlusion/minimise/focus events |
| Electron `safeStorage` | Token at rest | OS keychain; refuse plaintext |
| Electron `shell.openExternal`, `setWindowOpenHandler` | External links | system open |
| Electron `Tray`, `app.setBadgeCount`, `Notification` | Unread badge, notifications | tray/dock badge/notification (platform modules behind a trait) |
| Electron single-instance lock, `userData` | One window, state dir | file lock + state dir |
| Phaser `Scale.RESIZE`, `roundPixels`, `pixelArt` | Window resize -> camera, nearest-neighbour | render spec |

---------------------------------------------------------------------------------------------------

## 8. Parity oracle

All fixtures are produced from the TypeScript original by scripts that live under `native/` (to be
written; none exist yet) and committed as JSON under `native/fixtures/ui/`. Generator scripts import
the real modules (`shared/src/commands.ts`, `client/src/ui/chatUI.ts` pure helpers extracted via a
small harness, `client/src/screens/*.ts` exports) and run under `tsx`; they never edit the source.
A fixture without its generator is not a fixture.

### 8.1 Static tables (byte-exact)

1. `commands.json`: `COMMANDS` array verbatim, and, for each of `isAdmin ∈ {false,true}`, the output
   of `commandsForGroup`, `/help` (no arg) and `/help <name>` for every name, with and without a
   leading `/`, and for unknown names. Check the U+2019 and em-dash bytes.
2. `help-panel.json`: the `sections` literal from `renderHelpPanel`.
3. `warp-styles.json`, `helmets.json` (60 entries: id, label, shell, trim, pattern), `work-status.json`,
   `fuel-thresholds.json`, `status-strings.json` (3.3), `signin-strings.json` (3.1).
4. `race-hud-strings.json`: banner/gap/clock outputs for a grid of models (needs the race HUD model
   builder; use `raceHud.ts` functions via a harness).
5. `settings-strings.json` (added by review): the update-check strings and confirm (3.20), the Change
   server confirm, the Assets panel strings and confirms (3.21), the zone pets editor and zone-admins
   widget strings, the meeting-room dialog strings (3.15), dialog primitive titles (`Show password`,
   `Hide password`, `Generate a password`).
6. `outgoing-messages.json`: the table in 3.22 as data, with for each type whether the TS passes a
   payload argument at all; 8.3 item 4 is checked against it.

### 8.2 Pure functions (input -> output vectors)

* `normalizeServerOrigin`: at least: `""`, `"   "`, `"https://a.example"`, `"HTTPS://A.Example:443/x?y#z"`,
  `"http://a:80"`, `"http://a:8080/p"`, `"https://u:p@a.example/"`, `"ftp://a"`, `"javascript:alert(1)"`,
  `"a.example"`, `"localhost:2567"`, `"http://[::1]:2567"`, `"https://münchen.de"`, `"http://"`,
  `"https://a b"`.
* `normalizeLoginId`: mixed case, leading/trailing spaces, inner spaces, control chars, non-ASCII,
  tilde `~` (0x7e kept), DEL (0x7f dropped), >32 chars, empty.
* Chat: `submit`-parsing table (line -> action: `{send:chat|command, name, args}` or a local line
  text), tab-completion table (input -> new input or listed line), history navigation sequences,
  `linkify` (URLs with trailing `.,!?;:`, multiple URLs, `<`/`&`/`"` in text, `javascript:` text,
  parenthesised URLs), `cleanName`, `fmtTime` (local time, `HH:MM` zero padding).
* `gap`/`raceTime`/`raceClock`, bubble lifetime (`clamp(2500+55*len,5000,12000)`) for lengths
  0, 1, 45, 100, 120, 121, 500; bubble truncation at 120.
* Version gate: `(serverProtocol, own, version, desktop|browser)` -> `(standing, label, tooltip)` for
  `{undefined, 'x', 30, 31, 32}`; and the click state machine with a scripted fake updater
  (`unsupported`, `error`, `none`, `available`+progress+download ok/fail).
* Join error classification (3.4) with a table of `{code, message}` -> `{auth|forbidden|locked|other}`
  including the Colyseus codes 525, 4215 (old), 401, 4100, 4002, and messages `'zone-locked'`,
  `'Forbidden'`, `'onAuth failed'`, `'Unauthorized'`, `''`.
* `generatePassword`: not value-checked; check alphabet, length 12, and that the byte modulo mapping is
  `chars[b % 54]` using a fixed injected byte source.
* Loading overlay percent: sequences of `expect/advance/finish`.
* Perf overlay line (UI-83): the formatter as a pure function of `(fps, msAvg, chars, tex, pages,
  frames, drawn, total, state, errors)`, padding included.
* Login-id autocomplete filter (UI-85): `(users, query)` -> option list, including the 20 cap, case
  folding, a match on name only, a match on id only, and an empty query.
* Zone pets payload (UI-82): `(roster, enabled set)` -> `pets` (`null` exactly when all are enabled,
  else roster order).
* Unread-dot rule over a scripted sequence: `chatHistory` with/without ambient lines while hidden,
  `system` lines, open, ambient line while hidden.

### 8.3 Recorded protocol conversations

Record against an isolated server (per the task's start line, `PIXEL_ADMIN_TOKEN=nativetest12`, `MOCK=8`):

1. **Auth transcript**: register (admin token), sign in, wrong password (expect 401 `Invalid login id
   or password.`), unknown user, disabled user (403), throttled (429 after repeated fails), TOTP
   user (401 + `totpRequired` + `ticket`, then `/desktop/token/totp` wrong code (401,
   `ticketAlive:true`), right code (200), expired ticket (`ticketAlive:false`)), signout (204), reuse
   of a signed-out token on join (must classify as `auth`). Store each request/response pair; the
   native client replays the same inputs and must produce the same UI outcomes (error strings,
   mode transitions). Run with and without the identity provider configured (`/auth/oauth/config`).
2. **Join transcript**: join with a valid bearer, with a missing token, with an expired token, to a
   private zone (forbidden), to a password zone (zone-locked), to an unknown zone; record the join
   error `code` and `message` the SDK exposes, to pin 3.4.
3. **Message-driven UI**: a script of server `'m'` messages (`viewerIdentity`, `settingsLoaded`,
   `zoneList`, `chat`, `chatHistory`, `system`, `onlineUsers`, `furnitureSay`, `portalOptions`,
   `zoneInvitePrompt`, `meetingRoomList`, `raceSeason`, `petScores`, `tvScreenReady`, `actionReady`)
   with the expected UI model after each (status text, panel contents, dialog title/body, unread
   dot, bubbles). Capture by driving the TS client headlessly (Playwright, offscreen) and dumping
   a normalised "UI model" JSON (visible panels, text nodes, button states) after each message;
   the native client exposes the same dump behind a debug flag. Never run a window on the user
   session.
4. **Outgoing messages**: for each control in section 3 (settings toggles, zone actions, chat,
   commands, race setup, meeting room create, key bindings) the exact `(type, payload)` list the
   client emits, captured with a recording room stub. Compare payload JSON exactly (field names and
   types: numbers vs strings matter, e.g. `volume` 0-1 float, `ttlDays` number).
5. **Curtains**: kill the isolated server -> record the time from close to curtain, then restart ->
   record poll cadence (1.5 s, then 2 s) and the reload; kick with `/kick` -> close code 4100, Kicked
   card and no polling.

### 8.4 Visual probes (offscreen only)

Render each screen/dialog/popover in the TS client headlessly at 1280x800 and in the native client
offscreen; compare (a) layout rectangles of named elements with a tolerance of 2 px at the 20 px/rem
scale, (b) colour samples at fixed points per token in 3.16, (c) text content and truncation
(ellipsis) of the long fields. Pixel-exact match is not required for font hinting; rectangles and
colours are.

### 8.5 Resource oracle (budget, tied to 4.5)

Scripted scenes on the same zone and 2560x1440: (1) still world, nothing animating, chat closed:
average CPU over 60 s must be near 0 % (no frames submitted; count frames from a render-loop
counter, expect 0 after 2 s); (2) world with N animated entities: frame cadence must follow the
wake sources and not exceed vsync; (3) window hidden/occluded: 0 frames; (4) after join, resident
memory with the world alone under 150 MB. Compare *wake-source coverage* with the TS list in 4.5
using an event-injection test (each source wakes a slept loop; patches alone do not extend an awake
one).

### 8.6 What is NOT yet verifiable

No fixtures have been generated and no native code exists, so every item in 8.1-8.5 is a plan, not a
result. The sections of this spec that rest on reading code only (not on a recorded run) are:
3.15 TV packing details, 3.10 per-route admin permissions, 3.17 race HUD structure and the exact z-order/geometry
numbers in 3.9/3.14. Treat those as unverified until the corresponding recorded transcript or
screenshot diff exists. Added by review and equally code-read only: 3.20 (update-check strings were
read, never exercised against a feed), 3.21 (perf field widths, autocomplete cap, pets payload) and
the payload-presence column of 3.22, which 8.3 item 4 must confirm on the wire.
