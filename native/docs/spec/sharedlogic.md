# Spec: shared logic the client depends on (SHAREDLOGIC)

Status: written 2026-11-26 from a read of `client/src`, `desktop/src` and the files behind every
`@pixel/shared` import. Protocol under test: `PROTOCOL_VERSION = 31` (`shared/src/protocol.ts:111`).
Every `file:line` below is repo-relative and refers to the tree at that date.

Revised 2026-11-26 by a completeness review that rebuilt the import inventory independently from
`client/src` + `desktop/src` and re-read every function behind it. It corrected 3.04 (two error
messages were conflated), 3.06 (`undefined`, not `null`), 3.10 (default layout is drawn after a
timeout; wrong cross-reference), 3.11 (unregistered ground sets draw the error tile, not blank),
3.33 (question mark, not check mark), 3.34 (kart-spec acceptance) and 3.35 (a double division in
the original); added 3.39 and the type glossary in 3.07; and filled gaps in 3.01, 3.13, 3.15,
3.22-3.24, 3.27, 3.30, 3.31, 3.37, 4.1, 4.5, 5, 6, 8 and 9. No existing ID was renumbered. Small
vectors quoted as "verified" in those additions were re-run against the TS with `node --import tsx`.

Conventions used in this document:

- `TS` means the TypeScript original. "Exact" means a native port must produce the same output for
  the same input, including on malformed input, unless a section says otherwise.
- All numbers in the TS are IEEE-754 doubles. Where a result depends on JavaScript semantics, the
  semantic is named (section 3.0). A port that uses `f32`, or Rust's `round()` on a negative half,
  will drift.
- "Wire" = what arrives from the Colyseus room or from HTTP. "Store" = module-level state the TS
  keeps in `shared` and mutates from messages.
- Items marked **[NOT VERIFIED]** are statements I did not or could not check against running
  code. Section 9 lists everything I did not read.

---

## 1. Purpose and boundaries

### 1.1 What this spec is for

The Electron/browser client imports roughly 40 modules from `shared/`. They hold the rules that
turn server state and server messages into things to draw, plus constants both sides must agree on.
A native client has to reimplement these rules exactly, because the server stays unchanged and the
client "renders and forwards input; it never decides gameplay" (task ground rules). This document
states each rule as behaviour and contract so it can be built without reading the TS.

### 1.2 What is inside

Everything the client imports from `@pixel/shared/*` (full import census in 2.1), meaning:
protocol constants and text helpers, the command registry, work-status table, the arcade catalog
parser, the closed enums and their numeric values, the layout type and its derivations, tileset sheet
geometry, ground/wall/decal/furniture instance building, the furniture catalog, TV geometry, pose
resolution, spec/pet-config resolution, the skin store, cadence tables, warp/effect tables, and the
race/kart/helmet data tables.

### 1.3 What is outside (and where it must come from)

| Outside | Why | Owner |
|---|---|---|
| The synced schema (`shared/src/schema/officeSync.ts`) | The client never imports it. It decodes the room state from the Colyseus reflection handshake (`getStateCallbacks`). Field order and types are the wire spec's job. | wire spec |
| The simulation (`engine/officeState.ts`, `pets.ts`, `characters.ts`, `kart.ts`, `racerDriver.ts`, `track.ts`, `talkingObjects.ts`, pathfinding) | Server only. See 3.12 for the single place the client instantiates `OfficeState` and what it actually uses from it. | server |
| Renderer-private curves (`client/src/render/warpFx.ts`, `helmetArt.ts`, `driveCamera.ts`, `kartMotion.ts`) | Not in `shared`. They consume the tables specified here. | renderer spec |
| HTTP routes, headers, auth | Quoted here only where a shared constant defines them (TV header). | HTTP/auth spec |
| The GIF decoder `client/src/media/gifDecode.ts` | Client media code. Interface to it is in 3.24. | media spec |
| `desktop/src` | It imports nothing from `@pixel/shared` (its `ipc.ts:214` and `timetracking/protocol.ts:5` say so and mirror `WorkStatus` structurally). Section 3.5 is the one contract they share. | desktop spec |

### 1.4 The one surprising dependency

`client/src/scenes/OfficeScene.ts:5` imports the full `OfficeState` class and builds one at line 562,
which looks like a client-side simulation. It is not. The client calls exactly three things on it:
`rebuildFromLayout(layout)`, `getLayout()` and the `tileMap` property
(`net/bridge.ts:131-132`, `OfficeScene.ts:780,787,840-843,1508,4413`). Nothing ticks it. A native
client does not need the engine at all; it needs `layoutToTileMap` (3.12) and the layout object.
The side effects of `rebuildFromLayout` that the client never reads (blocked tiles, points, action
areas, pet claims, walkable tiles) are deliberately **not** specified.

---

## 2. Feature inventory

IDs are stable. Section 3 has a subsection for each (`3.NN` matches `SHAREDLOGIC-NN`).

### 2.1 Import census (what drove the inventory)

Counts are import statements in `client/src` + `desktop/src` (desktop has none). Source of the
census: `grep -rn "@pixel/shared" client/src desktop/src`.

| Module | Imports | Used for |
|---|---|---|
| `office/types` | 16 | enums, `Direction`, `TILE_SIZE`, layout types, `CHASES`, `fleesFrom` |
| `office/sprites/spriteData` | 8 | skin/pet store, specs, bubble sprites |
| `protocol` | 4 (+3 via `@pixel/shared`) | `PROTOCOL_VERSION`, `DEFAULT_ZONE`, `WORLD_ROOM`, `cleanName`, `conferenceLabel`, `isPlayerAvatarSkin`, text-label font defaults |
| `office/tvScreen` | 4 | TV geometry and packing constants |
| `office/effects` | 4 | warp styles, effect sheets |
| `office/sprites/poseFrames` | 3 | pose to column |
| `office/race/*` | 3+3+3+2+1+1+1 | karts, helmets, items, phases, difficulties, points |
| `office/poseCadence` | 3 | frame durations |
| `office/layout/furnitureCatalog` | 3 | catalog, resolvers, animation |
| `office/engine/index` | 3 | `OfficeState` (3.12), `getCharacterPose` |
| `office/constants` | 3 | tuning constants |
| `office/tiledSheetLayout` | 2 | sheet grid registry |
| `office/layout/layoutSerializer` | 2 | `layoutToFurnitureInstances`, `layoutToDecalInstances` |
| `office/engine/matrixEffect` | 2 | `warpProgress` |
| `timetracking`, `commands` | 2 each | work status; slash commands, `KICK_CLOSE_CODE` |
| `office/wallTiles`, `floorTiles`, `tileOrientation`, `toolUtils`, `engine/pets` | 1 each | walls, ground, orientation, provider caps, `petPose` |
| `@pixel/shared` (barrel) | 3 | `ArcadeGame`, `parseArcadeCatalog` |

### 2.2 Feature list

| ID | Behaviour |
|---|---|
| SHAREDLOGIC-01 | Wire constants: `WORLD_ROOM="world"`, `PROTOCOL_VERSION=31`, `DEFAULT_ZONE="uponu"`, `KICK_CLOSE_CODE=4100`, `MAX_WS_PAYLOAD_BYTES=12 MiB`; the version gate compares the server's number with the build's and flags any difference. |
| SHAREDLOGIC-02 | `cleanName(input, max=32)`: collapse whitespace runs to one space, trim, cut to `max` UTF-16 code units, drop an orphaned high surrogate; non-strings give `""`. |
| SHAREDLOGIC-03 | Identity helpers: player-avatar skin ids (`pa:` prefix), `meetingSlug`, `conferenceKey`, `conferenceLabel`. |
| SHAREDLOGIC-04 | Slash-command registry (13 commands, two groups), lookup, per-group listing, permission check. |
| SHAREDLOGIC-05 | Work-status vocabulary: 6 statuses, glyph table, label table, `formatWorkedTime`. |
| SHAREDLOGIC-06 | Arcade catalog sanitiser `parseArcadeCatalog`. |
| SHAREDLOGIC-07 | Closed enums with numeric/string wire values: `Direction`, `CharacterState`, `CharacterPose`, `PetState`, `PetKind` (index to name), `ControllerKind`, `TileType.VOID`, `ApplianceKind` + `APPLIANCES`, the `Action` union. |
| SHAREDLOGIC-08 | Tolerant decoding of unknown values: bad `dir` falls back to DOWN and raises the mismatch flag; unknown race phase, difficulty, vehicle art, kart spec, warp style resolve to defined defaults. |
| SHAREDLOGIC-09 | Species relation `CHASES`, `chases`, `fleesFrom` (derived), used for editor labels. |
| SHAREDLOGIC-10 | `OfficeLayout` version-3 shape, the "version 3 or ignore" acceptance gate, the pre-layout default layout, and the index conventions of every per-cell array. |
| SHAREDLOGIC-11 | Sheet-grid registry: merge-only `setSheetGrids`, `sheetGrid`, `hasSheets`, and how the client computes a sheet's row count and frame rects from `sets.json`. |
| SHAREDLOGIC-12 | Ground cell resolution: set lookup through the layout's own `floorSets`, local id to (row, col), error-tile conditions. |
| SHAREDLOGIC-13 | Orientation algebra: the 8-entry flip table, placement booleans to table, `quarterTurnsOf`, `turnedExtent`, `turnFacing`. |
| SHAREDLOGIC-14 | Decal instances: order, flip flags, depth (flat vs standing). |
| SHAREDLOGIC-15 | Wall draw instances from edges: lattice mask, authored-vs-derived rule, face cells, positions and depths. |
| SHAREDLOGIC-16 | Furniture catalog build from `furnitureAssetsLoaded`: field copying rules, animation groups, first-id-wins index, refs sink, size query. |
| SHAREDLOGIC-17 | `entryFor`: the catalog entry as it applies to one placement (resize, quarter and free turns, footprint, backgroundTiles scaling). |
| SHAREDLOGIC-18 | Placement behaviour resolvers (`canSitOn`, `sitFacing`, `petCanSitOn`, `canWalkOver`, `backgroundTiles`, `onState`, `effectiveAction`) and `isClickAction`. |
| SHAREDLOGIC-19 | On-state overlay: which furniture draws its ON variant, from `furnitureOn`. |
| SHAREDLOGIC-20 | Furniture instance building and z-ordering (`layoutToFurnitureInstances`). |
| SHAREDLOGIC-21 | Furniture animation timeline `animationFrameAt`. |
| SHAREDLOGIC-22 | Client tile queries over the placement list: seat tile, click action, appliance, meeting-room name, bubble anchor, TV targets. |
| SHAREDLOGIC-23 | Television geometry and bounds: frame/sheet limits, `tvGrid`, `tvFrameRect`, `tvFrameDelay`, `parseTvScreenRect`, `tvScreenWorldRect`, `tvScreenKey`, key regex. |
| SHAREDLOGIC-24 | Television picture packing as the client does it (`fitFrame`, `thinFrames`, grid layout, upload header and body) and the picture playback clock. |
| SHAREDLOGIC-25 | Pose to sheet-column resolution: `sheetRowForDir`, `standColumn`, `poseChain`, `poseFrame`, `posePlaybackLength`, with the `sit` special case. |
| SHAREDLOGIC-26 | `CharacterSpec` and `PetConfig` defaults and resolution (`resolveCharacterSpec`, `resolvePetConfig`, `specFrameCount`, limits). |
| SHAREDLOGIC-27 | Skin and pet template store: set/upsert/remove, spec lookup fallbacks, pet config cache, roster, size. |
| SHAREDLOGIC-28 | Pose cadence tables and the client's per-character animation clock. |
| SHAREDLOGIC-29 | Pose selection: `petPose`, `getCharacterPose` fallback, provider-capability tool taxonomy. |
| SHAREDLOGIC-30 | Warp styles and effect sheets: tables, `warpStyle`/`isWarpStyleId`, `warpProgress`, `matrixRainScrollY`, `matrixRainDim`. |
| SHAREDLOGIC-31 | Overlay geometry constants (offsets scaled by frame height, depths, fade times, pet effect). |
| SHAREDLOGIC-32 | Token fuel gauge thresholds and colours. |
| SHAREDLOGIC-33 | The two speech-bubble sprites (data). |
| SHAREDLOGIC-34 | Race data tables: kart specs, vehicle art, helmets, items, difficulties, points, phases, race constants, `raceClock`. |
| SHAREDLOGIC-35 | Race HUD derivations from synced race state (lamp count, gadget bitmask, points column, gap column inputs). |
| SHAREDLOGIC-36 | Shared dependencies of the character/pet editor (`MAX_CHAR_DIM`, `MAX_SHEET_CELLS`, `previewFrameMs`, ...). Marked deferrable. |
| SHAREDLOGIC-37 | Render-loop gating: which shared answers keep the loop awake (wake rules). |
| SHAREDLOGIC-38 | Explicit exclusions: shared functions the client does not call. |
| SHAREDLOGIC-39 | `ZoneConfig` (the shared zone-registry row) and how the client consumes the `zoneList` message: keep-old-list rule, `current` persisted as the last zone. (Added by the completeness review, 2026-11-26.) |

---

## 3. Contracts, exact

### 3.0 JavaScript semantics a port must reproduce

| Where it matters | Rule |
|---|---|
| `Math.round(x)` | `floor(x + 0.5)`. `Math.round(100.5) = 101`, `Math.round(-0.5) = -0`, `Math.round(-1.5) = -1`. Rust `f64::round` rounds half away from zero and differs for negative halves. Use `(x + 0.5).floor()`. |
| `a % b` | Sign follows the dividend (same as Rust `%` on floats). `((x % n) + n) % n` is the wrap idiom used. |
| `Math.floor`, `Math.ceil`, `Math.trunc` | As in C. |
| `x & 0xff`, `x \| 0` | ToInt32 first: wrap modulo 2^32 to signed, then bitwise. Used in `matrixRainDim`. |
| String length and slice | UTF-16 code units, not bytes or scalars. Required by `cleanName`. |
| `Number(s)` | Trims whitespace; `""` is 0; accepts `0x10` (16), `1e3`, `Infinity`; anything else is NaN. (Only `agentCount` depends on it; the client does not call that, see 3.38.) |
| `Number.isFinite`, `Number.isInteger` | No coercion. |
| `/\s+/` | JS `\s` is Unicode whitespace plus BOM `U+FEFF`. Rust `char::is_whitespace` omits `U+FEFF` and includes `U+0085`. A port that must match on odd input has to use the JS set: `\t\n\v\f\r`, space, `U+00A0`, `U+1680`, `U+2000-200A`, `U+2028`, `U+2029`, `U+202F`, `U+205F`, `U+3000`, `U+FEFF`. |
| `Array.prototype.sort` | Stable (ES2019). Ties keep input order. |
| `Object.keys(obj).length` | Insertion order for string keys. |

### 3.01 SHAREDLOGIC-01 Wire constants and version gate

Quoted from `shared/src/protocol.ts` and `shared/src/commands.ts`.

| Name | Value | Ref |
|---|---|---|
| `WORLD_ROOM` | `"world"` | protocol.ts:7 |
| `PROTOCOL_VERSION` | `31` | protocol.ts:111 |
| `DEFAULT_ZONE` | `"uponu"` | protocol.ts:140 |
| `KICK_CLOSE_CODE` | `4100` (must not collide with Colyseus 4000, 4002, 4010) | commands.ts:18 |
| `MAX_WS_PAYLOAD_BYTES` | `12 * 1024 * 1024` (server limit; the client must not send a larger frame) | protocol.ts:253 |
| `MAX_CONTEXT_TOKENS` | `200_000` (also in constants.ts:256, same value) | protocol.ts:187 |
| `MAX_NAME_LEN` | `32` | protocol.ts:242 |
| `MAX_TEXT_LABEL_LEN` / `MAX_TEXT_LABELS` / `MAX_PLACED_IMAGES` / `MAX_IMAGE_FOOTPRINT_TILES` | `48` / `200` / `100` / `128` (server save-time caps; informational for a read-only client) | protocol.ts:270-285 |

Join: the client joins with `client.joinOrCreate("world", { zone, arrive, zonePassword })`
(`net/room.ts:126`). The `zone`, `arrive`, `zonePassword` option names are the wire spec's.

Which zone (`currentZone`, `OfficeScene.ts:239-265`), first valid one wins:

```
isZoneId(z) = z is non-empty and matches /^[a-z0-9-]{1,32}$/
1. the page's ?zone= query parameter, if isZoneId          (native: a CLI flag / deep link, same check)
2. localStorage["pa-last-zone"], if isZoneId               (native: the persisted last zone, section 5)
3. DEFAULT_ZONE ("uponu")
```

`arrive` is `true` only for an ACTIVE entry: `goToZone(zone)` (zone menu, portal `zoneTransition`)
sets a one-shot `sessionStorage["pa-arrive"] = zone` and reloads; the next `open()` reads it, removes
it, and passes `arrive = (stored == zone)`. A plain refresh or a reconnect passes `false`, so the
server resumes the player's stored spot instead of the zone's arrival tile. A native client has no
reload: it must pass `arrive = true` on a deliberate zone change and `false` on first start and on
every reconnect. `goToZone` ignores an id that fails `isZoneId`.

A forbidden (private) zone answer bounces to `DEFAULT_ZONE` and writes it to the last-zone store;
an auth error goes to sign-in (desktop: clear the token, show the sign-in screen). Those flows are
the shell/auth spec's; the shared part is `DEFAULT_ZONE` and `isZoneId`.

Version gate (`client/src/ui/versionGate.ts`, `checkProtocol`): runs on the `viewerIdentity`
message (`OfficeScene.ts:959`) before anything is drawn from synced state.

```
checkProtocol(serverProtocol, ownProtocol, serverVersion?):
  if already flagged: return                        // idempotent, first reason wins
  if typeof serverProtocol != number or serverProtocol == ownProtocol: return
  flag(detail = "protocol: server {s}, this build {o}" + (" · server {v}" if v given),
       standing = (!isDesktop || serverProtocol > ownProtocol) ? 'behind' : 'ahead')
```

Any difference, higher or lower, flags. `ownProtocol` for the native client is the number it was
built against, and it must be 31 for this server. A server that sends no numeric `protocol` at all
(older than the gate) is treated as compatible; only `reportStateMismatch` can catch it. The native
client is a DESKTOP build, so it takes the desktop branch: `serverProtocol > own` is `behind`
(offer an update), `serverProtocol < own` is `ahead` (the server is older; no update offered). The `'behind'/'ahead'` meaning and the chip UI are
specified by the UI spec; the comparison above is the shared part. `reportStateMismatch(what)` flags
with standing `unknown` and detail `undecodable state: {what}`.

### 3.02 SHAREDLOGIC-02 `cleanName`

`protocol.ts:257-265`.

```
cleanName(input, max = 32):
  s = (input is string ? input : "")
  s = replace every run of JS-whitespace in s with one ASCII space
  s = trim(s)                       // JS trim: same whitespace set as \s
  s = first `max` UTF-16 code units of s
  if the last code unit is in 0xD800..=0xDBFF: drop it
  return s
```

Note the order: collapse, trim, then cut, so a cut can leave a trailing space. The orphan check is
only for a high surrogate left at the end; a lone low surrogate is not touched. Client uses:
`OfficeScene.ts:4072,4080` (zone-admin and invite user ids typed into inputs).

### 3.03 SHAREDLOGIC-03 Identity helpers

```
PLAYER_AVATAR_SKIN_PREFIX = "pa:"                        // protocol.ts:119
playerAvatarSkinId(u)     = "pa:" + u
isPlayerAvatarSkin(id)    = id.startsWith("pa:")         // client: OfficeScene.ts:3524,5273 (filters gallery lists)

meetingSlug(name):        // protocol.ts:331
  (name ?? "").trim().toLowerCase()
    .replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 32)
conferenceKey(name, col, row) = slug != "" ? "n:" + slug : "p:{col},{row}"      // :340
conferenceLabel(name, col, row) = (name ?? "").trim() || "Monitor ({col}, {row})" // :346
```

