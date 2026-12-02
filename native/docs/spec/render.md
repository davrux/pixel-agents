# World rendering — compatibility spec

Scope: everything the Electron/browser client (`client/`) does to turn synced world state plus HTTP art into pixels, and the timing/scheduling rules around it. Source of truth is the TypeScript at the repo state of 2026-11-26 (`PROTOCOL_VERSION = 31`, `shared/src/protocol.ts:111`; Phaser 4.2.1 per `node_modules/.pnpm/phaser@4.2.1`).

Notation: `file:line` is relative to `client/src/` unless it starts with `shared/`, `server/`, `assets/` or `node_modules/`. "TS" means the TypeScript original. "MUST" = observable behaviour a native client has to reproduce; "MAY" = implementation freedom (called out explicitly). Where this document says *UNVERIFIED* the statement was not confirmed against running code and the parity oracle (section 8) must settle it.

---

## 1. Purpose and boundaries

**Purpose.** Define what the native renderer draws, in what order, at what position/size/alpha/transform, from which art, and when it redraws or sleeps — precisely enough to build a behaviour-identical renderer without reading the TS.

**In scope**
- Game surface, camera (zoom, scroll, bounds, follow, drive camera), pixel snapping.
- The loading phase (what is fetched, in what order, what the first frame waits for).
- Art: tilesets/sheets, furniture atlas, ref images, character/pet/effect/vehicle sheets, runtime atlas behaviour.
- Static world: ground, decals, placed images, walls, text labels, furniture, depth ordering, culling.
- Dynamic world: characters, pets, karts, skid marks, oil slicks, bubbles, head markers, warp effects, scuffle clouds, pet badges, TV screens.
- Presentation-timing clocks that live in the client (animation phase, interpolation, sip loop, flicker).
- Idle/sleep/wake scheduling of the render loop (this is where the resource budget is won).

**Out of scope (other specs; only the seam is described here)**
- Wire/Colyseus decoding and message routing (the renderer consumes already-decoded values; the field list it reads is in 3.12).
- The pose/frame **decision** (server) — the renderer only maps pose → sheet column.
- DOM chrome drawn over the canvas: name labels, chat bubbles (HTML), tooltip, HUD, race HUD, dialogs, loading overlay panel, settings. Their placement uses the same camera transform (3.2, `worldToScreen`) and runs at ~20 Hz (3.14), but their content is not specified here.
- TV upload pipeline (GIF decode, packing, `POST /tv/screen`) — only the *display* half is here (RENDER-45).
- Character/pet editor pixel work.
- Sound.

**Invariants inherited from AGENTS.md that bind the native client**
1. Renderer draws synced state; it never decides gameplay. The only client-side clocks are presentation timing (animation frame phase, interpolation, sip loop, flicker, TV/furniture animation, skid marks).
2. Never branch on `state` or tool name in the renderer: the pose string decides the picture (one narrow, documented exception for `state === 'type'` sit offset, RENDER-31).
3. All server URLs go through one fetch helper that attaches the bearer on desktop (`net/room.ts:37-45`). No relative URLs.

---

## 2. Feature inventory

IDs are stable. "Status in TS" is always *shipping* unless noted.

### Surface, camera, snapping
- **RENDER-01** Game surface: one full-window canvas, scale mode RESIZE, nearest-neighbour textures, no antialias; clear colour `#171514` on the camera (game bg `#14161c` is only the pre-scene colour). (`main.ts:21-32`, `scenes/OfficeScene.ts:561`)
- **RENDER-02** Camera model: zoom about the viewport centre; world point under screen centre = `midPoint`; scroll clamped to bounds with Phaser's exact clamp formula.
- **RENDER-03** Default zoom 1.5; wheel zoom ×1.1 in / ×0.9 out toward the pointer, **one step per wheel event whatever its magnitude, and `deltaY == 0` (a pure horizontal scroll) zooms IN**; floor `minZoom()`; ceiling 14; no persistence; re-clamped every awake frame (3.2). While the follow camera is attached the pointer anchoring is overwritten by the next frame's re-centre, so "toward the pointer" is only visible with follow off or detached.
- **RENDER-04** Camera bounds rule (`cameraBounds`): centred on map, at least view-sized, half-screen overscroll when the map is larger than the view or while driving.
- **RENDER-05** Follow camera: centres on the local player's *interpolated* position every awake frame; manual drag detaches; re-attaches when the player's own position changes by >0.5 px; can be switched off by the viewer setting (RENDER-50).
- **RENDER-06** Drive camera: look-ahead up to 3.5 tiles along the heading scaled by speed fraction; speed zoom factor 1 → 0.75 eased at 2/s.
- **RENDER-07** Pixel snapping: **vertex rounding only when the effective sprite transform is a pure translation (zoom exactly 1, no sprite scale/rotation/flip)**; otherwise sub-pixel positions are drawn with nearest sampling. This is Phaser 4.2.1 behaviour and is the single easiest parity trap (3.3).

### Loading and art
- **RENDER-08** Loading phase: nothing is drawn until catalog + layout + character sheets have arrived (or 15 s deadline), then tilesets named by the layout and ref images named by its placements are fetched, then a final static build (TS may also rebuild behind the overlay while ref images land). The deadline bounds only the websocket waits, not the HTTP fetches; pet and avatar sheets are not awaited. (4.1)
- **RENDER-09** Tileset sheets: `sets.json` → only sheets the layout names (`floorSets`+`wallSets`) are fetched and registered as one texture each; later maps may register more (merge, never replace); a batch is all-or-nothing (one failed fetch registers none of it); a loaded sheet is never refetched within a visit. (4.4, 4.5)
- **RENDER-10** Furniture atlas: manifest + PNG fetched in the loading phase; dimension cross-check; optional (fallback path exists).
- **RENDER-11** Ref images: per-id `{img,x,y,w,h}` table from the catalog message; images fetched eagerly for the zone's ids, lazily afterwards; ≤3 attempts per path; success **and failure** trigger a 50 ms coalesced repaint that does not wake a sleeping loop; while in flight the id draws `__MISSING`; cached per path for the visit. (3.8, 4.3, 4.4)
- **RENDER-12** Character/pet art: each skin/pet is one PNG sheet with `cols = floor(w/frameW)`, `rows = floor(h/frameH)`; registered under id; cells resolved lazily.
- **RENDER-13** Effect and vehicle sheets: constant ids fetched from `/art/effect/<id>` and `/art/vehicle/<id>` in the loading phase; failures non-fatal.
- **RENDER-14** Runtime atlas (behavioural contract only): same pixels → same GPU frame; transparent gutter; bounded pages; never evict. Implementation MAY differ.
- **RENDER-15** Sheet cell addressing: direction→row mapping (`down,up,right,left` = rows 0..3, **not** the `Direction` enum order); 3-row sheets mirror `right` for `left`; seated placeholder = stand cell shifted down 28 % of frame height and clipped.

### Static world
- **RENDER-16** Ground cells: one 16×16 image per non-VOID cell at depth −100000; cell rect formula incl. margin/spacing; error tile `#FF00FF`; flat `#808080` fill while no sheets exist.
- **RENDER-17** Tile orientation: eight orientations from a 3-bit mask via a fixed table; only diagonal states rotate; rotation about the cell centre.
- **RENDER-18** Decals: sparse placed pictures, flat (depth −99998.5) or standing (depth `y + height`), flips + diagonal turn; paint order breaks ties.
- **RENDER-19** Placed images: free pixel box, stretched, any angle about the bottom-left pivot, flips, opacity, depth −99999.
- **RENDER-20** Walls: lattice-point edge pieces and cell-aligned face pieces from wall sheets; depth `zY − 0.5`.
- **RENDER-21** Text labels: bottom-centre anchored text, size/colour/family/angle from the layout, 1 px black stroke, depth = `y`.
- **RENDER-22** Furniture draw: one pooled image per placement; size, angle (box vs art size), flips, opacity, depth `zY`.
- **RENDER-23** Furniture animation: client-side frame choice from `animationFrameAt(base, now)`; only changed frames re-textured; keeps the loop awake.
- **RENDER-24** Furniture ON state: placement list is rebuilt from the map with the ON variant for uids in `RoomState.furnitureOn`; ON art prefetched in the loading phase.
- **RENDER-25** Depth ordering: one numeric depth per drawable; table of constants; ties broken by the display list's **current** order under a stable sort — creation order for objects whose depth never changes, history-dependent for moving ones. (3.6)
- **RENDER-26** Static culling: statics (ground cells, decals, wall pieces — not placed images, texts or anything pooled) outside `worldView ± 16 px` (recomputed when the tile-quantised view changes) are invisible; **pixel-identical** to unculled. (3.9 step 6)

### Entities
- **RENDER-27** Character body: cell = `poseFrame(spec, pose, frame, cols)`; origin bottom-centre; depth `y + 8 + 0.5`; hidden if its sheet is not registered.
- **RENDER-28** Pose → column resolution incl. ping-pong expansion, `sit` synthesis, borrow chain `feed→drink→coffee→idle→stand`, clamp to available columns.
- **RENDER-29** Character animation clock: client-side per-character timer, reset on pose change, advanced at `poseFrameMs`, wrapped at `posePlaybackLength`.
- **RENDER-30** Interpolation: characters and pets ease to the last synced position with `k = 1 − exp(−18·min(dt,0.1))`; karts use a velocity-carried target and `k = 1 − exp(−30·min(dt,0.1))`.
- **RENDER-31** Typing sit offset: body drawn 6 px lower when `state === 'type'`; bubble 10 px lower.
- **RENDER-32** Speech bubbles (the two glyph bubbles above the head): sprite choice, position, fade on `waiting`.
- **RENDER-33** Head markers: ☕ (pose `coffee`), 💧 (pose `drink`), `💤 afk`; row layout, rasterisation at zoom bucket, sip loop.
- **RENDER-34** Warp (Matrix/Beam/Phoenix/Implode/Smoke/Fold): body alpha/transform, tiled or frame overlay, flicker, hiding of bubble/markers.
- **RENDER-35** Warp style table (id, duration, sheet) and unknown-id → `matrix`.
- **RENDER-36** Pet body: sheet id `<kind>_<variant>`, `petPose` → cell, rest lift, spawn/despawn fade, depth `y + 8 + 0.5`.
- **RENDER-37** Scuffle cloud: one 32×32 picture per verified pair, both pets hidden, frame by wall clock at 90 ms.
- **RENDER-38** Pet badge (🏆 / 💫) in the WIN/LOSE beat.
- **RENDER-39** Karts: two images per kart (back/front halves) rotated by heading, three depth steps with the driver.
- **RENDER-40** Driver helmet: generated 14×14 helmet instead of the character figure while driving; position/rotation/depth rules.
- **RENDER-41** Skid marks (ring of 96) and oil slicks.
- **RENDER-42** Hidden-state rules: what hides what (cloud hides pets and badges; warp hides bubble and markers; driving hides bubble, markers, warp art).

### TV, scheduling, resilience
- **RENDER-43** Fallback/placeholder textures and "draw nothing" rules for missing art.
- **RENDER-44** Hot paths: pushed map, catalog reload, late ref image, new tileset — what is rebuilt and when.
- **RENDER-45** TV screens: glass rect from map, picture from synced URL, contain-fit on black, per-picture texture lifetime, frame phase from delays.
- **RENDER-46** Render scheduling: idle detection, grace 6 frames, sleep after 120 idle frames, wake sources, hidden → sleep, 20 Hz overlay cadence.
- **RENDER-47** Frame guard: an exception inside a frame skips that frame and never stops the loop.
- **RENDER-48** Synced-value hygiene: out-of-range `dir` → DOWN + state-mismatch report.
- **RENDER-49** Perf overlay (F8 / `?perf=1`): fps, frame ms, counts, `cull drawn/total`. Diagnostic; native needs an equivalent but not identical.

### Added by the completeness review (2026-11-26)
- **RENDER-50** Follow-camera inputs: the viewer setting `settingsLoaded.cameraFollow` (follow unless it is exactly `false`; changed from Settings with `setCameraFollow {enabled}`), and the follow target `myPlayerId` from `viewerIdentity.playerId` / `playerSpawned.playerId` (null ⇒ nothing to follow, the camera stays where it is). The re-centre is instantaneous (no camera smoothing). (3.2, 3.5)
- **RENDER-51** Two client clocks, ported exactly: the frame **time** (raw monotonic ms at the frame; `scene.time.now` and the `time` argument of `update`) drives every *phase* (furniture animation, scuffle frame, sip, TV, skid fade, kart carry age); Phaser's **smoothed delta** (10-frame mean with outlier replacement) drives every *accumulator* (character animation timer, warp timer, interpolation `k`, drive-zoom ease). (3.18)
- **RENDER-52** Page-lifetime reset: zone travel and reconnect reload the whole client, so zoom returns to 1.5, the camera re-initialises on the first layout, and every render cache (atlas pages, sheets, ref images, furniture atlas, marker textures) starts empty. Native MAY keep caches across a zone change but MUST reset the camera state. (4.5)
- **RENDER-53** Presentation of the canvas at device-pixel-ratio > 1: the canvas is CSS-pixel sized and Phaser sets CSS `image-rendering` to crisp/pixelated (because `antialias: false`), so the browser upscales it **nearest-neighbour**. (3.3 item 4)
- **RENDER-54** Background: nothing is drawn for VOID cells or outside the map; the camera clear colour `#171514` shows there (also inside camera overscroll). (3.9)
- **RENDER-55** Pre-layout fallback world: until a version-3 layout arrives the renderer draws the engine's built-in 20×11 default layout (all cells local id 0 of no set, border walls, no furniture). If the loading deadline passes with no layout, that is what the first frame shows: a 20×11 flat `#808080` field with no walls (no sheets are fetched because the layout names none), at Phaser's default zoom 1, camera at the origin. (4.1, edge case 21)

---

## 3. Contracts (exact)

### 3.1 Constants (quoted)

