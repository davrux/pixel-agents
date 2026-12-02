# Spec: Scene behaviour and input

Status: compatibility spec for the native client. Source of truth is the TypeScript client at the
revision this was read from (2026-11-26, master e830e13b). Line references are to
`client/src/scenes/OfficeScene.ts` unless another file is named: `S:<n>` = OfficeScene.ts line n,
`RS` = `client/src/raceSound.ts`, `SN` = `client/src/sound.ts`, `DC` = `client/src/render/driveCamera.ts`,
`KM` = `client/src/render/kartMotion.ts`, `RH` = `client/src/ui/raceHud.ts`.

What this file does NOT cover (other specs own them): the Colyseus handshake and `connect()`
(`net/room.ts`), schema decoding, the asset bridge messages (`characterSpritesLoaded` etc.), the
renderer internals (`PhaserRenderer`: sprites, badges, markers, scuffle cloud drawing, matrix/warp
effects, furniture animation), the chat panel (`ChatUI`), settings/admin/zone dialogs, Matrix, Mumble,
LiveKit media, arcade emulator. This file covers the scene that glues them: what is sent when the user
acts, what is done with what arrives, and when the loop runs. The panels' LAYOUT is out of scope, but
every room message and HTTP route they use is listed (3.4.1, 3.4.2) so the wire inventory here is complete.

Revision note: a completeness pass (2026-11-26) re-read the three source files independently and added
SCENE-16..18, 45, 46, 66, 70..73, sections 3.3.3, 3.3.4, 3.4.1, 3.4.2, 3.28..3.30, and corrected 3.4
(`meetingRoomLeave`/`meetingRoomToken` payloads), 3.8 (button handling), 3.9 (F8), 4.4
(`pendingConference`) and 3.21 (error path). No existing ID was renumbered.

Honesty note: `OfficeScene.ts` is 5907 lines of which roughly 2500 are DOM panel construction
(settings, zone admin, assets, character editor wiring, help, Matrix/Mumble docks). Those panels are
described here only where they send or receive wire messages or change input behaviour. Pet and badge
DRAWING lives in `render/PhaserRenderer.ts`, which was not part of this reading; the scene's role for
pets is only to copy synced fields and interpolate (SCENE-30..32). Items that I could not verify from the
three named files are marked "(not verified here)".

---------------------------------------------------------------------------------------------------

## 1. Purpose and boundaries

The scene is the client's per-zone controller. It:

1. Connects to one zone room, mirrors synced state into local render maps (characters, pets, karts,
   televisions, oil slicks, furniture on/off).
2. Turns pointer and keyboard input into room messages. It never moves anything itself: every walk,
   sit, warp, kart input is a request the server validates (AGENTS invariant 2, 7).
3. Smooths the 20 Hz authoritative positions into per-frame positions (presentation only).
4. Places DOM-style overlays (tooltip, name labels, speech bubbles, kart prompt, race HUD) over the
   world from world coordinates through one camera transform.
5. Decides when the frame loop runs: render-on-demand with an idle grace period, then sleep.

The native client must keep the same split. Everything below that says "client-side" is presentation
timing or UI and is cosmetic; everything that changes the world is a request.

Fixed inputs to this component: the server and `PROTOCOL_VERSION` are unchanged. Nothing here
proposes a server change.

---------------------------------------------------------------------------------------------------

## 2. Feature inventory

Stable IDs. "Wire" = produces or consumes a room message or synced field.

### Loading and lifecycle
- SCENE-01: Loading phase. No frame is drawn until atlas, effect sheets, vehicle sheets, catalog message, layout message and character-sheet message have arrived (or 15 s deadline), then tilesets named by the layout and ref images named by placements are fetched, then one static draw. (Wire: HTTP art + messages)
- SCENE-02: Zone selection at start: `?zone=` param if slug-shaped, else stored `pa-last-zone`, else `DEFAULT_ZONE`; stored on connect; one-shot `pa-arrive` flag decides "arriving" for `connect`.
- SCENE-03: Room message dispatch table for the `'m'` envelope (types handled by the scene) and the non-`'m'` asset path.
- SCENE-04: `viewerIdentity` adoption (user id, admin, role, zoneAdmin, agent token, username, player id, skin, protocol check).
- SCENE-05: `playerSpawned` toggles own avatar id at runtime.
- SCENE-06: Connection failure handling at join (auth error, forbidden zone, other).
- SCENE-07: Leave handling: kick close code 4100 shows a notice without reconnect; other non-1000 closes start a /health poll then reload; race sound silenced on any leave.
- SCENE-08: Zone travel: `zoneTransition` message and portal picker (`portalOptions`) both end in a zone switch (store zone, set arrive flag, reload at `?zone=`).
- SCENE-09: Portal picker dialog with auto-close when the avatar leaves the tile.

### State mirroring
- SCENE-10: Character mirror (fields copied, `dir` validation, matrix-effect timer re-seed rule).
- SCENE-11: Pet mirror (kind index to name, fields copied).
- SCENE-12: Kart mirror (hundredths conversions, snapshot timestamp).
- SCENE-13: Furniture rebuild from layout + `furnitureOn`; retry until catalog non-empty.
- SCENE-14: Television mirror (`tvScreens`) and television target rects.
- SCENE-15: Oil slicks array mirror.
- SCENE-16: Asset-message side effects the scene itself owns (on top of the asset bridge): `characterSpritesLoaded.bundledIds` -> bundled skin set; `furnitureAssetsLoaded` -> catalog promise, furniture dirty, decal static rebuild; `characterSpritesLoaded` -> skins promise after it is APPLIED; `playerAvatar` for my avatar id -> settings preview repaint (3.3.3).
- SCENE-17: Zone-registry side effects: `zoneList.current` (slug) is persisted as the last zone; `zoneInviteAccepted` travels; `zoneInvitePrompt` asks and answers (3.3.4).
- SCENE-18: Camera clear colour and first-layout framing (3.10).

### Input and commands
- SCENE-20: Pointer model: press, drag-pan threshold, click vs pan, double-click detection.
- SCENE-21: Left-click resolution order (select character, kart, action, appliance, seat, tile walk).
- SCENE-22: Right-click warp (`playerWarp`).
- SCENE-23: Keyboard walking (`playerDir`) with held-key stack and blocking rules.
- SCENE-24: Keyboard driving (`kartInput`) reinterpreting the same keys.
- SCENE-25: E: board/leave kart (`kartBoard`). Space: `useKartItem`. C: sit toggle (`playerSit`). M: mic mute.
- SCENE-26: Wheel zoom toward the pointer, clamps.
- SCENE-27: Arrival-point picking mode (`editZone`).
- SCENE-28: Focus rules (click on the world blurs text fields; arcade open disables keyboard).
- SCENE-29: Click actions and kiosks: what each `actionReady.kind` and each click-action kind does.
- SCENE-45: A pointer-down outside the top bar and every popover closes the open popover, AND the same press is still processed as a world click (it is not consumed) (3.8).
- SCENE-46: Client-side slash commands handled by the scene, never sent: `/admin-site`, `/reload`, `/matrix [@user:server]` (3.28).

### Characters, pets, karts, bubbles, tooltips
- SCENE-30: Character client animation clock (frame phase).
- SCENE-31: Pet positional interpolation (frames and pose come from the server for pets).
- SCENE-32: Pet and badge presentation boundary (what the scene does and does not do).
- SCENE-33: Character hit test and hover/selection.
- SCENE-34: Tooltip content and placement.
- SCENE-35: Name labels (HUMAN only, optional).
- SCENE-36: Speech bubbles: chat lines and furniture-spoken lines.
- SCENE-37: Notification chimes for the viewer's own agents.
- SCENE-38: Kart interpolation (carry + ease, heading short-way).
- SCENE-39: Kart hit test for double-click boarding.
- SCENE-40: Kart prompt "E - get in".
- SCENE-41: Driving camera: look-ahead, speed zoom, bounds rule, base zoom vs drive zoom.
- SCENE-42: Follow camera, detach on drag, re-engage on movement.
- SCENE-43: Camera bounds and minimum zoom.

### Race
- SCENE-50: Race model assembly from synced state.
- SCENE-51: Race HUD (lights, banner, standings, practice panel, item slot, result board, setup panel).
- SCENE-52: Race HUD actions and their wire messages; local-only actions.
- SCENE-53: Race sound: engine, skid, lamp beeps, finish chime; silence rules.
- SCENE-54: Race records/season/pet-score dialogs (`raceRecords`+`raceSeason`, `petScores`).

### Loop control and diagnostics
- SCENE-60: Frame update order.
- SCENE-61: Position smoothing constants.
- SCENE-62: Busy/idle/sleep logic and wake sources.
- SCENE-63: Overlay cadence (20 Hz, settle-once).
- SCENE-64: Perf overlay (F8, `?perf=1`) text format.
- SCENE-65: Sound primitives (chime, notes, volume, gate).
- SCENE-66: Status line texts and when each is written (3.30).

### Panels' wire surface (listed so the wire inventory is complete; layout belongs to the UI spec)
- SCENE-70: Every room message a scene-owned panel sends (settings, zones, zone settings/ACL/invites, pets, assets, avatar, meeting-room kiosk, arcade saves), with exact payload shapes (3.4.1).
- SCENE-71: Every HTTP route the scene calls (art saves, SSO link, desktop sign-out, health poll, television pictures, meeting share link) (3.4.2).
- SCENE-72: Arcade save broker: one pending load per game, 8 s timeout to `null`, a newer load supersedes the older (3.26).
- SCENE-73: Timing board and scuffle board dialog content (3.29; detail for SCENE-54).

---------------------------------------------------------------------------------------------------

## 3. Contracts

### 3.1 Constants (quoted)

| Name | Value | Where |
|---|---|---|
| `TILE_SIZE` | 16 px | shared/src/office/constants.ts:2 |
| `DEFAULT_ZOOM` | 1.5 | S:220 |
| `OVERLAY_INTERVAL_MS` | 50 | S:225 |
| `IDLE_GRACE_FRAMES` | 6 | S:226 |
| `SLEEP_AFTER_IDLE_FRAMES` | 120 | S:234 |
| `LOADING_DEADLINE_MS` | 15000 | S:233 |
| `CLICK_DRIFT_PX` | 10 | S:2170 |
| double-click fallback window | 350 ms, drift sum <= 2*CLICK_DRIFT_PX (20) | S:2195 |
| wheel step | zoom * 0.9 when `dy > 0`, else * 1.1 | S:2147 |
| zoom ceiling | 14 | S:2098, S:2147 |
| zoom floor (`minZoom`) | `max(0.2, min(1, min(viewW/officeW, viewH/officeH)))`; 1 if map size unknown | S:2080 |
| `CHARACTER_BASELINE_HEIGHT` | 32 | constants.ts:226 |
| `CHARACTER_SITTING_OFFSET_PX` | 6 | constants.ts:227 |
| `CHARACTER_HIT_HEIGHT` | 24 | constants.ts:252 |
| `TOOL_OVERLAY_VERTICAL_OFFSET` | 32 | constants.ts:253 |
| `MAX_CONTEXT_TOKENS` | 200000 | constants.ts:256 |
| token thresholds | warn 0.6, danger 0.8, critical 0.95 | constants.ts:257-259 |
| fuel colours | ok `#44cc44`, warn `#ffcc00`, danger `#ff8800`, critical `#ff2222` | constants.ts:260-263 |
| `KART_MAX_SPEED_PX_PER_SEC` | 320 | constants.ts:323 |
| `KART_BOARD_REACH_TILES` | 5 | constants.ts:487 |
| `RACE_GREEN_MS` | 700 | race/raceState.ts:217 |
| `RACE_PHASES` | `['idle','countdown','racing','done']`; unknown index reads `idle` | raceState.ts:39, RH racePhaseOf |
| `RACE_MIN_LAPS`/`RACE_MAX_LAPS` | 1 / 30 | constants.ts:680-681 |
| `RACE_COUNTDOWN_CHOICES` | 3, 5, 10 | constants.ts:684 |
| `RACE_DIFFICULTIES` | `['easy','medium','hard']`; index default 1 | race/racerNames.ts:50 |
| `LOOK_AHEAD_TILES` | 3.5 | DC |
| `SPEED_ZOOM_MIN` | 0.75 | DC |
| `SPEED_ZOOM_EASE_PER_SEC` | 2 | DC |
| `KART_CARRY_MS` | 50 | KM |
| `KART_CATCH_UP_PER_SEC` | 30 | KM |
| `KICK_CLOSE_CODE` | 4100 | shared/src/commands.ts:18 |
| `Direction` | DOWN 0, LEFT 1, RIGHT 2, UP 3 | shared/src/office/types.ts:65 |
| `ControllerKind` | NONE 0, HUMAN 1, AGENT 2, PET 3, RACER 4 | types.ts:139 |
| camera clear colour | `#171514` (NOT the `#14161c` the UI tokens allow; the code is normative) | S:561 |
| ref-image repaint coalesce | 50 ms (one pending timer) | S:591-595 |
| reconnect poll | first probe after 1500 ms, then every 2000 ms until `isServerUp()` | S:5172-5179 |
| arcade save load timeout | 8000 ms, resolves `null` | S:2017 |
| meeting-room password floor | 8 chars (client check; server enforces too); input `maxlength` 128 | S:5891, S:1905 |
| meeting-room TTL choices | 1, 7 (default), 14, 30, 90, 180 days; non-numeric -> 7 | S:1895-1900, S:1948 |
| account password floor (client) | 6 chars, input `maxlength` 64 | S:4718, S:4826 |
| display name | trimmed, sliced to 32 | S:4852 |
| zone label | trimmed, non-empty, prompt `maxLength` 32 | S:3741-3747 |
| template name | prompt `maxLength` 16, default `viewerUsername \|\| 'My Avatar'` | S:4814 |
| SSO link poll | interval `max(1000, intervalSeconds*1000)` (default 2 s); deadline `expiresInSeconds` (default 600 s) | S:5419-5420 |
| unread badge | `n > 99` -> `99+`, hidden at 0 | S:1709-1710 |
| bubble / label / prompt / tooltip stacking | label 45, kart prompt 45, bubble 46, race HUD 47-49, tooltip 50, portal picker 80, zone-pets editor 85, reconnect/kick overlay 200, perf overlay 300 | S:5598, 5563, 5630, 5809, 5111, 4572, 5167, 2872; RH |

