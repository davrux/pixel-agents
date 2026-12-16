# pixel-agents — design

How the system is put together and why. The README covers what it is and how to
build a world with it; [AGENTS.md](../AGENTS.md) carries the rules a contributor
must follow. This document is the reasoning behind those rules — read it when
you need to know *why* something is shaped the way it is, and the code when you
need to know exactly what it does.

It replaces a shelf of per-feature design documents, plans and PRDs written while
those features were being built. They described work that has since shipped and
changed; the code is the truth now, and git history has the originals.

## Shape of the system

Three TypeScript packages in a pnpm workspace, plus two satellites:

| Package | Runs where | What it owns |
|---|---|---|
| `shared/` | server (and, for pure helpers, the client) | the office engine — entities, movement, the FSM, layout, sprites — and the Colyseus schema |
| `server/` | Node 24 | the authoritative room, the Claude feed, the Tiled import, SQLite, auth |
| `client/` | browser | a Phaser renderer and input forwarder, plus the UI |
| `desktop/` | Electron | a native shell around the same client build |
| `mods/pixel-agents/` | inside Claude Code | reports what a session does, and carries messages between people's agents |
| `feeder/` | wherever Claude runs | the older way: tails transcripts into the server's feed |

**One process, one port.** The viewer, the Colyseus websocket and the agent feed
(`/feed`) share a single HTTP server. There is no separate client server in
production; `pnpm start` serves the built client from the same origin. Anything
that needs a listener mounts on the shared one.

Persistence is Node's built-in `node:sqlite` — one file, `pixel.db`, one
connection (`server/src/db.ts`), no native dependencies.

## Agents report, people decide

A Claude Code session reaches the world through a mod inside it. It sends state changes to
`POST /agents/events` (both servers): a tool started, a turn ended, with a label short enough to
hang over a character. The feeder sends whole transcript lines and lets the server pick, which
means file contents leave the machine to be thrown away, and it parses a format Claude Code
documents as internal. Where both report one session, the mod wins (`liveAgents.claims`).

Messages between two people's agents (`rust/crates/pa-api/src/agent_mail`, Rust server only) are
text from one person that could end up running commands on another's machine, so they are built
around the person in between:

- **You allow people one by one, in one direction, from a signed-in session.** No token reaches
  those routes, or an agent could let somebody in. A refusal does not say whether the account exists.
- **Every message is held until you accept it,** your own agents' included. There is no setting
  that skips this, and no code path either: one line in the mod passes a message on, behind a
  button, and `mmo-readiness` fails if a second one appears.
- **What you read is what Claude reads.** The server strips characters that do not show (bidi
  controls, zero-width, tags), and Claude is told who wrote the text and that it was not you.
- **The messaging token is its own credential,** revocable and stored as a hash. The agent token
  has always been passed around on command lines; it still only makes a character appear.

## The server simulates; the client draws

All decisions happen in `shared/src/office` on the server's tick loop (`SimRoom` →
`OfficeState.update`), and the result is synced through `@pixel/schema`. The
client renders that state and forwards input. It does not run the FSM, resolve
collisions, or decide where anything is — so every viewer sees one identical
world, and a modified client cannot desync it.

The one exception is **presentation timing**: the animation frame within a synced
pose is advanced locally, as is the Matrix dissolve effect. The rule of thumb is
*sync state and intent, not frames* — anything two viewers could legitimately see
a frame apart is presentation. If a frame ever drives gameplay (attack active
frames, say), that timing moves back to the server.

Movement is tile-based A* on a grid. No physics engine: determinism and headless
execution are worth more here than a solver, and both are lost the moment
floating-point contact resolution enters the loop.

### Pawns and controllers

`PawnSync` (id, transform, coarse state, **controller**) is the base schema; `CharacterSync`
and `PetSync` extend it, and a new kind of body — a monster, an NPC, an item that moves —
extends it too rather than redeclaring a transform. Movement and pose primitives
live in `shared/src/office/engine/entity.ts` and are shared by everything that moves.