| Name | Value | Source |
|---|---|---|
| `TILE_SIZE` | 16 | `shared/src/office/constants.ts:2` |
| `DEFAULT_ZOOM` | 1.5 | `scenes/OfficeScene.ts:220` |
| wheel factor | `dy > 0 ? 0.9 : 1.1` | `OfficeScene.ts:2147` |
| zoom ceiling | 14 | `OfficeScene.ts:2098,2147` |
| `minZoom()` | `officeW/H ≤ 0 → 1`; else `max(0.2, min(1, min(scaleW/officeW, scaleH/officeH)))` | `OfficeScene.ts:2080-2084` |
| `IDLE_GRACE_FRAMES` / `SLEEP_AFTER_IDLE_FRAMES` / `OVERLAY_INTERVAL_MS` | 6 / 120 / 50 | `OfficeScene.ts:226,234,225` |
| `LOADING_DEADLINE_MS` | 15 000 | `OfficeScene.ts:233` |
| `FLOOR_DEPTH` | −100000 | `render/PhaserRenderer.ts:112` |
| `IMAGE_DEPTH` | `FLOOR_DEPTH + 1` = −99999 | `PhaserRenderer.ts:117` |
| `WALK_OVER_DEPTH` | −99998 | `shared/…/constants.ts:277` |
| `DECAL_DEPTH` | −99998.5 | `shared/…/constants.ts:293` |
| `BUBBLE_DEPTH` | 1 000 000 | `PhaserRenderer.ts:118` |
| `MARKER_DEPTH` | 1 000 001 | `PhaserRenderer.ts:127` |
| `MATRIX_RAIN_DEPTH_OFFSET` | 0.01 | `PhaserRenderer.ts:121` |
| `CHARACTER_Z_SORT_OFFSET` / `PET_Z_SORT_OFFSET` | 0.5 / 0.5 | `shared/…/constants.ts:228,203` |
| `CHARACTER_BASELINE_HEIGHT` | 32 | `constants.ts:226` |
| `CHARACTER_SITTING_OFFSET_PX` / `BUBBLE_SITTING_OFFSET_PX` / `BUBBLE_VERTICAL_OFFSET_PX` | 6 / 10 / 24 | `constants.ts:227,230,231` |
| `BUBBLE_FADE_DURATION_SEC` | 0.5 | `constants.ts:229` |
| `PET_EFFECT_DURATION_SEC` | 0.3 | `constants.ts:202` |
| `DRIVER_SEAT_OFFSET_PX` | 4 | `constants.ts:496` |
| `CANVAS_ERROR_TILE_COLOR` | `#FF00FF` | `constants.ts:233` |
| `WALK_FRAME_DURATION_SEC` / `TYPE_` / `COFFEE_` | 0.075 / 0.3 / 0.5 | `constants.ts:26,27,44` |
| `PET_WALK_` / `PET_IDLE_` / `PET_DRINK_` / `PET_TALK_` | 0.12 / 0.4 / 0.4 / 0.4 | `constants.ts:57,195,194,201` |
| `PET_TAIL_WAG_DURATION_SEC` | 0.35 | `constants.ts:58` |
| `SCUFFLE_FRAME_DURATION_SEC` | 0.09 | `constants.ts:188` |
| `KART_MAX_SPEED_PX_PER_SEC` | 320 | `constants.ts:323` |
| Marker sizes | coffee/drink 7.5, afk 6, pet badge 6.5 (world px) | `PhaserRenderer.ts:128-129,144` |
| `MARKER_ROW_OFFSET_PX` / `MARKER_GAP_PX` / `PET_BADGE_OFFSET_PX` | 34 / 1.5 / 18 | `PhaserRenderer.ts:134,135,148` |
| `MARKER_AFK_COLOR` | `#ffd98a` | `PhaserRenderer.ts:130` |
| `SIP_PERIOD_MS` | 2200 | `PhaserRenderer.ts:151` |
| Skid marks | ring 96, interval 55 ms, fade 2600 ms, 9×3 px, alpha 0.4, tint `0x0a0908`, depth `FLOOR_DEPTH+0.5` | `PhaserRenderer.ts:85-90,730-733` |
| Oil slick | 16×(16·0.72=11.52) px, tint `0x14100c`, alpha 0.72, depth `FLOOR_DEPTH+0.4`, centre of cell | `PhaserRenderer.ts:760-764` |
| Helmet size | 14 px | `PhaserRenderer.ts:250` |
| `KART_CARRY_MS` / `KART_CATCH_UP_PER_SEC` | 50 / 30 | `render/kartMotion.ts:33,42` |
| `LOOK_AHEAD_TILES` / `SPEED_ZOOM_MIN` / `SPEED_ZOOM_EASE_PER_SEC` | 3.5 / 0.75 / 2 | `render/driveCamera.ts:29,31,33` |
| Atlas `PAGE` / `PAD` / `MAX_PAGES` | 1024 / 1 / 4 | `render/sprites.ts:75,79,96` |
| `MAX_REF_ATTEMPTS` | 3 | `sprites.ts:535` |
| TV bounds | frame ≤128×96, ≤48 frames, sheet width ≤2048, default delay 100, max delay 10000 | `shared/…/tvScreen.ts:21-34` |
| `TILED floor spacing` / `wall spacing` | 2 / 6 (read from sets.json at runtime, never hard-coded) | `shared/…/tiledSheetLayout.ts:97,108` |

### 3.2 Camera

World→screen (viewport `W×H` CSS px, zoom `z`, scroll `(sx,sy)` = world coordinate of the viewport's top-left *in unzoomed space*):

```
midX = sx + W/2          midY = sy + H/2          (BaseCamera preRender, Camera.js:600-601)
screenX = W/2 + (wx − midX)·z      screenY = H/2 + (wy − midY)·z      (driveCamera.ts:106-111)
worldView = rect(midX − W/(2z), midY − H/(2z), W/z, H/z)             (Camera.js:604-611)
```

`centerOn(x,y)`: `midPoint = (x,y)`, `scroll = (x − W/2, y − H/2)` then clamp. (`BaseCamera.js:680-694`)

Clamp (`BaseCamera.js:968-987`, Y symmetric), with `dw = W/z`, bounds `(bx0,by0,bw,bh)`:
```
bx = bx0 + (dw − W)/2
bmax = max(bx, bx + bw − dw)
sx = clamp(sx, bx, bmax)
```
Clamp is applied in `centerOn`, `setBounds` and every `preRender`. Bounds therefore also re-clamp the scroll after any zoom change (OfficeScene calls `applyCameraBounds` after each zoom write).

Bounds (`render/driveCamera.ts:131-144`):
```
overscrollX = (!driving && viewW >= officeW) ? 0 : viewW/2      with viewW = W / zoom
overscrollY likewise with H, officeH
width  = max(officeW + 2·overscrollX, viewW)
height = max(officeH + 2·overscrollY, viewH)
bounds = (officeW/2 − width/2, officeH/2 − height/2, width, height)
```
Recomputed on: zoom write, resize (`Scale RESIZE`), driving flag change, first layout (`OfficeScene.ts:2054-2127`). `officeW/H = cols·16 / rows·16` of the **current** layout, updated by every `onLayout`.

Zoom writer (single place, `OfficeScene.ts:2096-2102`): `want = clamp(baseZoom·driveZoom, minZoom(), 14)`; write only if `|cam.zoom − want| ≥ 1e-4`; then re-apply bounds.

Wheel (`OfficeScene.ts:2143-2158`): `baseZoom = clamp(baseZoom·(dy>0?0.9:1.1), minZoom(), 14)`; `applyZoom()`; if the zoom actually changed (`after !== before`; at floor/ceiling nothing more happens): `setScroll(scrollX + (p.x − cam.x − W/2)·(1/before − 1/after), scrollY + (p.y − cam.y − H/2)·(1/before − 1/after))`, `p` = pointer in canvas coordinates, `cam.x/y` = camera viewport origin (0 for the full-window camera). `setScroll` does not clamp; the clamp happens at the next `preRender` (`applyZoom` already re-applied the bounds).

Wheel details that are observable (`OfficeScene.ts:2143-2147`): the factor depends only on the **sign** of `deltaY` (`deltaMode` and magnitude are ignored, so a trackpad that fires 30 events per gesture zooms 30 steps); `deltaY === 0` (a horizontal-only wheel/trackpad event) takes the `1.1` branch and zooms **in**. Only wheel events over the canvas zoom (Phaser input); a wheel anywhere in the window also wakes the loop (4.3). Native MUST reproduce the sign rule and per-event stepping; ignoring `deltaY == 0` is a defensible fix but is a deviation and is listed in 8.4.

Zoom re-clamp every frame: `updateDriveCamera` (4.2 step 4) calls `applyZoom()` on **every awake, non-loading frame**, driving or not. So `cam.zoom` always converges to `clamp(baseZoom·driveZoom, minZoom(), 14)` on the next awake frame after anything that moves `minZoom()` (window resize, a pushed map of a different size). `baseZoom` itself is not re-clamped by that; only the wheel clamps it.

Follow overrides the wheel's anchoring: with follow enabled and attached, step 5 of 4.2 calls `centerOn(player)` on the next frame and the pointer-anchored scroll from the wheel is lost; the visible effect is "zoom about the player". `centerOn` is instantaneous — there is no camera lag or smoothing anywhere except the drive zoom ease.

First layout only (`cameraInitialized`): `baseZoom = 1.5`, `cam.setZoom(1.5)` directly (not through `applyZoom`; the clamp to `minZoom` happens on the next frame), `centerOn(w/2, h/2)` (`OfficeScene.ts:2056-2062`). Later layouts keep zoom and position (only bounds update). Before the first layout the camera is at Phaser's defaults (zoom 1, scroll 0,0, no bounds) — see RENDER-55. Because a zone change reloads the client (RENDER-52), "first layout" means first layout of each zone visit and of each reconnect.

Follow inputs (RENDER-50): `cameraFollowEnabled = settingsLoaded.cameraFollow !== false` (default true before the message arrives); `myPlayerId` from `viewerIdentity.playerId` (number) and `playerSpawned.playerId` (number or anything else ⇒ null). The target is `drivePose() ?? playerPosition(myPlayerId)`; a missing character ⇒ no re-centre that frame.

Drag pan: `scroll −= pointerDelta / zoom` (`OfficeScene.ts:2327-2328`) sets `cameraFollowDetached` (details of the drag handler are UI; the contract is "detach until the player's own interpolated position moves >0.5 px in x or y from the position at detach", `OfficeScene.ts:2589-2597`).

Drive camera (all pure functions, `render/driveCamera.ts`):
```
speedFraction(s, max) = max>0 ? clamp(s/max, 0, 1) : 0
lookAhead(x,y,heading,s,max,16) = (x + cos(h)·f·3.5·16, y + sin(h)·f·3.5·16),  f = speedFraction
speedZoom(s,max) = 1 − (1 − 0.75)·f
easeTowards(from,to,dt,perSec,eps=0.002): k = min(1,max(0,dt)·perSec); n = from+(to−from)k; |n−to|<eps ? to : n
```
Per frame while any kart's `driverId == myPlayerId`: `driveSpeed = hypot(vx,vy)` (synced velocity of that kart); `driveZoom = easeTowards(driveZoom, speedZoom(driveSpeed,320), dt, 2)`; follow target = `lookAhead(kart.x, kart.y, drawHeading, driveSpeed, 320, 16)` using the **interpolated** kart position; otherwise target = player's interpolated position (`OfficeScene.ts:4260-4310, 2580-2600`). `driveZoom` returns to 1 on foot. Kart interpolation runs **before** the camera in the same frame (`OfficeScene.ts:2576`) — this ordering is observable (judder) and MUST be kept.

### 3.3 Pixel snapping (Phaser 4.2.1 — read the source, do not assume Phaser 3)

Config: `pixelArt: true`, `render: { antialias: false, roundPixels: true }` (`main.ts:25-27`).

Effective WebGL behaviour (`node_modules/.pnpm/phaser@4.2.1/node_modules/phaser/src/renderer/webgl/renderNodes/transformer/TransformerImage.js:181-195`, `gameobjects/GameObject.js:222,730-745`):
- Every Image has `vertexRoundMode = 'safeAuto'`.
- After projecting the quad through `cameraViewMatrix · spriteMatrix`, `onlyTranslate = (m[0]===1 && m[1]===0 && m[2]===0 && m[3]===1)`.
- Quad corner coordinates are `Math.round`ed **iff** `camera.roundPixels && onlyTranslate`.
- `onlyTranslate` is true only when camera zoom is **exactly 1**, camera rotation 0, sprite `scaleX=scaleY=1`, sprite rotation 0, and **no flip** (flip is applied as scale −1, so flipped sprites are not rounded).

Consequences MUST be reproduced:
1. At default zoom 1.5 (and any zoom ≠ 1) **nothing is snapped**: sprites sit at fractional screen positions, sampled NEAREST. At zoom 1 unflipped, unscaled, unrotated sprites snap to whole screen pixels; flipped/scaled/rotated ones (e.g. a mirrored decal, a `setDisplaySize` that differs from the frame size) do not.
2. Bubble position is explicitly `Math.round(ch.x)`, `Math.round(ch.y + …)` in world units (`PhaserRenderer.ts:935`); other entities are not rounded in world space.
3. `TileSprite` and the camera "copy internal" path have their own rounding (`TransformerTileSprite.js:144`, `renderNodes/Camera.js:314`); the Matrix/beam tile is drawn at the same effective rule as an image.
4. Canvas HiDPI: Phaser creates the canvas at CSS-pixel size; nothing in the client scales it by `devicePixelRatio` (grep of `main.ts`/`OfficeScene` shows no DPR use). The browser upscales the canvas **nearest-neighbour**: because `antialias: false`, Phaser's `CreateRenderer` calls `CanvasInterpolation.setCrisp(canvas)` (`node_modules/.pnpm/phaser@4.2.1/node_modules/phaser/src/core/CreateRenderer.js:92-95`), which sets CSS `image-rendering` through `optimizeSpeed, -moz-crisp-edges, …, crisp-edges, pixelated` (last one the engine accepts wins: `pixelated` in Chromium/Electron, `crisp-edges` in Firefox). At a fractional DPR (1.25, 1.5) that nearest upscale makes CSS pixels alternately 1 and 2 device pixels wide. RENDER-53. A native client rendering at physical-pixel resolution is a deliberate (allowed) divergence for DPR>1 — it will look sharper than Electron at fractional DPR — but then the zoom-1 snapping must be defined in **CSS** pixels, not device pixels, to stay equivalent.

### 3.4 Routes and headers the renderer uses

All fetches go through `serverFetch(path)`; a path starting `/` is joined to `serverHttpOrigin()`, absolute `http(s)://` is used as is; on desktop `Authorization: Bearer <token>` is added; browser relies on the session cookie (`net/room.ts:37-45`). Native: one helper, bearer always.

| Route | Used for | Notes |
|---|---|---|
| `GET /assets/tiled/sets.json` | sheet registry | cached promise, failed fetch not cached and retried by a later call (`net/tiledSheets.ts:92-104`). Shape below. |
| `GET /assets/tiled/<manifestRel>` (default `png/baked/atlas-furniture.json`) | furniture atlas manifest | `manifestRel = sets.atlas \|\| 'png/baked/atlas-furniture.json'` (`tiledSheets.ts:44`) |
| `GET /assets/tiled/<manifest.image>` | furniture atlas PNG | must be `width×height` equal to manifest, else atlas rejected (`tiledSheets.ts:50-55`) |
| `GET /assets/tiled/<f.img \|\| png/baked/<name>.png>` | one tileset sheet | default fetch cache mode: server sends `max-age=0` + ETag so a re-baked sheet revalidates (`tiledSheets.ts:119-137`) |
| `GET /assets/tiled/<ref.img>` | ref image (furniture/decal art not in the atlas) | `serverFetch(`${serverHttpOrigin()}/assets/tiled/${img}`)` (`sprites.ts:572`) |
| `GET /assets/tiled/<pi.src>` | placed image file | path from `PlacedImage.src` (`PhaserRenderer.ts:388`, `sprites.ts:380`) |
| `GET <entry.url>` | character / pet / avatar sheet | URL given by `characterSpritesLoaded` / `playerAvatar` / `petSpritesLoaded`: `/art/<kind>/<id>?v=<hash>`; response `image/png`, `ETag: "<hash>"`, `Cache-Control: private, max-age=31536000, immutable` when `v` present else `private, no-cache`; 404 `{error:'not found'}`; 304 on `If-None-Match` (`server/src/artApi.ts:233-257`) |
| `GET /art/effect/<id>` | effect sheets | ids from `EFFECT_SHEETS` (`art/effects.ts:34`) |
| `GET /art/vehicle/<id>` | kart sheets | ids from `VEHICLE_ART` (`art/vehicles.ts:30`) |
| `GET /tv/<zone>/<col,row>/<hash>` | TV picture | `src` string is the synced value, fetched as given. Server: 401 no session, 404 on malformed/stale hash, `image/png`, immutable (`server/src/tvScreenApi.ts:117-132`) |

`sets.json` shape (`tiledSheets.ts:63-87`):
```
{ sheets?: [{ name, columns, spacing, margin?=0, img?, tileWidth?=16, tileHeight?=16 }], atlas?: string }
```
Rows of a sheet are **derived**: `rows = round((bitmapHeight − 2·margin + spacing) / (tileHeight + spacing))` (`tiledSheets.ts:176-181`).

Atlas manifest (`tiledSheets.ts:20-27`): `{ image, width, height, gap, extrude, frames: { <catalogId>: {x,y,w,h} } }`; rejected if `frames` missing/empty.

### 3.5 Wire/message inputs the renderer needs

Renderer-relevant fields only. Types are the schema's (`shared/src/schema/officeSync.ts`); the client reads them by reflection so numbers arrive as JS numbers.

**CharacterSync** (read in `applyChar`, `OfficeScene.ts:1246-1290`): `id:int32, x,y:number, dir:uint8 (0 down,1 left,2 right,3 up), state:string, controller:uint8, pose:string, skin:string, isActive:bool, reading:bool, bubble:string ('' | 'permission' | 'waiting'), bubbleTimer:number, matrixEffect:string ('' | 'spawn' | 'despawn'), matrixEffectTimer:number, warpStyle:string, helmet:string, afk:bool, isSubagent …` (non-render fields omitted).
- `rc.matrixEffectTimer` is **re-seeded from the wire only when `matrixEffect` becomes non-empty or *changes*** (`spawn`↔`despawn`), and zeroed when empty; between patches it is advanced locally by `dt` seconds (`OfficeScene.ts:1264-1278, 2639`). MUST be reproduced: a warp goes despawn→spawn within one tick and never passes through `''`.
- `reading:true` ⇒ `currentTool='Read'` (only used by the server for pose; the renderer reads `pose`).

**PetSync**: `id, x, y, dir, state:string, kind:uint8 (0 dog,1 cat,2 bird, anything else → dog), variant:uint8, frame:uint8, effect:string ('' | 'spawn' | 'despawn'), effectTimer:number, restLift:uint16, scufflePartnerId:int32` (0 ⇒ none) (`OfficeScene.ts:1476-1488`, mapping `k===1?'cat':k===2?'bird':'dog'`).

**KartSync**: `id, x, y, heading:uint16 (hundredths of a radian → /100), driverId:int32, sliding:bool, art:uint8, vx, vy:number` (+ race fields not rendered). `snapAt = performance.now()` stamped on every patch touching the kart (`OfficeScene.ts:1352-1380`).

**TvScreenSync** map (key `"col,row"`): `src:string, frameW:uint16, frameH:uint16, delays:uint16[]`. The client defaults `frameW/frameH` to 1 when 0 and maps `delays` to numbers (`OfficeScene.ts:1197-1206`).

**RoomState**: `furnitureOn: string[]` (placement uids), `slicks: uint32[]` (packed `row·cols+col`, copied wholesale on any change, `OfficeScene.ts:1186-1192`).

**Asset messages** (`net/bridge.ts`): `characterSpritesLoaded {characters:[{id,data:{url, artFrame?, spec?, name, petConfig?…}}], bundledIds}`; `playerAvatar {id, url, …entry}`; `playerAvatarGone {id}`; `petSpritesLoaded {dogs,cats,birds}` (sheet id = `<kind>_<index in array>`); `furnitureAssetsLoaded {catalog, sprites?, spriteRefs?}`; `layoutLoaded {layout}`. Frame size for a sheet = `entry.artFrame ?? entry.spec.frame`, default **16×32** (`bridge.ts:50-55`). A failed sheet fetch leaves the skin without art (that pawn is not drawn) and logs the URL (`bridge.ts:56-58`).

**Viewer messages on the `'m'` channel the renderer depends on** (`OfficeScene.ts:926-956, 984, 4655-4669`): `viewerIdentity {playerId?: number, …}` and `playerSpawned {playerId: number | other}` set the follow target (RENDER-50); `settingsLoaded {cameraFollow?: boolean, …}` sets follow (anything but `false` ⇒ on). Every `'m'` message wakes the loop (4.3). The renderer does NOT read the account's own `settingsLoaded.warpStyle`/`helmet`: what is drawn comes from the synced `CharacterSync.warpStyle`/`helmet` of each pawn.

**Layout** (`OfficeLayout`, accepted only if `version === 3`, otherwise ignored with a console error; nothing is drawn then — `bridge.ts:121-137`). Render-relevant fields: `cols, rows, tiles:number[] (row-major, local tile id, −1 = VOID), tileFloorSet?:number[], tileFlip?:number[] (3-bit mask), floorSets?:string[], wallSets?:string[], walls?:{vertical,horizontal,latticePiece?,latticeSet?,latticeColor?,faces?{piece,set?,color?}}, furniture:PlacedFurniture[], decals?:PlacedDecal[], images?:PlacedImage[], texts?:PlacedText[]` (`shared/src/office/types.ts:1064-1190`).

### 3.6 Depth ordering

Every drawable has a numeric `depth`; drawing order is ascending depth. **Ties are resolved by the display list's current order (Phaser's stable sort, `gameobjects/DisplayList.js:185-189` runs `StableSort(this.list, sortByDepth)` IN PLACE); later = on top.** New objects are appended to the end of the list. Because the sort mutates the list and is stable, the tie-break between two objects is the order the *previous* sort left them in, not their creation order: if A (created first) was once deeper than B and the two later reach the same depth, B stays below A only if it was below A after the last sort — i.e. for objects whose depth changes (characters, pets, karts, clouds, warp overlays, badges) the tie-break is **history-dependent**. For objects whose depth never changes after creation (statics, pooled furniture between rebuilds) it equals creation order. The list is re-sorted whenever an object was queued/changed (cost note in AGENTS.md).