### 3.2 Zone and storage keys (SCENE-02, SCENE-08, section 5)

- `currentZone()` (S:255): query `zone` valid if it matches `^[a-z0-9-]{1,32}$` (S:240); else
  `localStorage['pa-last-zone']` with the same test; else `DEFAULT_ZONE`.
- On `open()` (S:857-871): store `pa-last-zone = zone`; `arriving = (sessionStorage['pa-arrive'] === zone)`,
  then remove `pa-arrive`; call `connect(zone, arriving)`.
- Native has no URL query. The equivalent is a command-line/config zone argument; keep the same
  slug test and the same "remember last zone" and "one-shot arrive flag" semantics (a plain restart
  keeps your stored spot, an active zone entry lands at the arrival tile).

### 3.3 Room messages the scene RECEIVES

All through the `'m'` envelope unless noted. Handler order is the if-chain at S:898-1049; a message type
not in the chain falls through to the asset bridge (S:1004-1048). Every `'m'` first calls `wake()`.

| `m.type` | Fields read | Behaviour |
|---|---|---|
| `zoneList` | `zones[]`, `current` | registry replaced only if `zones` is a NON-EMPTY array; if `current` is slug-shaped it is written to `pa-last-zone` (the server may have resolved an unknown id to another zone); then the top-bar zone label and the zones panel re-render (S:3622) |
| `zoneMembers` | `id`,`owner`,`admins[]`,`acl[]` | opens/refreshes the zone-settings dialog for the pending zone (else the registry entry with that id); unknown id -> dropped (S:3986) |
| `userList` | `users[{userId,name,isAdmin}]` | cached for autocomplete; ignored if `users` is not an array (S:3781) |
| `onlineUsers` | `users[]` | online roster; ignored if not an array (S:5693) |
| `zoneInviteSent` | `error?`, `targetUserId` | feedback text in the open zone-settings dialog only; `error === 'not online'` -> `That user is not online right now.`, other error -> `Could not invite: <error>.`, else `Invite sent to <id>.` (S:4105) |
| `zoneInvitePrompt` | `zoneId`,`zoneLabel`,`fromName` | see 3.3.4 |
| `zoneInviteAccepted` | `zoneId` | `goToZone(zoneId)` if slug-shaped (S:4133) |
| `zoneInviteResult` | `byName`,`zoneLabel`,`accepted` | system chat line `<byName> joined “<label>”.` or `<byName> declined your invite to “<label>”.`; defaults `They` / `your zone` (S:4141) |
| `petScores` | `rows[{name,wins,losses}]` | dialog "Scuffle board" (S:3954); empty -> text "No scuffles here yet."; row = `"<rank>."`, name, `"<wins> : <losses>"`; no buttons |
| `raceRecords` | `rows[{laps,lapMs,lapBy,raceMs,raceBy}]` | stored in `pendingRecords` only (S:903) |
| `raceSeason` | `rows`, `championship`, `label`, `zone` | opens dialog `Timing - <label or zone>`; consumes `pendingRecords` (S:3837); see SCENE-54 |
| `chat` | `from`, `text`, `at`, `id`(number) | chat log line; if `id` is a number, bubble over that character (S:5702) |
| `furnitureSay` | `col`,`row` numbers, `text` non-empty string, `from` | bubble over furniture + ambient chat line (S:5725) |
| `chatHistory` | `messages[{from,text,at}]` | chat history (S:5698) |
| `system` | `text` | system chat line |
| `meetingRoomMembers` | `source`, `col`,`row`, `members[{id,name,col?,row?}]` | `source==='tile'` -> meeting-area logic (S:4375), else conference logic (S:4184) |
| `meetingRoomToken` | `source`, `col`,`row`,`url`,`token`,`video`,`error` | tile -> `onMeetingAreaToken` (S:4482), else `onConferenceToken` |
| `meetingRoomList` | `rooms[{slug,label,expiresAt,hasPassword,expired}]` | only if a kiosk is remembered (set by `actionReady meetingManager`), else dropped as stale; the kiosk is cleared on receipt; opens "Your meeting rooms" (3.4.1) (S:1783) |
| `meetingRoomCreated` | `slug` or `error` | error -> alert `Could not create the meeting room: <error>.`; slug -> dialog `Meeting room ready` with link `<origin>/meet/<urlencoded slug>` (S:1959) |
| `meetingRoomDeleted` | `slug`, `error?` | finds the row in the open dialog by slug; error -> re-arm the Delete button; else remove the row; no dialog -> no-op (S:1871) |
| `playerSpawned` | `playerId` | `myPlayerId = number or null`; anonymous viewers with a chosen name re-send `setPlayerName` (S:926-936) |
| `viewerIdentity` | `userId`,`isAdmin`,`role`,`zoneAdmin`,`agentToken`,`username`,`playerId`,`version`,`protocol`,`playerSkin`,`characterSkin` | S:937-979, see 3.3.1 |
| `agentToken` | `token` | `agentToken = token ?? ''`; settings inputs re-synced (S:980) |
| `settingsLoaded` | `soundEnabled`,`alertVolume`,`alwaysShowLabels`,`warpStyle`,`helmet`,`kartSpec`,`cameraFollow`,`iframeOverlay` | S:4655, see 3.3.2 |
| `portalOptions` | `zones[{id,label}]` | portal picker (SCENE-09) |
| `zoneTransition` | `zone` | `goToZone(zone)` (SCENE-08) |
| `actionReady` | `kind`,`col`,`row`,`url` | arrival at a clicked kiosk, see SCENE-29 |
| `tvScreenReady` | `ticket` (string), `showing` (bool) | open the television dialog with that ticket (S:999-1003) |
| anything else | | passed to the asset bridge; see 3.3.3 for the side effects the scene adds |

Non-`'m'` messages (registered by name on the room): `arcadeSaveData {game, data}`, `arcadeLobby`,
`arcadeLaunch` (S:1996-2005). `arcadeSaveData.data` is binary or null; it resolves the pending load for
`game` (3.26). `arcadeLobby`/`arcadeLaunch` are handed to the arcade UI unchanged.

Also: `room.onStateChange` (any patch) calls `wake(false)` (S:897); `status` is set to `connected` once
`bindState` has run (S:1051).

#### 3.3.1 `viewerIdentity` (S:937-979)
- `myUserId = userId ?? ''`; `identityResolved = true`; `isAdmin = !!isAdmin`; `myRole = role ?? 'user'`;
  `myZoneAdmin = !!zoneAdmin`; `agentToken = agentToken ?? ''`.
- `viewerUsername`: if `myUserId` non-empty, always `username ?? ''`; else (anonymous dev mode) only when
  no local name override exists.
- `playerId` number -> `myPlayerId`.
- `version` non-empty string -> status line `connected · <version>`.
- `checkProtocol(m.protocol, PROTOCOL_VERSION, version)`: a mismatch must offer the update (versionGate).
  The native client must carry the same `PROTOCOL_VERSION` constant it was built against.
- `playerSkin` string -> `myAvatarId`. `characterSkin` string adopted into `mySkin` only if still null.
- Anonymous viewers (`myUserId === ''`) with a chosen name send `setPlayerName {name}`.
- Follow-ups, in source order: Matrix auto-start/reconcile (may restart Matrix under the right identity),
  online-list refresh (marks the "you" row) — both run BEFORE the fields above are assigned except
  `myUserId`/`identityResolved`; then, after the fields: admin visibility (Assets button, save-as-template),
  the ☰ menu re-rendered if open (it may be open on a reconnect), settings inputs, helmet selection and
  avatar swatches repainted. The message may arrive more than once (reconnect); every step is idempotent.

#### 3.3.2 `settingsLoaded` (S:4655)
`soundOn = soundEnabled !== false`; `volume = number ? value : 1`; `alwaysShowLabels = !!`;
`warpStyle` only if it is a known warp style id; `helmet` only if a known helmet id; `kartSpec` only if a
non-empty string; `cameraFollow !== false`; `iframeOverlay === true`. Then `setSoundEnabled(soundOn)`,
`setAlertVolume(volume)`, settings inputs re-synced, and name labels are rebuilt.
Note: unlike the speaker toggle, `settingsLoaded` with `soundEnabled: false` does NOT call `silenceRace()`
itself; the engine stops on the next frame that runs `updateRaceSound` (3.20).

#### 3.3.3 Asset-message side effects (SCENE-16, S:1004-1048)
Applied around the asset bridge call, in this order:
- `characterSpritesLoaded` with an array `bundledIds` -> replace the bundled-skin set (decides Delete vs
  Reset in the assets panel) BEFORE the bridge runs.
- The bridge applies the message; for art it may be asynchronous (PNG URLs are fetched).
- `furnitureAssetsLoaded` -> resolve the loading phase's catalog wait; mark furniture dirty (covers the
  schema-before-catalog race and any later catalog rebuild); and, only when NOT loading and the current
  layout has at least one decal, rebuild statics immediately.
- `characterSpritesLoaded` -> resolve the loading phase's skins wait only after the bridge's (async) apply
  finished.
- `playerAvatar` whose `id === myAvatarId` -> after apply, repaint the settings avatar preview.

#### 3.3.4 Zone invitations (SCENE-17, S:4119-4146)
`zoneInvitePrompt`: drop unless `zoneId` is slug-shaped; ask `<fromName> invites you into their zone
“<zoneLabel>”. Join now?` (confirm label `Join`; defaults `Someone` / zoneId); send
`zoneInviteRespond {zoneId, accept: bool}` with whatever was answered (declining is also sent). Nothing
moves until the server answers `zoneInviteAccepted`.

### 3.4 Room messages the scene SENDS

`room.send(type, payload)`; all are requests, none carry an identity (the server resolves the session).

| Type | Payload | Trigger |
|---|---|---|
| `playerMove` | `{col,row}` | double-click on empty floor tile (S:2300) |
| `playerWarp` | `{col,row}` | right-click release (S:2310) |
| `playerSitAt` | `{col,row}` | click a seat tile (S:2297) |
| `playerSit` | `{sit: bool}` | key C; `sit = !(my character state === SIT)` (S:2489) |
| `playerDir` | `{dir: Direction or null}` | walk keys; null on release (S:2436) |
| `kartInput` | `{throttle:-1/0/1, steer:-1/0/1}` | drive keys (S:2428) |
| `kartBoard` | `{}` | key E (S:2464) |
| `useKartItem` | `{}` | Space while in a kart (S:2481) |
| `kartApproach` | `{kartId}` | double-click own free kart (S:2259) |
| `actionApproach` | `{col,row}` | click a click-action piece; conference join (S:2291, S:4170) |
| `applianceApproach` | `{col,row}` | click an appliance (S:2294) |
| `meetingRoomLeave` | `{col,row}` when toggling the same monitor off (S:4154); the stored conference record `{col,row,name}` (the `name` key is present, value possibly undefined) when switching calls (S:4165, 4424) | |
| `meetingRoomToken` | conference: `{col,row,name,source:'furniture'}` (spread of the stored record, so `name` rides along); meeting area: `{col,row,source:'tile'}` | after joining a conference / entering a meeting tile (S:4199, 4432) |
| `meetingRoomList` | none | meeting kiosk arrival (S:1777) |
| `editZone` | `{id, arrive:{col,row}}` | arrival-pick click (S:2218) |
| `portalGo` | `{zone}` | portal picker button (S:5129) |
| `chat` | `{text}` | chat panel (S:5638) |
| `command` | `{name,args}` | chat slash command (S:5639) |
| `workStatus` | `{status}` | TimeTracking (S:1752); re-sent on (re)connect if non-empty |
| `voiceChannel` | `{name}` | Mumble channel; re-sent on connect if non-empty |
| `setSoundEnabled` | `{enabled}` | race-HUD speaker toggle (S:1357) AND the settings checkbox (S:4876) |
| `raceStart`, `raceStop` | none | race setup panel |
| `raceSetup` | `{laps}` or `{bots}` or `{difficulty}` or `{countdownSec}` or `{gadgets:[kind...]}` | race setup panel (RH:467-481) |
| `setKartSpec` | `{spec}` | race setup panel |
| `arcadeSaveGet/Put/Reset` | `{game[,data]}` | arcade (S:2018-2024) |
| settings / zone / asset / kiosk panels | | complete list in 3.4.1 |

