# Golden fixtures

Everything in this directory was **recorded**, not written: it is the output of the unchanged TypeScript
original (`shared/`, `client/`, `server/`) and of an unchanged isolated server (`MOCK=8`, port 2700,
`PIXEL_STREAM_DATA_DIR=native/target/test-data/2700`, a throwaway database that is deleted on every run).
Every later test in `native/` is measured against these files. A changed fixture is a reviewed event.

Regenerate everything with one command (a fresh server every time, about eight minutes):

```
native/tools/fixtures.sh                 # all stages
native/tools/fixtures.sh sharedlogic     # one stage (still starts and stops its own server)
FIXTURE_PORT=2711 native/tools/fixtures.sh
```

The script refuses to run if the port is already taken (that would not be its server), starts the server
with `PIXEL_ADMIN_TOKEN=nativetest12` (protects nothing real), runs the stages in the only order in which they
can share one server, and stops the server by the PID that owns the port. It writes only under `native/`;
`server/`, `shared/`, `client/`, `assets/` are read. The generators are TypeScript run through the server's
`tsx` (`native/tools/*.mts`, helpers in `native/tools/lib`), so the repo's own modules are imported, never
re-implemented. Where the original is not importable under Node (it pulls in Phaser, or is a private method of
`OfficeScene`), the function's own source text is sliced out of the file and executed
(`tools/lib/extract.mts`): the bytes that run are the original's bytes with the type annotations stripped.

| stage | script | writes |
|---|---|---|
| `wire` | `record-wire.mts` | `wire/` |
| `wire-codec` | `gen-wire-codec.mts` | `wire-codec/` |
| `sharedlogic` | `gen-sharedlogic.mts` | `sharedlogic/`, `inputs/` |
| `render` | `gen-render-pure.mts` | `render/` |
| `art` | `record-art.mts` | `art/` |
| `http` | `record-http.mts` | `http/` (mutates server state, so it runs last) |

Sizes: about 26 MB in all (`wire` 11, `sharedlogic` 7, `art` 3, `inputs` 2.5, `render` 2, `wire-codec` 0.8). Most of
it is the real `furnitureAssetsLoaded` / `layoutLoaded` payloads, the per-patch decoded state snapshots and the
instance lists of the three maps.

## Redaction