`toLowerCase` is full Unicode lowercase, but the following replace removes everything outside
`[a-z0-9]`, so only ASCII letters survive; `"ÄÖ"` gives `""`. Client calls `conferenceLabel` at
`OfficeScene.ts:4159,4311`. `conferenceKey` is not called by the client but the key it produces
(`n:`/`p:` + slug or tile) is the identity both sides use for meeting rooms, so a native client that
sends or matches a meeting room key must produce the same string.

### 3.04 SHAREDLOGIC-04 Slash-command registry

`commands.ts:32-135`. Order matters (it is the `/help` order). Groups: `user`, `admin`.

| # | name | group | usage | summary |
|---|---|---|---|---|
| 1 | help | user | `/help [command]` | List available commands, or show help for one command. |
| 2 | race | user | `/race [easy\|medium\|hard\|stop]` | Start a race for everyone in a kart, on a track. Without one, drive around as long as you like. |
| 3 | season | user | `/season` | Show this track’s standings and the championship across every track. (note U+2019 in "track’s") |
| 4 | afk | user | `/afk` | Toggle an "afk" marker over your avatar; it clears when you move or run /afk again. |
| 5 | users | user | `/users [all\|online]` | List users in your zone (★ = admin); /users all = every account (with zone/offline); /users online = everyone online. |
| 6 | add | admin | `/add <loginid> <password>` | Create a user account (password min 6 characters). |
| 7 | delete | admin | `/delete <loginid>` | Delete a user account and its avatar/prefs. |
| 8 | set-admin | admin | `/set-admin <loginid>` | Grant a user global admin rights. |
| 9 | remove-admin | admin | `/remove-admin <loginid>` | Revoke a user's global admin rights. (ASCII apostrophe) |
| 10 | kick | admin | `/kick <loginid>` | Disconnect an online user (they can log back in). |
| 11 | admin-site | admin | `/admin-site` | Open the administration page (users, roles, room passwords). |
| 12 | matrix | user | `/matrix [@user:server]` | Open the Matrix chat panel (optionally start a direct chat). |
| 13 | reload | user | `/reload` | Reload the app, exactly like the browser's reload — also works in the desktop app. (ASCII apostrophe, em dash U+2014) |

That is 13 commands (extracted from the source). Functions:

```
findCommand(name)         = COMMANDS.find(c => c.name == name.replace(/^\//,"").trim().toLowerCase())
commandsForGroup(isAdmin) = COMMANDS.filter(c => isAdmin || c.group == "user")     // keeps order
mayRunCommand(cmd,isAdmin)= cmd.group == "user" || isAdmin
```

Note `findCommand` strips ONE leading slash then trims; `" /afk"` gives `"/afk"` after the strip
fails (the slash is not at index 0), so it is not found.

Chat input parsing (`ui/chatUI.ts:211-273`, corrected by the completeness review; the earlier text
here conflated the two error messages):

```
submit(text):
  if !text.startsWith("/"): send room message "chat" {text}; return
  parts = text.slice(1).trim().split(/\s+/)          // JS \s, see 3.0
  name  = (parts.shift() ?? "").toLowerCase();  args = parts.join(" ")
  if name == "help": showHelp(args); return            // ALWAYS local, never sent
  if clientCommand(name, args) handled it: return      // the three client-only commands below
  spec = findCommand(name)
  if !spec:                         system line "Unknown command: /{name}. Try /help."
  else if !mayRunCommand(spec, isAdmin): system line "/{spec.name} is for admins only."
  else: send room message "command" {name: spec.name, args}       // server re-checks the group

showHelp(arg):
  q = arg.trim()
  if q: spec = findCommand(q) (extraCommands are empty today)
        if !spec or !mayRunCommand(spec, isAdmin): "No such command: /{q without one leading /}"
        else: "{spec.usage} — {spec.summary}"                      // U+2014 with spaces
  else: "Commands: " + commandsForGroup(isAdmin).map(c => "/" + c.name).join(", ") + ". Use /help <command> for details."
```

Client-only commands (`OfficeScene.ts:5645-5677`), handled before the registry lookup:

| name | behaviour |
|---|---|
| `admin-site` | non-admin: `/admin-site is for admins only.`; admin: open the admin overlay |
| `reload` | system line `Reloading…` (U+2026), then the app reload (desktop: `reloadApp`, never a page reload) |
| `matrix` | before the viewer identity arrived: `Still connecting — try again in a moment.`; an argument not matching `/^@[^:\s]+:[^:\s]+$/` gives `Usage: /matrix [@user:server]`; else open the Matrix panel (and a DM with the argument) |

Tab completion on a line starting with `/` and containing no whitespace after the name: candidates
are `commandsForGroup(isAdmin)` whose name starts with the lowercased prefix; none: nothing; one:
input becomes `"/{name} "` (trailing space); several: input becomes `"/{lcp}"` if the longest common
prefix is longer than what was typed, else a system line `Commands: /a, /b`.
`ui/chatUI.ts` also keeps a 100-entry input history (consecutive duplicates collapsed); that is UI.

`isAdmin` is the `viewerIdentity.isAdmin` flag (presentation only; the server decides).

### 3.05 SHAREDLOGIC-05 Work status

`timetracking.ts`. `WorkStatus` is a closed set of strings. The empty string means "nothing to show".

| status | glyph (`WORK_STATUS_ICON`) | label (`WORK_STATUS_LABEL`) |
|---|---|---|
| `""` | `""` | `""` |
| `working` | U+1F7E2 | Working |
| `break` | U+23F8 | On a break |
| `homeoffice` | U+1F3E0 | Home office |
| `trip` | U+2708 | Business trip |
| `away` | U+1F534 | Off the clock |

```
formatWorkedTime(ms):  mins = max(0, floor(ms / 60000)); "{floor(mins/60)}:{pad2(mins % 60)}"
```

`3:07`, `0:42`; hours are not padded and not capped (`125:00` is legal). `isWorkStatus(v)` is
membership in the six strings (server side). The client reads `workStatus` off the synced character
with `?? ""`, and looks up the glyph with `WORK_STATUS_ICON[work] ?? ""` (`OfficeScene.ts:5864`), so
an unknown status renders no glyph and no title. `WorkAction` = `start|pause|end`. The desktop
mirrors the status union locally (`desktop/src/ipc.ts:214`); the native desktop layer must keep the
same six strings.

### 3.06 SHAREDLOGIC-06 Arcade catalog

`arcade/games.ts:41-67`. Input: the parsed `games` array of `GET {origin}/arcade/catalog`
(`ArcadeUI.ts:213-219`; the client fetches with `cache: 'no-store'` and on any failure uses `[]`).

```
parseArcadeCatalog(raw):
  if raw is not an array: return []
  seen = {}
  for r in raw:
    skip if r is not an object (null excluded)
    id   = r.id   is string ? trim(r.id)   : ""
    file = r.file is string ? trim(r.file) : ""
    emu  = r.emulator
    skip if id == "" or file == "" or emu not in {"jsdos","emulatorjs"}
    skip if id in seen; add id
    out.push {
      id, file, emulator: emu,
      title: (r.title is string and non-empty) ? r.title : id,        // not trimmed
      blurb: r.blurb is string ? r.blurb : "",
      version: r.version is string ? r.version : undefined,           // undefined = key absent, NOT null
      multiplayer: r.multiplayer === true,
      maxPlayers: Number.isFinite(r.maxPlayers) ? max(1, floor(r.maxPlayers)) : 1,
      core: r.core is string ? r.core : undefined }                  // same
```

Correction (completeness review): an earlier revision said `null` for `version`/`core`; the TS
assigns `undefined`, so a JSON round trip omits the key. A port should model both as `Option`
and serialise `None` as an absent key. `title` is kept untrimmed and a whitespace-only title is
kept (it is truthy).

`Number.isFinite` here takes the raw JSON value: a numeric string `"4"` is NOT finite, so it gives 1.
Never throws. A native client may defer the whole arcade (it needs an in-process DOS/libretro
emulator and has no native equivalent in this spec); the parser is trivial either way.

### 3.07 SHAREDLOGIC-07 Closed enums and wire values

Refs: `office/types.ts:23-250`, `constants.ts:2`.

| Enum | Values | Wire type |
|---|---|---|
| `Direction` | `DOWN=0, LEFT=1, RIGHT=2, UP=3` | uint8 (`dir`) |
| `CharacterState` | `"idle","walk","type","sit"` | string (`state`) |
| `CharacterPose` | `"idle","walk","typing","reading","coffee","drink","sit"` | string (`pose`) |
| `PetState` | `"spawn","wander","idle","sit","drink","feed","talk","scuffle","win","lose","despawn"` | string (`state`) |
| `PetKind` (name) | `"dog","cat","bird"` | synced `kind` is uint8: `0 dog, 1 cat, 2 bird` (`schema/officeSync.ts:98`) |
| `ControllerKind` | `NONE=0, HUMAN=1, AGENT=2, PET=3, RACER=4` | uint8 (`controller`) |
| `TileType.VOID` | `-1` (the only member) | element of `OfficeLayout.tiles` |
| `TILE_SIZE` | `16` (px per tile, both axes) | - |

Pet kind decode used by the client (`OfficeScene.ts:1480`): `k == 1 ? cat : k == 2 ? bird : dog`.
So any other value, including 3+, is a dog. Do not treat unknown as an error here.

`ControllerKind.RACER = 4` is in `types.ts:139-146` and is a computer racing driver. `CLAUDE.md`'s
table lists only four kinds; the code has five. The client reads `controller == HUMAN` to suppress
the activity line (`OfficeScene.ts:5853`), `== RACER` to mark a bot in the HUD (`:1441`) and to
exclude bots from the humans-in-karts count (`:1428`).

`CharacterPose.sit` is the player rest emote; `CharacterState.type` is what an agent at a desk is in.

`ApplianceKind` and the table (`types.ts:417-435`):

| kind | pose | character may | pet may |
|---|---|---|---|
| `coffee` | `coffee` | yes | no |
| `drink` | `drink` | yes | yes |
| `pet_feed` | `feed` | no | yes |

`APPLIANCES_FOR.character = [coffee, drink]`, `.pet = [drink, pet_feed]` (declaration order).

`Action` union (`types.ts:472-492`), discriminated by `kind`. Every kind and its payload:

| kind | payload |
|---|---|
| `meetingRoom` | `video: bool`, `meetingRoomName?: string` |
| `meetingManager` | - |
| `iframe` | `url: string` |
| `appliance` | `pose: ApplianceKind` |
| `arcade`, `timeClock`, `petScores`, `portal`, `toggle`, `spawnPoint`, `raceFinish`, `raceRecords`, `talkingObject` | - |
| `raceGate` | `gate: number` |
| `raceStart` | `slot: number`, `dir: number` |
| `tvScreen` | `screen?: {x,y,w,h}` (art pixels; see 3.23) |

An unknown `kind` from a newer map must be tolerated: it is simply not a click action that the
client knows (see 3.18); it must not abort layout loading.

Shared TYPES the client imports and whose shape a port needs (added by the completeness review;
they were used below without being defined):

| Type | Shape | Ref |
|---|---|---|
| `SpriteData` | `string[][]`, rows of CSS hex colours (`#rrggbb` or `#rrggbbaa`), `""` = transparent | `types.ts:74` |
| `GroundMap` | `number[][]`, `[row][col]` of local tile ids (`-1` VOID) | `types.ts:32` |
| `SheetCellRef` | `{sheet: string, row: int, col: int}` (a cell of a registered grid sheet) | `types.ts:335` |
| `SheetInstance` | `{ref: SheetCellRef, x, y, zY}` (px, top-left; wall pieces) | `types.ts:348` |
| `FurnitureInstance` | `{spriteId, width, height, x, y, zY, mirrored?, flippedVertically?, flippedDiagonally?, angle?, artWidth?, artHeight?, opacity?, sprite?}` (`sprite` never set on the client: no pixels) | `types.ts:357` |
| `CharacterTemplate` | `{id: string, data: LoadedCharacterData}` | `spriteData.ts` |
| `LoadedCharacterData` | `{down, up, right, left?: SpriteData[], name?, spec?: CharacterSpec, petConfig?: PetConfig}`; on the client the four direction arrays are ABSENT (art is a PNG sheet), plus wire extras `url`, `artFrame {w,h}` kept as is | `spriteData.ts` |
| `CharacterSpec` / `CharacterTrack` / `TrackPlay` | `{frame:{w,h}, tracks:[{name, frames, play: "loop"\|"pingpong"}]}` | 3.26 |
| `CommandSpec` | `{name, group: "user"\|"admin", usage, summary}` | 3.04 |
| `HelmetStyle` | `{id, label, shell, trim, pattern}` | 3.34 |
| `RacePhase` | `"idle"\|"countdown"\|"racing"\|"done"` | 3.34 |
| `WarpStyleId` | `"matrix"\|"beam"\|"phoenix"\|"implode"\|"smoke"\|"fold"` | 3.30 |
| `ZoneConfig` | 3.39 | `protocol.ts:148` |

### 3.08 SHAREDLOGIC-08 Tolerant decoding

The client never throws on a value it does not know. Exact fallbacks:

| Input | Rule | Ref |
|---|---|---|
| synced `dir` (character or pet) | If not one of `{0,1,2,3}`: call `reportStateMismatch("{where}.dir = {value}")` (once, flags the update chip) and use `DOWN`. `where` is `"character"` or `"pet"`. | `OfficeScene.ts:199-205` |
| `racePhaseOf(i)` | `RACE_PHASES[i] ?? "idle"`; `RACE_PHASES = [idle, countdown, racing, done]` | raceHud.ts:732 |
| difficulty index | `RACE_DIFFICULTIES[(setupDifficulty ?? 1)] ?? "medium"`; list is `[easy, medium, hard]` | OfficeScene.ts:1425 |
| `vehicleArt(i)` | `VEHICLE_ART[i] ?? VEHICLE_ART[0]` | kartArt.ts:56 |
| `kartSpec(id)` | `KART_SPECS.find(id) ?? balanced` | kartSpec.ts:64 |
| `warpStyle(id)` | `WARP_STYLES.find(id) ?? matrix`, so an unknown style is a real effect, never "none" | effects.ts:210 |
| `helmetStyle(id)` | `null` for empty/unknown, meaning "derive colours from the driver's own sheet" | helmets.ts:84 |
| `kartItem(kind)` | `null` for 0 and unknown | items.ts:51 |
| `pointsFor(place)` | 0 for `place < 1` and for places past 10 | championship.ts:29 |
| missing skin sheet | the character is not drawn that frame (see 3.25) | PhaserRenderer.ts:810-816 |

### 3.09 SHAREDLOGIC-09 Species relation

`types.ts:185-213`.

```
CHASES = { dog: [cat], cat: [bird], bird: [dog] }        // a ring
chases(hunter, quarry, table=CHASES) = table[hunter]?.includes(quarry) ?? false
fleesFrom(kind, table=CHASES) = [other for other in keys(table)
                                 if chases(other, kind) && !chases(kind, other)]   // key order of table
```

Today: `fleesFrom(dog)=[bird]`, `fleesFrom(cat)=[dog]`, `fleesFrom(bird)=[cat]`. The editor writes its
switch labels from these: `"Chase " + hunts.map(k => k + "s").join(" / ")` and
`"Flee " + huntedBy.map(...)`, and hides a switch whose list is empty (`CharacterEditor.ts:920-933`).
Only the editor reads it (3.36). The server owns the behaviour.

### 3.10 SHAREDLOGIC-10 `OfficeLayout` v3, acceptance gate, default layout

Source of the type: `types.ts:1064-1186`. Delivered as the `layout` field of the room message
`{ type: "layoutLoaded", layout, force: true }` (`SimRoom.ts:1137`), JSON inside a `ROOM_DATA` frame
tagged `'m'`.

Acceptance (`net/bridge.ts:121-135`):

```
raw = msg.layout
layout = (raw != null && raw.version === 3) ? raw : null
if layout:   os.rebuildFromLayout(layout); onLayout(os.getLayout())
else if raw: console.error("ignoring a layout of version {raw.version} — this client draws version 3")
```

Version 1 and 2 are refused outright (the server migrates before sending). A refused layout leaves
the previous layout and does not resolve the loading phase's "map" wait (state machine in 4.2; the
earlier reference to 3.38 was wrong).

Field table (all arrays are row-major over the cell grid unless noted). `n = cols*rows`, cell index
`i = row*cols + col`:

| Field | Type | Meaning |
|---|---|---|
| `version` | `3` | only accepted value |
| `cols`, `rows` | int | map size; server caps are `MAX_COLS=200`, `MAX_ROWS=160` (constants.ts:18-19) |
| `tiles` | `int[n]` | local tile id inside `floorSets[tileFloorSet[i] ?? 0]`; `-1` is VOID (no ground: not drawn, not walkable) |
| `tileFloorSet` | `int[n]?` | per-cell index into `floorSets`; absent or missing entry means 0 |
| `floorSets` | `string[]?` | tileset names the ground uses |
| `wallSets` | `string[]?` | tileset names for `walls.latticeSet` and `walls.faces.set` |
| `tileFlip` | `int[n]?` | per-cell orientation mask: bit 1 = H, 2 = V, 4 = D; absent when nothing is turned; masked with `& 7` before use |
| `walls` | `WallEdges?` | edges between cells (below) |
| `tileBlocked` | `bool[n]?` | blocks movement; server concern, not drawn |
| `tileActions` | `(Action\|null)[n]?` | per-cell action; the client reads it for the meeting-room name (3.22) |
| `furniture` | `PlacedFurniture[]` | placements (3.16-3.21) |
| `decals` | `PlacedDecal[]?` | painted map art, in paint order (3.14) |
| `texts` | `PlacedText[]?` | free text labels |
| `images` | `PlacedImage[]?` | background pictures (files under `assets/tiled`) |
| `surfaces` | `{rough,boost,item,ice: int[]}?` | cell indices; physics only, ignored by the client |
| `laps` | int? | race laps default; server concern |
| `tileColors` | legacy v1 only | never present in v3 |

`PlacedFurniture` fields: `uid` string, `id` string (catalog id), `col,row` (top-left cell),
optional `name`, `canSitOn`, `sitFacing` (Direction), `petCanSitOn`, `canWalkOver`,
`backgroundTiles`, `onState` (string), `width`/`height` (px, resize), `opacity` (0..1),
`approachSides` (`'N'|'S'|'E'|'W'`[]), `zOffset`, `action` (`Action`), `flippedHorizontally`,
`flippedVertically`, `angle` (degrees), `approachThrough`. `PlacedDecal`: `id`, `col`, `row`,
optional `occludes`, `flippedHorizontally`, `flippedVertically`, `flippedDiagonally`.
`PlacedText`: `uid`, `x`, `y` (px, bottom-centre anchor), `text`, optional `fontSize`, `fontFamily`,
`angle` (degrees 0-359), `color` (`#rrggbb`). `PlacedImage`: `uid`, `x`, `y` (top-left px), `width`,
`height`, `imageId`, `src` (path under `assets/tiled`), optional flips, `angle`, `opacity`.

`WallEdges` index math (`wallEdges.ts:16-30`):

```
vIndex(cols,c,r)       = r*(cols+1) + c      // column-boundary edge, c in 0..=cols, r in 0..rows-1;  array len (cols+1)*rows
hIndex(cols,c,r)       = r*cols + c          // row-boundary edge,    r in 0..=rows, c in 0..cols-1; array len cols*(rows+1)
latticeIndex(cols,c,r) = r*(cols+1) + c      // lattice point,  (cols+1)*(rows+1)
```

Optional parallel arrays on `walls`: `latticeSet` (index into `wallSets`, missing = 0),
`latticeColor` (swatch or null), `latticePiece` (piece override or null), and
`faces = { piece: (int|null)[cols*rows], set?: int[], color?: (int|null)[] }`.

The client reads `layout.walls` directly from the layout (renderer), not via the engine.

**Pre-layout default.** `new OfficeState()` builds `createDefaultLayout()` before any message
arrives (`officeState.ts:366`; `layoutSerializer.ts:379-393`): version 3, `cols=20`, `rows=11`
(`DEFAULT_COLS`, `DEFAULT_ROWS`, constants.ts:3-4), `tiles` = 220 zeros (cell 0, not VOID, no set),
`walls` = border edges only (all four outer boundaries true, nothing else), `furniture = []`. The
client calls `getLayout()` during the loading phase before the first `layoutLoaded` for the
`floorSets`/`wallSets` lookup (both absent, so nothing is fetched), and `fitCamera` is run only from
`onLayout`.

