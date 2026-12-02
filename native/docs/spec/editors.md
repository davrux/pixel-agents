# Compatibility spec: Editors, assets and admin panels

Status: written 2026-11-26 from the TypeScript sources listed in section 1. Every `file:line`
reference is relative to the repository root and was read on that date. The server and
`PROTOCOL_VERSION` (31, `shared/src/protocol.ts:111`) are the fixed contract; nothing here asks for a
server change. Revised the same day by a completeness review against the code: added
EDITORS-71..75 and corrected the preview-restart rule, the `avatarToTemplate` id rule, the TV
dialog button order and several edge cases (marked inline; no existing ID was renumbered).

Scope of "behaviour-identical": the native client must produce the same HTTP requests, the same
bytes on the wire (where the server inspects them), the same on-screen state transitions, the same
limits and the same error text as the Electron client. Pixel-level look of chrome (fonts, bevels) is
specified by the UI spec, not here; this file only fixes the tokens the chrome in these surfaces
uses where a native widget set has to reproduce them (section 3.14).

---

## 1. Purpose and boundaries

### 1.1 What this spec covers

1. **Admin overlay** ("Administration", the `Admin site` menu row and `/admin-site` command):
   `client/src/admin/main.ts`, `client/src/admin/api.ts`, plus the shared widgets it embeds
   (`client/src/shared/zoneAdminsWidget.ts`, `zonePasswordWidget.ts`, `userAutocomplete.ts`,
   `generatePassword.ts`) and the dialogs it uses (`client/src/ui/dialog.ts`).
2. **Character / pet / avatar pixel editor** (`client/src/editor/CharacterEditor.ts`),
   **avatar generator** (`CharacterCreator.ts`, `characterParts.ts`), and the helpers
   `pixelSelection.ts`, `assetGrid.ts`.
3. **Art on the client**: `client/src/art/*` (sheet store, PNG encode, effect and vehicle sheet
   loaders, templates-with-pixels) and the asset-bridge messages that feed it
   (`client/src/net/bridge.ts`).
4. **Art routes on the server that the client talks to**: `GET /art/:kind/:id`
   (`server/src/artApi.ts`), `POST /art/avatar`, `POST /art/asset/:type/:name`
   (`server/src/artSaveApi.ts`), the PNG gate (`server/src/art/sheetPng.ts`), the metadata guard
   (`server/src/art/characterDataGuard.ts`), and the room messages that write art:
   `deleteAsset`, `avatarToTemplate`, `avatarFromTemplate` (3.6.5), plus the Settings "Your
   avatar" / "Start from a template" controls that send the last two (3.9).
5. **Television screens**: the arrival ticket, the dialog (`client/src/ui/tvDialog.ts`), the
   picture packer (`client/src/media/tvPicture.ts`), the GIF decoder
   (`client/src/media/gifDecode.ts`), the shared numbers (`shared/src/office/tvScreen.ts`), the
   three routes (`server/src/tvScreenApi.ts`, `tvTickets.ts`, `tvScreenStore.ts`), the synced state
   and its renderer (`client/src/render/tvScreens.ts`, `OfficeScene` glue).

### 1.2 What it does not cover (owned by other specs)

- The room join, Colyseus schema decode, interpolation, camera, general rendering pipeline.
- The in-game **Zones panel** (create/edit/delete zones) and the **Assets panel** chrome in
  `OfficeScene`, except where they call into the editor/art routes (3.9, 3.10).
- The layout (Tiled) editor, chat, voice, Matrix, Mumble, login and 2FA screens.
- The meaning of pose columns when drawing a pawn (`poseFrames.ts`); this spec only needs the
  *editor's* use of tracks.

### 1.3 Authority model (must be preserved)

The client renders, forwards input and presents. Every decision in this area is made by the server
from the session: who is admin, who may edit gallery art, which television a picture goes on, what
a sheet may contain. Client-side checks (the editor's pixel budget, the quote linter, button
enabling) are UX only and must never be the only gate; a native client must keep them *and* tolerate
the server refusing anyway.

---

## 2. Feature inventory

IDs are stable. "UI" = user-visible behaviour, "WIRE" = observable on the network.

### 2.A Admin overlay