Hotkeys never go on the wire as keys; only their result does.

Payload-less sends: `meetingRoomList`, `requestZones`, `requestUserList`, `raceStart`, `raceStop` are sent
with NO payload (`room.send(type)`), whereas `kartBoard`, `useKartItem` and `regenerateAgentToken` send an
empty object `{}`. These encode differently; fixture 10 must capture both shapes.

#### 3.4.1 Room messages sent by scene-owned panels (SCENE-70)

The panels' layout belongs to the UI spec; their wire output is listed here so nothing is missed. All
user ids typed into a field go through shared `cleanName()` first and nothing is sent when it yields `''`.

| Type | Payload | Trigger |
|---|---|---|
| `setUsername` | `{username}` (trim, slice 32) | settings display-name change, logged-in viewer (S:4858) |
| `setPlayerName` | `{name}` | same field for an anonymous viewer (also stored as `pa-viewer-name`, removed when empty); re-sent on `playerSpawned`/`viewerIdentity` when anonymous with a chosen name |
| `setAlertVolume` | `{volume}` in `[0,1]` | volume slider COMMIT (`change`); dragging (`input`) only applies locally (S:4878-4882) |
| `setAlwaysShowLabels` | `{enabled}` | labels checkbox |
| `setCameraFollow` | `{enabled}` | camera-follow checkbox; locally also clears any drag detach (S:4888-4895) |
| `setIframeOverlay` | `{enabled}` | checkbox; also re-opens a currently open web page in the new mode |
| `setWarpStyle` | `{style}` | warp-style segment (id from `WARP_STYLES`) |
| `setHelmet` | `{helmet}` | helmet grid (`data-helmet`, may be `''`) |
| `setCharacter` | `{skin: id or '', name: viewerUsername}` | "Agents' avatar" swatch (also persisted `pa-viewer-char`; 🎲 = `''`) (S:5047) |
| `avatarFromTemplate` | `{templateId}` | "Start from a template" swatch |
| `avatarToTemplate` | `{name}` | "Save as template" (prompt) |
| `setPassword` | `{password}` | only if length >= 6 (else alert `Password must be at least 6 characters.`); then alert `Password changed.` without waiting for a reply |
| `regenerateAgentToken` | `{}` | after a danger confirm |
| `deleteAsset` | `{assetType:'character'\|'pet', name}` | assets panel Delete/Reset (confirm), character editor Reset |
| `requestZones` | none | opening the Space menu (S:2917) |
| `editZone` | `{id, label}` | rename dialog; empty after trim -> status `A zone name can’t be empty.` and nothing sent |
| `deleteZone` | `{id}` | ✕ (danger confirm); never offered for `DEFAULT_ZONE` |
| `setZonePets` | `{id, pets: string[] \| null}` | each checkbox change and All/None; ALL checked -> `null` ("all, including future variants") |
| `zoneSetOwner` | `{id, ownerId: myUserId}` | 👑 take ownership of an ownerless zone (global admin) |
| `zoneMembers` | `{id}` | opening zone settings (together with `requestUserList`) |
| `requestUserList` | none | opening zone settings or zone admins |
| `zoneSetPrivate` | `{id, private}` | privacy toggle (optimistic local flip) |
| `zoneAclAdd` / `zoneAclRemove` | `{id, userId}` | access-list add / Remove |
| `zoneInvite` | `{id, userId}` | Invite button; shows `Inviting <id>…` until `zoneInviteSent` |
| `zoneInviteRespond` | `{zoneId, accept}` | 3.3.4 |
| `meetingRoomCreate` | `{col, row, ttlDays, password}` where `password` is omitted/undefined when empty | create dialog for the remembered kiosk; a non-empty password shorter than 8 is refused inline (`Password must be at least 8 characters (or leave it empty).`) and the dialog stays open |
| `meetingRoomDelete` | `{slug}` | second click on a row's Delete (first click arms it as `Confirm?`) |
| `arcadeSaveGet` / `arcadeSavePut` / `arcadeSaveReset` | `{game}` / `{game, data}` / `{game}` | arcade (3.26) |
| arcade lobby | `(type, payload)` passed through verbatim | ArcadeUI lobby hooks (arcade spec) |
| `chat` / `command` | `{text}` / `{name, args}` | chat panel; `command` is NOT sent for the client-side commands in 3.28 |

#### 3.4.2 HTTP routes the scene calls (SCENE-71)

All go through the authenticated helper (`serverFetch`: cookie in the browser, bearer on desktop) unless
stated; none are relative to the page origin.

| Route | Method / shape | Use |
|---|---|---|
| `/art/asset/character/<urlencoded id>` | POST, `content-type: application/octet-stream`, header `x-pixel-sheet: {"name",["spec"],["petConfig"]}` (JSON), body = PNG bytes | save / copy a gallery skin; success = 2xx, failure body `{error}` shown in the editor (else `HTTP <status>`; network failure `could not reach the server`) (S:3445) |
| `/art/asset/pet/<urlencoded id>` | same | save a pet sheet |
| `/art/avatar` | same | save my own avatar (editor, generator, "fine-tune") |
| `/auth/oauth/link/status` | GET, `cache: no-store` -> `{enabled,label,linked,canDisconnect,disconnectBlockedReason}`; any failure hides the SSO block | settings open, logged-in only |
| `/auth/oauth/link/start` | POST -> `{authUrl, deviceCode, intervalSeconds?, expiresInSeconds?}` or `{error}` | then open `authUrl` in a new tab / system browser (`noopener,noreferrer`) |
| `/auth/oauth/link/poll` | POST JSON `{deviceCode}`; 202 = keep polling; other 2xx = done; non-2xx = alert `error` | until cancelled or deadline; a thrown fetch is retried |
| `/auth/oauth/link/disconnect` | POST; non-2xx -> alert `error ?? 'Could not disconnect.'` | after a danger confirm |
| `/desktop/signout` | POST with `Authorization: Bearer <token>`, `cache: no-store`, plain fetch to `serverHttpOrigin()`; errors ignored | desktop "Change server", then clear token and server URL and reload |
| `/health` | via `isServerUp()` | reconnect poll (3.22) |
| television `src` (`/tv/<zone>/<col,row>/<hash>`) | GET, blob; non-2xx is an error | picture fetch (3.24) |
| `/meet/<urlencoded slug>` | not fetched: the SHARE LINK shown and copied for a meeting room is `location.origin + '/meet/' + slug` | see 8.4 for why native must use the server origin |

### 3.5 Synced state read (names as used)

`room.state` collections: `characters`, `pets`, `karts` (maps keyed by numeric string), `tvScreens` (map keyed
`"col,row"`), `furnitureOn` (array of placement uids), `slicks` (array of numbers), `race` (object).
Per-character fields read: `x,y,dir,state,pose,skin,isActive,reading,bubble,bubbleTimer,matrixEffect,
matrixEffectTimer,warpStyle,helmet,isSubagent,controller,afk,workStatus,voiceChannel,folderName,teamName,
agentName,isTeamLead,inputTokens,outputTokens,activity` (S:1250-1295).
Per-pet: `x,y,kind,variant,dir,state,frame,effect,effectTimer,restLift,scufflePartnerId` (S:1476).
Per-kart: `x,y,vx,vy,heading,driverId,lap,gate,finished,sliding,place,lastLapMs,bestLapMs,totalMs,art,
wrongWay,progress,ownerId,item,shieldTenths,rescued` (S:1300).
Per-television: `src,frameW,frameH,delays[]`.
`race` fields: `phase,timerMs,laps,sprint,setupLaps,setupBots,setupCountdown,setupDifficulty,gridSlots,
setupGadgets,entries,finalLap,recordLapMs,recordLapBy,recordRaceMs,recordRaceBy` (S:1399-1441).

Conversions (exact):
- Character `reading` -> `currentTool = 'Read'` or null. `bubble` empty string -> null. `matrixEffect`
  empty -> null. `warpStyle` empty -> null.
- Kart `heading = wire/100` radians (wire is uint16 hundredths, wrapped by the model). `progress = wire/100`
  (laps, fractional) in the kart; the HUD model's own `progress = mine.progress / 100` is applied again
  (so the HUD `own.progress` is `wire/10000`) while the `drivers[].progress` uses the kart's `wire/100`
  (S:1323 vs S:1445 vs S:1468). This asymmetry exists in the source; reproduce it exactly or the stage
  percentage in sprint mode and the gap column will disagree with the original. `shieldSec = shieldTenths/10`.
- Pet `kind` index: 1 -> cat, 2 -> bird, anything else -> dog (S:1480). `scufflePartnerId` 0 -> null.
  `effect` empty string -> null.
- Defaults when a field is absent: character `helmet`, `workStatus`, `voiceChannel`, `activity` -> `''`;
  every kart numeric field -> 0, booleans -> false (`!!`).
- Add-time initialisation: character and pet `x,y = tx,ty` (no slide-in); kart `x,y = tx,ty` and
  `drawHeading = heading`. Character add also records `{active: isActive, bubble}` as the chime baseline,
  so joining a zone never chimes for bubbles already showing.
- Slicks: every `slicks` add/change/remove event re-copies the entire list with `Number(v) || 0`.

### 3.6 Direction validation (SCENE-10, S:191-205)

A synced `dir` outside {0,1,2,3} means the decoder read a wrong schema. The scene reports a state mismatch
once (the top bar then offers an update) and draws facing DOWN. Native must treat it the same way (and
surface "update available").

### 3.7 Click / action classification (SCENE-21, SCENE-29)

`isClickAction(action)` (shared/furnitureCatalog.ts:283): false for null, `raceGate`, `raceStart`,
`appliance` and `talkingObject`; true for every other kind (meetingRoom, meetingManager, iframe, arcade,
timeClock, petScores, portal, toggle, spawnPoint, raceFinish, raceRecords, tvScreen, ...). Anything else
is "a click action" and goes through `actionApproach`.

`actionAt(col,row)` (S:1543): iterate `furniturePlacements` in order; for each placement with a catalog entry
whose footprint rectangle `[f.col, f.col+footprintW) x [f.row, f.row+footprintH)` contains the tile and
whose `effectiveAction(f, entry)` is a click action, return `{col:f.col,row:f.row,action,name:f.name}`.
First match wins. `applianceAt` is the same test with `kind === 'appliance'`.
`isSeatTile(col,row)` (S:1524): for each placement whose entry `resolveCanSitOn` is true, the tile is a seat
if `col in [f.col, f.col+footprintW)` and `row in [f.row + resolveBackgroundTiles, f.row + footprintH)`.

These three functions depend on `entryFor`, `effectiveAction`, `resolveCanSitOn`, `resolveBackgroundTiles`
and `resolveOnState` from shared furniture catalog code, which must be ported exactly and
fixture-tested (see 8). The placements used are the layout's placements with the ON variant id applied
(`rebuildFurniture`, S:1506), so click resolution uses the same art id the server uses.

### 3.8 Pointer rules, exact (SCENE-20..22, S:2158-2335)

State: `dragging`, `moved`, last pointer `(lx,ly)`, press point `(downX,downY)`,
`lastClickAt/X/Y`.

- Pointer down (any button): unlock audio; `dragging = true; moved = false`; remember press point.
- Pointer move: `hoveredId = hitTest(world)`; cursor `pointer` over a character else `default`. If dragging:
  once `|x-downX| + |y-downY| > 10` (Manhattan, screen px) then `moved = true` and, if not already detached,
  `cameraFollowDetached = true; cameraDetachAt = own position`. While dragging the scroll is
  `scroll -= (p - last) / zoom` (every move event, even before `moved` flips), then `last = p`.
- Any button pans: the drag state is not button-specific, so left-, middle- and right-drag all pan (the
  source comment about "middle mouse" panning is stale).
- Pointer up: `dragging = false`. If `moved`, stop (a pan is not a click; `lastClick*` is not updated).
  1. If `arrivePickActive` and it was the left button: clear the flag, `col/row = floor(world / 16)`,
     send `editZone {id: currentZone, arrive:{col,row}}`, set status "Arrival point set to (c, r).", stop.
     This does not require an avatar (a spectating zone admin can set it). A right/middle release while
     armed leaves it armed and is processed normally.
  2. `hit = hitTest(world)`. If a character is hit — whatever the button — `selectedId = (hit === selectedId)
     ? null : hit` and stop. So a right-click on a character (own avatar included) toggles selection and
     does NOT warp; a click on a seat/kiosk covered by a character selects the character instead.
  3. Else: `selectedId = null`; compute `doubled` (below) BEFORE recording; then record
     `lastClickAt = now, lastClickX/Y = p` (for every button, avatar or not, only in this branch); then,
     only if `myPlayerId !== null`:
     - Left button: see ordered rules below. Right button: `pendingConference = null`, send
       `playerWarp {col,row}` — no kart, action, seat or double-click test applies to the right button.
     - Middle button: nothing further.