Native MUST reproduce creation-order ties for statics and furniture (the cases below). For moving entities an exact reproduction needs the whole sort history; native SHOULD use a deterministic tie-break instead (ascending synced entity id within one kind; kinds in the creation order `karts → characters → pets` that `PhaserRenderer.update` uses), and the geometry oracle (8.3) must treat equal-depth moving pairs as order-free. Recorded in 8.4.

| Drawable | Depth | Source |
|---|---|---|
| Ground cell / fallback fill | −100000 | `PhaserRenderer.ts:310,324,327` |
| Skid marks | −99999.5 (`FLOOR_DEPTH+0.5`) | `:732` |
| Oil slick | `FLOOR_DEPTH + 0.4` = −99999.6 | `:763` |
| Placed image | −99999 | `:384` |
| Walk-over furniture (rug) | −99998 | `layoutSerializer.ts:166` |
| Flat decal | −99998.5 | `layoutSerializer.ts:243` |
| Standing decal | `row·16 + entry.height` | `layoutSerializer.ts:243` |
| Wall edge piece | `latticeRow·16 − 0.5` | `PhaserRenderer.ts:412`, `wallTiles.ts:81` |
| Wall face piece | `(row+1)·16 − 0.5` | `wallTiles.ts:118` |
| Furniture | `zY` from `layoutToFurnitureInstances` (3.7) | `PhaserRenderer.ts:564` |
| Text label | `pt.y` | `:429` |
| Character | `y + 8 + 0.5` (`y` = interpolated position) | `:891` |
| Pet | `y + 8 + 0.5` (un-lifted `y`) | `:1230` |
| Kart back half | `y + 8 + 0.5` | `:683-684` |
| Driver helmet | `kart.y + 8 + 0.5 + 0.5` | `:875` |
| Kart front half | `kart.y + 8 + 0.5 + 1` | `:690` |
| Warp overlay (tile/frames) | character depth `+ 0.01` | `:1040,1071` |
| Scuffle cloud | `max(a.y,b.y) + 8 + 0.5 + 0.1` | `:1156` |
| TV backing / TV picture | television depth `+ 0.004` / `+ 0.005` | `render/tvScreens.ts:156,160` |
| Speech bubble | 1 000 000 | `:793` |
| Marker / pet badge | 1 000 001 | `:983,1189` |

Creation-order facts that decide ties (MUST match, or define an explicit equal tie-break):
- Statics are created in this order inside `buildStatic`: ground cells (row-major), decals (paint order), placed images, wall edge instances then face instances, text labels (`PhaserRenderer.ts:302-431`). Flat decals share one depth and rely on paint order (`layoutSerializer.ts` doc, `OfficeLayout.decals` doc).
- Furniture images are a **pool**: image *i* is created the first time the list has ≥ *i+1* entries and is reused afterwards (`:532-538`). On the very first frame (`buildStatic` runs before the first furniture sync because `runLoadingPhase` ends with it) statics precede furniture in the list; after a **live** `buildStatic` (pushed map, late ref image) the new statics are appended *after* the pooled furniture, so a static with depth exactly equal to a furniture `zY` flips from "below" to "above" it. Walls avoid this by the −0.5 (comment `:410-411`); standing decals at `y + height` do not. Native SHOULD pick the *first-load* order (statics below equal-depth furniture) as the canonical tie-break; the difference is an existing TS inconsistency, record it as such.
- Characters, pets, karts, bubbles and markers are created lazily on first sight in map-iteration order of the synced collection.

### 3.7 Furniture instances (the render input)

`entryFor`, `resolveCanSitOn`, `resolveSitFacing`, `resolveCanWalkOver`, `resolveBackgroundTiles`, `resolveOnState`, `effectiveAction` and `animationFrameAt` are specified (and fixture-tested) in `sharedlogic.md` (SHAREDLOGIC-17, -18, -19, -20, -21); this section only restates what the renderer consumes.