Correction (completeness review): the default layout IS drawn in one case. When the loading phase
hits its 15 s deadline without a version-3 layout (4.2), its `finally` runs `buildStatic()` against
the default layout: a 20x11 field of flat `#808080` cells at `FLOOR_DEPTH` (no set is named, so
`groundCellRef` is never reached; if some other sheet was registered earlier the cells are the
`#FF00FF` error tile instead, because `setName` is undefined), no walls (no sheets), no furniture.
A native client that models "no layout yet" as `None` must either draw the same 320x176 px field
after a timeout or record the deviation; nothing else observes the default layout.

`emptyZoneMap(cols, rows)` (`:405`) is the same with a chosen size. Not used by the client.

### 3.11 SHAREDLOGIC-11 Sheet-grid registry

`tiledSheetLayout.ts:37-68` and `client/src/net/tiledSheets.ts`.

```
struct SheetGrid { columns, rows, tileW, tileH }
grids: map name -> SheetGrid          // module state, starts empty
setSheetGrids(next): grids = grids UNION next    // MERGE, later wins per name; never replaces the whole map
sheetGrid(name)  = name undefined ? undefined : grids[name]
hasSheets()      = grids is non-empty
```

How the client fills it (`tiledSheets.ts:150-199`): `GET {origin}/assets/tiled/sets.json` (via the
authenticated fetch), parsed as

```
SetsJson { sheets?: [{ name, columns, spacing, margin?, img?, tileWidth?, tileHeight? }], atlas?: string }
```

For each wanted sheet (only those the layout names in `floorSets` + `wallSets`; a name sets.json does
not list is warned about once per call, `[tiledSheets] this build has no tileset named …`). The
warning says "stay blank" but that is not what is drawn: a GROUND cell of an unregistered set draws
the `#FF00FF` error tile as soon as any other sheet is registered (`hasSheets()` is global), and the
flat `#808080` fill only while no sheet at all is registered; a WALL piece of an unregistered set
draws nothing.

`sets.json` is fetched once and memoised as one in-flight promise shared by the atlas loader and the
sheet loader; a failed fetch (network error or non-2xx) clears the memo so the next call retries.
`sheets[].spacing` is assumed present; if a server omitted it, `rows` would be NaN, every
`row >= rows` test would be false and the frame-rect bounds check (below) would be the only guard.

```
img   = f.img || "png/baked/{f.name}.png"        // fetched from {origin}/assets/tiled/{img}
tileW = f.tileWidth  || 16                        // FLOOR_TILE_W
tileH = f.tileHeight || 16                        // FLOOR_TILE_H
m     = f.margin ?? 0
rows  = Math.round((bitmap.height - 2*m + f.spacing) / (tileH + f.spacing))
grid  = { columns: f.columns, rows, tileW, tileH }
```

`rows` uses `Math.round`, so a sheet whose height is not an exact multiple still gets a count; do
not floor it. A fetch failure for any wanted sheet fails the whole call (`Promise.all`), logs, and
returns `[]`, in which case no grid is registered and ground falls back to the flat fill (3.12).