- `isDoubleClick`: true if the native event's `detail >= 2`; else true if `now - lastClickAt < 350` and
  `|p.x-lastClickX| + |p.y-lastClickY| <= 20`. Native: use the platform's click count where available
  (winit does not expose it: implement the 350 ms / 20 px rule as the primary and document the OS
  double-click time not being honoured as a known deviation unless a platform API is wired).
- Left-click order (only when I have an avatar):
  1. Kart: `kartHitTest`. If a free kart of mine is under the pointer: if `doubled` -> `pendingConference = null`
     and send `kartApproach {kartId}`; either way STOP (never fall through to the tile under it).
  2. `col,row = floor(world/16)`; `action = actionAt`, `appliance = applianceAt`, `seat = isSeatTile`.
  3. If `doubled` and any of action/appliance/seat -> do nothing (swallow second click).
  4. Else if action kind is `meetingRoom` -> `toggleConference({col,row,name: action.meetingRoomName ?? placement name})`.
  5. Else if action -> `pendingConference = null`; send `actionApproach {col: anchor col, row: anchor row}`.
  6. Else if appliance -> send `applianceApproach {anchor}`.
  7. Else if seat -> `pendingConference = null`; send `playerSitAt {col,row}` (the CLICKED tile, not the anchor).
  8. Else if `doubled` -> `pendingConference = null`; send `playerMove {col,row}`.
  A single click on empty floor does nothing.
- Spectators (no avatar, `myPlayerId === null`) can pan, zoom, hover and select but send nothing
  (the arrival pick above is the one exception).
- Click-outside (SCENE-45, S:4772-4799): a window-level pointer-down whose target is outside the top bar,
  every popover, the dock windows and the known overlays (`pa-chars`, `pa-furn`, `pa-floor-ed`,
  `pa-c-import`, `pa-modal`, `pa-dialog-back`, `pa-zpets`, `pa-cc`) calls `setMenu(null)` (closing the open
  popover; an open character editor first asks to discard unsaved edits). It does not stop propagation: the
  same press on the world is still a world click (a single click on a chair both closes the menu and
  sits). Dock windows are never closed by it.
- Hover is recomputed on every pointer move (even while dragging). The scene has no pointer-leave handler,
  so whether `hoveredId` clears when the pointer leaves the canvas depends on Phaser's move delivery
  (not verified here); native should clear hover on cursor-left, which is the visible behaviour when the
  next in-canvas move arrives.

### 3.9 Keyboard rules, exact (SCENE-23..25, S:2375-2501)

Key identity is the physical key code (`KeyW` etc.), not the character, so layouts do not matter.
`KEY_DIR`: KeyW/ArrowUp -> UP, KeyS/ArrowDown -> DOWN, KeyA/ArrowLeft -> LEFT, KeyD/ArrowRight -> RIGHT.

`blocked(e)` is true when any of: Ctrl, Meta or Alt held (Shift does NOT block); `myPlayerId === null`;
arcade open; focus is in INPUT/TEXTAREA/SELECT/contentEditable; the Matrix client owns focus. All hotkeys
below check it. Native equivalent: "a text field has focus" == the egui/native text widget wants keyboard.

- Walk: on key down (not auto-repeat, not blocked): `preventDefault`, push the code onto `held` (no
  duplicates), `flush()`. On key up (even when blocked): remove from `held`, `flush()`. On window blur:
  clear `held`, `flush()`.
- `flush()` when NOT in a kart: `sentThrottle = sentSteer = null`; `dir = last element of held` mapped, or
  null if empty; if `dir === sent` return; `sent = dir`; send `playerDir {dir}`. (Most recent key wins;
  releasing it resumes the previously held one.)
- `flush()` when in a kart (`myKart() != null`): `throttle = +1 if W/Up held, else -1 if S/Down held, else 0`
  (up beats down); `steer = +1 if D/Right held, else -1 if A/Left held, else 0` (right beats left); if both
  equal the last sent pair, return; else remember them, set `sent = null` (so stepping out re-sends the walk
  direction) and send `kartInput {throttle, steer}`. Only changes are sent; there is no periodic resend.
- E (not repeat, not blocked): `preventDefault`; send `kartBoard {}`; reset `sent`, `sentThrottle`,
  `sentSteer` to null so the next flush re-states whatever is held.
- Space (not repeat, not blocked, `myKart()` non-null): `preventDefault`; send `useKartItem {}`.
- C (not repeat, not blocked): `preventDefault`; `sitting = (own character).state === CharacterState.SIT`;
  send `playerSit {sit: !sitting}`.
- M (not repeat, not blocked, an active call exists): `preventDefault` and toggle mic of the active call
  (`meetingConf ?? conf`: a meeting-area call wins over a conference). Without a call the key is left alone.
- F8 (via the wake listener, S:2791): toggles the perf overlay on EVERY keydown with `key === 'F8'` —
  auto-repeat included and NOT subject to `blocked()` (so also while typing or with modifiers). Holding F8
  flickers it. Every keydown anywhere is also a `wake(true)`.
- Quirk: `held` is updated only by non-blocked key downs, but removed by any key up; keys held while a text
  field has focus are never added. Preserve.

### 3.10 Camera maths (SCENE-26, 41, 42, 43)

World to screen (DC `worldToScreen`): `sx = width/2 + (wx - centreX) * zoom`, `sy = height/2 + (wy - centreY) * zoom`
where `centre` is the camera's midpoint and `width/height` the canvas size in CSS px. Every overlay uses
this one function (S:4219 builds the camera record).

- Wheel (S:2142): `baseZoom = clamp(baseZoom * (dy > 0 ? 0.9 : 1.1), minZoom(), 14)`; `applyZoom()`;
  if the camera zoom actually changed (exact `!==`), shift the scroll so the world point under the pointer
  stays put: `scroll += (p - camOrigin - half) * (1/before - 1/after)` per axis (`half = camera size / 2`).
  One step per wheel EVENT, whatever its magnitude (a smooth-scrolling touchpad fires many). Quirk: `dy`
  of exactly 0 (a horizontal-only scroll) takes the `1.1` branch and zooms IN. Preserve or record the
  deviation. While driving, the wheel still changes `baseZoom`; the speed factor is applied on top.
- `applyZoom` (S:2096): `want = clamp(baseZoom * driveZoom, minZoom(), 14)`; if `|zoom - want| < 1e-4` do
  nothing; else set zoom and re-apply bounds. This is the ONLY writer of the camera zoom.
- `fitCamera` (S:2054) on every layout: store map pixel size; ONLY on the first layout set `baseZoom = 1.5`,
  zoom 1.5 and centre on the map; always re-apply bounds. A live re-push does not move the camera.
  (SCENE-18) The camera clears to `#171514`; before the first layout the camera has no bounds and
  `minZoom()` is 1.