`layoutToFurnitureInstances(placements)` (`shared/src/office/layout/layoutSerializer.ts:125-206`) is the shared function that yields `FurnitureInstance {spriteId, x, y, zY, width, height, mirrored?, flippedVertically?, angle?, artWidth?, artHeight?, opacity?}`. Native MUST port it exactly and check it against fixtures (it is also needed by the map/seat spec). Summary:
- `x = col·16`, `y = row·16`, base `zY = y + entry.height` (`entry = entryFor(item)`: catalog entry with the placement's own size/angle applied).
- Stack order = sort by `(zOffset ?? 0, array index)`. Output order follows that sort.
- Seats: `sitFacing === UP` ⇒ `zY = (row + footprintH)·16 + 1`; otherwise `zY = (row + 1)·16`.
- Walk-over (rug): `zY = WALK_OVER_DEPTH (−99998)`, does not participate in stacking.
- Otherwise for every tile in the footprint **below the first `backgroundTiles` rows**: if a previous instance already stands there with `topByTile ≥ zY`, `zY = topByTile + 0.5`; then `topByTile[tile] = max(topByTile, zY)`.
- Turned piece: `angle`, `artWidth/artHeight` = placement size, else catalog art size, else the occupied box.
- `opacity` only when `< 1`.
Decals use `layoutToDecalInstances` (`:230-250`): `zY = occludes ? y + entry.height : −99998.5`, flips copied as `mirrored`/`flippedVertically`/`flippedDiagonally`; a decal whose id is not in the catalog is skipped silently.

### 3.8 Textures and sprites — resolution rules

**Sheet cell (characters, pets, effects, vehicles)** (`art/sheetStore.ts`):
```
registerSheet(id, bitmap, frameW, frameH): cols = max(1, floor(w/frameW)), rows = max(1, floor(h/frameH)); replacing drops every cached frame
sheetCellFrame(id, dir, col, seated):
  c = clamp(col, 0, cols−1)
  wantRow = sheetRowForDir(dir)        // DOWN→0, UP→1, RIGHT→2, LEFT→3, anything else→0   (poseFrames.ts:35-46)
  mirror  = wantRow === 3 && rows < 4  // 3-row legacy sheet
  srcRow  = mirror ? 2 : min(wantRow, rows−1)
  rect    = (c·frameW, srcRow·frameH, frameW, frameH)
  seated  → draw shifted down by max(2, round(frameH·0.28)) px inside the same box, clipped at the box bottom
  mirror  → horizontal flip within the box
sheetRowFrame(id, row, col): c,r clamped; no mirror/shift (vehicle layers: row 0 = back half, row 1 = front half)
```
`Direction` is DOWN 0, LEFT 1, RIGHT 2, UP 3 (`shared/…/types.ts:65-70`) while sheet rows are down, up, right, left — passing one for the other is the classic bug; the mapping above is the only one.

**Furniture/decal id → frame** (`render/sprites.ts:689-720`, `spriteTextureFor`), order:
1. Baked atlas rect for the id (`atlasFrame`) — unless the id was marked stale (only possible while pixels are also supplied; the client does not receive pixels any more, so effectively: atlas hit wins).
2. Ref image frame (`refFrame`): image fetched on demand; frame rect `(ref.x,ref.y,ref.w,ref.h)`; returns *null until the image is there* (fetch is started on the first miss).
3. Neither and no pixels: log once per id (`no art for "<id>" — neither a fetched image nor pixels in the catalog`) and use the engine's missing-image placeholder (`__MISSING`, a 32×32 PNG — `Config.js:669`). **This branch is also taken while a ref image is merely in flight** (`refFrame` returns null for "fetch started" and for "in flight", and the client catalog carries no pixels), so a piece whose image has not arrived yet is drawn with `__MISSING` — not `__WHITE` — until the next re-sync after the image lands (the 50 ms repaint, 4.4), and the "no art" warning is printed once for it even though the art then arrives. Placement of the placeholder: furniture calls `setDisplaySize(drawW, drawH)` so `__MISSING` is **stretched to the piece's box**; a decal has no display size, so it is drawn at the placeholder's own 32×32 from the decal's top-left. After `MAX_REF_ATTEMPTS` failures the id stays `__MISSING` for the session. In practice the loading phase prefetches every id the map names (4.1), so this is seen only for art introduced live or after a fetch failure. RENDER-43. Native MAY draw nothing instead of a checker for the in-flight case (record as deviation) but MUST keep the permanent placeholder for ids that cannot be resolved.

Phaser's `__DEFAULT` (the initial texture of a placed image, 3.9 step 3) is a 32×32 **fully transparent** PNG (`Config.js:664`), so a placed image whose file has not arrived (or failed) is invisible, not a box.

**Tileset sheet frame** (`sprites.ts:476-493`): `x = margin + col·(tileW + spacing)`, `y = margin + row·(tileH + spacing)`; `null` (cell cannot be drawn) when `x + tileW > sheetW` or `y + tileH > sheetH`. The `margin` term was added 2026-09-15 and its absence was a 1 px visible bug; keep it.

**Ground cell → sheet cell** (`shared/…/floorTiles.ts:39-54`): `grid = sheetGrid(setName)`; `null` if `localId < 0`, set name undefined, set not loaded (warn once per name), `columns ≤ 0`, or `row ≥ rows`; else `row = floor(id/columns)`, `col = id % columns`. An unknown set is **never** replaced by another sheet.

**Wall cell** (`wallTiles.ts:28-40`): `null` if set undefined/not loaded (warn once), `piece < 0 || piece ≥ grid.rows`; else `{row: piece, col: swatch === null ? 0 : swatch + 1}`.

### 3.9 Static world construction (`buildStatic`, `PhaserRenderer.ts:282-446`)

On every call all previous statics, texts and images are destroyed first, `lastFurnitureRef = null` forces a furniture re-sync, culling state resets. The pooled furniture, entity, cloud, badge, TV and warp objects are **not** destroyed, which is why statics created by a later `buildStatic` end up after them in the display list (3.6).

VOID cells (`tile === -1`) and everything outside `cols×rows` draw nothing; the camera clear colour `#171514` shows through (RENDER-54).

1. **Ground.** For each cell with `tile ≠ −1`, `(px,py)=(c·16,r·16)`:
   - no sheets registered at all (`hasSheets()` false) → 16×16 solid `#808080`, depth −100000;
   - else `setName = layout.floorSets?.[layout.tileFloorSet?.[idx] ?? 0]`, `ref = groundCellRef(setName, tile)`, `tex = sheetFrame(ref)`; if no ref/frame → 16×16 solid `#FF00FF`;
   - else image, origin (0,0), depth −100000, orientation `cellOrientation(layout.tileFlip?.[idx])`: `flipX/flipY` as given; if `angle ≠ 0` set origin (0.5,0.5), position `(px+8, py+8)`, rotate `angle` degrees clockwise. (`:327-338`)
2. **Decals** (`layoutToDecalInstances(layout.decals)`): image at `(d.x, d.y)` origin (0,0), depth `d.zY`, `flipX = !!mirrored`, `flipY = !!flippedVertically`; art from `spriteTextureFor(spriteId)`. `orient = orientationOf(mirrored, flippedVertically, flippedDiagonally)`; if `angle ≠ 0`: origin (0.5,0.5), position `(d.x + d.width/2, d.y + d.height/2)`, rotation `angle`, flips set to `orient.flipX/flipY` (overriding). The image is drawn at the art's own size (no `setDisplaySize`).
3. **Placed images** (`layout.images`, skipped when `src` empty): origin `(0, angle===0 ? 0 : 1)`, position `(x, angle===0 ? y : y + height)`, display size `width×height` (stretched), rotation `angle`° clockwise about that origin, depth −99999, flips, alpha `opacity ?? 1`. Initial texture is the engine default (`__DEFAULT`) until the file arrives; on arrival `setTexture(key)` + `setDisplaySize(width,height)` **only if the image still exists** (a rebuild may have destroyed it) (`:369-398`, `sprites.ts:356-404`). One decode per image id regardless of how many placements share it; the texture key is `img_<imageId>`, so two placements with the same `imageId` but different `src` share whichever file arrived first. Sampling NEAREST like every pixel-art texture. A failed fetch/decode logs `[sprites] could not load image <src>: …`, leaves the image on the transparent `__DEFAULT` (invisible), and is retried only by the next `buildStatic` (the in-flight marker is cleared on failure; there is no attempt cap here, unlike ref images). The picture is never culled (step 6).
4. **Walls** (only if `hasSheets()` and `layout.walls`): `getWallEdgeInstances(walls, cols, rows, wallSets)` then `getWallFaceInstances(walls.faces, …)`; each → image at `(w.x, w.y)` origin (0,0), depth `w.zY − 0.5`; pieces without a frame are skipped. Edge piece: position `x = c·16 − 8`, `y = r·16 − 8 + (16 − tileH)`, `zY = r·16`; drawn for lattice `(c,r)` with `r∈0..rows`, `c∈0..cols`; if any `latticePiece` is non-null ("authored") only painted points draw, else points with `latticeMask ≠ 0`; `piece = painted ?? derived mask`; set = `wallSets[latticeSet[li] ?? 0]`, `swatch = latticeColor[li] ?? null`. Lattice mask: N(1)=`vertical[(r−1)·(cols+1)+c]` if r>0, E(2)=`horizontal[r·cols+c]` if c<cols, S(4)=`vertical[r·(cols+1)+c]` if r<rows, W(8)=`horizontal[r·cols+c−1]` if c>0 (`wallEdges.ts:76-83`). Face piece: `(c·16, r·16 + 16 − tileH)`, `zY=(r+1)·16`, piece = `faces.piece[r·cols+c]` (null skipped).
5. **Texts** (`layout.texts`): `text(x, y, str)` with `fontFamily = pt.fontFamily ?? "'FS Pixel Sans', monospace"`, `fontSize = (pt.fontSize ?? 8)px`, `color = pt.color ?? '#000000'`, `stroke '#000000'`, `strokeThickness 1`; origin (0.5, 1); rotation `pt.angle ?? 0` degrees clockwise about that origin; depth `pt.y`.
6. **Culling boxes**: after the build, each static's world AABB (from its own bounds, incl. rotation/flip) is stored once. Not culled in this call. "Statics" here is exactly ground cells (incl. the `#808080`/`#FF00FF` fills), decals and wall pieces — **placed images and text labels are never culled**, and neither are furniture, entities, clouds, TV layers or effects (`PhaserRenderer.ts:465-468`). Cull rule per awake frame (`cullStatics`, `:481-500`): `pad = 16`; `x1 = worldView.x − 16`, `y1 = worldView.y − 16`, `x2 = worldView.right + 16`, `y2 = worldView.bottom + 16`; recompute only when the key `round(x1/16),round(y1/16),round(x2/16),round(y2/16)` differs from the last one; a static is visible iff `box.x1 ≤ x2 && box.x2 ≥ x1 && box.y1 ≤ y2 && box.y2 ≥ y1` against the *unquantised* padded rect of the frame that changed the key. Because `cullStatics` runs only inside `view.update()` (4.2 step 10), idle frames and the loading phase never cull; a fresh `buildStatic` leaves everything visible until the next active frame.

**Tile orientation table** (`shared/…/tileOrientation.ts:58-67`, indexed by mask bits H=1,V=2,D=4; `bits & 7`):

| mask | flipX | flipY | angle (° CW, applied after mirrors) |
|---|---|---|---|
| 0 | F | F | 0 |
| 1 H | T | F | 0 |
| 2 V | F | T | 0 |
| 3 H+V | T | T | 0 |
| 4 D | F | T | 90 |
| 5 D+H | F | F | 90 |
| 6 D+V | F | F | 270 |
| 7 D+H+V | T | F | 90 |

### 3.10 Furniture sync (per frame / per rebuild)

`rebuildFurniture` (`OfficeScene.ts:1506-1520`): returns false (keep dirty, retry next frame) while `catalogSize() === 0`. Otherwise `placements = layout.furniture`, `on = set(state.furnitureOn)`, each placement with `entry && on.has(uid)` gets `id = resolveOnState(item, entry)` (`item.onState ?? entry.onState`, only if different from `id`), then `layoutToFurnitureInstances`. Triggered by: layout arrival, `furnitureOn` add/change/remove, `furnitureAssetsLoaded`, loading-phase end, the 50 ms ref-image repaint (4.4). The rebuild runs in `update()` before the idle gate (4.2 step 6), so it needs an awake loop but not an active one; it replaces `furnitureArr` with a new array, which is what makes `syncFurniture` re-run (reference comparison).

`syncFurniture` (`PhaserRenderer.ts:526-573`) runs only when the list reference changed: for each instance *i*: texture = `spriteTextureFor(spriteId)`; if `animationFrameAt(spriteId, 0) !== null` the pooled index joins the animated list `{index, base: spriteId, shown: spriteId}`; `angle = f.angle ?? 0`; `drawW/H = angle===0 ? f.width/height : (f.artWidth ?? f.width)/(f.artHeight ?? f.height)`; origin `(angle===0?0:0.5, same)`; position `(angle===0 ? f.x : f.x + f.width/2, … y)`; `setDisplaySize(drawW, drawH)`; rotation `angle`° CW; depth `f.zY`; flips; alpha `f.opacity ?? 1`; visible. Surplus pooled images are hidden (not destroyed). All of these are set every sync because the objects are pooled.

`syncFurnitureAnimation` every awake frame (`:596-608`): `id = animationFrameAt(base, nowMs)`; if `id` non-null and ≠ `shown`, set `shown=id` and re-texture. `animationFrameAt(type, elapsedMs)` (`shared/…/furnitureCatalog.ts:388-399`): find the animation group containing `type`; `total = Σ durationMs`; `total ≤ 0 → frames[0]`; `t = elapsedMs mod total`; walk frames subtracting `durationMs` until `t < durationMs`; fallback last frame. Frame duration default 200 ms when the catalog omits it (`furnitureCatalog.ts:55`). `nowMs` is the scene clock (`scene.time.now`), identical for all pieces ⇒ pieces of one group are in phase with each other, different from other viewers.

### 3.11 Characters

Per awake frame, for each synced character (`PhaserRenderer.ts:785-944`):

1. `size = sheetFrameSize(ch.skin)`; none ⇒ body invisible, stop (also hides nothing else; bubble/markers keep their previous state — *the bubble stays at its last visibility; see edge cases*).
2. `pose = ch.pose ?? getCharacterPose(ch)`; `cell = poseFrame(getSkinSpec(ch.skin), pose, ch.frame, sheetColumns(ch.skin))` (3.13).
3. **Driving** (`drivers.has(ch.id)`, built this frame from karts): bubble and markers hidden, warp art removed, body replaced by the helmet (3.12) and return. **TS bug, observable:** the helmet path sets the body's origin to (0.5, 0.5) and nothing ever sets it back — steps 7-8 below reset scale, rotation and tint but not the origin. So after a character has driven once, its figure is drawn with its *centre* at `(ch.x, ch.y + sit)`, i.e. `frameH/2` px lower than every other figure, for as long as that GameObject lives (until the character leaves the synced set or the client reloads). Native SHOULD draw the correct origin (0.5, 1) and list this as a known deviation (8.4); a parity capture taken after a race will show the TS offset.
4. `sit = state === 'type' ? 6 : 0`.
5. `overlay = matrixEffect ? warpOverlay(warpStyle(ch.warpStyle).id) : none`.
6. `tex = sheetCellFrame(skin, dir, cell.col, cell.synthSit)`; none ⇒ hide body, remove warp art, stop.
7. `depth = ch.y + 8 + 0.5`; origin (0.5, 1); position `(ch.x, ch.y + sit)`; alpha `matrixEffect ? warpBodyAlpha : 1`.
8. If `matrixEffect` and `warpBodyTransform` is non-null (implode/fold): scale `(sx,sy)`, rotation `angle·π/180`, position `(ch.x, ch.y + sit − frameH·(1 − sy)/2)` (anchors the squeeze at the body's middle), tint `(v,v,v)` with `v = round(255·(1 − darken))` when `darken > 0` else no tint. Otherwise scale 1, rotation 0, no tint. Tint mode is multiply.
9. Visible; `drawWarpOverlay` (3.15); `drawMarkers`.
10. `matrixEffect` set ⇒ bubble hidden, stop. Else bubble (3.14).

Characters absent from the synced set are destroyed with their bubble, markers and warp art.

Client-side character state (`OfficeScene.ts:2603-2660`), per awake frame with `delta` ms:
- `k = 1 − exp(−18·min(delta/1000, 0.1))`; `ch.x += (tx − ch.x)·k`; same for y. Initial `x,y = tx,ty` on add.
- `matrixEffectTimer += dt` while `matrixEffect` set.
- Animation clock: `pose = ch.pose ?? 'idle'`; if `animPose ≠ pose` → `animPose = pose; frame = 0; animTimer = 0`; else `durMs = poseFrameMs(pose,'character')`; if `durMs > 0`: `animTimer += delta`; while `animTimer ≥ durMs`: `animTimer −= durMs; frame = (frame + 1) % posePlaybackLength(spec, pose, sheetColumns(skin))`. (Frame is reset to 0 on the same frame the pose changes, not advanced.)
- Character cadences (`shared/…/poseCadence.ts:40-50`): `walk 75, typing 300, reading 300, coffee 500, drink 500, sit 300` ms; `idle` absent ⇒ 0 ⇒ static. (Pets, advanced by the server: `walk 120, idle 400, sit = PET_TAIL_WAG_DURATION_SEC·1000, drink 400, feed 400, talk 400, scuffle 90`.)

Speech bubble (`PhaserRenderer.ts:926-943`): only if `bubbleType` is `'permission'` or `'waiting'` (other truthy value ⇒ treated as waiting sprite); sprite = `BUBBLE_PERMISSION_SPRITE` / `BUBBLE_WAITING_SPRITE` (11×13 from `shared/src/office/sprites/bubble-*.json`: palette `_`=transparent, `B #555566`, `F #EEEEFF`, `A #CCA700` (permission) / `G #44BB66` (waiting)); origin (0.5,1); depth 1 000 000; position `(round(ch.x), round(ch.y + bsit − vOff))` with `bsit = state==='type' ? 10 : 0`, `vOff = 24·frameH/32`; alpha 1, except `waiting` with `bubbleTimer < 0.5` ⇒ `bubbleTimer/0.5`. Note the bubble does **not** use the 6 px sit offset of the body (it uses 10). `bubbleTimer` is the **synced** value and is not advanced locally, so the waiting-bubble fade steps at the patch rate (≤20 Hz) rather than per frame — native MUST NOT smooth it (or document the deviation). While any character has a `bubbleType` the loop stays awake (4.3).

Teleports are not snapped: a warp (right-click warp, portal arrival inside the zone, spawn at a stored spot) moves `tx,ty` in one patch, and the interpolation above eases the drawn body from the old position to the new one exactly like a walk (≈ 99 % of the way in 0.26 s at 60 fps). Because the server moves the body between the `despawn` and `spawn` phases, that slide happens during the materialise phase, under the overlay and at the reduced spawn alpha. MUST be reproduced (it is what the TS shows); no special case for distance.

Markers (`:951-1000`): none when `matrixEffect`. List in order: `☕` (size 7.5, sip) if `pose==='coffee'`; `💧` (7.5, sip) if `pose==='drink'`; `💤 afk` (size 6, colour `#ffd98a`) if `afk`. Hidden entirely if none. Texture per `(text,size,crossed,color,res)` with `res = clamp(ceil(zoom), 1, 16)`. Row: `rowW = 1.5·(n−1) + Σ tex.w`; `above = sit − 34·frameH/32`; each marker origin (0.5,1), display size `(t.w, t.h)` (world px = raster px / res), x = `ch.x − rowW/2 + (running x) + t.w/2`, running x advances `t.w + 1.5`; y = `ch.y + above`, minus `lift·spec.size` for sip entries, rotation `rot` for sip entries; depth 1 000 001. Sip loop (`:157-174`): `p = (now mod 2200)/2200`, `ease(t)=t²(3−2t)`, TILT=−0.28 rad, LIFT=0.066:
```
p < 0.30 : t=ease(p/0.30);         rot = TILT·t;       lift = LIFT·t
p < 0.55 : t=ease((p−0.30)/0.25);  rot = TILT·(1−t);   lift = LIFT·(1+t)
else     : t=ease((p−0.55)/0.45);  rot = 0;            lift = LIFT·2·(1−t)
```
`now` = scene clock ms. Marker raster (`render/markerIcons.ts:51-113`): em-box = `size·res` px; font `"<px>px 'FS Pixel Sans','Apple Color Emoji','Segoe UI Emoji','Noto Color Emoji',monospace"`; texture `w = ceil(measuredWidth) + 2·pad`, `h = ceil(px) + 2·pad`, `pad = ceil(px·0.16)`; text centred (`textAlign center`, `textBaseline middle`) drawn **twice** with a black shadow `shadowBlur = max(1, px·0.2)`, fill `spec.color ?? '#efeeea'`; filter LINEAR (the one linear-filtered sprite besides TV).

### 3.12 Karts, helmet, skid marks, slicks

Per frame (`PhaserRenderer.ts:642-706`): for each synced kart: `x = kart.x ?? tx`, `y = kart.y ?? ty` (interpolated), `heading = drawHeading ?? heading`. `drivers[driverId] = {x,y,heading}` when `driverId ≠ 0`. `art = vehicleArt(kart.art ?? 0)` (index into `VEHICLE_ART`, unknown ⇒ index 0 = `car-red`; all 40×32 frames: `car-red,blue,yellow,green,orange,violet,cyan,pink`, `shared/…/kartArt.ts:48-57`). Sheet is a 40×64 PNG: row 0 = back half, row 1 = front half, col 0. Back image: origin (0.5,0.5), rotation = heading (art points EAST), position `(x,y)`, depth `y + 8 + 0.5`; hidden (and front hidden) if the sheet is missing. Front image likewise at depth `+1`, hidden if row 1 missing. `sliding` ⇒ drop a skid mark (only if the back sheet resolved — a hidden kart lays no marks). Karts not seen this frame are destroyed with their front half. Marks fade every frame. Both halves are drawn at the authored frame size (40×32, scale 1, no `setDisplaySize`) from cells packed into the runtime atlas (`sheetRowFrame`), NEAREST. On add a kart starts at `x,y = tx,ty`, `drawHeading = heading` (`OfficeScene.ts:1146-1180`), so a new kart never slides in.

Skid marks (`:716-735, 775-783`): throttled by `now − lastSkidAt ≥ 55 ms` (global, not per kart); slot `skidNext` of 96 reused ring-wise; 9×3 px solid, rotation = heading, tint `0x0a0908`, alpha 0.4, depth −99999.5; per frame `age = (now − born)/2600`, `age ≥ 1 ⇒ hidden`, else alpha `0.4·(1−age)`.

Slicks (`:747-772`): for each packed cell `col = cell % cols`, `row = (cell − col)/cols`, centre `(col·16+8, row·16+8)`, 16×11.52, tint `0x14100c`, alpha 0.72, depth −99999.6; removed when the cell leaves the list. `cols = max(1, layout.cols)`.

Kart interpolation (`OfficeScene.ts:4238-4252`, `render/kartMotion.ts:51-60`): `want = carriedPoint(tx,ty,vx,vy, now − snapAt)` with age clamped to `[0,50] ms` (÷1000, `want = t + v·age`); `k = 1 − exp(−30·min(delta/1000, 0.1))`; `x += (want.x − x)·k`; heading eased the short way: `d = heading − from`, wrapped into `(−π, π]` by ±2π loops, `drawHeading = from + d·k`. `now` and `snapAt` MUST be the same monotonic clock (ms).

Helmet (`PhaserRenderer.ts:845-877`, `render/helmetArt.ts`): the character's sprite is replaced by a generated `HELMET×HELMET = 14×14` sprite; origin (0.5,0.5); display size 14×14; rotation = kart heading; position `(kart.x − cos(h)·4, kart.y − sin(h)·4)`; depth `kart.y + 8 + 0.5 + 0.5`; hidden if no texture. Style: `helmetStyle(ch.helmet)` from `shared/src/office/race/helmets.ts` (12 shells × 5 patterns, id `<shell>-<pattern>`; empty/unknown ⇒ **derived** colours). Derived colours (`helmetArt.ts:39-64`): pixels = `sheetTemplate(skin).down[0]` (down row, column 0) as `#rrggbb[aa]`/`''`; `top` = first row with any opaque pixel; `shell = mostCommonColour(row top+1) || '#c51a1b'`; `trim = mostCommonColour(row top + round(height·0.28)) || '#f1efec'`, and `trim == shell ⇒ '#f1efec'`; rows clamped; result cached per skin forever. Paint (`:76-103`) for `size=14`: `c=(size−1)/2`, `r=size/2−0.5`; for each pixel `d=hypot(x−c,y−c)`; skip if `d>r`; colour = shell; pattern: `stripe |dy|≤size·0.11`, `twin ||dy|−size·0.22|≤size·0.08`, `halves dx<0`, `spots` = two discs of radius `size·0.13` at `(−r·0.35, ±r·0.4)`; each pattern pixel = trim; **visor** `dx > r·0.18 && d < r·0.88` = `#141312`; **rim** `d > r − 1` = `#0a0908`. This is a pure function ⇒ golden-testable (section 8).

### 3.13 Pose → column (shared, port exactly)

`shared/src/office/sprites/poseFrames.ts`, `characterSpec.ts`.
- `CharacterSpec = { frame:{w,h}, tracks:[{name, frames, play:'loop'|'pingpong'}] }`. A track claims the next `frames` columns in spec order (`slots`).
- Defaults: `DEFAULT_CHARACTER_SPEC` frame 16×32, tracks `walk 3 pingpong, typing 2 loop, reading 2 loop, coffee 2 loop`; `PET_SPRITE_SPEC` frame 16×16, tracks `walk 3 pingpong, sit 2 loop, idle 1 loop, talk 2 loop`. Lookups: `getSkinSpec(skin)` ⇒ skin's spec or default; `getPetSpec(kind, variant)` ⇒ `loaded[kind][variant % (len||1)].spec ?? PET_SPRITE_SPEC` — note the **modulo applies to the spec lookup but not to the sheet id** (`${kind}_${variant}`), so a variant ≥ the loaded count resolves a spec but no sheet and the pet is hidden.
- `resolveCharacterSpec` clamps frame dims to `1..64`, tracks `frames 1..64`, name non-empty, `play = 'pingpong'` only if exactly so; no valid tracks ⇒ default tracks.
- `standColumn = walk ? walk.start + min(1, walk.count − 1) : 1`.
- `sequence(slot, available)`: columns `slot.start + i` for `i<count` that are `< available`; empty ⇒ null; `pingpong` with >2 columns appends columns `[len−2 … 1]` reversed (0,1,2 ⇒ 0,1,2,1).
- `poseFrame(spec,pose,frame,available)`: `wrap(cols) = cols[((frame % len) + len) % len]`.
  1. own track ⇒ `{col: wrap(own), synthSit:false}`;
  2. `pose === 'sit'` (no own track) ⇒ `{col: min(stand, max(0, available−1)), synthSit: true}` — **before** the borrow chain;
  3. for each name in `poseChain(pose).slice(1)`: first present track ⇒ `{col: wrap, synthSit:false}`;
  4. else `{col: min(stand, max(0, available−1)), synthSit:false}`.
- `poseChain(pose)`: follow `POSE_FALLBACK = { drink: 'coffee', feed: 'drink' }` with a visited set, then append `'idle'` unless already seen.
- `posePlaybackLength`: own sequence length; `sit` ⇒ 1; borrowed length; else 1 — must agree with `poseFrame` (otherwise the animation plays wrong pictures).
- `petPose(pet)` (`shared/…/engine/pets.ts:728-757`): `wander→walk, sit→sit, drink→drink, feed→feed, talk→talk, scuffle→idle, win→talk, lose→sit, default→idle`. (`spawn`, `idle`, `despawn` ⇒ `idle`.)
- `getCharacterPose` is **not** used when the server sent a pose; it is only a fallback for an empty value (`?? `), and synced `pose` defaults to `'idle'`, so in practice the renderer uses the synced string.

### 3.14 Pets, scuffle, badge

Pet (`PhaserRenderer.ts:1197-1250`): `sheetId = "<kind>_<variant>"` with `kind ∈ {dog,cat,bird}`; `cell = poseFrame(getPetSpec(kind,variant), petPose(pet), pet.frame, sheetColumns(sheetId))` (`pet.frame` is the **server's** counter — pets are not client-animated); `tex = sheetCellFrame(sheetId, pet.dir, cell.col, cell.synthSit)`; none ⇒ hidden; origin (0.5,1); position `(x, y − restLift)`; depth `y + 8 + 0.5`; alpha: `effect==='spawn'` ⇒ `min(1, effectTimer/0.3)`; `effect==='despawn' || state==='despawn'` ⇒ `max(0, 1 − effectTimer/0.3)`; else 1. `pet.effectTimer` is the synced value (not locally advanced), so the 0.3 s fade steps at the patch rate (~6 steps); a pet's fade does not by itself keep the loop awake (only its movement does, 4.3) — patches wake it. If the pet's cell does not resolve (sheet missing) the pet image is hidden and `drawPetBadge` is **skipped** for that frame, so a badge shown earlier stays where it was (edge case 22). Interpolation for pets: same `k` as characters (`OfficeScene.ts:2662-2665`); `pet.x,y` initial = `tx,ty`.

Scuffle cloud (`:1121-1171`): early-out when no pet is `scuffle` and no cloud exists. Frame `floor(now / frameMs) % 4` with `frameMs = poseFrameMs('scuffle','pet') || 100` = 90 ms (4 = `SCUFFLE_SHEET.frames`). For each pet in `scuffle` with partner id ≠ 0: partner must exist, be in `scuffle`, and name this pet back; pair key `"<lowId>:<highId>"` (once per pair); cloud texture = cell `(DOWN, frame)` of sheet `fx:scuffle` (128×32, frame 32×32); **if the sheet is missing nothing is hidden and nothing drawn** (both animals stay visible, drawn as `idle`). Cloud: origin (0.5,1), position `((a.x+b.x)/2, (a.y+b.y)/2 + 8)`, depth `max(a.y,b.y) + 8 + 0.5 + 0.1`. Both pets hidden (and their badges hidden) while in the cloud. Clouds whose pair is no longer live are destroyed. A half-arrived pair (one side not yet updated) draws no cloud and keeps both pets visible.

Pet badge (`:1180-1195`): `WIN` ⇒ `🏆`, `LOSE` ⇒ `💫`, size 6.5, same marker rasteriser at `clamp(ceil(zoom),1,16)`; origin (0.5,1); position `(pet.x, pet.y − restLift − 18)`; depth 1 000 001; hidden otherwise. Destroyed with the pet.

### 3.15 Warp effects

`shared/src/office/effects.ts`, `render/warpFx.ts`, `shared/…/engine/matrixEffect.ts`.

`WARP_STYLES` (id, duration s, sheet): `matrix 0.7 matrix-rain`, `beam 0.8 beam`, `phoenix 1.0 phoenix`, `implode 0.65 implode`, `smoke 0.55 smoke`, `fold 0.45 fold`. `warpStyle(id)` ⇒ matching entry else **matrix** (never "no effect").
Sheets (`/art/effect/<id>`; `frameW×frameH`, frames): `scuffle 32×32 ×4 (128×32)`, `matrix-rain 32×128 ×1`, `beam 32×128 ×1`, `phoenix 24×32 ×6 (144×32)`, `implode 16×16 ×4 (64×16)`, `fold 32×16 ×4 (128×16)`, `smoke 24×24 ×5 (120×24)`; PNG sizes confirmed from `assets/effects/*.png`.

`warpProgress(ch) = clamp(ch.matrixEffectTimer / style.durationSec, 0, 1)` where `ch.matrixEffectTimer` is the **client-advanced** timer (3.5/3.11).

Body:
- `warpBodyAlpha`: `warpStyle ∈ {implode, fold}` ⇒ 1; else `spawn` ⇒ `min(1, p·1.35)`; `despawn` ⇒ `max(0, 1 − p·1.15)`. Note it tests the *raw* `ch.warpStyle` string (an unknown style is therefore faded as matrix, which is also what `warpStyle()` resolves it to).
- `warpBodyTransform`: only raw `ch.warpStyle === 'implode' | 'fold'`. `pull = spawn ? 1−p : p`. `fold`: `scaleX = 1 + 0.18·pull`, `scaleY = max(0.01, 1 − pull^0.85)`, angle 0, darken 0. `implode`: `scaleX = max(0.01, 1 − pull^1.2)`, `scaleY = max(0.01, 1 − pull^2.8)`, `angle = pull²·90` (°, positive = clockwise), `darken = min(1, pull^1.4)`.
- Overlay alpha (`warpOverlayAlpha`): `matrix` only: `t = floor(matrixEffectTimer·30)`, `hash = (ch.id·7 + t·31) & 0xff`, `alpha = hash < 205 ? 1 : 0.72`; other styles 1.

Overlay selection (`warpOverlay`): sheet null ⇒ none; style in `TILE_BANDS` (`matrix: 28`, `beam: 40`) ⇒ **tile** (only if the sweep sheet bitmap exists, else none, warn once per style); else **frames** if the sheet bitmap exists (else none) with anchor: `phoenix feet`, `smoke feet`, `implode centre`, `fold centre` (default feet).

Drawing (`drawWarpOverlay`, `:1015-1076`), `w,h` = frame size of the figure's sheet:
- *tile*: a tiling image of size `w×h`, origin (0.5,1), position `(ch.x, ch.y + sit)`, depth `charDepth + 0.01`, `tilePositionX = |ch.id·11| mod w`, `tilePositionY = bandPx − p·(h + bandPx)`, alpha as above. Texture `fx_<sheetId>` = the **whole sheet** (32×128), repeating on both axes, NEAREST. Texel at sprite-local pixel `(px,py)` = `tex[(px + tilePosX) mod 32, (py + tilePosY) mod 128]`. The 100 px empty gap beyond the band is taller than any legal figure (64), so only one band is ever visible.
- *frames*: image of cell `(DOWN, min(frames−1, floor(p·frames)))` of sheet `fx:<id>`; depth `charDepth + 0.01`; `centre` anchor ⇒ origin (0.5,0.5), scale 1 (authored size), position `(ch.x, ch.y + sit − h/2)`; `feet` anchor ⇒ origin (0.5,1), position `(ch.x, ch.y + sit)`, uniform scale `h / sheet.frameH` (scaled by HEIGHT, never stretched).
- Switching between tile and frames for one character destroys the other; `none` (no effect, or effect ended) destroys both. Overlay objects live exactly as long as the effect.
- Bubble and markers hidden for the whole effect; the body is still drawn (alpha/transform) even if the overlay art is missing.

### 3.16 TV screens

(`render/tvScreens.ts`, `OfficeScene.ts:1217-1245` for the target rects, `shared/src/office/tvScreen.ts`.)

Inputs: targets (from the map) and `showing: Map<"col,row", {src,frameW,frameH,delays}>`.

Target rect (`OfficeScene.ts:1217-1245`): for each placement whose `effectiveAction(f, entry).kind === 'tvScreen'` **and `!f.angle`** (turned TVs show nothing): `art = getCatalogEntry(f.id)`; `artW/H = art.width/height ?? entry.width/height`; `rect = action.screen`; if `flippedHorizontally`: `rect.x = artW − rect.x − rect.w`; if `flippedVertically`: `rect.y = artH − rect.y − rect.h`; `(x,y) = (col·16,row·16)`; world rect = `tvScreenWorldRect({x,y}, entry.width, entry.height, artW, artH, rect)` = (`!rect` or art size ≤0 ⇒ the whole drawn box) else `x + rect.x·sx, y + rect.y·sy, rect.w·sx, rect.h·sy` with `sx = drawW/artW`; `depth` = matching furniture instance's `zY` (`inst.x==x && inst.y==y && inst.spriteId==f.id`) else `y + entry.height`; key `"col,row"`. `parseTvScreenRect` accepts `"x,y,w,h"` string or `{x,y,w,h}` object with integers `0..4096`, `w,h ≥ 1`; anything else ⇒ undefined (whole piece).

Layer (`reconcile`, called whenever targets/showing change): for each target with a `showing` entry: want its `src`; if no loaded picture for `src` start `load(show)` (once per src in flight) and skip; else draw. Shown entries whose television no longer has a loaded picture are destroyed; pictures whose `src` is no longer wanted by any entry have their texture removed.

Load: `createImageBitmap(await serverFetch(src).blob())`; if the `src` is no longer referenced by any `showing` entry or already loaded, discard; otherwise a texture of the full bitmap, `cols = max(1, floor(texW/frameW))`, `rows = max(1, floor(texH/frameH))`, `frames = max(1, min(delays.length, cols·rows))`; frame *i* rect = `tvFrameRect(i, frameW, frameH, cols)` = `((i % cols)·frameW, floor(i/cols)·frameH)`; filter **LINEAR**. Errors are logged only (`[tv] could not load a picture`) and leave the television blank; no retry until the next reconcile.

Draw: backing = 1×1 white image tinted `0x050505`, origin (0,0), positioned at the glass `(x,y)`, display size `w×h`, depth `target.depth + 0.004`. Picture image: origin (0.5,0.5), position glass centre, display size `frameW·s × frameH·s` with `s = min(glass.w/frameW, glass.h/frameH)` (contain, letterboxed in the black), depth `+0.005`. Re-created when a television's `src` changes. The picture is **never mirrored or flipped** (only the glass rect is mirrored for a flipped piece, so text in the picture stays readable), is not turned, and is drawn at alpha 1 whatever the piece's `opacity`. A finished load calls `onReady` ⇒ `wake()` (the loop may be asleep) after `reconcile()`; this is a wake source (4.3). When a television's `src` changes, the old picture and its black backing are destroyed at once and the glass shows the furniture art until the new picture has loaded.

Animation (`update(nowMs)` each awake frame): per shown entry with `delays.length ≥ 2` and `total > 0`: `t = (nowMs − startedAt) mod total`; `f = 0; while f < len−1 && t ≥ delays[f]: t −= delays[f++]`; re-frame only on change. `delays = show.delays.slice(0, pic.frames)`, `total = Σ`. `startedAt = scene clock at first draw`. `animating()` ⇒ any entry with `delays.length > 1` (keeps the loop awake).

### 3.17 Loading-phase network contract

See 4.1 for ordering. Concretely: furniture atlas (3 requests: sets.json (shared), manifest, PNG); effect sheets: 7 requests `/art/effect/<id>`; vehicle sheets: 8 requests `/art/vehicle/<id>`; tilesets: only names in `layout.floorSets ∪ layout.wallSets` not yet loaded, from `sets.json` entries (unknown names warn: `this build has no tileset named …`); ref images: unique `ref.img` of every `ids` entry (each placement id and its ON variant, each decal id) that has a ref and whose image is not already known; all in parallel (`Promise.all`).

### 3.18 Client clocks (RENDER-51)

Phaser 4.2.1 hands `update(time, delta)` two different numbers, and the client uses both (`node_modules/.pnpm/phaser@4.2.1/node_modules/phaser/src/core/TimeStep.js:570-620, 700-735, 781-820`; `time/Clock.js:368-370`):

- **`time`** = `performance.now()` sampled at the frame (`TimeStep.tick`); `scene.time.now` is set to the same value each frame. It is a raw wall clock and keeps running while the loop sleeps. Used for: furniture animation phase (`animationFrameAt(base, time.now)`), scuffle cloud frame (`floor(time.now/90) % 4`), sip loop (`time.now mod 2200`), TV frame phase (`time.now − startedAt`), skid-mark interval and fade, kart carry age (`time − snapAt`, with `snapAt = performance.now()` at the patch). Phases are absolute in this clock, so after a sleep they resume at whatever phase wall time says.
- **`delta`** = Phaser's **smoothed** delta (`smoothStep: true`, defaults `deltaHistory = 10`, `min fps = 5`, `target fps = 60`, `panicMax = 120`): `raw = max(0, time − lastTime)`; if `coolDown > 0` or the window is not focused, `raw = min(raw, 1000/60)` and `coolDown−−`; if `raw > 200` (`1000/minFps`), `raw = min(history[idx], 200)`; `history[idx] = raw`, `idx = (idx+1) % 10`; `delta = mean(history)`. `resetDelta` (on game focus/resume and at start) caps every history slot at `1000/60` and sets `coolDown = 120`. `loop.wake()` (non-seamless) does not reset `lastTime`, so the first frame after a sleep has a huge `raw` that the >200 ms rule replaces with an old history value: **accumulators do not jump after a sleep**. Used for: the character animation timer (`animTimer += delta`), the warp timer (`matrixEffectTimer += delta/1000`), interpolation `k` (`min(delta/1000, 0.1)`), kart catch-up `k`, the drive-zoom ease.

Consequences native MUST keep: a typing agent's frame counter and a running warp advance by smoothed game time, not wall time (so they pause while the loop sleeps and run at ≤ 1000/60 ms per frame while the window is unfocused); everything with a phase follows wall time. Native SHOULD port the smoother verbatim (it is ten lines) so that the traces in 8.2 can be compared tick by tick; the focus input is the native window's focus state.

---

## 4. State machines and ordering rules

### 4.1 Loading phase (`OfficeScene.runLoadingPhase`, `:744-835`)

```
create():  catalogArrived / layoutArrived / skinsArrived = pending promises
           ──► runLoadingPhase() (overlay "Loading the world…", 5 steps)
runLoadingPhase:
  start in parallel:  furniture atlas fetch,  effect sheets,  vehicle sheets
  await race( [ catalog msg && layout msg && characterSpritesLoaded applied ],  15 s deadline )
  await atlas → registerAtlas(bitmap, manifest.frames) if non-null
  await effects; await vehicles
  loadSheetsFor(layout): fetch named tilesets not yet loaded → register
  if deadline hit: warn, skip prefetch
  else: ids = every furniture id + resolveOnState(id) when different + every decal id
        prefetchRefImages(ids)
  finally (also on exception):
        view.buildStatic();  furnitureDirty = true;  overlay.finish();  loading = null;  wake()
```
Rules:
- `update()` returns immediately while `loading !== null` (no draw, no sync) (`OfficeScene.ts:2569-2574`). The overlay covers the canvas anyway.
- `catalogArrived` resolves on `furnitureAssetsLoaded`; `layoutArrived` on the first `onLayout`; `skinsArrived` after the `characterSpritesLoaded` assets have **finished fetching** (the asset bridge is async because sheets are fetched).
- During loading, `furnitureAssetsLoaded` does **not** trigger `buildStatic` (it draws once at the end); after loading it does when the layout has decals.
- On a later `onLayout` (pushed map) with `loading === null`: `loadSheetsFor(layout).then(added ⇒ buildStatic())` **and** an immediate `buildStatic()`; then `fitCamera`.
- A failed sheet/atlas/image fetch never aborts the phase; the world is shown with what arrived, and the live paths (4.4) fill in the rest.
- The `ids` set includes the ON variant of each furniture id because the map names only the off state and a monitor lighting must not wait for a fetch.
- **The 15 s deadline bounds only the three websocket waits.** Every HTTP await after it — the atlas, the effect and vehicle sheets, `loadSheetsFor`, `prefetchRefImages` — has no timeout of its own (`serverFetch` passes no `AbortSignal`), so one stalled request keeps the overlay up indefinitely. The deadline timer starts in `create()`, i.e. it also covers connecting and joining (on desktop that includes the bearer check), not only the messages after the join. Native MUST keep the 15 s rule for the messages and SHOULD put a timeout on each loading-phase fetch (a deviation that only changes the stuck case; record in 8.4).
- **Only character sheets are awaited.** `skinsArrived` covers `characterSpritesLoaded` alone; `petSpritesLoaded` and `playerAvatar` sheets are fetched by the asset bridge without the phase waiting for them, so the first frame may lack pet art and other players' own avatars (those pawns are simply not drawn until their sheet registers — they are drawn per frame, so they appear on the next active frame after it lands).
- **`buildStatic` may run DURING the loading phase.** The ref-image repaint listener (`onRefImageLoaded`, 4.4) has no `loading` guard, and `prefetchRefImages` fires it once per image that lands (success or failure), so every 50 ms burst of arrivals rebuilds the statics behind the overlay; the final `buildStatic` in `finally` then rebuilds once more. Nothing of this is visible (the overlay covers the canvas and `update()` returns early, though Phaser still renders the display list each frame). What is guaranteed is only that the **last** build happens after everything the phase waited for. Native SHOULD build once at the end (equivalent output) and the oracle (8.2 #6) must not assert a build count.
- If the layout never arrives within the deadline, `this.os.getLayout()` is still the engine's default 20×11 layout and that is what is built (RENDER-55); the real map replaces it when `layoutLoaded` arrives later through the live path.

### 4.2 Per-frame update order (awake frame; `OfficeScene.update` then `PhaserRenderer.update`)

1. return if no room, return if loading.
2. `interpolateKarts` (k=1−exp(−30·min(dt,0.1)), carry by synced velocity).
3. driving-state change ⇒ re-apply camera bounds.
4. `updateDriveCamera(dt)` (drive speed, `driveZoom` ease, `applyZoom`).
5. follow camera `centerOn(drivePose ?? playerPosition)` unless detached (re-attach test inside).
6. furniture rebuild (if dirty and catalog present) → `tvLayer.set(...)` when furniture rebuilt or `tvDirty`.
7. race overlay/DOM hint updates (not specified here).
8. `busy = sceneBusy(now) || furnitureRebuilt || tvChanged`; idle counter (RENDER-46). If idle past grace ⇒ **return before any entity sync** (static picture left on screen).
9. character/pet interpolation, warp timers, character animation clocks (3.11).
10. `view.update()`: `cullStatics` → `syncFurniture` (if list changed) → `syncFurnitureAnimation` → `syncKarts` (+ fade skid marks) → `syncSlicks` → `syncCharacters` → `syncPets`.
11. `tvLayer.update(now)`.
12. DOM overlays (tooltip, name labels, chat bubbles) at ≥50 ms spacing or once on `justStopped`.
Then Phaser sorts by depth and draws.

`cullStatics` uses `cam.worldView` as computed by the *previous* preRender (at most one frame stale), hence the 1-tile pad.

### 4.3 What wakes and what sleeps the loop (RENDER-46)

`sceneBusy(now)` is true when any of: portal picker open; any animated furniture; any animating TV; hover tooltip visible; an active chat-bubble `until > now`; any character with `|x−tx|>0.4 || |y−ty|>0.4`, or `matrixEffect`, or `bubbleType`, or `poseFrameMs(pose,'character') > 0`; any pet with `|x−tx|>0.4 || |y−ty|>0.4`; race phase ≠ 0 (wire index); any kart with `|x−tx|>0.4 || |y−ty|>0.4` or `|drawHeading − heading| > 0.02`. (`OfficeScene.ts:2748-2777`.) Not busy: statics only.

State: `idleFrames` increments per update while not busy, resets to 0 when busy; `idleFrames > 6` ⇒ skip entity work and return (the last frame stays); `idleFrames ≥ 120` ⇒ `sleepLoop()` (`game.loop.sleep()`: no more rAF). **A character with a pose cadence > 0 (walk/typing/reading/coffee/drink/sit) keeps the loop awake even when standing still** — i.e. any seated typing agent forces continuous frames. This is the single largest reason Electron burns CPU in a populated zone; a native client keeps *behavioural* parity (the typing animation still plays) but SHOULD redraw only when a frame boundary actually changes the picture (see section 7, native budgets).

Wake sources (`wake(userInput)`, `setupIdleWaking`, `:2779-2830`): any `pointermove` over the canvas, `pointerdown`, `wheel`, `keydown`, `resize`, `focus`, `visibilitychange` to visible; Colyseus `onStateChange` (any patch); every `'m'` message; TV add/change/remove; a TV picture finishing its load (`TvScreenLayer.onReady`); loading end; user input also resets `idleFrames`. `visibilitychange` to hidden ⇒ `sleepLoop()` immediately (and race sound silenced). Phaser additionally pauses its own loop on the document's HIDDEN event and resumes it on VISIBLE (`Game.onHidden/onVisible`, which call `resetDelta`, 3.18).

**Not** a wake source, although it changes the picture: the 50 ms ref-image repaint (`onRefImageLoaded` ⇒ `buildStatic()` + `furnitureDirty`, `OfficeScene.ts:589-597`) does not call `wake()`. If the loop is already asleep (≥120 idle frames) the rebuilt statics and the re-textured furniture are not shown until some other wake source fires; if it is merely idle (7..119 frames) Phaser still renders each rAF, so new statics appear, and the furniture re-sync happens because `furnitureRebuilt` counts as busy. Native SHOULD wake on that repaint (deviation that only removes a stale-picture case; 8.4). A sheet registration for a character/pet/avatar does not wake the loop either; it is always accompanied by an `'m'` message, which does.

### 4.4 Rebuild triggers

| Event | Effect |
|---|---|
| `layoutLoaded` (v3) | `rebuildFromLayout` ⇒ `onLayout`: furnitureDirty; (post-load) load missing tilesets then `buildStatic` + immediate `buildStatic`; `fitCamera` (zoom/centre only on the first one, bounds always). |
| `furnitureAssetsLoaded` | `buildDynamicCatalog` (also replaces the ref table: `refs.clear()` then fill); resolve catalog promise; furnitureDirty; post-load and layout has decals ⇒ `buildStatic`. |
| `furnitureOn` add/change/remove | furnitureDirty. |
| late ref image arrives (`loadRefImage` success **or** failure) | `refImageListener` ⇒ one timer of 50 ms (coalescing; a second call within it is dropped) ⇒ `buildStatic()` + furnitureDirty. |
| `characterSpritesLoaded` / `playerAvatar` / `petSpritesLoaded` | sheets re-registered (`registerSheet` replaces and drops cached frames). |
| `playerAvatarGone` | `forgetSheet(id)`; pawn using it stops being drawn. |
| TV add/change/remove | `tvDirty`, wake. |
| window resize | camera bounds re-applied immediately; zoom re-clamped to the new `minZoom()` on the next awake frame by `applyZoom` (3.2); position untouched except by the clamp. |
| pushed map names a tileset not yet loaded | `loadSheetsFor` fetches the missing names as **one batch**: `loadTiledSheets` awaits all bitmaps with `Promise.all`, so if any one fetch fails the whole call returns `[]` — no sheet of that batch is registered, no grid is set, the names stay out of `loadedSheets` and are retried by the next `loadSheetsFor` (next layout). A name absent from `sets.json` warns `this build has no tileset named <names> — those cells stay blank` and is skipped (its ground cells then draw the `#FF00FF` error tile once any sheet exists, its walls draw nothing). |
| zone travel, reconnect | full client reload (`reloadApp`): every row of this table starts over (RENDER-52). |

Ref-image retry (`sprites.ts:566-600`): `attempts[img]++` per fetch; at ≥3 no more attempts (`null` returned); a failed fetch deletes the "in flight" marker (not left as null) so a later draw can retry; each failure also pokes the repaint listener so the retry actually happens. In flight is `refTextures.get(img) === null`; done is a key.

### 4.5 Art lifetimes

"Session" below means one page load, and a page load is one zone visit: zone travel and reconnect reload the client (`goToZone` → `reloadApp`, `OfficeScene.ts:5239-5260`), so all of this, plus the camera (zoom back to 1.5), starts empty again (RENDER-52).
- **Tileset sheets: registered once, never replaced.** `registerSheetTexture` returns early when a texture for that name exists (`sprites.ts:444-445`) and `loadSheetsFor` never re-requests a loaded name, so a tileset re-baked on the server while a viewer is in the zone is not picked up until reload (`setSheetGrids` merges, so the grid could change while the texture does not — it cannot happen today because the fetch is skipped).
- **Furniture atlas: fetched once, in the loading phase only.** A catalog reload after that (tileset saved in Tiled, `furnitureAssetsLoaded` again) does not refetch it; ids the old manifest lacks go through ref images, and **an id the old manifest has keeps drawing the old art** (the stale-size check needs pixels the client does not receive).
- **Ref images: cached per image PATH for the session.** `furnitureAssetsLoaded` replaces the id → `{img,rect}` table (`refs.clear()`), but `refTextures`/`refAttempts` are keyed by path and never cleared, so new paths are fetched and a changed file at an already-fetched path keeps its old pixels; an id moved to another rect of the same image draws the new rect from the old pixels.
- Effect/vehicle sheets: fetched once in the loading phase, never refetched.
- Character/pet/avatar sheets: replaced on re-register (`registerSheet` drops that sheet's cached cell frames); the old cells' atlas space is not reclaimed (bounded by edits per session).
- Per-character overlay objects (tile/frames): created when the effect starts, destroyed when it ends / character leaves / character becomes hidden for lack of art.
- TV picture textures: removed as soon as no television wants that `src`.
- Marker textures: cached per `(text,size,crossed,color,res)`; **never removed** (bounded by the finite set of glyphs × zoom buckets ≤ 16).
- Atlas frames: never evicted (RENDER-14).

---

## 5. Persistent data

The renderer persists nothing itself.
- **No render-state keys** in `localStorage`/`sessionStorage`. (`pa-last-zone`, `pa-viewer-char`, `pa-viewer-name`, `pa-arrive` belong to the connection/settings specs.) Zoom is deliberately **not** persisted ("nothing persists it, so this is what every start and reload begins at", `OfficeScene.ts:218-221`).
- **HTTP cache semantics the native client MAY (and should) honour with an on-disk cache** to avoid refetching on every start:
  - `/art/<kind>/<id>?v=<hash>`: immutable for that URL; key = full URL including `v`.
  - `/art/effect/*`, `/art/vehicle/*`: no `v`, ETag validation; vehicle bytes change when the file on disk changes (server stats it), so **always revalidate** (`If-None-Match`).
  - `/assets/tiled/**`: server sends `max-age=0` + ETag/Last-Modified, the client uses the browser default cache mode ⇒ **always revalidate, expect 304** (`tiledSheets.ts:119-137`). Using "never revalidate" silently misaligned every tile once (when wall spacing was introduced).
  - `/tv/<zone>/<screen>/<hash>`: immutable by hash.
  - Cache key MUST include the server origin and MUST be per account where the bearer differs, because a private zone's art is behind the session gate.
- Bundled assets for reference/fixtures only (never to be shipped in place of fetching): `assets/effects/*.png`, `assets/vehicles/*.png`, `assets/characters/char_*.png` (112×128 = 7×4 cells of 16×32), `assets/pets/*.png` (128×64 = 8×4 cells of 16×16), `assets/tiled/png/baked/*`.

---

## 6. Edge cases and error handling the client actually has

1. **Layout version ≠ 3** ⇒ ignored with `console.error`; world stays as it was (or empty). (`bridge.ts:129-135`)
2. **Catalog empty when furniture is first synced** ⇒ `rebuildFurniture` returns false, flag kept, retried next frame. Resolving against an empty catalog would draw nothing forever (Firefox ordering).
3. **Unknown tileset name / id past sheet end** ⇒ error tile `#FF00FF` for ground (not a fallback sheet); walls/decals: skipped.
4. **No sheets registered at all** ⇒ every ground cell is a flat `#808080` fill (only before the first sheet registration; practically the "tileset fetch failed" look).
5. **Missing character/pet sheet** ⇒ pawn invisible (not drawn as a white box). A viewer can carry a skin id this build lacks.
6. **Driver whose helmet texture failed** ⇒ body hidden for the frame.
7. **Missing effect sheet** ⇒ warp draws no overlay (body still alpha/transformed); scuffle cloud missing ⇒ pets stay visible as idle; vehicle sheet missing ⇒ the kart images are hidden (the driver is still a helmet at the kart position).
8. **A frame that cannot be resolved** (`sheetFrame` returns null because the rect is outside the sheet) ⇒ that cell/piece is skipped.
9. **Packed sprite with width/height ≤ 0** ⇒ `__WHITE`. A pixel-array sprite larger than the page (>1022 px) or when pages are exhausted ⇒ its own texture (runtime-atlas path only; the native client has no pixel-array sprites except the two bubbles and the helmet). A sheet CELL (`atlasFromImage`: characters, pets, effect frames, vehicle halves) has no own-texture fallback: when all `MAX_PAGES = 4` pages are full it returns `__WHITE` (`sprites.ts:306`) and that result is cached for the cell, so the pawn is drawn as Phaser's small white `__WHITE` quad at its feet for the rest of the session. Unreachable in practice (four 1024² pages hold ~400 sheets of cells); native MAY have no page cap and then never shows it.
10. **Placed image destroyed before its decode finishes** ⇒ the late `setTexture` is skipped (`if (!img.scene) return`).
11. **Out-of-set `dir`** from the wire ⇒ `DOWN` and one state-mismatch report (the top bar then offers an update) (`OfficeScene.ts:190-203`).
12. **Scuffle id truncation history**: `scufflePartnerId` is `int32` precisely because pet ids start at 1 000 000; any decoder must not narrow it.
13. **`pose` empty string** from the wire falls through `ch.pose ?? …` only when `null/undefined` (an empty string is *not* nullish ⇒ `poseFrame` gets `''` ⇒ falls to the stand column). Match the JS semantics (`??`, not `||`).
14. **Bubble when body art is missing**: the early return at step 1/6 leaves bubble/markers untouched, so a previously shown bubble stays at its last position. Only reproduce if a fixture shows it; otherwise hiding is the safer native behaviour (record as a *known deviation*).
15. **Frame throws**: `frameGuard` wraps `game.step`; a thrown frame is skipped, the loop continues; first failure logged loudly, repeats at most once per second. Native: catch per frame, log with the same rate limit, never exit.
16. **`parseInt` on malformed hex** in sprite data yields NaN ⇒ 0 channel (browser `Uint8ClampedArray` semantics). Only the bubbles/helmet are pixel arrays in the native design; they are static and tested.
17. **HTTP errors for sheets** are `HTTP <status>` strings in the console; effect/vehicle/ref failures are warn-level, never user-visible.
18. **Hidden but not destroyed**: surplus pooled furniture, hovered-away clouds' pets, and pets in a cloud are hidden, not freed.
19. **Float quirks that matter**: `0.01` depth offsets and `+0.1`/`+0.5` increments are compared with other floats; use `f32` depth only if tie behaviour is validated, otherwise `f64`. Depth values go to ±100000 with 0.5 steps.
20. **A ref image still in flight** draws `__MISSING` (stretched to a furniture box, 32×32 for a decal) and prints the once-per-id "no art" warning, not a blank (3.8 item 3).
21. **No layout before the deadline** ⇒ the 20×11 default layout is drawn as a flat grey field with no walls and the camera at zoom 1 at the origin until `layoutLoaded` arrives (RENDER-55). A layout of the wrong version (edge case 1) has the same effect for the whole visit, since `layoutArrived` never resolves and the deadline fires.
22. **Pet badge with a missing pet sheet**: the pet image is hidden but `drawPetBadge` is skipped, so a 🏆/💫 shown before stays where it was until the pet's art resolves again or the pet leaves. Likewise a character whose skin has no registered sheet keeps its last warp overlay object (step 1 of 3.11 returns before `removeWarpArt`). Native SHOULD hide both (known deviation, same class as edge case 14).
23. **Figure drawn half a frame low after driving** (3.11 step 3): TS bug, origin never restored after the helmet path. Native SHOULD not reproduce it; listed in 8.4.
24. **Horizontal wheel** (`deltaY === 0`) zooms in by 1.1 (3.2).
25. **Stalled HTTP during loading** keeps the loading overlay up forever (no fetch timeout; 4.1).
26. **One failed tileset fetch** in a batch registers none of that batch (4.4); the ground then draws `#808080` if no sheet was ever registered, otherwise `#FF00FF` for the cells of the missing sets.
27. **Art changed on the server during a visit** — a re-baked tileset, a re-baked furniture atlas, an edited ref image at the same path — is not picked up before the next reload (4.5). Only new ids/new paths and character/pet/avatar sheets (which carry a content hash in their URL) update live.
28. **Turned television** (`angle ≠ 0`): no picture, the glass shows the furniture art (3.16).
29. **Display-list ties between moving objects** are history-dependent in TS (3.6); native uses a deterministic tie-break.

---

## 7. What depended on a browser or Electron API

| API / facility | What it was doing for the renderer | Native requirement |
|---|---|---|
| WebGL via Phaser 4 | batching, depth sort, nearest sampling, vertex rounding, tint multiply, `TileSprite` with `GL_REPEAT`, camera zoom/clamp | GPU renderer with: stable depth sort, per-sprite tint multiply, repeat-sampled sub-rect-less texture for the rain/beam tile, NEAREST sampling (LINEAR for markers and TV), zoom about centre. |
| `requestAnimationFrame` | frame pacing; Phaser stops asking when `loop.sleep()` | Render on demand: draw only when something changed (4.3). |
| `createImageBitmap` / `<img>` / `Blob` | PNG decode off the main thread; **colour handling of PNGs (gamma/ICC/premultiplication)** | PNG decode to straight RGBA8, no colour management, then premultiply as the GPU path does (Phaser uploads `premultiplyAlpha` according to its default: *UNVERIFIED* — check on a semi-transparent pixel of `smoke.png`/`scuffle.png` against the oracle). Note that `createImageBitmap` is called with default options, i.e. the browser DOES apply a PNG's `gAMA`/`iCCP`/`sRGB` chunks; the fixture generator MUST list which served PNGs carry such chunks (server-written sheets are re-encoded by pngjs and carry none; files under `assets/tiled/png/**` may). Every sheet, the furniture atlas, every ref image, every TV picture and every atlas page also pass through a 2D canvas (`createCanvas` + `drawImage`/`putImageData`) before upload; Chromium stores 2D canvases premultiplied at 8 bits, so a pixel with 0 < alpha < 255 is quantised (`round(c·a/255)` then divided back) on the way to the GPU. Placed images are the exception (uploaded from an `<img>` via `addImage`). Settle with the oracle (8.4 item 1). |
| Canvas 2D `putImageData`/`drawImage` into 1024² pages | runtime atlas packing; mirroring left; seated shift | Any packing; must reproduce the mirror and the 28 % clipped shift exactly (3.8). |
| Canvas 2D text (`measureText`, `fillText`, `shadowBlur`, colour emoji) | marker rasterisation (☕ 💧 💤 🏆 💫) and Phaser `Text` labels (map signs) | Needs a text rasteriser with colour-emoji support and the `FS Pixel Sans` font (`client/public/fonts/FSPixelSansUnicode-Regular.ttf`). Browser emoji comes from the OS (Apple Color Emoji / Segoe UI Emoji / Noto Color Emoji): **glyph art differs per platform even in TS**; native SHOULD bundle one emoji font for the five glyphs. Parity target for markers is "same size, position, halo", not identical glyph pixels. Generic families `monospace`/`sans-serif`/`serif` for map text resolve to platform fonts; record in OPEN (cannot be identical). |
| `document.fonts.load` | pixel font ready before first label measure | Font loaded before first static build. |
| `visibilitychange`, `focus`, `resize`, pointer/wheel/key events | sleep/wake | Window occlusion/minimise ⇒ sleep; any input or network patch ⇒ wake. |
| `performance.now()` / Phaser `time.now` | all animation phases, kart carry age, marker sip, TV/furniture frames | One monotonic ms clock shared by input of all of those; kart `snapAt` must use it. |
| `devicePixelRatio` | **not used** by the client (3.3 item 4) | Decide explicitly; define snapping in CSS px. |
| CSS `image-rendering` (pixelArt) | canvas upscaled nearest by the browser at DPR>1 | If the native surface is physical-pixel, use nearest for the whole frame equivalent. |
| `serverFetch` + Electron preload bearer | authenticated art/TV fetch | Bearer on every request; relative paths forbidden. |
| `localStorage` | not used by the renderer | — |
| Phaser `Scale.RESIZE` | canvas = window size, camera viewport = window | Camera width/height = surface size in the same unit as zoom. |
| Phaser camera `Math.round`-free scroll (no scroll rounding in 4.2.1) | smooth fractional scroll | Do not round scroll. |

**Budget implications (native).** TS redraws at display rate whenever *any* animating pose exists. Native budgets are 0 % when still, ≤5 % of a core at 2560×1440 when animated, ~0 % hidden. To stay behaviour-identical **and** within budget: schedule the next draw at the earliest of (next pose frame boundary of any visible animated entity, next furniture animation boundary, next TV frame boundary, sip/warp/flicker clocks while active, interpolation still converging, kart motion). While an interpolation is converging use display-rate frames; otherwise wake only at those boundaries. A typing agent at 300 ms cadence therefore costs 3.3 redraws/s, not 60. The cull (RENDER-26) and a sprite batch are mandatory for the 2560×1440 budget; the TS measures 0.07–0.13 ms/frame of its own JS on 20 000-cell maps, the rest is rasterisation.

---

## 8. Parity oracle

All fixtures are generated from the TS under `native/` tooling (read-only use of `shared/` and `client/`), committed as JSON/PNG, and consumed by Rust tests. Never edit the TS.

### 8.1 Pure-function golden fixtures (exact equality)

| Fixture | Generator input sweep | Compared output |
|---|---|---|
| `poseFrame` / `posePlaybackLength` | every bundled sheet's spec + 3 hand-made specs (no walk track; pingpong with 2 and 5 frames; track beyond `available`), poses `{idle,walk,typing,reading,coffee,drink,feed,sit,talk,sleep,unknown}`, frames −3..40, `available` 0..12 | `{col, synthSit}`, length |
| `sheetRowForDir`, `sheetCellFrame` rect + mirror + shift | 4 dirs × cols × 3/4-row sheets × seated | source rect, mirror flag, shiftY |
| `cellOrientation` / `orientationOf` | mask 0..15 (high bits masked), 8 boolean combos | `{flipX,flipY,angle}` |
| `poseFrameMs`, `petPose` | all poses/states | ms / pose string |
| `animationFrameAt` | catalogs with 1–5 frame groups incl. zero durations; `elapsedMs` sweep incl. very large | frame id |
| `layoutToFurnitureInstances`, `layoutToDecalInstances` | the repo's maps (`assets/tiled/zones/*.tmj` through the map importer) + synthetic cases: seats UP/other, rug, background rows, stacked pieces, zOffset, turned/mirrored/resized pieces | full instance arrays (order, `zY`, sizes, flags) |
| `getWallEdgeInstances` / `getWallFaceInstances`, `latticeMask` | synthetic walls + real maps; sheets with tileH 16/32 | instances |
| `groundCellRef`, `wallCell` | sets loaded/unloaded, ids −1..rows·cols+1 | cell ref or null |
| `sheetFrame` rect | margin 0/1, spacing 2/6 | rect or null |
| `warpProgress/BodyAlpha/BodyTransform/OverlayAlpha`, `warpBandScrollX/Y`, `matrixRainScrollY` | each style × spawn/despawn × timer 0..1.2 s in 1 ms steps × ids 0..300 | numbers (bit-exact f64; JS `Math.pow` vs Rust `powf` may differ in the last ulp ⇒ tolerance 1e-12 relative, document) |
| `sipOffset` | `now` 0..6600 ms in 1 ms steps | `{rot,lift}` |
| `speedFraction/lookAheadPoint/speedZoom/easeTowards/cameraBounds` | sweeps incl. negative speed, `maxSpeed 0`, view ≥/< map, driving on/off | numbers |
| `carriedPoint` | ages −50..200 ms | numbers |
| `tvGrid`, `tvFrameRect`, `tvFrameDelay`, `tvScreenWorldRect`, `parseTvScreenRect` | edge values (0, 10, 11, 10000, 10001, NaN, strings) | numbers / rect / undefined |
| `markerResolution` | zoom 0.2..20 | integer |
| `derivedHelmet` + `paint` | all 60 `HELMETS` + derived colours from every bundled character's `down[0]` | 14×14 hex grid (string compare) |
| `warpStyle`, `isWarpStyleId`, `vehicleArt`, `helmetStyle` | known/unknown/empty ids | resolved entry |
| Clamp/follow | `BaseCamera.clampX/Y` on random bounds/zoom/view sizes | scroll |
| Interpolation | `k` formula for dt 0..0.5 s | numbers |
| Phaser delta smoother (3.18) | raw frame-time sequences: steady 60/144 Hz, gaps of 0.2/3/60 s, spikes, unfocused, focus/resume resets | smoothed `delta` per frame |
| Cull visibility (3.9 step 6) | random static AABBs × camera views incl. the quantisation boundary | visible flags + recompute decision |

### 8.2 Recorded frame traces (behaviour over time)

Record from the TS with a stubbed clock (inject `scene.time.now`/`performance.now` through a test harness around the existing client or a small node harness around the same pure functions) and a fixed synced-state script:
1. **Character clock trace**: sequence of `(deltaMs, pose)` ⇒ `(frame, animTimer)` per tick for walk/typing/coffee/sit with a custom spec (`posePlaybackLength` use).
2. **Warp trace**: a despawn→spawn pair without an empty phase ⇒ `matrixEffectTimer` per tick (the re-seed rule).
3. **Furniture animation trace**: the fountain/goldfish groups on a real map ⇒ shown id vs `now`.
4. **TV trace**: `delays=[100,50,2000]` ⇒ shown frame vs time over 5 loops.
5. **Idle state machine trace**: scripted busy/idle booleans ⇒ `(idleFrames, asleep)` per frame, including grace=6 and sleep at 120, wake on each source.
6. **Loading phase trace**: request order and timing with a mock HTTP server delaying each channel in all 24 orderings of (catalog, layout, skins, atlas) ⇒ the **last** static build happens after all of them are done or after the deadline (TS may build more than once during the phase because of the ref-image repaint, 4.1 — do not assert a count); retry counts for a failing ref image (3 attempts, repaint coalescing 50 ms); a stalled atlas response ⇒ TS never finishes the phase (native's per-fetch timeout is the documented deviation).
7. **Delta smoother trace**: a sequence of raw frame timestamps (steady 60 Hz, a 3 s gap as after a sleep, a 300 ms spike, unfocused at 30 Hz, a focus event) ⇒ Phaser's smoothed `delta` per frame (3.18); feeds traces 1 and 2, which MUST use the smoothed delta, not the raw one.

### 8.3 Pixel oracle (frame-level)

- **Reference renderer**: the existing client in headless Chromium against an isolated server (`MOCK=8`), camera and clock pinned. The client has no clock-injection hook; the harness MUST override `performance.now` and Phaser's `time.now` source *before* boot, run with `?perf=1`-independent flags, disable HiDPI (`deviceScaleFactor=1`) and `--disable-gpu`/`--use-gl=swiftshader` for determinism, and set zoom through the same wheel path (default 1.5) or by driving `baseZoom`.
- **Scenes to capture** (each at zoom 1, 1.5 (default) and 2, window 1400×813): (a) empty zone, (b) zone with every furniture animation group, (c) rotated/mirrored/resized furniture, (d) decals in all 8 orientations, (e) every wall piece class (edge + face), (f) character×pose×direction grid including `sit` with and without a sit track, 3-row legacy sheet facing left, (g) pet states incl. spawn/despawn half-alpha, (h) scuffle pair + WIN/LOSE beat, (i) warp frames for each of 6 styles at p = 0, .25, .5, .75, 1 for spawn and despawn, (j) markers (☕ 💧 afk, combined row), (k) kart on grid with driver, sliding with skid marks, slicks, (l) television with a 3-frame GIF, letterboxed and square, (m) text labels in all four families and with angle, (n) placed image with angle/flip/opacity, (o) culling: same scene with the cull forced off ⇒ must be byte-identical.
- **Comparison**: the TS renders at *CSS-pixel* resolution; native compares at the same size. Per scene: exact pixel equality is required for all **non-text, non-emoji** content when the sampling is NEAREST and zoom ∈ {1, 2} (integer zoom, no ambiguity). At zoom 1.5 the TS result depends on the GPU rasteriser's pixel-centre rule; accept ≤1 channel level and ≤0.1 % of pixels differing, and **assert the snapping rule structurally** (zoom 1 ⇒ quads on integer coordinates; zoom 1.5 ⇒ not) from a separate geometry capture (vertex positions) so the rule cannot be hidden by tolerance. Markers, TV (LINEAR) and text: perceptual tolerance (SSIM ≥ 0.98) and positional tolerance 0.5 px, glyph art excluded.
- **Geometry capture** is the most valuable oracle: instrument the reference (monkey-patch `Image.prototype`/the Phaser batch call in the harness) to dump, per frame, `(depth, texture key+frame rect, quad corners in screen px, alpha, tint, flipX/Y)` for every drawn sprite. Native emits the same list in the same sorted order; compare lists (ids mapped by `(frame rect, source image)`), which proves depth, tie-breaking, culling and snapping independently of pixel rasterisation. Equal-depth runs that contain a moving object are compared as unordered sets (3.6); equal-depth runs of statics and furniture are compared in order. Captures taken after a character has driven must whitelist that character's body offset (8.4 item 8a).
- **Resource oracle** (separate, not parity): native process CPU/RSS over 60 s for (i) still zone, (ii) zone with 6 typing agents + 2 pets, (iii) 2560×1440 busy zone, (iv) minimised window; budgets from the task statement (near 0 %, ≤5 % of a core, ~0 %, <150 MB).

### 8.4 Items the oracle must settle before the spec is final (record in `native/docs/OPEN.md`)

1. Exact texture premultiplication / blend equations Phaser 4.2.1 uses for straight-alpha PNGs (affects semi-transparent edge pixels of effect sheets).
2. DPR > 1 behaviour in Electron (3.3 item 4): the CSS side is settled (crisp/pixelated, nearest upscale); still open is whether native renders at physical resolution (sharper than Electron at fractional DPR) and how the oracle compares then.
3. Behaviour of `Phaser.GameObjects.Text` rasterisation for map labels (stroke thickness 1 + LINEAR/NEAREST filter of the text texture) — the TS draws text into a canvas texture with the default (NEAREST for pixelArt) filter; native text will not be pixel-identical.
4. (resolved in 3.2) Wheel-zoom pointer anchoring — verify with the geometry capture that scroll is clamped on the next frame, not inside `setScroll`.
5. The 24-ordering loading test: confirm that `characterSpritesLoaded` always resolves `skinsArrived` exactly once even when a gallery reload arrives later.
6. Whether Phaser 4's `TileSprite` applies `roundPixels` to its quad exactly as `TransformerImage` (assumed from `TransformerTileSprite.js:144`).
7. Emoji font choice and the five glyphs' native rasterisation (cannot be identical; define the tolerance).
8. **Known TS defects the native client deliberately does not copy** — each needs a one-line entry in `native/docs/OPEN.md` so the parity oracle can whitelist it: (a) figure origin left at (0.5, 0.5) after driving (3.11 step 3); (b) the ref-image repaint does not wake a sleeping loop (4.3); (c) loading-phase fetches without a timeout (4.1); (d) stale pet badge / warp overlay when a pawn's sheet is missing (edge case 22); (e) in-flight ref images drawn as `__MISSING` (3.8, only if native chooses to draw nothing). Decide per item; anything not decided is reproduced.
9. **Defensible but user-visible choices**: `deltaY == 0` wheel events zooming in (3.2), and history-dependent depth ties between moving objects (3.6). Native's proposal: ignore `deltaY == 0`; tie-break by kind then id. Both need the owner's sign-off because they change what a user can see.
10. Whether native keeps its render caches across a zone change (RENDER-52) — allowed, but then the "art changed on the server" cases (edge case 27) behave differently from TS, which picks changes up on every travel. Prefer revalidating (`If-None-Match`) on every zone entry.