Frame rect of a cell (the renderer's `sheetFrame`, `render/sprites.ts:476-493`), which is the
geometry every `SheetCellRef` is drawn with:

```
x = margin + col*(tileW + spacing)
y = margin + row*(tileH + spacing)
valid only if x + tileW <= sheetWidth and y + tileH <= sheetHeight, else no frame (-> error tile)
```

Constants: `FLOOR_TILE_SPACING = 2`, `WALL_TILE_SPACING = 6`, `WALL_TILE_H = 32`,
`WALL_BITMASK_COUNT = 16`, `TILED_SHEET_COLUMNS = 65` (64-colour palette + natural). These describe the
bake; at runtime the sheet's own `spacing`, `margin`, `columns` from sets.json are authoritative,
because `margin` is non-zero for the race sheets (1 px) and omitting it shifts every cell one
pixel (`render/sprites.ts:468-473`).

### 3.12 SHAREDLOGIC-12 Ground cell resolution, and `layoutToTileMap`

```
layoutToTileMap(layout) -> int[rows][cols]:
  for r in 0..rows, for c in 0..cols: map[r][c] = layout.tiles[r*cols + c]
```

If `tiles` is shorter than `n` the missing entries are JS `undefined` (not VOID, not a number). The
server never sends that; a native port should treat a missing entry as "error tile" rather than
reproduce `undefined`.

`groundCellRef(setName, localId)` (`floorTiles.ts:39-54`):

```
if localId < 0 or setName is undefined: return null           // VOID: nothing drawn, no warning
grid = sheetGrid(setName)
if grid undefined: warn once per name; return null            // set not loaded
if grid.columns <= 0: return null
row = floor(localId / grid.columns); col = localId % grid.columns
if row >= grid.rows: return null
return { sheet: setName, row, col }
```

Per-cell draw decision (`PhaserRenderer.ts:293-342`):

```
for each cell (r,c), tile = tileMap[r][c]:
  if tile == -1: skip (no ground)
  if !hasSheets(): draw flat fill #808080 at FLOOR_DEPTH
  else:
    setName = layout.floorSets?[ layout.tileFloorSet?[idx] ?? 0 ]
    ref = groundCellRef(setName, tile); frame = ref ? sheetFrame(ref) : null
    if frame null: draw flat fill CANVAS_ERROR_TILE_COLOR = "#FF00FF" at FLOOR_DEPTH
    else: draw frame (origin top-left at c*16, r*16), apply cellOrientation(tileFlip?[idx]) (3.13)
```

An unknown set name is never substituted with another sheet. `localIdFromPatternAndSwatch` is a v1
migration helper, not used by the client.

### 3.13 SHAREDLOGIC-13 Orientation algebra

`tileOrientation.ts`. Tiled's three flip bits resolved to a Phaser-style (flipX, flipY, angle). The
table is indexed by mask `H=1, V=2, D=4`:

| mask | bits | flipX | flipY | angle (deg CW, applied after mirrors) |
|---|---|---|---|---|
| 0 | none | false | false | 0 |
| 1 | H | true | false | 0 |
| 2 | V | false | true | 0 |
| 3 | H+V | true | true | 0 |
| 4 | D | false | true | 90 |
| 5 | D+H | false | false | 90 |
| 6 | D+V | false | false | 270 |
| 7 | D+H+V | true | false | 90 |

```
cellOrientation(bits) = (bits == 0 or undefined) ? row0 : TABLE[bits & 7]
orientationOf(h, v, d) = cellOrientation((h?1:0) | (v?2:0) | (d?4:0))      // same table for placements
```

A native renderer that does not use "mirror then rotate about the centre" must reproduce the same
final picture; the verification in `server/src/tileOrientation.int.test.ts` derives each row from the
corner mapping. Draw rules around it (renderer, but the shared contract):

- Ground cell: if `angle != 0` the origin moves to the centre and the position to
  `(px + 8, py + 8)` before rotating. Mirrors are applied in the picture's own space.
- Decal: if `angle != 0`, origin centre at `(d.x + d.width/2, d.y + d.height/2)` and flips come from
  the table (`PhaserRenderer.ts:357-362`); otherwise the placement's own `mirrored`/`flippedVertically`
  are used and the table is not consulted. The import sets the D bit only on square art.

Turn helpers:

```
quarterTurnsOf(angle):           // 0..3 or null
  if !isFinite(angle ?? 0): return null              // NaN, +-Inf -> null (not 0)
  if !angle: return 0                                // undefined, 0
  norm = ((angle % 360) + 360) % 360
  if norm % 90 != 0: return null
  return norm / 90

turnedExtent(w, h, angle):       // box a piece OCCUPIES, in px
  q = quarterTurnsOf(angle)
  q == 0 or q == 2  -> {w, h}
  q == 1 or q == 3  -> {w: h, h: w}                  // exact swap, never via cos(90)
  else (q null):
    rad = ((angle % 360) * PI) / 180
    c = |cos(rad)|; s = |sin(rad)|
    {w: Math.round(w*c + h*s), h: Math.round(w*s + h*c)}     // rounded to whole px before any cell division

turnFacing(dir, angle):          // clockwise on screen: DOWN -> LEFT -> UP -> RIGHT -> DOWN
  q = quarterTurnsOf(angle); if q is null or 0: return dir
  CW = [DOWN, LEFT, UP, RIGHT]; at = indexOf(CW, dir); at < 0 ? dir : CW[(at + q) % 4]
```

Note `turnFacing` returns `dir` unchanged for a non-quarter angle (q null), and `turnedExtent` for a
non-quarter angle uses `angle % 360` (JS sign-of-dividend, so `-37` uses `-37`, whose `cos`/`sin`
absolute values are the same as for 37).

Malformed inputs (verified by running the TS, completeness review):

- `cellOrientation(bits)` tests `!bits` first, so `0`, `undefined` and `NaN` are row 0. Otherwise
  `bits & 7` applies ToInt32: `-1 -> 7`, `2.5 -> 2`, `8 -> 0`, `15 -> 7`. A port that indexes with
  an unsigned or float mask must reproduce this.
- `turnedExtent(w, h, NaN)` and `turnedExtent(w, h, ±Infinity)` return `{w: NaN, h: NaN}`
  (`quarterTurnsOf` is null, then `cos(NaN)`). `entryFor` would then build an entry with NaN size and
  NaN footprint; the server never sends such an angle (Tiled writes a finite number). A port should
  treat a non-finite `angle` as an input error, not crash, and note that the TS output is NaN.

### 3.14 SHAREDLOGIC-14 Decal instances

`layoutSerializer.ts:230-250`. Constants: `DECAL_DEPTH = -99998.5` (constants.ts:293),
`WALK_OVER_DEPTH = -99998` (:277).

```
layoutToDecalInstances(decals):
  out = []
  for d in (decals ?? []):                          // paint order is preserved: it is the stacking order of flat decals
    entry = getCatalogEntry(d.id); skip if undefined       // catalog must be loaded first
    y = d.row * 16
    out.push {
      spriteId: d.id, width: entry.width, height: entry.height,
      x: d.col*16, y,
      zY: d.occludes ? y + entry.height : DECAL_DEPTH,
      mirrored: d.flippedHorizontally?true, flippedVertically: d.flippedVertically?true,
      flippedDiagonally: d.flippedDiagonally?true }     // flags only present when true
```

Flat decals all share one depth, so draw order among them is array order (a stable sort by depth
must keep insertion order for equal keys; Phaser does). Decals are drawn as statics and rebuilt when
the layout changes or when the catalog message arrives with decals present and the loading phase is
over (`OfficeScene.ts:1039`).

### 3.15 SHAREDLOGIC-15 Wall instances

`wallTiles.ts:28-123`, `wallEdges.ts:76-113`. Only when `hasSheets()` and `layout.walls` is set
(`PhaserRenderer.ts:402`).

```
latticeMask(walls, cols, rows, c, r):          // N=1 E=2 S=4 W=8
  m = 0
  if r > 0     and walls.vertical  [vIndex(cols, c,   r-1)]: m |= 1
  if c < cols  and walls.horizontal[hIndex(cols, c,   r  )]: m |= 2
  if r < rows  and walls.vertical  [vIndex(cols, c,   r  )]: m |= 4
  if c > 0     and walls.horizontal[hIndex(cols, c-1, r  )]: m |= 8

wallCell(sheet, piece, swatch):                // swatch is latticeColor/faces.color, null = natural
  sheet undefined -> null
  grid = sheetGrid(sheet); undefined -> warn once, null
  piece < 0 or piece >= grid.rows -> null
  return {sheet, row: piece, col: swatch === null ? 0 : swatch + 1}

getWallEdgeInstances(walls, cols, rows, setNames):
  if !hasSheets(): []
  authored = walls.latticePiece has any entry != null (null/undefined both count as "not painted")
  for r in 0..=rows, c in 0..=cols:               // lattice points, row-major
    li = r*(cols+1)+c
    painted = walls.latticePiece?[li];  derived = latticeMask(...)
    if authored ? painted == null : derived == 0: continue
    piece = painted ?? derived
    ref = wallCell(setNames[walls.latticeSet?[li] ?? 0], piece, walls.latticeColor?[li] ?? null); skip if null
    tileH = sheetGrid(ref.sheet)?.tileH ?? 16
    emit { ref, x: c*16 - 8, y: r*16 - 8 + (16 - tileH), zY: r*16 }

getWallFaceInstances(faces, cols, rows, setNames):
  if !hasSheets(): []                             // same guard as the edges
  for r in 0..rows, c in 0..cols:
    i = r*cols + c; piece = faces.piece[i]; skip if null/undefined
    ref = wallCell(setNames[faces.set?[i] ?? 0], piece, faces.color?[i] ?? null); skip if null
    emit { ref, x: c*16, y: r*16 + (16 - tileH), zY: (r+1)*16 }
```

Draw depth is `zY - 0.5` for both (`PhaserRenderer.ts:411`), so a wall sorts just behind furniture with
the same `zY`. Edge instances come first, then face instances (`[...edges, ...faces]`), which is the
creation order that breaks depth ties. Faces make their cell non-walkable server-side
(`faceBlockedTiles`); that is not a client concern.

Rule worth stating twice: if ANY lattice point has a painted piece, ONLY painted points draw; masks
are used only when nothing is authored (maps built in code).

### 3.16 SHAREDLOGIC-16 Furniture catalog

Message `{ type: "furnitureAssetsLoaded", catalog, spriteRefs, sprites }`. The client feeds
`{catalog, sprites, spriteRefs}` to `buildDynamicCatalog` (`bridge.ts:104-107`).

Catalog row (wire), observed on this repo's server (`assets.ts`, 1805 rows on 2026-11-26):

```
{ id, name?, label, file?, width, height, footprintW, footprintH,
  canSitOn?, sitFacing?, petCanSitOn?, canWalkOver?, decal?, backgroundTiles?, onState?,
  action?: Action, animationGroup?: string, frame?: int, durationMs?: int }
```

`spriteRefs` maps catalog id to `{ img, x, y, w, h }`: the image path relative to `assets/tiled` and
the rect inside it. The table includes atlas entries and grid-sheet tiles. `sprites` carries pixels
only for ids no ref covers (0 today).

```
buildDynamicCatalog(assets) -> bool:
  if !assets.catalog: return false                      // keep the old catalog
  if assets.spriteRefs: sink(assets.spriteRefs)         // client: setSpriteRefs
  entries = for each row: {
      id, label, footprintW, footprintH, width, height,
      + sprite        if assets.sprites?[id]
      + canSitOn:true if row.canSitOn truthy
      + sitFacing     if row.sitFacing !== undefined    // 0 (DOWN) is kept
      + petCanSitOn:true if truthy; canWalkOver:true if truthy; decal:true if truthy
      + backgroundTiles if truthy (so 0 is dropped)
      + onState if truthy; action if truthy }
  if entries empty: return false                        // keep the old catalog
  animationGroups.clear()
  collector[group] += {id, frame, durationMs ?? 200}  for rows with animationGroup && frame !== undefined
  for each group: sort by frame ascending (stable), store [{id, durationMs}]
  byId = map; FIRST row with a given id wins
  return true
getCatalogEntry(id) = byId?.get(id)           // undefined before the first build
catalogSize() = byId?.size ?? 0               // 0 until the message has arrived
```

Fields the entry does not keep: `name`, `file`, `animationGroup`, `frame`, `durationMs` (only the
groups survive). `DEFAULT_ANIMATION_FRAME_MS = 200`. A message with the same catalog again rebuilds
everything (it arrives on tileset hot-reload); the catalog size 0 check is how the client knows the
catalog has not arrived (`rebuildFurniture` returns false and keeps its dirty flag,
`OfficeScene.ts:1507`).

How art is found for an id (renderer, `render/sprites.ts`): first the baked atlas
(`atlas` manifest named in sets.json, default `png/baked/atlas-furniture.json`, with
`{image, width, height, gap, extrude, frames: {id: {x,y,w,h}}}`; the image's decoded size must equal
`width`x`height` or the atlas is discarded), then `spriteRefs[id]` (fetch
`{origin}/assets/tiled/{img}`, cut `{x,y,w,h}`), and no art means no draw. `MAX_REF_ATTEMPTS = 3`
fetches per image before giving up. This belongs to the art spec; it is listed because a
`FurnitureInstance.spriteId` is meaningless without it.

### 3.17 SHAREDLOGIC-17 `entryFor`

`furnitureCatalog.ts:193-239`. Input: a placement (or decal) with `id`, optional `width`, `height`,
`angle`. Output: the entry that applies to THAT placement, or undefined.

```
entry = getCatalogEntry(item.id); if undefined: return undefined
placedW = item.width  || entry.width            // 0 and undefined both fall back
placedH = item.height || entry.height
{w: width, h: height} = turnedExtent(placedW, placedH, item.angle)
if width == entry.width and height == entry.height: return entry          // shared entry, no copy
footprintH = max(1, ceil(height / 16))
return { ...entry, width, height,
         footprintW: max(1, ceil(width / 16)), footprintH,
         backgroundTiles (only if entry.backgroundTiles is truthy):
              min(footprintH, floor(entry.backgroundTiles * (height / entry.height))) }
```

A catalog entry unchanged by a resize/turn is returned as-is (object identity). The `width/height`
of the result is the box the piece OCCUPIES; the ART keeps its own size (`artWidth/artHeight` in 3.20).
`footprintW/H` of an unresized, unturned piece come from the catalog row (not recomputed).
`ceil` and `floor` on exact multiples are exact, so `32/16 = 2` stays 2; the 37 degree case rounds to
whole pixels first (35x32 for 32x16, not 35.19x32.04).

### 3.18 SHAREDLOGIC-18 Placement behaviour resolvers

`furnitureCatalog.ts:254-373`. Pattern: placement override, else catalog default, else the "does
nothing" value. `??` means "undefined or null only", so an explicit `false` override wins.

```
resolveCanSitOn(item, entry)       = item.canSitOn ?? entry?.canSitOn ?? false
resolvePetCanSitOn(item, entry)    = item.petCanSitOn ?? entry?.petCanSitOn ?? false
resolveCanWalkOver(item, entry)    = item.canWalkOver ?? entry?.canWalkOver ?? false
resolveBackgroundTiles(item,entry) = item.backgroundTiles ?? entry?.backgroundTiles ?? 0
effectiveAction(item, entry)       = item.action ?? entry?.action ?? null
resolveOnState(item, entry):  s = item.onState ?? entry?.onState; return (s and s != item.id) ? s : item.id
resolveSitFacing(item, entry):
  if item.sitFacing !== undefined: return item.sitFacing                     // literal, NOT turned
  base = entry?.sitFacing ?? UP
  mirrored = mirrorFacing(base, item.flippedHorizontally, item.flippedVertically)
  return turnFacing(mirrored, item.angle)
mirrorFacing(dir, h, v):  if h: LEFT<->RIGHT swap; then if v: UP<->DOWN swap  (each independent, in that order)

isClickAction(a):
  if !a: false
  if a.kind in {raceGate, raceStart}: false
  return a.kind != appliance and a.kind != talkingObject
```

`isClickAction` is a TypeScript type guard: true means "clicking this furniture walks up and fires
it". `appliance` has its own approach path and `talkingObject` is fired by the clock. Kinds a build
does not know (e.g. a future one) return true. The client uses it in `actionAt` (3.22). The
server's decision for what a click may do uses the same function; a disagreement is a dead click or
a walk to nothing.

### 3.19 SHAREDLOGIC-19 On-state overlay

The map names only the OFF art id of a placement. The room syncs `RoomState.furnitureOn`, the set of
placement `uid`s that are switched on (a seated agent's monitor, a clicked light). Client rule
(`OfficeScene.ts:1507-1520`):

```
rebuildFurniture():
  if catalogSize() == 0: return false          // caller keeps its dirty flag
  on = set(room.state.furnitureOn ?? [])
  for f in layout.furniture:
    entry = entryFor(f)
    id = (entry exists and f.uid in on) ? resolveOnState(f, entry) : f.id
    placement = (id == f.id) ? f : { ...f, id }
  furnitureInstances = layoutToFurnitureInstances(placements)
  return true
```

It runs whenever the layout message arrives, the catalog message arrives, or `furnitureOn` changes.
Note `entryFor(f)` is taken for the ORIGINAL id; instance building then resolves `entryFor` again for
the swapped id. The ON art id is prefetched with the map during the loading phase: for every
placement, `resolveOnState(f, entryFor(f))`, and if it differs from `f.id` that id is added to the
prefetch set (`OfficeScene.ts:795-796`).

### 3.20 SHAREDLOGIC-20 Furniture instance stacking

`layoutSerializer.ts:125-207`. Input: the placement list (after 3.19). Output: `FurnitureInstance[]`
in STACK ORDER, which is also the order in which the renderer creates draw objects.

```
stackOrder = placements sorted by (zOffset ?? 0) ascending, ties by original index   // stable
topByTile = {}                                    // "col,row" -> highest zY so far
for item in stackOrder:
  entry = entryFor(item); skip if undefined       // catalog does not know the id: nothing is emitted
  x = item.col*16; y = item.row*16; zY = y + entry.height
  if resolveCanSitOn(item, entry):
     if resolveSitFacing(item, entry) == UP:
         zY = (item.row + entry.footprintH)*16 + 1          // seat's back occludes the sitter
     else:
         zY = (item.row + 1)*16                              // sitter in front of the seat
  if resolveCanWalkOver(item, entry):
     zY = WALK_OVER_DEPTH                                    // does not take part in stacking at all
  else:
     bg = resolveBackgroundTiles(item, entry)
     tiles = { (item.col+dc, item.row+dr) : dr in bg..footprintH-1, dc in 0..footprintW-1 }
     for t in tiles: below = topByTile[t]; if below defined and below >= zY: zY = below + 0.5
     for t in tiles: topByTile[t] = max(topByTile[t] ?? 0, zY)
  emit { spriteId: item.id, width: entry.width, height: entry.height, x, y, zY,
         mirrored: true if item.flippedHorizontally, flippedVertically: true if item.flippedVertically,
         (if item.angle truthy) angle: item.angle,
              artWidth:  item.width  || getCatalogEntry(item.id)?.width  || entry.width,
              artHeight: item.height || getCatalogEntry(item.id)?.height || entry.height,
         opacity: item.opacity (only if defined and < 1) }
```

Notes that decide parity:

- `zY` raise is `+0.5` and is evaluated over tiles in the loop order shown (the `for t` loops run
  twice: first read-and-raise on all tiles, then write on all tiles). The raise uses the value as it
  stands after earlier tiles of the same item raised it (`zY` is mutated inside the first loop).
- `topByTile` stores `max(old, zY)` with `old` defaulting to 0. A walk-over piece never writes it.
- An instance with an `angle` is drawn at the ART size (`artWidth x artHeight`) rotated inside the
  OCCUPIED box `width x height`, centred. Draw position for a turned piece is
  `(x + width/2, y + height/2)` with origin (0.5, 0.5) (`PhaserRenderer.ts:555-562`); unturned is
  top-left origin at `(x, y)`.
- Rotation direction: positive `angle` degrees are clockwise on screen.
- Opacity is sent as given only when below 1; absent means opaque.
- `flippedDiagonally` is not applied to furniture instances (only decals carry it).
- Depth used for draw order is `zY` directly. Characters and pets use their own formulae (3.31), so
  a character at ground y sorts against furniture by comparing these numbers.

`getBlockedTiles`, `layoutToSitPoints`, `getReachThroughTiles`, `getBlockedFloorTiles`,
`getPointTiles` in the same file are server/engine functions and are not used by the client.

### 3.21 SHAREDLOGIC-21 Furniture animation timeline

`animationFrameAt(type, elapsedMs)` (`furnitureCatalog.ts:388-399`):

```
frames = the FIRST animation group (in group creation order) that contains an entry with id == type;  none -> return null
total  = sum of durationMs
if total <= 0: return frames[0].id
t = elapsedMs % total                      // elapsedMs is the scene clock in ms (Phaser time.now); any non-negative number
for f in frames: if t < f.durationMs: return f.id; t -= f.durationMs
return last frame id
```

Any id of the group is a valid `type`, not only frame 0 (it finds the group by membership). The
renderer asks once per furniture-list rebuild whether `animationFrameAt(spriteId, 0) !== null` to
decide which instances animate; those are re-resolved every rendered frame with the scene clock, and
the texture is changed only when the returned id differs from the one shown. The phase is
presentation timing and differs between viewers. The scene clock origin is the start of the Phaser
scene, not wall-clock; native may use its own monotonic clock from process start of the world view.
On this repo's catalog: 6 animation groups, all `durationMs = 200`, `GOLDFISH_1__anim` is one of them
(verified by `assets.ts` output on 2026-11-26).

### 3.22 SHAREDLOGIC-22 Client tile queries over the placement list

These live in `OfficeScene.ts` and decide hit-testing against the shared resolvers. All iterate the
placement list AFTER the on-state overlay (3.19), in array order, and return the first match.

| Query | Rule | Ref |
|---|---|---|
| `isSeatTile(col,row)` | any `f` with `resolveCanSitOn(f,entry)` where `f.col <= col < f.col+entry.footprintW` and `f.row + bg <= row < f.row + entry.footprintH`, `bg = resolveBackgroundTiles(f,entry)` | :1524 |
| `actionAt(col,row)` | first `f` whose full footprint (`f.col..+footprintW`, `f.row..+footprintH`, background rows included) covers the tile AND `isClickAction(effectiveAction(f,entry))`; returns `{col:f.col,row:f.row,action,name:f.name}` (the ANCHOR, not the clicked tile) | :1543 |
| `applianceAt(col,row)` | first `f` covering the tile with `effectiveAction(f,entry)?.kind == "appliance"`; returns its anchor | :1557 |
| `meetingRoomNameAt(col,row)` | `layout.tileActions?.[row*cols+col]`; if `kind == "meetingRoom"` its `meetingRoomName`, else undefined | :4412 |
| `bubbleAnchorPoint` (character) | `x = ch.x`, `y = ch.y + sit - headOff`, `sit = (state == "type") ? 6 : 0`, `headOff = (32 * getCharacterSize(skin).h) / 32`, which is always 32 on the client (see 3.27); character not found means the bubble is dropped | :5764 |
| `bubbleAnchorPoint` (furniture) | the placement whose `col,row` equals the anchor; `x = (f.col + footprintW/2)*16`, `y = f.row*16 - 2`; `footprintW` from `entryFor`, default 1 | :5764-5775 |

`getCharacterSize(skin).h` (3.27) supplies the frame height. The click flow that uses these (walk
there, server picks the stand tile, `actionReady` fires) is a UI/wire matter, but the PRIORITY of the
queries is a rule both sides must agree on, so it is stated here (`OfficeScene.ts:2247-2300`,
added by the completeness review):

```
left click released on the world (own avatar exists):
  kart = kartHitTest(world point); if kart: (double click only) send kartApproach{kartId}; STOP (single click on a kart does nothing else)
  col = floor(wx/16); row = floor(wy/16)
  action = actionAt(col,row); appliance = applianceAt(col,row); seat = isSeatTile(col,row)
  if doubled and (action or appliance or seat): nothing                    // second click of a double click is swallowed
  else if action and action.action.kind == "meetingRoom": toggle the conference at the ANCHOR,
       name = action.action.meetingRoomName ?? action.name
  else if action:    send actionApproach{col: anchor.col, row: anchor.row}
  else if appliance: send applianceApproach{col: anchor.col, row: anchor.row}
  else if seat:      send playerSitAt{col, row}                            // the CLICKED tile, not an anchor
  else if doubled:   send playerMove{col, row}                             // a single click on floor does nothing
right click released: send playerWarp{col, row}
```

Other per-character geometry the same overlays use (all with `sit = 6` when `state == "type"`, else
0, and `h = getCharacterSize(skin).h`, i.e. 32 on the client, see 3.27):

| Overlay | Anchor (world px) | Ref |
|---|---|---|
| hover/click hit box | `cx = ch.x`, `cy = ch.y + sit`; inside iff `cx - w/2 <= wx <= cx + w/2` and `cy - 24*h/32 <= wy <= cy` (inclusive), `w = getCharacterSize(skin).w` (16 on the client); among hits the LARGEST `cy` wins, ties keep the first in map iteration order | `:2538-2560` |
| name label | `(ch.x, ch.y + sit - 20*h/32)`, rounded to screen px after projection | `:5606` |
| chat bubble lifetime | `until = now + min(12000, max(5000, 2500 + text.length*55))` ms (UTF-16 length); expired or anchor gone means removed | `:5758` |

`ch.x/ch.y` above are the interpolated positions (`?? tx/ty` before the first interpolation).

### 3.23 SHAREDLOGIC-23 Television geometry

`office/tvScreen.ts`. Constants:

| Name | Value | Meaning |
|---|---|---|
| `TV_MAX_FRAME_W` / `TV_MAX_FRAME_H` | 128 / 96 | a frame is scaled to fit this, aspect kept, never scaled up |
| `TV_MAX_FRAMES` | 48 | most frames per picture |
| `TV_SHEET_MAX_W` | 2048 | packed sheet never wider than this |
| `TV_DEFAULT_DELAY_MS` / `TV_MAX_DELAY_MS` | 100 / 10 000 | |
| `TV_SCREEN_KEY_RE` | `^\d{1,4},\d{1,4}$` | a screen key `col,row` |
| `TV_UPLOAD_HEADER` | `x-pixel-tv` | HTTP header carrying metadata (lower case) |
| `MAX_RECT` (private) | 4096 | bound on a screen rect number |

```
tvFrameDelay(ms): n = Math.round(Number(ms)); if !isFinite(n) or n <= 10: 100; else min(n, 10000)
tvScreenKey(col,row) = "{col},{row}"
tvGrid(fw, fh, frames):
  cols = max(1, min(frames, floor(2048 / max(1, fw))))
  rows = max(1, ceil(frames / cols))
  {cols, rows, width: cols*fw, height: rows*fh}
tvFrameRect(i, fw, fh, cols) = { x: (i % cols)*fw, y: floor(i / cols)*fh }

parseTvScreenRect(value):                       // string "x,y,w,h" or object {x,y,w,h}; else undefined
  string: if blank -> undefined; parts = split(",").map(trim)
  object: parts = [v.x, v.y, v.w, v.h]
  other:  undefined
  if parts.length != 4: undefined
  nums = parts.map(p => (typeof p == number || (typeof p == string and /^\d+$/ matches p)) ? Number(p) : NaN)
  if any not integer or < 0 or > 4096: undefined
  if w < 1 or h < 1: undefined
  return {x,y,w,h}

tvScreenWorldRect(at, drawW, drawH, artW, artH, rect):     // glass in WORLD px
  if rect undefined or artW <= 0 or artH <= 0: {x: at.x, y: at.y, w: drawW, h: drawH}
  sx = drawW/artW; sy = drawH/artH
  {x: at.x + rect.x*sx, y: at.y + rect.y*sy, w: rect.w*sx, h: rect.h*sy}
```

`"01,02,03,04"` parses (digits only, leading zeros fine). `{x:1.5,...}` and `"-1,..."` are rejected.
A `tvScreen` action with a bad rect means the whole piece is the glass.

The CLIENT never calls `parseTvScreenRect`: the server parses the tile/placement property at import,
and the client takes `action.screen` from the catalog row or the placement as an already-parsed
`{x,y,w,h}` object or absent. The bundled catalog has exactly one such entry today:
`CRT_TV` with `action = {kind:"tvScreen", screen:{x:5, y:14, w:38, h:25}}` (verified against
`loadAssetBundle()` output, completeness review). A native port needs `parseTvScreenRect` only for its
golden tests or a future editor.

Targets the client computes (`OfficeScene.ts:1225-1244`): for each placement whose
`effectiveAction(f, entry).kind == "tvScreen"` and that is NOT turned (`f.angle` truthy skips it):

```
art  = getCatalogEntry(f.id); artW = art?.width ?? entry.width; artH = art?.height ?? entry.height
rect = action.screen
if rect and f.flippedHorizontally: rect = {...rect, x: artW - rect.x - rect.w}      // mirrors the RECT, not the picture
if rect and f.flippedVertically:   rect = {...rect, y: artH - rect.y - rect.h}
x = f.col*16; y = f.row*16
inst = furnitureInstances.find(i => i.x == x && i.y == y && i.spriteId == f.id)
r = tvScreenWorldRect({x,y}, entry.width, entry.height, artW, artH, rect)
target = { key: tvScreenKey(f.col, f.row), ...r, depth: inst?.zY ?? y + entry.height }
```

Synced state per television (`RoomState.tvScreens`, a map keyed by screen key): `src` (string,
`/tv/<zone>/<col,row>/<hash>`), `frameW`, `frameH` (uint16), `delays` (uint16 array, ms, one per
frame; a still picture has one). Client decode (`OfficeScene.ts:1200-1218`), on add and on every
change of an entry: `src = String(tv.src ?? "")`, `frameW = Number(tv.frameW) || 1`,
`frameH = Number(tv.frameH) || 1` (0 becomes 1), `delays = [...tv.delays].map(Number)`; removal
deletes the key. Each of these marks the TV layer dirty and wakes the loop; the layer is re-set from
`tvTargets()` and this map on the next frame (also whenever the furniture list was rebuilt). Fetch: `GET {origin}{src}` through the authenticated fetch; the
route answers 200 `image/png` with `ETag: "<hash>"`, `Cache-Control: private, max-age=31536000,
immutable`; 404 for any hash that is not the current one; 401 without a session
(`server/src/tvScreenApi.ts:118-133`). The hash is 24 lower-case hex characters.

### 3.24 SHAREDLOGIC-24 Television picture packing and playback

Packing is client work and the output must pass the server gate (`screenFromPng`, `tvScreenApi.ts`).

```
fitFrame(w, h): s = min(1, 128/w, 96/h); {w: max(1, round(w*s)), h: max(1, round(h*s))}        // Math.round

thinFrames(delays[], max=48):
  n = len(delays)
  if n <= max: keep = [0..n), out = delays.map(tvFrameDelay)
  else:
    keep[k] = floor(k*n/max) for k in 0..max
    out[k] = min(65535, sum over i in keep[k] .. (k+1<max ? keep[k+1] : n) of tvFrameDelay(delays[i]))
  // a thinned GIF keeps its total duration by summing the delays of the frames it stands in for

pack(srcW, srcH, delays):
  frame = fitFrame(srcW, srcH);  grid = tvGrid(frame.w, frame.h, len(delays))
  canvas grid.width x grid.height, transparent; draw frame i scaled into tvFrameRect(i, frame.w, frame.h, grid.cols)
    with high-quality smoothing (resampling filter is not specified by the server; any is accepted)
  encode PNG (8-bit RGBA non-interlaced)
```

Input rules: file larger than 50 MiB (`MAX_FILE_BYTES = 50*1024*1024`) is refused with
`That file is too big (50 MB at most).`; GIF is recognised by signature (`isGif`) and every frame
composited by the GIF decoder (frame disposal semantics are the media spec's); a non-GIF must be
decodable as an image else `That file is not a picture this browser can open.`; a still picture is
one frame with delay `tvFrameDelay(0) = 100`.

Upload (`ui/tvDialog.ts:44-63`): `POST /tv/screen`, body = the PNG, headers
`content-type: image/png` and
`x-pixel-tv: {"ticket": <ticket>, "frameW": w, "frameH": h, "delays": [ms, ...]}` (JSON, key order
as written, at most 2048 bytes). A non-2xx answer shows `Refused: {body.error}` when the body is JSON
with a string `error`, else `Refused: HTTP {status}`; a thrown error shows its message; a 2xx closes
the dialog (the picture then arrives through the synced `tvScreens`, not through the response). The
file chooser accepts `image/*,.gif`; the dialog offers "Switch off" (the clear call) only when
`tvScreenReady.showing` is true. Clear: `POST /tv/screen/clear` with header `{"ticket": ...}` only. The ticket comes from
the room message `{type:"tvScreenReady", ticket: string, showing: bool}` sent on arriving at a
television (`OfficeScene.ts:999-1003`); it is single-use and bound to the account.
Server gate (informational, this is what the packing must satisfy): body at most 3 MiB
(`MAX_TV_PNG_BYTES`), PNG 8-bit non-interlaced, `1 <= frames <= 48`, `1 <= frameW <= 128`,
`1 <= frameH <= 96`, and the PNG's width and height must equal `tvGrid(frameW, frameH, frames)`
exactly; statuses 401 (no session), 400 (bad meta / count / sheet), 403 (bad ticket).

Playback (`render/tvScreens.ts`), the shared half of drawing a picture:

```
on load of picture src:
  cols = max(1, floor(texW / frameW)); rows = max(1, floor(texH / frameH))
  frames = max(1, min(len(delays), cols*rows))              // never slices past the image
  frame i rect = tvFrameRect(i, frameW, frameH, cols)
  filter: LINEAR (the picture is a photo scaled onto a few dozen px of glass)
per television when first shown: startedAt = scene clock now; delays = show.delays[0..frames); total = sum(delays)
each loop pass (only if delays.len >= 2 and total > 0):
  t = (now - startedAt) % total; f = 0
  while f < len-1 and t >= delays[f]: t -= delays[f]; f += 1
  set frame f if it changed
draw: black back plate #050505 over the glass rect; picture centred, scaled by min(glass.w/frameW, glass.h/frameH) ("contain")
depth: back = target.depth + 0.004, picture = target.depth + 0.005
```

A television "animates" (keeps the loop awake) when any shown picture has two or more delays.
Pictures are keyed by `src` (hash in the URL), loaded once, and removed when no television shows
them; a replaced picture changes `src`.

Details added by the completeness review (`render/tvScreens.ts:110-200`):

- A television whose `src` changes destroys its draw objects and is re-created: frame 0, `startedAt`
  reset. The same `src` keeps its phase across re-sets.
- Only targets that have a `showing` entry are considered; a target with no entry draws nothing (no
  black plate either).
- A picture whose fetch or decode fails is logged (`[tv] could not load a picture`) and NOT
  remembered as failed: the in-flight flag is cleared, so the next reconcile (any `tvScreens` change
  or furniture rebuild) fetches it again. There is no retry cap.
- A picture that finishes loading after no television wants its `src` any more is discarded.

### 3.25 SHAREDLOGIC-25 Pose to column

`sprites/poseFrames.ts`. Sheets have four direction rows in the order `down, up, right, left`
(`SHEET_ROWS`), and a pose is a COLUMN. `Direction` numbers are NOT row numbers.

```
sheetRowForDir(dir):  UP -> 1,  RIGHT -> 2,  LEFT -> 3,  anything else (DOWN, unknown) -> 0
```

A track claims the next `frames` columns in spec order:

```
slots(spec): off = 0; for t in spec.tracks: slot[t.name] = {start: off, count: t.frames, play: t.play}; off += t.frames
            // duplicate track names: the LAST one wins in the map but the offsets still accumulate for both
standColumn(spec) = walk slot exists ? walk.start + min(1, walk.count - 1) : 1
sequence(slot, available):
  if slot undefined: null
  cols = [slot.start + i  for i in 0..slot.count  if slot.start + i < available]        // a spec may claim more than the sheet has
  if cols empty: null
  if slot.play == pingpong and len(cols) > 2: for i = len(cols)-2 down to 1: cols.push(cols[i])      // 0,1,2 -> 0,1,2,1
  cols
POSE_FALLBACK = { drink: coffee, feed: drink }
poseChain(pose): chain = [pose]; follow POSE_FALLBACK while unseen; if "idle" not in chain: append "idle"
wrap(cols, frame) = cols[((frame % len) + len) % len]       // frame may be negative or any integer

poseFrame(spec, pose, frame, available):
  s = spec ?? DEFAULT_CHARACTER_SPEC
  own = sequence(slots(s)[pose], available); if own: return {col: wrap(own), synthSit: false}
  if pose == "sit": return {col: min(standColumn(s), max(0, available - 1)), synthSit: true}      // BEFORE the chain
  for name in poseChain(pose)[1..]: b = sequence(slots(s)[name], available); if b: return {col: wrap(b), synthSit: false}
  return {col: min(standColumn(s), max(0, available - 1)), synthSit: false}

posePlaybackLength(spec, pose, available):
  own = sequence(...pose...);  if own: len(own)
  if pose == "sit": 1
  for name in poseChain(pose)[1..]: b = sequence(...); if b: len(b)
  1
```

`available` is the number of columns the registered sheet actually has: `max(1, floor(bitmapWidth /
frameW))` (`art/sheetStore.ts:48`); `0` when the skin has no sheet (`sheetColumns` returns 0). The two
functions must stay in lock step: the animation clock advances `frame` modulo
`posePlaybackLength`, the renderer indexes with `poseFrame`. The `synthSit` flag means "draw the
stand column shifted DOWN by `max(2, round(frameH * 0.28))` pixels, clipped to the frame"
(`sheetStore.ts:103`, `synthesizeSitFrame` `spriteData.ts:325`): rows `y >= dy` take source row
`y - dy`, rows `y < dy` are transparent. That uses `Math.round`.

Cell fetch (`sheetStore.ts:85-107`): `c = clamp(col, 0, cols-1)`; `wantRow = sheetRowForDir(dir)`;
`mirror = (wantRow == 3 and rows < 4)` and then `srcRow = mirror ? 2 : min(wantRow, rows - 1)`: a
three-row legacy sheet draws `left` as the horizontally mirrored `right` row, once, at pack time.
The rect cut is `(c*frameW, srcRow*frameH, frameW, frameH)`.

How a character and a pet are resolved (`PhaserRenderer.ts:823-824, 1219-1221`):

```
character: pose = ch.pose ?? getCharacterPose(ch)               // synced pose wins; getCharacterPose is a fallback only
           cell = poseFrame(getSkinSpec(ch.skin), pose, ch.frame, sheetColumns(ch.skin))
pet:       sheetId = "{kind}_{variant}"                         // kind is the NAME: dog/cat/bird
           cell = poseFrame(getPetSpec(kind, variant), petPose(pet), pet.frame, sheetColumns(sheetId))
```

`ch.frame` is local (3.28); `pet.frame` is synced (server-advanced). **Parity quirk**: the pet sheet
id uses `variant` as is, but `getPetSpec` reduces it modulo the number of pet templates of that kind
(`variant % (n || 1)`). With the bundled data (two variants per kind) the two agree for `variant < 2`.
A port should replicate the asymmetry exactly or restrict both to in-range variants.

Golden vectors (generated by running the TS, section 8.3): default character spec, 7 columns:
walk frames 0..5 give columns `0,1,2,1,0,1`; typing `3,4,3`; sit `{col:1, synthSit:true}`;
drink (no coffee columns drawn on a 7-column sheet) `1,1,1`; pet spec, 8 columns: walk `0,1,2,1,0`,
sit has length 2, feed `5,5` (idle), talk `6,7,6`, talk with only 6 columns `5` (idle).

### 3.26 SHAREDLOGIC-26 Specs and pet config

`sprites/characterSpec.ts`.

```
MAX_CHAR_DIM = 64; MAX_TRACK_FRAMES = 64; MAX_SHEET_CELLS = 4*24*64*64 = 393216; COFFEE_FRAME_COUNT = 2
DEFAULT_CHARACTER_SPEC = frame 16x32; tracks: walk 3 pingpong, typing 2 loop, reading 2 loop, coffee 2 loop     // 9 columns
PET_SPRITE_SPEC        = frame 16x16; tracks: walk 3 pingpong, sit 2 loop, idle 1 loop, talk 2 loop            // 8 columns
DEFAULT_PET_CONFIG = { active: true, minSec: 60, maxSec: 180, maxConcurrent: 1,
                       behaviors: { rest, chase, flee, feedDrink, talk: all true } }
```

```
resolveCharacterSpec(input):               // never throws
  obj = input if a non-null object else {}
  clampDim(v, fallback): n = Math.round(Number(v)); if !isFinite(n) or n < 1: fallback; else min(64, n)
  frame = { w: clampDim(obj.frame?.w, 16), h: clampDim(obj.frame?.h, 32) }
  tracks = DEFAULT tracks
  if obj.tracks is an array:
     parsed = []
     for t in obj.tracks: skip non-objects
        name = (typeof t.name == string) ? trim(t.name) : ""; frames = Math.round(Number(t.frames))
        skip if name == "" or !isFinite(frames) or frames < 1 or frames > 64
        parsed.push { name, frames, play: t.play == "pingpong" ? "pingpong" : "loop" }
     if parsed non-empty: tracks = parsed
  {frame, tracks}

resolvePetConfig(input):
  o = input if object else {}
  clampSec(v, d): n = Math.round(Number(v)); isFinite(n) ? max(5, min(3600, n)) : d
  min = clampSec(o.minSec, 60); max = clampSec(o.maxSec, 180); if min > max: swap
  mc = Math.round(Number(o.maxConcurrent)); maxConcurrent = isFinite(mc) ? max(1, min(8, mc)) : 1
  b = o.behaviors if object else {};  bool(v, d) = (typeof v == boolean) ? v : d
  active = (o.active !== false)                          // anything but literal false is true
  behaviors = { rest: bool(b.rest, true),
                chase: bool(b.chase, bool(b.chaseCats, true)),
                flee: bool(b.flee, bool(b.fleeDogs, true)),
                feedDrink: bool(b.feedDrink, bool(b.drink, true)),
                talk: bool(b.talk, true) }
specFrameCount(spec) = sum of track.frames
```

`Number(undefined)` is NaN (so `Math.round(NaN)` is NaN and the default applies); `Number(null)` is 0
(so `maxConcurrent: null` clamps to 1 and `minSec: null` clamps to 5, not to the default). Port
`Number()` semantics for JSON values: number as is, string via 3.0 rules, `true` is 1, `false` is 0,
null is 0, array/object NaN (an array of one number coerces through its string; ignore that case).

Golden vectors: `resolvePetConfig({minSec:500,maxSec:2,maxConcurrent:99,behaviors:{chaseCats:false,drink:false,flee:"no"}})`
gives `{active:true,minSec:5,maxSec:500,maxConcurrent:8,behaviors:{rest:true,chase:false,flee:true,feedDrink:false,talk:true}}`;
`resolveCharacterSpec({frame:{w:100,h:0},tracks:[{name:" walk ",frames:70},{name:"a",frames:2.6,play:"pingpong"},{name:"",frames:2},5]})`
gives `{frame:{w:64,h:32},tracks:[{name:"a",frames:3,play:"pingpong"}]}`.

### 3.27 SHAREDLOGIC-27 Skin and pet template store

`sprites/spriteData.ts`. Module state: `loadedCharacters: [{id, data}] | null`, `charById`,
`loadedDogs/Cats/Birds`, `loadedPets {dog,cat,bird: LoadedCharacterData[]}`, `petConfigCache`.
`data` is metadata only on the client (`name?`, `spec?`, `petConfig?`; pixel rows are absent because
art is a PNG sheet).

```
setCharacterTemplates(list):  loadedCharacters = list;  charById = id -> data  (rebuilt)
upsertCharacterTemplate(id, data): charById[id] = data; replace list entry with that id, else APPEND; clear cached sprites for id
removeCharacterTemplate(id): remove from charById and list
firstSkinId() = loadedCharacters[0]?.id ?? "char_0"
getSkinIds() = ids in list order or []
getLoadedCharacterCount() = loadedCharacters ? len : 6          // PALETTE_COUNT, constants.ts:248
getSkinSpec(skin) = charById[skin]?.spec ?? DEFAULT_CHARACTER_SPEC       // NO fallback to the first skin
getCharacterSize(skin):                                                   // client: OfficeScene.ts:5843,5855
  f = (charById[skin] ?? loadedCharacters[0]?.data)?.down?.[0]
  if f has rows: {w: f[0].length ?? 16, h: f.length}
  else {16, 32}
```

On the client `data.down` is absent (no pixels), so `getCharacterSize` ALWAYS answers `{16, 32}` there,
whatever the real frame size. The overlays that scale by "frame height" therefore use two different
sources: `OfficeScene.ts` tooltip/bubble code calls `getCharacterSize` (always 32 on the client), while
`PhaserRenderer.drawCharacter` uses `sheetFrameSize(ch.skin).h` (the real sheet frame). **A native
port must keep both** or the tooltip tip offset and the chat-bubble anchor will differ from the
original for 64-tall characters. The drawn sprite and its bubble/markers use the sheet frame height.

```
setPetTemplates(dogs, cats, birds=[]): store; loadedPets[kind] = each mapped to {down,up,right,left,name,
                                          spec: p.spec ?? PET_SPRITE_SPEC, petConfig}; petConfigCache.clear()
getPetSpec(kind, variant): arr = loadedPets[kind]; arr?.[variant % (arr.length || 1)]?.spec ?? PET_SPRITE_SPEC
getPetRoster(): for kind in [dog, cat, bird]: for (variant, data) in loadedPets[kind]: {kind, variant, data}
getPetConfig(kind, variant): index = variant % (len || 1); key = "{kind}_{index}"; cached
    resolvePetConfig(arr?.[index]?.petConfig), frozen
```

Messages that feed it (`net/bridge.ts:62-135`):

| Message | Effect |
|---|---|
| `providerCapabilities {readingTools[], subagentToolNames[]}` | `setProviderCapabilities` (3.29) |
| `characterSpritesLoaded {characters:[{id, data}], bundledIds?: string[]}` | for each: `data` = entry after `withSheet`; `setCharacterTemplates(list)`; then re-apply stored `pa:` avatars with `upsertCharacterTemplate`. `bundledIds` is kept by the scene (which skins are gallery templates). The promise resolves after all sheets are fetched. |
| `playerAvatar {id, url?, ...entry}` | `withSheet(id, url ? entry : legacy data)`; remember in the avatar map; `upsertCharacterTemplate` |
| `playerAvatarGone {id}` | forget the avatar; `removeCharacterTemplate`; drop its sheet |
| `petSpritesLoaded {dogs[], cats[], birds[]}` | sheet id of the i-th entry of a kind is `"{kind}_{i}"`; `setPetTemplates(dogs,cats,birds)` |
| `furnitureAssetsLoaded` | 3.16 |
| `layoutLoaded` | 3.10 |

`withSheet(id, entry)`: if `entry.url` is absent return the entry unchanged (no sheet). Else frame
size = `entry.artFrame ?? entry.spec?.frame ?? {16, 32}`; fetch `entry.url` (relative to the server
origin, authenticated) as an image; register the sheet under `id` with that frame size. A failed
fetch logs `[bridge] could not load art {url} ...`, the entry is still returned (metadata stored, no
sheet), and the renderer then skips that character (3.8). `artFrame` is sent by the server for every
entry: pets get the 16x16 fallback when the entry carries no spec
(`server/src/art/artUrl.ts:83-115`). The entry's `url` has the form `/art/<kind>/<id>?v=<hash>`.

Wire name `playerAvatar.id` is the full skin id including the `pa:` prefix.

Additions from the completeness review:

- **The wire `spec` is used RAW.** No client path calls `resolveCharacterSpec` on a received entry;
  `getSkinSpec`/`getPetSpec` return `data.spec` exactly as it arrived (the server validates at save
  time and `withArtUrl` passes it through, `server/src/art/artUrl.ts:98-115`). A spec without a
  `tracks` array would make the TS throw a TypeError in `poseFrame`/`posePlaybackLength` (whether
  that is contained per frame or breaks the scene update is **[NOT VERIFIED]**). A native decoder must accept the same shapes; it must NOT normalise through
  `resolveCharacterSpec`, because that would change the column layout of a sheet whose spec carries,
  for example, a track of 70 frames that the TS would honour. If a decoder must reject something,
  reject the whole entry and treat the skin as having no spec (`DEFAULT_CHARACTER_SPEC`), and record
  the deviation.
- `getCharacterTemplates()` returns the stored list (`null` before the first
  `characterSpritesLoaded`); the client uses it, with `getPetRoster()`, for the skin picker and editor
  thumbnails (`art/templates.ts`), filtering gallery entries with `!isPlayerAvatarSkin(id)`.
- `withLeftRow` (mirror `right` into `left` when `left` is missing) runs on every set/upsert but is a
  no-op on the client, which holds no pixel rows.
- Legacy path: a `playerAvatar` without `url` carries pixel rows in `data`. Then no sheet is
  registered (the avatar is not drawn), but `getCharacterSize(id)` answers the REAL size from
  `data.down[0]`, so that one skin's tooltip/label/bubble offsets differ from the 32 px default. The
  same holds for a `characterSpritesLoaded` entry the server could not give a URL (a broken row is
  "passed through untouched", `artUrl.ts:90`). No current server sends either for bundled art.
- Re-sends are not reconciled against sheets: a skin removed from a later `characterSpritesLoaded`
  keeps its registered sheet (only `playerAvatarGone` calls `forgetSheet`).

### 3.28 SHAREDLOGIC-28 Cadence and animation clock

`poseCadence.ts`, constants from `constants.ts`.

| Pose | Character ms | Pet ms |
|---|---|---|
| walk | 75 (`WALK_FRAME_DURATION_SEC=0.075`) | 120 (`PET_WALK_FRAME_DURATION_SEC`) |
| typing | 300 (`TYPE_FRAME_DURATION_SEC=0.3`) | - |
| reading | 300 | - |
| coffee | 500 (`COFFEE_FRAME_DURATION_SEC=0.5`) | - |
| drink | 500 | 400 (`PET_DRINK_FRAME_DURATION_SEC`) |
| sit | 300 | 350 (`PET_TAIL_WAG_DURATION_SEC`) |
| idle | 0 (absent) | 400 (`PET_IDLE_FRAME_DURATION_SEC`) |
| feed | - | 400 |
| talk | - | 400 (`PET_TALK_FRAME_DURATION_SEC`) |
| scuffle | - | 90 (`SCUFFLE_FRAME_DURATION_SEC`, the cloud) |
| anything else | 0 | 0 (so `win`, `lose`, `despawn`, `spawn`, `wander`, `scuffle` as a pose are 0) |

`poseFrameMs(pose, kind) = table[pose] ?? 0`; **0 means the world holds that pose still**. Pet frame
advance is done by the server (the synced `PetSync.frame`); only characters are advanced on the
client, and the scuffle cloud frame is derived from the clock:

```
scuffle cloud frame = floor(sceneNowMs / (poseFrameMs("scuffle","pet") || 100)) % SCUFFLE_SHEET.frames     // 4
```

Character animation clock, run on every non-idle frame (`OfficeScene.ts:2672-2698`), per character:

```
pose = ch.pose ?? "idle"
if ch.animPose != pose:  animPose = pose; frame = 0; animTimer = 0                 // reset on pose change, no advance this frame
else:
   durMs = poseFrameMs(pose, "character")
   if durMs > 0:
      animTimer += deltaMs
      if animTimer >= durMs:
         len = posePlaybackLength(getSkinSpec(skin), pose, sheetColumns(skin))
         while animTimer >= durMs: animTimer -= durMs; frame = (frame + 1) % len
```

`delta` is the render delta in ms as given by the host loop; there is no clamp on it in this block
(contrast the interpolation `min(delta/1000, 0.1)` below), so a long stall advances many frames in
one pass via the `while`. `len` is at least 1 so the modulo is safe. Interpolation of position on the
same pass: `k = 1 - exp(-18 * min(delta/1000, 0.1))`, `x += (tx - x) * k` for characters and pets.
Matrix/warp timer: `if ch.matrixEffect: ch.matrixEffectTimer += delta/1000`.

Editor preview cadence (editor only): `previewFrameMs(pose,kind) = world ? (pose == "walk" ?
world*2 : world) : 250`, with `PREVIEW_FALLBACK_FRAME_MS = 250`, `PREVIEW_SLOWDOWN = 2`.

### 3.29 SHAREDLOGIC-29 Pose selection and tool taxonomy

```
petPose(pet):   wander->"walk"; sit->"sit"; drink->"drink"; feed->"feed"; talk->"talk";
                scuffle->"idle"; win->"talk"; lose->"sit"; anything else (idle, spawn, despawn, unknown)->"idle"

getCharacterPose(ch, appliance?):         // FALLBACK; the synced `pose` is used whenever present
  state walk -> "walk"; sit -> "sit"; type -> (isReadingToolName(ch.currentTool) ? "reading" : "typing")
  idle/default -> (ch.atPointId && appliance) ? APPLIANCES[appliance].pose : "idle"
```

The client sets `currentTool = reading ? "Read" : null` from the synced `reading` flag and always
has a synced `pose`, so `getCharacterPose` is not reached in normal operation. A native client
should implement `petPose` exactly and may implement `getCharacterPose` as a defensive fallback.
`petPose` for `win`/`lose` and the synced `frame` must agree with the pet frame counter advancing
over the same track (the server guarantees it).

Provider capabilities (`toolUtils.ts`): module state `readingTools`, `subagentToolNames` (sets),
initially empty, replaced wholesale by `setProviderCapabilities` when the `providerCapabilities`
message arrives (sent first on join). Bundled values: `readingTools = [Read, Grep, Glob, WebFetch,
WebSearch]`, `subagentToolNames = [Task, Agent]` (`server/src/constants.ts:2-3`).
`isReadingToolName(n) = typeof n == string and readingTools.has(n)`. `extractToolName` is server-side.

### 3.30 SHAREDLOGIC-30 Warp styles and effect sheets

`effects.ts`. `EffectSheet = {id, frameW, frameH, frames}`; sheets are served at
`GET {origin}/art/effect/{id}` (constants of the build; no message) and registered under the key
`"fx:" + id`, frame size from the table (`art/effects.ts:20-40`):

| id | frameW x frameH | frames | file / PNG size | use |
|---|---|---|---|---|
| `scuffle` | 32x32 | 4 | scuffle.png 128x32 | pet fight cloud |
| `matrix-rain` | 32x128 | 1 | 32x128 | TILED, scrolled |
| `beam` | 32x128 | 1 | 32x128 | TILED, scrolled |
| `phoenix` | 24x32 | 6 | 144x32 | frame sequence |
| `implode` | 16x16 | 4 | 64x16 | frame sequence |
| `fold` | 32x16 | 4 | 128x16 | frame sequence |
| `smoke` | 24x24 | 5 | 120x24 | frame sequence |

`EFFECT_SHEETS` order: scuffle, matrix-rain, beam, phoenix, implode, fold, smoke. `MATRIX_RAIN_BAND_PX = 28`,
`BEAM_BAND_PX = 40`. A sheet that fails to load is skipped (warn) and the effect draws nothing: the
body is drawn whole.

`WARP_STYLES` (id, label, `durationSec` per PHASE, sheet): matrix "Matrix" 0.7 matrix-rain; beam
"Beam" 0.8 beam; phoenix "Phoenix" 1.0 phoenix; implode "Implosion" 0.65 implode; smoke "Smoke" 0.55
smoke; fold "Fold" 0.45 fold. `DEFAULT_WARP_STYLE = "matrix"`. `MATRIX_EFFECT_DURATION_SEC = 0.7`.

```
warpStyle(id) = WARP_STYLES.find(id) ?? matrix            // null/undefined/"" and unknown -> matrix
isWarpStyleId(id) = typeof id == string and id in the six ids
warpProgress(ch) = clamp(ch.matrixEffectTimer / warpStyle(ch.warpStyle).durationSec, 0, 1)
matrixRainScrollY(progress, frameH) = 28 - progress*(frameH + 28)          // tilePositionY; band on screen at -scrollY
matrixRainDim(ch):  t = floor(ch.matrixEffectTimer * 30)                    // MATRIX_FLICKER_FPS
                    hash = ((ch.id*7 + t*31) & 0xff)                          // ToInt32 wrap, then low byte (0..255)
                    hash < 205 ? 1.0 : 0.72                                   // MATRIX_FLICKER_VISIBILITY_THRESHOLD, MATRIX_RAIN_FLICKER_DIM
```

`matrixRainDim` exists in `shared` but the client does not import it (verified by grep); the dim is
renderer-private if used at all. It is specified for completeness (**[NOT VERIFIED]** whether any
client path uses its result).

**`matrixRainScrollY` is not called by the client either** (completeness review, verified by grep).
The renderer uses its own `warpBandScrollY(progress, frameH, bandPx) = bandPx - progress*(frameH +
bandPx)` (`render/warpFx.ts:113`) with the band chosen PER STYLE: `matrix -> MATRIX_RAIN_BAND_PX = 28`,
`beam -> BEAM_BAND_PX = 40`. A port that reuses `matrixRainScrollY` for the beam would offset it by
12 px. The two sweep styles tile their sheet (horizontal offset `warpBandScrollX(id, frameW) =
|id*11| % frameW`); the four frame styles play their sheet, anchored at the feet (`phoenix`,
`smoke`) or at the body's centre (`implode`, `fold`). Those tables are renderer-private but they are
where the shared band constants are consumed, so they are named here. A style whose sheet did not
load draws no overlay (`[warp] no {id} sheet — that style draws no effect`, once per id).

Sheet-store keys: effect sheets register as `"fx:" + id` (`art/effects.ts:22`), vehicle sheets as
`"veh:" + id` with frame `VEHICLE_ART[i].w x .h = 40x32` (`art/vehicles.ts`). Both loaders fetch every
entry in parallel through the authenticated fetch and skip a failure with a warning; neither retries.

The effect is driven by synced `matrixEffect` (`"spawn"`/`"despawn"`/empty), `matrixEffectTimer`
(seconds, synced at ~20 Hz) and `warpStyle`. Client rule (`applyChar`, `OfficeScene.ts:1262-1280`):

```
me = cs.matrixEffect || null
if me and me != rc.matrixEffect: rc.matrixEffectTimer = cs.matrixEffectTimer || 0      // RE-SEED on any change, incl. despawn -> spawn
else if !me:                     rc.matrixEffectTimer = 0
rc.matrixEffect = me
rc.warpStyle = cs.warpStyle || null          // '' means no phase is running
```

The timer is then advanced locally each frame (3.28). A despawn to spawn change within one server
tick never passes through null; the re-seed on change is what makes the arrival sweep play instead
of popping. The body is hidden (bubble hidden, no markers while driving) during a phase; style curves
(alpha, squeeze, tint, overlay placement) are renderer-private in `render/warpFx.ts` and are not
specified here (section 9).

Account setting: the viewer's own warp style is local state with `DEFAULT_WARP_STYLE`; the message
`settingsLoaded.warpStyle` is accepted only if `isWarpStyleId`, and the choice is sent as
`setWarpStyle` (UI/wire spec). The server resolves what everyone sees.

### 3.31 SHAREDLOGIC-31 Overlay geometry constants

`constants.ts`. All px unless stated. Frame heights below are the SHEET frame height `frameH`
(`sheetFrameSize(skin).h`) in the renderer.

| Constant | Value | Use | Ref |
|---|---|---|---|
| `CHARACTER_BASELINE_HEIGHT` | 32 | a offset authored for a 32 tall figure is scaled by `frameH / 32` | :226 |
| `CHARACTER_SITTING_OFFSET_PX` | 6 | body y shift when `state == "type"` | :227 |
| `CHARACTER_Z_SORT_OFFSET` | 0.5 | character depth `= ch.y + 8 + 0.5` | :228 |
| `PET_Z_SORT_OFFSET` | 0.5 | pet depth `= pet.y + 8 + 0.5` | :203 |
| `BUBBLE_VERTICAL_OFFSET_PX` | 24 | bubble y `= round(ch.y + bsit - 24*frameH/32)` | :231 |
| `BUBBLE_SITTING_OFFSET_PX` | 10 | `bsit` when `state == "type"` | :230 |
| `BUBBLE_FADE_DURATION_SEC` | 0.5 | `waiting` bubble alpha `= bubbleTimer/0.5` while `bubbleTimer < 0.5`, else 1 | :229 |
| `TOOL_OVERLAY_VERTICAL_OFFSET` | 32 | tooltip tip offset `= 32*getCharacterSize(skin).h/32` | :253 |
| `CHARACTER_HIT_HEIGHT` | 24 | hit box height `= 24*h/32` (hover/click) | :252 |
| `PET_EFFECT_DURATION_SEC` | 0.3 | pet alpha: `spawn` -> `min(1, effectTimer/0.3)`; `despawn` (effect or state) -> `max(0, 1 - effectTimer/0.3)` | :202 |
| `WAITING_BUBBLE_DURATION_SEC` | 2.0 | server value, informational | :243 |
| `DRIVER_SEAT_OFFSET_PX` | 4 | a driver's helmet sits 4 px BACK from the kart middle | :496 |
| `KART_BOARD_REACH_TILES` | 5 | `best = 16*5` px reach to board a kart | :487 |
| `KART_MAX_SPEED_PX_PER_SEC` | 320 | speed normalisation for engine sound and speed zoom | :323 |
| `DECAL_DEPTH` / `WALK_OVER_DEPTH` | -99998.5 / -99998 | 3.14, 3.20 | :293, :277 |
| `CANVAS_ERROR_TILE_COLOR` | `#FF00FF` | 3.12 | :233 |

Timers the overlays read are SYNCED, not advanced locally (completeness review): `bubbleTimer`
(character) and `effectTimer` (pet) are copied from each patch (`applyChar`, `applyPet`) and used as
is, so the waiting-bubble fade-in and the pet spawn/despawn fade move in ~20 Hz steps. Only the
warp timer `matrixEffectTimer` is advanced between patches (3.28). A port that interpolates these two
would look smoother than the original; that is allowed visually but must not change when a bubble or
pet is shown.

`CHARACTER_HIT_HALF_WIDTH = 8` (constants.ts:251) is not imported by the client; the client's hit box
half-width is `getCharacterSize(skin).w / 2`, which is 8 on the client anyway (3.22).

Pet badge, sort and scuffle placement (renderer, but constants are shared): scuffle cloud centre is
`((a.x+b.x)/2, (a.y+b.y)/2 + 8)` with origin (0.5, 1), depth
`max(a.y, b.y) + 8 + 0.5 + 0.1`, where `a` is the pet with the smaller id; the pair is drawn only if
BOTH pets are `scuffle` and name each other via `scufflePartnerId` (0 means none). Both pets are
hidden while their cloud is drawn, and when the cloud art is missing nothing is hidden.

Race HUD constants consumed there: see 3.34.

### 3.32 SHAREDLOGIC-32 Token fuel gauge

Shown in the hover tooltip when `total = inputTokens + outputTokens > 0` (`OfficeScene.ts:5859-5897`):

```
ratio = total / MAX_CONTEXT_TOKENS            // 200000
bar width % = min(ratio*100, 100)
color: ratio >= 0.95 -> #ff2222 (CRITICAL); >= 0.8 -> #ff8800 (DANGER); >= 0.6 -> #ffcc00 (WARN); else #44cc44 (OK)
```

Thresholds: `TOKEN_WARN_THRESHOLD=0.6`, `TOKEN_DANGER_THRESHOLD=0.8`, `TOKEN_CRITICAL_THRESHOLD=0.95`
(constants.ts:257-259), colours `FUEL_COLOR_OK/WARN/DANGER/CRITICAL` (:260-263).
`inputTokens`/`outputTokens` are uint32 on the wire; missing counts as 0 via `?? 0`.

### 3.33 SHAREDLOGIC-33 Bubble sprites

`sprites/bubble-waiting.json`, `bubble-permission.json`: 11 wide x 13 tall; palette key to colour,
`_` is transparent (`''`), an unknown key is used literally as the colour string
(`data.palette[key] ?? key`). The sprites are drawn with nearest-neighbour filtering at 1x. The
waiting one is a speech bubble with a green QUESTION MARK (the file's own description; an earlier
revision of this spec said "check mark"); the permission one a bubble with three amber dots.
Source data of record: `shared/src/office/sprites/bubble-*.json` (copy verbatim; the grids below are
for review). Palette waiting: `B #555566`, `F #EEEEFF`, `G #44BB66`; permission: `B #555566`,
`F #EEEEFF`, `A #CCA700`.

```
waiting                permission
.BBBBBBBBB.            BBBBBBBBBBB
BFFFFFFFFFB            BFFFFFFFFFB
BFFFGGGFFFB            BFFFFFFFFFB
BFFGFFFGFFB            BFFFFFFFFFB
BFFFFFFGFFB            BFFFFFFFFFB
BFFFFFGFFFB            BFFAFAFAFFB
BFFFFGFFFFB            BFFFFFFFFFB
BFFFFFFFFFB            BFFFFFFFFFB
BFFFFGFFFFB            BFFFFFFFFFB
.BBBBBBBBB.            BBBBBBBBBBB
....BBB....            ....BBB....
.....B.....            .....B.....
...........            ...........
```

Selection: `bubbleType == "permission"` draws the permission sprite, any other non-empty type the waiting
sprite. Position and fade: 3.31. Hidden while a warp phase runs.

### 3.34 SHAREDLOGIC-34 Race data tables

All from `office/race/*` and `constants.ts`. Wire orders are APPEND-ONLY.

**Kart specs** (`kartSpec.ts`), list order is the picker order, ids sent as `setKartSpec {spec}`.
Client-side acceptance differs by path (corrected by the completeness review): pressing a kart in
the setup panel ALWAYS sends `setKartSpec`, and mirrors the id locally only if
`KART_SPECS.some(k => k.id == want)` (`OfficeScene.ts:2734-2737`); but `settingsLoaded.kartSpec` is
adopted when it is any non-empty string (`:4663`), unvalidated, so an unknown id highlights no
button. `DEFAULT_KART_SPEC` is `balanced` (the initial local value). The server decides what the id
means.

| id | label | maxSpeed | accel | brake | grip | turnRadius |
|---|---|---|---|---|---|---|
| balanced (default) | Balanced | 320 | 425 | 665 | 1212 | 82 |
| sprinter | Sprinter | 249 | 325 | 665 | 520 | 98 |
| gripper | Gripper | 184 | 260 | 665 | 700 | 68 |

(`KART_MAX_SPEED_PX_PER_SEC=320`, `KART_ACCEL_PX_PER_SEC2=425`, `KART_BRAKE_PX_PER_SEC2=665`,
`KART_GRIP_PX_PER_SEC2=1212`, `KART_TURN_RADIUS_PX=82`. The client only displays the label.)

**Vehicle art** (`kartArt.ts`): index is the wire value of `KartSync.art`. Eight entries `car-red,
car-blue, car-yellow, car-green, car-orange, car-violet, car-cyan, car-pink`, each 40x32 game px;
sheet `GET /art/vehicle/{id}` (PNG 40x64, two layers: the sheet's rows are layers, not directions,
fetched with `sheetRowFrame`). Art points EAST and is rotated by the heading. Fallback index 0, also
for a negative or fractional index (`VEHICLE_ART[i] ?? VEHICLE_ART[0]`). Registered in the sheet store
as `"veh:" + id` (3.30).

**Helmet picker order** is `HELMETS` order (shell-major, 60 entries) preceded by the default ("from
my sheet", id `""`); `settingsLoaded.helmet` is adopted only if `isHelmetId`.

**Helmets** (`helmets.ts`): 12 shells x 5 patterns = 60 ids `"{shell}-{pattern}"`, shell-major order.
Shells (id, label, shell, trim): cherry Cherry `#c51a1b` `#f1efec`; midnight Midnight `#26386f`
`#e7da00`; sun Sun `#e7da00` `#141312`; moss Moss `#5aa348` `#f1efec`; amber Amber `#d47a1e`
`#141312`; plum Plum `#8a4cc0` `#f1efec`; lagoon Lagoon `#2fb3c0` `#141312`; blossom Blossom
`#d6629e` `#f1efec`; chalk Chalk `#f1efec` `#c51a1b`; soot Soot `#242220` `#e7da00`; rust Rust
`#7c2634` `#d47a1e`; mint Mint `#7fbf6a` `#26386f`. Patterns in order: `plain, stripe, twin, halves,
spots` with labels `plain, stripe, twin stripe, halves, spots`; label is `"{Shell} {patternLabel}"`.
`DEFAULT_HELMET = ""` means derive the colours from the driver's own sheet.
`isHelmetId(v) = v == "" or v in ids`. `helmetStyle("") = null`. How the helmet is rasterised
(`render/helmetArt.ts`) is renderer-private.

**Items** (`items.ts`): `KartItem` None=0, Boost=1, Shield=2, Oil=3. `KART_ITEMS` order and glyphs:
Boost "Boost" `⏩` (U+23E9), Shield "Shield" `🛡` (U+1F6E1), Oil "Oil" `🛢` (U+1F6E2).
`kartItem(kind)` is the row or null. `drawItem` is server-side.

**Difficulties** (`racerNames.ts`): `RACE_DIFFICULTIES = [easy, medium, hard]` (wire index), default
`medium`; factors `easy 0.72, medium 1, hard 1.16` (server). `RACER_NAMES`/`RACER_SKILLS` are
server-side.

**Points** (`championship.ts`): `POINTS = [25,18,15,12,10,8,6,4,2,1]`;
`pointsFor(place) = place < 1 ? 0 : POINTS[place-1] ?? 0`. The HUD shows `+{points}` for a human row
only (`d.bot ? 0 : pointsFor(d.place)`), and nothing when points are 0.

**Phases and clock** (`raceState.ts`): `RACE_PHASES = [idle, countdown, racing, done]` (synced index).
`RACE_GREEN_MS = 700`.

```
raceClock(ms): if !ms or ms <= 0: "—" (U+2014)
               total = Math.round(ms); m = floor(total/60000); s = floor((total % 60000)/1000); cs = floor((total % 1000)/10)
               "{m}:{pad2(s)}.{pad2(cs)}"
```

`raceClock(59999) = "0:59.99"`, `(60000) = "1:00.00"`, `(61234) = "1:01.23"`, `(3599999) = "59:59.99"`,
`(1.5) = "0:00.00"`, `(NaN) = "—"`. NaN is falsy so it takes the first branch. Minutes are unbounded
and not padded.

**Race constants the client reads** (`constants.ts:680-685`): `RACE_MIN_LAPS = 1`, `RACE_MAX_LAPS =
30`, `RACE_COUNTDOWN_CHOICES = [3, 5, 10]` (seconds, panel buttons), `RACE_DEFAULT_COUNTDOWN_SEC = 5`,
`RACE_DEFAULT_BOTS = 6` (server default). Server-only: `RACE_COUNTDOWN_MS=3700`, `RACE_MAX_MS=360000`,
`RACE_GRACE_MS=45000`, `RACE_RESULTS_MS=9000`, `RACE_TICK_HZ=60` (the zone ticks at 60 Hz on a track).
Synced race state is read as `race.phase` (index), `timerMs`, `laps`, `sprint`, `setupLaps`,
`setupBots`, `setupCountdown`, `setupDifficulty` (index), `gridSlots`, `recordLapMs`, `recordLapBy`,
`recordRaceMs`, `recordRaceBy`, and per-kart `lap, progress (hundredths), place, lastLapMs,
bestLapMs, wrongWay, item, shieldTenths, rescued, totalMs, driverId, heading (hundredths of a radian,
uint16), art` (field names are the wire spec's; semantics used here only for the derivations in 3.35).

### 3.35 SHAREDLOGIC-35 Race HUD derivations

From synced race state (`OfficeScene.ts:1400-1445`, `raceHud.ts`):

```
phase = racePhaseOf(race.phase ?? 0)
no HUD model at all (null) when: !race, or (phase == "idle" and !myKart and !(gridSlots > 0))
secs = ceil((timerMs - 700) / 1000)                     // same clock the server releases the cars on (RACE_GREEN_MS)
lit  = phase == "countdown" ? (secs <= 0 ? 3 : max(0, 3 - secs + 1)) : 0       // computed by the client (OfficeScene.ts:1436)
go   = phase == "countdown" and secs <= 0
gadget bitmask (race.setupGadgets): bit (kind-1) set <=> that KartItem is allowed;
   toggle = send raceSetup {gadgets: <full list of allowed kinds after the toggle>}
kart.progress (render model) = wire progress / 100       // wire is uint16 hundredths of a LAP (SimRoom.ts:2519), so this is laps
own.progress = mine.progress / 100                        // mine is that render kart: laps/100, see the defect note below
own.shieldSec = mine.shieldTenths / 10
humansInKarts = karts with driverId != 0 whose driver character's controller != RACER (a driver not yet synced counts as human)
drivers = karts with driverId != 0 -> {name: label || "driver", place, lap, finishedMs: totalMs, bestLapMs,
          progress (laps), me: driverId == myPlayerId, bot: controller == RACER}
order  = drivers stably sorted by (place || 99) ascending; leader = order[0]
gap(d): if d.finishedMs: raceClock(d.finishedMs)
        if no leader or d is the leader: d.me ? "you" : ""
        behind = leader.progress - d.progress                // laps
        if behind >= 1: "+{floor(behind)} lap" + (floor(behind) > 1 ? "s" : "")
        lapMs = d.bestLapMs || leader.bestLapMs || recordLapMs; if !lapMs: ""
        else "+{((behind*lapMs)/1000).toFixed(1)}s"
```

**Defect in the original, recorded rather than fixed** (completeness review): `own.progress` divides
by 100 a second time (`OfficeScene.ts:1446` applied to the already-divided `rk.progress`,
`:1323`). Its only consumer is the sprint ("stage") line, `Stage {round(clamp(own.progress,0,1)*100)}%`
(`raceHud.ts:615`), which therefore shows `round(laps)` percent, i.e. 0 % for almost the whole stage
and 1 % at the end. The gap column is unaffected (it uses `drivers[].progress`, divided once). A native
port must decide deliberately whether to reproduce the 0 % display or show the intended
`round(clamp(laps,0,1)*100)` %; it is a client-only presentation defect, no server change involved.
Listed in section 9.

`toFixed(1)` rounds half away from zero on the decimal expansion of the double (e.g. `0.25.toFixed(1)
= "0.3"`, `1.005.toFixed(2) = "1.00"` because of binary representation); a port must format the double
exactly, not round the decimal text. Names come from other accounts and must be escaped as text.
The full table layout is the UI spec's; the arithmetic above is the shared logic.

### 3.36 SHAREDLOGIC-36 Editor-only shared dependencies

The character/pet editor (`client/src/editor/*`, in-world "Assets" menu) uses: `MAX_CHAR_DIM = 64`,
`MAX_SHEET_CELLS = 393216` (4 rows x 24 frames x 64 x 64, enforced before any save and by the
server), `resolveCharacterSpec`, `resolvePetConfig`, `specFrameCount`, `DEFAULT_CHARACTER_SPEC`,
`previewFrameMs`, `CHASES`, `fleesFrom`, and the track/spec types. If the native client ships
without the editor these are not needed; if it ships an editor, the contracts are 3.9, 3.26 and
3.28. Saving art is HTTP (`POST /art/avatar`, `POST /art/asset/:type/:name`), outside this spec.

### 3.37 SHAREDLOGIC-37 Render-loop gating

The web client sleeps its render loop when nothing moves (`OfficeScene.ts:2604-2690`, 2731-2775).
The native budget (near 0% CPU still) depends on the same answers, so the shared-logic part is:

The scene is BUSY, and the loop must keep running, if ANY of:

| Condition | Source |
|---|---|
| a portal picker is open | `portalPickerTile` |
| any furniture animates (`animationFrameAt(spriteId, 0) != null` for some instance) | 3.21 |
| any television shows a picture with `>= 2` delays | 3.24 |
| hover tooltip is displayed, or a chat bubble has `until > now` | UI |
| any character: `|x - tx| > 0.4` or `|y - ty| > 0.4`; or `matrixEffect` set; or `bubbleType` set; or `poseFrameMs(pose ?? "idle", "character") > 0` | 3.28 |
| any pet: `|x - tx| > 0.4` or `|y - ty| > 0.4` | |
| race phase index != 0 | |
| any kart: position error `> 0.4` or `|drawHeading - heading| > 0.02` | |
| the furniture list was just rebuilt, or a television just changed | |

Wake sources: any input, state patch, tab focus, window resize, a ref image finishing, a texture
swap. Precisely (`OfficeScene.ts:2782-2830`, completeness review): pointer-move only over the canvas,
pointer-down / wheel / key-down anywhere, window `resize` and `focus`, every `room.onStateChange`,
every `tvScreens` add/change/remove, the end of the loading phase. `document.visibilitychange`:
hidden puts the loop to sleep IMMEDIATELY (no grace frames), visible wakes it; this is what the
"hidden window near 0 %" budget maps to. A wake from sleep resets the idle counter; a wake while
awake resets it only for real user input. A ref image landing after its first draw schedules ONE
coalesced repaint 50 ms later (`buildStatic()` + furniture re-sync), however many land in that window. Tuning: `IDLE_GRACE_FRAMES = 6` (keep drawing 6 frames after the last busy one),
`SLEEP_AFTER_IDLE_FRAMES = 120` (stop the loop at 120 idle frames), `OVERLAY_INTERVAL_MS = 50` (DOM
overlays at about 20 Hz, but always one final pass on the frame motion stopped).
Note the characters rule: **a character in a pose with a non-zero cadence (walk, typing, reading,
coffee, drink, sit) keeps the loop awake forever**, so any agent typing at a desk means the web
client never sleeps. A native client that wants the 0% budget has to decide deliberately whether to
keep this behaviour (identical output) or cap it (a cheaper animation); that is a product decision,
not a shared-logic one. Record it in `native/docs/OPEN.md`.

### 3.38 SHAREDLOGIC-38 Explicit exclusions (shared code the client does NOT call)

A port must not spend time on these. They are server-side or tooling:

- `agentCount`, `AgentEvent` (protocol.ts:191-238): ingest path.
- `clampTextLabelFontSize`, `sanitizeTextLabelFontFamily`, `TEXT_LABEL_MIN/MAX_FONT_SIZE`, the font
  choice table: save-time sanitisation. The client uses only `TEXT_LABEL_DEFAULT_FONT_SIZE = 8` and
  `TEXT_LABEL_DEFAULT_FONT_FAMILY = "'FS Pixel Sans', monospace"` (`PhaserRenderer.ts:421-422`:
  `fontFamily: pt.fontFamily ?? DEFAULT`, `fontSize: "{pt.fontSize ?? 8}px"`). The other three
  families are `monospace`, `sans-serif`, `serif`; a native text renderer must map those four names to
  fonts (the pixel font ships with the client bundle).
- `migrateLayout`, `deserializeLayout`, `serializeLayout`, `localIdFromPatternAndSwatch`: the client
  accepts only version 3 and never reads or writes serialised layouts.
- `getBlockedTiles`, `getReachThroughTiles`, `getBlockedFloorTiles`, `layoutToSitPoints`,
  `getPointTiles`, `createDefaultLayout` beyond 3.10, `emptyZoneMap`.
- `crossingBlocked`, `wallOnNorthEdge`, `faceBlockedTiles`, `emptyWallEdges`.
- `colorize.ts`, `palettes.ts`, `colorTypes.ts` (baking), `wallEdges` helpers other than index math.
- Everything under `engine/` except `getCharacterPose`, `petPose`, `warpProgress`, `matrixRainDim`.
- `race/kart.ts`, `racerDriver.ts`, `track.ts`, `raceState.ts` mutators (`startRace`, `tickRace`,
  `completeLap`, ...), `drawItem`, `RACER_NAMES`, `RACER_SKILLS`, `DIFFICULTY`, `bySeason`.
- `shared/src/schema/*`: not imported (section 1.3).
- `matrixRainScrollY` (3.30), `parseTvScreenRect` (3.23), `CHARACTER_HIT_HALF_WIDTH` (3.31),
  `TV_SCREEN_KEY_RE`, `extractToolName`, `isSubagentToolName`, `getLoadedPetVariantCount`,
  `getPetPosePlaybackLength`, `getCharacterSprites`/`spriteForPose` (the pixel reference path; only
  `poseFrames.int.test.ts` uses it as the oracle for 3.25): exported, not called by the client.

### 3.39 SHAREDLOGIC-39 `ZoneConfig` and the zone list

Added by the completeness review: `OfficeScene.ts` imports the `ZoneConfig` type and the spec named
no contract for it. `protocol.ts:148-178`:

```
ZoneConfig {
  id: string                         // matches isZoneId in practice (3.01)
  label: string                      // display name in the zone switcher
  arrive?: {col, row}                // arrival tile (server use; the client never reads it)
  cols?, rows?: int                  // size of an un-pushed zone (server use)
  pets?: string[] | null             // "<kind>_<variant>" keys, null/absent = all (admin UI shows it)
  locked?: bool                      // password-protected; shown by the zone-settings password widget only. The world
                                     // client never prompts: connect() is always called WITHOUT zonePassword (OfficeScene.ts:872)
  ownerId?: string                   // owner's user id (absent = ownerless or builtin)
  private?: bool                     // visible in the list, entry refused to non-members
}
```

Message `{type: "zoneList", zones: ZoneConfig[], current: string}` (`SimRoom.ts:1147`), sent on join
and whenever the registry changes. Client rule (`OfficeScene.ts:3622-3637`):

```
if zones is an array AND non-empty: zoneList = zones          // an empty or missing list keeps the old one
if isZoneId(current): persist current as the last zone (localStorage "pa-last-zone")
                                                              // the server may have resolved an unknown id to another zone
switcher label = zoneList.find(z => z.id == currentZone())?.label ?? currentZone()
```

Note the switcher compares against `currentZone()` (URL, then the stored last zone, 3.01), not
against `current` directly; because `current` was just persisted, the two agree once the URL
parameter is absent, which is always the case for a native client. Every per-zone control (rename,
delete, admins, password, privacy, pets) is the zones UI spec's; the only shared logic is the shape
above, `DEFAULT_ZONE` and `isZoneId`.

---

## 4. State machines and ordering rules

### 4.1 Join order of shared-state messages (server to client)

`SimRoom.onJoin` (`rooms/SimRoom.ts:667-676`) sends, in this order, on the room's `'m'` data channel:

1. `providerCapabilities` (sets the tool taxonomy).
2. Each bundled asset message in bundle order: `characterSpritesLoaded` (with `bundledIds`),
   `petSpritesLoaded`, `furnitureAssetsLoaded` (order of the first two is the bundle's push order;
   do not depend on it).
3. `layoutLoaded` (a pre-encoded frame; for a native client it is an ordinary room message).
4. `zoneList`, `chatHistory`, one meeting-room members message per live meeting room, then
   `onlineUsers` (signed-in viewers), then one `playerAvatar` per owned avatar already present in
   the zone, then the joiner's own `playerAvatar` (BROADCAST to the whole zone, including the
   joiner), then identity and viewer messages (`viewerIdentity` carrying `protocol`, `version`,
   `playerId`, `playerSkin`, ...) (`SimRoom.ts:666-720`).

The bundle order in step 2 is fixed by code today (`assets.ts:115-125`: characters, pets,
furniture), but a message whose source failed to load is simply absent (for example no
`furnitureAssetsLoaded` if the catalog could not be built, which the loading phase then waits out to
its deadline).

The client MUST NOT assume that order. Chrome and Firefox deliver the catalog and the layout in
opposite orders, and the synced furniture-on set may arrive before both. The rules that make any
order correct:

| Rule | Mechanism |
|---|---|
| Placements need the catalog | `rebuildFurniture()` returns false while `catalogSize() == 0` and leaves `furnitureDirty` set; it is retried each frame. On `furnitureAssetsLoaded` it sets dirty again. |
| Decals need the catalog | after the catalog message, if the loading phase is over and the layout has decals, rebuild the static layer. During the loading phase the single final draw covers it. |
| Layout arrival marks furniture dirty and rebuilds statics | `onLayout`: resolve the "map" wait; `furnitureDirty = true`; if the loading phase is over: fetch missing tilesets (`loadSheetsFor`) and `buildStatic` (twice if a tileset arrived late); `fitCamera`. |
| Characters need their skin sheets | `skinsArrived` resolves only after the `characterSpritesLoaded` promise (all sheet fetches) completes. A skin without a sheet is skipped per frame. |
| Tilesets after the map | The sheets to fetch are exactly `layout.floorSets + layout.wallSets`; they cannot be known before the layout. |
| Asset messages are applied CONCURRENTLY | The `'m'` handler calls the bridge and does NOT await it before handling the next message (`OfficeScene.ts:1012`). `characterSpritesLoaded`, `playerAvatar` and `petSpritesLoaded` each await their own sheet fetches and then write the store, so a later message can finish first. Consequences a port must keep: (a) `setCharacterTemplates` re-applies every avatar remembered so far AFTER its own fetches, so a `pa:` avatar that finished first survives; (b) a `playerAvatar` that finishes after the gallery simply upserts on top; (c) two `characterSpritesLoaded` in flight (a hot reload during join) resolve last-completer-wins, not last-sent-wins. A port that serialises the handlers is acceptable only if it keeps (a) and (b); (c) is a race in the original. `skinsArrived` resolves when the FIRST `characterSpritesLoaded` finishes. |

### 4.2 Loading phase (first frame)

`OfficeScene.runLoadingPhase` (`:735-820`, deadline `LOADING_DEADLINE_MS = 15_000`):

```
start in parallel:  furniture atlas (3.16), effect sheets (3.30), vehicle sheets
wait (race with 15 s deadline) for ALL of:  catalogArrived (furnitureAssetsLoaded applied),
                                            layoutArrived (a version-3 layoutLoaded applied),
                                            skinsArrived (characterSpritesLoaded applied incl. sheet fetches)
await atlas; register atlas frames.  await effects; await vehicles.
loadSheetsFor(layout)                           // 3.11: only the named sets
if the wait timed out: warn, continue           // show the world with what arrived
else: ids = every furniture id + resolveOnState id + every decal id;  prefetchRefImages(ids)
finally: buildStatic(); furnitureDirty = true; hide the overlay; wake the loop
```

`update()` returns early while `loading != null`. After the phase, live changes go through the same
paths (3.19, `onLayout`, catalog re-send).

### 4.3 Pose and frame lifecycle (per character)

```
synced pose changes  ->  animPose != pose  ->  frame = 0, animTimer = 0           (no advance on that frame)
each frame, same pose ->  accumulate delta; every poseFrameMs: frame = (frame+1) % posePlaybackLength
render                ->  poseFrame(spec, pose, frame, sheetColumns(skin))  ->  column; row = sheetRowForDir(dir)
sheet or spec changes (upsert / re-register) -> the next frame re-resolves; frame is NOT reset by that
```

Pets: the synced `frame` is used directly; `pet.state` changes reset it server-side.

### 4.4 Warp phase

```
server sets matrixEffect="despawn", warpStyle=X, timer=0 (synced)
client: change detected -> timer = synced value; each frame timer += dt; progress = warpProgress(ch)
server at the same boundary (durationSec of style X) moves the body and sets matrixEffect="spawn" (same tick, never null between)
client: change detected ("despawn" != "spawn") -> timer re-seeded from the synced value -> sweep plays again
server clears matrixEffect and warpStyle -> client: timer = 0, overlay removed
```

The server uses the same `durationSec`; a client that used a different number would show the
teleport. The duration for an unknown style is the matrix one.

### 4.5 Catalog and tileset reload

A tileset saved in Tiled makes the server re-send `furnitureAssetsLoaded` (and possibly
`layoutLoaded`). Both handlers are idempotent: the catalog is rebuilt wholesale (3.16), furniture is
re-resolved (3.19), decals/ground rebuilt, `setSheetGrids` merges. Textures keyed by content
(atlas, refs) are not discarded by a re-send; ref images are retried up to 3 times each. A
character or pet asset change re-sends `characterSpritesLoaded` / `petSpritesLoaded` with new
`?v=<hash>` URLs, which the bridge fetches and re-registers under the same sheet id (registration
replaces the sheet and drops its cached frames). Decals are rebuilt on a catalog re-send only after
the loading phase and only if the layout has decals (`OfficeScene.ts:1039`); a ref image that lands
late triggers the coalesced 50 ms repaint of 3.37.

### 4.6 Television lifecycle

```
arrive at a TV -> room sends tvScreenReady{ticket, showing} -> dialog -> POST /tv/screen | /tv/screen/clear (ticket single use)
server updates RoomState.tvScreens[key] (src changes with the hash) -> client set(targets, showing) diff:
   new src not loaded -> fetch once, create texture; reconcile again when it lands
   key no longer shown -> destroy picture objects; src no longer wanted by any key -> remove texture
```

---

## 5. Persistent data

The shared logic itself persists nothing. What the client keeps, relevant to this area:

| Item | Where | Format | Ref |
|---|---|---|---|
| last zone | `localStorage["pa-last-zone"]` | zone id string; set on open, reset to `DEFAULT_ZONE` when the requested zone is gone | `OfficeScene.ts:259,859,1077,3630` |
| the viewer's warp style, helmet, kart spec | server-side account state (`settingsLoaded` message), mirrored in memory | ids (3.30, 3.34) | `OfficeScene.ts:4661-4663` |
| "arriving" flag for the next connect | `sessionStorage["pa-arrive"]` | zone id, one-shot, removed when read | `OfficeScene.ts:867,5246` (3.01) |
| skin chosen on this device | `localStorage["pa-viewer-char"]` | skin id; read through `migrateSkin`: `""`/absent -> none, `char_<digits>` kept, bare digits `N` -> `char_N`, anything else -> none | `OfficeScene.ts:243-250,600` |
| nothing for layouts, catalogs, sheets, TV pictures | memory only; HTTP caching (ETag, immutable hashes) is the persistence | - | - |

A native client may add a disk cache for sheets, atlas, ref images and TV pictures keyed by URL and
validator; that is an optimisation and must revalidate. The server sends `Cache-Control: max-age=0`
with an ETag for baked sheets (so a re-bake shows immediately), and `private, max-age=31536000,
immutable` for TV pictures (hash in the URL). Do not use "force-cache" semantics for sheets
(`tiledSheets.ts:119-129` explains the bug this caused).

Data that ships in the client bundle and must be copied verbatim by a native build: the two bubble
JSON files (3.33), the four label font names (3.38), the tables in 3.30, 3.34 and the command table
3.04. The `FS Pixel Sans` font file is part of the client assets (`client/`), not of `shared/`.

---

## 6. Edge cases and error handling the current client actually has

| Situation | Behaviour |
|---|---|
| `layoutLoaded` with `version != 3` | ignored, `console.error`, previous layout kept, "map" wait not resolved |
| catalog message with no/empty `catalog` | returns false; old catalog kept |
| placement id not in the catalog | no instance emitted; no click target; no seat; silently skipped (`entry == undefined` guards everywhere) |
| decal id not in the catalog | no instance |
| ground set not in sets.json / failed fetch | `warn`; those cells draw the magenta error tile; walls with that set draw nothing |
| `sets.json` fetch fails | not cached, retried on the next call; no sheets means flat gray `#808080` ground and no walls |
| sheet bitmap size mismatch for a frame rect | no frame (error tile for ground) |
| atlas image size != manifest size | atlas discarded, per-ref images used |
| skin has no sheet (fetch failed, unknown skin id) | character body hidden for that frame (the character still exists; labels and tooltip still work) |
| skin has a sheet but fewer columns than the spec claims | `poseFrame` skips columns `>= available`; unresolvable pose falls to idle then the stand column (clamped to `available - 1`) |
| unknown pose string | falls to `idle` track, then stand column |
| `frame` negative or huge | wrapped by `wrap()`; `posePlaybackLength` never 0 |
| synced `dir` out of range | DOWN + mismatch flag |
| synced pet `kind` > 2 | dog |
| `variant` beyond the roster | sheet id `{kind}_{variant}` has no sheet: pet not drawn; spec lookup wraps (3.25 quirk) |
| unknown warp style | matrix; the figure is never left unhidden during a teleport |
| unknown helmet id | derived from the driver's sheet |
| scuffle pair half-arrived (partner not scuffling or not pointing back) | no cloud, both animals drawn standing |
| TV: picture still downloading when the TV changed again | texture discarded on arrival if no TV wants that `src` any more |
| TV: `frames` larger than the image holds | `frames = min(delays.len, cols*rows)`; delays truncated to that |
| TV: turned television | no glass, no picture |
| TV: bad `screen` rect | the whole piece is the glass |
| texts: `fontFamily`/`fontSize` absent | default family / 8 px |
| images: `src` empty (unmigrated) | skipped |
| image texture finishes after the layer was rebuilt | the update is dropped when the object is gone |
| catalog and layout race | handled by re-marking dirty (4.1) |
| `ControllerKind` / `Action.kind` unknown | tolerated; a pawn with an unknown controller is treated as non-human, non-racer |
| work status unknown | no glyph |
| `bundledIds` absent (older server) | scene keeps its previous set |
| non-finite placement `angle` (NaN, Infinity) | `turnedExtent` gives NaN size; the TS builds a NaN entry (3.13). Never sent by the server; a port should skip the piece and log |
| tile mask negative or fractional | `bits & 7` after ToInt32 (3.13) |
| `characterSpritesLoaded` entry or `playerAvatar` without `url` | no sheet (not drawn), but `getCharacterSize` reads its pixel rows (3.27) |
| wire `spec` malformed | used raw; not normalised (3.27) |
| `settingsLoaded.kartSpec` unknown id | adopted anyway, no panel button lit (3.34) |
| TV picture fetch fails | logged; retried on the next TV reconcile, no cap (3.24) |
| TV `frameW`/`frameH` synced as 0 | treated as 1 (3.23) |
| loading phase times out with no layout | a 20x11 flat field is drawn from the default layout (3.10) |
| zone list message with an empty or missing `zones` array | previous list kept (3.39) |

The client catches its own render errors per frame (`render/frameGuard.js`, `frameFailures`); a
throwing frame is counted and skipped rather than killing the loop. A native renderer should treat a
bad cell the same way (draw nothing, keep going).

---

## 7. What depended on a browser or Electron API, and what it was doing

| API | What it did for this area | Native replacement |
|---|---|---|
| `createImageBitmap(blob)` | decoded PNG/JPEG/WebP of every sheet, atlas, ref image, TV picture, effect sheet | the `image` crate (PNG at least); decode off the UI thread; keep RGBA8 premultiplication consistent with the GPU blend (browser bitmaps are premultiplied by default in canvas upload; confirm) |
| Canvas 2D `drawImage` with `imageSmoothingEnabled=false` | copied sheets into atlas pages without interpolation | nearest-neighbour upload/blit |
| Canvas 2D `drawImage` with `imageSmoothingQuality="high"` | TV picture downscale into the grid cells | any good filter (Lanczos/area); not byte-compared server-side |
| `canvas.toBlob("image/png")` | encoded the TV grid | `png` encoder, 8-bit RGBA, non-interlaced; server re-encodes |
| `ImageData` / `getImageData` | pixels for editor, Matrix effect in old path | only the editor needs it |
| `fetch` with cookie / `serverFetch` with bearer | every art, sheet, atlas, TV, arcade request | HTTP client carrying the session cookie jar or the bearer; relative URLs resolved against the server origin, never `window.location` |
| `localStorage` | `pa-last-zone` | small config file (section 5) |
| `HTMLMediaElement`, WebAudio | race engine sound, chimes | out of this spec |
| Phaser `time.now` | clock for furniture animation, TV playback, scuffle cloud | monotonic ms since the world view started |
| Phaser depth sort | z-order from the `zY`/depth numbers in 3.14-3.20, 3.31 | stable sort by depth, ties in creation order (Phaser sorts by depth only when dirty and the sort is stable) |
| Phaser `setFlipX/Y`, `setAngle`, origins | the orientation table (3.13) | transform matrices |
| `Math.*`, `Number()`, `String.prototype.trim/replace/slice`, `RegExp` | exact semantics in 3.0 | port per 3.0 |
| `Intl`/`toFixed` | `toFixed(1)` on race gaps | format the double exactly (3.35) |
| `performance.now`, `setTimeout` | loading deadline 15 s | timer |
| DOM overlays at 20 Hz | labels, tooltip, bubbles | any UI toolkit; positions come from 3.22 and 3.31 |

Colyseus `getStateCallbacks` (reflection-driven decoding) supplies the synced fields; the native
client needs a schema-reflection-capable Colyseus decoder, which is the wire spec's concern.

---

## 8. Parity oracle

### 8.1 Principles

1. The TS in `shared/src` is the oracle. Every function in 3.x that is pure gets a golden table
   generated by running the TS, never by hand.
2. Inputs come from real bundled assets where possible (8.2) plus a fixed set of adversarial inputs
   (8.4) taken from the edge cases above.
3. Numbers are compared exactly for integers and strings, and to `1e-9` absolute for floats that
   come out of `cos/sin` (the two languages' libm results can differ in the last bit; `turnedExtent`
   rounds, so its outputs are exact).

### 8.2 Bundled assets that serve as golden inputs

| Input | Where | What it exercises |
|---|---|---|
| Layouts `uponu`, `raceway`, `monza` | `assets/tiled/zones/*.tmj`, converted to `OfficeLayout` by `server/src/tiled/mapBridge.ts` `importTmjToLayout` (the same function the server uses to produce `layoutLoaded`) | 3.10-3.22. Facts measured on 2026-11-26: uponu is 56x57, `floorSets [decal-overworld, decal-roads, floor-endesga, floor-metro-endesga]`, `wallSets [wall-metro-endesga]`, 165 furniture, 121 decals, 98 flipped ground cells, 4 texts, 1 image, 960 meeting-room tile actions, `walls.faces` and `latticePiece` present, 251 401 bytes of JSON. raceway is 156x107, 10 furniture, 4450 decals, 243 VOID cells, `laps 3`, surfaces rough 11801 / boost 36 / item 8 / ice 77, 961 460 bytes. monza is 169x93, 8 furniture, 3811 decals, `laps 3`, 887 582 bytes. No map in the repo contains a `tvScreen` action or a turned (`angle`) furniture piece, so those need synthetic fixtures. |
| Furniture catalog and refs | `loadAssetBundle()` in `server/src/assets.ts` (the `furnitureAssetsLoaded` message). 1805 entries, 1805 refs, 0 pixel sprites, 6 animation groups (all 200 ms frames), 2 `onState` pairs (for example `LAPTOP_FRONT_OFF` to `LAPTOP_FRONT_ON_1`), 1426 `decal` entries, appliance entries such as `COFFEE_MACHINE {kind:"appliance",pose:"coffee"}`. | 3.16-3.21 |
| `sets.json`, atlas manifest | `GET /assets/tiled/sets.json` from an isolated server | 3.11 |
| Character sheets | `assets/characters/char_0..5.png` are 112x128 (7 columns of 16 x 4 rows of 32, no spec so `DEFAULT_CHARACTER_SPEC`); `char_6.png` is 144x128 (9 columns, so its coffee track at columns 7-8 resolves) | 3.25 |
| Pet sheets | `assets/pets/{dog,cat,bird}_{0,1}.png`, 128x64 (8 columns of 16 x 4 rows of 16), `PET_SPRITE_SPEC` | 3.25 |
| Effect sheets | `assets/effects/*.png` sizes in the 3.30 table | 3.30 |
| Animation groups (verified 2026-11-26 from `loadAssetBundle()`) | `GOLDFISH_1__anim` = GOLDFISH_1..3; `LAPTOP_FRONT_ON_1__anim` = LAPTOP_FRONT_ON_1..3; `PC_FRONT_ON_1__anim` = PC_FRONT_ON_1..3; `GOLDFISH_BOWL_1__anim` = GOLDFISH_BOWL_1..3; `FOUNTAIN_1__anim` = FOUNTAIN_1..3; `FLAG_1__anim` = FLAG_1..5; every frame 200 ms. The two `onState` targets (`LAPTOP_FRONT_ON_1`, `PC_FRONT_ON_1`) are themselves animated, so a switched-on monitor keeps the loop awake (3.37). No duplicate ids in the catalog. | 3.19, 3.21, 3.37 |
| Television | catalog entry `CRT_TV`, `action {kind:"tvScreen", screen:{x:5,y:14,w:38,h:25}}`; no bundled map places it, so a synthetic placement (plain, mirrored H, mirrored V, turned 90) is the fixture for `tvTargets` | 3.23 |
| Vehicle sheets | `assets/vehicles/car-*.png`, 40x64 | 3.34 |
| Bubble data | `shared/src/office/sprites/bubble-*.json` | 3.33 |

### 8.3 Recorded vectors (generated from the TS on 2026-11-26)

These were produced by importing the real modules with `node --import tsx` from `server/`. They are
included so the port can be smoke-tested before the full golden generator exists.

Pose (3.25, 3.26):

| Query | Result |
|---|---|
| default spec, avail 7, walk frames 0..5 | cols `0,1,2,1,0,1` |
| default spec, avail 7, typing frames 0..2 | `3,4,3` |
| default spec, avail 7, sit | `{col:1, synthSit:true}` |
| default spec, avail 7, drink frames 0..2 | `1,1,1` |
| default spec, avail 7, idle | `{col:1, synthSit:false}` |
| default spec, avail 5, reading | `{col:1, synthSit:false}` |
| pet spec, avail 8, walk 0..4 | `0,1,2,1,0` |
| pet spec, avail 8, feed 0..1 | `5,5` |
| pet spec, avail 8, talk 0..2 | `6,7,6` |
| pet spec, avail 6, talk | `{col:5, synthSit:false}` |
| playback lengths (avail 7 / 8) | char walk 4, typing 2, sit 1, drink 1; pet walk 4, sit 2 |
| `standColumn` | default 1, pet 1 |
| `poseChain` | drink `[drink,coffee,idle]`; feed `[feed,drink,coffee,idle]`; idle `[idle]`; walk `[walk,idle]` |

Orientation (3.13): `cellOrientation(0..7, 8, 15)` as in the 3.13 table; `8 -> mask 0`,
`15 -> mask 7`. `turnedExtent(32,16,37) = {35,32}`; `(32,16,90) = {16,32}`; `(32,16,180) = {32,16}`;
`(32,16,45) = {34,34}`; `(32,16,undefined) = {32,16}`; `(16,32,-90) = {32,16}`.
`quarterTurnsOf([0, 90, -90, 450, 37, NaN, undefined]) = [0, 1, 3, 1, null, null, 0]`.
`turnFacing(dir, [0,90,180,270])` rows for dir 0..3: `[0,1,3,2]`, `[1,3,2,0]`, `[2,0,1,3]`, `[3,2,0,1]`.

TV (3.23):

| Query | Result |
|---|---|
| `tvGrid(128,96,48)` | `{cols:16, rows:3, width:2048, height:288}` |
| `tvGrid(100,50,3)` | `{cols:3, rows:1, width:300, height:50}` |
| `tvGrid(2049,10,5)` | `{cols:1, rows:5, width:2049, height:50}` |
| `tvGrid(128,96,1)` | `{cols:1, rows:1, width:128, height:96}` |
| `tvGrid(1,1,48)` | `{cols:48, rows:1, width:48, height:1}` |
| `tvFrameDelay([0,5,10,11,100.4,100.5,"x",NaN,20000,-5,null,undefined,"250"])` | `[100,100,100,11,100,101,100,100,10000,100,100,100,250]` |
| `parseTvScreenRect` of `"1,2,3,4"`, `" 1 , 2 ,3,4"`, `"1,2,3"`, `"1,2,0,4"`, `"a,b,c,d"`, `""`, `{x:1,y:2,w:3,h:4}`, `{x:1.5,y:2,w:3,h:4}`, `"4097,0,1,1"`, `"4096,0,1,1"`, `"-1,0,1,1"`, `"1,2,3,4,5"`, `"01,02,03,04"` | rect(1,2,3,4); rect(1,2,3,4); undef; undef; undef; undef; rect(1,2,3,4); undef; undef; rect(4096,0,1,1); undef; undef; rect(1,2,3,4) |
| `tvScreenWorldRect({32,64},32,32,32,32,{4,2,10,8})` | `{36,66,10,8}` |
| same, draw 64x48 from art 32x32 | `{40,67,20,12}` |
| no rect | `{32,64,32,32}`; art width 0 gives `{32,64,32,32}` |

Cadence (3.28): character `walk 75, typing 300, reading 300, coffee 500, drink 500, sit 300, idle 0`;
pet `walk 120, idle 400, sit 350, drink 400, feed 400, talk 400, scuffle 90, win 0`;
`previewFrameMs`: character walk 150, idle 250, typing 300. `fleesFrom`: dog `[bird]`, cat `[dog]`, bird `[cat]`.

Text (3.02, 3.03):

| Query | Result |
|---|---|
| `cleanName("  a   b  ")` | `"a b"` |
| 40 x `"x"` | 32 x `"x"` |
| 20 x U+1F600 | 16 x U+1F600 (exactly 32 code units) |
| `cleanName(5)`, `cleanName(null)` | `""` |
| `"a\t\nb"` | `"a b"` |
| `cleanName("abcdefghijklmnopqrstuvwxyz", 16)` | `"abcdefghijklmnop"` |
| `meetingSlug("Standup Room!")`, `"  --A--B-- "`, `""`, `"ÄÖ"`, `undefined`, 40 x `"x"` | `"standup-room"`, `"a-b"`, `""`, `""`, `""`, 32 x `"x"` |
| `conferenceKey("Stand Up",1,2)`, `("",1,2)`, `(undefined,3,4)` | `"n:stand-up"`, `"p:1,2"`, `"p:3,4"` |
| `conferenceLabel("  ",3,4)`, `(" Foo ",3,4)` | `"Monitor (3, 4)"`, `"Foo"` |

Warp (3.30): `warpStyle("beam").durationSec = 0.8`; `warpStyle(null).id = "matrix"`;
`warpStyle("zzz").id = "matrix"`; `matrixRainScrollY(0,32) = 28`; `(1,32) = -32`; `(0.5,64) = -18`;
`warpProgress({warpStyle:"phoenix", timer:0.5}) = 0.5`; `({null, 2}) = 1`; `({"x", -1}) = 0`;
`matrixRainDim({id:3, timer:0.1}) = 1`; `({id:3, timer:0.2}) = 0.72`; for `id 7`, `t = i/30 + 0.001`,
`i = 0..11` the dims are `1,1,1,1,1,1,0.72,1,1,1,1,1`.

Race (3.34): `raceClock` of `[0,-1,59999,60000,61234,3599999,1.5,NaN]` is
`["—","—","0:59.99","1:00.00","1:01.23","59:59.99","0:00.00","—"]`.

Pet/character config (3.26): the two examples in 3.26. `resolvePetConfig(undefined)` and
`resolvePetConfig({minSec:"x", active:false, maxConcurrent:0})` give the default object, with `active:false` for
the second.

### 8.4 Fixtures to record (recipe, to be implemented as a generator under `native/`)

The generator is a TypeScript script run from `server/` with `node --import tsx` (it imports `shared`
by absolute path and needs no server). It writes JSON into
`native/crates/<name>/tests/fixtures/sharedlogic/`. Nothing in the repo outside `native/` is
edited. Fixture families, each a JSON array of `{input, expect}`:

| Family | Function(s) | Inputs |
|---|---|---|
| `pose.json` | `poseFrame`, `posePlaybackLength`, `standColumn`, `poseChain` | all four combinations of {default, pet, char_6-style (9 columns), spec with sit track, spec with duplicate track name, spec claiming more columns than available} x poses {every `CharacterPose`, every pet pose, "walk", "unknown"} x `available` {0,1,2,5,7,8,9,64} x frames {-3..20, 2^31, -2^31} |
| `orientation.json` | `cellOrientation`, `orientationOf`, `quarterTurnsOf`, `turnedExtent`, `turnFacing` | masks -1..300; angles from -720 to 720 step 15 plus NaN, Infinity, undefined; sizes {16x16, 32x16, 16x32, 16x48, 1x1, 128x128, 33x17} |
| `tv.json` | the 3.23 functions and `thinFrames`, `fitFrame` | the 8.3 vectors plus random frame counts 1..200, delays from a fixed LCG, widths 1..4000 |
| `text.json` | `cleanName`, `meetingSlug`, `conferenceKey`, `conferenceLabel` | the vectors above plus strings with U+0085, U+FEFF, U+00A0, surrogate pairs cut at every length 28..34, lone surrogates (from JSON `\ud83d`) |
| `commands.json` | `findCommand`, `commandsForGroup`, `mayRunCommand`, and the chat `submit`/`showHelp` outputs of 3.04 (system line or sent message) | all names, with slashes, whitespace, mixed case, unknown, `/help x`, `/help /afk`, admin and non-admin |
| `zone.json` | `isZoneId`, `migrateSkin`, the zone-resolution order (3.01), the `zoneList` keep-old rule (3.39) | ids at length 0/1/32/33, upper case, `_`, digits-only skins, `char_7`, `pa:x` |
| `race_hud.json` | the 3.35 derivations (`lit`, `go`, gap column, order, `humansInKarts`, the stage percentage as the TS computes it) | synthetic race/kart states incl. ties in `place`, `place = 0`, lapped drivers, no lap times, NaN |
| `spec.json` | `resolveCharacterSpec`, `resolvePetConfig` | the vectors above plus numbers as strings, null, arrays, nested garbage, `-0`, 1e308 |
| `warp.json` | `warpStyle`, `isWarpStyleId`, `warpProgress`, `matrixRainScrollY`, `matrixRainDim` | all six ids plus junk x timers {-1, 0, 0.1, ... , 5} x ids {0, 1, 7, 255, 4294967295, -1} (for `matrixRainDim` the `id*7 + t*31` int32 wrap) |
| `worktime.json` | `formatWorkedTime`, `raceClock`, `pointsFor` | boundary values, negatives, NaN, 1e12 |
| `arcade.json` | `parseArcadeCatalog` | arrays with duplicates, wrong types, whitespace ids, `maxPlayers` as 0, -3, 2.9, "4", NaN, Infinity |
| `layout_<zone>.json` | `layoutToTileMap`, `layoutToDecalInstances`, `layoutToFurnitureInstances`, `getWallEdgeInstances`, `getWallFaceInstances`, `groundCellRef` | for each of uponu, raceway, monza: the layout from `importTmjToLayout`, the catalog from `loadAssetBundle`, and the grids from a real sets.json; expected = the full instance lists in order. Also with `onState` applied for a chosen set of uids, and with a synthetic copy of the layout where a few placements get `angle` 90/37, `width/height` overrides, `flippedHorizontally`, `opacity 0.5`, `zOffset` -1/5, unknown ids, `canWalkOver`, `canSitOn` with each `sitFacing`. |
| `catalog.json` | `buildDynamicCatalog`, `entryFor`, `animationFrameAt`, resolvers | the real catalog; `animationFrameAt` at `elapsedMs` in {0, 199, 200, 399, 1199, 1200, 10^9, 10^12} for every id of every group; `entryFor` for resized/turned variants of 20 ids |

Comparison rule for lists: element-wise equality of `x, y, zY, width, height, spriteId` and the
boolean flags, in order. `zY` values are multiples of 0.5, so exact `f64` equality is expected.

### 8.5 Observable outputs (end to end, without TS)

With an isolated server (`MOCK=8`) and a headless native client:

| Observable | Expected |
|---|---|
| after `layoutLoaded` for uponu | tile map 57 rows x 56 cols, no VOID cells; 165 furniture placements; 121 decals; ground draws from 4 sets and the sheet fetch list is exactly `[decal-overworld, decal-roads, floor-endesga, floor-metro-endesga, wall-metro-endesga]` (the ground sets plus `wallSets`) |
| raceway | 243 VOID cells are never drawn; 4450 decals; `laps 3` |
| catalog | `catalogSize() == 1805`; `animationFrameAt("GOLDFISH_1", t)` cycles `GOLDFISH_1, GOLDFISH_2, GOLDFISH_3` at 200 ms each (period 600 ms); `animationFrameAt("GOLDFISH_2", 0) == "GOLDFISH_1"` (lookup by membership) |
| offscreen screenshot (headless render) | for a fixed camera on uponu with no pets and no agents moving: pixel equality against the web client's screenshot of the same map, camera and zoom (the web client's own A/B uses byte-identical PNG as its criterion, `CLAUDE.md` culling note). Characters must be excluded or frozen on a fixed pose/frame because their frame phase is local. |
| version gate | native build with `PROTOCOL_VERSION = 31` raises no chip against this server; with 30 it flags `protocol: server 31, this build 30` and standing `behind` (browser) or `ahead`/`behind` per the desktop rule |
| idle CPU | with no animated furniture, no animating pose, no TV GIF, no race, no moving entity: zero frames submitted after the 120-frame sleep threshold (3.37) |

### 8.6 What counts as a pass

A module is "done" only when its golden family passes and its edge cases in section 6 each have a test.
Anything not covered by a recorded family is "untested" and must be reported as such.

---

## 9. What this spec does not cover, and what I did not verify

Honest list. None of these are stubs in the spec; they are places where a reader should not assume
coverage.

1. **Renderer-private curves** in `client/src/render/warpFx.ts` (alpha, squeeze, tint, overlay
   placement, `warpBandScrollX`, `warpBodyAlpha`, `warpBodyTransform`), `render/helmetArt.ts`
   (`derivedHelmet`, `helmetTexture`), `render/driveCamera.ts`, `render/kartMotion.ts`,
   `raceSound.ts`. I read where they call shared code, not their bodies. They belong in the renderer
   spec; this spec only gives the tables they consume.
2. **`render/PhaserRenderer.ts` beyond the shared calls**: depth values for markers, karts, slicks,
   pet badges, skid marks, the head-marker spec table (`markerSpecs`), name labels. Constants named
   in 3.31 are the shared ones only.
3. **The synced schema** (`shared/src/schema/officeSync.ts`): field names and types are quoted only
   where this spec's logic reads them (pet `kind`, `TvScreenSync`). The full list is the wire spec's.
4. **`client/src/media/gifDecode.ts`**: the GIF composite (disposal, transparency, local palettes) is
   not specified here; only its interface (frames with `delay`, `width`, `height`).
5. **Editor and character creator** beyond their shared imports (3.36). Their behaviour (track edits,
   pixel tools, save flow) is out of scope.
6. **`matrixRainDim` usage**: `shared` exports it and a test may use it, but I found no client call.
   Specified for completeness (3.30).
7. **Sheet `available` for characters whose sheet width is not a multiple of the frame width**:
   `floor(width / frameW)` drops the remainder; this is as the TS does it and I did not find a bundled
   sheet that triggers it.
8. **The 16-24 and 26-29 gaps in `PROTOCOL_VERSION`'s history comment**: the file documents only
   versions 2-15, 25, 30 and 31. The number 31 is the contract; the missing history is not needed.
9. **Pixel-exactness of the screenshot oracle** (8.5) is the web client's own criterion; I did not run
   a browser, so the claim that a native render can match it byte-for-byte is **[NOT VERIFIED]**. The
   sheet-cell and orientation rules above are what make it plausible; font rendering of placed text
   labels and DOM overlays will not match and must be excluded from pixel comparison.
10. **Float formatting of `toFixed`** (3.35) and Unicode whitespace sets (3.0) are stated from
    ECMAScript, not re-tested here.

Open items to carry to `native/docs/OPEN.md` (not server changes):

- `getCharacterSize` always answers 16x32 on the client (no pixels in the store) while the renderer
  uses the real frame height: replicate or consciously fix, and document which (3.27).
- The pet sheet id vs `getPetSpec` modulo asymmetry (3.25).
- Idle-CPU budget versus "typing pose keeps the loop awake" (3.37).
- `ControllerKind.RACER = 4` is missing from `CLAUDE.md`'s table; trust the code (3.07).
- Added by the completeness review (2026-11-26):
  - The sprint "Stage N%" line divides progress by 100 twice and shows ~0 % (3.35): reproduce or
    fix, and document which.
  - The wire `CharacterSpec` is used raw, never normalised (3.27): the native decoder's tolerance is
    a decision to record.
  - After a loading-phase timeout with no layout the web client draws the 20x11 default field
    (3.10): reproduce or show nothing, and document which.
  - Asset-message handlers run concurrently in the original (4.1): a native port that serialises
    them must keep the avatar re-apply rule.
  - `settingsLoaded.kartSpec` is adopted unvalidated (3.34).
  - Hidden window: the original sleeps its loop at once on `visibilitychange` hidden (3.37); the
    native equivalent (occluded/minimised window) is what the "hidden near 0 %" budget relies on.