| ID | Behaviour |
|---|---|
| EDITORS-01 | UI: Admin overlay opens only for global admins: the `Admin site` row in the more-menu (shown only when `isAdmin`) and the `/admin-site` chat command (non-admins get the system line `/admin-site is for admins only.`). It is an in-window modal, never a navigation, so voice/Mumble sessions stay alive. One overlay at a time; opening a second closes the first. |
| EDITORS-02 | UI: Shell: header "Administration" with `Close` and `Sign out`; six tabs (Users, Zones, Meetings, Arcade, Quotes, Sign-in); a one-line toast area; the tab body. Backdrop click and Esc close. `Sign out` navigates to `GET /logout`. On open it fetches `whoami` once. Default tab is Users; the tab choice persists for the process lifetime only. |
| EDITORS-03 | WIRE/UI: Uniform error handling: HTTP 401 on a list call sends the user to the login page; 403 replaces the tab with "This page is for administrators only."; mutating failures become a red toast `"<Action>: <message>"` with a fixed code-to-text map. |
| EDITORS-04 | WIRE/UI: Users tab: table of accounts (login, role select, password set/-, 2FA on/-, status active/disabled, actions) and a Create-account card (login id, password, role). |
| EDITORS-05 | WIRE/UI: Change role from the table select; reverts the select on failure. |
| EDITORS-06 | WIRE/UI: Reset password via masked prompt with reveal and generate buttons. |
| EDITORS-07 | WIRE/UI: Disable (confirmed) / Enable an account. |
| EDITORS-08 | WIRE/UI: Reset 2FA (button only shown when the account has 2FA; confirmed). |
| EDITORS-09 | WIRE/UI: Delete account (confirmed). |
| EDITORS-10 | WIRE/UI: Zones tab: accordion table (chevron, zone, owner, status badges); exactly one detail panel open at a time. |
| EDITORS-11 | WIRE/UI: Zone owner row: Take ownership, Transfer owner (login-id input with autocomplete), Clear owner. |
| EDITORS-12 | WIRE/UI: Zone privacy row: Make private / Make public. |
| EDITORS-13 | WIRE/UI: Zone entry-password widget (set with show/generate, clear). Shared with the in-game Zones panel; callable by the zone owner too. |
| EDITORS-14 | WIRE/UI: Zone-admins widget (list, grant by login id, revoke). Shared; callable by the zone owner. |
| EDITORS-15 | WIRE/UI: "Who has access" table (owner plus ACL, add/remove) shown only while the zone is private. |
| EDITORS-16 | WIRE/UI: Per-zone arcade cabinets: per-cabinet game checklist with Save and "Use default". |
| EDITORS-17 | WIRE/UI: Meetings tab: ad-hoc meeting rooms table with Copy link and Delete (end room). |
| EDITORS-18 | WIRE/UI: Arcade tab: global default game list (checkbox per catalog game), Save. |
| EDITORS-19 | WIRE/UI: Quotes tab: one textarea for the talking-object quote pool with live lint that mirrors the server, Save, Revert. |
| EDITORS-20 | WIRE/UI: Sign-in tab, card 1: OIDC provider connection (issuer, client id, redirect URI, scopes, admin role) with per-field "source" line and per-field error focus. |
| EDITORS-21 | WIRE/UI: Sign-in tab, card 2: button presentation (offer button, label, auto-redirect). |
| EDITORS-22 | UI: Sign-in tab, card 3: read-only deployment settings (secret state, roles claim, adopt-existing, end-session). |
| EDITORS-23 | UI: Login-id autocomplete: at most 20 matches, substring on id or label, shows before typing. |
| EDITORS-24 | UI: Password generator: 12 chars from the unambiguous alphabet, cryptographically random. |
| EDITORS-71 | UI/WIRE: Leaving the admin overlay for auth reasons on the **desktop** build: `Sign out` and the 401 redirect both assign `window.location.href` to a server URL, which the Electron `will-navigate` guard (`desktop/src/main.ts:491-495`) blocks and opens in the **system browser** instead - the app stays signed in. Native must instead run the desktop sign-out (`POST /desktop/signout` with the bearer, clear the stored token, show the sign-in screen, as `client/src/desktop/boot.ts:65-83` does for the menu's `Log out`) for `Sign out`, and the desktop re-auth flow for a 401. Recorded as a **fix**, like EDITORS-17's link origin (section 9). |

### 2.B Pixel editor and avatar generator

| ID | Behaviour |
|---|---|
| EDITORS-30 | UI: Editor has three categories: `agent` ("Avatars", create allowed), `pet` ("Pets", create disallowed, spawn config, derived name), `me` ("My Avatar", one private skin, create disallowed). Entry points: Assets panel (admins) -> Edit/New/Copy; Settings -> Edit my avatar. The editor opens as an overlay on demand; Back returns to whichever opened it. |
| EDITORS-31 | UI: Gallery view (only reachable when no host `onBack` is set; kept for completeness): category tabs when more than one category, one card per template (thumbnail, label, Edit, Copy if creatable, Delete or Reset), `+ New`, Close. |
| EDITORS-32 | UI: New-character dialog: pick any template to copy from, or Blank. Blank = 16x32, `blankFrames` empty frames per direction (7 agents, 6 pets). |
| EDITORS-33 | UI: Edit session model: load template -> deep clone -> infer geometry from `down[1] ?? down[0]` -> normalise spec -> normalise pet config -> clear dirty. Dirty flag set by any change; leaving with unsaved changes asks "Discard unsaved changes?". |
| EDITORS-34 | UI: Name field: printable ASCII only, whitespace collapsed, max 32; Save disabled while empty (pets derive their name from the slot id and hide the field). |
| EDITORS-35 | UI: Frame size inputs W and H (1..64); resize crops or pads at the top-left; refused with a status line if it would exceed the pixel budget. |
| EDITORS-36 | UI: Track controls per category preset: add/remove frame, optional-track add/remove, per-track loop/pingpong toggle, caps (12 per track in UI). |
| EDITORS-37 | UI: Four direction tabs (Front, Back, Right, Left). Left is a real row: seeded from mirrored right and materialised on first edit. |
| EDITORS-38 | UI: Frame strip (thumbnails labelled "Track N"), paint canvas with grid, onion skin (previous frame at 25%), tools Paint / Erase / Pick / Select, Paste, colour input, "Clear current frame". |
| EDITORS-39 | UI: Shared pixel clipboard: marquee select copies on pointer-up, Paste stamps at the selection origin (or 0,0), clipped, replacing transparent cells too. Survives across frames and editors. |
| EDITORS-40 | UI: Live preview of a chosen pose in the current direction at the world's cadence (walk slowed 2x), bottom-anchored. |
| EDITORS-41 | UI: Pet spawn config row (active, min/max seconds, max concurrent) and behaviour switches whose labels come from the species relation table (`CHASES`). |
| EDITORS-42 | WIRE/UI: Save: encode PNG, POST with metadata header, show the server's refusal reason, reload the entry 250 ms after success. |
| EDITORS-43 | UI: Export: download `<name>.png` (always four rows) plus `<name>.json` manifest unless the layout is the historical default. |
| EDITORS-44 | UI: Import character: pick `.png` (+ optional `.json`) together; replaces the working copy after confirmation. |
| EDITORS-45 | UI: Import frames: side panel to load a PNG, define a cell grid (cell size, offset, gap), hover/click a cell to drop it into the selected frame (nearest-neighbour scaled). |
| EDITORS-46 | WIRE/UI: Delete (custom skins) / Reset (bundled, pets) via room message `deleteAsset`; list refreshes 250 ms later with no acknowledgement. |
| EDITORS-47 | WIRE/UI: Assets panel "Copy" of a custom/bundled skin: saves the template under the next free `char_<n>` via the admin route, without opening the editor. |
| EDITORS-48 | UI/WIRE: Avatar generator ("Create Character"): MetroCity layered parts (skin 6, hair 8 + none, outfit 6 + none), animated preview, `Save as my avatar` (POST `/art/avatar`), `Edit pixels` (save, then open the editor on the owned avatar). |
| EDITORS-49 | UI/WIRE: Settings "Save as template" prompt -> room message `avatarToTemplate` (admins only). Included here because it writes avatar art into the gallery (the reverse direction is EDITORS-72). |
| EDITORS-72 | UI/WIRE: Settings "Start from a template": a swatch row of every gallery template (no `pa:` skins, **no** random tile, nothing highlighted) - clicking one sends room message `avatarFromTemplate {templateId}`, which replaces the viewer's own avatar with a copy of that template (any signed-in user; 3.6.5). This is a third write path for avatar art besides `POST /art/avatar` and the editor. |
| EDITORS-73 | UI: Settings "Your avatar" block: a preview canvas of the owned avatar (front standing frame, fixed 4rem height, width by the art's aspect), buttons `✨ Create` (generator), `✏ Edit` (editor on `me`) and `Save as template`. `Edit` and `Save as template` are **disabled** until the owned avatar's template has art (`characterTemplatesWithArt()` contains `myAvatarId`); `Save as template` is **hidden** unless `assetsAdmin`. Hint below: `Your avatar is your own copy — editing or deleting a template never changes it.` |
| EDITORS-74 | UI: The editor closes when the user presses the pointer anywhere outside it: a window-level `pointerdown` whose target is not inside the menu bar, an open panel, `#pa-chars`, `#pa-c-import`, `#pa-cc` (generator), `#pa-modal`, `#pa-dialog-back` or `#pa-zpets` calls `setMenu(null)`, which runs the discard prompt (EDITORS-33) when dirty and closes the editor (`OfficeScene.ts:4772-4799`, `2887-2892`). Pressing on the world canvas is therefore a "leave editor" gesture. |
| EDITORS-75 | UI: Avatar generator lifecycle: a non-modal centred overlay (no backdrop, no Esc handling, z-index 88) built once per process - selection, facing and track **persist between opens**; initial state skin 0, hair 0, outfit 0 (not "none"), facing down, track walk. It is not closed by menu changes or outside clicks; only `✕`, `Cancel`, `Save` and `Edit pixels` close it. |

### 2.C Art delivery

| ID | Behaviour |
|---|---|
| EDITORS-50 | WIRE: `GET /art/:kind/:id` serves PNG sheets for kinds `character`, `pet`, `effect`, `vehicle` with a content-hash ETag, 304 on match, immutable caching when `?v=` is present. |
| EDITORS-51 | WIRE: Sheet store: each sheet is kept as an image; cells are addressed by (direction row, column); three-row sheets mirror right into left; seated placeholder shifts down 28% of frame height. |
| EDITORS-52 | WIRE: Asset messages `characterSpritesLoaded`, `playerAvatar`, `playerAvatarGone`, `petSpritesLoaded` register/replace/forget sheets; `furnitureAssetsLoaded` is out of scope. |
| EDITORS-53 | WIRE: Effect sheets (`/art/effect/<id>`) and vehicle sheets (`/art/vehicle/<id>`) are fetched during loading, registered under `fx:<id>` and `veh:<id>`, and a failure is non-fatal. |
| EDITORS-54 | WIRE: Save routes `POST /art/avatar` (own avatar, any signed-in user) and `POST /art/asset/:type/:name` (admin): PNG body, `x-pixel-sheet` JSON header, answers `{ok:true}` or `{error}`. |
| EDITORS-55 | WIRE: Server-side gate order for a saved sheet (byte cap, signature, IHDR, geometry, then decode and canonical re-encode, then metadata validation). The native client must never send what this refuses and must show the reason when it does. |

### 2.D Television screens

| ID | Behaviour |
|---|---|
| EDITORS-60 | WIRE/UI: Arriving at a television placement (walk-then-fire) makes the room send `tvScreenReady {ticket, showing}` to that client only; the client opens the Television dialog. |
| EDITORS-61 | UI: Television dialog: hint text, status line, `Choose picture...`, `Switch off` (only when `showing`), Cancel; a single in-flight operation; closes on success. |
| EDITORS-62 | UI: Picture packer: any decodable image or GIF -> one PNG grid of equal frames plus a delay per frame, bounded 128x96 x 48 frames, 2048 px wide. |
| EDITORS-63 | UI: GIF decoder (own implementation): LZW, palettes, interlace, transparency, disposal 0-3, composited full-screen RGBA per kept frame. |
| EDITORS-64 | UI: Long GIFs are thinned evenly to 48 frames with delays summed per kept frame. |
| EDITORS-65 | WIRE: `POST /tv/screen` upload with `x-pixel-tv` metadata; ticket-gated; answers `{ok:true}` or `{error}`. |
| EDITORS-66 | WIRE: `POST /tv/screen/clear` switches a television off by ticket. |
| EDITORS-67 | WIRE: `GET /tv/<zone>/<col,row>/<hash>` serves the current picture only. |
| EDITORS-68 | WIRE: `RoomState.tvScreens` (map keyed `"col,row"`) -> `{src, frameW, frameH, delays[]}`; added/changed/removed entries drive the layer. |
| EDITORS-69 | UI: Television layer: contain-fit letterboxed in `#050505`, linear filtering, per-picture texture shared between televisions, frame phase local, texture released when unused, render loop kept awake while any television animates. |
| EDITORS-70 | UI: Television glass geometry: the placement's `screen` rect in art pixels scaled to the drawn size, mirrored with flips, hidden entirely when the piece has any rotation. |

---

## 3. Contracts, exact

All quoted values are from the cited line. Where a value is derived, the derivation is shown.

### 3.1 HTTP transport conventions used by every surface here

- Desktop uses `serverFetch(path, init)` (`client/src/net/room.ts:37-45`): resolves a *path* against
  the configured server origin, and if running as the desktop app adds `Authorization: Bearer
  <token>` (token from the preload bridge, never persisted by the renderer). A browser relies on the
  same-origin session cookie. **Native client = the desktop path**: always bearer, never cookie.
- The admin API wrapper `req()` (`client/src/admin/api.ts:147-168`) does the same with its own
  header code and with `credentials: 'omit'` on desktop, `cache: 'no-store'`, and sets
  `Content-Type: application/json` only when a body is present. It never throws: network failures
  return `{ok:false, status:0, error:<exception message>}`; a non-JSON body becomes `{}`
  (`await res.json().catch(() => ({}))`, `api.ts:163`); `error` is `data.error` when `!res.ok`.
- Server auth for everything below resolves the caller with `userIdFromCookie(...) ??
  userIdFromBearer(...)` (`server/src/artSaveApi.ts:95-96`, `adminApi.ts:46-47`,
  `tvScreenApi.ts:66-67`). No bearer or an unknown bearer -> `401 {"error":"unauthorized"}`.
- Custom request headers are allow-listed for the cross-origin preflight, which the desktop app
  needs: `x-pixel-sheet` and `x-pixel-tv` (`server/src/index.ts:241-242`). A native HTTP client
  makes no preflight, but must send exactly these header names (case-insensitive).
- GET gate: `/art/*`, `/tv/*` and `/admin/*` are behind the session gate (not on the anonymous
  allow-list); a native client always sends the bearer.

### 3.2 Admin REST contract (`client/src/admin/api.ts`, server `server/src/adminApi.ts`)

Request bodies are `application/json`. Server body limit is 16 KB (`adminApi.ts:44`), except
`PUT /admin/talking-quotes` at 256 KB (`adminApi.ts:392`). "A" = requires global admin
(`admin()` guard, `adminApi.ts:49-61`: 401 `unauthorized` if no caller, 403 `forbidden` if not
admin). "ZC(cap)" = `zoneCapabilityAuth` (`adminApi.ts:73-92`): 401 if no caller, 403 `forbidden` if
`can(principal, cap, env, {zoneId})` fails (global admin, or the zone's owner for these caps).

| Method path | Auth | Request body | 200 response | Error statuses and `error` strings |
|---|---|---|---|---|
| `GET /admin/whoami` | A | - | `{userId, name}` | 401, 403 |
| `GET /admin/users` | A | - | `{users: AdminUser[]}` | 401, 403 |
| `POST /admin/users` | A | `{loginId, password, role}` | `{ok:true, user}` | 400 `invalid login id`, 409 `user exists`, 400 `weak password` (`adminApi.ts:116-126`) |
| `PATCH /admin/users/:id` | A | any of `{role?, password?, disabled?, resetTotp?}` | `{ok:true, user}` | 404 `not found`, 400 `invalid role`, 409 `last admin`, 400 `weak password`, 409 `cannot disable yourself` (`adminApi.ts:128-174`) |
| `DELETE /admin/users/:id` | A | - | `{ok:true}` | 404 `not found`, 409 `cannot delete yourself`, 409 `last admin` (`adminApi.ts:176-202`) |
| `GET /admin/zones` | A | - | `{zones: AdminZone[]}` | 401, 403 |
| `PUT /admin/zone/:id/private` | A | `{private: bool}` | `{ok:true, private}` | 404 `no such zone` |
| `PUT /admin/zone/:id/owner` | A | `{ownerId: string\|null}` (`''` and null clear) | `{ok:true, ownerId, ownerName}` | 404 `no such zone`, 400 `no such user` |
| `GET /admin/zone/:id/members` | A | - | `{owner: Member\|null, admins: Member[], acl: Member[]}` | 404 `no such zone` |
| `POST /admin/zone/:id/acl` | A | `{userId}` | `{ok:true}` | 404, 400 `no such user` |
| `DELETE /admin/zone/:id/acl/:userId` | A | - | `{ok:true}` | 404 |
| `GET /admin/zone/:id/admins` | ZC(zone.grantAdmin) | - | `{admins: Member[]}` | 401/403/404 |
| `POST /admin/zone/:id/admins` | ZC(zone.grantAdmin) | `{userId}` | `{ok:true}` | 400 `no such user` |
| `DELETE /admin/zone/:id/admins/:userId` | ZC(zone.grantAdmin) | - | `{ok:true}` | 404 |
| `PUT /admin/zone/:id/password` | ZC(zone.managePassword) | `{password: string}`; `''` clears | `{ok:true, locked: bool}` | 404 `no such zone`, 400 `weak password` (`adminApi.ts:314-323`) |
| `GET /admin/meeting-rooms` | A | - | `{rooms: AdminMeetingRoom[]}` | 401, 403 |
| `DELETE /admin/meeting-rooms/:slug` | A | - | `{ok:true}` | 404 `not found` |
| `GET /admin/arcade/default-games` | A | - | `{gameIds: string[]}` | 401, 403 |
| `PUT /admin/arcade/default-games` | A | `{gameIds: string[]}` | `{ok:true, gameIds}` (unknown ids dropped) | 400 `bad gameIds` |
| `GET /admin/zone/:id/arcade-cabinets` | A | - | `{cabinets: AdminArcadeCabinet[]}` | 404 |
| `PUT /admin/zone/:id/arcade-cabinet` | A | `{key: "col,row", gameIds: string[]\|null}` | `{ok:true, effective: string[]}` | 404, 400 `bad cabinet key`, 400 `bad gameIds` |
| `GET /arcade/catalog` | public | - | `{games: ArcadeGame[]}` | - |
| `GET /admin/talking-quotes` | A | - | `{text, count, maxQuoteLength, maxTextLength}` | 401, 403 |
| `PUT /admin/talking-quotes` | A | `{text}` | `{text, count}` (note: no `ok`) | 400 `{error, rejected: [{line,text,why}]}` |
| `GET /admin/oidc` | A | - | see 3.2.2 | 401, 403 |
| `PUT /admin/oidc` | A | patch, see 3.2.2 | `{ok:true, presentation, configured, secretActive}` | 400 `bad body`, 400 `{error, field}` |

Numeric limits that the client may rely on: `MIN_PASSWORD_LEN = 6`, `MAX_PASSWORD_LEN = 128`
(`server/src/userStore.ts:17,19`); login id is normalised server-side (trim, lowercase, strip
non-`\x21-\x7e`, cut 32: `userStore.ts:61-67`); `MAX_QUOTE_LEN = 120`, `MAX_QUOTES_TEXT = 65536`
(`server/src/quotes.ts:45,50`); `MAX_LABEL_LEN = 32`, `CALLBACK_PATH = '/auth/oauth/callback'`
(`server/src/oidc/adminSettings.ts:54,61`).

Client-side typed shapes (`api.ts:10-130`) a native client must decode with the same names:

- `AdminUser {userId, username, role: 'admin'|'user', hasPassword, disabled, totp}`.
- `AdminZone {id, label, locked, ownerId: string|null, ownerName: string|null, private}`.
- `Member {userId, name, isAdmin}` (zone members, ACL, zone admins).
- `AdminArcadeCabinet {key, name, override: string[]|null, effective: string[]}`.
- `AdminMeetingRoom {slug, ownerId, ownerName, label, createdAt, expiresAt (ms), hasPassword, expired, ownerDisabled}`.
- `AdminTalkingQuotes {text, count, maxQuoteLength, maxTextLength}`; `RejectedQuoteLine {line, text, why}`.

#### 3.2.1 Error-code to text map (`client/src/admin/main.ts:257-268`)

`fail(prefix, error)` shows toast `"<prefix>: <text>"` in the error style (`#pa-adm-toast.err`,
colour `#f0a6a2`). `<text>` is the mapped string, else the raw `error`, else `failed`:

| `error` | shown |
|---|---|
| `last admin` | the last admin cannot be removed or demoted |
| `weak password` | password too short (min 6 characters) |
| `user exists` | a user with that login id already exists |
| `invalid login id` | invalid login id |
| `cannot delete yourself` | you cannot delete your own account |
| `cannot disable yourself` | you cannot disable your own account |
| `forbidden` | not allowed |

`prefix` values by action, verbatim: `Create`, `Change role`, `Reset password`, `Disable` /
`Enable`, `Reset 2FA`, `Delete`, `Take ownership`, `Set owner`, `Clear owner`, `Set private`, `Add`,
`Remove`, `Save default games`, `Load quotes`, `Save quotes`, `Load sign-in settings`,
`Save sign-in settings`, `Load arcade cabinets`, `Save cabinet games`, `Reset cabinet games`, and from
the shared widgets `Clear password`, `Set password`, `Load zone admins`, `Grant`, `Revoke`.
Success toasts (also the single `#pa-adm-toast` line, replaced each time, never auto-cleared):
`Created "<id>".`, `"<id>" is now <Admin|User>.`, `Password reset for "<id>".`,
`"<id>" disabled.` / `"<id>" re-enabled.`, `Two-factor sign-in reset for "<id>".`,
`Deleted "<id>".`, `You now own <label>.`, `<label> is now ownerless.`,
`<label> is now owned by <ownerName>.`, `<label> is now private.` / `... public.`,
`Link copied to clipboard.` (or the link itself if the clipboard write fails),
`Meeting room deleted.`, `Default games saved (<n>/<m>).`, `Saved "<cabinet label>".`,
`"<label>" reset to the default list.`, `Quotes saved (<count>).`,
`Provider connection saved.` / `Saved — single sign-on is still incomplete.`,
`Sign-in settings saved.`.

#### 3.2.2 OIDC settings payloads (`api.ts:58-115`, server `adminApi.ts:451-553`)

`GET /admin/oidc` returns:
`{configured, presentation:{label:string|null, showButton, autoRedirect}, maxLabelLength,
callbackPath, connection:{issuer, clientId, redirectUri, scopes, adminRole}, secret:{configured,
active}, environment: {envLabel, rolesClaim, claimExisting, endSession} | null}` where each
`connection.*` is `{value, override, env, source: 'admin'|'env'|'unset'}`.

`PUT /admin/oidc` body is one object holding either or both of: presentation `{label: string|null,
showButton: bool, autoRedirect: bool}`; connection `{issuer, clientId, redirectUri, scopes,
adminRole}` (any subset; the connection card always sends all five, trimmed). An empty string clears
an override. A refused connection value returns 400 `{error: <reason to show>, field: <key>}` and
nothing is stored. The presentation card sends `label: null` when the trimmed input is empty
(`main.ts:1292-1296`) but otherwise the **untrimmed** `labelInput.value`.

### 3.3 Admin UI behaviour details

#### 3.3.1 Overlay shell (`main.ts:270-349`)

- Container: modal, `min(64rem, 94vw)` x `min(90vh, 50rem)`, max 94vw/94vh, background `#141312`,
  radius .7rem, flex column. Backdrop `rgba(0,0,0,.55)`. Page content area max width 64rem
  centred, body scrolls vertically.
- Close paths: `Close` button, Esc (native dialog cancel), mousedown on the backdrop itself.
  On close the element is removed and the singleton cleared. Opening while one is open closes the
  old one first (`main.ts:308`).
- Header buttons: `✕ Close`, `Sign out` (`gotoLogout`: navigate to `<origin>/logout`,
  `room.ts:96-98`; on the desktop build that navigation is refused by the window's navigation guard
  and the URL opens in the system browser, leaving the app signed in - see EDITORS-71 for what the
  native client does instead). `whoami` is fetched once at shell build; if it fails `me` stays null and the
  `Take ownership` item is disabled (`main.ts:290`, `:696`).
- Tab bar: Users | Zones | Meetings | Arcade | Quotes | Sign-in. Selecting a tab sets the module
  variable `tab`, re-renders the whole body; the active tab has a 2 px accent underline `#c51a1b`.
  Every tab refetches its data on each render (no cache) except the arcade catalog, which is
  fetched once per process (`ensureArcadeGames`, `main.ts:366-372`).
- Menus: one "⋮ Actions" dropdown open at a time; a document-wide click closes all
  (`main.ts:193-235`). The dropdown opens below the button, right-aligned
  (`left = max(4, rect.right - menuWidth)`, `top = rect.bottom + 4`).
- Save flash: after a successful Save in a button row a `✓ Saved` mark (or `✓ Reset`) shows for
  1600 ms; re-triggering restarts the timer (`flashSaved`, `main.ts:237-249`).

#### 3.3.2 Users tab (`main.ts:374-496`)

- Re-fetch on every render. A 401 triggers `redirectToLogin()` (navigates to `<origin>/`,
  `room.ts:91-93`; on desktop this opens the system browser, EDITORS-71), 403 shows "This page is for administrators only." in a card.
- Create form: login id input (size 16, trimmed before send), password input (masked, sent as
  typed, not trimmed), role select defaulting to `User`. On success: toast, clear both inputs,
  re-render the tab.
- Table columns `Login | Role | Password | 2FA | Status | Actions`. Login cell is
  `<userId>` plus ` ★` when admin. Role select options `Admin`, `User`. Password cell `set` or
  `—` (muted). 2FA cell `on` or `—`. Status cell `⛔ disabled` (class status-off) or `active`.
- Role change: on `change` PATCH `{role}`; success toast + re-render; failure: restore the select's
  previous value and `fail('Change role', ...)`.
- Reset password: masked prompt `New password for "<id>" (min 6 chars):` with eye toggle and a
  dice button that fills `generatePassword()` and reveals it; cancel returns null and sends
  nothing; otherwise PATCH `{password}` with the entered string (the client does **not** pre-check
  length; the server's 400 `weak password` is what shows).
- Disable: confirm text is exactly `Disable account "<id>"? They'll be signed out and can't log in —
  their meeting rooms stop working too, until re-enabled.` with confirm label `Disable`, danger
  style; enabling asks nothing. PATCH `{disabled: bool}`.
- Reset 2FA: shown only when `u.totp`; confirm `Turn off two-factor sign-in for "<id>"? Their
  password alone will sign them in until they set it up again.` label `Reset 2FA`, danger;
  PATCH `{resetTotp: true}`.
- Delete: confirm `Delete account "<id>"? This removes its avatar, meeting rooms and room
  assignments.` label `Delete`, danger; DELETE. Server side effects the user may observe:
  server kicks a disabled/deleted/password-reset account's live connection.
- Action button order in the row: `Reset password`, `Reset 2FA` (conditional), `Enable|Disable`,
  `Delete`.

#### 3.3.3 Zones tab (`main.ts:509-818`)

- Intro card text and one `Zones · <n>` card with a table `(chevron) | Zone | Owner | Status`.
  Status badges: `🔒 password` if `locked`, `🔐 private` if `private`, `open` if neither (both
  badges may show).
- Click a row toggles its detail row directly beneath it (colSpan 4); opening one removes any other
  open detail row and clears the `open` class of other rows (`main.ts:568-587`). The chevron
  rotates via the `open` class.
- After owner/password/privacy changes `refreshZoneRow` re-fetches `GET /admin/zones`, replaces
  only that zone's summary row and, if it was open, rebuilds its detail panel in place; if the
  re-fetch fails or the zone vanished nothing changes (`main.ts:589-617`).
- Detail panel sections in this order: a Field|Value|Actions table with `Owner` and `Privacy`
  rows; `Password` section (EDITORS-13); `Zone admins` section (EDITORS-14, always shown);
  `Who has access` (EDITORS-15, **only** when `z.private`); `Arcade cabinets` (EDITORS-16).
- Owner row: value `ownerName` or `(none)`; Actions menu with
  `👑 Take ownership` (disabled when `me` unknown or already owner; PUT `{ownerId: me.userId}`),
  `🔁 Transfer owner…` (swaps the value cell for a login-id input with autocomplete and the actions
  cell for `Set owner` / `Cancel`; empty input after trim does nothing; PUT `{ownerId: <trimmed>}`),
  `✕ Clear owner` (danger, disabled when no owner; PUT `{ownerId: null}`).
- Privacy row: value `🔐 private` or `public`; one primary button `Make public` / `Make private`;
  PUT `{private: !z.private}`; toast uses the server's returned value.
- Members table: toolbar with login-id input + `+ Add to access list` (trimmed, empty ignored; POST
  acl; on success clear and refetch table, else `fail('Add')`). Table `Name | Role | Actions`;
  rows: owner (`👑 Owner`, no remove), then each ACL member (`✓ Access list`, `Remove` danger ->
  DELETE acl, refetch). Name cell prefixed `★ ` for global admins. Empty state row "No one has
  special access yet." (muted, colSpan 3). Note the response also has `admins`; this table ignores
  it.
- Zone password widget (`zonePasswordWidget.ts`): state view shows `🔒 locked` or `— not locked`
  and buttons `🔑 Set new password…`, `✕ Clear lock` (disabled when not locked). Edit view: masked
  input, `👁`/`🙈` toggle (titles `Show password`/`Hide password`), `🎲 Generate` (fills, reveals),
  `Set`, `Cancel`. Both set and clear call `PUT /admin/zone/:id/password`
  with `{password: <text>}` (clear sends `''`); on success it adopts `res.data.locked`, calls
  `onChange(locked)` (admin overlay re-fetches the zone row) and returns to the view.
  Failures call `onError('Set password'|'Clear password', error)`.
  The `Set` value is sent **untrimmed and unchecked**: `Set` with an empty input sends `''` and
  therefore **clears** the lock (server: `''` -> no password, `adminApi.ts:313-323`); a non-empty
  value shorter than 6 gets 400 `weak password`. The edit view focuses the input on open; its
  placeholder is `new password`.
- Zone admins widget (`zoneAdminsWidget.ts`): list rows `[★ ]<name>` with `Revoke`; empty text
  "No zone-admins yet."; toolbar input (placeholder `login id`, maxlength 32) + `Grant`;
  grant sends the trimmed id, ignores empty, clears the input and refetches on success; revoke
  refetches on success; initial fetch on construction.
- Arcade cabinet rows: one per cabinet, label `🕹 <name or "Cabinet <key>">`, status
  `<effective.length>/<games.length> games (custom|default)`, `Edit` toggles the checkbox editor.
  Checkboxes pre-ticked from `effective`. `Save` sends `{key, gameIds: <checked ids>}`;
  `Use default` (disabled while `override` is null) sends `{key, gameIds: null}`, then re-ticks
  from the response's `effective`. Empty zone: "No arcade cabinets in this zone's saved layout."

#### 3.3.4 Meetings tab (`main.ts:826-901`)

Cards with intro text, then `Rooms · <n>`; empty state "No meeting rooms have been created yet.".
Columns `Owner | Label | Created | Expires | Password | Status | Actions`. Owner cell is
`ownerName` plus ` ⛔` if `ownerDisabled`. Label `m.label || '—'`. Dates use the platform locale
`{year:'numeric', month:'short', day:'numeric', hour:'2-digit', minute:'2-digit'}` of
`createdAt`/`expiresAt` ms. Password cell `🔒 set` or `—`. Status precedence:
`owner disabled` > `expired` > `active`. `Copy link` copies
`<server origin>/meet/<encodeURIComponent(slug)>`. `Delete` asks `End the meeting room "<label or
slug>" (owner: <ownerName>) now? The link stops working immediately.` label `End room`, danger;
DELETE; success toast `Meeting room deleted.` and re-render. **Native note:** the web client builds
the link from `location.origin`, which on the desktop app is `app://...`; the native client must use
the configured *server* origin (this is a defect in the web code on desktop).

#### 3.3.5 Arcade tab (`main.ts:903-953`)

Fetch catalog (once) and `GET /admin/arcade/default-games` in parallel. Empty catalog -> "No games
in the arcade catalog.". Otherwise a checklist (one label+checkbox per catalog game, text
`game.title`, keyed by `game.id`), initially ticked from `gameIds` (or all if absent). `Save`
sends the ticked ids in catalog order; success flashes and toasts `Default games saved (n/m).`.

#### 3.3.6 Quotes tab (`main.ts:955-1058`)

- Load: on failure `fail('Load quotes', ...)`.
- Textarea: no spellcheck, `maxlength = maxTextLength`, placeholder
  `# a comment\nThe first quote.\nThe second one.`.
- Lint on every input (and once at load), exactly mirroring `parseQuotes` but with the client's own
  `why` strings: strip a leading U+FEFF; split on `\r\n?|\n`; each line trimmed; blank or
  `#`-prefixed lines ignored; a line is rejected when `length > maxQuoteLength` (`<n> characters,
  at most <max>`), or matches `[\u0000-\u001f\u007f-\u009f]` (`contains a control character`), or
  repeats an earlier line (`the same quote as line <k>`); otherwise it counts. Problem list items:
  `Line <n>: <why> — <text, cut to 60 chars + …>`.
  Exactness rules (`checkQuotes`, `main.ts:1030-1052`): the three tests are applied in that order
  and only the **first** failing one is reported per line; only **accepted** lines enter the
  duplicate table, so `<k>` is the line number of the first *accepted* occurrence and a repeat of a
  rejected line is judged on its own merits; `<n>` is the 1-based index in the split (comment and
  blank lines count). "Trimmed" is ECMAScript `String.prototype.trim`, which strips the ECMAScript
  WhiteSpace and LineTerminator sets (incl. U+00A0, U+FEFF, U+1680, U+2000-U+200A, U+2028/9,
  U+202F, U+205F, U+3000) - not Rust's `char::is_whitespace` set (which differs, e.g. it excludes
  U+FEFF and includes U+0085). Port the exact set or the lint disagrees with the server.
- Status text `<count> quote(s)` plus ` · unsaved changes` when the text differs from the last saved
  text. `Save` disabled when not dirty or any line rejected; `Revert` disabled when not dirty.
- Save: PUT `{text: <area.value>}`. On `r.ok && r.data`: adopt `data.text` (server normalises BOM and
  line endings to `\n`), refresh, flash, toast. Otherwise: show the server's `rejected` list if any
  (it replaces the local list), re-enable Save, `fail('Save quotes', error)`.
- Length unit: `text.length` is UTF-16 code units in JS; `maxQuoteLength` (120) and
  `maxTextLength` (65536) are counted in those units on both sides. A native client must count
  UTF-16 units, not scalar values or bytes, or its lint will disagree with the server on any
  non-BMP character.

#### 3.3.7 Sign-in tab (`main.ts:1064-1378`)

Three cards in order. Texts below are normative where they carry a rule; prose hints may be
reflowed but not reworded.

- **Provider connection**: five labelled text inputs (ids `issuer`, `clientId`, `redirectUri`,
  `scopes`, `adminRole`; labels `Issuer URL`, `Client id`, `Redirect URI`, `Scopes`, `Admin role`).
  Each input starts with `field.override`; placeholder is `field.env` if set else a sample
  (`https://your-instance.zitadel.cloud`, `123456789@your_project`,
  `https://this-server.example.com<callbackPath>`, `openid profile email`, `admin`). A per-field
  source line: typed value -> `In use: <value>` plus ` (overrides the deployment)` when an env value
  exists; empty with env -> `From the deployment: <env>`; else `Not set anywhere yet.`. A
  `Use deployment's` button (tooltip = env value) exists only when both an override and an env
  value exist; it clears the input and refreshes the source line. Two conditional warnings above
  the fields: not configured -> "Single sign-on is off: all three fields below need a value, from
  here or from the environment. Until then the sign-in screens offer login id + password only.";
  secret configured but not active -> the "client secret is NOT in use" warning. `Save connection`
  sends all five trimmed; disables itself during the call. On failure it focuses the input named by
  `data.field` (if that is one of the five) and toasts `r.error ?? 'Could not save the provider
  connection.'` (error style). On success: flash, toast, then **re-render the whole tab** (sources,
  secret line and warnings all change). The re-render re-fetches `GET /admin/oidc` and replaces the
  card, so the `✓ Saved` flash is visible only until that GET answers; the toast line survives.
  Each field also carries a fixed hint paragraph (`main.ts:1154-1195`, reproduce verbatim) between
  the input row and the source line.
- **Sign-in button**: two checkbox rows (`Offer the sign-in button`, `Send new visitors straight to
  the provider`; clicking the label toggles the box) and a label input (`maxlength =
  maxLabelLength`, placeholder `environment.envLabel` or `Zitadel`). Save sends
  `{label: trimmed==='' ? null : untrimmed value, showButton, autoRedirect}`; on success the label
  input is overwritten with the server's returned `presentation.label ?? ''` (the server trims and
  caps) and the toast is `Sign-in settings saved.`.
- **Deployment settings** (read-only): definition list `Client secret` (three wordings),
  and if `environment` is non-null `Roles claim`, `Adopt matching accounts`, `Sign out at provider`;
  if null a muted explanation. Secret value is never present in any payload.

#### 3.3.8 Autocomplete and password generator

- `generatePassword(length=12)`: alphabet
  `ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789` (54 chars: no `0 O 1 l I`), each
  character `alphabet[randomByte % 54]` from a CSPRNG (`generatePassword.ts:4-8`). The modulo bias
  is part of the current behaviour; a native port may use unbiased sampling (nobody can observe it)
  but must keep alphabet and length.
- Login-id datalist: `filterUserDatalist` shows at most `AUTOCOMPLETE_MAX = 20` users; empty query
  shows the first 20 in list order; query is trimmed, lower-cased, substring match against `userId`
  or `label` (`label = username || userId`); each option value is the `userId`, display text
  `[★ ]<label> (<userId>)`. Rebuilt on input and on focus.

### 3.4 Dialog primitives used here (`client/src/ui/dialog.ts`, `paDialog.ts`)

- `confirmDialog(message, {confirmLabel='OK', cancelLabel='Cancel', danger})` -> bool. Enter =
  confirm, Esc / backdrop = false. Message `white-space: pre-wrap`. Button focus starts on OK.
- `passwordPromptDialog(message)` -> string|null (masked; eye; dice).
- `promptDialog(message, default, {maxLength})` -> string|null.
- `openPaDialog({title, body, buttons, ...})`: a Cancel button and an `✕` are added unless
  `dismissable:false`; a button handler returning exactly `false` keeps the dialog open
  (`paDialog.ts:118-121`); every other return closes it. Only one `openPaDialog` dialog is open at
  a time (opening a second closes the first, `paDialog.ts:88`). A confirm raised from an open
  panel stacks above it and the panel below is inert.

### 3.5 Shared limits for sheets and specs

From `shared/src/office/sprites/characterSpec.ts`:

| Constant | Value | Line |
|---|---|---|
| `MAX_CHAR_DIM` | 64 | 18 |
| `MAX_TRACK_FRAMES` (store cap) | 64 | 20 |
| `MAX_SHEET_CELLS` | `4 * 24 * 64 * 64 = 393216` | 41 |
| `DEFAULT_CHARACTER_SPEC` | frame 16x32; tracks walk 3 pingpong, typing 2 loop, reading 2 loop, coffee 2 loop (`COFFEE_FRAME_COUNT = 2`, `constants.ts:45`) | 64-72 |
| `PET_SPRITE_SPEC` | frame 16x16; walk 3 pingpong, sit 2 loop, idle 1 loop, talk 2 loop | 91-99 |
| Pet interval clamp | `minSec`/`maxSec` in [5, 3600], max concurrent [1, 8] | 158-160 |

`resolvePetConfig` (lines 163-191) and `resolveCharacterSpec` (198-226) are **ported behaviour**: the
editor calls them on load. A native implementation must reproduce them bit-for-bit (they are pure
and need golden fixtures, section 8). Key rules: pet `behaviors` reads the new key first then the
legacy one (`chase` <- `chaseCats`, `flee` <- `fleeDogs`, `feedDrink` <- `drink`), non-boolean ->
default true, `active` is `o.active !== false`; spec dimensions are `Math.round(Number(v))`,
`<1` or non-finite -> default (16 or 32), `>64` -> 64; tracks need a trimmed non-empty `name` and
`frames` in [1, 64] after rounding, `play` is `'pingpong'` only when exactly that string else
`'loop'`, an empty parsed list falls back to the default tracks.

Editor-side constants (`CharacterEditor.ts`): `CELL = 13` (line 50), `MAX_DIM = 64` (52),
`MAX_TRACK_FRAMES = 12` UI cap (54), `MAX_FRAMES = 64` (56), `SHEET_ROWS = [down, up, right]` (58),
`DIRS = [down, up, right, left]` (59), labels Front/Back/Right/Left (60).

### 3.6 Art delivery contract

#### 3.6.1 `GET /art/:kind/:id` (`server/src/artApi.ts:232-258`)

- `kind` in `character | pet | effect | vehicle`; anything else, or an id the server cannot resolve
  -> `404 {"error":"not found"}`.
- `pet` ids match `^(dog|cat|bird)_(\d+)$`; `character` ids are gallery ids (`char_<n>`) or
  `pa:<userId>` (a player avatar, prefix `PLAYER_AVATAR_SKIN_PREFIX = 'pa:'`,
  `shared/src/protocol.ts:119`); `effect` ids are `EFFECT_SHEETS[].id`; `vehicle` ids are
  `VEHICLE_ART[].id`.
- Response: `Content-Type: image/png`, `ETag: "<12 hex>"` (first 12 hex chars of SHA-1 of the served
  bytes for stored/bundled PNGs, `artUrl.ts:57`), `Cache-Control: private, max-age=31536000,
  immutable` when the query has `v`, otherwise `private, no-cache`.
- Conditional request: if `If-None-Match` equals the ETag byte-for-byte (including the quotes) the
  answer is `304` with no body. The native client should send the stored ETag on revalidation and
  may also cache by URL (the URL carries the hash in `?v=`).
- Effect sheet table (`shared/src/office/effects.ts`): `scuffle` 32x32x4, `matrix-rain` 32x128x1,
  `beam` 32x128x1, `phoenix` 24x32x6, `implode` 16x16x4, `smoke` 24x24x5, `fold` 32x16x4 (frameW x
  frameH x frames). Files live in `assets/effects/<id>.png`. Vehicle table
  (`shared/src/office/race/kartArt.ts`): ids `car-red, car-blue, car-yellow, car-green,
  car-orange, car-violet, car-cyan, car-pink`, each `w=40, h=32`, files `assets/vehicles/<id>.png`.

#### 3.6.2 Asset messages (room channel `m`, `client/src/net/bridge.ts`)

- `characterSpritesLoaded {characters: [{id, data}], bundledIds: string[]}`: for every entry,
  `data.url` (path with `?v=<hash>`) is fetched via `serverFetch`; the frame size is
  `data.artFrame ?? data.spec.frame`, defaulting to 16x32; the sheet is registered under `id`
  (`bridge.ts:47-60`). A fetch failure is logged and the entry stays without art (the renderer
  skips that character). Then `setCharacterTemplates(list)` and every cached player avatar is
  re-applied on top. `bundledIds` marks non-deletable skins (anything else is user-added,
  deletable).
- `playerAvatar {id: "pa:<user>", url?, artFrame?, name, spec?, petConfig?}` or the legacy
  `{id, data}` with pixels: register the sheet under `id`, remember the entry, upsert the template.
- `playerAvatarGone {id}`: forget the avatar, remove the template, `forgetSheet(id)`.
- `petSpritesLoaded {dogs[], cats[], birds[]}`: sheet ids are `dog_<i>`, `cat_<i>`, `bird_<i>` by
  array index; frame size from `artFrame ?? spec.frame`, default 16x32 (pets always carry one;
  the server supplies the pet fallback 16x16).
- Whenever the server's asset set changes (any save/delete), the room re-sends the relevant
  message; because the URL's `v` changes, `registerSheet` replaces the sheet and drops its cached
  atlas frames. **There is no per-save ack message**: a client learns by receiving the new
  message (the editor reloads its entry 250 ms after a successful POST to give that message time
  to land, `CharacterEditor.ts:1250`).
- A **failed** (re-)fetch neither registers nor forgets: an id that already had a sheet keeps
  drawing its **old** art under the new metadata (`withSheet`, `bridge.ts`), and a skin that has
  never loaded stays art-less. `characterSpritesLoaded` replaces the template list but never calls
  `forgetSheet` for ids that disappeared (a deleted `char_<n>` keeps its sheet in memory; bounded
  by the number of distinct ids ever seen - native should release them, which is unobservable).
- The template list is replaced only after **every** sheet fetch of the message has settled
  (`Promise.all`), so the editor and menus never see a half-updated gallery.

#### 3.6.3 Sheet store (`client/src/art/sheetStore.ts`)

- A registered sheet keeps the decoded image, `frameW`, `frameH`, `cols = max(1, floor(width /
  frameW))`, `rows = max(1, floor(height / frameH))` (lines 43-52). Replacing a sheet discards
  everything cached for it.
- Direction row order in a file: **down, up, right, left** (rows 0-3). Facing -> row via
  `sheetRowForDir`: DOWN 0, UP 1, RIGHT 2, LEFT 3 (`poseFrames.ts:35-46`); passing a facing where a
  row is wanted (or vice versa) is a documented bug source.
- Cell lookup `(dir, col, seated)` (lines 85-107): `col` clamped to `[0, cols-1]`; `wantRow =
  rowForDir(dir)`; if `wantRow === 3 && rows < 4` the cell is the mirror of row 2 (horizontal flip,
  done once at pack time); otherwise `srcRow = min(wantRow, rows - 1)`; seated placeholder shifts
  the cell down by `max(2, round(frameH * 0.28))` pixels and clips.
- Row-addressed lookup (vehicle layers) clamps both row and column (lines 117-128).
- Pixel read (editor, Matrix effect): `gridFromImageData` (`art/sheet.ts:31-48`) emits `''` for
  alpha 0, `#rrggbb` for alpha 255, `#rrggbbaa` (lower-case hex) otherwise; out-of-image reads are
  `''`.
- `sheetTemplate(id)` returns all four rows as arrays of `cols` frames each, with left materialised
  by mirroring when the file has three rows (lines 150-163).

#### 3.6.4 Save routes and the PNG gate

`POST /art/avatar` (`artSaveApi.ts:99-107`): caller = signed-in user; no id in the path.
`POST /art/asset/:type/:name` (`artSaveApi.ts:110-126`): caller must be a global admin (403
`forbidden` otherwise); `type` in `ASSET_TYPES = ['character', 'pet']` (`assetOverrides.ts:36`)
else 400 `unknown type`; `name` must match `^[A-Za-z0-9_:-]{1,40}$` else 400 `bad name`.
Both: body = PNG bytes (`express.raw`, any content type, limit `MAX_SHEET_PNG_BYTES = 2 * 1024 *
1024`); header `x-pixel-sheet` = JSON (max 4096 bytes **as UTF-8 bytes**, `artSaveApi.ts:44,60`).

Order of checks (`sheetRowFrom`, `artSaveApi.ts:54-84` then `sheetFromPng`,
`sheetPng.ts:130-170`) and the exact reasons (all returned as `400 {"error": <reason>}`):

1. missing/empty header -> `missing sheet metadata`; > 4096 bytes -> `sheet metadata too long`;
   not JSON -> `sheet metadata is not JSON`; JSON that is null/array/non-object ->
   `sheet metadata is not an object`.
2. Frame size from `meta.spec.frame.{w,h}` where each is an integer, else the default for the route
   (character and avatar 16x32, pet 16x16: `CHAR_FRAME_*`, `PET_FRAME_*`,
   `server/src/core/assets/constants.ts:20-29`).
3. Body not bytes -> `not bytes`; length > 2 MiB -> `over 2097152 bytes`.
4. Not a PNG (signature `89 50 4E 47 0D 0A 1A 0A`, first chunk `IHDR`, >= 33 bytes) -> `not a PNG`.
5. Bit depth != 8 -> `bit depth <n>`; interlace != 0 -> `interlaced`.
6. `width < 1 || height < 1` -> `empty`; `width * height > 393216` ->
   `<w>×<h> is over 393216 pixels`.
7. Frame size outside 1..64 -> `frame <w>×<h>`.
8. `width % frame.w != 0 || height % frame.h != 0` ->
   `<w>×<h> is not a whole number of <fw>×<fh> cells`.
9. `frames = width/frame.w > 64` -> `<n> frames per row`; `rows = height/frame.h > 4` ->
   `<n> direction rows`.
10. Decode failure -> `undecodable (<message>)`.
11. Metadata guard (`validSheetMeta`, `characterDataGuard.ts:112-124`): `name` must be a string;
    cleaned with `cleanName` (collapse `\s+` to one space, trim, cut to 32 UTF-16 units, drop a
    dangling high surrogate, `protocol.ts:257-265`) and must then match `^[\x20-\x7e]{1,32}$`;
    `spec`, if present, must satisfy `validCharacterSpec(spec, frames)`: integer frame w/h 1..64,
    non-empty tracks, each `name` a non-empty string <= 32 chars, `frames` an integer 1..64,
    `play` exactly `loop` or `pingpong`, and the **sum of track frames must equal the sheet's frame
    count** (`width / frame.w`); `petConfig`, if present, must satisfy `validPetConfig`
    (`active` boolean; `minSec`,`maxSec` integers in 5..3600 with `minSec <= maxSec`;
    `maxConcurrent` integer 1..8; `behaviors` optional object whose present keys among `rest,
    chase, flee, feedDrink, talk, chaseCats, fleeDogs, drink` must be booleans). Failure ->
    `invalid name, spec or pet config`.
12. Stored row = `{name (cleaned), spec?, petConfig?, png (server re-encoded), frame, dirs}`.
    Re-encode: 8-bit RGBA, filter type 0, deflate strategy 0 (`sheetPng.ts:161`).
    Success -> `200 {"ok":true}`.

Side effects: avatar -> control-bus `AVATAR_CHANGED_EVENT` (rooms rebroadcast `playerAvatar`);
asset -> `invalidateMergedBundle()` + `ASSET_CHANGED_EVENT` (rooms rebroadcast
`characterSpritesLoaded` / `petSpritesLoaded`). A body over the 2 MiB limit is rejected by the body
parser before the handler (status 413, body not guaranteed JSON); the client then shows
`HTTP 413` (see 3.9.4).

#### 3.6.5 Room messages that mutate art

- `deleteAsset {assetType: 'character'|'pet', name: string}`: needs capability `gallery.edit`
  (global admin); silently ignored otherwise or when invalid; success invalidates the bundle and
  emits `ASSET_CHANGED_EVENT` (`SimRoom.ts:1991-1999`). For a bundled id this is "Reset" (the
  override row is removed and the bundled default reappears), for a user-added `char_<n>` it is
  "Delete".
- `avatarToTemplate {name}`: needs `gallery.edit` and an existing avatar row; name =
  `cleanName(name, 16) || cleanName(username || userId, 16)` and must pass `validSheetName`; copies
  the stored avatar row (the PNG bytes, not pixels) under `char_<max + 1>`, where `max` is the
  highest `n` of any `char_<n>` in the merged gallery (`nextCharTemplateId`, `SimRoom.ts:2112-2119`)
  - **not** the smallest free id the client's `newId`/assets `Copy` use (3.7.1, 3.9), so the two
  allocators can pick different ids for the same gallery (`SimRoom.ts:1879-1905`). No reply other
  than the resulting asset broadcast.
- `avatarFromTemplate {templateId}` (`SimRoom.ts:1865-1874`): any signed-in caller (no account ->
  ignored); `templateId` must be a string naming a known gallery skin (`isKnownSkin`, `SimRoom.ts:2014-2017`: matches `^char_\d+$` **and**
  is in the merged gallery, so `pa:` ids are refused), else
  ignored; the template's data is deep-cloned and stored as the caller's avatar (`setAvatar`), and
  the room **broadcasts** `playerAvatar` for `pa:<userId>` (this room only - unlike
  `POST /art/avatar`, no control-bus event). Sent by the Settings "Start from a template" row
  (EDITORS-72) with no confirmation; the client redraws its swatches immediately and the preview
  updates when the `playerAvatar` message has been applied.

### 3.7 Editor: data model and rules (exact)

#### 3.7.1 Templates and categories

A template is `{id, data}` with `data: LoadedCharacterData = {down, up, right, left?, name?, spec?,
petConfig?}` where each direction is a list of frames and a frame is `string[h][w]` of `''` or hex
colours. The three categories are configured by the host (`OfficeScene.ts:623-678`):

| key | label | templates | newId | save target | reset | isBundled | tracks | blankFrames | canCreate | extras |
|---|---|---|---|---|---|---|---|---|---|---|
| `agent` | Avatars | all gallery characters | smallest `n >= 0` such that `char_<n>` is unused | `POST /art/asset/character/<encodeURIComponent(id)>` | `deleteAsset {character,id}` | `id in bundledIds` | `AGENT_TRACKS` | 7 | yes | - |
| `pet` | Pets | pet roster, id `<kind>_<variant>` | n/a | `POST /art/asset/pet/<id>` | `deleteAsset {pet,id}` | always true | `PET_TRACKS` | 6 | no | `spawnConfig`, `derivedName` |
| `me` | My Avatar | exactly the viewer's own `pa:<user>` avatar | n/a | `POST /art/avatar` | no-op | false | `AGENT_TRACKS` | 7 | no | - |

Track presets (`CharacterEditor.ts:118-148`), in sheet column order (order matters: a track takes
the next free columns):

- `AGENT_TRACKS`: walk (min 1, pingpong, def 3), typing (1, loop, 2), reading (1, loop, 2),
  coffee (0, loop, 2), idle (0, loop, 1), sit (0, loop, 2).
- `PET_TRACKS`: walk (1, pingpong, 3), sit (1, loop, 2), idle (1, loop, 1), talk (0, loop, 2),
  drink (0, loop, 2).
- `TOLERATED_TRACK_NAMES = {'sleep'}` (line 157): a stored spec naming `sleep` is kept as is
  but the track cannot be added.

#### 3.7.2 Load and normalise (`afterLoad`, lines 861-881; `ensureSpec`, 998-1008)

1. `f0 = down[1] ?? down[0]`; if it exists, `H = f0.length`, `W = f0[0]?.length ?? 16`. If the
   template has **no** frame at all, W and H are left as they were (the previous edit session's
   values carry over; only `createNew(null)` resets them to 16x32).
2. `ensureSpec`: the stored spec is kept verbatim (tracks cloned) iff
   `specFrameCount(spec) === down.length` **and** every track name is in the category's preset
   (or tolerated) **and** it has at least one track; otherwise tracks are derived by
   `deriveSpecTracks(frameCount, defs)` (lines 190-204): walk the presets in order giving each
   `min(def, remaining)` (clamped >= 0), the **last preset** takes all remaining frames, tracks with
   0 frames are omitted, and if nothing came out a single track of the first preset with
   `max(1, frameCount)` frames. The spec frame is then set to `{w: W, h: H}` either way.
3. Pet category: `petConfig = resolvePetConfig(petConfig)`; other categories: `petConfig =
   undefined`.
4. Derived-name category: `name = name.trim() || id` (so pets always have a name).
5. `frame` index clamped; selection cleared; `dirty = false`.
6. New blank: `createNew(null)`: W=16, H=32, `blankFrames` empty frames in down/up/right (no left);
   copy: deep clone of the source; in both cases `name` is cleared (then re-derived for pets) and
   the id comes from `newId`.

#### 3.7.3 Name, size, budget

- `sanitizeName` (lines 42-48): remove every char outside `\x20-\x7e`, collapse `\s+` to a single
  space, trim, `slice(0, 32)`. Applied on every keystroke of the name field (the field is rewritten
  if it changed). `maxlength=32` on the input. Consequence to keep: because the trim runs on every
  `input` event, a space typed at the **end** of the name vanishes immediately, so a name with a
  space can only be typed by inserting the space between existing characters (or pasting); and the
  rewrite of the field's value moves the caret to the end. The work copy gets `clean || undefined`,
  dirty is set and the view re-renders (the Save button enables/disables with the name; its
  tooltip is `Enter a name first` while disabled). The name field placeholder is `char name`.
- Size inputs commit on `change` (Enter or blur), not per keystroke; `Number('')`/`0`/NaN fall
  back to the current size via `||`.
- Size inputs: `w = clamp(round(Number(v) || currentW), 1, 64)` (same for h); no change if equal.
  `resizeWork` first checks `sheetCells(baseLen, w, h) > MAX_SHEET_CELLS`; if so it shows
  `<w>×<h> across <n> frames is more pixels than one sheet may hold`, restores the inputs and
  changes nothing. Otherwise every frame of every direction (including `left` if present) is
  cropped or padded with `''` keeping the **top-left** pixels, `spec.frame` updated, selection
  cleared, dirty set.
- `sheetCells(frames, w, h) = frames * w * h * max(4, 3 + (left present ? 1 : 0))` - i.e. always
  counted as four rows (lines 981-984).
- `addTrackFrame` refuses when `down.length >= presets.length * 12`, or when
  `sheetCells(base + 1) > MAX_SHEET_CELLS` (status `Too many pixels for one sheet at <W>×<H> —
  remove a frame or use a smaller size`), or when the slot already has 12 frames. For a present
  track it inserts an empty frame at `slot.start + slot.count` in all directions (down, up, right,
  and left if present), increments the track, selects the new frame. For an absent optional track it
  appends one frame at the very end and pushes `{name, frames: 1, play: def.play}`. Always sets
  dirty.
- `removeTrackFrame` refuses when `slot.count <= def.min`; otherwise removes the *last* frame of
  that track from all directions; a track reaching 0 is dropped from the spec; if the preview pose
  was that track the preview falls back to `walk`; clamps the selected frame; sets dirty.
- `toggleTrackPlay`: flips `loop`/`pingpong`, dirty, restarts the preview if it is that pose.
- Track rows (`renderTracks`, lines 1077-1115) are drawn in **preset order** (not spec order): an
  absent track shows one button `＋ <Label> track`; a present one shows `<Label>`, `−` (disabled at
  `count <= min`), `<count>f`, `+` (disabled at `count >= 12`), and a play button reading
  `⇄ ping-pong` or `→ loop` (tooltip `Toggle playback order`). The whole block is rebuilt on every
  render.
- There is **no undo/redo** and **no keyboard shortcut** anywhere in the editor or the generator
  (no key listeners in `client/src/editor/`); a native port must not need one for parity, and
  adding one is a deviation to record.

#### 3.7.4 Left row semantics

`dirFrames('left')` returns `work.left` if present, otherwise `work.right` mirrored on the fly
(each pixel row reversed). `ensureLeft()` materialises `left = right.map(mirror)` and is called
before any edit that targets left (paint, erase, paste, clear, import cell), and unconditionally on
**save** and **export**. So every saved sheet has four rows. Import-character may delete `left`
again (3.7.9).

#### 3.7.5 Painting (`bindPaint`, lines 1796-1862)

- Canvas cell size `paintCell() = max(2, min(13, floor(340 / W), floor(460 / H)))` px per sprite
  pixel; strip thumbnail scale `max(1, min(3, round(56 / H)))`.
- Pointer-down on the canvas captures the pointer. Tool `select`: record a start cell (clamped into
  the frame), selection = rect of one cell, redraw. Other tools: begin painting and apply.
- Apply (paint/erase/pick): maps the pointer to a cell via `floor(((x - left) / width) * W)`;
  outside the frame -> ignored. `pick`: if the cell has a colour, `color = value.slice(0, 7)` (drops
  alpha), colour input updated, tool switches to paint; transparent cells do nothing. `paint`
  writes the current colour string (colour input value, `#rrggbb`); `erase` writes `''`. Painting
  sets dirty and redraws the canvas; the strip is redrawn on pointer-up.
  Two quirks to keep: (a) `pick` acts only on pointer-down, but pointer-down also set `painting =
  true` and the pick switched the tool to `paint`, so **dragging after a pick paints** with the
  picked colour until pointer-up; (b) no mouse button is filtered - a right or middle press paints
  (or erases) exactly like a left press. There is no `pointercancel` handling. Changing the colour
  input also switches the tool to `paint`.
- Select drag: selection = `rectFromCorners(start, current)` (inclusive corners, normalised, size
  `|dx|+1` x `|dy|+1`), current clamped to the frame. Pointer-up copies the region into the
  clipboard and shows `Copied <w>×<h>`.
- Paste (button): `Nothing copied yet` when empty; else paste at `selection.{x,y}` or `(0,0)` into
  the current direction/frame (materialising left), then `Pasted ✓`. Paste replaces every cell
  including transparent ones, clipped to bounds.
- Clipboard (`pixelSelection.ts`): module-global `SpriteData | null`; `copyRegion` reads cells
  outside the sprite as `''`; the clipboard is shared with the furniture editor (not ported;
  keep it process-global anyway).
- Onion skin: previous frame (`frame - 1`, same direction) drawn at alpha 0.25 under the current
  one when enabled and `frame > 0`. Grid lines `rgba(255,255,255,0.06)`. Selection outline `#ffd34d`
  2 px dashed `[4, 3]`. Default colour `#e0b48c`.
- `Clear current frame`: replace the frame with an all-`''` grid, dirty.
- Status line (`#pa-c-status`): text shown at opacity 1 for 1600 ms then fades (0.4 s transition).
  Colour `#7fbf6a`.

#### 3.7.6 Preview

- Pose list: category presets that are **present in the spec**, in preset order, then `idle`
  appended if the spec has no `idle` track; labels from the preset (`label`) else capitalised name.
  If the current pose disappears it falls back to `walk` if present else the first entry.
- Sequence for a pose (`poseFrames`, lines 1516-1530): `stand = walk ? walk.start + min(1,
  walk.count - 1) : 0`; no matching track -> `[stand]`; else `[start .. start+count-1]`, and for
  `pingpong` with more than 2 frames append `start+count-2 down to start+1`.
- Cadence: `previewFrameMs(pose, kind)` (`poseCadence.ts:116-120`): world ms for the pose, else 250
  (`PREVIEW_FALLBACK_FRAME_MS`), and `walk` is multiplied by 2 (`PREVIEW_SLOWDOWN`). `kind` is `pet`
  when the category has `spawnConfig`, else `character`. Tables (ms): character `walk 75, typing
  300, reading 300, coffee 500, drink 500, sit 300`; pet `walk 120, idle 400, sit 350, drink 400,
  feed 400, talk 400, scuffle 90`. A timer runs only when `ms > 0` and the sequence has more than
  one frame; it increments an index each tick and redraws (index modulo sequence length).
  **Restart (index back to 0, new interval)** happens only on: `showEdit`, choosing a pose in the
  dropdown, `setPreviewPose` (removing the last frame of the previewed track falls back to `walk`),
  toggling play mode **of the previewed track**, the dropdown repairing a pose that vanished, and
  `Import character`. A **direction change, a frame add/remove on a track that still exists, a
  resize or any paint does not restart it**: the running index carries on and every render just
  redraws `seq[idx % n]` for the current direction (so after a track grows the cycle may resume
  mid-sequence). Stopped when leaving the edit view or closing. The frame
  drawn is `frames[seq[idx % n]] ?? last frame`, bottom-anchored in the preview box (box height
  5rem).

#### 3.7.7 Pet config row (`renderConfigRow` 891-944; `onConfig` 665-690)

Visible only when `work.petConfig` exists. Fields: Active checkbox, `every [min] – [max] s ·
max [conc]` number inputs (`min=5 max=3600` / `min=1 max=8`), five behaviour checkboxes `rest`,
`feedDrink` ("Feed & drink"), `talk`, `chase`, `flee`. On any `change`: clamp each number
(`round`, non-finite -> keep previous), swap min/max if reversed, write the whole config, set dirty.
Chase/flee label text and visibility come from the relation table `CHASES`
(`shared/src/office/types.ts:185-189`: `dog: [cat]`, `cat: [bird]`, `bird: [dog]`) for the kind
parsed from the slot id (`id.split('_')[0]`): `Chase <kinds hunted joined ' / ' as "<k>s">`,
`Flee <kinds that hunt it, derived>`; a label is hidden when its list is empty. `fleesFrom(kind)` =
kinds `o` where `chases(o, kind) && !chases(kind, o)`. Hidden switches keep their stored value (all
five boxes always hold the live value).

#### 3.7.8 Save (`doSave`, lines 1200-1252)

1. No trimmed name -> status `Name required before saving`, focus the name field, stop.
2. `sheetCells() > MAX_SHEET_CELLS` -> `Sheet too large to save — fewer frames or a smaller frame
   size`, stop.
3. `spec.frame = {w: W, h: H}`; `ensureLeft()`.
4. Encode (`encodeSheetPng`, `art/sheetEncode.ts:48-74`): canvas of `frames * w` by `4 * h`
   (`frames = max(1, longest row)`), rows in order down, up, right, left (left = mirrored right if
   absent/empty); every non-empty pixel painted as an opaque-or-alpha `fillStyle` colour 1x1 at
   `(f*w + x, row*h + y)`; empty cells stay transparent; output 8-bit RGBA PNG. Encode failure ->
   status `Could not encode the sheet: <message>`.
5. `category.save(id, {png, name, spec?, petConfig?})` -> the route in 3.7.1 with headers
   `content-type: application/octet-stream` and `x-pixel-sheet: JSON.stringify({name, spec?,
   petConfig?})` (key order name, spec, petConfig; `spec` and `petConfig` omitted when absent). The
   header value must be ASCII (the name is, by 3.7.3) and <= 4096 bytes.
6. Result: `{ok:true}` on 2xx; otherwise `{ok:false, error: body.error ?? "HTTP <status>"}` (body
   parsed as JSON, parse failure ignored); a thrown fetch error -> `{ok:false, error: <message> or
   "could not reach the server">`. On failure the status line reads `Not saved: <error>` and dirty
   stays set. On success dirty clears, status `Saved <name or id> ✓`, and after 250 ms the editor
   reloads the entry by id from the (by then re-broadcast) template list.
7. The reload is `loadCharById` -> `afterLoad`, so it **replaces the work copy** and clears dirty and
   the selection: anything painted in those 250 ms is silently discarded if the template is found
   (and kept, but no longer marked dirty, if it is not yet in the list - e.g. a new `char_<n>` whose
   broadcast has not arrived). If the new sheet's re-fetch has not completed, the reload reads the
   **previous** sheet's pixels (3.6.2). There is no in-flight guard: Save can be pressed again while
   a save is encoding or posting, producing a second POST.

#### 3.7.9 Export and import

- Export (`doExport`, 1256-1295): `ensureLeft()`; download `<name or id>.png` (the same
  `encodeSheetPng` bytes as save, so they cannot differ). If the layout is *default* (W=16, H=32,
  tracks exactly `walk 3 pingpong`, `typing 2 loop`, `reading 2 loop`, and no others) show `Exported
  PNG (4 rows: front, back, right, left)` and stop; otherwise also download `<name or id>.json` =
  `JSON.stringify({frame:{w,h}, tracks:[{name,frames,play}...]}, null, 2)` and show `Exported PNG +
  manifest (rename both to char_N.*)`. (Two separate downloads.) Export's `ensureLeft()` changes
  the work copy (left becomes a real row) **without** setting dirty. The status text is shown
  synchronously, before the asynchronous PNG encode; an encode failure in Export is an unhandled
  rejection (no status line), unlike Save.
- Import character (`importCharacterFiles`, 1299-1385): the user selects several files at once;
  `.json` is a file whose name ends `.json` (case-insensitive) or MIME `application/json`; the
  first non-JSON file is the PNG and the first JSON file the manifest. No PNG -> `Pick the
  exported .png (plus its .json)`. Manifest present: `resolveCharacterSpec(JSON.parse(text))`; parse
  error -> `<file name> is not valid JSON`. Image decode failure -> `Could not load image`.
  Without a manifest the layout must be default: allowed iff `height/32` is exactly 4 or 3 **and**
  `width % 16 == 0` **and** `width > 0`; else `Frame size unknown — include the exported .json`;
  tracks come from `deriveSpecTracks(width/16, presets)`. Then: `frames > 64` -> `Too many frames
  (<n>, max 64)`; `width < frames*w || height < 3*h` -> `Sheet too small — need <frames*w>×<3*h>px`.
  Then a danger confirm `Replace <name or id> with <png file name>?` (label `Replace`). Rows
  taken: `rowsPresent = min(4, max(1, floor(height / h)))`, each of down, up, right, left present in
  the file becomes `frames` frames sliced at `(f*w, row*h)`; if the file has fewer than 4 rows,
  `left` is deleted (so it re-seeds from a mirrored right). `spec` = the manifest/derived spec;
  `ensureSpec` re-derives if the manifest names tracks this category does not know; selected frame
  clamped; dirty; status `Imported <n> frames · <w>×<h> ✓` or `... · default layout ✓`.
- Import frames from a sheet (`wireImport` 1600-1672, `loadImportFile` 1673+, `cellFromPointer`
  1752-1768, `importCell` 1770-1794): panel inputs `cell w/h` (1..128), `off x/y` (0..4096), `gap
  x/y` (0..256), zoom +/- (1..16). Loading a file resets cell to the current W x H, offset and gap to
  0 and zoom to `max(1, min(8, floor(360 / imageWidth) || 1))`. Grid: `cols = max(0, floor((imgW -
  ox + gx) / (cw + gx)))`, same for rows. Hover highlights a cell; clicks in a gap are rejected
  (`(px-ox) - col*(cw+gx) > cw` etc.). Click -> the source rect `(ox + col*(cw+gx), oy +
  row*(ch+gy), cw, ch)` is drawn with image smoothing **disabled** (nearest neighbour) into a
  `W x H` canvas, read back with `gridFromImageData`, and replaces the selected frame (materialising
  left); dirty; status `Imported into <Direction label> · <frame label> ✓`. Frame label =
  `"<Track label> <n>"` or `frame <i+1>`.
  Panel details: header `Import from PNG`, target label, `✕`; buttons `Load PNG…` and zoom `−`/`＋`;
  hint `Pick a frame on the right, then click a cell here to drop it in (scaled to the frame size if
  it differs).`; file filter `image/png,image/*` (single file). The grid inputs commit on every
  `input` event as `clamp(round(Number(v) || min), min, max)` - so an empty, `0` or non-numeric
  cell size becomes 1 and an empty offset/gap becomes 0 - and clear the hover. A decode failure of
  the picked file shows `Could not load image` in the editor's status line and keeps any previously
  loaded image. The toolbar button `⇪ Import frames…` toggles the panel; it is also closed by
  closing the editor and by returning to the gallery. The loaded image survives closing and
  reopening the panel (process lifetime).

#### 3.7.10 Leaving, discard prompt

`confirmDiscard`: true unless the edit view is dirty, in which case it asks `Discard unsaved
changes?` (danger, label `Discard`). Called by Back (when the host has no `onBack`), by the close
button path, and by the host's menu coordinator (`confirmLeave`). Back with a host `onBack` calls it
without a discard prompt of its own (the host's `setMenu` prompts).

`setMenu(menu)` (`OfficeScene.ts:2887-2892`) is the only path that closes the editor in practice:
if the editor is open and `confirmLeave()` resolves false, **the whole menu change is abandoned**
(the requested panel does not open); otherwise the editor is closed and the requested panel (or
none) shown. `Back` calls `setMenu(charEditorReturn)`, i.e. it reopens `assets` or `settings`.
Any pointer-down outside the editor's own surfaces is `setMenu(null)` (EDITORS-74). Cancelling the
prompt therefore keeps the editor open and dirty.

Gallery-only rule (unreachable in the shipped wiring, EDITORS-31): the card's third button asks
`Delete <label>?` (danger, `Delete`) only for a user-added entry; `Reset` is sent **without** a
confirmation; the gallery re-renders 250 ms later.

### 3.8 Avatar generator (`CharacterCreator.ts`, `characterParts.ts`)

- Parts sheets are **bundled files**: `client/public/charparts/{body,hair,outfits}.png`
  (768x192, 768x256, 768x192, RGBA) plus `shadow.png` (32x32, unused by the code read). Cell 32x32
  (`FRAME = 32`). Rows are variants: skin `SKIN_COUNT = 6`, hair `8`, outfit `6`. Columns per row:
  down 0-5, right 6-11, up 12-17, left 18-23 (left is *not* used; the engine's mirrored right is
  authoritative here).
- Compose one frame: draw body row `clamp(skin, 0, 5)`, then outfit row if `outfit >= 0`, then
  hair row if `hair >= 0`, all at column `col`, onto a transparent 32x32 canvas with smoothing off,
  read back with the pixel rule of 3.6.3.
- Avatar (`composeAvatar`): per direction `d in {down,right,up}` with `cols = DIR_COLS[d]`:
  `idle = compose(cols[0])`; `walk = cols[1..5].map(compose)`; frames list =
  `[walk(5), idle, typing(2), reading(2), coffee(2)]` = 12 frames. Synthesised tracks:
  `typing = [idle, lean(idle)]`; `reading = [idle', lean(idle)']` with a book (not for `up`) and a
  page-flip pixel pair on the second frame; `coffee = [cup(0), lean+cup(1)]` (not for `up`). `lean`
  (default `waistY = 21`, `dy = 1`) shifts every row above row 21 down by one and blanks the top.
  Colours: book frame `#2a2320`, page `#f2efe6`, spine `#c9c2b2`, text `#8f887c`, page flip
  `#d8d2c4`, cup `#e8e8ee`, cup edge `#787882`, coffee `#4a2e1e`. Exact pixel placement is in
  `characterParts.ts:107-193` and **must be ported from that file**; this spec treats those
  functions as ported behaviour that needs golden fixtures (section 8).
  Returned spec `generatedSpec()` = frame 32x32; tracks `walk 5 loop`, `idle 1 loop`, `typing 2
  loop`, `reading 2 loop`, `coffee 2 loop`; name constant `"Avatar"`; `left` is absent.
- UI: swatch rows (skin, then hair, outfit each with a leading `∅` "none" tile that selects -1),
  thumbnails are the standing frame (column 0) at scale 2 and re-render when the skin changes
  (hair/outfit thumbnails are tinted by the chosen skin; skin thumbnails use hair/outfit -1);
  direction buttons `↓ → ↑ ←`; track buttons `🚶 Walk`, `🧍 Idle`, `⌨ Typing`, `📖 Reading`,
  `☕ Coffee`; preview scale 7. Slot ranges in the 12-frame list: walk [0,5), idle [5,6), typing
  [6,8), reading [8,10), coffee [10,12). Animation ticks every >150 ms (`requestAnimationFrame`
  gated by `t - last > 150`), frame = `anim % frames.length`; direction/track change resets `anim`
  to 0; `left` facing draws `right` mirrored.
- Buttons: `Cancel`, `✎ Edit pixels`, `✔ Save as my avatar`. Save: compose, call host
  `save(data)`, close. The host path is `saveSheetQuietly('/art/avatar', data)`: encode with
  `encodeSheetPng` (left mirrored from right, frame from `spec.frame`), POST with header
  `{name:"Avatar", spec}`, failure only `console.warn`. Edit pixels: host saves (same quiet path),
  upserts the template locally so the editor can open it, sets the editor return target to
  `settings` and opens the editor on `me`/`myAvatarId`. Load failure of the parts: text `Could not
  load character parts.`.
- **Known defect in `Edit pixels` (read from the code, not reproduced live):** the editor reads
  templates through `characterTemplatesWithArt()` -> `templateWithArt(id, meta)`, which returns
  `{...meta, ...sheetRows}` - the rows of the **already registered sheet win** over the pixels in
  the freshly upserted template. Because the quiet save is still encoding/posting when
  `editEntity('me', …)` runs synchronously, a viewer who already had an avatar sheet gets the editor
  opened on the **previous** avatar's pixels combined with the generator's spec (12 frames, 32x32,
  re-derived by `ensureSpec` if the old sheet's column count differs) and name `Avatar`; nothing
  reloads it when the new `playerAvatar` lands, and saving then overwrites the generated look. The
  native client should open the editor on the composed data itself (a **fix**, see section 9).
- Other generator details: header `✨ Create Character`, close `✕` (title `Close`); footer hint
  `Saves as your avatar. Your display name is set in Settings.`; `✎ Edit pixels` tooltip `Save,
  then fine-tune the frames (paint + copy/paste) in the editor` (offered only when the host passes
  `editPixels`, which it always does); `Loading parts…` shows until the three sheets have decoded;
  a failed load is retried on the next `open()`. Lifecycle per EDITORS-75. The selected swatch is
  outlined `#e2585a`.

### 3.9 Assets-panel glue that touches this area (`OfficeScene.ts`)

- `saveSheetHttp(path, sheet)` (lines 3445-3466) is the single HTTP save call (3.7.8 item 5-6).
- `saveSheetQuietly(path, data)` (3469-3482): frame = `data.spec.frame ?? 16x32`; encode; call
  `saveSheetHttp`; log `[assets] saving <path> failed: <error>` on refusal.
- Assets panel (admin only; visible when `assetsAdmin = !myUserId || isAdmin`, lines 5479-5481) lists
  Avatars (not `pa:` skins) or Pets (two chips, `Avatars` / `Pets`); per row a thumbnail (front
  column 1, else 0), a label, `Edit`, `Copy` (avatars only), `Delete`/`Reset`. The label of an
  avatar row is its **id** (`char_3`), not its name; a pet row shows `data.name || "<kind>
  <variant>"`. Empty list: `None yet.`. Edit/New close the panel first (`setMenu(null)`).
  `Copy` = next free `char_<n>` over **all** templates, `saveSheetQuietly('/art/asset/character/
  <id>', template.data)`, panel redraw after 250 ms. `Delete` (custom avatar: not in `bundledIds`)
  vs `Reset`; confirm `Delete|Reset “<name>”?` (danger only for Delete); then
  `deleteAsset {assetType, name}` and redraw after 250 ms. `+ New avatar` opens the editor on a new
  blank `agent` entity with return target `assets`.
- Settings -> "Your avatar": `Create` (opens the generator), `Edit` (editor on `me`), `Save as
  template` (prompt `Name for the new template:`, default viewer name or `My Avatar`, max 16,
  confirm `Save`; cancel sends nothing; sends `avatarToTemplate {name}`). The save-as-template
  button is hidden unless `assetsAdmin`; Edit and Save-as-template are disabled until the owned
  avatar has art (EDITORS-73). `Copy` sends the template under its **original name** (so two skins
  share a name and `skinLabel` then appends the id in parentheses), with no confirmation, and is a
  no-op when the template has no art.
- Settings -> "Start from a template" (EDITORS-72): `renderSwatchRow('#pa-pchar', null, …,
  {random:false})` - one canvas per gallery template (front standing frame, tooltip
  `skinLabel`), none selected; click -> `avatarFromTemplate {templateId: id}` and an immediate
  swatch redraw. The neighbouring "Agents' avatar" row (`setCharacter`) pins a skin for the
  viewer's agents and writes no art; it is owned by the world/settings spec.

### 3.10 Effect and vehicle sheet loaders (`client/src/art/effects.ts`, `vehicles.ts`)

At load, in parallel, fetch every table entry from `/art/effect/<id>` (registered as `fx:<id>`
with `frameW x frameH`) and `/art/vehicle/<id>` (registered as `veh:<id>` with `w x h`). A failure
logs `[effects] could not load <id>:` / `[vehicles] could not load <id>:` and continues; the loader
returns the number that arrived. There is no wire message: the id lists are build constants and
must be the ones in 3.6.1. Order of events in the loading phase is owned by the render spec; this
spec only requires that missing effect art draws nothing and missing vehicle art draws the driver
walking at the kart's position.

### 3.11 Television: shared numbers (`shared/src/office/tvScreen.ts`)

| Name | Value | Line |
|---|---|---|
| `TV_MAX_FRAME_W` / `TV_MAX_FRAME_H` | 128 / 96 | 21-22 |
| `TV_MAX_FRAMES` | 48 | 24 |
| `TV_SHEET_MAX_W` | 2048 | 26 |
| `TV_DEFAULT_DELAY_MS` | 100 | 33 |
| `TV_MAX_DELAY_MS` | 10000 | 34 |
| `TV_UPLOAD_HEADER` | `x-pixel-tv` | 54 |
| `TV_SCREEN_KEY_RE` | `^\d{1,4},\d{1,4}$` | 50 |
| `MAX_RECT` | 4096 | 74 |

Functions (all ported behaviour, golden-tested):

- `tvFrameDelay(ms)`: `n = round(Number(ms))` (JS `Math.round`: halves toward +infinity); `!finite
  || n <= 10` -> 100; else `min(n, 10000)` (lines 36-40).
- `tvScreenKey(col,row) = "<col>,<row>"`.
- `tvGrid(w, h, frames)`: `cols = max(1, min(frames, floor(2048 / max(1, w))))`,
  `rows = max(1, ceil(frames / cols))`, width `cols*w`, height `rows*h` (61-65). Largest legal
  sheet `tvGrid(128, 96, 48)` = 16 cols x 3 rows = **2048 x 288 = 589 824 px** (this is
  `MAX_SHEET_PIXELS`, `tvScreenApi.ts:42-43`).
- `tvFrameRect(i, w, h, cols) = {x: (i % cols) * w, y: floor(i / cols) * h}`.
- `parseTvScreenRect(value)`: string `"x,y,w,h"` (split on `,`, each trimmed; empty/blank string ->
  undefined) or object `{x,y,w,h}`; exactly four parts; each must be a JS number or a string of
  `^\d+$`; every value must be an integer in `[0, 4096]`; `w >= 1` and `h >= 1`; otherwise
  `undefined` (meaning "whole piece") (82-99).
- `tvScreenWorldRect(at, drawW, drawH, artW, artH, rect)`: if `!rect || artW <= 0 || artH <= 0`
  -> `{at.x, at.y, drawW, drawH}`; else `sx = drawW/artW`, `sy = drawH/artH`,
  `{x: at.x + rect.x*sx, y: at.y + rect.y*sy, w: rect.w*sx, h: rect.h*sy}` (107-119).

### 3.12 Television: arrival, ticket, dialog, upload (exact)

**Arrival.** The client sends the ordinary "walk to a furniture action" request (owned by the world
spec). When the player reaches a stand tile of a placement whose effective action is `tvScreen`,
`SimRoom.handleActionArrivals` (`SimRoom.ts:2313-2323`) resolves the account (`authOf(client).userId`;
none -> nothing is sent), computes `screen = tvScreenKey(col,row)` (the placement's anchor tile) and
sends **only to that client** on channel `m`:
`{type: 'tvScreenReady', ticket: <string>, showing: <bool>}` where `showing =
state.tvScreens.has(screen)`. The client acts only when `ticket` is a string
(`OfficeScene.ts:999-1003`) and opens the dialog with `showing === true`.

**Ticket** (`server/src/tvTickets.ts`): 24 random bytes, base64url (32 chars); bound to
`{userId, zoneId, screen}`; TTL `TV_TICKET_TTL_MS = 10 * 60_000`; at most 10 000 live (oldest
dropped); lookup is by `String(raw ?? '').slice(0, 64)` and honoured only for the same `userId`;
a refused upload does **not** consume it; a successful upload or clear does. Every arrival issues a
fresh ticket (older ones stay valid until expiry).

**Dialog** (`client/src/ui/tvDialog.ts`): title `Television`; body: hint paragraph
`Put a picture or an animated GIF on this screen. Everyone in this zone will see it.` (colour
`#adb0b2`, .85rem), a status line (min-height 1.1rem), a hidden file input `accept="image/*,.gif"`.
Buttons (right-aligned, `openPaDialog`), **in this left-to-right order**: the automatic `Cancel`,
then `Switch off` (danger; only when `showing`), then `Choose picture…` (primary); plus `✕` in the
header (tooltip `Cancel (Esc)`). Esc and a backdrop press cancel. Handlers return `false` so the
dialog stays open until success. State: one `busy` flag shared by both actions. Initial focus:
`openPaDialog` focuses the first `select,input,button` in the body, which here is the hidden file
input, so **no control is focused** on open. Opening the dialog while another `openPaDialog`
dialog is up closes that one (singleton); a second arrival at a television therefore replaces the
open dialog with one carrying the new ticket.

- `Choose picture…`: if not busy, open the file chooser (must be inside the click handler: web
  user-gesture rule).
- On file chosen (`onchange`): take the first file, reset the input, ignore if none or busy; set
  busy; status `Preparing…` (muted `#adb0b2`); `pic = packTvPicture(file)`; status
  `Uploading <n> frames…` when `delays.length > 1` else `Uploading…`; POST (below); a non-2xx
  shows `Refused: <reason>` in the error colour `#e2585a` where reason = JSON `error` string else
  `HTTP <status>` (JSON parse failure tolerated) and **does not close**; success closes the dialog;
  any thrown error shows its message (`That did not work.` if it is not an `Error`) in the error
  colour; busy cleared in `finally`. A **network failure of the upload** is a thrown `TypeError`
  whose message is the browser's own (`Failed to fetch` in Chromium/Electron, `NetworkError when
  attempting to fetch resource.` in Firefox) - the Electron client shows `Failed to fetch`; the
  native client should show a fixed sentence (recommended: `The server did not answer.`, the text
  `Switch off` already uses) and record the wording as a deviation.
- **Cancel does not abort.** Closing the dialog (Cancel, `✕`, Esc, backdrop) while busy only removes
  it: the pack and the POST continue, a successful upload still puts the picture on the
  television (it then appears via the synced state), and a refusal is written into the detached
  status line where nobody sees it. A native client must at least keep the request running to the
  same outcome (or document an abort as a deviation).
- `Switch off`: if busy do nothing; else busy; POST `/tv/screen/clear` with header
  `x-pixel-tv: {"ticket": "<ticket>"}`; success closes; refusal `Refused: <reason>`; network failure
  `The server did not answer.`; busy cleared in `finally`.

**Upload request**: `POST /tv/screen`, headers `content-type: image/png` and `x-pixel-tv:
JSON.stringify({ticket, frameW, frameH, delays})` (key order exactly that), body = PNG bytes.
Server (`tvScreenApi.ts:69-102`), in order:

1. no caller -> 401 `unauthorized`.
2. header missing, over 2048 bytes (UTF-8), not JSON, or not an object -> 400
   `missing or malformed metadata`.
3. `tvTicketFor(meta.ticket, userId)` fails -> 403 `walk up to the television again`.
4. `meta.delays` not an array, or length < 1 or > 48 -> 400 `bad frame count`.
5. `delays = rawDelays.map(tvFrameDelay)`; `frame = {w: Number(meta.frameW), h: Number(meta.frameH),
   frames: delays.length}`.
6. `screenFromPng` (`sheetPng.ts:192-228`), reasons as 400 `{error}`: `not bytes`; `over 3145728
   bytes` (`MAX_TV_PNG_BYTES = 3 MiB`, line 179); `not a PNG`; `bit depth <n>`; `interlaced`;
   `empty`; `<w>×<h> is too many pixels` (> 589 824); `frame <w>×<h>` unless w,h integers within
   `1..128` / `1..96`; `<frames> frames` unless integer 1..48; and the image must be **exactly**
   `tvGrid(w,h,frames)` -> else `<W>×<H> is not <frames> frames of <w>×<h>`; then decode and
   re-encode (default pngjs options) -> `undecodable (<msg>)` on failure.
7. Store: replace the row for `(zone, screen)`; `hash = hex(sha256(png || "|<w>x<h>|<delays
   joined ,>")).slice(0, 24)`; consume the ticket; log; emit the change event; `200 {"ok":true}`.
   The stored delays are the **server-normalised** list.

**Clear request**: `POST /tv/screen/clear`, same header with only `ticket`; no body. 401 as above;
a missing/invalid ticket -> 403 `walk up to the television again`; success deletes the row (even if
there was none), consumes the ticket, `200 {"ok":true}`.

**Fetch request**: `GET /tv/<zone>/<col,row>/<hash>` (zone and screen percent-encoded by the
server when building the URL, `tvScreenApi.ts:135-137`). 401 without a caller; 404 (empty body) if
the screen does not match `TV_SCREEN_KEY_RE`, hash is not `^[0-9a-f]{24}$`, there is no row, or the
hash is not the **current** one; else `200 image/png`, `ETag: "<hash>"`,
`Cache-Control: private, max-age=31536000, immutable`. The client uses the synced `src` verbatim.

### 3.13 Television: synced state and renderer (exact)

- Schema (`shared/src/schema/officeSync.ts:299-305`): `TvScreenSync { src: string, frameW: uint16,
  frameH: uint16, delays: ArraySchema<uint16> }`; `RoomState.tvScreens: MapSchema<TvScreenSync>`
  keyed `"col,row"` (line 366). Protocol 31. The client mirrors it (`OfficeScene.ts:1200-1218`):
  on add and on every change of an entry it stores `{src: String(src ?? ''), frameW:
  Number(frameW) || 1, frameH: Number(frameH) || 1, delays: [...delays].map(Number)}` and marks the
  television layer dirty; on remove it deletes the entry and marks dirty. The layer is re-evaluated
  whenever the furniture is rebuilt or the dirty flag is set (`OfficeScene.ts:2634-2637`) and
  forces a redraw of the sleeping render loop.
- Targets (`OfficeScene.ts:1229-1248`): for every furniture placement with effective action
  `tvScreen` and **no rotation** (`f.angle` falsy, so a turned television shows nothing): `artW/artH`
  = catalog art size else the entry size; rect = action `screen`; if flipped horizontally
  `rect.x = artW - rect.x - rect.w`; if flipped vertically `rect.y = artH - rect.y - rect.h` (the rect
  mirrors, the picture does not); position `(col*TILE_SIZE, row*TILE_SIZE)`; world rect via
  `tvScreenWorldRect`; depth = the piece's `zY` (found by matching instance position and sprite id)
  else `y + entry.height`; key `tvScreenKey(col,row)`.
- Layer (`client/src/render/tvScreens.ts`):
  - A picture is keyed by `src`. Two televisions with the same `src` share one texture.
  - `reconcile` (called on `set` and after every load): for each target with a showing entry, mark
    its `src` wanted; if the picture is not loaded, start a load (once per `src`: in-flight set);
    else draw it. Drawn entries whose television no longer qualifies are destroyed; loaded
    pictures whose `src` is no longer wanted by **any** target are released (texture removed).
  - Load: fetch bytes via `serverFetch`, decode (any PNG), and if no current showing entry wants this
    `src` any more, or it already exists, drop it. Otherwise create one texture of the image's size;
    `cols = max(1, floor(texW / frameW))`, `rows = max(1, floor(texH / frameH))`,
    `frames = max(1, min(delays.length, cols*rows))`; frame `i` = rect `tvFrameRect(i, frameW,
    frameH, cols)`; **LINEAR** filtering (the only linear-filtered art in the world); then reconcile
    and wake the render loop. Failure logs `[tv] could not load a picture` and shows nothing.
    A failed `src` is not remembered: the in-flight mark is cleared in `finally`, so the **next**
    reconcile (any furniture rebuild or `tvScreens` change) tries the download again; there is no
    back-off. The fetch is `serverFetch(src)` and a non-2xx is a failure (`HTTP <status>`).
  - Drawing: a black backing rectangle (tint `0x050505`) over the glass at depth `+0.004`, and the
    picture centred on the glass at depth `+0.005`, scaled uniformly by `min(glassW/frameW,
    glassH/frameH)` ("contain"). Both re-positioned on every reconcile.
  - Animation: per drawn television keep `startedAt = now` (scene clock, ms; set when the drawn
    object is created, so a replaced picture restarts), `delays = show.delays.slice(0, frames)`,
    `total = sum`. Each frame update (only when `delays.length >= 2 && total > 0`):
    `t = (now - startedAt) % total; f = 0; while (f < n-1 && t >= delays[f]) { t -= delays[f]; f++ }`;
    set the frame only if it differs. A still picture (one delay) never updates.
  - `animating()` is true while any drawn television has `delays.length > 1`; the scene's idle gate
    must treat that as "keep drawing" (`OfficeScene.ts:2755-2756`). A native client must implement
    the same rule or GIFs freeze when nothing else moves.
  - Memory contract: textures removed as in `reconcile`; `destroy()` removes everything.

### 3.14 Chrome tokens in these surfaces (for native widget parity)

Window/panel `#1c1a19`, raised `#242220`/`#262422`, deep inset `#141312`, border always 2 px
`#0a0908`, bevel `inset 0 2px 0 #4a4744, inset 0 -3px 0 #050505`, panel bevel `#292725`/`#030303`
plus shadow `0 12px 28px rgba(0,0,0,.55)`, text `#f1efec`, muted `#adb0b2` (admin overlay
`--muted:#818586`), primary `#c51a1b` (`inset #e2585a/#5c0f10`), danger `#7c2634` (`#b34a5a/#45111a`),
status green `#7fbf6a`, error text `#e2585a` (dialog) / `#f0a6a2` (admin toast), accent blue
`#4998c0`. Font `'FS Pixel Sans'`, fallback monospace. Editor panel width 26rem, docked top-right
below the top bar; import panel docked top-left (max 30rem). Admin overlay variables
(`main.ts:300-303`): `--bg #141312 --panel #1c1a19 --panel2 #262422 --line #0a0908 --text #f1efec
--muted #818586 --accent #c51a1b --accent2 #3e7a30 --danger #7c2634`.

### 3.15 Picture packer (`client/src/media/tvPicture.ts`)

Input: one file (bytes + MIME type). Output `TvPicture {png, frameW, frameH, delays[]}`.

1. `file.size > 50 * 1024 * 1024` -> throw `That file is too big (50 MB at most).` (line 73).
2. Frame size for a source of `srcW x srcH` (`fitFrame`, lines 33-36): `s = min(1, 128/srcW,
   96/srcH)`; `w = max(1, round(srcW * s))`, `h = max(1, round(srcH * s))` (JS `Math.round`).
   Never scaled up; aspect kept up to rounding.
3. Grid = `tvGrid(w, h, delays.length)`; output canvas `grid.width x grid.height`, initially fully
   transparent. Frame `i` is drawn scaled to exactly `w x h` at `tvFrameRect(i, w, h, grid.cols)`
   with smoothing on, quality high (bilinear-or-better downscale, no letterboxing: the frame *is*
   the fitted size).
4. **GIF path** (`isGif`: first six bytes are `GIF87a` or `GIF89a`): `parseGif` then
   `thinFrames(gif.frames.map(f => f.delay))` where `delay` is the file's delay in ms
   (hundredths x 10, `0` when no graphic-control block). `thinFrames(delays, max=48)`
   (lines 43-57): if `n <= 48` keep all and `delays = delays.map(tvFrameDelay)`; otherwise keep
   indices `floor(k * n / 48)` for `k = 0..47`, and each kept frame's delay is
   `min(65535, sum(tvFrameDelay(d_j) for j in [keep[k], keep[k+1]) ))` with the last range ending at
   `n`. Frames are composited by `renderGif` (3.16) over the **full logical screen** (so frame
   size is the GIF's width x height, not the sub-image's) and only kept frames are handed out, in
   order, each drawn into slot `k`. Delays recorded **per kept frame** are already normalised.
5. **Still path** (anything else): decode with the platform decoder; on failure throw `That file is
   not a picture this browser can open.`; delays = `[tvFrameDelay(0)] = [100]`; one frame.
6. Encode the grid canvas as PNG. Failure -> `could not encode`.
7. The uploaded `frameW`/`frameH` are the fitted `w`/`h`; the number of delays equals the number of
   frames in the grid; the server re-derives the grid from exactly these three numbers (3.12).
8. Delay caps interact: the client caps a **summed** (thinned) delay at 65535, but the server runs
   every uploaded delay through `tvFrameDelay` again, which caps at **10000**. So a thinned frame
   that stands for more than 10 s of the source plays for 10 s, and the stored loop can be shorter
   than the original. The native client must upload the same un-recapped values (do not pre-clamp
   to 10000 client-side for the thinned path, do not skip the 65535 cap) so the stored delays and
   therefore the content `hash` are identical.
9. Order and cost: the 50 MiB check uses the file size **before** reading; the whole file is then
   read into memory; GIF detection is by the six signature bytes only (never by MIME type or
   extension), so a GIF renamed `.png` animates and a non-GIF named `.gif` takes the still path.
   A GIF that fails to parse is an error - it does **not** fall back to the platform decoder.

### 3.16 GIF decoder (`client/src/media/gifDecode.ts`, lines cited are exact)

A port must reproduce these rules exactly, including the tolerance behaviour; the corpus in 8.1
pins them.

**Limits** (lines 21-24): `MAX_SIDE = 4096`, `MAX_FRAMES = 5000`, `MAX_WORK_PIXELS = 400_000_000`.

**`parseGif(bytes)`** (52-124), structure walk without touching image data:

- Signature check -> else `not a GIF`. All reads past the end of the file throw `GIF ends early`.
- Logical screen: `width`, `height` little-endian u16; if either is `< 1` or `> 4096` ->
  `GIF is <w>×<h>`. `packed` byte; one background-colour byte and one aspect byte are read and
  **ignored** (browsers clear to transparent, not to the background colour). If `packed & 0x80` a
  global palette of `3 * (1 << ((packed & 7) + 1))` bytes follows (`bytes.slice`, may be short).
- Block loop: stop when `p >= length` (a missing trailer is accepted; frames so far are kept) or on
  `0x3B`. `0x21` extension: label `0xF9` (graphic control): `size = u8`, then `flags`, `delay`
  (u16), `tIndex`, then jump to `start + size` and skip sub-blocks; sets
  `gce = {transparent: (flags & 1) ? tIndex : -1, disposal: (flags >> 2) & 7, delay: delay * 10}`.
  Any other extension label: skip its sub-blocks. `0x2C` image descriptor: `left, top, w, h` (u16
  each), flags byte `f`; if `f & 0x80` a local palette of `3 * (1 << ((f & 7) + 1))` bytes is read
  (and replaces the global one for this frame); `minCodeSize = u8` must be 1..11 else
  `bad LZW code size`; then data sub-blocks recorded as `[start, min(start + n, length))` ranges
  until a zero-length block. `interlaced = (f & 0x40) !== 0`. The pending `gce` is attached and
  **reset** to `{-1, 0, 0}` after each image. Any other block id -> `unknown GIF block 0x<hex>`.
  After pushing a frame, `frames.length > 5000` -> `more than 5000 frames`.
- Truncation is tolerated **only at a block boundary** (the `p >= length` test at the top of the
  loop). A file that ends inside a block - in a graphic-control extension, an image descriptor, a
  local palette, the LZW code-size byte, or between data sub-blocks (each sub-block's length byte
  is read with `u8`, and a recorded sub-block range may be clipped to the file end, but the
  following length read then throws) - fails as a whole with `GIF ends early`; no frame is kept. A
  global palette cut short makes `p` overshoot the end, so the loop ends immediately and the result
  is `GIF has no frames`.
- After the loop: zero frames -> `GIF has no frames`;
  `frames * width * height > 400_000_000` -> `GIF is too large to decode`.
- Note quirks to keep: delay unit is hundredths of a second times 10 (so only multiples of 10 ms);
  disposal values 4-7 are kept in the record but behave as 0 in rendering; the Netscape loop
  extension and comments are skipped (loop count is ignored: a GIF always loops forever on the TV).

**LZW decode `lzw(bytes, frame)`** (128-198), per frame, output `width * height` palette indices,
initially all 0:

- `clear = 1 << minCodeSize`, `eoi = clear + 1`, tables of 4096; `codeSize = minCodeSize + 1`,
  `next = clear + 2`, `prev = -1`, `first = 0`; bits are consumed LSB-first across **all data
  sub-blocks concatenated** (a code may span sub-blocks).
- For each code: `clear` -> reset `codeSize`, `codeMask`, `next`, `prev = -1`, continue; `eoi` ->
  stop. First code after a clear (`prev === -1`): if `code >= clear` ignore it ("garbage"), else
  emit it and set `prev = first = code`. Otherwise: if `code >= next` (the KwKwK case) push `first`
  and decode from `prev`; walk the prefix chain pushing suffixes while `code >= clear` (abort the
  whole decode if `code >= 4096` or the stack would exceed 4096); `first = code`; push it; if
  `next < 4096` add `(prefix[next] = prev, suffix[next] = first)`, `next++`, and when
  `(next & codeMask) === 0 && next < 4096` grow `codeSize` by one (and the mask); `prev` = the
  incoming code; emit the stack in reverse. Output stops as soon as `width*height` indices exist.
- **Short or corrupt streams are tolerated**: whatever is missing stays index 0; no error is raised.

**De-interlace** (200-212): stored row `r` belongs to destination row `rows[r]` where `rows` lists, in
order, `0,8,16,...`, then `4,12,...`, then `2,6,10,...`, then `1,3,5,...` (each `< height`).

**`renderGif(gif, bytes, keep, onFrame)`** (220-252): a persistent logical-screen RGBA buffer
`W x H` (initially all zero = transparent). For each frame in order:

1. If `disposal === 3`, snapshot the **whole screen before drawing** into `saved`
   (`saved` is overwritten each time; it is never cleared, which only matters for the next
   disposal-3 frame, which overwrites it anyway).
2. LZW-decode indices, map rows through the de-interlace table if interlaced.
3. For each pixel `(r, c)` -> screen `(left + c, top + row)`; skip if outside the screen; skip if the
   index equals `frame.transparent` or if `index*3 + 2 >= palette.length` (out of palette: leaves the
   existing pixel untouched, **not** transparent); otherwise write RGB from the palette and alpha
   255 (no blending: GIF alpha is binary).
4. If `keep(i)`, hand `onFrame(i, screen)` (the live buffer - the caller copies it).
5. Dispose: `disposal === 2` -> clear the frame's rectangle (clipped to the screen) to **transparent
   black** (`0,0,0,0`); `disposal === 3 && saved` -> restore the snapshot; `0`, `1` and `4+` do
   nothing.

---

## 4. State machines and ordering rules

### 4.1 Admin overlay

```
Closed --open--> Open(tab=users)  (whoami fired once, in parallel, no ordering w.r.t. tab load)
Open(tab) --select tab--> Open(tab') : full re-render, previous in-flight responses are NOT cancelled
Open --Close | Esc | backdrop--> Closed (singleton cleared, DOM removed)
Open --401 on a list call--> navigate to login (overlay torn down with the page)
```

- **Stale responses.** There is no request cancellation or sequence number: a slow response from a
  previous tab can render into `#pa-adm-view` after the user has switched tabs. A native client
  should guard (render only if the tab is still current) - this is a deliberate *improvement* that
  does not change observable results in the normal case; record it as the one allowed deviation.
- **Within a tab**: every mutation is: request -> on success toast and re-render the affected region
  -> on failure toast, region unchanged (except the role select, which is reverted manually).
  `refreshUsers` / `renderZones` fetch users and zones in parallel (`Promise.all`) and tolerate the
  user list failing (keeps the previous `users`).
- **Zone detail**: opened lazily; its sub-widgets fetch independently on construction and never
  block each other. `refreshZoneRow` after owner/privacy/password changes re-fetches only
  `GET /admin/zones`.
- **Confirm before act**: Disable, Reset 2FA, Delete user, End room use the modal confirm; all other
  admin actions act immediately.

### 4.2 Editor

```
Hidden --editEntity/newEntity--> Edit(dirty=false)
Edit --any change--> Edit(dirty=true)
Edit --Save--> Saving --ok--> Edit(dirty=false) --250 ms--> reload entry by id (if template present)
                      \-refused/failed--> Edit(dirty stays) + status "Not saved: <reason>"
Edit(dirty) --Back/close--> prompt "Discard unsaved changes?" --yes--> Hidden / onBack
```

Ordering rules that matter:

1. **Save is two-phase**: encode (async) then POST (async). The status line says `Saved ... ✓` only
   after the HTTP answer is 2xx, never earlier.
2. **Reload after save is time-based, not event-based** (250 ms). The server broadcasts the new art
   asynchronously after the control-bus event; the reload finds the new template only if the
   message and the follow-up sheet fetch completed. A native client should instead reload when the
   matching asset message has been applied (or at the latest after 250 ms); the observable
   requirement is "after a successful save the editor shows the saved art without user action".
3. **Reset/Delete have no acknowledgement**; the list is redrawn after 250 ms regardless. A native
   client may redraw on the asset message *and* at 250 ms.
4. **Edits on the left row** materialise it first (3.7.4) so a later save writes four rows.
5. **Frame arrays stay the same length**: all of down/up/right/left change together on every frame
   insert/remove; `down.length` is canonical.
6. **Preview timer lifecycle**: started by `showEdit`, pose change, track/play change; stopped by
   `showGallery`, `close`, and before every restart. Never left running while hidden.
7. **Import vs paint**: the import panel and the paint canvas are independent; the import's target
   (`→ <Direction> · <frame label>`) updates on every re-render and is cleared when closed.

### 4.3 Art and asset messages

- The loading phase waits for the characters' and pets' sheet fetches (message handlers return
  promises); `playerAvatar` application is also async. Anything reading templates must wait on the
  returned promise (e.g. avatar preview refresh after `playerAvatar` for the viewer's own id).
- `characterSpritesLoaded` replaces the **whole** gallery then re-applies cached avatars so a gallery
  reload never drops owned avatars.
- Effect and vehicle sheets are started at the beginning of the loading phase and awaited before the
  first frame; their failure never blocks it.

### 4.4 Television

```
Idle --player arrives at TV--> (server) ticket issued --tvScreenReady--> Dialog(open)
Dialog --Choose + file--> Preparing --> Uploading --200--> Closed
                                           \--4xx/5xx--> Dialog(open, error shown, ticket still valid)
Dialog --Switch off--> Clearing --200--> Closed
Server: row replaced -> control bus -> room republishes state.tvScreens[key]
Client: map onAdd/onChange -> layer.set(targets, showing) -> load picture -> draw -> animate
```

- Ticket is valid for 10 minutes from issue; a dialog left open longer gets 403
  `walk up to the television again` and must be told so (the status line shows `Refused: ...`).
- The picture the upload produced is **not** shown by the client from local data: it appears only
  when the room's synced `tvScreens` entry changes (so the uploader sees it at the same moment as
  everyone else).
- Changing a television's picture while another viewer's download of the old one is in flight: the
  stale load is discarded when no showing entry wants its `src` any more.
- A television whose placement is moved or removed loses its picture server-side (the row is
  deleted by the room); the client just sees the map entry removed.

---

## 5. Persistent data

### 5.1 Client-side persistence in this area

- **None of the editor, generator, admin or television code persists anything on the client.** No
  `localStorage` key is read or written by `client/src/editor/`, `client/src/admin/`,
  `client/src/art/`, `client/src/media/` or `ui/tvDialog.ts`. (The in-memory `tab` variable and the
  editor clipboard live only for the process lifetime.) The only related browser key is
  `pa-viewer-char` read by `OfficeScene` (current skin id; owned by the world spec). The native
  client must not invent persistence here; HTTP caching (ETag / immutable URLs) is the only
  client-held state, plus the bearer token owned by the auth spec.
- Files the user touches: Export writes browser downloads named `<name>.png` and `<name>.json`
  (name = sheet name or id; the browser sanitises the filename, so a native save dialog should
  propose the same default and replace path separators); Import reads user-chosen files; the TV
  dialog reads one user-chosen file (<= 50 MiB).

### 5.2 Server-side persistence the client's behaviour depends on (read-only reference)

- `assets` table rows for types `character`, `pet`, `playerAvatar`; the sheet is a PNG BLOB in
  `assets.png`, metadata in the JSON `data` (`name`, `spec`, `petConfig`, `frame`, `dirs`).
- `tv_screens(zone_id, screen, png BLOB, frame_w, frame_h, delays TEXT json, hash, updated_at)`
  primary key `(zone_id, screen)` (`server/src/tvScreenStore.ts:31-43`); rows survive account
  deletion; a stored row with delays that are not all integers in 0..65535 is ignored when read.
- Admin settings live in `settings`/`user_prefs`/zone tables (`quotes`, OIDC connection override,
  arcade defaults, zone password/owner/private flags). The client never reads them except through
  3.2.

### 5.3 Formats the client reads or writes

| Format | Where | Spec |
|---|---|---|
| Sheet PNG | save body, export, `/art` GET | RGBA 8-bit non-interlaced; width `frames * frameW`, height `rows * frameH`, rows in order down, up, right, left (3 or 4 present; the editor always writes 4); empty cells fully transparent |
| Export manifest `.json` | export / import | `{ "frame": {"w":N,"h":N}, "tracks": [{"name":str,"frames":N,"play":"loop"|"pingpong"}] }`, 2-space indent via `JSON.stringify(spec, null, 2)` |
| `x-pixel-sheet` | save request | JSON `{name, spec?, petConfig?}` (3.6.4) |
| `x-pixel-tv` | TV requests | JSON `{ticket, frameW, frameH, delays}` (upload) or `{ticket}` (clear) |
| TV packed PNG | upload / `/tv/...` GET | RGBA 8-bit; row-major grid per `tvGrid`; exactly `cols*frameW` x `rows*frameH` |
| `SpriteData` | in-memory editor model | `string[h][w]` of `''` or `#rrggbb[aa]` |

---

## 6. Edge cases and error handling the current client actually has

### 6.1 Admin

- Network failure of any admin call: `status 0`, `error = exception message`; mutation toast shows
  it (`Prefix: <message>`); list calls with `status 0` (neither 401 nor 403) fall through to
  rendering with empty data (an empty table), they do **not** toast.
- `403` on list calls shows the "administrators only" card; `401` redirects. A mutation that gets 401
  just toasts `Prefix: unauthorized` (no redirect).
- `whoami` failure silently disables `Take ownership` only.
- Role select revert on failure; password prompt `null` aborts silently; transfer input empty after
  trim silently ignored; ACL add and zone-admin grant ignore empty input.
- The zone overlay has no pagination or search; autocomplete is capped at 20 matches.
- Quotes: client lint blocks Save, but if the server still refuses it, the server's list replaces
  the local one and `Save quotes: <error>` is toasted; Save is re-enabled.
- Sign-in: server `field` hint may name a key the form lacks; then no focus change, only the toast.
- `Copy link` clipboard rejection -> the link is shown in the toast instead. If the clipboard API
  is absent altogether (`navigator.clipboard` undefined) nothing happens at all - no copy, no
  toast. Native: always copy, and on failure show the link.
- Zone password `Set` with an empty field clears the lock (3.3.3); there is no client-side check.
- Dates are formatted with the host locale; this is intentionally not deterministic across machines.

### 6.2 Editor

- Templates not yet delivered (`getTemplates()` null/empty): `loadChar` does nothing; `editEntity`
  with an unknown id calls `onBack` (or shows the gallery).
- `ensureSpec` re-derives any spec that does not match the frame count or names an unknown track,
  **silently renumbering columns** (hence the tolerated `sleep`); a native port must keep this,
  because saving after such a load persists the derived layout.
- Resize that would exceed the pixel budget is refused with a status, inputs restored.
- Server refusals show verbatim as `Not saved: <reason>`; a refused save leaves `dirty` set.
- A transport failure (server down, or oversize body rejected by the HTTP parser) shows
  `Not saved: could not reach the server` or `Not saved: HTTP 413`. The old room-message path that
  closed the socket on oversize (close 1009) no longer exists for saves, but the editor's own
  budget check stays so the user sees a sentence rather than an HTTP code.
- Import character validates geometry *before* the confirm and never partially applies.
- Image decode failures use the exact strings in 3.7.9; JSON parse failure names the file.
- `Export` before any painting still writes 4 rows (left mirrored); `Export` of a non-default layout
  triggers two downloads and the status says to rename both to `char_N.*`.
- Name field for pets is hidden and auto-filled; Save is enabled iff the (derived) name is
  non-empty after trim.
- Pick tool on a transparent pixel does nothing (and does not switch tool). Pick on a coloured
  pixel followed by a drag paints (3.7.5).
- Edits made in the 250 ms between a successful save and its reload are discarded by the reload
  (3.7.8 item 7).
- `Edit pixels` from the generator can open the previous avatar's pixels (3.8, known defect).
- Clicking the world while the editor is open leaves it (EDITORS-74), with the discard prompt when
  dirty.
- The avatar generator's save is fire-and-forget; failure is a console warning only (no UI).
- `CharacterCreator.open` is idempotent for the animation loop (`startAnim` no-ops while running).

### 6.3 Art

- A sheet whose fetch fails is simply absent: the renderer skips that character; the editor shows
  nothing for it (template filtered out, `templateWithArt` returns null when there are neither rows
  nor legacy pixels).
- Sheet shorter than the spec (fewer columns) is safe: column index is clamped; pixel reads outside
  the image are transparent.
- `404` for effects/vehicles (missing file) is non-fatal as in 3.10.

### 6.4 Television

- File larger than 50 MiB (`MAX_FILE_BYTES = 50*1024*1024`, `tvPicture.ts:30`) ->
  `That file is too big (50 MB at most).`.
- Not decodable as a picture -> `That file is not a picture this browser can open.` (native text may
  say "this app" but keep a distinct message; the wording is user-visible so keep the original unless
  the UI spec overrides).
- `createImageBitmap` of an animated WebP/APNG yields the **first frame only** (documented
  behaviour, `tvPicture.ts:6-9`); native must not "improve" this (parity), a GIF is the only
  animated input.
- GIF errors surface as their `Error.message` in the status line (`not a GIF`, `GIF ends early`,
  `GIF is <w>×<h>`, `unknown GIF block 0x<hex>`, `bad LZW code size`, `more than 5000 frames`,
  `GIF has no frames`, `GIF is too large to decode`).
- A ticket that expired or was issued to another account -> `Refused: walk up to the television
  again`.
- Upload refusals (sizes, grid mismatch) -> `Refused: <server reason>`; the dialog stays open and the
  ticket stays valid so the user can pick another file.
- A television with `delays.length` greater than the frames the image actually holds draws only the
  frames that exist (3.13).
- Closing the dialog during an upload does not cancel it (3.12); the picture may still appear.
- A network failure during upload shows the platform's fetch error text (3.12).
- A GIF cut off mid-block is refused as a whole (`GIF ends early`, 3.16); only a missing trailer is
  tolerated.

---

## 7. What depended on a browser or Electron API, and what it was doing

| API / facility | Used by | What it did | Native replacement requirement |
|---|---|---|---|
| `<canvas>` 2D `drawImage` with `imageSmoothingEnabled=true`, quality `high` | `tvPicture.ts:60-70` | Resamples any decoded image/GIF frame into a cell of at most 128x96, keeping aspect | Any good downscaler (area/Lanczos). Not byte-exact in the original across browsers, and the server checks only dimensions, so the contract is geometric (3.11, 8) |
| `<canvas>` `toBlob('image/png')` | `sheetEncode.ts:71`, `tvPicture.ts:87` | The only way to get PNG bytes out of a browser; yields 8-bit RGBA, **un-premultiplied** values, straight alpha | Encode 8-bit RGBA PNG (no palette, no interlace, no 16-bit). Colour of fully transparent pixels is unobservable (the server re-decodes; decoded values are re-encoded, not interpreted) |
| `createImageBitmap(blob)` | `tvPicture.ts:108`, `sheet.ts:54`, `tvScreens.ts:168` | Decodes PNG/JPEG/WebP/GIF(first frame)/AVIF/BMP etc. **applying EXIF orientation** and converting to sRGB, premultiplied internally | A decoder for the same set including JPEG (with EXIF orientation honoured), WebP, PNG (all bit depths/palette/grey), GIF first frame handled by our own decoder; convert to sRGB 8-bit RGBA |
| `HTMLImageElement` + `URL.createObjectURL` | editor `loadImage` (import) | Decode a user PNG | Same decoder |
| `getImageData` of a `drawImage`'d image (non-premultiplied readback) | `sheet.ts:14-24`, creator compose | Pixel access, with the premultiply round-trip quantisation for semi-transparent pixels | Read straight RGBA from the decoder; note the web path quantises semi-transparent colours through premultiplied alpha (see 8.3) |
| `<input type=file>` | tv dialog, editor import | A native chooser opened only from a user gesture | Native file dialog (rfd-style); gesture rule disappears but **keep the dialog-then-button flow** so behaviour matches; accept filter `image/*,.gif` and `.png,.json,image/png,application/json` (multi) and `image/png,image/*` |
| `Blob` download via `<a download>` | editor Export | Saves a file to Downloads | Native "save file" with default name `<name>.png` / `.json` |
| `navigator.clipboard.writeText` | admin `Copy link`, settings | Copy text | Platform clipboard; on failure show the text in the toast |
| `crypto.getRandomValues` | password generator | CSPRNG | OS CSPRNG |
| `<dialog>.showModal()` / top layer / Esc cancel | admin overlay, `dialog.ts`, `paDialog.ts` | Modal stacking, inert background, Esc, backdrop click | A modal-window layer with the same stacking and dismissal semantics (3.4) |
| `<datalist>` | login-id autocomplete | Native suggestion popup | Own popup list with the same filter and cap (3.3.8) |
| `setInterval`, `requestAnimationFrame` | preview, generator | Timers | Monotonic timers; the generator ticks at the first frame after 150 ms |
| Phaser `textures.createCanvas`, `setFilter(LINEAR)`, frames | `tvScreens.ts` | One texture per picture, sub-rects as frames, bilinear sampling | GPU texture per `src` with bilinear sampling; frame = UV rect from `tvFrameRect` |
| Phaser render-loop sleep / `sceneBusy` | `OfficeScene.ts:2755` | Render on demand; GIF keeps it awake | Native "render on demand" must treat animating TVs as a continuous-redraw reason (also required for the CPU budgets in the project goal) |
| `fetch` + `Headers` | all HTTP | Requests | An HTTP client with identical headers; follow no redirects needed |
| `window.location.href = ...` | `redirectToLogin`, `gotoLogout` | Leave the app for the server's login/logout pages | Native: show the app's sign-in screen / call `/logout` (auth spec); on the desktop build `redirectToLogin` is replaced by `desktopReauth` elsewhere |
| `localStorage` | none in this area | - | - |
| Electron preload bridge (`desktop().getToken()`) | `api.ts`, `room.ts` | Bearer token | Native keychain/secret store (auth spec) |
| `document.baseURI`-relative asset fetch of `charparts/*.png` | `characterParts.ts:46-55` | Serves the avatar-part sheets from the client bundle | Embed the four PNGs in the native binary (**licensed art: the pack's credit applies, see the repository README credits**) |
| Browser GIF handling | (avoided) | Firefox returns frame 0 for animated GIFs through `drawImage` | We own the decoder anyway (3.16 / EDITORS-63) |

### 7.1 Things the browser did that are easy to miss

1. **Colour management.** Canvas/`createImageBitmap` convert ICC-tagged images to sRGB. A native
   decoder that ignores embedded profiles will show wildly different colours for some JPEGs. Apply
   the embedded ICC profile or at least gAMA/sRGB chunks like the browser, or document the deviation.
2. **EXIF orientation** on JPEGs is applied by `createImageBitmap` by default.
3. **Premultiplied alpha quantisation.** `drawImage` into a canvas then `getImageData` loses
   precision for semi-transparent pixels (premultiplied storage). The editor therefore sees e.g. a
   50% alpha `#ff0000` as a slightly different value than the PNG held. For the **editor model**
   (which round-trips art back to the server) parity is only needed to the extent that re-saving an
   unmodified sheet should not visibly alter it; a native implementation that reads straight RGBA
   is *more* faithful and is the allowed deviation (record it as OPEN, not a bug).
4. **Pixel-perfect scaling in the import panel and the preview** uses nearest-neighbour
   (`imageSmoothingEnabled=false`) and CSS `image-rendering: pixelated`; the TV path is the only
   smoothed one.
5. **Header encoding.** `fetch` rejects non-Latin-1 header values; the name sanitiser guarantees
   ASCII. A native HTTP client will happily send raw UTF-8 and the server would then validate it
   anyway (`validSheetName` rejects non-printable-ASCII): keep the sanitiser so the failure mode is
   the same (impossible to produce).

---

## 8. Parity oracle

The only objective oracle is "same inputs, same outputs" against the TypeScript original. Every
item below is runnable headlessly against `shared/`/`server/` (node + tsx) or an isolated server
(`PIXEL_STREAM_PORT=... PIXEL_ADMIN_TOKEN=nativetest12 MOCK=8 ...`, never production).

### 8.1 Golden fixtures to record (pure functions - exact equality required)

Record JSON from the TS originals into `native/crates/<name>/tests/fixtures/` and replay in Rust:

| Fixture | Source function | Cases |
|---|---|---|
| `tv_frame_delay.json` | `tvFrameDelay` | `[-1, 0, 5, 10, 11, 49.5, 50.5, 99, 100, 9999, 10000, 10001, NaN, Infinity, null, undefined, "37", "x", 1e12]` -> numbers |
| `tv_grid.json` | `tvGrid`, `tvFrameRect` | all `frames 1..48` x frameW in `{1, 15, 16, 17, 64, 100, 127, 128, 2048}` x frameH in `{1, 96}` |
| `tv_rect.json` | `parseTvScreenRect`, `tvScreenWorldRect` | strings with spaces, 3/5 parts, negatives, decimals, `4096`, `4097`, `0` w/h, object forms, `null`, numbers-as-strings; world rects with scale ratios and zero art sizes |
| `thin_frames.json` | `thinFrames(delays, max=48)` | n in `{1, 47, 48, 49, 96, 97, 5000}` with random and 0/5/10/11/65535 delays (cap 65535 on sums) |
| `fit_frame.json` | `fitFrame` (replicate: `s = min(1, 128/w, 96/h)`; `max(1, round(w*s))`) | many w,h incl. 1xN, very wide, exactly 128x96, 129x97, 4096x4096 |
| `gif_parse.json`, `gif_frames.rgba.bin` | `parseGif`, `renderGif` | A corpus of GIFs: single frame, animated with each disposal 0-3, with/without transparency, interlaced, local and global palettes, truncated file (no trailer: tolerated), file cut inside an image's data sub-blocks (`GIF ends early`), LZW stream that stops early with no EOI inside a well-formed sub-block structure (tolerated, rest index 0), 1x1, 4096 wide, lzw min code 2 and 8 and 11, `GIF87a`/`GIF89a`, hostile (bad block id, code size 0/12, 5001 frames). Record per file: width, height, per-frame `{left,top,w,h,interlaced,transparent,disposal,delay,minCodeSize}` and the **SHA-256 of the composited RGBA of every frame** (`renderGif` with `keep = all`), or the error message |
| `sheet_meta.json` | `validCharacterSpec`, `validPetConfig`, `validSheetMeta`, `cleanName`, `validSheetName`, `resolveCharacterSpec`, `resolvePetConfig` | Table-driven: names with tabs, double spaces, emoji at the 32 cut, non-ASCII; specs with sums off by one, `play` casing, 0/64/65 frames, 63/64/65 dims; pet configs with legacy keys, non-bool values, swapped min/max, out-of-range |
| `png_gate.json` | `readPngHeader` + the bound order of `sheetFromPng` / `screenFromPng` | Crafted headers: wrong signature, 16-bit, interlaced, `0xN`, claims `30000x30000`, `393216` and `393217` pixels, non-multiples of the frame, 65 frames, 5 rows; for TV: `2048x288`, one pixel over, grid mismatch. Record `{ok}` or the exact reason string |
| `editor_spec.json` | `deriveSpecTracks`, `ensureSpec` rule, `specSlots`, `frameLabelFor`, `poseFrames`, `previewFrameMs` | For both categories and frame counts 0..30, with/without stored specs (matching, mismatching sum, unknown track, `sleep`) |
| `editor_ops.json` | add/remove track frame, resize, `sheetCells`, `sanitizeName`, `rectFromCorners`, `copyRegion`/`pasteRegion` | Operation sequences with a deterministic RNG-free script and the resulting sprite arrays/spec (hash of JSON) |
| `sheet_encode_layout.json` | geometry of `encodeSheetPng` | For frames/w/h combos: output width/height and a SHA-256 of the **decoded RGBA** (not the PNG bytes, which depend on the encoder) |
| `sheet_cells.json` | `gridFromImageData`, `sheetCellPixels` mirror rule | A 3-row and a 4-row sheet; every (dir, col) including out-of-range |
| `avatar_compose.json` | `composeFrame`, `composeAvatar`, `generatedSpec` | For every (skin 0..5) x (hair -1..7) x (outfit -1..5) a hash of the **SpriteData JSON** of all 12 frames of down/right/up (6*9*7 = 378 combinations); this pins the synthesised typing/reading/coffee pixels. Generate by running the TS in a headless browser or by porting `composeFrame` over node-canvas with the same sheets |
| `admin_lint.json` | `checkQuotes` | Quote texts with BOM, CRLF, `#`, control chars (0x00-0x1f, 0x7f-0x9f), duplicates (incl. a duplicate of a rejected line, and a line failing two rules at once), exactly 120 / 121 UTF-16 units, astral chars at the boundary, leading/trailing U+FEFF, U+00A0, U+0085, U+3000 |
| `autocomplete.json` | `filterUserDatalist` selection | 0, 1, 20, 21, 500 users; empty/whitespace/mixed-case queries |
| `password_alphabet.json` | `generatePassword` | Not a fixture of output; assert alphabet membership, length 12, and a chi-square sanity bound over 10^5 samples |
| `tv_layer_schedule.json` | `TvScreenLayer.update` frame selection | `(delays, now, startedAt)` triples -> frame index, including `total` 0, one delay, huge delays, `now < startedAt` |

### 8.2 Wire oracles (recorded request/response transcripts)

Start an isolated server and replay with a recording HTTP client; compare **status, headers named
here, JSON body** (ignore `Date`, `Set-Cookie`, ETag values unless content is identical):

1. Admin: for each route in 3.2 the success path and each documented failure (use two accounts:
   admin and non-admin; `weak password` with 5 and 129 chars; `last admin` demote/disable/delete;
   `cannot delete yourself`; zone ops against a missing zone; `bad cabinet key` with `1;2`).
2. Art save: every row of 3.6.4 items 1-12 with minimal crafted PNGs (use the `png_gate` set). Verify
   `x-pixel-sheet` size 4096 vs 4097 bytes; a metadata name with a trailing space is accepted and
   stored trimmed (read it back via `GET /art/...` metadata message in the asset broadcast).
3. Art GET: ETag stability (same bytes -> same tag), `304` on `If-None-Match`, `Cache-Control`
   difference with and without `?v=`, 404 for `kind=foo`, `pet` id `dog_99`, `character` id with
   `../`.
4. TV: arrival ticket (join as user, walk onto the television's stand tile, capture `tvScreenReady`),
   upload success, upload with the same ticket again (valid until success then spent -> 403 on the
   third use), bad frame count (0, 49), grid mismatch, 3 MiB + 1 body (413), clear, `GET` with
   current hash (200 + headers) and with the old hash after a replace (404), wrong-account ticket
   (403), expired ticket (can be tested by issuing with a fake clock in a unit test of `tvTickets`).
5. Room messages: `deleteAsset` as admin and non-admin (observe whether the next
   `characterSpritesLoaded` changes), `avatarToTemplate` (record the id it allocates when the
   gallery has a gap, e.g. `char_0`, `char_2` -> `char_3`, against the client's `char_1`),
   `avatarFromTemplate` with a known id (a `playerAvatar` broadcast follows), an unknown id and
   a `pa:` id (both ignored), and anonymously (ignored).

### 8.3 Image-pipeline oracles (tolerance-based)

- **TV packing**: for a fixed set of input images (PNG, JPEG with EXIF rotation 1/3/6/8, indexed PNG,
  16-bit PNG, WebP, GIFs from 8.1), run both the TS `packTvPicture` (headless Chromium, recorded
  output) and the native packer. Assert exactly: `frameW`, `frameH`, `delays`, packed PNG
  dimensions (== `tvGrid`), frame count, and that the PNG is 8-bit non-interlaced RGBA. Assert
  approximately: mean absolute per-channel difference of each decoded frame against the Chromium
  output <= 4/255 and 99th percentile <= 24 (resampling differs by design), and that fully
  transparent regions (alpha 0 in source) remain alpha 0 in the output interior of the picture.
  Exact: for GIFs the *composited source frames* before scaling must match `gif_frames.rgba` hashes.
- **Sheet encode round trip**: for each bundled sheet (`assets/characters/*.png`,
  `assets/pets/*.png`): decode -> pixel model -> `encodeSheetPng` equivalent -> decode again; assert
  RGBA equality for opaque and fully transparent pixels exactly and for semi-transparent pixels
  within 1/255 per channel (the allowed deviation recorded in 7.1 item 3).
- **Server acceptance**: every sheet and TV picture the native client produces in the test corpus
  must be accepted by an isolated server (`200 {ok:true}`), and the server's served bytes must decode
  to the same RGBA as what was sent.

### 8.4 Observable UI oracles (state, not pixels)

Drive the native UI through a test hook and compare to recorded transcripts from the web client
(driven in headless Chromium against the same isolated server):

- Toast/status text sequences for each action in 3.2.1, 3.3 and 3.7 (exact strings).
- The ordered list of HTTP requests an action causes (method, path, body JSON) - e.g. Reset password
  = exactly one `PATCH /admin/users/<id>` with `{"password": "<typed>"}`; Save sheet = exactly one
  `POST /art/asset/character/char_9` with the two headers and no other request before the 250 ms
  reload; Transfer owner = one `PUT .../owner` then one `GET /admin/zones`.
- Editor state after scripted interactions (name, W/H, tracks, selected frame/dir, dirty flag,
  preview pose list and first 16 frame indices, pet config) compared as JSON.
- The TV dialog: given `showing` true/false, the visible button set **in order** (`Cancel`,
  [`Switch off`], `Choose picture…`); the status line after each scripted server answer (200, 400
  `{error}`, 403, non-JSON 502, network error); and that closing during an upload still lets the
  POST complete.
- Editor preview: after a direction change mid-cycle the frame index continues (no restart);
  after a pose change it restarts at index 0 (3.7.6).
- Editor leave paths: a scripted pointer-down on the world with a dirty editor raises
  `Discard unsaved changes?`; answering Cancel keeps the editor open and no other panel opens.
- Quotes lint: lines whose edges carry U+FEFF / U+00A0 / U+0085 (trim-set differences, 3.3.6).
- Television layer: given a scripted `tvScreens` map and clock, the sequence of (television,
  frame index) over time and whether the render loop is requested to stay awake.

### 8.5 Resource budgets that apply to this area

Idle admin overlay, editor open without painting and a TV dialog must cost ~0% CPU (no continuous
redraw: the preview timer only runs for an animated pose and at the cadence above, 150/240/300/
350/400/500 ms or 250 ms fallback; the generator animates at ~6.7 Hz). A drawn animated television
costs one texture-frame change per `delay` ms and nothing between. Texture memory for television
pictures is bounded by the pictures currently shown (max 2048x288 RGBA = 2.36 MB each).

---

## 9. Known gaps and notes for implementers

These are facts about the TypeScript that a faithful port must decide on explicitly; none requires a
server change.

1. `Copy link` uses `location.origin` (EDITORS-17). On desktop that is wrong in the original; use
   the server origin natively. Recorded as a **fix**, not parity.
2. Admin tab switches can render stale responses (4.1). Natively, guard it; observable behaviour in
   the non-racy case is identical.
3. The editor reloads 250 ms after save/reset/delete instead of on the broadcast (4.2). Natively,
   reload on both the broadcast and the timer.
4. Premultiplied alpha quantisation of semi-transparent pixels (7.1 item 3).
5. The `avatarToTemplate` name is capped at 16 by the *prompt* and the server; the editor's own name
   cap is 32 (the editor's comment says 16; the code and validator say 32).
6. `MAX_TRACK_FRAMES` is 12 in the editor UI and 64 on the server; the guard is the server's.
7. The export manifest is only written for non-default layouts; importing a 3-row default PNG with
   no manifest works only for the exact default grid (16x32, width multiple of 16).
8. Anything not listed in section 2 (for example the layout editor's `assetGrid.ts` zoom palette,
   which is only used by the Assets panel thumbnails and the layout editor) is a presentation helper
   (`Zoom = 1|2|4`, `spriteThumbCanvas` draws 1:1 and scales by CSS with pixelated rendering) and has
   no contract beyond that.
9. Open question for the owner, not a spec gap: whether the native client's TV dialog should keep the
   intermediate dialog now that a native file chooser does not need a user gesture. This spec says
   **keep it** for parity; the decision belongs in `native/docs/OPEN.md` if reversed.
10. Admin overlay `Sign out` and the 401 redirect leave the Electron app via the system browser
    and do not sign the app out (EDITORS-71). Natively use the desktop sign-out / re-auth flows.
    Recorded as a **fix**.
11. `Edit pixels` in the generator opens stale pixels when an avatar sheet is already registered
    (3.8). Natively open the editor on the composed data. Recorded as a **fix**; read from the code,
    not reproduced against a live server - confirm with a headless run before relying on it.
12. Two id allocators exist for new gallery skins: the client's smallest-free `char_<n>` (editor
    `newId`, assets `Copy`) and the server's `char_<max+1>` (`avatarToTemplate`). Keep both as they
    are; they never conflict because the client's choice is only a POST path the server accepts.
13. The upload network-error text is browser-specific (3.12); pick one fixed sentence natively.
14. The editor has no in-flight guard on Save (3.7.8 item 7); a native client may disable Save while
    a save is running without any observable difference except the absence of duplicate POSTs.