* HTTP: `authorization`, `cookie`, `set-cookie` header values, every `token`, `password`, `secret`, `ticket`,
  `recoveryCodes` and TOTP `code` in a JSON body, and the `ticket` inside an `x-pixel-tv` header are replaced by
  `<REDACTED>`. Bearer tokens in a WebSocket URL (`_authToken`) likewise. A numeric `code` (Colyseus' error code)
  is not a secret and is kept.
* Wire: `viewerIdentity.agentToken` is the one per-account secret on the wire. It is replaced by a **same-length**
  run of `R` in the raw bytes and in the decoded JSON, so every frame is still well-formed and no length changes
  (`meta.json` of each session says how many replacements were made). Nothing else is altered: `sessionId`,
  `roomId` and `reconnectionToken` are single-use values of a server that no longer exists.
* The admin token of the isolated instance (`nativetest12`, fixed by the ground rules) and the test passwords
  (`<name>-pw12345`) appear in no recorded file, only in this README and in the generators; they protect nothing
  but the throwaway server.

## `wire/` — real sessions, raw bytes plus decoded JSON

One directory per session, recorded with the real `@colyseus/sdk` 0.18.2 over a tap on `fetch` and `WebSocket`
(a passive copy; no byte is altered). Per session:

* `frames.jsonl`: one line per WebSocket frame in both directions: `socket`, `tMs`, `dir` (`s2c`/`c2s`), `code`,
  `codeName`, `modifier`, `len`, `b64` (the raw frame), `decoded`. `decoded` is, for `ROOM_DATA` (13) the message
  `type` and the msgpack payload (msgpackr `unpack`; `undefined` appears as `{"$undefined":true}`, bytes as
  `{"$bin":...}`, NaN/Infinity as `{"$num":...}`), for `ERROR` (11) `{code,message}`, for `JOIN_ROOM` (10) the
  header (`reconnectionToken`, `serializerId`, `handshakeLength`, `handshakeOffset`), and for `ROOM_STATE` (14) and
  `ROOM_STATE_PATCH` (15) **the JS SDK's `state.toJSON()` after it applied that frame**.
* `http.json`: the matchmake and sign-in requests and responses (redacted). `sockets.json`: the WebSocket URLs
  and how each closed (code and reason). `meta.json`: counts per frame code and per room message type.
* `handshake.json` (join sessions): the reflection type table the JS decoder built.

| session | what it is |
|---|---|
| `join-uponu` | sign in, matchmake, JOIN_ROOM + 1 901-byte reflection handshake, ack, the full first state, 14 server messages (`providerCapabilities`, `characterSpritesLoaded`, `petSpritesLoaded`, `furnitureAssetsLoaded` 360 KB, `layoutLoaded` 105 KB, `zoneList`, `chatHistory`, `onlineUsers`, `playerAvatar`, `viewerIdentity`, `settingsLoaded`, …), then **260-261 patches** (the recorder waits for 260; the exact count varies per run) with the 8 mock agents moving and the player walking; client frames `playerMove` x5 and `chat` |
| `join-raceway`, `join-monza` | the same join into the two race zones (karts, race state, their layouts) |
| `reconnect-attempt` | the client closes with 4010 after 6 s; the SDK retries with `reconnectionToken` + `skipHandshake=true` and gets `ERROR` + close **4003** (wire.md WIRE-16: "never succeeds against this server") |
| `rejoin-after-drop` | the fresh join the app performs afterwards: a new session and a full state again |
| `error-no-token`, `error-bad-token` | matchmake succeeds, the socket gets `ERROR 526 unauthorized` and close 4002 |
| `error-bad-seat` | an unknown `sessionId`: `ERROR 524 seat reservation expired.` and close 4002 |

## `wire-codec/` — offline codec fixtures (wire.md 8.1)

Produced by the real `@colyseus/schema` 5.0.19 encoder over the real `RoomState` classes, and msgpackr 2.0.6.

* `handshake.json`: `Reflection.encode(new Encoder(new RoomState()))`, its decoded type table, and
  `identicalToLiveHandshake: true` (the offline bytes equal the 1 901 handshake bytes the live server sent).
* `sequence.json`: 85 scripted mutation steps. After each: the **patch** bytes, the **full-state** bytes, the JS
  decoder's `toJSON()` after applying the patch, whether a fresh decoder fed only the full state agrees
  (`fullStateDecodesToSame`, true everywhere), and the `onAdd` / `onChange` / `onRemove` event stream. Covers
  map add / remove / re-add / replace-in-one-patch / `clear` for characters, pets, karts, `tvScreens`; strings of
  0, 31, 32, 255, 256, 65 536 characters and 2-, 3-, 4-byte UTF-8; `number` at every varint boundary, float32 vs
  float64, NaN, +-Infinity, -0, epoch ms; `int32`, `uint16`, `uint32` values; `furnitureOn` push / pop / replace /
  splice / shift / empty / grow; `slicks` splice longer / shorter / equal / empty; `delays` push; the `race` record.
* `payloads.json`: msgpackr `Packr({useRecords:false})` bytes of representative server payloads (ints at every
  msgpack boundary, integers outside [-2^31, 2^32-1] becoming float64, `undefined` as `D4 00 00`, map16/array16
  boundaries, bin, UTF-8) with what `unpack` returns; the SDK's default `Packr()` (records) bytes of client
  messages with their `unpack`; and the same client messages as plain maps.
* `name-binding.json`: **partial** (see below).

## `sharedlogic/` and `inputs/` — golden tables of the shared pure functions

`inputs/` is what the tables were computed over, recorded from the live server: `furnitureAssets.json` (1 805
catalog entries, 1 805 sprite refs, six animation groups), `layout-uponu|raceway|monza.json` (the `layoutLoaded`
payload as sent), `sets.json`, `sheetGrids.json` (rows per sheet by the exact formula of
`client/src/net/tiledSheets.ts` from the served PNG heights), `characterSpritesLoaded.json`,
`petSpritesLoaded.json`, `providerCapabilities.json`, `zoneList.json`, `sheets.json` (real pixel size and column
count of each served character and pet sheet). Each layout table carries the sha256 of its input.

`sharedlogic/<family>.json` — `{input, expect}` cases (or `{input, throws}` when the original throws; a few
families use compact column tables, described by their own `meta`):

| file | functions (all run from the TypeScript original) |
|---|---|
| `constants` | every non-function export of `constants`, `types`, `protocol`, `commands`, `timetracking`, `effects`, `poseCadence`, `tvScreen`, `characterSpec`, `tiledSheetLayout`, race tables, kart/vehicle/helmet/item tables, both bubble sprites, `driveCamera`/`kartMotion` constants; `fleesFrom`, `chases` |
| `pose` | `poseFrame`, `posePlaybackLength`, `standColumn`, `poseChain`, `sheetRowForDir`: 10 hand-shaped specs (default, pet, no walk track, sit track, duplicate track name, track claiming more columns than the sheet has, ping-pong with 2 and 5 frames, empty, drink/feed tracks) plus every real served sheet's own spec, x every pose x `available` {0,1,2,5,7,8,9,64} x frames -3..20, 2^31, -2^31, 2^53-1 |
| `orientation` | `cellOrientation` (masks -1..300 and junk), `orientationOf`, `quarterTurnsOf`, `turnedExtent`, `turnFacing`: angles -720..720 step 15 plus NaN/Infinity/undefined/edges, nine sizes |
| `tv` | `tvGrid` (350+ cases incl. seeded LCG), `tvFrameRect`, `tvFrameDelay`, `parseTvScreenRect`, `tvScreenWorldRect`, `tvScreenKey`, the key regex, and the client's private `fitFrame` and `thinFrames` |
| `text` | `cleanName` (surrogate pairs cut at every length 28-34, U+0085, U+FEFF, U+00A0, lone surrogates, with `max`), `meetingSlug`, `conferenceKey`, `conferenceLabel`, `isPlayerAvatarSkin`, `playerAvatarSkinId`, `agentCount`, `clampTextLabelFontSize`, `sanitizeTextLabelFontFamily` |
| `commands` | `findCommand`, `commandsForGroup`, `mayRunCommand`, the registry |
| `zone` | the client's private `isZoneId` and `migrateSkin` (sliced from `OfficeScene.ts`) |
| `spec` | `resolveCharacterSpec`, `resolvePetConfig`, `specFrameCount` over junk, strings-as-numbers, `-0`, 1e308 and every served spec/config |
| `warp` | `warpStyle`, `isWarpStyleId`, `warpProgress`, `matrixRainScrollY`, `matrixRainDim` (ids 0, 1, 7, 255, 2^32-1, -1, 300; 96 timer steps each) |
| `worktime` | `formatWorkedTime`, `raceClock`, `pointsFor`, `isWorkStatus`, `bySeason` |
| `arcade` | `parseArcadeCatalog` (duplicates, wrong types, whitespace ids, `maxPlayers` 0, -3, 2.9, "4", NaN, Infinity) |
| `cadence` | `poseFrameMs`, `previewFrameMs`, `petPose`, `getCharacterPose` (every state x appliance x tool), `isReadingTool`, `extractToolName`, `isReadingToolName`, `isSubagentToolName` (capabilities from the recorded message) |
| `race` | `kartSpec`, `vehicleArt`, `helmetStyle`, `isHelmetId`, `kartItem`, `drawItem`, `lights`, `racePhaseOf` |
| `client_pure` | `speedFraction`, `lookAheadPoint`, `speedZoom`, `easeTowards`, `cameraBounds`, `worldToScreen`, `carriedPoint` |
| `spritedata` | the skin/pet template store as a sequence: before any load, after `setCharacterTemplates` + `setPetTemplates`, after `upsert` (append and replace-in-place) and after `remove`; `getSkinSpec`, `getCharacterSize`, `getPetSpec` (incl. the modulo asymmetry), `getPetConfig`, `getPetRoster`, `getPetPosePlaybackLength` |
| `catalog` | `buildDynamicCatalog` (1 805, no duplicate ids), `getCatalogEntry`, `entryFor` (20 real ids x 16 resize/turn variants), `animationFrameAt` at 20 elapsed values for every frame of every group, all the `resolve*` helpers, `effectiveAction`, `isClickAction` over 700 synthetic placements |
| `layout_uponu`, `layout_raceway`, `layout_monza` | `layoutToTileMap`, `groundCellRef` for every cell (through the layout's own `floorSets`/`tileFloorSet`), `cellOrientation` of every `tileFlip` value, `layoutToDecalInstances`, `layoutToFurnitureInstances` with all placements off and with every `onState` placement switched on, `getWallEdgeInstances`, `getWallFaceInstances`, `latticeMask` for every lattice point |
| `layout_synthetic` | real catalog ids x 28 modifications (rotation 90/180/270/-90/37/45, mirrors, resize, opacity, `zOffset`, each `sitFacing`, `canWalkOver`, `backgroundTiles`, unknown ids, overlapping stacks, rotated+resized), 8 decal orientations x flat/standing, hand-built wall edges (derived, authored lattice, faces, unknown set names), a `groundCellRef` sweep |
| `layout_defaults` | `createDefaultLayout`, `emptyZoneMap`, `deserializeLayout` |
| `scene_queries` | `OfficeScene`'s private `isSeatTile`, `actionAt`, `applianceAt`, `meetingRoomNameAt`, `tvTargets`, run from their own source over every tile of the three maps (plus a margin), with the ON variants applied, and over a synthetic television in plain / mirrored / turned / resized / overridden forms |

Comparison: integers and strings exactly; floats from `cos`/`sin`/`pow` to 1e-9 absolute (sharedlogic.md 8.1);
instance lists element-wise in order (`x, y, zY, width, height, spriteId` and the flags).

## `render/render_pure.json`

`warpBandScrollY/X`, the `warpBodyAlpha` / `warpBodyTransform` / `warpOverlayAlpha` curves (columnar, every
style including the unknown ones, both phases, 1 ms steps for the first 20 ms and 5 ms steps to 1.2 s),
`markerResolution` (zoom 0.2..20), `helmetArt.paint` for all 60 helmets at 14, 16 and 28 px, and
`derivedHelmet` over the colours read off every served character sheet's first frame (`#rrggbb[aa]` grid as the
input, so the Rust side feeds identical strings).

## `art/`

* `served/`: every art file as the server serves it: `/art/character/char_0..6`, `/art/pet/*`, `/art/effect/*`,
  `/art/vehicle/*`, every tileset sheet of `sets.json`, the furniture atlas and its manifest.
* `assets/`: byte copies of the bundled images the render spec names (`effects`, `vehicles`, `characters`, `pets`).
* `manifest.json`: sha256, size, IHDR (bit depth, colour type, interlace) and the **ancillary chunks** of each
  image. Result: no served or bundled PNG carries a `gAMA`, `iCCP`, `sRGB` or `cHRM` chunk, every one is 8-bit
  RGBA, and every served file is byte-identical to its file in `assets/` (`servedEqualsDisk`). render.md 7's
  worry about the browser applying colour chunks therefore does not arise for any current art.
* `scenes/*.png`, `scenes.json`: what the existing web client draws, captured with headless Chromium
  (HeadlessChrome 156, `--disable-gpu`, SwiftShader, 1400x813 CSS px, `deviceScaleFactor` 1) against the isolated
  server, DOM chrome hidden so only the world canvas shows: `monza-grid` (static ground, a kart, text labels,
  the player), `raceway-grid`, `uponu-office` (mock agents sitting and walking). Each has a second capture 1.5 s
  later (`*.b.png`) and `stability.differing`, the number of pixels that differ between the two: about 1 000 of
  1 138 200, i.e. animation and moving pawns. Scenes are for visual comparison and for the statics; they are not
  pixel-exact references for moving content.

## `http/` — recorded routes

`<scenario>.json` is a list of `{name, request, response}`; `response.body` is `json` (inline, redacted), `text`,
`file` (by sha256 into `bodies/`, used for PNGs and pages over 4 KB), or `empty`. Headers are lower-cased and
exactly as served (`date` and `etag` therefore vary per run).

| scenario | routes |
|---|---|
| `signin-and-gate` | `/health`, `POST /desktop/token` (create, sign in, normalised id, wrong password, unknown id, empty body, wrong admin token, short and 129-character password), the GET gate (`sets.json` with and without bearer, with `Accept: text/html`, bad bearer, `If-None-Match`, a tileset sheet, the atlas manifest, a public client-build file), `POST /matchmake/joinOrCreate/world` with and without bearer, unknown method and room |
| `signout` | `POST /desktop/signout` with and without a token, the gated GET before and after |
| `art` | `GET /art/<kind>/<id>` for every bundled id, `?v=` (immutable), `If-None-Match` 304 and stale, no bearer, every 404 shape; `POST /art/avatar` and `POST /art/asset/<type>/<name>` (missing / non-JSON / too-long header, not a PNG, 3x3 PNG, bad type, bad name, no bearer, non-admin 403, avatar as non-admin 200, admin 200) |
| `tv` | the ticketless refusals and the picture route's 404 / 401 shapes |
| `tv-flow` | the happy path: walk to uponu's television, receive `tvScreenReady`, refused uploads (wrong grid, no frames, frame over 128 px; the ticket survives), a real 2-frame upload, the spent ticket again, the synced `tvScreens` entry, the picture GET (current hash, `If-None-Match`, another hash, encoded comma, no bearer), a second ticket, clear, GET after clear |
| `account-config` | `/auth/oauth/config`, `/desktop/oauth/start|token`, `/account/totp`, `/auth/oauth/link/*`, `/mumble/config`, `/timetracking/config`, `/arcade/catalog`, `/arcade/allowed-games`, `/arcade/content/*` |
| `pages-and-admin` | `/`, `/login`, `/register`, `/logout`, `/meet/:slug` and `/info`, `POST /meet/:slug/join`, `/admin/users` as admin / non-admin / anonymous |
| `totp` | setup, enable (wrong code, wrong password, right), status, sign-in with 2FA (ticket), wrong code, unknown ticket, right code, recovery code, five wrong codes spending a ticket, a refused future-step code, a 31-second wait for the next step, regenerate, disable (wrong password, then right), sign-in after |
| `throttle` | twelve wrong passwords: the 11th and the right password after it get 429 |

## What is NOT recorded (reported as not done, not counted)

* **OIDC full flow** (needs an identity provider; `server/src/oidc/oidcLogin.int.test.ts` has the fake one): only the
  no-provider answers are recorded.
* **Wire probes** of wire.md 8.2 beyond the join/reconnect/error sessions: `command afk`, `setAlertVolume` + reconnect,
  `portalGo`, `meetingRoomList`, kick (4100), `setPassword` (4100), server SIGTERM (4001) / `kill -9` (1006),
  the oversize frame (1009), the version-gate fake server, the hung-join fake server, the race-setup bounds,
  two-client consistency. Only `playerMove` and `chat` client frames exist as real bytes. The cadence probe (0 data
  frames while nothing moves) is not recorded.
* **`wire-codec/name-binding.json` is partial**: it records the real field order by name; the variant schema
  (one field inserted, one removed) of wire.md 8.2 item 13 is not generated.
* **Functions that exist only inside a DOM class or a Phaser scene**: the chat box's `submit`/`showHelp`
  (`chatUI.ts`), the race HUD's gap column, lamp count and Stage % (`RaceHud` / `OfficeScene`), the character hit
  box and `bubbleAnchorPoint`, `sheetFrame` and every atlas-packing function (`sprites.ts`), `sheetFrameSize`,
  `withSheet`, `wallCell` (not exported), GIF decoding (`gifDecode.ts`) and the picture packer's canvas steps.
  The shared resolvers they call are all recorded.
* **Phaser internals**: the `TimeStep` delta smoother, `BaseCamera` clamp/follow, `TileSprite` quad snapping and
  the geometry capture of render.md 8.3 (depth, quad corners, tint per drawn sprite). The client has no clock or
  camera hook, so a pinned-clock harness and zoom 1 / zoom 2 scenes (the wheel moves in x1.1 / x0.9 steps from
  1.5 and cannot land on exactly 1 or 2) are not recorded either: `art/scenes` are default-zoom captures.
* **The 24-ordering loading-phase trace, frame traces (character clock, warp re-seed, idle state machine)**.
* **Resource measurements** (render.md 8.3 "resource oracle"): belong to the native client, not to a fixture.

## Where the recorded facts differ from the specs

* `uponu` now places a television (`sharedlogic/scene_queries.json`, `uponu_allOff.tvTargets`, one entry), which
  sharedlogic.md 8.2 says no bundled map does. The recorded `tv-flow` uses it; the synthetic television placements
  are kept for the turned, mirrored and resized forms the map does not have.
* `viewerIdentity` carries `agentToken`; every join recording redacts it (above).
* The first `ROOM_STATE` is empty (no characters); the player's pawn and the mock agents arrive in the first
  patches. A client must not assume the full state contains the world.

## Matrix (pa-matrix-model)

`native/scripts/gen-matrix-fixtures.sh` writes `fixtures/matrix/*.json` and the `unhomoglyph` table of `pa-matrix-model`. The generator
(`tools/gen-matrix.mts`, `tools/lib/matrix-harness.mts`) runs the REAL `MatrixStore`, `MatrixMedia` and matrix-js-sdk 42.2.0 from `client/` in Node against recorded `/sync`
bodies and a fake `fetch` that records every request; no server and no network.

| file | what |
|---|---|
| `rooms.json` | 229 rooms (hand-written cases and a seeded random sweep): `store.rooms()`, every member's name, the avatar fallback member, `roomInfo()` |
| `timeline.json` | `timeline()`, `threadTimeline()` and `threads()` of one room with edits, reactions, replies, kinds and a thread |
| `unread.json` | `threadIdForReceipt`, `hasUserReadEvent`, `fixNotificationCountOnDecryption`, the badge sum and the receipt targets, 12 scenarios; includes the push rules |
| `actions.json` | 40 scenarios: the requests `send`/`editMessage`/`toggleReaction`/`redact`/`notifyTyping`/`markRead`/`paginate`/`loadThreads`/`sendAttachment` made |
| `pure.json` | previews, reply-fallback stripping, image sniffing, file names, declared types, content validators, attachment decryption vectors, mxc URLs, avatar tint and initials, the collator order |