- `applyCameraBounds` (S:2110, DC `cameraBounds`): `viewW = canvasW/zoom`, `viewH = canvasH/zoom`;
  `overscrollX = (!driving && viewW >= officeW) ? 0 : viewW/2` (same for Y);
  `width = max(officeW + 2*overscrollX, viewW)`, `height` likewise;
  rect = `{x: officeW/2 - width/2, y: officeH/2 - height/2, width, height}`. When the bounds rect is
  smaller than the viewport, the camera centres the content (Phaser behaviour: native must reproduce:
  clamp scroll into the bounds, and when bounds < view, pin the centre to the bounds' centre). Re-applied on
  zoom change, window resize, and when `drivingNow` flips (S:2589).
- Follow camera (S:2594): when `cameraFollowEnabled` (setting `cameraFollow`, default true): target =
  `drivePose() ?? playerPosition(myPlayerId)`; if detached, re-engage when the target moved more than 0.5 px
  on either axis from `cameraDetachAt` (or `cameraDetachAt` is null); if not detached, `centerOn(target)`
  every update. The target is the INTERPOLATED position (`x ?? tx`). Runs before the idle gate, every frame
  `update` runs. With follow off, nothing re-centres and the pan stays where the user left it.
- Detach quirk: a drag records `cameraDetachAt = playerPosition(myPlayerId)` (the CHARACTER's interpolated
  position) even while driving, but the re-engage test compares against `drivePose()` (look-ahead point).
  While driving the two differ by more than 0.5 px, so the follow re-engages on the next frame: a driver
  cannot pan away. Also, the character's interpolated position keeps converging after a walk stops, so a
  drag right after walking re-engages as soon as it moves 0.5 px more. Reproduce (fixture 2).
- Turning the "Camera follows you" setting on clears `cameraFollowDetached`/`cameraDetachAt` so it recentres
  immediately.
- Drag pan writes the camera scroll directly (`scroll -= delta/zoom`) and relies on the camera clamping to
  its bounds at render time (Phaser `useBounds`); native must clamp the same way after every scroll write.
- Drive camera (S:4265): `driveSpeed = hypot(kart.vx, kart.vy)` (server velocity, px/s) or 0;
  `driveZoom = easeTowards(driveZoom, kart ? speedZoom(speed, 320) : 1, dt, 2)` with
  `easeTowards(from,to,dt,rate,eps=0.002): k = min(1, max(0,dt)*rate); next = from+(to-from)*k; |next-to|<eps ? to : next`;
  `speedZoom = 1 - 0.25 * clamp01(speed/320)`. `drivePose()` = kart interpolated position plus
  `(cos h, sin h) * clamp01(speed/320) * 3.5 * 16` using `drawHeading ?? heading`. `dt` here is the raw
  delta/1000 (NOT clamped to 0.1).
- The map never rotates: it stays north-up and the kart sprite turns inside it.

### 3.11 Interpolation, exact (SCENE-30, 31, 38, 61)

- Characters and pets: `k = 1 - exp(-18 * min(delta/1000, 0.1))`; `x += (tx - x) * k`, same for y. Initial
  `x = tx` at add. No extrapolation. Applied only on non-idle frames (see 4.2).
- Karts, every frame, BEFORE the camera (S:2585): `k = 1 - exp(-30 * min(delta/1000, 0.1))`.
  `age = clamp(now - snapAt, 0, 50 ms)/1000`; `want = (tx + vx*age, ty + vy*age)`; `x += (want.x - x) * k`.
  Heading: `d = heading - drawHeading`, wrapped into `(-pi, pi]` by repeated +-2pi, `drawHeading += d * k`.
  `now` is the frame timestamp (same clock as `snapAt = performance.now()` at patch time): native must use
  one monotonic clock for both. `snapAt` is stamped on EVERY kart patch, even if values repeat.
- Matrix effect timer (S:2671): while `matrixEffect` is non-null, `matrixEffectTimer += delta/1000` per frame
  (unclamped). On a patch: if the effect is non-null AND differs from the previous effect, reseed the timer
  from the synced `matrixEffectTimer`; if the effect is null, timer = 0; same effect continuing keeps the
  local timer. (Warp = despawn then spawn within one tick; the "differs" test is what makes the arrival
  sweep play.)
- Character frame clock (S:2675-2694): `pose = ch.pose ?? 'idle'`. If it differs from `animPose`: set
  `animPose`, `frame = 0`, `animTimer = 0`. Else `durMs = poseFrameMs(pose,'character')`; if `durMs > 0`:
  `animTimer += delta` (UNCLAMPED ms); `len = posePlaybackLength(skinSpec, pose, sheetColumns)`;
  `while animTimer >= durMs: animTimer -= durMs; frame = (frame+1) % len`. `poseFrameMs` is the shared
  cadence table (`office/poseCadence.ts`); 0 = static pose. The frame clock is cosmetic (invariant 2).
  Pet frames are NOT clocked here: `frame` comes from the server (S:1484).

### 3.12 Tooltip (SCENE-33, 34, S:5833)

- `id = hoveredId ?? selectedId`. Hidden if no character.
- Position: anchor = world `(x, y + sit - tipOff)` where `sit = 6 if state === TYPE else 0`,
  `tipOff = 32 * spriteHeight/32`; placed with `translate(-50%,-100%)` (bottom-centre on the anchor),
  rounded to integer px.
- Text: `act = null` for HUMAN; else `'Needs approval'` if `bubbleType === 'permission'`, else
  `activity || (isActive ? 'Working…' : isSubagent ? 'Subtask' : 'Idle')`.
  `name = characterLabel(ch) || (HUMAN ? 'Player' : 'agent <id>')`.
  `characterLabel`: HUMAN -> `folderName || agentName || ''`; RACER -> `folderName || ''`; otherwise
  `owner = folderName || agentName || ''` then `"<owner>-Agent"` or `''`.
- Dot: `#ffcc00` if permission bubble, else `#4caf3f` if `isActive`, else none.
- Voice line: if `voiceChannel` non-empty: `"🎧 <channel>"` under the name (title `In Mumble - <channel>`).
- Work glyph: `WORK_STATUS_ICON[workStatus]` (`working` green circle, `break` pause, `homeoffice` house, `trip`
  plane, `away` red circle), tooltip text `WORK_STATUS_LABEL` (Working / On a break / Home office /
  Business trip / Off the clock); omitted when status is `''`.
- Fuel bar when `inputTokens + outputTokens > 0`: `ratio = total / 200000`, width `min(ratio*100,100)%`,
  colour by thresholds: `>=0.95` critical, `>=0.8` danger, `>=0.6` warn, else ok.
- All text is HTML-escaped for `& < > "`.
- Style tokens: tooltip row background `#1c1a19`, border `2px solid #0a0908`, radius 0.35rem; act text
  `#f1efec` 1.2rem, name `#adb0b2` 0.9rem, voice `#818586` 0.85rem. (UI chrome follows AGENTS.md tokens;
  the UI spec owns the full list.)

### 3.13 Character hit test (S:2538)

Iterate all characters; box is `x in [cx - w/2, cx + w/2]`, `y in [cy - hitH, cy]` where
`cx,cy` = interpolated position with `cy += 6` when `state === TYPE`, `(w,h)` = skin frame size,
`hitH = 24 * h / 32`. Among hits the one with the greatest `cy` (front-most) wins; a tie keeps the first
(strict `>`). Origin is bottom-centre. Pets are not hit-testable.

### 3.14 Kart hit test and prompt (SCENE-39, 40)

`kartHitTest(wx,wy)` (S:2513): candidates are karts with `driverId == 0` AND `ownerId == myPlayerId`
(only the viewer's own car). Rotate the pointer into kart space by `a = -(drawHeading ?? heading)`:
`lx = dx cos a - dy sin a`, `ly = dx sin a + dy cos a`; hit if `|lx| <= art.w/2` and `|ly| <= art.h/2`
where `art = vehicleArt(kart.art)` (shared `kartArt`; 40x32 per the source comment). Nearest by distance
to the kart centre wins (strict `<`, so on a tie the first in map iteration order wins). Positions are the
interpolated `x ?? tx`. Only consulted for the LEFT button, after the character hit test.

`updateKartPrompt` (S:2537): runs every `update` BEFORE the idle gate. Not while driving, needs my
character. Target = nearest free kart (`driverId == 0`, ANY owner) within `16 * 5 = 80` px (inclusive) of
my interpolated position. Label text `E — get in` (em dash) anchored at `(kart.x, kart.y - 16)`, bottom-centre.
Hidden when no target. Comparison is `d <= best` with `best` shrinking to `d`, so on a distance tie the LAST
kart in iteration order wins (opposite tie rule to the hit test). Note the asymmetry the source has: the
prompt offers ANY free kart, but the double-click hit test only accepts the viewer's OWN kart; what E does
is the server's decision. Style: `0.8rem`, text `#f1efec` on `#1c1a19`, border `2px solid #0a0908`, radius
0.35rem, padding 0.1rem 0.35rem, non-interactive, rounded to integer px. One element, created lazily, never
removed (only hidden).

### 3.15 Bubbles (SCENE-36, S:5743-5800)

- Key: `c:<id>` for a character, `f:<col>,<row>` for furniture. One bubble per key; a new line replaces
  the old text and restarts the timer.
- Text truncated: if length > 120, first 119 chars + `…`.
- Lifetime: `min(12000, max(5000, 2500 + len * 55))` ms, with `len` the untruncated string length. Clock is
  a monotonic ms clock.
- Anchor point (world): character -> `(x, y + sit - 32*h/32)`, `sit` as above; furniture -> find the first
  placement with exactly that anchor `col,row`; `(x = (col + footprintW/2) * 16, y = row*16 - 2)`. Missing
  character or furniture, or expiry -> bubble removed at the next overlay pass. A bubble for unknown
  furniture is dropped; the chat line stays.
- Style: `max-width 14rem`, bg `#f7f5f2`, text `#181614`, radius 0.5rem, padding 0.3rem 0.55rem, text
  centred, wraps with `pre-wrap`, tail/anchor at bottom-centre (`translate(-50%,-100%)`).
- Furniture say validation: `col,row` must be numbers and `text` a non-empty string; chat attribution
  `from.trim().slice(0,32)` or `'Talking object'`; the chat line is marked ambient (does not raise unread).

### 3.16 Name labels (SCENE-35, S:5576)

Only `controller === HUMAN` AND setting `alwaysShowLabels`; text `characterLabel`; skipped if empty.
Anchor `(x, y + sit - 20*h/32)`, bottom-centre; style `0.9rem`, `#efeeea`, black text shadow. Labels of
characters no longer eligible are removed; removal on `onRemove` too. Toggling the setting rebuilds now.
Agents never get a permanent label (hover names them).

### 3.17 Race model (SCENE-50, S:1399)

Returns null when `race` is absent, or `phase === idle` AND I have no kart AND `gridSlots <= 0`.
Otherwise fields (names = HUD model): `phase = RACE_PHASES[race.phase] ?? idle`; `timerMs`; `laps`;
`sprint`; `setup{laps,bots,countdownSec,difficulty = RACE_DIFFICULTIES[setupDifficulty ?? 1] ?? 'medium'}`;
`gridSlots`; `humansInKarts` = karts with `driverId != 0` whose driver character's controller is not RACER
(a driver whose character has not arrived counts as human);
`here = (myPlayerId !== null)`; `sound = soundOn`; `kartSpec = myKartSpec`; `gadgets = race.setupGadgets`
(bitmask: item kind k sets bit `k-1`); `entries`; `finalLap`; `record*`; `own` (my kart or null:
`lap, progress(= kart.progress/100), place, lastLapMs, bestLapMs, wrongWay, item, shieldSec, rescued`);
`drivers` = every kart with `driverId != 0`: `name = characterLabel(driver character) || 'driver'`,
`place, lap, finishedMs = totalMs, bestLapMs, progress = kart.progress, me = (driverId === myPlayerId),
bot = (driver controller === RACER)`.
Lamps: `secs = ceil((timerMs - 700)/1000)`; if phase is `countdown`: `lit = secs <= 0 ? 3 : max(0, 3 - secs + 1)`,
`go = secs <= 0`; otherwise `lit = 0, go = false`.
`myKart()` = the kart whose `driverId` equals my player id, read from live state every call.

### 3.18 Race HUD behaviour (SCENE-51, RH)

Pure function of the model; only changed parts are rewritten (a native immediate-mode UI can redraw each
frame but must produce the same content).

- Lights (phase `countdown` only): three lamps; `go` -> all three green; else lamps `< lit` red; others dark.
  Position: centred, 13 % from the top.
- Banner (one line, centred, top = 13 % + 3.4rem), first match wins: `own.rescued` -> `↻ BACK ON TRACK`
  (warn colour `#e7da00`); `phase idle` -> `⟲ WRONG WAY` (bad `#e2585a`) if `own.wrongWay`, else none;
  `own.wrongWay` -> same wrong-way text; `countdown` -> `GO!` (warn) if `go`, else `Sprint` if sprint, else
  `<laps> laps`; `racing && finalLap` -> `🏁 FINAL STRETCH` if sprint else `🏁 FINAL LAP` (warn).
- Standings panel (right side, top 4.2rem): hidden if `phase === done` or (`idle` and no own).
  `idle` with own: "Practice" panel: first line `Practice` (sprint) or `Practice · lap <own.lap+1>` plus clock
  `raceTime(own.lastLapMs)`; second line `best <raceTime(own.bestLapMs)>`; third line `record <time>` plus
  ` · <by>` only when `recordLapBy` is non-empty, or `no record yet — /race to set one` when `recordLapMs` is 0.
  (The same conditional ` · <by>` applies to the race-mode record line; the result footer uses ` — <by>`
  likewise only when non-empty.)
  Otherwise: with own: `P<place or –>/<entries>`, lap text, clock `raceTime(timerMs)`, times line
  `last <t> · best <t>`; without own: lap text and clock only. Lap text: sprint+own `Stage <round(clamp01(own.progress)*100)>%`;
  non-sprint+own `Lap <min(own.lap+1, laps)>/<laps>`; no own: `Sprint` or `<laps> laps`. Then the record line,
  a rule and one row per driver ordered by `place || 99` ascending: place or `–`, name, gap. Own row
  highlighted, finished rows dimmed.
  Gap (`gap()`): finished -> `raceTime(finishedMs)`; leader (or no leader) -> `you` if me else empty;
  `behind = leader.progress - d.progress`; `>= 1` -> `+<floor> lap(s)` (plural when floor > 1); else
  `lapMs = d.bestLapMs || leader.bestLapMs || recordLapMs`; 0 -> empty; else `+<(behind*lapMs/1000).toFixed(1)>s`.
- `raceTime(ms)` = shared `raceClock`: `!ms or ms <= 0` -> `—`; else `m:ss.cc` with `m = floor(total/60000)`,
  `s` zero-padded to 2, `cc = floor((total % 1000)/10)` zero-padded to 2, `total = round(ms)`.
- Item slot (left, top 4.2rem): shown when I have an item or shield. Shield shown first: glyph `🛡`, name `<ceil(shieldSec)>s`;
  else the item's glyph and label with `SPACE` hint (`kartItem(own.item)`: shared `race/items.ts`).
- Result board (phase `done`): centred, top 18 %: `Result — <laps> laps`; rows by place: `<place>.` or `—`,
  name, `raceTime(finishedMs)` or `lap <min(lap+1,laps)>`, best lap, points `+<n>` when `!bot` and
  `pointsFor(place) > 0` (shared `race/championship.ts`); footer `Track record <t> — <by>` plus
  ` · race <t> — <by>` when a race record exists.
- Setup panel (bottom-centre; only when `here`, `gridSlots > 0`, phase not `done`): when `phase !== idle` shows
  `race under way` + button `Call it off` (stop) + sound toggle; when idle: laps stepper (hidden for sprint:
  shows `one run`), computer-driver stepper, difficulty buttons, lights (3s/5s/10s), gadget toggles, kart
  choice (`KART_SPECS`), `on the grid <drivers>/<gridSlots>` with `drivers = min(gridSlots, humansInKarts + bots)`,
  `Start` (disabled unless `humansInKarts > 0`, else hint `get in a kart (E)`), sound button, collapsible
  key help (rows: W/S throttle+brake, A/D steer, SPACE use item, E get in/out, double-click walk to kart,
  C sit, M mute mic). Stepper bounds: laps `[1,30]`; bots `[0, gridSlots - humansInKarts]`.
- Hidden entirely (`update(null)`) when the model is null.

### 3.19 Race HUD actions (SCENE-52, RH:462-482, S:2726-2738)

`start` -> `raceStart`; `stop` -> `raceStop`; `laps-/+` -> `raceSetup {laps: current -/+ 1}`; `bots-/+` ->
`raceSetup {bots: current -/+ 1}`; `diff:<d>` -> `raceSetup {difficulty: d}`; `count:<n>` ->
`raceSetup {countdownSec: n}`; `kart:<id>` -> `setKartSpec {spec: id}`; `gadget:<kind>` -> toggle the kind in
the current list and send `raceSetup {gadgets: [kinds...]}` (the model's bitmask converted to a list).
`sound` is `__sound`: NEVER sent as a race message; it flips `soundOn`, `setSoundEnabled`, silences race
audio now, and sends `setSoundEnabled {enabled}`. For `setKartSpec` the scene also mirrors the choice
locally if the id is in `KART_SPECS` (no patch returns it). The client sends values unclamped; the
server clamps (the HUD only disables the buttons at the bounds).

### 3.20 Race and chime sound, exact (SCENE-53, 65; RS, SN)

Sound is synthesis, no files. Native must synthesise the same tones.

- Gate: `soundEnabled` (setting) and master `alertVolume` in `[0,1]` (`setAlertVolume` clamps). A context
  that cannot be created means silence, never an error. `currentVolume() = soundEnabled ? alertVolume : 0`.
- Chimes (`note(freq,start,dur,vol,type='sine')`): peak = `vol * alertVolume`; if `<= 0` no sound; gain
  starts at peak then ramps exponentially to 0.001 over `dur`; oscillator stops at `start + dur`.
  Done chime: 659.25 Hz at t=0 and 1318.51 Hz at t=0.1, each 0.18 s at 0.14. Permission chime: 880 Hz at t=0
  and 659.25 Hz at t=0.12, each 0.15 s at 0.12.
- When chimes fire (S:4640, `checkSounds`, on each character change): only for "my" agents:
  `mine = (viewerUsername === '' || folderName === viewerUsername)`; done chime when `bubble` changes to
  `'waiting'` from something else; permission chime when it changes to `'permission'`. Previous bubble per
  character is stored at add and on every change, and deleted on remove.
- `playNotes(notes[])`: same gate and volume (used by conference reactions).
- Engine (`EngineSound`, RS): sawtooth at `IDLE_HZ=58` plus a square one octave down (`hz/2`) at half gain,
  summed into a gain that starts at 0; plus looping 1 s white noise (uniform `[-1,1)`) through a band-pass
  (1400 Hz, Q 0.8) into a skid gain that starts at 0. `update(speed, top, sliding)` each frame:
  `rev = clamp01(speed / max(1, top))`; `hz = 58 + (190 - 58) * rev`; linear ramps over 60 ms to
  `hz` and `hz/2`; engine gain ramps to `0.05 * volume * (0.45 + 0.55 * rev)` over 60 ms; skid gain ramps to
  `sliding ? 0.05 * volume : 0` over 50 ms. `stop()` stops and disconnects every node; safe when not running.
- One-shots (`blip`, square wave unless noted; peak `vol * volume`; exponential decay to 0.001):
  `lightsBeep(false)` 523.25 Hz, 0.16 s, 0.12; `lightsBeep(true)` 1046.5 Hz, 0.5 s, 0.16;
  `finishChime(true)`: 659.25 @0 (0.14 s, 0.14), 830.61 @0.13 (0.14 s, 0.14), 987.77 @0.26 (0.30 s, 0.16);
  `finishChime(false)`: 587.33 Hz, 0.22 s, 0.11. `recordChime`: triangle 880 @0 (0.10 s, 0.12) then 1318.51 @0.10
  (0.22 s, 0.13) (defined here; its call site is not in this file).
- Scene driver (`updateRaceSound`, S:1368), every frame, even idle (called from `updateRaceOverlay`):
  silence and reset if I have no kart, or no model, or sound is off. Else create/start the engine once;
  `speed = hypot(tx - prevTx, ty - prevTy) * 20` (previous SYNCED target position; the 20 is the patch rate)
  and `moved = hypot(x - tx, y - ty)`; `engine.update(max(speed, moved*20), 320, mine.sliding)`;
  `soundPrev = (tx,ty)`. Lamp beep when `phase === countdown` and `lit` changed: `lastLit = lit`, beep only if
  `lit > 0`, with `go` selecting the high note; `lastLit = -1` outside countdown. Finish chime on the edge
  `mine.finished` false->true: winner fanfare iff `mine.place === 1`.
- `silenceRace()` (stop engine, drop it, `lastLit = -1`, `lastFinished = false`) must run on: socket leave,
  tab hidden, sound toggled off from the race-HUD speaker, no kart. Reason: a continuous tone has no natural
  end and the render loop that would stop it is exactly what sleeps in those cases.
- Gaps the source leaves, to reproduce or record deliberately:
  - `silenceRace()` does NOT reset `soundPrev`. After getting out and in again (possibly far away), the first
    frame's `speed` is the distance since the last driven frame times 20: one ramp target spike (60 ms ramp).
  - The SETTINGS sound checkbox and `settingsLoaded` only flip the flag; the engine is stopped by the next
    frame that runs `updateRaceSound`. The checkbox press itself wakes the loop, so in practice it is the
    next frame.
  - A driver sitting still in a kart outside a race (`phase` 0, kart not moving) lets the loop sleep after
    the idle grace; the engine keeps sounding at its last ramp target (idle note, gain `0.05*vol*0.45`)
    until something wakes the loop. Volume changes made meanwhile do not reach it (they are read in
    `update`). Native may keep the tone running while not redrawing; the audio thread must not depend on
    the frame loop to stay correct, but `stop()` must still be reached on every exit path above.
  - `speed` is per FRAME: on frames where no patch arrived `tx` has not moved and `speed` is 0, so the value
    fed to `update` is `max(0, moved*20)` there — the interpolation lag stands in for speed between patches.
    At a different frame rate the engine pitch trace differs; record fixture 8 at 60 fps.
- `audioContext()` returns null while sound is off, so `EngineSound.start()` silently does nothing and
  `running` stays false; `blip` likewise. Chimes go through `ensure()` (awaits a resume) and are async.
- Chime ownership quirk: `mine` compares `viewerUsername` (the DISPLAY name for a logged-in viewer) with the
  agent's `folderName` (the owner's LOGIN id). For an account whose display name differs from its login id
  no chime ever plays except in the `viewerUsername === ''` case. This is the same mistake AGENTS.md
  describes for `warpStyle`; native should reproduce it only if parity is demanded, and record the choice
  in `native/docs/OPEN.md` either way.
- `unlockAudio()` on the first pointerdown or keydown anywhere (browser autoplay policy; native: no-op
  but keep the call point if the audio backend needs a user-activation).

### 3.21 Loading phase, exact (SCENE-01, S:744)

1. Overlay "Loading the world…" with 5 expected steps, status `fetching art`. Steps advance as:
   `furniture atlas` (when the atlas fetch settles), `catalog`, `map`, `characters` (each when its wait
   resolves, in arrival order, status `waiting for the world` meanwhile), `tilesets`; on a non-timeout run
   `expect()` adds a sixth step (`fetching the art this map uses`) that advances with `<n> image(s)` or
   `nothing left to fetch`. The bar rescales rather than reaching 100 % early.
2. Start in parallel: furniture atlas fetch, effect sheets (`loadEffectSheets`), vehicle sheets
   (`loadVehicleSheets`).
3. Wait `Promise.race([ all of {catalogArrived, layoutArrived, skinsArrived}, 15 s deadline ])`.
   `catalogArrived` resolves on `furnitureAssetsLoaded`; `layoutArrived` on the first layout; `skinsArrived`
   after `characterSpritesLoaded` has been APPLIED (async art fetch).
4. Register atlas (if it loaded); await effects and vehicles; `loadSheetsFor(layout)` = fetch tilesets named in
   `layout.floorSets` and `layout.wallSets` not already loaded (`loadedSheets`).
5. If the wait did NOT time out: collect ids = every placement id, its ON-state id when it differs
   (`resolveOnState(f, entryFor(f))`), and every decal id; prefetch those ref images; `failed` count warns.
   On timeout: warn and skip.
6. Any exception anywhere in 2-5 is caught and logged (`[loading] failed, showing the world as it is`);
   step 7 still runs. A timeout still registers the atlas, awaits effects/vehicles and loads the tilesets
   of whatever layout is present (possibly the empty default).
7. Always (finally): build statics once, mark furniture dirty, finish overlay, clear `loading`, wake.
- While `loading !== null`: `update()` returns immediately (no draw); `furnitureAssetsLoaded` does not
  rebuild statics; `onLayout` does not rebuild statics.
- After loading: a later layout re-fetches missing tilesets then rebuilds statics; a catalog message with a
  decal-bearing map rebuilds statics; a late ref image triggers a coalesced (50 ms) static rebuild and
  furniture refresh.

### 3.22 Disconnect / kick / join failure (SCENE-06, 07, S:1052-1093, 5157-5237)

- Join failure: auth error -> desktop: status `session expired — signing in…` then re-auth flow; browser:
  redirect to login. Forbidden (private zone): if the requested zone is not the default, store the default
  as last zone, set it in the URL, reload; if it already is the default, status `this zone is private` and an
  alert dialog. Any other error: status `connection failed: <message>`. Native: same three branches
  (re-authenticate; fall back to default zone; show error).
- `onLeave(code)`: always `silenceRace()` first. `code === 4100` -> `leavingIntentionally = true`, show the
  Kicked overlay (`Kicked` / `An admin kicked you out of the world. Reload to rejoin.` + Reload button), no
  reconnect. Else if not leaving intentionally and `code !== 1000` -> `handleDisconnect`.
  A close with code 1000 that we did not initiate shows NOTHING and does not reconnect: the world freezes
  on its last state (source behaviour; native should keep it, and may note it in OPEN.md).
- Both overlays cover the GAME COLUMN only (not the docked Matrix/Mumble windows) and add the root class
  `pa-curtain`, which keeps the top bar and its menus usable above them (z-index 200). The kick card is a
  `.pa-panel` titled `Kicked` with a primary `Reload` button that gets focus and disables itself on click.
  The reconnect overlay background is `rgba(10,12,18,.82)`, the kick overlay `rgba(10,12,18,.9)`; if the
  kick arrives while the reconnect overlay exists it is reused.
- `goToZone(zone)`: ignore non-slug ids; `leavingIntentionally = true`; store `pa-last-zone`; set the one-shot
  `pa-arrive = zone`; rewrite the URL's `zone` query; reload the app. Used by the zone menu (`Go`), the
  zones panel, `zoneTransition`, and `zoneInviteAccepted`.
- `handleDisconnect`: once; overlay `Connection lost — reconnecting…` over the game column; after 1500 ms
  poll `isServerUp()` every 2000 ms; when up, reload the whole app (rejoins at the stored zone, no arrive flag).
- Each zone is a separate room, so on connect re-send `workStatus` and `voiceChannel` if non-empty.

### 3.23 Portal picker (SCENE-09, S:5099)

On `portalOptions` with a non-empty list: replace any existing picker; remember my avatar's tile
(`floor(tx/16), floor(ty/16)` of the SYNCED target) as `portalPickerTile`; title `🚪 Travel to…`; one
button per `{id,label}` -> `portalGo {zone: id}` and close; `Cancel` closes. Every update: if my avatar's
synced tile differs from the remembered one, remove the picker and clear the tile. `portalPickerTile`
being set keeps the loop busy (never sleeps with the picker open).
`zoneTransition {zone}`: `goToZone` only if the zone is slug-shaped.

### 3.24 Televisions (SCENE-14, S:1198, 1229)

`tvScreens` map entries copy to `{src: String, frameW: Number||1, frameH: Number||1, delays: Number[]}` keyed
by the map key; any add/change/remove sets `tvDirty` and wakes the loop. Targets are rebuilt when
`tvDirty` or the furniture was rebuilt: for each placement with effective action `tvScreen`, no angle (turned
sets show nothing), take `action.screen` rect (optional); flip the rect inside the ART size when
`flippedHorizontally`/`flippedVertically` (`x = artW - x - w`, `y = artH - y - h`); anchor `(col*16, row*16)`;
rect via shared `tvScreenWorldRect(anchor, entryW, entryH, artW, artH, rect)`; depth = the furniture
instance's `zY` matching (x, y, spriteId) else `y + entry.height`; key `"col,row"`. Pictures are fetched
with the authenticated client HTTP helper (`serverFetch`) at the synced `src` URL; a GIF frame clock is
local (render spec). Arrival message `tvScreenReady {ticket, showing}` opens the upload dialog (UI spec).
Furniture ON/OFF: `furnitureOn` add/change/remove marks the furniture dirty; rebuild uses the set of uids.

### 3.25 Meeting areas and conferences (SCENE-29 subset)

Two models; both share one call window.
- Conference (monitor, `meetingRoom` click action): click -> if already in that call: send
  `meetingRoomLeave {col,row}` and tear down; else confirm "Join the conference “<label>”?" (label via
  `conferenceLabel(name, col, row)`), leave any current call (conference leave message; meeting area local
  teardown), set `pendingConference = anchor`, send `actionApproach {col,row}`. When `meetingRoomMembers`
  (source != 'tile') for that key lists my id and `pendingConference` matches: `myConference = pending`,
  send `meetingRoomToken {col,row,source:'furniture'}`. If I was in the call and am no longer a member:
  tear down.
- Meeting area (a `meetingRoom` TILE action): purely reactive. On `meetingRoomMembers` with `source === 'tile'`
  and my id listed and I was not already recorded in that area: join video: leave any conference first; send
  `meetingRoomToken {col,row,source:'tile'}`; show the ambient popup titled with the tile's
  `meetingRoomName` (from `layout.tileActions[row*cols+col]`). Leaving the tile (not in the list): clear
  membership; if my call was that area, tear down. A token with `error === 'not-configured'` or a missing
  `url`/`token` shows `Video not configured on the server.`; tokens for a non-matching area are ignored.
  Screen share starting auto-expands to the full window. Mumble voice is suspended while in either call
  (suspend/resume reasons `conference` and `meetingArea`, independent of each other).
- Same-named areas share one call. While I am a member, every member whose `col,row` (their own area
  anchor) differs from mine is listed by name as "elsewhere" in the ambient popup (`setElsewhere`), so the
  viewer knows some voices are not in the room they see. Members without `col` are not listed.
- Hanging up a meeting-area call (popup or full window `leave`) sends NOTHING: it is a local teardown.
  Membership (`myMeetingAreaKey`) stays, so the call is not rejoined until the viewer walks out of the area
  and back in. A later roster broadcast for the same key does not rejoin either.
- Expand / minimise moves the SAME call between the ambient popup and the full window (no reconnect); the
  full window's title is the area's `meetingRoomName` or `Meeting area`.
- Conference with an unconfigured server: the full window opens with state `{connected:false, camOn:true,
  micOn:true, screenOn:false, error:'Video not configured on the server.'}`.
- Joining a conference opens a confirm dialog first; walking off before arriving does not cancel the
  pending join locally (only the sends listed in 4.4 clear `pendingConference`; keyboard walking does not).
- Media (LiveKit) is not specified here.

### 3.26 Click-action arrivals (SCENE-29)

`actionReady {kind,col,row,url}`: `arcade` -> open the arcade overlay for cabinet `"col,row"` in the current
zone (disables the world keyboard until it closes); `timeClock` -> open the time panel; `meetingManager` ->
send `meetingRoomList` (remember the kiosk for the create-dialog); `iframe` -> open the URL (docked, or
floating when the `iframeOverlay` setting is on). `petScores`, `raceRecords` and `tvScreen` arrivals do not
use `actionReady`: the server answers with `petScores` / `raceRecords`+`raceSeason` / `tvScreenReady`
messages (see 3.3). `meetingRoom` arrivals come through membership, not this message. Unknown kinds are
ignored.

Arcade detail (SCENE-72, S:1715, S:1996-2027): opening is refused while the arcade is already open; the
world keyboard is disabled until the arcade's `onClose`, and `blocked()` is true while it is open, so walk
keys, E/C/M/Space do nothing and chat cannot take focus. Saves: `load(game)` first resolves any older
pending load for the same game with `null`, registers a resolver, starts an 8000 ms timer that resolves
`null`, and sends `arcadeSaveGet {game}`; `arcadeSaveData {game, data}` resolves the registered resolver
(binary -> bytes, null -> null) and clears the timer; a late answer for a superseded load is ignored.
`save` sends `arcadeSavePut {game, data}` without waiting; `reset` sends `arcadeSaveReset {game}`.

Time clock: opening it is `setMenu('time')`, a panel beside the world; it borrows no input.
TimeTracking status changes from the desktop app send `workStatus {status}` (`''` when not configured).

### 3.27 Help panel key list (SCENE-23..25, 42, S:3339)

Documented user-facing bindings: WASD/arrows move or drive; left-click floor walk (double-click); left-click
chair/bench sit; C sit/stand; E get in/out of a car; click avatar select; mouse wheel zoom; drag empty
space pan; F8 perf overlay; M mute mic; Enter focuses chat, Esc leaves the field, Up/Down browse sent
messages, Tab completes a /command, `/help` lists commands (chat panel); `/race [easy|medium|hard]` and
`/race stop` (server commands). Not listed in the help although bound: right-click warp, double-click a kart,
Space use item. (The help text says "Left-click floor: Walk there", the code requires a DOUBLE click; the
code is normative.)

### 3.28 Client-side slash commands (SCENE-46, S:5645-5678)

The chat panel offers every typed command to the scene first; when the scene returns true nothing is sent.
- `/admin-site`: non-admin -> system line `/admin-site is for admins only.`; admin -> open the admin overlay
  in place (the world, its calls and Mumble stay connected).
- `/reload`: system line `Reloading…`, then the shell's reload (never a bare page reload).
- `/matrix [@user:server]`: before `viewerIdentity` -> `Still connecting — try again in a moment.`; an
  argument not matching `^@[^:\s]+:[^:\s]+$` (after trim) -> `Usage: /matrix [@user:server]`; else load and
  open the Matrix window, and open a DM with the argument if one was given.
- Anything else -> `command {name, args}` to the server.

### 3.29 Timing and scuffle boards (SCENE-54, SCENE-73, S:3837-3984)

- `raceRecords` is stored; the next `raceSeason` opens ONE dialog and consumes it (a season without
  preceding records shows the empty records block). Title `Timing — <label ?? zone ?? ''>`, no buttons.
- Records block: heading `Track records` (`#e7da00`); empty -> `Nobody has set a time here yet. Get in a car
  and run /race.` (`#818586`); else per row a heading `<laps> laps` and two lines `Best lap` / `Best race`
  with `raceTime(ms)` and the holder (dim, right-aligned).
- Then two standings blocks: `On this track — <label ?? zone>` from `rows` (empty: `No points here yet.
  Finish a race to score.`) and `Championship — every track` from `championship` (empty: `No points anywhere
  yet.`). Row: `<i+1>.`, name, `<starts> start(s) · <wins> win(s)` plus ` · <tracks> track(s)` in the
  championship block when `tracks > 0` (singular when exactly 1), points right-aligned in `#e7da00`.
  Rows are shown in the order received (the server sorts).
- Scuffle board: as in 3.3.

### 3.30 Status line (SCENE-66)

One status string beside the menu (`#status`, ellipsised at 16rem). Texts, verbatim: `connected`;
`connected · <server version>`; `session expired — signing in…` (desktop); `session expired — redirecting
to login…` (browser); `that zone is private — returning to the default zone…`; `this zone is private` (plus
alert `This zone is private — ask its owner to add you to the access list or invite you in.`);
`connection failed: <message>`; `Click a floor tile to set where players arrive in this zone.` (arming the
arrival pick); `Arrival point set to (<col>, <row>).`; `A zone name can’t be empty.`.

---------------------------------------------------------------------------------------------------

## 4. State machines and ordering rules

### 4.1 Frame update order (SCENE-60, S:2563)

Per rendered frame, when a room exists and `loading === null`:
1. `interpolateKarts` (always, even idle).
2. If `drivingNow` changed since last frame: re-apply camera bounds.
3. `updateDriveCamera(dt)` (measure speed, ease `driveZoom`, `applyZoom`).
4. Follow camera (3.10).
5. Portal picker auto-close check.
6. Furniture rebuild if dirty AND catalog non-empty (clear the flag only if the rebuild ran).
7. TV targets if rebuilt or `tvDirty`.
8. `updateKartPrompt()`.
9. `updateRaceOverlay()` = build race model, lazily create HUD, `hud.update(model)`, `updateRaceSound(model)`.
10. `busy = sceneBusy(now) || furnitureRebuilt || tvChanged`; `idleFrames = busy ? 0 : idleFrames+1`;
    `justStopped = !busy && wasBusy`; `wasBusy = busy`.
11. If `!busy && idleFrames > 6`: if `idleFrames >= 120` sleep the loop; (record perf); RETURN (no
    interpolation, no render sync, no overlays).
12. Otherwise: character interpolation + matrix timers + frame clocks, pet interpolation, renderer sync
    (`view.update()`), TV layer update, then overlays (tooltip, name labels, bubbles) only if `justStopped`
    or `now - lastOverlayAt >= 50` ms.

Steps 1-10 run even on idle frames; only 12 is throttled. Consequence to preserve: smoothing deltas are
not accumulated across skipped frames (each executed frame uses its own clamped `delta`).

Before step 1: `update()` returns at once with no room, and while `loading !== null`. The perf timer `t0` is
taken after those two checks, and `recordPerf` runs on both the idle-return and the normal path.

Two facts about the TS loop that a native loop need not copy but must not misread:
- An idle-returned frame (step 11) is still PRESENTED by Phaser (its render pass runs after `update`), so
  the browser keeps drawing at vsync for the ~114 frames between the grace and the sleep. Native should
  not redraw at all on such frames: nothing it would draw changed.
- Grace and sleep are counted in FRAMES, not time: 6 / 120 frames are 0.1 s / 2 s at 60 Hz but 0.04 s /
  0.83 s at 144 Hz. Native may count time instead (record the choice); the observable is "sleeps about
  2 s after the scene stops changing".

### 4.2 Busy / idle / sleep (SCENE-62, S:2748-2830)

`sceneBusy(now)` is true if ANY of:
1. a portal picker is open;
2. any furniture piece is animated (`view.hasAnimatedFurniture()`);
3. a television GIF is animating (`tvLayer.animating()`);
4. the tooltip is visible;
5. any chat/furniture bubble has `until > now`;
6. any character: `|x - tx| > 0.4` or `|y - ty| > 0.4`; or has `matrixEffect`; or has `bubbleType`; or its pose
   cadence `poseFrameMs(pose,'character') > 0`;
7. any pet: `|x - tx| > 0.4` or `|y - ty| > 0.4`;
8. the synced race phase index is not 0;
9. any kart: position gap `> 0.4`, or `|drawHeading - heading| > 0.02`.
Note: items 6's `bubbleType` and pose clause mean a seated typing agent keeps the loop busy; the native
budget (0% when still) requires the same predicate to be honoured and, if natively cheaper, to allow
the same visual result at a lower redraw rate (see 8: this predicate is observable).
Pet animation (`frame`) does NOT make the scene busy; pets only wake the loop through patches.
Item 4 includes a SELECTED character: the tooltip shows `hoveredId ?? selectedId`, so while anyone is
selected the loop never idles (full frame rate for as long as the selection lasts). Native must keep the
visible result (tooltip follows the selected character) but should redraw only when its anchor or content
actually changes; record this as a permitted divergence in budget terms, not in output.
Item 6's `bubbleType` clause likewise holds the loop open for as long as any agent shows a waiting or
permission bubble, which on a busy server is most of the time.
The `wake()` doc comment says a chat bubble arrival is a `userInput` wake; the code calls `wake(false)` for
every `'m'` message (the bubble then keeps the scene busy through item 5). The code is normative.

Sleep/wake:
- `sleepLoop()`: set `loopAsleep`, stop the game loop. Also when the tab/window becomes hidden
  (`visibilitychange` hidden -> `silenceRace()` + sleep).
- `wake(userInput=false)`: if asleep: clear flag, `idleFrames = 0`, resume the loop; else if `userInput`
  reset `idleFrames = 0`. Bulk state patches call `wake(false)` (they wake a sleeping loop but do not hold
  an awake one open; `sceneBusy` decides).
- Wake sources: any `room.onStateChange`; every `'m'` message; television changes; ref-image arrival timer;
  `runLoadingPhase` end; pointer move over the canvas (userInput); window pointerdown, wheel, keydown,
  resize (userInput); window focus; tab becoming visible; settings changes.
- Pointer movement over side panels does not wake the world (listener is on the canvas only).

### 4.3 What waits for what

- Draw waits for loading phase (3.21). A pre-draw layout/catalog message only resolves a promise.
- Furniture rebuild waits for a non-empty catalog; the catalog message sets the dirty flag again so the
  race (schema first, catalog later, or the reverse in Firefox) cannot leave furniture unrendered.
- Race overlay and kart prompt run before the idle gate on purpose: the setup panel is used while nothing
  moves.
- Karts interpolate before the camera follows them (otherwise the camera lags the drawn kart by a frame).
- Camera bounds depend on zoom; zoom depends on drive zoom; bounds are re-applied after each zoom write and
  when driving toggles.
- `viewerIdentity` must be applied before drawing from state only for the protocol check; the check runs
  as soon as the message arrives.
- Sounds: `checkSounds` runs after `applyChar` for the same patch.
- Entity lifecycle: character add -> create render record with `x = tx`, store previous state for chimes;
  character remove -> delete record, previous state, and name label. Pet and kart removes delete the record.

### 4.4 Click state machine

`Idle -> Pressed (pointerdown) -> {Panning if drift > 10 px | Click on release}`. A pan never produces a
click (even after returning to the origin: `moved` stays true until the next press). Click -> arrive-pick
(if armed, left button) -> character select -> (with avatar) kart / action / appliance / seat / walk.
`pendingConference` is cleared by exactly these sends: `kartApproach` (double-click), `actionApproach` for a
non-meeting click action, `playerSitAt`, `playerMove`, `playerWarp`. It is NOT cleared by
`applianceApproach` (S:2292-2294), by keyboard walking (`playerDir`), by `kartBoard`, or by a swallowed
second click; it is SET by a confirmed conference join and cleared by `leaveConferenceLocal` and by the
matching membership arrival.

---------------------------------------------------------------------------------------------------

## 5. Persistent data

| Key / file | Store | Format | Meaning |
|---|---|---|---|
| `pa-last-zone` | localStorage | slug | last zone entered; written on connect, on forbidden-zone fallback, on zone switch, and from `zoneList.current` when the server resolved us elsewhere |
| `pa-arrive` | sessionStorage | slug | one-shot "I entered this zone actively"; consumed on connect |
| `pa-viewer-char` | localStorage | `char_<n>` or numeric legacy (`N` migrates to `char_N`); anything else -> null | pinned skin |
| `pa-viewer-name` | localStorage | string | locally chosen display name (anonymous dev mode only matters) |
| `pa-mb-win`, `pa-mx-win` | local (DockWindow) | (dock spec) | Mumble / Matrix dock window open state and width; reopened at start if it was open |
| Matrix sessions | local | (other specs) | |

Everything else the scene shows persists on the SERVER per account (sound, volume, labels, camera follow,
warp style, helmet, kart spec, iframe overlay) and arrives in `settingsLoaded`. Nothing persists the zoom:
every start is zoom 1.5 (S:213-219). All storage access is wrapped in try/catch and the scene works
without it. Native: per-user config file in the OS config dir with these keys; session storage becomes an
in-memory flag that survives a same-process "reload" (zone switch) but not a restart.

---------------------------------------------------------------------------------------------------

## 6. Edge cases and error handling the current client has

- Unknown synced `dir`: reported once, draws DOWN (3.6).
- Unknown race phase index: reads `idle`; unknown difficulty index: `medium`; unknown pet kind: `dog`.
- Kart driver whose character has not arrived: HUD row named `driver`, not skipped.
- `viewerIdentity` anonymous mode: the chosen name is re-sent to the avatar on spawn and on identity.
- Stale responses: `meetingRoomList` with no remembered kiosk is dropped; a meeting-area token for another
  area is dropped; a conference token for a call the viewer already left is ignored (stale instance guard).
- A hit on a character wins over any floor interaction (selection is single-click), but a character under a
  kart or an action piece still takes the click first.
- A single click on a kart is spent (does nothing); a double-click on anything already acted on is swallowed;
  a double click on a seat does not walk.
- Click on floor while spectating: nothing sent.
- Right-click: no context menu (disabled); the warp is sent whatever the tile is, the server rejects
  non-walkable targets silently.
- Arrival-pick overrides walking; left button only.
- Keys: Ctrl/Meta/Alt chords never trigger hotkeys; key up always releases; blur releases everything.
- Furniture with an unknown catalog entry is skipped by every hit test (`if (!entry) continue`).
- Television with an angle shows nothing; missing `screen` rect uses the shared default placement.
- Chat bubble length bound 120 chars; furniture-say sender bound 32 chars; the server also bounds both.
- Loading deadline: after 15 s the world is shown as it is; sheets still loading arrive later through the
  live repaint path.
- Storage unavailable: defaults (zone `DEFAULT_ZONE`, no pinned skin).
- `window.location.reload()` is not used anywhere: a zone switch, kick-reload and reconnect use the shell's
  reload helper.
- Perf: a thrown frame is counted by the frame guard; the overlay shows ` · N err` only when N > 0.
- A connect error that is neither auth nor forbidden leaves the scene empty with a status string; there is
  no automatic retry at join time (only after an established connection drops).
- A server-closed connection with code 1000 is not treated as a drop (no overlay, no reconnect) (3.22).
- A portal picker opened while my character is not in the map (`me` undefined) records no tile
  (`portalPickerTile = null`), so the auto-close check never runs for it and it does not hold the loop
  busy; it stays until a button or Cancel closes it.
- `meetingRoomList` arriving twice: the second finds no remembered kiosk and is dropped.
- Clicking your own avatar selects it; to act on the tile under yourself, click where the hit box is not.
- Arcade save load: a reply after the 8 s timeout is dropped (the game already got `null`).
- Television fetch failure is the TV layer's concern (render spec); the scene only supplies the fetcher,
  which rejects on a non-2xx status.

---------------------------------------------------------------------------------------------------

## 7. What depended on a browser or Electron API, and what it was doing

| API | Role | Native replacement requirement |
|---|---|---|
| Phaser `input` pointer events | pointer down/up/move/wheel with world coordinates and `leftButtonReleased()`/`rightButtonReleased()` | window events; convert with the camera transform; need button identity on release |
| `MouseEvent.detail` | OS double-click timing | use platform click count if available else the 350 ms/20 px rule |
| `contextmenu` disabled | right-click is a command | do not open a context menu |
| `KeyboardEvent.code`, `.repeat` | layout-independent keys, ignore auto-repeat | scancode/physical key; track pressed state to drop repeats |
| `document.activeElement` tag test | "typing in a text field" blocks hotkeys | the UI toolkit's `wants_keyboard_input()` |
| `window blur` | release held keys | window focus lost event |
| `visibilitychange`, `hidden` | sleep when hidden, silence race | minimised/occluded events; native must reach ~0% CPU hidden |
| Phaser `game.loop.sleep()/wake()` | render-on-demand | event-driven redraw: request redraw only on busy, input, patch; schedule next frame only while busy |
| `performance.now()` | bubble expiry clock and kart snapshot age; same origin as the frame timestamp | one monotonic clock |
| `requestAnimationFrame` cadence | `delta` clamp at 0.1 s | clamp per-frame dt to 0.1 s in smoothing |
| `localStorage`/`sessionStorage`/`URLSearchParams` | zone and prefs | config file, in-memory flag, CLI arg |
| DOM overlays + CSS | tooltip, bubbles, labels, HUD, dialogs positioned in CSS px | draw in the native UI layer at the same screen positions (world-to-screen in 3.10); fonts: 'FS Pixel Sans' |
| `AudioContext` + oscillators/gain ramps/biquad/AudioBufferSource | all sound, shared context, user-gesture unlock | audio backend (e.g. cpal) with the same synthesis graph; ramps are linear for engine/skid, exponential for chimes |
| `Phaser.Math.Clamp`, camera `centerOn`, `setBounds`, `setScroll`, `midPoint` | camera clamp and centring semantics | reimplement with the formulas in 3.10; bounds smaller than view centres |
| `document.getElementById('status')` | status text next to connection | status line in the UI |
| `reloadApp()` / `history.replaceState` | zone switch | restart the session on the new zone, keep arrive flag |
| `serverFetch` | authenticated fetch (bearer on desktop, cookie in browser) | the native client's authenticated HTTP client |
| Colyseus SDK callbacks (`getStateCallbacks`, `onAdd/onChange/onRemove`) | per-entity change events and the schema decode by reflection | Colyseus-compatible decoder; the scene only needs add/change/remove per collection |
| `F8`, `?perf=1` | perf overlay | F8 and a flag/env |
| Electron `desktop` bridge: unread badge, update check, change server | desktop only | tray badge via platform module; same typed bridge behind a trait |

---------------------------------------------------------------------------------------------------

## 8. Parity oracle

### 8.1 Perf overlay (SCENE-64) as an observable

Text, exactly: `<fps> fps · <ms> ms · <chars> chars · <tex> tex/<pages>p/<frames>f · <drawn> cull · <state>` plus
` · <n> err` when frame failures `n > 0`. `fps` = round of actual FPS padded to 3; `ms` = rolling average
of this function's own cost `avg += (cost - avg) * 0.1`, 2 decimals, padded to 5; `chars` = character count
padded to 2; `tex` padded 3, `pages` 2, `frames` 4; `drawn` = `"<drawn>/<total>"` (drawn padded 5) or `  —` when
the total is 0; `state` = `asleep`, `idle` (idleFrames > 6) or `active`, padded to 6. The `ms` cost is
`update()` measured from after the room/loading checks to its return (both the idle-return and the full
path); the overlay text is only rewritten while `update` runs, so a slept loop shows the frozen text of the
frame that put it to sleep (which is how `asleep` is ever visible). Position bottom-centre,
6 px from the bottom, monospace 0.72rem, colour `#8fe` on `rgba(10,12,18,.8)`, non-interactive. Toggled by
F8 or `?perf=1`. Native should expose the same fields (texture counts mapped to its own atlas) so a
checker can parse `state` and `fps`. The element is created on first enable and only hidden on disable.

### 8.2 Fixtures to record from the TypeScript original

Record as JSON, replay in Rust unit tests (headless, no window):

1. **Interpolation traces** (SCENE-61, 38): feed a scripted list of `(delta_ms, tx, ty, vx, vy, heading, now)` into
   the character, pet and kart smoothing code; record `x,y,drawHeading` per frame. Include delta > 100 ms,
   heading crossing +-pi, and a repeated-position patch. Tolerance 1e-9 (same f64 maths).
2. **Camera maths** (SCENE-26, 41, 43): table of inputs -> outputs for `minZoom`, wheel steps with pointer
   positions (before/after scroll), `cameraBounds` (4 cases of driving x view-wider-than-map), `lookAheadPoint`,
   `speedZoom`, `easeTowards` stepping, `worldToScreen`.
3. **Click resolution** (SCENE-21): for a recorded layout (e.g. `uponu` and a track map) plus a recorded
   `furnitureOn` set, a grid of every tile -> `{action|appliance|seat|none}` with the anchor and the kind,
   produced by calling the shared `actionAt/applianceAt/isSeatTile` equivalents. Also the full ordered
   decision table: (pointer events with `doubled` flags, kart under pointer or not, spectator or not) ->
   message sequence.
4. **Key state machine** (SCENE-23..25): scripted key down/up/blur/chord sequences with a flag for
   in-kart and text-focus -> the exact sequence of sent messages with payloads (including de-duplication).
5. **Hit tests** (SCENE-33, 39): grid of world points around characters of different frame sizes and states
   (TYPE vs not) and karts at several headings and art ids.
6. **Tooltip/label/bubble text** (SCENE-34..36): for recorded character records (HUMAN, AGENT, RACER;
   permission bubble; token ratios 0, 0.59, 0.6, 0.8, 0.95, 1.2; every work status; voice channel set) the
   resulting strings, dot colour, fuel width/colour; bubble durations for text lengths 0, 10, 50, 120, 121,
   500.
7. **Race model and HUD text** (SCENE-50..52): for recorded `race` + karts + characters states (every phase,
   lit 0..3 and go, sprint and laps, finished/lapped drivers, own null) the model JSON and the rendered text
   fields (banner, lap line, gap column, board rows, setup stepper bounds), `raceTime` over a table of values
   (0, negative, 999, 59999, 60000, 3_599_999).
8. **Race sound parameters** (SCENE-53): per `update(speed, top, sliding)` the target frequencies and gains;
   one-shot note lists with start/duration/volume; the edge detector sequence for a scripted race
   (lamps 0,1,2,3-go, finish winner/non-winner, kart leaves, sound toggled off, socket closes).
9. **Idle predicate and loop controller** (SCENE-62): scripted frames with synthetic entity sets -> the
   per-frame `busy`, `idleFrames`, `asleep` and "overlay ran" booleans, for every clause of 4.2 and the wake
   sources.
10. **Wire**: capture the exact JSON/binary of each sent message in 3.4 AND 3.4.1 from the TS client
    against an isolated server (instrumented `room.send`), and compare byte-for-byte after encoding in Rust.
    Include the payload-less sends (`meetingRoomList`, `requestZones`, `requestUserList`, `raceStart`,
    `raceStop`) versus the `{}` sends, a conference `meetingRoomToken` whose record carries `name`
    (defined and undefined), and `meetingRoomCreate` with and without a password.
11. **Panel and client-command outputs** (SCENE-46, 66, 70, 73): `/matrix` argument validation table, status
    strings, invite/meeting-room feedback strings, timing-board text for empty and populated
    `raceRecords`/`raceSeason`.

How to generate: a Node script under `native/` that imports the shared modules (`driveCamera.ts`,
`kartMotion.ts`, `raceState.ts` helpers, furniture catalog) with `tsx`, and for scene-private logic that
cannot be imported (it is inside the `OfficeScene` class) re-implements it by copy from this spec only after
a human review, and cross-checks it by driving the real client headlessly (Playwright/Chromium offscreen)
against an isolated server (MOCK=8) and reading overlay DOM text. Do not open a window on the user session.

### 8.3 Observable outputs for end-to-end checks

- Messages sent by the native client for a scripted input session equal the TS client's (3.4), including
  absence of duplicates (`playerDir` and `kartInput` only on change).
- Screen-space anchors: for a fixed camera and entities, tooltip/label/bubble/kart-prompt anchor pixels
  within 1 px of the TS DOM positions (they are rounded to integers).
- Idle behaviour (budget): with a still world and nothing animating, the redraw count over 10 s is 0 after
  the first 126 frames' worth of settling (6 grace + 120 to sleep); with the mock server idle and a still
  viewer, `state` must report `asleep`. Occluded or minimised: zero frames.
- Race audio: no sound after leaving a kart, after the socket closes, after hiding the window, or after the
  speaker is toggled off, checked by the engine's `running` flag.
- Protocol: the viewer receives `viewerIdentity.protocol`; a native build with a different constant must show the
  update notice instead of drawing.

### 8.4 Known deviations and open questions to record in `native/docs/OPEN.md`

- OS double-click timing is unavailable in some native toolkits (3.8).
- DOM overlays use CSS `rem` and the FS Pixel Sans font; pixel-exact text layout parity requires shipping the
  same font and matching metrics (UI spec).
- `Phaser` camera bounds semantics when the bounds are smaller than the view (centre the content) must be
  matched by implementation; fixture 2 covers it.
- The two `progress` scalings in 3.5 look unintended in the source but are the behaviour; changing them is a
  deliberate divergence and needs a note.
- Help text says single left-click walks; code needs a double click (3.27). The code is normative.
- Meeting-room share link (3.4.2) is built from `location.origin`. In the Electron build that origin is the
  local `app://` origin, not the server, so the desktop client copies a link nobody can open (source bug,
  AGENTS invariant 10). Native must build it from the server's HTTP origin; record as a deliberate fix.
- `?perf=<anything non-empty>` enables the overlay (`?perf=0` included): the test is truthiness of the
  string. Native: a boolean flag/env.
- Chime ownership compares display name with owner login id (3.20); `wheel dy == 0` zooms in (3.10); a
  driver cannot drag-detach the camera (3.10); `soundPrev` survives `silenceRace` (3.20). Each is source
  behaviour; reproduce or record the divergence.
- The stage percentage in sprint mode uses `own.progress = wire/10000` (3.5): with `progress` defined in
  `officeSync.ts` as hundredths of a LAP, a car halfway round a one-stage sprint shows `Stage 1%`. This is
  verified to be what the TS client renders, and looks like a bug.
- Not verified from the three named files: pet/badge drawing, marker icons, scuffle cloud placement, furniture
  animation frame selection, `shared` helper bodies other than those quoted (`entryFor`,
  `effectiveAction`, `resolveOnState`, `tvScreenWorldRect`, `poseFrameMs`, `posePlaybackLength`,
  `vehicleArt`, `pointsFor`, `kartItem`). Those belong to the renderer and shared-logic specs and need their
  own golden fixtures.