The split is Unreal's: a **pawn** is the body (how it looks, which poses it has, what it can
physically do) and a **controller** decides where it goes — `HUMAN` (a viewer's input), `AGENT`
(an external process mirrored through the feed, which reports rather than decides) or `PET` (the
world itself, via a behaviour tree). `NONE` is the zero so an unclaimed pawn is inert.
It was a boolean `isPlayer` until protocol 10, which could express two drivers and no more.
AGENTS.md has the vocabulary and the procedure for adding either.

**A player is a character pawn with `controller = HUMAN`**, not a parallel code path.
The same body, the same poses, the same occupancy — only the driver differs. That is what
keeps player and agent behaviour from drifting apart, and it is why the driver is a value on
the pawn rather than a type of its own.

### Occupancy is one model

Every place a character can occupy — a chair, the tile in front of a coffee
machine — is an `InteractionPoint` with a `posture` and a single `occupantId`,
in one map on `OfficeState`. There used to be two models: seats with an
`assigned` boolean for agents, and stations for everything else. A player sitting
down was recorded in neither, so an agent could be sent to the chair a player was
already sitting on.

Claims go through `claimPoint`, and the exclusion is symmetric: an agent is never
sent to an occupied point, and a player is refused one, whoever got there first.
A character holds at most two point ids — `homePointId` (its own desk, a
reservation it keeps while fetching coffee) and `atPointId` (where it is now).
Pets keep their own claim set because pet and character ids share a number space,
but the exclusion between them is mutual.

Appliance approach tiles are derived, not authored: `computeApproachTiles` yields
a stand point for *every* walkable tile around a footprint, and `findFreeStation`
picks randomly among the free ones — which is what spreads visitors around an
item instead of stacking them on one side.

### Poses

A character's `CharacterPose` (`idle|walk|typing|reading|coffee`) is computed
server-side and synced; the renderer resolves frames through the single
`spriteForPose()` mapping. A new animation is a new pose plus one branch there
plus the frames — never a branch on tool names or state strings in the renderer,
which is what the original had and what made every new behaviour a render change.

### Coming back is not arriving

The client reconnects by reloading the page, and a server restart takes the
whole world with it, so a player passes through join far more often than they
ever *travel*. Those are different questions and get different answers: entering a
zone on purpose (the menu, a portal) lands you on its arrival tile, while a
refresh or a reconnect resumes the `PlayerSpot` the server wrote down — tile,
facing, the AFK marker, and the `InteractionPoint` you were holding, which is what
puts you back in the same chair or back at the coffee machine with the cup still
in the pose.

Two things make it work in practice. The spot is **checkpointed every few
seconds** rather than only on leave: a restart that nobody said goodbye to is
exactly the case that matters, and the un-written position was the one everyone
came back to. And the resume is allowed to override automatic placement —
`findFreeSpawnTile` refuses furniture tiles and meeting areas because it *chooses*
a tile on somebody's behalf, and a chair is a furniture tile. It is still not
authority: the point is re-claimed through the same one-occupant rule as any other
claim, so a seat somebody else took stays theirs and you simply stand.

## Zones and maps

A zone is an explorable space, and each one is an instance of the *same* room
type, matchmade by `zone` (`filterBy(['zone'])`). Not a room class per zone: a
new zone is a row in the registry plus one map, and both come into being by
pushing a `.tmj` for a new id.

`DEFAULT_ZONE` is only the id a client lands in when it names none. A zone whose
map was never pushed renders as an empty field rather than refusing to open.

### The Tiled pipeline

Tiled is the level editor, and the import is **one-way**: `.tmj` → the runtime
`OfficeLayout` stored in SQLite. There is no exporter and no in-game editor. Two
editable copies of a level is one too many, and the direction that lost is the
one nobody was authoring in.

What the import derives rather than reads is deliberate:

- **Walls** are edges on a half-offset lattice, so a wall costs no walkable cell.
  A piece's bitmask asserts edges into its neighbours; overlapping assertions are
  unioned, which is why a half-open wall cannot be painted by accident.
- **Approach tiles, seats and blocked cells** come from footprints and the
  Collision layer — never from coordinates stored in properties, because Tiled
  does not keep properties in sync when a shape is dragged, and a stale
  coordinate is worse than none.
- **Behaviour is stated, never inferred.** Each capability is its own property
  with its default present on every tile (`sync-furniture-properties`), so the
  absence of a property is a bug rather than a silent default. This replaced a
  taxonomy where `category === 'chairs'` decided sittability.

Furniture behaviour resolves **instance first, then catalog**: a placement
carries only its overrides.

### Two homes for a picture: object or decal

The same art can enter a map two ways, and which one it is decides what it costs.

A **furniture placement** is a live object: a `FurnitureSync` with fifteen synced
fields, switchable, sittable, claimable, blocking, and visited by every linear
scan that answers "what is on this tile". A **decal** is a tile painted on a
`DecalLayer` that lives in the layout instead — it travels once with the map, like
the floor and the walls, never changes, and no scan looks at it.

So the cost curves differ in kind, not degree: the thousandth decal costs what the
first did, while the thousandth object is a thousand synced entries in every
joining client's initial state and a thousand steps in eleven scans. An outdoor
map is mostly ground: paving, grass, shadows, and (once a road set exists) street
surface. Making each of those an object would be paying a chair's price for a
picture, which is why the decal layer exists at all.

The trade is stated where it can't be missed: a decal has no behaviour, no
Action, no occupancy, no animation, no per-placement override — a tile-layer cell
holds a gid and offers nowhere to write one — and it does not block, so a decal
that should stop movement is painted onto the `CollisionLayer` too.

The one remaining question — does a character walk over this or behind it? — is
answered by the **layer**, through the `occludes` property of the `DecalLayer`
class, and the import copies that answer onto every cell. Not by the tile,
although that was the first design: whether a picture is background or an obstacle
is a fact about the place rather than about the art, so a tile-level answer forces
one verdict for every cell of it in the whole map, and a cell has nowhere to
overrule it. On the layer it becomes per-placement, visible in the Layers panel,
and changed by moving a cell from one layer to another. It also removes the reason
furniture art could not be used this way: with nothing read off the tile, a
`FurnitureTile` painted on a decal layer works exactly like one from `decal.tsj`,
which is the intended way to demote a purely decorative object. The import warns
about behaviour that is dropped in the process rather than dropping it silently.

### Getting a map onto a server

Maps are versioned, and a bundled one **seeds a zone that has no map yet** when
the server starts, so a fresh deployment (or one whose world was just wiped)
comes up with the world that is in the image rather than an empty field.

Seeding stops there. A zone that already has a map keeps it — a push is an
authored act against *that* deployment, and a release does not get to revert one;
that is also why this is not a sync on every start. Changing a live map is
`scripts/push-zones.sh`,
which authenticates with `PIXEL_ADMIN_TOKEN` in a header rather than a session
(the push routes are registered before the login gate, which would 401 a
session-less request). The push compares content hashes first and sends only the
tilesets and PNGs the server lacks, then has it rebuild its furniture catalog.

## Trust and authorization

**Assume the client is fully compromised.** Every byte from it — join options,
message payloads, headers — is attacker-controlled. Every access-control decision
is resolved server-side from the account: identity, admin status, zone
assignment, spectator status, capabilities. A client flag may at most affect a
self-only, privilege-free presentation choice; if a client can influence an
authorization outcome, that is a bug.

- **Personal data is keyed by the authenticated `userId`** from `onAuth`, never
  by an id in the payload. A user can read and change only their own avatar,
  preferences, password and agent token.
- **Shared and admin actions go through `permissions.ts`** — `may(client,
  capability, zoneId?)`. Gallery and asset edits, zone creation and deletion,
  user management and granting zone-admins need global admin; a zone's map,
  arrival point and pets need that zone's admin. Default to deny.
- **Secrets stay on the server**: LiveKit's key and secret, the admin token and
  scrypt password hashes never reach a client. A viewer receives only its own
  agent token, and short-lived room-scoped LiveKit JWTs whose identity is its own
  avatar. Tokens and passwords are length-bounded so verification cannot become
  a CPU denial of service, and login failures are throttled per account (not per
  IP, so a shared proxy address cannot lock everyone out).
- Client-side hiding of controls is **UX only**. The server is the gate.

Sessions are HttpOnly cookies in SQLite for the browser and `Authorization:
Bearer <sid>` for the desktop shell — the same session store either way. Both are
capabilities: production must be TLS, either the built-in certificate or a
terminating proxy. Media capture requires a secure context anyway.

## Accounts

Users live in the `users` table keyed by a lowercase, immutable `user_id` (the
login id, and the agent owner key) with a free display name, a scrypt password, an
admin flag and a per-user agent token. There is no open self-registration:
presenting `PIXEL_ADMIN_TOKEN` at login makes that user an admin and creates the
account if it is new, which is how the first one is bootstrapped. With no admin
token configured there is no login at all, and therefore **no way in**: rooms
and the feed both require an account. The server says so at startup and binds to
loopback instead of serving an ungated app to the network — a forgotten token in
production must not silently open the door.

Agents authenticate the feed with their owner's agent token; an agent's avatar is
always named after the player it belongs to.

## Real-time media

**Meetings** are LiveKit calls tied to content: a `meetingRoom` action on an area
or a piece of furniture. Walking in *is* joining — membership is derived from the
tile you stand on, server-side, and the server mints the token only for a member.

An agent standing in a meeting area joins nothing: membership is derived for
**players** only, which is why agents may use the desks inside one like any
other. Spawning still avoids areas — landing inside one *is* joining a call, and
that is a thing to choose, not to wake up in.

Which tiles form one room is a flood fill over neighbouring meeting tiles that
**agree about the room** — same name, same video setting (`meetingIdentity` in
`layout/actionAreas.ts`). Adjacency alone was the earlier rule and it merged
rooms that only shared a wall into a single call, named after whichever tile the
raster scan reached first. Comparing the identity keeps them apart while still
merging the two rectangles a mapper draws to make one L-shaped room, and an
unnamed area behaves as before, there being nothing to distinguish.
The identity in that token is `p<playerId>`, which is how the client maps a
speaking participant back to an avatar (that is what puts the ring under it).

The viewer's **audio settings** — input and output device, volume, mic gain,
voice-activity threshold — are a property of the viewer, not of a call, so they
live in one store (`client/src/voice/audioSettings.ts`) that every call reads and
that pushes changes into a running one. The microphone is captured through a Web
Audio graph (gain → limiter → gate) and *that* processed track is published, which
is what makes those sliders mean anything in a meeting.

There is deliberately no zone-wide, always-on call any more: conversation happens
in meeting areas, which a mapper places.

**Mumble** (desktop only) is a real Mumble client speaking the protocol from the
Electron main process — a browser cannot open the raw TLS socket. It connects
straight from the user's machine; the pixel-agents server never relays it and
holds none of its credentials. Its *lifetime* is independent too: the world
reloads the page whenever its server restarts, and a call must not be collateral
damage of that, so main keeps the socket across the navigation and the returning
renderer is replayed the roster it missed (`mumble/service.ts`). Audio pauses for
the moment the page is gone — capture and playback are the renderer's half — but
nobody in the channel sees a leave and a rejoin.

**Matrix** is the chat client, including E2EE. It talks to its own homeserver
directly, on the same footing as Mumble: started before the pixel-agents
connection, so an outage here does not take chat with it.

**TimeTracking** (desktop only) is the third of these, and desktop-only for the
sharpest of the three reasons. Booking working time means replaying a login —
the vendor's access tokens live 300 seconds — so the password has to be stored
*reversibly*. An earlier cut kept it encrypted in the server's database; storing
a corporate credential that way is the wrong trade for a convenience feature,
and the blast radius is everyone's work account rather than a game login. So the
credential lives in the OS keychain on the user's own machine, the main process
is the only code that ever talks to the vendor, and the server holds nothing but
an optional suggested address in an env var.

What crosses back into the world is one word: the player's desktop app reports a
coarse status ("working", "break", …) over the room's `workStatus` message, and
the server syncs it onto `CharacterSync` so every viewer sees the same glyph.
That report is *self-reported and unverifiable* — the server has no access to
anyone's TimeTracking and could not check it even in principle. Accepted
deliberately: it grants nothing and unlocks nothing, it is validated to a closed
set and keyed to the sender's own avatar, so the worst a patched client achieves
is a status that isn't true of it. The realistic failure is not malice but
silence, so a report expires after five minutes — a closed laptop stops showing
its owner as hard at work instead of leaving a stale glyph over an empty chair.

## The desktop shell

The same client bundle runs in two environments: served by the server, and loaded
from a local `app://` origin in Electron while talking to a *remote* server. The
shell exists for two things a browser tab cannot give: a stable secure origin so
`getUserMedia`, WebRTC and persistent storage behave, and OS-keychain storage for
the session token.

That split is where client bugs come from, so:

- **No relative URLs to the server** — `fetch('/api/…')` hits `app://` in the
  shell. Resolve through the helpers in `net/room.ts`.
- **Don't derive the server from `window.location`**; the configured origin comes
  from the desktop bridge.
- **Auth differs** (cookie vs bearer), and requests from `app://` are
  cross-origin, so CORS and cookie behaviour differ too.
- `window.location.reload()` is silently dropped there — use `reloadApp()`.
- Desktop-only capabilities go through the typed preload bridge with a graceful
  browser fallback.

## Data and its lifecycle

One database, `pixel.db`: users and sessions, zones and their maps, asset
overrides, per-user preferences and positions, meeting rooms, arcade saves. It
lives in the data directory — `tmp/data` in the checkout by default, a mounted
volume in a deployment — which the server creates on first start, generating a
development certificate beside it and adopting a database from a former default
location if it finds one (`dataBootstrap.ts`, development only).

Assets are a **merge layer**: bundled files are the read-only defaults, and rows
in the `assets` table override or add individual entries. That is how a character
skin or a furniture sprite can be edited in-game without touching the repo.

A deployment accumulates state that is no longer authored where it is stored —
maps that come from Tiled now, editor-era overrides, positions into zones that no
longer exist. `PIXEL_RESET_WORLD=<token>` empties everything except the accounts
and their avatars, once per token, before any store reads or seeds. What survives
is an allow-list, so a table added later is wiped by default: covering new *world*
data for free is the right failure mode, and new *account* data announces itself
loudly by being emptied.

## Arcade content

The arcade cabinets run DOS and console games in the browser (js-dos and a
self-hosted EmulatorJS — no CDN, same stance as everything else here). **No game
content is in the repo or the image**: it is provided at runtime from
`ARCADE_CONTENT_DIR`, a bind-mounted directory built separately with `pnpm
build:arcade`. That is deliberate — bundles can contain licensed WADs, which must
never enter the repository or a published image. A server without that directory
simply offers an empty catalog.

## Known gaps

These are intended, not designed around:

- **No interest management.** Every client in a zone receives the full zone
  state. Fine at today's counts; when it bites, add spatial filtering — never
  move authority to the client to make it cheaper.
- **No reconnection grace.** `onLeave` despawns immediately; a dropped socket
  loses the entity until rejoin. `allowReconnection` is the fix when it matters.
- **The asset catalog is sent whole, as pixels.** `furnitureAssetsLoaded` carries
  every sprite as SpriteData, which is 5.3 MB per join today and grows with the
  art: the road sheet alone added 760 KB, because 305 cells travel as 305 arrays
  of hex strings while the PNG they came from is 4 KB. Two things make it survivable
  and neither is a fix: hex strings compress ~44× (to ~120 KB) — except
  `perMessageDeflate` is off on the transport, so today they do not — and the
  8 MB `maxPayload` is 66 % used, so the art a world may hold is bounded by a
  socket frame. The route out is the one floors and walls already take: served as
  PNG over HTTP, cached with an ETag, and — since a baked sheet is an atlas —
  registered as a texture rather than exploded into pixels, which is what took the
  client from 88.6 MB of heap to 58.9 MB. Furniture and decal art needs a baked
  atlas plus a manifest to go the same way, and that is a bigger change: the
  catalog's `sprite` is where several call sites read a piece's height.
- **Single process.** Matchmaking and state are in-process. Horizontal scale
  needs a Colyseus presence driver; keep rooms shared-nothing so that stays
  possible.
- **Thin automated tests.** Auth, matchmaking and the Mumble protocol have real
  test coverage; the office engine has none, and it is the part where a
  regression is least visible.
- **No progression, no combat.** Levels, stats, monsters and dungeons are
  intended and unbuilt. When they arrive, the rules and the authority go
  server-side and the results sync — exactly like movement and interaction.
