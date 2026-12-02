# Wire protocol and room messages — compatibility spec

Status: specification for the native client. Written 2026-11-26 against `master` at `e830e13b`
(`PROTOCOL_VERSION = 31`). Everything below is a contract the UNCHANGED server already
implements; nothing here asks the server to change.

Revised 2026-11-26 by a completeness review (same commit): added WIRE-42..48, the `command`
routing table (§3.10.1), the wire shapes of `ZoneConfig`, `settingsLoaded` and `spriteRefs`, the
engine bounds of `raceSetup`, the 1009 close and the inflated-size limit, the full 4100 trigger
list, the tile meeting-area token flow and the session teardown order.

Revised again 2026-11-27 by a second completeness review (same commit): added WIRE-49..53
(field binding by name, numeric tolerance in payloads, absent client-side timeouts, `zoneList`
refresh points, state-driven alert chimes); corrected the msgpack integer rule (integers outside
the 32-bit ranges travel as float64 — verified against msgpackr 2.0.6), the `onCreate` line
reference, the `/race` and `/season` argument handling, `arcadeLobbyMode` after start, the
`deleteAsset` reset meaning, the chat input cap, the `meetingRoomMembers` fallback address and the
asynchronous `meetingRoomToken` reply.

Library versions this was read from (and the native client must interoperate with):

| package | version | role |
|---|---|---|
| `@colyseus/core` | 0.18.8 | server room runtime, matchmaker, frame builders |
| `@colyseus/ws-transport` | 0.18.2 | server WebSocket transport (uses `ws`) |
| `@colyseus/shared-types` | 0.18.2 | protocol byte codes, close codes, error codes |
| `@colyseus/sdk` | 0.18.2 | the current client's connection layer |
| `@colyseus/schema` | 5.0.19 | state encoder (server) / reflection decoder (client) |
| `msgpackr` | 2.0.6 | message payload codec on both sides |

File references use these abbreviations:

- `proto` = `shared/src/protocol.ts`, `sync` = `shared/src/schema/officeSync.ts`
- `room` = `client/src/net/room.ts`, `bridge` = `client/src/net/bridge.ts`,
  `gate` = `client/src/ui/versionGate.ts`, `scene` = `client/src/scenes/OfficeScene.ts`
- `sim` = `server/src/rooms/SimRoom.ts`, `idx` = `server/src/index.ts`
- `core:` / `sdk:` / `schema:` / `st:` / `wst:` = the `src/` directory of the packages above under
  `node_modules/.pnpm/…/node_modules/@colyseus/…` (e.g. `core:Room.ts:1879`).

**Verified live** (isolated server on 127.0.0.1:2611, data dir under `native/target/test-data/`,
admin token `nativetest12`, `MOCK=8`, stopped by PID afterwards): the reflection type table and
every field index in §3.9, the join message order in §4.2, the ERROR / close codes for
unauthenticated, bad-bearer, expired-seat and reconnect attempts, the close code for an
unregistered message type, the consented-leave close code, the WebSocket ping cadence and the
Colyseus PING echo. Everything else is read from code and cited.

---

## 1. Purpose and boundaries

This document specifies everything that crosses the **room connection** between a viewer and the
server: how the client finds the server, matchmakes into a zone, opens the WebSocket, authenticates,
receives and decodes the synced world state, exchanges room messages in both directions, and
reacts to every way the connection can end.

In scope:

- The HTTP matchmaking call (`POST /matchmake/joinOrCreate/world`) and the `/health` probe the
  reconnect loop uses.
- The WebSocket framing (Colyseus 0.18 protocol bytes), the msgpack payload codec, and the
  `@colyseus/schema` v5 reflection handshake, full-state and patch encodings — to the byte.
- The synced state tree (`RoomState` and its children) with every field, its index and type.
- Every room message, client→server (59 types) and server→client (34 `'m'` subtypes plus 3
  bare types), with payload, validation and the client's reaction.
- Connection lifecycle: join, ordering, version gate, kick, disconnect, reconnect, zone change.

Out of scope (each has, or will have, its own spec; referenced where they touch the wire):

- How the bearer token is obtained (`/desktop/token`, OIDC, TOTP) — the auth spec. Here the token
  is an input.
- The art routes (`/art/...`, `/assets/tiled/...`, `/tv/...`) and what is drawn — the
  art/render specs. Here only the URLs that arrive in messages are named.
- The meaning of `OfficeLayout` v3 (inside `layoutLoaded`) and of the furniture catalog (inside
  `furnitureAssetsLoaded`) — the layout/catalog spec. Here they are opaque JSON-compatible
  values with a version check.
- LiveKit media, Mumble, Matrix, arcade emulation, the desktop self-updater — consumers of
  messages specified here.
- The agent feed (`/feed`) — a different surface on the same port; the native client never
  speaks it.

Boundary rules that follow from the project contract:

- The client **never decides gameplay**. Everything it sends is a request the server validates
  (`sim` handlers); everything it renders comes from the synced state or a message. No message
  in this spec carries an identity the server trusts: identity is the session (§3.2).
- `PROTOCOL_VERSION` (`proto:111`, value **31**) is the fixed contract. A native build speaks 31.

---

## 2. Feature inventory

Each item is a user-visible or wire-visible behaviour. IDs are stable; later sections refer to
them.

| ID | Behaviour |
|---|---|
| WIRE-01 | Resolve the server HTTP origin from configuration; derive the WS origin by `http→ws`, `https→wss` on the same host and port. |
| WIRE-02 | Authenticate every room join with the bearer token: `Authorization: Bearer <token>` on the matchmake POST and `_authToken=<token>` on the WS URL. |
| WIRE-03 | Matchmake with `POST /matchmake/joinOrCreate/world` and body `{zone, arrive, zonePassword?}`; one room instance per distinct `zone` string. |
| WIRE-04 | Open the WS to `/<processId>/<roomId>?sessionId=…&_authToken=…`, receive `JOIN_ROOM`, acknowledge it with a single `JOIN_ROOM` byte. |
| WIRE-05 | Decode the reflection handshake into a type table and decode all state by reflection (no compiled-in schema). |
| WIRE-06 | Apply the full state (`ROOM_STATE`) that the server sends right after the acknowledgement. |
| WIRE-07 | Apply incremental patches (`ROOM_STATE_PATCH`), sent only when something changed, at most every 50 ms (16.7 ms in a race zone). |
| WIRE-08 | Receive room messages of type `'m'` and dispatch on the payload's `type` field. |
| WIRE-09 | Receive the three bare-typed arcade messages `arcadeSaveData`, `arcadeLobby`, `arcadeLaunch`. |
| WIRE-10 | Send room messages as `ROOM_DATA` frames: string type + msgpack payload (or no payload). |
| WIRE-11 | Protocol version gate: compare `viewerIdentity.protocol` with 31 and raise the update indicator with the correct direction. |
| WIRE-12 | Undecodable-state detection: a synced `dir` outside {0,1,2,3} raises the indicator once and is rendered as 0. |
| WIRE-13 | Classify a failed join: auth → re-sign-in; `forbidden` → fall back to the default zone; anything else (incl. `zone-locked`) → status line only. |
| WIRE-14 | Close code 4100 (kick): show the "Kicked" overlay with a Reload button; never auto-reconnect. |
| WIRE-15 | Any other unexpected end of the connection: "Connection lost — reconnecting…" overlay, poll `GET /health` (first after 1.5 s, then every 2 s), and restart the session when it answers 2xx. |
| WIRE-16 | Transparent SDK reconnection on an abnormal drop (codes 1001/1005/1006/4010) with exponential backoff; against this server it never succeeds and ends in WIRE-15. |
| WIRE-17 | Zone change is a full session restart into the new zone with the "arrive" flag set (`zoneTransition`, portal, zone menu, invite). |
| WIRE-18 | Remember the last zone (`?zone=` > stored last zone > `uponu`) and correct it from `zoneList.current`. |
| WIRE-19 | Join sequence and loading gate: wait for catalog, layout and character sheets (15 s deadline) before the first draw. |
| WIRE-20 | Accept only `layoutLoaded.layout.version === 3`; ignore any other with a console error. |
| WIRE-21 | Asset messages: `providerCapabilities`, `characterSpritesLoaded`, `petSpritesLoaded`, `furnitureAssetsLoaded`, `playerAvatar`, `playerAvatarGone`, including live re-broadcasts. |
| WIRE-22 | Identity and settings: `viewerIdentity`, `settingsLoaded`, `agentToken`. |
| WIRE-23 | Chat: `chat` send/receive with a bubble over the sender, `chatHistory`, `system` lines, `furnitureSay` (bubble + ambient log line). |
| WIRE-24 | Slash commands go to the server as `command {name, args}`; feedback arrives as `system`. |
| WIRE-25 | Avatar movement requests: `playerMove`, `playerWarp`, `playerDir` (held-key edge-triggered), `playerSit`, `playerSitAt`, `setPlayerName`. |
| WIRE-26 | Furniture actions: `actionApproach`/`applianceApproach`; arrivals answered with `actionReady`, `portalOptions`, `tvScreenReady`, `petScores`, `raceRecords`+`raceSeason`. |
| WIRE-27 | Meeting rooms and conference monitors: `meetingRoomMembers`, `meetingRoomLeave`, `meetingRoomToken`, `meetingRoomCreate/List/Delete`. |
| WIRE-28 | Zone administration: `requestZones`, `zoneSetPrivate`, `zoneSetOwner`, `zoneMembers`, `zoneAclAdd/Remove`, `editZone`, `deleteZone`, `setZonePets`, `requestUserList`. |
| WIRE-29 | Zone invites: `zoneInvite` → `zoneInviteSent`; target gets `zoneInvitePrompt`, answers `zoneInviteRespond`, gets `zoneInviteAccepted`; inviter gets `zoneInviteResult`. |
| WIRE-30 | World-wide presence list `onlineUsers`, pushed on join and on every presence change. |
| WIRE-31 | Self-reports `workStatus` and `voiceChannel`, re-sent after every (re)connect. |
| WIRE-32 | Per-account viewer settings writes: `setSoundEnabled`, `setAlwaysShowLabels`, `setCameraFollow`, `setIframeOverlay`, `setAlertVolume`. |
| WIRE-33 | Appearance and gallery: `setCharacter`, `setWarpStyle`, `setHelmet`, `setKartSpec`, `avatarFromTemplate`, `avatarToTemplate`, `deleteAsset`. |
| WIRE-34 | Account: `setPassword` (ends every session of the account, incl. this one, with 4100), `setUsername`, `regenerateAgentToken`. |
| WIRE-35 | Karts and races: `kartBoard`, `kartApproach`, `kartInput` (sent only on change), `useKartItem`, `raceSetup`, `raceStart`, `raceStop`. |
| WIRE-36 | Arcade save games and IPX lobby over the room (`arcadeSave*`, `arcadeLobby*`). |
| WIRE-37 | Synced state consumption: characters/pets/karts maps, race record, `furnitureOn`, `slicks`, `tvScreens`; every state change and every message wakes the renderer, nothing else does. |
| WIRE-38 | Never send an unregistered message type: the production server closes the connection with 4002. |
| WIRE-39 | Liveness: answer WebSocket ping frames (server pings every 3 s, drops after 2 unanswered). |
| WIRE-40 | Messages sent while the socket is not open are buffered (max 10, oldest dropped) by the SDK; in practice they are lost because reconnection never succeeds. |
| WIRE-41 | Tolerated legacy shapes: `furnitureAssetsLoaded.sprites` pixel fallback, `playerAvatar` with `data` instead of `url`, a client handler for `playerSpawned` that the server never sends. |
| WIRE-42 | Tile meeting-area calls: on the first `meetingRoomMembers {source:'tile'}` that lists the own `playerId` under an address `(col,row)` the client was not already in, leave any furniture call (`meetingRoomLeave`) and send `meetingRoomToken {col,row,source:'tile'}`; tear the call down when a roster for that address drops the own id; members whose `col,row` differ from the own entry are shown as "elsewhere" (§4.5). |
| WIRE-43 | Chat command routing: `help`, `admin-site`, `reload`, `matrix` are handled locally and never sent; unknown names and admin-only names for non-admins are refused locally with the client's own wording; only known, permitted registry names reach the server as `command` (§3.10.1). |
| WIRE-44 | Local pseudo-messages never reach the wire: the race HUD's `__sound` action is intercepted by the scene and becomes a local sound toggle plus `setSoundEnabled` (an unregistered type would close the socket, WIRE-38). |
| WIRE-45 | Session teardown on restart: the old room connection is closed deliberately (WS close or `LEAVE_ROOM`) and its close is never classified as a disconnect, before the new session matchmakes (§4.8). |
| WIRE-46 | Client frame size limit: a client message whose WS frame **or** inflated (permessage-deflate) length exceeds 12 MiB makes the server close with **1009**; the client treats it as WIRE-15. Arcade saves above 4 MiB are dropped silently by the server. |
| WIRE-47 | Unknown values are ignored, not errors: unknown `'m'` subtypes, unknown `actionReady.kind` values (the server can send `spawnPoint` and `raceFinish`), unknown payload fields, and the msgpackr `undefined` marker (`D4 00 00`) as an absent field. |
| WIRE-48 | Session-scoped privileges: `viewerIdentity.isAdmin/role/zoneAdmin` and the server's own `client.auth.isAdmin/role` are fixed at join; a global-admin grant/revoke (`/set-admin`, admin panel, OIDC role sync) takes effect only in the next session. Zone ownership and zone-admin grants are re-read from the database by every server gate, so they apply at once server-side while the client's `zoneAdmin` flag stays stale until the next join (§6 item 19). |
| WIRE-49 | Bind synced fields **by name** from the reflection handshake, never by a compiled-in index: unknown fields are decoded (their type is in the handshake) and ignored, fields the handshake lacks read as their zero value (`0`, `''`, `false`, empty collection). A decode error in a frame never ends the session; it raises the WIRE-12 indicator once (§3.9.5). |
| WIRE-50 | Numeric tolerance in `ROOM_DATA` payloads: any msgpack number encoding (positive/negative fixint, `uint8..uint64`, `int8..int64`, `float32`, `float64`) is accepted for any numeric field; integers at or above 2^32 or below -2^31 — all epoch-millisecond timestamps — arrive as **float64** (§3.8). |
| WIRE-51 | No client-side timeouts on the join path: the current client sets none on the matchmake POST, the WS connect or the wait for `JOIN_ROOM`; a hang stays on the "connecting" status until the OS gives up. A native timeout is allowed only as a documented deviation (§4.9). |
| WIRE-52 | `zoneList` refresh points: the list arrives on join, as a reply to `requestZones` (sent when the "space" menu opens) and as a broadcast after the in-room zone messages; nothing else refreshes it, so REST-side zone changes and newly pushed zones stay invisible until one of those happens (§4.10). |
| WIRE-53 | Alert chimes are driven by synced character state: a character whose `folderName` equals the viewer's display name (or any character before the name is known) chimes "done" when `bubble` turns `'waiting'` and "permission" when it turns `'permission'`, gated by `settingsLoaded.soundEnabled` and scaled by `alertVolume` (§3.9.4). |

---

## 3. Contracts

### 3.1 Endpoints, transport, TLS

**Origin (WIRE-01).** `room:10-15`: on the desktop the HTTP origin is the configured server URL;
in the browser it is `window.location.origin`, except a page on port 5173 (Vite dev) targets port
2567 on the same host. The WS endpoint is that origin with the leading `http` replaced by `ws`
(`room:18-20`), so `https://h:p` → `wss://h:p`. The native client is the desktop case: one
configured origin, no Vite special case.

**One port** (`idx:430-497`): Express HTTP, Colyseus matchmaking (`/matchmake/*`), the room
WebSockets and the agent `/feed` all share one listener. The room WS paths are
`/<processId>/<roomId>`.

**TLS.** The server serves HTTPS/WSS iff `cert.pem`+`key.pem` exist (`idx:405-408`); a dev server
generates a self-signed pair. The desktop app keeps a trust-on-first-use store of certificate
fingerprints per host (`desktop/src/certTrust.ts`, file `trusted-certs.json` in userData,
fingerprints `"sha256/<base64>"`) and applies it to all of its HTTP and WebSocket traffic. The
native client must do the same for both the matchmake POST and the WSS upgrade (§5, §7).

**WebSocket server options** (`idx:430-441`, defaults `wst:WebSocketTransport.ts:92-108`):

| option | value | consequence for a client |
|---|---|---|
| `maxPayload` | `MAX_WS_PAYLOAD_BYTES` = 12 MiB (`proto:253`) | enforced by `ws` twice: on the frame's declared length (`ws/lib/receiver.js` `haveLength`) **and** on the inflated message length when permessage-deflate is in use (`receiver.js` `decompress`, `permessage-deflate.js` `inflateOnData`). Either overrun closes the socket with **1009** `Max payload size exceeded` (WIRE-46). Compression therefore buys a client no extra room: the limit is on the message, not on the bytes on the wire. (The comment at `proto:244-252` suggests otherwise; the `ws` 8.21.3 code is the authority.) |
| `perMessageDeflate` | `{ threshold: 4096 }` | server compresses frames ≥ 4 KiB when the client negotiated `permessage-deflate`; the native client SHOULD offer it (the join carries a ~105 KB `layoutLoaded` and a ~360 KB `furnitureAssetsLoaded` frame, sizes before compression; observed) |
| `pingInterval` | 3000 ms (default) | server sends a WS **ping control frame** every 3 s |
| `pingMaxRetries` | 2 (default) | after 2 unanswered pings the server `terminate()`s the socket; the client must auto-answer pings with pongs (WIRE-39) |
| `Encoder.BUFFER_SIZE` | 256 KiB (`idx:428`) | server-side only; no client consequence |

Frames are always **binary** (`ws.send(data, {binary:true})`, `wst:WebSocketClient.ts`); the
browser client sets `binaryType = 'arraybuffer'` (`sdk:transport/WebSocketTransport.ts`).

### 3.2 Authentication on the wire (WIRE-02)

The room authenticates in the room's `onAuth` (`sim:474-500`), which runs when the WebSocket
connects, **not** at matchmaking. Matchmaking always reserves a seat, even with no or a bad token
(verified: `200` with a seat for both).

Two equivalent proofs, evaluated in this order:

1. **Cookie** (browser only): the session cookie on the WS upgrade request
   (`context.headers.get('cookie')`, `sim:479`).
2. **Bearer** (desktop and native): the WS URL query parameter `_authToken=<token>`
   (`wst:WebSocketTransport.ts:44-50` builds `context.token` from it). `sim:490-497` re-prefixes it as
   `Bearer <token>` and checks it against the same session store as the cookie.

The desktop client (`room:111-120`) also puts `Authorization: Bearer <token>` on the matchmake POST
(`sdk:HTTP.ts:492-495`) and sets `credentials: 'omit'`; the matchmake route ignores both (its
default static `onAuth` returns `true`), but the native client sends the header anyway for parity
and for any future server that checks it.

Token shape (observed): 43 characters, `[A-Za-z0-9_-]` (base64url of 32 bytes). The SDK appends
query parameters **without URL-encoding** (`sdk:Client.ts:466-471`); with this alphabet that is
harmless, and the native client must produce the same bytes (or percent-encode only characters
outside that alphabet, which do not occur).

Failure: `onAuth` throws `Error('unauthorized')` → see §3.7 (ERROR 526) and §3.14. The same
message is thrown when the session is valid but the account row no longer exists (deleted).

**There is no anonymous viewer.** The room type is registered with `authRequired: true`
unconditionally (`idx:457`), so the `!this.authRequired` branch of `onAuth` (`sim:475`) and every
"anonymous (open dev)" branch in the handlers (`setPlayerName` with a chosen name, `setCharacter`
keyed by `name`, `can()` returning true when auth is off) is unreachable against this server.
Every joined client has a non-empty `userId`. The native client implements only the signed-in
paths; it never sends `setPlayerName` (the current client sends it only when
`viewerIdentity.userId` is empty, which cannot happen).

**Identity is resolved once per connection** (WIRE-48): `client.auth` (userId, display name,
`isAdmin`, `role`) is computed in `onAuth` and never refreshed while the socket stays open. A
display-name change via `setUsername` updates the avatar name immediately (chat and enter/leave
lines use the avatar name first, `sim:1055-1060`), but race lines (`… called the race off.`,
`… started a … race`) and `arcadeLobby` member names keep using `client.auth.username` until the
next session; an admin grant takes effect "on their next login" (`accountCommands.ts:103`).

After auth, `gateEntry` (`sim:507-527`) may refuse with `Error('forbidden')` (private zone, caller
not owner/zone-admin/ACL/global admin) or `Error('zone-locked')` (password zone, no or wrong
`zonePassword`, caller not admin/zone admin; wrong guesses throttled: 10 failures per 60 s per
`zone:<id>:<user>` key, `server/src/throttle.ts:9-10`, after which even the right password is
answered `zone-locked` until the window passes).

### 3.3 Matchmaking HTTP (WIRE-03)

Request (built by `sdk:Client.ts:417-450`):

```
POST /matchmake/joinOrCreate/world
Accept: application/json
Content-Type: application/json
Authorization: Bearer <token>            (desktop/native)

{"zone":"<zoneId>","arrive":<bool>}      ("zonePassword":"…" only when set; JSON drops undefined)
```

- Room name `world` = `WORLD_ROOM` (`proto:7`). The room type is registered with
  `.filterBy(['zone'])` (`idx:457`): rooms are grouped by the **exact `zone` string** sent. The
  room resolves an unknown or empty zone id to `DEFAULT_ZONE = 'uponu'` (`proto:140`,
  `sim:539`) **inside a separate room instance keyed by the unknown string**. A client must
  therefore only ever send the zone id it means (see WIRE-18 for how the browser client picks it).
- `arrive` (bool): `true` = land at the zone's arrival tile; `false`/absent = resume the stored
  spot for this account and zone, or the arrival tile if none (`sim:713-726`).
- `zonePassword` (string, optional): only read by `gateEntry`.

Success: `200`, `Content-Type: application/json`, body (observed):

```json
{"name":"world","sessionId":"KUISuQhRE","roomId":"E4HHM9bK2","processId":"FvQrTzcjK"}
```

Optional fields the SDK also understands (`st:index.ts:34-42`): `publicAddress` (if present, it
replaces `host:port` in the WS URL), `reconnectionToken`, `devMode`, `protocol`. This server sends
none of them.

Failure: HTTP status = Colyseus error code, JSON body `{"code":<n>,"error":"<message>"}`
(`core:router/default_routes.ts:51`), e.g. `522` `room "…" has been disposed.` (reconnect to a
dead room, observed), `503` while the server shuts down (`default_routes.ts:8-10`), `520` unknown
method. The SDK turns a non-2xx into `ServerError(status, body.message ?? body.error)` and then
`MatchMakeError(message, code)` (`sdk:HTTP.ts:551-558`, `sdk:Client.ts:444-447`). A network failure
(no TCP) becomes an error whose `code` is the OS code (e.g. `ECONNREFUSED`) and whose message is
the fetch error text.

Seat lifetime: a reservation must be consumed by the WS connect within
`COLYSEUS_SEAT_RESERVATION_TIME` = 15 s (`core:Room.ts:68`); otherwise the connect gets ERROR 524
`seat reservation expired.` (observed with an unknown sessionId).

### 3.4 WebSocket connect URL (WIRE-04)

```
ws[s]://<host>[:<port>]/<processId>/<roomId>?sessionId=<sessionId>&_authToken=<token>
```

- Port omitted when 80/443 (`sdk:Client.ts:508-512`), scheme `wss` iff the origin is `https`.
- Query parameter order as the SDK builds it: `sessionId`, then `_authToken` (`sdk:Client.ts:316-322,
  460-471`). Order does not matter to the server (`URLSearchParams`).
- A reconnect attempt (WIRE-16) re-uses the same URL with `reconnectionToken=<token-part>` and
  `skipHandshake=true` set (`sdk:Room.ts:790-793`, `sdk:Connection.ts:71-86`).
- The server parses the room id with `/\/[a-zA-Z0-9_\-]+\/([a-zA-Z0-9_\-]+)$/` on the path
  (`wst:WebSocketTransport.ts:285`). A connect with neither `sessionId` nor a room path is a
  latency probe: the server echoes `[18]` for any message and closes with 1000 after 1 s.
- No subprotocol, no custom headers in the browser (it cannot set them). The native client may
  send `Authorization` on the upgrade too; the server ignores it for rooms.

### 3.5 Frame layer

Every WS message is one frame. Byte 0 = protocol code in bits 0-4, modifier bits in 5-7
(`st:Protocol.ts:13-29, 41-150`):

| code | name | direction | used here |
|---:|---|---|---|
| 10 | `JOIN_ROOM` | S→C handshake; C→S one-byte ack | yes |
| 11 | `ERROR` | S→C | yes (join failures) |
| 12 | `LEAVE_ROOM` | C→S consented leave; S→C asks client to leave | C→S never sent by the current client; S→C not sent by this server |
| 13 | `ROOM_DATA` | both | yes — every room message |
| 14 | `ROOM_STATE` | S→C full state | yes |
| 15 | `ROOM_STATE_PATCH` | S→C patch | yes |
| 16 | `ROOM_DATA_SCHEMA` | deprecated | no |
| 17 | `ROOM_DATA_BYTES` | both | no (handler exists in SDK; server never sends) |
| 18 | `PING` | both, echo | no (server echoes `[18]`, observed 12 ms) |
| 19/20 | `ROOM_INPUT_*` | C→S | no (room never calls `defineInput()`) |
| 21/22 | `ROOM_REQUEST`/`RESPONSE` | request/reply | no |

Modifiers: `TIMED` (0x80) and `UNRELIABLE` (0x40). This room never calls `defineInput()` and has
no `@unreliable` fields, so **no frame from this server carries a modifier**. A native decoder
should still mask with `0x1F` and, for robustness, parse `TIMED` as an 8-byte prefix
`[u32 LE sNow][u32 LE inputSeq]` before the body (`sdk:Room.ts:557-569`).

### 3.6 Primitive encodings (schema codec)

These are the encodings of `@colyseus/schema` (`schema:encoding/encode.ts`, `decode.ts`), used for
the frame headers and for schema fields. All multi-byte integers are **little-endian** (unlike
standard msgpack).

| type | bytes |
|---|---|
| `uint8`/`int8` | 1 byte (two's complement for int8) |
| `uint16`/`int16` | 2 bytes LE |
| `uint32`/`int32` | 4 bytes LE |
| `float32`/`float64` | IEEE-754 LE |
| `boolean` | 1 byte, `0` = false, anything else = true |
| `string` | prefix then UTF-8 bytes: len < 32 → `0xA0\|len`; < 256 → `0xD9 len8`; < 65536 → `0xDA len16LE`; else `0xDB len32LE`. Empty string = `0xA0`. |
| `number` (varint-like) | see below |

`number` encoding (`schema:encode.ts number()`), decoding (`decode.ts number()`):

- `NaN` → encoded as 0; ±Infinity → ±`Number.MAX_SAFE_INTEGER`.
- If the value is not an int32 (`value !== (value|0)`): if `|v| ≤ 3.4028235e38` and
  `|float32(v)| - |v|` differs by < 1e-4 → `0xCA` + float32 LE; else `0xCB` + float64 LE. Note an
  integer above 2^31-1 takes this path too.
- Non-negative int: `< 0x80` → 1 byte; `< 0x100` → `0xCC u8`; `< 0x10000` → `0xCD u16LE`;
  `< 2^32` → `0xCE u32LE`; else `0xCF u64LE`.
- Negative int: `≥ -32` → `0xE0 | (v+32)` (1 byte); `≥ -128` → `0xD0 i8`; `≥ -32768` →
  `0xD1 i16LE`; `≥ -2^31` → `0xD2 i32LE`; else `0xD3 i64LE`.
- Decoder: `< 0x80` positive fixint; `0xCA/0xCB` floats; `0xCC/CD/CE/CF` uint; `0xD0/D1/D2/D3`
  int; `> 0xDF` negative fixint `= -(0xFF - b + 1)`. Any other prefix yields `undefined`.

`stringCheck` (used to decide whether a ROOM_DATA type is a string or a number) is true for
prefix `0xA1..0xBF`, `0xD9`, `0xDA`, `0xDB` — note **`0xA0` (empty string) is not** a string here,
so a message type must never be empty.

### 3.7 Handshake, acknowledgement, error, leave

**JOIN_ROOM (S→C)** (`core:Protocol.ts:51-99`, sent at `core:Room.ts:1879-1892`):

```
[0x0A]
[rtLen u8][reconnectionToken  rtLen bytes UTF-8]       (observed: 9 chars)
[sidLen u8][serializerId     sidLen bytes]             ("schema")
[hsLen number][reflection    hsLen bytes]              (observed: 1901 bytes; 0 when skipHandshake)
then until end of frame: [tag u8][len number][len bytes]   (none from this room)
```

The client stores `reconnectionToken` as `"<roomId>:<token>"` (`sdk:Room.ts:629`).

**Acknowledgement (C→S):** immediately on receiving JOIN_ROOM the client sends the single byte
`[0x0A]` (`sdk:Room.ts:631-633`). Only after this does the server mark the client JOINED, send the
full state, then flush every message it queued during `onJoin` (`core:Room.ts:2263-2277`). Patches
are only sent to JOINED clients (`core:serializer/SchemaSerializer.ts:270`).

**ERROR (S→C)** (`core:Protocol.ts:101-112`): `[0x0B][code number][message string]`. During a
connect the server sends it and then closes the socket (`wst:WebSocketTransport.ts:309-322`).
Observed: unauthenticated or bad bearer → `[0x0B, 0xCD, 0x0E, 0x02, …"unauthorized"]` = 526 then
close **4002**; unknown/expired seat → 524 `seat reservation expired.` then close **4002**; a
reconnect attempt against a room without a held seat → 524 then close **4003**.

**LEAVE_ROOM (C→S):** `[0x0C]` → server closes with **4000** (CONSENTED) (observed). The current
client never sends it: leaving a zone is always a session restart (WIRE-17).

### 3.8 Room messages: ROOM_DATA framing and payload codec (WIRE-08, WIRE-10)

```
[0x0D][type: string (§3.6) | number][payload: one msgpack value]   (payload absent = no bytes)
```

- All types in this world are **strings**. The server registers handlers by string; a message
  for an unregistered type makes the production server **close the socket with 4002 and reason
  `room onMessage for "<type>" not registered.`** (`core:RoomMessages.ts:334-341`; verified).
  (In Colyseus "devMode" it would instead send ERROR 4217; this server does not enable devMode.)
- A payload that fails to unpack also closes with 4002 (`core:RoomMessages.ts:181-197`).
- The receiving side decodes the payload with msgpackr `unpack`, which accepts **standard
  MessagePack** (and msgpackr's own extensions). The native client must send standard msgpack:
  maps with string keys, arrays, nil, booleans, ints, float64, str, bin.

Server→client payloads are packed with `new Packr({ useRecords: false })` (`core:Protocol.ts:13`),
i.e. standard msgpack with two msgpackr quirks a native decoder must handle (verified):

- Objects are written as **map16** (`0xDE` + u16 BE count) even when small.
- A property whose value is `undefined` is written as **fixext1 type 0, data 0** (`D4 00 00`).
  Treat it as "absent". (`null` is `C0` and means null.)
- Non-integers are float64 (`0xCB`, never float32). Integers in **[-2^31, 2^32-1]** use the
  smallest standard form (BE, standard msgpack — not the LE schema codec): `127` → `7F`, `128` →
  `CC 80`, `65536` → `CE 00 01 00 00`, `4294967295` → `CE FF FF FF FF`, `-33` → `D0 DF`, `-40000`
  → `D2 FF FF 63 C0`. Integers **outside** that range are written as **float64**, never as
  `uint64`/`int64`: `4294967296` → `CB 41 F0 00 00 00 00 00 00`, `-3000000000` → `CB C1 E6 5A 0B
  C0 00 00 00`, and every epoch-millisecond timestamp on this wire (`chat.at`,
  `chatHistory[].at`, `meetingRoomCreated.expiresAt`, `meetingRoomList[].createdAt/expiresAt`)
  → `CB …`. `-0` is written `00`. (Verified with msgpackr 2.0.6 `new Packr({useRecords:false})`,
  2026-11-27.) A native decoder must therefore accept any numeric encoding for any numeric field
  and convert to f64 first (WIRE-50); a typed `u64` field that rejects `CB` would drop every chat
  line.
- Strings use the smallest standard form (`A0|len`, `D9`, `DA`, `DB`), lengths in UTF-8 bytes
  (`'x'×40` → `D9 28 …`).
- `Buffer`/`Uint8Array` are `bin` (`C4/C5/C6`). Only `arcadeSaveData.data` carries one.

The current client's SDK packs with `new Packr()` (`sdk:Room.ts:135`), which uses msgpackr's
**record extension** (`D4 72 …` structure definitions, verified: `{col:3,row:4}` →
`d4724092a3636f6ca3726f770304`). That is a property of the JS client, not a contract: the server
unpacks standard maps identically. Native client sends plain maps.

`undefined` in a client payload (e.g. `meetingRoomCreate.password: undefined`) is equivalent to
omitting the key.

Payload-less messages: the current client sends `raceStart`, `raceStop`, `meetingRoomList`,
`requestZones`, `requestUserList` with no payload, and `kartBoard`, `useKartItem`,
`regenerateAgentToken` with `{}`. The server reads neither; either form is fine.

### 3.9 Synced state: schema v5 reflection, full state and patches (WIRE-05..07)

#### 3.9.1 The reflection handshake

The handshake bytes are themselves a schema-encoded instance of a fixed bootstrap schema
(`schema:Reflection.ts`). Field indices of the bootstrap types:

| type | idx | field | type |
|---|---:|---|---|
| `Reflection` (root) | 0 | `types` | array of `ReflectionType` |
| | 1 | `rootType` | number (absent ⇒ 0) |
| `ReflectionType` | 0 | `id` | number |
| | 1 | `extendsId` | number (absent ⇒ no parent) |
| | 2 | `fields` | array of `ReflectionField` |
| `ReflectionField` | 0 | `name` | string |
| | 1 | `type` | string: a primitive name, `"ref"`, `"map"`, `"array"`, `"set"`, `"collection"`, `"stream"`, or `"quantized"` |
| | 2 | `referencedType` | number: child type id for `ref`/collections of schemas, `-1` for a collection of primitives, absent for a primitive field |
| | 3 | `childPrimitive` | string: element type of a primitive collection |
| | 4 | `quantized` | ref `QuantizedDescriptor` (unused here) |
| `QuantizedDescriptor` | 0..3 | `min` float64, `max` float64, `bits` uint8, `mode` uint8 | unused here |

Decoding (`schema:Reflection.ts:decode`): create one class per `ReflectionType`; a type's field
**indices** are its ancestors' fields first (root ancestor first, in listed order), then its own,
numbered consecutively from 0. The root state's type is `rootType` (0 here).

The handshake head as observed: `80 01 FF 01 80 00 02 80 01 0B …` = root field 0 (`types`) ADD →
ref 1; switch to ref 1 (the array); ADD index 0 → ref 2; ADD index 1 → ref 11; … then
`FF 02 80 00 82 03` = ReflectionType ref 2: `id = 0`, `fields` → ref 3; etc.

#### 3.9.2 The type table this server sends (verified)

Type ids depend on server-side registration order. The native client MUST decode them from the
handshake rather than hard-code them; the table is what it will find today and is the fixture to
check against. Field indices are wire indices and are fixed by `PROTOCOL_VERSION` 31.

**type 0 — `RoomState`** (`sync:327-367`)

| idx | field | wire type |
|---:|---|---|
| 0 | `characters` | map → type 1 (`CharacterSync`) |
| 1 | `pets` | map → type 3 (`PetSync`) |
| 2 | `karts` | map → type 4 (`KartSync`) |
| 3 | `race` | ref → type 5 (`RaceSync`) |
| 4 | `furnitureOn` | array of `string` |
| 5 | `slicks` | array of `uint32` |
| 6 | `tvScreens` | map → type 6 (`TvScreenSync`) |

**type 2 — `PawnSync`** (base of 1, 3, 4; `sync:23-32`)

| idx | field | wire type | meaning |
|---:|---|---|---|
| 0 | `id` | int32 | pawn id (also the map key, as a decimal string) |
| 1 | `x` | number | world position, pixels (tile = 16 px) |
| 2 | `y` | number | world position, pixels |
| 3 | `dir` | uint8 | 0 down, 1 left, 2 right, 3 up (`shared/src/office/types.ts:65-70`) |
| 4 | `state` | string | coarse FSM state (domains below) |
| 5 | `controller` | uint8 | 0 NONE, 1 HUMAN, 2 AGENT, 3 PET, 4 RACER (`types.ts:139-151`) |

**type 1 — `CharacterSync` extends 2** (`sync:35-95`)

| idx | field | wire type | meaning |
|---:|---|---|---|
| 6 | `pose` | string | `idle` `walk` `typing` `reading` `coffee` `drink` `sit` |
| 7 | `skin` | string | skin id: `char_<n>` or `pa:<userId>` |
| 8 | `isActive` | boolean | agent working |
| 9 | `reading` | boolean | current tool is a reading tool |
| 10 | `bubble` | string | `''` \| `'permission'` \| `'waiting'` |
| 11 | `bubbleTimer` | number | seconds |
| 12 | `matrixEffect` | string | warp phase `''` \| `'spawn'` \| `'despawn'` |
| 13 | `matrixEffectTimer` | number | seconds into the phase |
| 14 | `warpStyle` | string | warp style id while a phase runs, else `''` |
| 15 | `helmet` | string | helmet id while driving, else `''` |
| 16 | `isSubagent` | boolean | |
| 17 | `folderName` | string | display name / agent owner label |
| 18 | `teamName` | string | |
| 19 | `agentName` | string | |
| 20 | `isTeamLead` | boolean | |
| 21 | `activity` | string | latest activity text |
| 22 | `inputTokens` | uint32 | |
| 23 | `outputTokens` | uint32 | |
| 24 | `afk` | boolean | |
| 25 | `workStatus` | string | `''` `working` `break` `homeoffice` `trip` `away` (`shared/src/timetracking.ts:16`) |
| 26 | `voiceChannel` | string | Mumble channel name, `''` = none |

Character `state`: `idle` `walk` `type` `sit` (`types.ts:37-41`).

**type 3 — `PetSync` extends 2** (`sync:97-121`)

| idx | field | wire type | meaning |
|---:|---|---|---|
| 6 | `kind` | uint8 | 0 dog, 1 cat, 2 bird |
| 7 | `variant` | uint8 | sheet index within the kind (`<kind>_<variant>`) |
| 8 | `frame` | uint8 | animation frame (server-advanced for pets) |
| 9 | `effect` | string | `''` \| `'spawn'` \| `'despawn'` |
| 10 | `effectTimer` | number | seconds |
| 11 | `restLift` | uint16 | px lift while resting on a surface |
| 12 | `scufflePartnerId` | int32 | partner pet id while `state='scuffle'`, else 0 |

Pet `state`: `spawn` `wander` `idle` `sit` `drink` `feed` `talk` `scuffle` `win` `lose`
(`types.ts:215-235`). Pet ids start at 1 000 000; observed player id 2 000 002.

**type 4 — `KartSync` extends 2** (`sync:134-230`)

| idx | field | wire type | meaning / client conversion |
|---:|---|---|---|
| 6 | `heading` | uint16 | hundredths of a radian, 0…628 → `/100` (`scene:applyKart`) |
| 7 | `driverId` | int32 | character id driving, 0 = parked |
| 8 | `lap` | uint8 | |
| 9 | `gate` | uint8 | last gate index |
| 10 | `finished` | boolean | |
| 11 | `sliding` | boolean | |
| 12 | `place` | uint8 | 1-based while racing, else 0 |
| 13 | `lastLapMs` | uint32 | |
| 14 | `bestLapMs` | uint32 | |
| 15 | `totalMs` | uint32 | |
| 16 | `art` | uint8 | index into the vehicle art table |
| 17 | `progress` | uint16 | hundredths of a lap → `/100` |
| 18 | `wrongWay` | boolean | |
| 19 | `vx` | int16 | px/s |
| 20 | `vy` | int16 | px/s |
| 21 | `item` | uint8 | 0 none, 1 boost, 2 shield, 3 oil (`shared/src/office/race/items.ts:29-34`) |
| 22 | `shieldTenths` | uint8 | tenths of a second left |
| 23 | `rescued` | boolean | |
| 24 | `ownerId` | int32 | character the kart belongs to, 0 = nobody |

Kart `state`: `idle` `drive` `fall` (`shared/src/office/race/kart.ts:233,439,468`). `controller` is
0 when parked, 1 when driven (`sim:2505`).

**type 5 — `RaceSync`** (`sync:239-287`)

| idx | field | wire type | meaning |
|---:|---|---|---|
| 0 | `phase` | uint8 | index into `['idle','countdown','racing','done']` (`raceState.ts:39`) |
| 1 | `timerMs` | uint32 | counts down in countdown/results, up while racing |
| 2 | `laps` | uint8 | |
| 3 | `sprint` | boolean | point-to-point stage |
| 4 | `entries` | uint8 | |
| 5 | `finalLap` | boolean | |
| 6 | `recordLapMs` | uint32 | |
| 7 | `recordRaceMs` | uint32 | |
| 8 | `recordLapBy` | string | ≤ 64 chars |
| 9 | `recordRaceBy` | string | ≤ 64 chars |
| 10 | `setupLaps` | uint8 | |
| 11 | `setupBots` | uint8 | |
| 12 | `setupCountdown` | uint8 | seconds |
| 13 | `setupDifficulty` | uint8 | index into `['easy','medium','hard']` (`racerNames.ts:50`) |
| 14 | `gridSlots` | uint8 | |
| 15 | `setupGadgets` | uint8 | bitmask, bit k-1 = `KartItem` k allowed |

**type 6 — `TvScreenSync`** (`sync:299-306`), map key `"col,row"` of the television's anchor tile

| idx | field | wire type | meaning |
|---:|---|---|---|
| 0 | `src` | string | `/tv/<zone>/<col,row>/<hash>` — fetched over HTTP with the bearer |
| 1 | `frameW` | uint16 | |
| 2 | `frameH` | uint16 | |
| 3 | `delays` | array of uint16 | one per frame, ms |

`RoomState.furnitureOn` holds `PlacedFurniture.uid` strings, sorted by the engine; `slicks` holds
`row * cols + col` cells of the current layout.

#### 3.9.3 Encoding of a full state and a patch

`ROOM_STATE` = `[0x0E][body]`, `ROOM_STATE_PATCH` = `[0x0F][body]`. The body is the same grammar
for both (`schema:decoder/Decoder.ts decode()`):

```
body       := op* ( SWITCH op* )*
SWITCH     := 0xFF refId:number        -- following ops apply to the structure with that refId
```

Decoding starts on the root (refId 0). The current structure's kind decides how each op is read.
Each structure keeps a refId → instance table with reference counts; refIds are assigned by the
server when a child is ADDed.

**Op on a schema instance** (`decodeSchemaOperation`):

```
byte b: op = b & 0xC0   (0x80 ADD, 0x00 REPLACE, 0x40 DELETE, 0xC0 DELETE_AND_ADD)
        index = b & 0x3F  (field index; 63 is never assigned because 0xFF is SWITCH)
then, unless op == DELETE:
  primitive field: the value in that type's encoding (§3.6)
  ref/collection field: refId:number; if op has the ADD bit and the next byte is 0xD5 (213 =
       TYPE_ID): TYPE_ID typeId:number selects a subtype (never happens in this tree)
```

The server encodes a changed primitive field with op ADD (`0x80|index`), not REPLACE (observed:
`FF 0C 84 A4 "idle" 86 A4 "idle"` = refId 12, `state='idle'`, `pose='idle'`; and
`FF 0F 96 7A 2A 00 00` = refId 15, `inputTokens` (idx 22) = 10874). Decoders must accept all four
ops. A field index the type does not define = definition mismatch: warn, then skip forward to the
next `0xFF` whose following refId is known (`Decoder.ts skipCurrentStructure`).

**Op on a map** (`decodeKeyValueOperation`):

```
op u8:
  0x0A CLEAR                 → remove every entry (release child refs)
  otherwise index:number; if op has the ADD bit (0x80/0xC0): key:string, remember index→key
                            else key = remembered key for index
  if op has the DELETE bit (0x40/0xC0): release previous child; if op != 0xC0 remove the entry
  unless op == 0x40: value = refId:number [TYPE_ID typeId] (schema children) or a primitive
```

Observed first full state: `0E 80 01 81 02 82 03 83 04 84 05 85 06 86 07 FF 01 80 00 A4 "1000" …`
= root fields 0..6 → refIds 1..7, then map refId 1 ADD index 0 key `"1000"` → child refId.

An ADD that names a refId already bound to the same key is a no-op (no add event): the server
may re-ADD existing entries (observed in the first patch after the full state).

**Op on an array** (`decodeArray`; all arrays in this tree hold primitives):

```
op u8:
  0x0A CLEAR      → empty the array
  0x0F REVERSE    → reverse in place
  0x21 DELETE_BY_REFID / 0x81 ADD_BY_REFID → refId:number (schema children only; never here)
  otherwise index:number, then:
    if op & 0x40: items[index] = hole (unless op == 0xC0); value = none
    unless op == 0x40: value = primitive
    if value present and value != the value that was at index before this op:
       op == 0x80 and items[index] occupied → insert at index (shift right)
       op == 0x60 (DELETE_AND_MOVE)         → remove slot index, then items[index] = value
       else                                  → items[index] = value
at the end of this structure's ops (on SWITCH or end of body): drop all holes (compaction)
```

The server mutates these arrays as follows, and fixtures must cover each: `furnitureOn` by
`pop()` to shrink and index assignment to grow/replace (`sim:2691-2701`); `slicks` by
`splice(0, length, ...new)` when the set changes (`sim:2545`); `delays` by `push` once at
creation (`sim:1219`).

**Reference counting.** Adding a refId to a parent increments its count; DELETE, CLEAR and
replacing a ref decrement; after the whole body is applied, refs at count 0 are removed together
with their children (`ReferenceTracker.garbageCollectDeletedRefs`). A native decoder must do the
same so that a re-used refId in a later patch resolves to a fresh instance.

**Full state on reconnect.** When a `ROOM_STATE` arrives while a tree already exists, the SDK
uses `decodeResync`: apply, then delete every collection entry the full state did not mention
(`sdk:serializer/SchemaSerializer.ts:19-24`). Against this server that never happens (no
successful reconnects), but a decoder that always starts from an empty tree for a new session is
equivalent.

**Cadence (WIRE-07).** The room simulates at 20 Hz (`sim:90`) and patches at the default 50 ms
(`core:Room.ts:57`); a zone whose map has a race track simulates **and** patches at
`RACE_TICK_HZ` = 60 (`shared/src/office/constants.ts:666`, `sim:621-645` (`race` decided at 627)). A patch is only sent
when the encoder has changes (`SchemaSerializer.ts:202-242`): a still zone sends **no frames at
all** (only WS pings). The simulation does not tick while the room has no clients
(`sim:2212-2221`).

The race/non-race rate is decided **once, in `onCreate`** (`sim:627-645`): a map push that turns
a running zone into a track (or back) keeps the old tick and patch rate until the room is
disposed (last client leaves) and recreated. A client must therefore not infer the patch cadence
from the layout; it extrapolates karts from `vx/vy` and the measured patch arrival times.

#### 3.9.4 What the client does with the tree (WIRE-37)

Mirrors `scene:bindState` (`scene:1098-1218`) and `applyChar/applyKart/applyPet`:

- `characters`, `pets`, `karts`: on add, create a render record with target `(tx,ty) = (x,y)`
  and current position snapped to it; on any field change of an entry, re-read **all** its
  fields into the render record; on remove, drop it (and its name label). Map keys are decimal
  id strings; the client uses `Number(key)`.
- Kart: `heading/100` radians, `progress/100` laps, and a receive timestamp per patch (`snapAt`,
  monotonic clock) used to extrapolate with `vx/vy` between patches.
- Character warp: when `matrixEffect` changes to a non-empty value **different from the previous
  one** (including `despawn`→`spawn` within one patch), reseed the local effect timer from
  `matrixEffectTimer`; when it becomes empty, reset the local timer to 0 (`scene:1273-1279`).
- `furnitureOn` add/change/remove: mark furniture dirty (re-resolve which placements are lit).
- `slicks` add/change/remove: copy the whole array.
- `tvScreens` add: copy `{src, frameW||1, frameH||1, delays}`; on change re-copy; on remove
  delete; each marks the TV layer dirty and wakes the renderer.
- `race`: read on demand by the HUD each frame from the decoded tree.
- Every `ROOM_STATE`/`ROOM_STATE_PATCH` and every `'m'` message wakes the render loop
  (`scene:897-899`); nothing else from the network does. This is the hook for the native
  render-on-demand budget.
- `dir` check (WIRE-12): `syncedDir` (`scene:201-205`) accepts only 0-3; otherwise it calls
  `reportStateMismatch("character.dir = <v>")` / `"pet.dir = <v>"` once and uses 0.
- Nested collections: a change inside `TvScreenSync.delays` does not fire the parent entry's
  change callback in the JS SDK. The server only ever fills `delays` once, at creation, and
  replaces the whole `TvScreenSync` when the picture changes, so re-reading the entry on its own
  add/change is sufficient; a native decoder that also re-reads on child changes is equivalent.
- Alert chimes (WIRE-53, `scene:4640-4653`): on every **change** of a character entry (not on its
  add), compare with the previous `{isActive, bubble}` kept per id (seeded on add, deleted on
  remove). The entry is "mine" when the viewer's display name is still empty **or**
  `folderName === viewerIdentity.username` (after a `setUsername`, the locally entered name). Then:
  `bubble` changed to `'waiting'` → play the "done" sound; changed to `'permission'` → play the
  permission sound. Both are silent while `soundEnabled` is false and scaled by `alertVolume`
  (`settingsLoaded`, then the settings UI). Known quirk to reproduce, not fix silently: an agent's
  `folderName` is its owner's **login id**, so an account whose display name differs from its
  login id never hears its own agents; changing that is an owner decision.

#### 3.9.5 Binding fields by name, and decode failures (WIRE-49)

The JS client joins **without** a compiled schema: the SDK builds classes from the handshake and
the scene reads fields by property name (`cs.x`, `ks.heading`, `tv.delays`, …). That is why a
server one protocol ahead or behind still renders mostly correctly behind the version chip
instead of failing. The native decoder must keep that property:

- Build each type's index → (name, wire type) table from the handshake; route decoded values to
  the native record by **name**. The tables in §3.9.2 are what to expect today, not what to
  assume.
- A field the native client does not know is decoded with the type the handshake gives and
  dropped. A field the native client expects but the handshake lacks reads as its zero value.
  A field whose wire type differs from the expected one (e.g. `number` where `uint8` was
  expected) is converted where lossless and otherwise treated as absent and logged once. (The JS
  client has no such check — JavaScript simply stores whatever value arrived — so this is the
  native equivalent of "keep rendering", not an observable to match.)
- A structurally undecodable frame (unknown refId with no recoverable `SWITCH`, truncated
  primitive) is abandoned at that point and the session stays up; the next frame is decoded
  normally. The JS SDK's equivalent is the decoder's skip-to-next-structure with a console
  warning, or an exception thrown out of the socket's message handler — neither closes the room.
  Raising the WIRE-12 indicator (standing `unknown`, §4.4) once on such a frame is a native
  addition the owner may accept; it is not what the JS client does.

### 3.10 Client → server room messages (complete)

All are `ROOM_DATA` with a string type. "Self" = resolved from the session, never from the
payload. Unless stated, a refused or malformed request is **silently ignored** (no reply). The
server handler line is the authority for validation. "Sent by" names the current client's call
site.

| # | type | payload | server validation and effect (`sim` line) | reply | sent by |
|---:|---|---|---|---|---|
| 1 | `chat` | `{text: string}` | ≥ 700 ms since this session's last accepted line, else dropped; text: whitespace runs → one space, trimmed, cut to 200 UTF-16 units; empty → dropped. Logged (ring of 50) and broadcast (1251) | broadcast `chat` | chat box (`scene:5638`); the input is capped at 200 UTF-16 units (`chatUI.ts:54` `maxLength`), the line is trimmed and an empty line is not sent (`chatUI.ts:66-71`); text starting with `/` goes the `command` route instead |
| 2 | `command` | `{name: string, args: string}` — `name` lower-case, no slash; `args` = the remaining words joined by one space. The client first handles `/help` and host commands locally and checks the registry/admin group itself (`client/src/ui/chatUI.ts:211-223`), so only known, permitted names are sent | unknown → `system "Unknown command. Try /help."`; admin-only for non-admin → `system "/<name> is for admins only."`; `race`, `season`, `afk` handled in room, the rest by `accountCommands.ts` (1947, 2023) | `system` lines, possibly `raceRecords`+`raceSeason` | chat box (`scene:5639`) |
| 3 | `playerMove` | `{col: int, row: int}` | `floor(Number())`, must be integers; walk own avatar (1909) | none | click (`scene:2300`) |
| 4 | `playerWarp` | `{col, row}` | same; teleport own avatar if walkable (1921) | none | right-click (`scene:2310`) |
| 5 | `playerDir` | `{dir: 0..3 \| null}` | non-integer or out of range ⇒ `null` (stop) (1931) | none | WASD/arrows, edge-triggered (§4.6) |
| 6 | `playerSit` | `{sit: bool}` | sit/stand own avatar (1940) | none | key C |
| 7 | `playerSitAt` | `{col, row}` | walk to seat and sit (1957) | none | click on seat (`scene:2297`) |
| 8 | `setPlayerName` | `{name: string}` | logged in: name forced to the account display name; anonymous: `cleanName(name,16)` (1984) | none | only for anonymous viewers — unreachable against this server (§3.2); the native client never sends it |
| 9 | `actionApproach` | `{col, row}` (furniture anchor) | integers; walk to an approach tile of that action; unreachable → `system "Can't reach that — walk up to it first."` (1320) | on arrival: see §4.5 | click on action furniture |
| 10 | `applianceApproach` | `{col, row}` | integers; use appliance; failure → same system line (1338) | none | click on appliance |
| 11 | `meetingRoomLeave` | `{col, row, …}` | leave furniture-sourced call keyed `furniture:<col>,<row>` (1352) | broadcast `meetingRoomMembers` if it changed | conference leave |
| 12 | `meetingRoomCreate` | `{col, row, ttlDays?: number, password?: string}` | must be signed in (else `{error:'sign-in required'}`); tile must be a `meetingManager` action (else silent); ≤ 100 active rooms per owner (else `{error:'too many active rooms — close one first'}`); password empty or 8..128 chars (else `{error:'weak password (must be 8-128 characters)'}`); ttl = clamp(floor(ttlDays) or 7, 1, 180) days (1366) | `meetingRoomCreated` | kiosk dialog |
| 13 | `meetingRoomList` | none | signed in (1405) | `meetingRoomList` | kiosk dialog |
| 14 | `meetingRoomDelete` | `{slug: string}` | owner only, else `{slug, error:'not found'}` (1419) | `meetingRoomDeleted` | kiosk dialog |
| 15 | `meetingRoomToken` | `{source: 'tile'\|'furniture', col, row}` (anything but `'tile'` means furniture; the current client also sends the monitor's `name`, ignored) | must be a member of that call; for `tile` the call is the AREA at `(col,row)`, so the client sends the address the roster carried (the canonical anchor) — any tile of a same-named area resolves to the same call; not a member → **silent**; LiveKit not configured → `{…, error:'not-configured'}`; token mint failure → silent (1443). The handler is `async` (the mint is awaited), so the reply is **not ordered** with respect to `'m'` messages and patches sent after the request; key the reply by `(source, col, row)`, never by "the next message" | `meetingRoomToken` | furniture: when a roster first lists the own id (§4.5); tile: WIRE-42 |
| 16 | `requestUserList` | none | signed in; excludes disabled accounts (1497) | `userList` | zone ACL / invite pickers |
| 17 | `requestZones` | none | (1515) | `zoneList` | zone menu |
| 18 | `zoneSetPrivate` | `{id, private: bool}` | capability `zone.managePrivacy` = owner or global admin (1521) | broadcast `zoneList` | zones panel |
| 19 | `zoneSetOwner` | `{id, ownerId: string\|null}` | global admin; target must exist (1535) | broadcast `zoneList` | zones panel ("take") |
| 20 | `zoneMembers` | `{id}` | `zone.managePrivacy` (1556) | `zoneMembers` | zones panel |
| 21 | `zoneAclAdd` | `{id, userId}` | `zone.managePrivacy`; target exists; id normalized (lowercase, printable ASCII) (1562) | `zoneMembers` | zones panel |
| 22 | `zoneAclRemove` | `{id, userId}` | `zone.managePrivacy` (1570) | `zoneMembers` | zones panel |
| 23 | `zoneInvite` | `{id, userId}` | `zone.managePrivacy`; not self; target online else `{targetUserId, error:'not online'}` (1582) | `zoneInviteSent`; target gets `zoneInvitePrompt` | zones panel |
| 24 | `zoneInviteRespond` | `{zoneId, accept: bool}` | signed in; zone exists; accepted only if a matching invite was recorded (1610) | `zoneInviteAccepted` if accepted; owner gets `zoneInviteResult` | invite dialog |
| 25 | `editZone` | `{id, label?: string, arrive?: {col:int,row:int}}` | `zone.edit` = zone admin or global admin (1626); `arrive` kept only if both members are already integers (`Number.isInteger`, no coercion); `label` is `cleanName`d and must then match `^[\x20-\x7e]{1,32}$` (printable ASCII) or the **whole** edit is refused silently, arrive included (`zoneStore.ts:24,329-340`) | broadcast `zoneList` (only on success) | zones panel (`{id, label}`); "set arrival here" (`{id: currentZone(), arrive}`) |
| 26 | `deleteZone` | `{id}` | `zone.delete`; default zone cannot be deleted (1637) | broadcast `zoneList`; that zone's room broadcasts `zoneTransition {zone:'uponu'}` | zones panel |
| 27 | `setZonePets` | `{id, pets: string[] \| null}` | `zone.edit`; strings only, ≤ 256 (1658) | broadcast `zoneList` | pets panel |
| 28 | `workStatus` | `{status: WorkStatus}` | must be one of the six values `''`, `working`, `break`, `homeoffice`, `trip`, `away` (`timetracking.ts:16-23`); `''` is valid and stored (shows no glyph); expires after 5 min without a re-report (`sim:96`) | none (shows in state) | desktop time tracking: sends `''` when the time clock is not configured (`scene:3183`); the reconnect re-send (WIRE-31) only happens for a non-empty status |
| 29 | `voiceChannel` | `{name: string}` | `cleanName(name, 32)`; empty clears (1698) | none (state + `onlineUsers`) | desktop Mumble |
| 30 | `setSoundEnabled` | `{enabled: bool}` | signed in; stored per account (1716) | none | settings, race HUD speaker |
| 31 | `setAlwaysShowLabels` | `{enabled}` | (1790) | none | settings |
| 32 | `setCameraFollow` | `{enabled}` | (1794) | none | settings |
| 33 | `setIframeOverlay` | `{enabled}` | (1801) | none | settings |
| 34 | `setAlertVolume` | `{volume: number}` | non-finite → 1, else clamp 0..1 (1805) | none | settings |
| 35 | `setCharacter` | `{skin: string, name?: string}` | `''` = unpin; else must match `^char_\d+$` and exist (1814) | none | skin swatches |
| 36 | `setWarpStyle` | `{style: string}` | must be a `WARP_STYLES` id (`shared/src/office/effects.ts:189`) (1752) | none | settings |
| 37 | `setHelmet` | `{helmet: string}` | must be a `HELMETS` id (1784) | none | settings |
| 38 | `setKartSpec` | `{spec: string}` | must be a `KART_SPECS` id (`kartSpec.ts:52`) (1778) | none | race HUD |
| 39 | `avatarFromTemplate` | `{templateId: string}` | known `char_<n>` (1865) | broadcast `playerAvatar` | avatar editor |
| 40 | `avatarToTemplate` | `{name: string}` | capability `gallery.edit` (global admin); name `cleanName(…,16)` (1879) | asset re-broadcast (`characterSpritesLoaded`) in every room | avatar editor |
| 41 | `deleteAsset` | `{assetType: 'character'\|'pet', name: string}` | `gallery.edit` (1991); `assetType` must be one of `ASSET_TYPES` = `['character','pet']` (`assetOverrides.ts:36`); only a stored override row is deleted, so for a **bundled** id (`char_0..5`, `dog_0`, `cat_1`, `bird_0`, …) this is "reset to the bundled art", and for a user-added `char_<n>` it removes the skin (agents pinned to it are re-skinned, `sim:2143-2147`); no row → nothing happens, no broadcast | asset re-broadcast in every room (only when a row was deleted) | character editor "reset" (`scene:637,649`), gallery delete (`scene:3593`) |
| 42 | `setPassword` | `{password: string}` | 6..128 chars (`userStore.ts:17-19,70`); deletes all sessions and kicks (4100) every connection of the account, this one included (1834) | close 4100 | settings |
| 43 | `setUsername` | `{username: string}` | control chars stripped, `cleanName(…,32)` (1847, `userStore.ts:204`) | none (avatar name changes in state) | settings |
| 44 | `regenerateAgentToken` | `{}` | signed in (1857) | `agentToken` | settings |
| 45 | `portalGo` | `{zone: string}` | must be a known zone other than this one; removes own avatar (1967) | `zoneTransition {zone}` | portal picker |
| 46 | `kartBoard` | `{}` | get in/out of a kart in reach (1724) | none | key E |
| 47 | `kartApproach` | `{kartId: int}` | integer (1735); the engine refuses unless the kart exists, is free, is **owned** by the caller's pawn (`KartSync.ownerId == playerId`) and the caller is not already driving; if within reach it boards at once, else walks next to it and boards on arrival (`officeState.ts:2205-2240`) | none | double-click a kart (only offered on the own kart) |
| 48 | `kartInput` | `{throttle: -1\|0\|1, steer: -1\|0\|1}` | anything else ⇒ 0 (`officeState.ts:1219-1224`) (1743) | none | driving keys, on change only |
| 49 | `useKartItem` | `{}` | (1769) | none | Space while driving |
| 50 | `raceSetup` | `{laps?, bots?, countdownSec?, difficulty?, gadgets?: int[]}` (a patch: only present keys change) | in a track zone, caller has a pawn; **ignored entirely unless the race phase is `idle`** (`officeState.ts:1272`). Engine rules (`officeState.ts:1271-1305`, `constants.ts:680-685`): `laps` = clamp(floor(Number) or 1, 1, 30); `bots` = clamp(floor(Number) or 0, 0, grid slots); `countdownSec` must be one of 3, 5, 10, anything else becomes 5; `difficulty` must be `easy`/`medium`/`hard`, anything else becomes `medium`; `gadgets` is filtered to the known `KartItem` kinds 1-3 in table order (an empty array disables all) | none (state `race.setup*`) | race HUD: `laps ± 1`, `bots ± 1`, `difficulty`, `countdownSec`, `gadgets` = the whole new list on each toggle (`raceHud.ts:461-483`) |
| 51 | `raceStart` | none | track zone, idle phase; `system` refusal otherwise (1311) | broadcast `system` start line | race HUD |
| 52 | `raceStop` | none | non-idle phase (1303) | broadcast `system "<user> called the race off."` | race HUD |
| 53 | `arcadeSaveGet` | `{game: string}` | known game (`arcadeSaveRoom.ts:23`) | `arcadeSaveData` | arcade |
| 54 | `arcadeSavePut` | `{game, data: bin}` | known game; `data` must decode as bytes (msgpack `bin`) (`:29`); empty or larger than `ARCADE_SAVE_MAX_BYTES` = 4 MiB is dropped silently (`arcadeSaveStore.ts:18,28-31`) | none | arcade |
| 55 | `arcadeSaveReset` | `{game}` | (`:37`) | none | arcade |
| 56 | `arcadeLobbyJoin` | `{game, cabinet: "col,row"}` | multiplayer game; cabinet `^-?\d+,-?\d+$` (`arcadeLobby.ts:93`); first joiner creates the match and is host (mode `dm`, `max = game.maxPlayers ?? 4`); cabinet busy with another game or already started → `{cabinet, busy:true, reason, game}` to the joiner; match **full → silent** (no reply) | `arcadeLobby` to every member | arcade |
| 57 | `arcadeLobbyLeave` | `{cabinet}` | caller must be a member of that cabinet's match (`:129`). Host before start → match dissolved, `{cabinet, closed:true}` to **every** member incl. the host; other member before start → removed, the rest get `arcadeLobby`; after start → removed silently. Disconnecting has the same effect (`onLeave`) | see validation | arcade |
| 58 | `arcadeLobbyMode` | `{cabinet, mode: 'dm'\|'coop'}` | host only, and only **before** the match started (`:135-140`); any `mode` other than `'coop'` becomes `'dm'` | `arcadeLobby` to every member | arcade |
| 59 | `arcadeLobbyStart` | `{cabinet}` | host only, ≥ 2 members (`:142`) | `arcadeLaunch` to each member | arcade |

`cleanName(input, max)` (`proto:257-265`): non-string → `''`; whitespace runs → one space; trim;
cut to `max` UTF-16 units; drop a trailing lone high surrogate.

#### 3.10.1 `command` names (WIRE-24, WIRE-43)

The registry is `COMMANDS` in `shared/src/commands.ts:32-120`; `findCommand` lower-cases and
strips one leading `/`. The chat box (`client/src/ui/chatUI.ts:211-223`) splits `/<name> <args…>`
on whitespace and decides locally, in this order:

1. `help` → local help list (filtered by `isAdmin`), never sent.
2. Host commands, never sent (`scene:5645-5678`): `admin-site` (admins: open the admin page;
   others: local line `/admin-site is for admins only.`), `reload` (local line `Reloading…`, then
   restart), `matrix [@user:server]` (open the Matrix panel; local usage line on a malformed id;
   `Still connecting — try again in a moment.` before `viewerIdentity`).
3. Not in the registry → local line `Unknown command: /<name>. Try /help.` (note: a different
   string from the server's `Unknown command. Try /help.`).
4. `admin` group and viewer not admin → local line `/<name> is for admins only.`
5. Otherwise send `command {name: <registry name>, args}`.

So the only names that reach the server are `race`, `season`, `afk`, `users` (group `user`) and
`add`, `delete`, `set-admin`, `remove-admin`, `kick` (group `admin`). `race`, `season`, `afk` are
answered by the room (`sim:2023-2058`). The server re-splits `args` on whitespace after trimming
(`sim:2025`), so the client's single-space join is not load-bearing. Room commands, exactly:

- `/race` — no track in this zone → `system "There is no race track in this zone."`. Else
  `args[0] === 'stop'` → abandon the race and **broadcast** `system "<auth username> called the
  race off."` **without any phase check** (unlike the `raceStop` message, which is ignored while
  idle — so `/race stop` in an idle zone still prints the line). Else a non-idle phase →
  `system "A race is already under way."`; `args[0]` present and not `easy|medium|hard` →
  `system "Difficulty is easy, medium or hard."`; a difficulty sets `setupDifficulty` first; then
  the configured race starts exactly as `raceStart` does (same start line, same "Nobody is in a
  kart" refusal).
- `/season` — no track → the same "no race track" line; else `raceRecords` then `raceSeason` to
  the caller only.
- `/afk` — toggles; `system "You are now afk — move or run /afk to clear it."` or `"afk
  cleared."`; the synced `afk` field changes. Silent if the caller has no pawn.

The rest are answered by `accountCommands.ts`, whose replies are `system` lines to the caller
only (`/delete` also disowns the deleted user's zones without broadcasting `zoneList`, WIRE-52). Side effects visible on the wire: `/kick` and `/delete` close
the target's sessions with 4100 everywhere; `/delete` and `/kick` of oneself are refused with a
`system` line.

Capabilities (`server/src/permissions.ts`): global admins may do everything; `zone.edit`/
`zone.delete` need zone-admin of that zone; `zone.managePrivacy` needs ownership; `zone.setOwner`
and `gallery.edit` need global admin.

Message types the server does **not** register and the native client must never send
(WIRE-38): anything not in the table, including the retired `saveAvatar`, `saveAsset`,
`setZoneNpc`, `meetingRoomJoin`, `loadLayout`, `saveLayout`, `saveLayoutAs`, `deleteLayout`,
`requestLayouts`, `createZone`, `setZoneAdmin` (zone-admin grants are REST only, `sim:1650-1655`)
(`proto:37-49`, `sim:1243-1246, 1510`), and the client-internal pseudo-type `__sound` that
`raceHud.ts:466` hands to the scene (WIRE-44, `scene:2726-2738`). The current client still
contains a dead `saveAvatar` reference in a comment/option type (`editor/CharacterCreator.ts:23`);
it is not a call site, and a native port must not resurrect it (avatar art is saved over HTTP,
`POST /art/avatar`).

### 3.11 Server → client messages of type `'m'` (complete)

Every one is `ROOM_DATA` type `'m'` with a map payload whose `type` field selects the subtype
(WIRE-08). Unknown subtypes are passed to the asset bridge, which ignores them.

| # | `type` | fields | when (`sim` line) | client reaction (`scene` unless noted) |
|---:|---|---|---|---|
| 1 | `providerCapabilities` | `readingTools: string[]`, `subagentToolNames: string[]` | join (669) | set tool classification (`bridge:72-74`) |
| 2 | `characterSpritesLoaded` | `characters: [{id, data}]`, `bundledIds: string[]` where `data` = `{name?, spec?, url, artFrame:{w,h}, …}` (pixel rows instead of `url` only for art the server cannot address) | join; re-broadcast on asset change (2138) | remember `bundledIds`; fetch each `url` (bearer), register sheet with `artFrame` (fallback 16×32); replace the gallery; re-apply zone avatars; resolve the "characters" loading step (`bridge:75-88`) |
| 3 | `petSpritesLoaded` | `dogs`, `cats`, `birds`: arrays of `{name, url, artFrame, petConfig?, spec?}` | join; re-broadcast | fetch sheets as `dog_<i>`, `cat_<i>`, `bird_<i>` (`bridge:103-114`) |
| 4 | `furnitureAssetsLoaded` | `catalog: object[]`, `spriteRefs: {id → {img: string, x, y, w, h}}` where `img` is a path relative to `/assets/tiled/` (the baked atlas image for most ids, a single file for the rest; fetched as `GET <origin>/assets/tiled/<img>` with the bearer, `render/sprites.ts:566-586`, `server/src/assets.ts:53-68`), `sprites: {id → SpriteData}` (only ids without an image) | join; re-broadcast (gallery edit, or a furniture tileset changed on disk — `assets.ts:168`) | rebuild catalog; mark furniture dirty; resolve "catalog" step; rebuild statics if decals exist and loading finished (`scene:1026-1043`) |
| 5 | `layoutLoaded` | `layout: OfficeLayout` (must be `version: 3`), `force: true` | join (pre-encoded, `sim:1125-1132`); broadcast when a map is pushed (1195-1200) | version 3 → rebuild local layout model and continue; other version → console error, ignore (`bridge:121-137`) |
| 6 | `zoneList` | `zones: ZoneConfig[]`, `current: string` (the zone id this room RESOLVED, which differs from the requested id for an unknown one). Each `ZoneConfig` on the wire (`zoneStore.ts:369-389`): `id`, `label`, `arrive: {col,row}` or undefined, `cols`/`rows` number or undefined, `pets: string[] \| null` (null = all variants), `locked: bool` (a zone password exists), `ownerId: string` or undefined, `private: bool` — undefined members arrive as the `D4 00 00` marker. Order: the default zone first, then by creation time, then label (`zoneStore.ts:275-280`). The list is unfiltered: private and locked zones are listed | join; `requestZones`; broadcast in the room that handled a successful `zoneSetPrivate`, `zoneSetOwner`, `editZone`, `deleteZone`, `setZonePets` (1146, 1188) — and only there (WIRE-52, §4.10) | store list; store `current` as last zone (WIRE-18); re-render switcher (`scene:3622-3637`) |
| 7 | `chatHistory` | `messages: [{from, text, at, ambient?}]` (≤ 50) | join (675) | add to chat log |
| 8 | `meetingRoomMembers` | `source: 'furniture'\|'tile'`, `col`, `row`, `video: bool`, `members: [{id, name, col?, row?}]` — `name` is the pawn's `folderName` or `'Guest'`; `col,row` per member only for tile-area members; `video` is `true` whenever the action cannot be found; a roster whose last member left is sent once with `members: []` and the call then ceases to exist (no roster on later joins). Fallback address: a NAMED tile call whose canonical anchor no longer resolves (e.g. the map was pushed without that area) is addressed `source:'furniture', col:0, row:0` (`sim:884-904`) — a native client must not start a conference for it unless it is actually approaching a monitor anchored at (0,0) | join (one per active call); every membership change (884) | `tile` → meeting-area logic (WIRE-42, §4.5: token request on entry, "elsewhere" list from members' `col,row`); `furniture` → conference logic: when this player appears in a call it is approaching, send `meetingRoomToken`; when removed, tear the call down (`scene:4184-4203`) |
| 9 | `onlineUsers` | `users: [{userId, name, zone, zoneLabel, isAdmin, voice}]`, sorted by name then id | join (to signed-in viewers); coalesced on any presence change (1163) | replace online list |
| 10 | `playerAvatar` | `id: 'pa:<userId>'` + entry `{name, spec, url, artFrame}`; legacy: `{id, data}` | join (each avatar present, then own to all); avatar saved over HTTP; `avatarFromTemplate` (876) | fetch sheet, upsert template, remember it to re-apply after gallery reloads; refresh own preview (`bridge:89-97`) |
| 11 | `playerAvatarGone` | `id` | last session of that user left the zone (795) | drop template and sheet |
| 12 | `system` | `text` | many (see §3.12) | system line in chat |
| 13 | `viewerIdentity` | `userId, username, isAdmin, role ('admin'\|'user'), zoneAdmin, agentToken, characterSkin: string\|null, playerSkin: string\|null, playerId: number, version: string, protocol: number` | join (736) | §4.4; `checkProtocol` (WIRE-11); status `connected · <version>` |
| 14 | `settingsLoaded` | `soundEnabled: bool` (default true), `alwaysShowLabels: bool` (false), `alertVolume: number 0..1` (1), `cameraFollow: bool` (true), `iframeOverlay: bool` (false) — each field falls back to its default independently (`appStore.ts:47-55,390-400`); `warpStyle`: one of `matrix` (default) `beam` `phoenix` `implode` `smoke` `fold`; `helmet`: `''` (derive from own sheet, default) or `<shell>-<pattern>` from `HELMETS`; `kartSpec`: `balanced` (default) `sprinter` `gripper` | join (760) | apply settings |
| 15 | `agentToken` | `token` | `regenerateAgentToken` | update settings field |
| 16 | `chat` | `from, text, id: number\|null, at: ms` | broadcast | chat line; bubble over character `id` if number (`scene:5702-5707`) |
| 17 | `furnitureSay` | `col, row, text, from` | a talking object speaks (2361) | bubble over furniture anchor; ambient chat line from `from` (trimmed, ≤ 32, default `Talking object`) (`scene:5725-5735`) |
| 18 | `zoneTransition` | `zone` | `portalGo`; zone deleted (401) | WIRE-17 |
| 19 | `portalOptions` | `zones: [{id, label}]` (all other zones) | arrival at a portal (2325-2331) | show destination picker → `portalGo` |
| 20 | `actionReady` | `kind`, `col`, `row`, `url?` (iframe only) | arrival at a click action other than meetingRoom/raceRecords/petScores/toggle/tvScreen/portal (2333-2339). Click actions are every `Action` kind except `appliance`, `talkingObject`, `raceGate`, `raceStart` (`furnitureCatalog.ts:283-290`), so besides the four handled kinds the server can also send `spawnPoint` and `raceFinish` | `arcade` → arcade UI; `timeClock` → time clock; `meetingManager` → `meetingRoomList` request; `iframe` → open URL; **any other kind is ignored** (WIRE-47) |
| 21 | `tvScreenReady` | `ticket: string`, `showing: bool` | arrival at a television, signed in (2311-2323) | open TV dialog with ticket (upload is HTTP, other spec) |
| 22 | `petScores` | `zone`, `rows: [{pet, name, wins, losses}]` | arrival at a `petScores` board (2295-2300) | open leaderboard |
| 23 | `raceRecords` | `zone, label, rows: [{laps, lapMs, lapBy, raceMs, raceBy}]` | arrival at timing screen; `/season` (994) | store as pending (shown with the next `raceSeason`) |
| 24 | `raceSeason` | `zone, label, rows, championship`: rows are `{userId, name, points, starts, wins, bestPlace, tracks}` | same, always right after `raceRecords` (972) | open race board |
| 25 | `zoneMembers` | `id, owner: {userId,name,isAdmin}\|null, admins: […], acl: […]` | `zoneMembers`, `zoneAclAdd/Remove` | render members |
| 26 | `userList` | `users: [{userId, name, isAdmin}]` | `requestUserList` | autocomplete |
| 27 | `zoneInviteSent` | `targetUserId, error?: 'not online'` | `zoneInvite` | feedback |
| 28 | `zoneInvitePrompt` | `fromUserId, fromName, zoneId, zoneLabel` | someone invited this user (cross-room) | confirm dialog → `zoneInviteRespond` (`scene:4119-4129`) |
| 29 | `zoneInviteAccepted` | `zoneId` | accept recorded | `goToZone(zoneId)` |
| 30 | `zoneInviteResult` | `accepted, byName, zoneLabel` | to the zone's **owner** (not the inviter — a global admin who invited into a zone they do not own hears nothing; an ownerless zone sends it to nobody), wherever they are (`sim:1610-1624`, `sim:344-352`) | system line "<byName> joined “<label>”." / "declined your invite to “<label>”." |
| 31 | `meetingRoomCreated` | `slug, expiresAt` \| `error` | `meetingRoomCreate` | show link / error |
| 32 | `meetingRoomList` | `rooms: [{slug, label, createdAt, expiresAt, hasPassword, expired}]` | `meetingRoomList` | dialog (ignored when no kiosk is pending) |
| 33 | `meetingRoomDeleted` | `slug, error?` | `meetingRoomDelete` | update dialog |
| 34 | `meetingRoomToken` | `source, col, row, url, token, room, video` \| `source, col, row, error:'not-configured'` | `meetingRoomToken` | connect LiveKit (media spec) |

Never sent by this server but handled by the client (WIRE-41): `playerSpawned {playerId}`
(`scene:926-935`). The native client need not implement it.

### 3.12 Other server → client messages

| type | payload | when |
|---|---|---|
| `arcadeSaveData` | `{game: string, data: bin \| null}` | reply to `arcadeSaveGet`; the client resolves a pending load, or `null` after **8 s** (`scene:2008-2021`) |
| `arcadeLobby` | `{cabinet, game, mode, members: string[], host: string, youAreHost: bool, max: number, started: bool}` \| `{cabinet, closed: true}` \| `{cabinet, busy: true, reason: 'running'\|'othergame', game}` | lobby changes (`arcadeLobby.ts:51-73,101-106`) |
| `arcadeLaunch` | `{cabinet, game, alias: "ar-<12 hex>", nodes: number, mode: 'dm'\|'coop', host: bool, iceServers: [{urls: string[]}, {urls: string[], username: string, credential: string}?]}` — STUN entry only if STUN/TURN is configured, TURN entry only with a TURN secret; may be `[]` (`arcadeTurn.ts:55-79`) | host started the match (`arcadeLobby.ts:151-159`); a started match sends nothing further to its members |

`system` lines the room emits (exact strings, `<n>` = display name): `<n> entered the zone.` /
`<n> left the zone.` (deduplicated per account across tabs); `Can't reach that — walk up to it
first.`; `Unknown command. Try /help.`; `/<cmd> is for admins only.`; `You are now afk — move or
run /afk to clear it.` / `afk cleared.`; race lines (`There is no race track in this zone.`, `A race
is already under way.`, `Difficulty is easy, medium or hard.`, `Nobody is in a kart — get in one
first (E).`, start/record/finish/championship lines, `sim:2591-2675`); plus the account command
outputs in `server/src/rooms/accountCommands.ts`.

### 3.13 Close codes and error codes (WIRE-13..16)

WebSocket close codes the client can see (`st:Protocol.ts` `CloseCode`, `shared/src/commands.ts:18`):

| code | meaning here | current client behaviour |
|---:|---|---|
| 1000 | normal closure | nothing (treated as intentional) |
| 1001, 1005, 1006, 4010 | abnormal drop / going away / network offline | SDK reconnection (WIRE-16), then 4003 → WIRE-15 |
| 4000 | consented leave | WIRE-15 unless leaving intentionally |
| 4001 | server shutdown (graceful, e.g. SIGTERM; `core:Room.ts:802-807`) | WIRE-15 |
| 4002 | error: join refused after ERROR, unregistered message, bad payload | during join: the join promise rejects (§3.14); after join: WIRE-15 |
| 4003 | failed to reconnect | WIRE-15 |
| 1009 | message too big: a client frame or its inflated payload exceeded 12 MiB (`ws` receiver, WIRE-46) | not a reconnect code in the SDK → `onLeave(1009)` → WIRE-15 |
| 4100 | `KICK_CLOSE_CODE`, reason `"kicked"` (`sim:314-319`). Sent to **every** connection of the account, in every zone, on: admin `/kick`; admin `/delete` of the account; own `setPassword`; admin password reset, disable or delete via the admin REST API (`adminApi.ts:151,171,194`) | WIRE-14 |

Error codes in ERROR frames and matchmake responses (`st:Protocol.ts` `ErrorCode`): 520 no
handler, 521 invalid criteria, 522 invalid room id, 523 unhandled, 524 expired, 525 auth failed,
526 application error, 4217 invalid payload (devMode only). A room `onAuth`/`onJoin` throw without
a code arrives as **526** with the thrown message (`core:Room.ts:1849-1858`): `unauthorized`,
`forbidden`, `zone-locked`.

### 3.14 Join error classification (WIRE-13)

From `room:57-88` and `scene:1052-1096`, applied to the rejected join (message compared
lower-cased, substring):

1. message contains `zone-locked` → not an auth error. Falls to (4).
2. message contains `forbidden` → if the requested zone ≠ `uponu`: store `pa-last-zone = uponu`,
   set `?zone=uponu`, restart the session (status `that zone is private — returning to the
   default zone…`). If it already was `uponu`: status `this zone is private` and an alert
   `This zone is private — ask its owner to add you to the access list or invite you in.`
3. auth error = `code == 525` or `code == 401` or message contains `unauthorized` or `onauth`
   (and not 1./2.) → desktop/native: status `session expired — signing in…`, delete the stored
   token, show the sign-in screen, then restart the session. Browser: redirect to `<origin>/`.
4. anything else (incl. `zone-locked`, network errors, 5xx) → status `connection failed:
   <message>`; **no retry and no prompt**.

### 3.15 Constants and timings

| constant | value | source |
|---|---|---|
| `PROTOCOL_VERSION` | 31 | `proto:111` |
| room name | `world` | `proto:7` |
| default zone | `uponu` | `proto:140` |
| zone id shape (client) | `^[a-z0-9-]{1,32}$` | `scene:238-240` |
| max WS frame | 12 MiB | `proto:253` |
| deflate threshold | 4096 B | `idx:440` |
| sim tick | 20 Hz; race zones 60 Hz | `sim:90`, `constants.ts:666` |
| patch interval | 50 ms; race zones 16.67 ms | `core:Room.ts:57`, `sim:645` |
| seat reservation | 15 s | `core:Room.ts:68` |
| WS ping | every 3000 ms, drop after 2 missed | `wst:WebSocketTransport.ts:103-109` |
| chat min interval | 700 ms per session | `sim:1253` |
| chat text cap | 200 chars after whitespace collapse | `sim:1254` |
| chat history | 50 lines | `sim:1050-1053` |
| work status TTL | 5 min (desktop re-reports every 60 s) | `sim:96` |
| player spot checkpoint | 5 s | `sim:101` |
| loading deadline | 15 000 ms | `scene:233` |
| reconnect overlay poll | first after 1500 ms, then every 2000 ms | `scene:5157-5180` |
| SDK reconnection | `maxRetries 15`, delay = clamp(2^n × 100 ms, 100, 5000), `minUptime 5000 ms`, buffer 10 messages | `sdk:Reconnection.ts` |
| arcade save load timeout | 8000 ms | `scene:2017` |
| meeting room TTL | 1..180 days, default 7 | `sim:1394` |
| meeting room password | 8..128 chars | `meetingRoomStore.ts:42`, `userStore.ts:19` |
| account password | 6..128 chars | `userStore.ts:17-19` |
| zone password throttle | 10 fails / 60 s | `throttle.ts:9-10` |
| meeting rooms per owner (active) | 100 | `meetingRoomStore.ts:37` |
| arcade save max | 4 MiB (larger silently dropped) | `arcadeSaveStore.ts:18` |
| arcade lobby default max players | 4 (`game.maxPlayers ?? 4`); start needs ≥ 2 | `arcadeLobby.ts:117,144` |
| race setup | laps 1..30 (default from engine), countdown ∈ {3,5,10} (default 5), difficulty `easy`/`medium`/`hard` (default `medium`), bots 0..grid slots | `constants.ts:680-685`, `racerNames.ts:53` |
| zone label | `cleanName` then `^[\x20-\x7e]{1,32}$` | `zoneStore.ts:24` |
| setPets list cap | 256 strings | `sim:1664` |
| `MAX_NAME_LEN` (voice channel, zone label) | 32 | `proto:242` |
| template name (`avatarToTemplate`) | `cleanName(…, 16)` | `sim:1899` |
| KICK reason string | `kicked` | `sim:317` |
| chat input cap (client) | 200 UTF-16 units, trimmed, empty not sent | `chatUI.ts:54,66-71` |
| msgpack integer range written as int | [-2^31, 2^32-1]; outside → float64 | msgpackr 2.0.6 (§3.8) |
| client-side join timeouts | none (matchmake, upgrade, `JOIN_ROOM`) | §4.9 |
| `ASSET_TYPES` (`deleteAsset`) | `character`, `pet` | `assetOverrides.ts:36` |

---

## 4. State machines and ordering rules

### 4.1 Session lifecycle

```
            ┌────────────── start session(zone, arrive) ──────────────┐
            v                                                         │
 MATCHMAKE ──POST ok──> CONNECT ──JOIN_ROOM──> JOINED ──(close)──┐    │
   │ error                │ ERROR+close           │              │    │
   v                      v                       │ 'm' zoneTransition / own navigation
 CLASSIFY (§3.14) <───────┘                       │ (leavingIntentionally=true) ──> restart(new zone)
   │ forbidden → restart(uponu)                   v
   │ auth → re-sign-in → restart       CLOSE CLASSIFY:
   │ other → FAILED (terminal)           4100 → KICKED (terminal until user reload)
                                          1000 or intentional → nothing
                                          1001/1005/1006/4010 and uptime ≥ 5 s → SDK RECONNECTING
                                          otherwise → DISCONNECTED
 SDK RECONNECTING: retry WS with reconnectionToken; each failure → next delay; 15 failures or a
   4003 close → DISCONNECTED (this server never re-admits; see 4.7)
 DISCONNECTED: overlay "Connection lost — reconnecting…", poll /health → 2xx → restart(same zone,
   arrive=false)
```

"Restart" is a complete new session: all decoded state, sheets and UI state of the world are
discarded and the flow begins again at MATCHMAKE (the Electron client reloads the page via
`reloadApp()`).

### 4.2 Join order (what waits for what)

1. `POST /matchmake/...` → seat.
2. WS connect; the server runs `onAuth` then `onJoin` (`core:Room.ts:1666-1858`). Every message
   `onJoin` sends — and every broadcast that happens meanwhile — is **queued** for this client.
3. Server sends `JOIN_ROOM` (handshake). Client builds its decoder, resolves the join, and sends
   the ack `[0x0A]`.
4. On the ack the server sends `ROOM_STATE`, then flushes the queue in order.
5. Patches follow whenever state changes.

Observed order (isolated server, signed-in admin, first viewer in `uponu`):

```
JOIN_ROOM (1922 B)  → ack
ROOM_STATE (1279 B)
'm' providerCapabilities
'm' characterSpritesLoaded        ┐ the static bundle, in bundle order
'm' petSpritesLoaded              │
'm' furnitureAssetsLoaded (360 KB)┘
'm' layoutLoaded (105 KB)
'm' zoneList
'm' chatHistory
'm' meetingRoomMembers × (active calls; none here)
'm' onlineUsers                   (explicit, signed-in only)
'm' playerAvatar × (avatars already in the zone; none here)
'm' playerAvatar (own, broadcast)
'm' system "<name> entered the zone."
'm' viewerIdentity
'm' settingsLoaded
'm' onlineUsers                   (the coalesced presence broadcast; may come later)
PATCH …
```

Consequences the client relies on:

- The **state arrives before the map and the art**: characters exist before the layout is known.
  The client keeps rendering gated (WIRE-19) until `furnitureAssetsLoaded` has been applied,
  `layoutLoaded` has been applied and `characterSpritesLoaded`'s sheets have been fetched — or
  15 s pass. Only then does it fetch the floor/wall sheets the layout names and the ref images its
  placements (and their ON variants) use, and draw once (`scene:744-818`).
- `viewerIdentity` comes after `playerAvatar`, so "my avatar id" is unknown when the own avatar is
  first announced; the client stores avatars by id and resolves "mine" later.
- `onlineUsers` may arrive twice; it is idempotent (replace).
- After the session starts, the client immediately re-sends its last known `workStatus` and
  `voiceChannel` if it has any (`scene:876-877`) (WIRE-31).

### 4.3 Asset and map changes while joined

- `characterSpritesLoaded` / `petSpritesLoaded` / `furnitureAssetsLoaded` can be re-broadcast at
  any time, to every live room at once (`ASSET_CHANGED_EVENT` → `reapplyAsset`, `sim:2138-2169`).
  Triggers: `avatarToTemplate` and `deleteAsset` from any room; an admin saving a gallery skin or
  pet over HTTP (`POST /art/asset/…`, `artSaveApi.ts:124`); a furniture tileset changing on disk
  (server hot reload, `assets.ts:168` → `furnitureAssetsLoaded` only). Apply exactly as on join;
  for characters, re-apply zone avatars afterwards. A `characterSpritesLoaded` that no longer lists
  a skin some pawn uses is followed by the server re-skinning those agents (visible as `skin`
  changes in state).
- `playerAvatar` is re-broadcast in the zones where that avatar is present when its owner saves it
  over HTTP (`POST /art/avatar` → `AVATAR_CHANGED_EVENT`, `sim:377-388`) or uses
  `avatarFromTemplate`.
- `layoutLoaded` can be re-broadcast when an admin pushes the zone's map (`sim:1192-1200`): apply,
  then rebuild statics (the client calls its layout callback). `tvScreens` entries are pruned by
  the server in the same step.
- `playerAvatar` for an id already known replaces it (new `url` with new `?v=` hash).

### 4.4 `viewerIdentity` handling

In order (`scene:937-979`): store `userId`; mark identity resolved; store admin/role/zoneAdmin and
`agentToken`; logged-in → display name from `username`; `playerId` → "my pawn" (the character
whose map key is this id); status `connected · <version>` when version non-empty;
**`checkProtocol(protocol, 31, version)`**; `playerSkin` → own avatar skin id; anonymous viewers
re-send their chosen name (`setPlayerName`); adopt `characterSkin` if no local choice; refresh
admin-gated UI.

Version gate (`gate:103-138`), evaluated once (the first raised reason sticks):

- `protocol` not a number, or equal to 31 → nothing.
- otherwise standing = `behind` if `protocol > 31` (or in the browser), else `ahead`.
- `reportStateMismatch(what)` (WIRE-12) raises standing `unknown`.
- Indicator (desktop): `ahead` → label `Server old`, inert; `behind`/`unknown` → ask the update
  feed once: none published → `Mismatch`; else `Update`, click runs check → download (`<n> %`) →
  install-and-relaunch. The world keeps running and rendering behind a mismatch.

### 4.5 Furniture action arrivals

`actionApproach` makes the server walk the avatar; on arrival (`sim:2277-2346`) by action kind:

| kind | effect |
|---|---|
| `meetingRoom` | add to call `furniture:<col>,<row>`; broadcast `meetingRoomMembers` |
| `raceRecords` | `raceRecords` then `raceSeason` to this client |
| `petScores` | `petScores` to this client |
| `toggle` | flip the piece server-side (visible through `furnitureOn`); no message |
| `tvScreen` | signed in → `tvScreenReady {ticket, showing}` |
| `portal` | `portalOptions` (other zones) if any |
| other (`arcade`, `timeClock`, `meetingManager`, `iframe`, and also `spawnPoint`, `raceFinish`) | `actionReady {kind, col, row, url?}`; the client acts on the first four and ignores the rest (WIRE-47) |

An `actionApproach` for a tile with no click action (or an unreachable one) gets the `system`
line `Can't reach that — walk up to it first.`; already standing on an approach tile queues the
arrival without walking, delivered on the next simulation tick (`officeState.ts:2284-2289`).

Conference flow (`scene:4151-4203`): toggling the monitor the client is already in sends
`meetingRoomLeave {col,row}` and tears down locally. Otherwise, after a local confirm dialog, the
client leaves any current furniture call (`meetingRoomLeave`) and any meeting-area call (local
teardown only), remembers a pending conference, and sends `actionApproach`; when a
`meetingRoomMembers {source:'furniture'}` for that anchor lists `playerId`, it sends
`meetingRoomToken {col,row,source:'furniture'}` and connects media on the reply; when a later
roster for its call drops it, it tears the call down.

Meeting-area flow (WIRE-42, `scene:4372-4433`): membership needs no request — standing on a
meeting-area tile adds membership server-side every tick (`sim:920-937`), and same-NAME areas with
the same video setting share one call addressed by their canonical anchor. The client keeps the
address `(col,row)` of the area roster it is in:

1. A `meetingRoomMembers {source:'tile'}` lists the own `playerId` and its address differs from
   the remembered one → entry: remember it; if a furniture call is active send
   `meetingRoomLeave` for it and tear it down; open the area call and send
   `meetingRoomToken {col,row,source:'tile'}` with the roster's address. A later roster for the
   same address (someone else joins/leaves) does not re-request.
2. A roster for the remembered address that no longer lists the own id → forget it, and if the
   call is still up, tear it down. Hanging up locally does not leave the area; there is no
   re-join until the player walks out and back in.
3. Members carry their own area anchor `col,row`; those whose anchor differs from the own
   entry's are listed as "elsewhere" (same call, different room).

### 4.6 Input edge rules (WIRE-25, WIRE-35)

- Movement keys W/A/S/D and arrows keep an ordered list of held keys (no auto-repeat). On each
  change: if driving (own kart exists in state), compute `throttle` (W/Up = 1, S/Down = -1) and
  `steer` (D/Right = 1, A/Left = -1) and send `kartInput` **only if either changed**; else send
  `playerDir {dir}` for the most recently pressed held key (null when none) **only if changed**.
  Window blur releases all keys (sends the stop). Keys are ignored while focus is in a text field,
  with Ctrl/Meta/Alt held, while the arcade is open, or before `playerId` is known
  (`scene:2376-2440`).
- `E` → `kartBoard {}` and forget the last sent walk/drive values so the next change is re-sent.
- `Space` while driving → `useKartItem {}`. `C` → `playerSit {sit: !currentlySitting}`.

### 4.7 Reconnect and server restart

What actually happens (WIRE-15/16), by cause:

- **Graceful server stop** (SIGTERM → `gracefullyShutdown` → room disconnect with 4001): close
  4001 → DISCONNECTED immediately.
- **Crash / kill -9 / network cut** (1006, or 4010 from the browser `offline` event): if the
  session is younger than 5 s → DISCONNECTED immediately; otherwise the SDK retries the WS with
  `reconnectionToken` after 200, 400, 800, 1600, 3200 ms, then every 5000 ms (15 tries, ≈ 56 s +
  connect timeouts). The room has no `onDrop`/`allowReconnection`, so the server already ran
  `onLeave` (avatar removed, spot saved) on the drop, and:
  - server process still up → the retry gets ERROR 524 + close 4003 → DISCONNECTED (verified);
  - server restarted → unknown room → ERROR + close 4003 → DISCONNECTED;
  - server down → connect fails (1006) → next retry; after 15 → close 4003 → DISCONNECTED.
  No overlay is visible during these retries.
- **DISCONNECTED**: overlay, `GET <origin>/health` (`cache: no-store`, any 2xx = up) after 1.5 s
  and then every 2 s, then restart the session into the same zone with `arrive=false` (the
  server resumes the last checkpointed spot, ≤ 5 s old).

A native client may skip the futile SDK retries only if it preserves the observable outcome
(eventual overlay + `/health` poll + restart). Shortening the silent window is an improvement the
owner may choose; it is not parity, so it must be a deliberate, documented decision.

### 4.8 Zone change (WIRE-17, WIRE-18)

Triggers: `zoneTransition {zone}`, the zone menu, `zoneInviteAccepted`, the forbidden fallback.
`goToZone(zone)` (`scene:5239-5260`): ignore ids failing the zone-id shape; mark leaving
intentionally (so the coming close is not a disconnect); store `pa-last-zone = zone` and the
one-shot `pa-arrive = zone`; put `?zone=<zone>` in the URL; restart. On session start
(`scene:854-871`): `zone = currentZone()` (`?zone=` if valid, else stored last zone if valid,
else `uponu`); store it as last zone; `arrive = (pa-arrive == zone)` and clear `pa-arrive`.
`zoneList.current` overwrites the stored last zone (the server may have resolved an unknown id).

The server side of `portalGo` removes the avatar before replying, so the old room shows the
avatar gone even before the client disconnects. `portalGo` is not position-gated: the server
only checks that the target zone exists and differs from this one; entry into the target is then
decided by its `onAuth` (private/locked), so a portal into a private zone ends in the forbidden
fallback of §3.14.

**Teardown (WIRE-45).** The Electron client ends the old connection by reloading the page, which
closes the socket (close 1001 from the browser) after `leavingIntentionally` was set, so its
`onLeave` handler does nothing. The native client must:

1. set its "leaving intentionally" flag for the old connection **before** closing it, so neither
   the WIRE-15 overlay nor the SDK-style reconnection (§4.7) is started for it;
2. close the old socket (either `LEAVE_ROOM` `[0x0C]` → server closes with 4000, or a WS close
   1000); the server runs `onLeave` either way (spot saved, avatar refcount released,
   `<name> left the zone.` when it was the account's last session in that zone);
3. discard all decoded state, sheets and per-session UI state;
4. only then matchmake the new zone.

Joining the new zone before the old `onLeave` ran is harmless to presence (refcounted per
session, `presence.ts:31-68`) but would briefly show the account in two zones; closing first
matches what the page reload does.

### 4.9 Timeouts on the join path (WIRE-51)

`@colyseus/sdk` 0.18.2 sets **no** timeout of its own anywhere on the join path:

- the matchmake POST is a plain `fetch` with no `AbortSignal` (`sdk:HTTP.ts:492-511`);
- the WebSocket is a plain `new WebSocket(url)` (`sdk:transport/WebSocketTransport.ts:50-60`);
- `consumeSeatReservation` resolves on `JOIN_ROOM` and rejects only on an ERROR frame or a close
  before `JOIN_ROOM` (`sdk:Client.ts:331-345`, `sdk:Room.ts:156-164`: a close while
  `joinedAtTime === 0` is reported through `onError(code, reason)`, so the rejection then carries
  the **close code** as `code` and the close reason — often empty — as `message`, which §3.14
  classifies as case 4, `connection failed: `).

So a server that accepts TCP and never answers leaves the current client on the "connecting"
status until the operating system's connect/read timeouts fire, and a server that completes the
upgrade but never sends `JOIN_ROOM` leaves it there forever (the server's own 15 s seat expiry
does not apply once the socket is open). Parity is "no timeout". A native client that adds one
(e.g. 15 s for the POST, 15 s from upgrade to `JOIN_ROOM`, then §3.14 case 4) is making a
deliberate improvement and must record it in `native/docs/OPEN.md` as a documented deviation.

### 4.10 Keeping `zoneList` fresh (WIRE-52)

`zoneList` is the only source of zone ids, labels, `locked`, `private` and `ownerId` the client
has. It is sent (`sim:674, 1146-1190, 1515`):

1. on join;
2. as the reply to `requestZones`, which the current client sends **only when the "space" menu
   opens** (`scene:2915-2918`) — opening the zone switcher ("zone" menu) does **not** request it;
3. broadcast to every client **of the room that handled** a successful `zoneSetPrivate`,
   `zoneSetOwner`, `editZone`, `deleteZone` or `setZonePets` (other rooms are not told).

Changes that reach no room at all: the admin REST routes (`/admin/zone/:id/private`, `/owner`,
`/acl`, `/admins`, `/password` — the last flips `locked`; `adminApi.ts:223-314`), a map push that
creates a **new** zone (`zonePushApi.ts`, which only signals the zone's own room), and `/delete`
disowning a user's zones. A viewer sees them at its next join or `requestZones`. The native client
sends `requestZones` at the same moments as the current one (parity); sending it also when the
zone switcher opens is a harmless improvement (one small message) the owner may choose.
`zoneMembers` has no push at all: it is only ever a reply.

---

## 5. Persistent data

Client-side, per installation:

| key / file | format | written | read |
|---|---|---|---|
| `localStorage['pa-last-zone']` | zone id string | every session start, `zoneList.current`, `goToZone`, forbidden fallback | `currentZone()` |
| `sessionStorage['pa-arrive']` | zone id, one-shot | `goToZone` | session start (then removed) |
| URL query `zone` | zone id | `goToZone`, forbidden fallback | `currentZone()` (highest priority) |
| desktop bearer token | Electron `safeStorage` ciphertext in `<userData>/pixel-token.bin` (`desktop/src/main.ts:109-127,274-300`) | sign-in | every matchmake/WS connect and HTTP fetch; deleted on auth failure and sign-out |
| trusted certificates | `<userData>/trusted-certs.json`: host → list of `"sha256/…"` fingerprints (`desktop/src/certTrust.ts`) | user accepts an untrusted cert | every TLS connection |
| configured server origin | desktop configuration (`client/src/desktop/bridge.ts:356-363`) | sign-in screen | WIRE-01 |

For the native client the equivalents are: a settings file for the server origin and last zone
(the session-scoped `pa-arrive` and `?zone` become in-memory arguments of "restart session"), the
OS keychain (or an encrypted file with the same refusal to store plaintext) for the token, and a
trusted-certificate file. The token is a secret: never logged, never written in plaintext.

Server-side state the room messages persist **per account** (for awareness; the client does not
store these): viewer settings (WIRE-32), warp style, helmet, kart spec, pinned skin, player spot
per zone (checkpoint every 5 s and on leave), owned avatar, agent token, password, display name,
zone ACL/ownership/privacy/pets, meeting rooms, arcade saves, race records and season points.

---

## 6. Edge cases and error handling the current client actually has

1. **Unregistered message type** closes the connection with 4002 in production (verified). Any
   typo or retired message name is a disconnect, which then looks like WIRE-15 to the user.
2. **Zone-locked zones have no password prompt.** `connect()` accepts a `zonePassword` but nothing
   calls it with one; the join fails with `connection failed: zone-locked` and stays there.
3. **Server unreachable at first start** (matchmake fetch fails): status `connection failed:
   <message>`, no retry, no overlay.
4. **Unknown zone id** creates a separate room instance of the default zone keyed by that string
   (§3.3); `zoneList.current` then corrects the stored last zone for the next start.
5. **Layout version ≠ 3** is ignored with a console error; the world then stays on whatever it had
   (on join: nothing, until the loading deadline).
6. **Art URL fetch failure**: the entry stays without a sheet, the renderer skips that character,
   a console warning names the URL (`bridge:47-60`).
7. **Loading deadline** (15 s): draws whatever arrived; later messages still apply live.
8. **Duplicate tabs/sessions** of one account in a zone: enter/leave lines deduplicated; the
   avatar is refcounted per session; each session gets its own pawn.
9. **`dir` outside 0-3**: reported once to the version gate, drawn facing down.
10. **Kick while a reconnect overlay exists**: the kicked panel reuses the overlay element.
11. **Late `meetingRoomList`** with no pending kiosk is dropped.
12. **`arcadeSaveData` never arriving**: resolved as `null` after 8 s; a second load for the same
   game supersedes the first (resolved `null`).
13. **Re-ADD of an existing map entry** in a patch does not create a second entity (§3.9.3).
14. **Server closes with a reason** string on 4002 for unregistered types; the client ignores
   reasons except for logging.
15. **`setPassword`** ends this connection too (4100): the user sees the Kicked overlay and must
   sign in again.
16. **Messages sent while not connected** are queued (max 10) by the SDK and only flushed after a
   successful reconnect, which never happens here — they are effectively dropped (WIRE-40).
17. **`playerSpawned`** handler exists for a message the server no longer sends.
18. **Oversized client message** (e.g. an `arcadeSavePut` whose frame or inflated payload is over
    12 MiB) closes the socket with 1009 and looks like an ordinary disconnect (WIRE-46). Saves
    between 4 and 12 MiB are accepted on the wire and silently not stored.
19. **Privilege changes mid-session**: the server's `isAdmin` (and `role`) come from `client.auth`
    and stay as they were at join, so a promotion or demotion to global admin applies only to the
    next session, both in the server's gates and in `viewerIdentity`. Zone ownership and zone-admin
    grants are different: `can()` reads them from the database on every request
    (`permissions.ts:56-69`), so they apply immediately on the server, while the client's own
    `viewerIdentity.zoneAdmin` flag stays stale until the next join. The client may derive
    ownership UI from `zoneList[].ownerId` (live) but must treat `isAdmin`/`zoneAdmin` as
    session-scoped (WIRE-48).
20. **Deleting the zone one stands in** gives the deleting client the `zoneList` broadcast and
    then `zoneTransition {zone:'uponu'}` (the room hosting the deleted zone broadcasts it to all
    its clients, `sim:398-402`).
21. **`actionReady` with an unhandled kind** (`spawnPoint`, `raceFinish`) is ignored (WIRE-47).
22. **Lobby full**: `arcadeLobbyJoin` on a full match gets no reply; the arcade UI stays in its
    "connecting to lobby" state until the user closes it.
23. **A changed map that turns a zone into a race track** keeps the 20 Hz rate until the room is
    recreated (§3.9.3).
24. **Timestamps as float64**: `chat.at` and the other epoch-ms fields arrive as msgpack `CB`
    (WIRE-50); a decoder typed for `u64` would reject every chat line.
25. **`/race stop` while idle** still broadcasts "… called the race off." (no phase check), while
    the HUD's `raceStop` message is silently ignored when idle (§3.10.1).
26. **`meetingRoomToken` reply after later traffic**: the reply is produced after an `await`, so
    patches and other `'m'` messages may overtake it (§3.10 row 15).
27. **Stale zone list**: privacy, owner, password or ACL changes made through the admin website,
    and zones created by a map push, do not appear until the next join or `requestZones`
    (WIRE-52).
28. **Hung join**: no timeout on the matchmake POST, the upgrade or `JOIN_ROOM` (WIRE-51); the
    status line stays at its pre-join text.
29. **Close before `JOIN_ROOM` without an ERROR frame** (network cut during the upgrade): the join
    rejects with the close code as `code` and usually an empty message, so the status reads
    `connection failed: ` with nothing after the colon (§4.9).
30. **A named meeting area removed by a map push** while people stand in its call: the next roster
    for that call may carry the fallback address `furniture` (0,0) (§3.11 row 8).
31. **Chimes for one's own agents never play** when the account's display name differs from its
    login id (§3.9.4, WIRE-53).

---

## 7. Browser / Electron APIs the wire depended on

| API | what it did | native replacement |
|---|---|---|
| `window.location` (+ Vite port rule) | server origin in the browser | configured origin (desktop path) |
| `WebSocket` (browser) | transport; `binaryType='arraybuffer'`; automatic pong to server pings; automatic `permessage-deflate` negotiation; cannot set headers (hence `_authToken` in the query) | a WS client with TLS, ping auto-reply, `permessage-deflate` (client side, with context takeover as negotiated) |
| `fetch` (`credentials: include`/`omit`) | matchmake POST, `/health`, art fetches; cookie in the browser | HTTP client sending the bearer; no cookies |
| Chromium `setCertificateVerifyProc` + `trusted-certs.json` | TOFU trust for self-signed servers on HTTP and WS | the same store and prompt applied to the native TLS stack |
| Electron `safeStorage` via preload IPC (`getToken`/`clearToken`) | keep the bearer encrypted at rest, out of the renderer | OS keychain / encrypted store |
| `localStorage`, `sessionStorage`, `history.replaceState`, `URLSearchParams` | last zone, arrive flag, zone in URL | settings file + in-memory restart arguments |
| `reloadApp()` (page reload; IPC on desktop) | "restart session" for zone change, reconnect, re-sign-in | an explicit session teardown + rebuild of all world state |
| `addEventListener('offline')` (SDK) | close with 4010 on network loss → reconnection path | optional: OS network-change notification, or rely on ping timeout (≤ ~9 s server side, WS close/error client side) |
| `setTimeout` / `window.setTimeout` | reconnect delays, `/health` poll, loading deadline, arcade load timeout | timers on the runtime |
| `performance.now()` | kart patch receive timestamp for extrapolation | monotonic clock |
| msgpackr (JS) | payload codec, record extension on send | standard MessagePack encoder/decoder handling map16, the `D4 00 00` undefined marker, and float64 for large integers (WIRE-50) |
| `@colyseus/schema` runtime class generation | reflection-driven state classes | a table-driven decoder built from the handshake |
| DOM (overlays, chip, dialogs) | presentation of WIRE-11/14/15 | native UI (render spec) |
| Electron updater IPC (`updatesApi`) | the version chip's "Update" action | native updater (separate spec) |

---

## 8. Parity oracle

The native implementation is checked against fixtures produced by the **TypeScript originals**
and against a live isolated server. Fixtures are recorded, committed under `native/`, and
re-recorded only deliberately (a changed fixture is a reviewed event).

### 8.1 Codec fixtures (offline, deterministic)

Generate with a Node script that imports `@colyseus/schema` 5.0.19 and the shared `RoomState`
classes (`shared/src/schema`):

1. **Handshake:** `Reflection.encode(new Encoder(new RoomState()))` bytes → expected decoded type
   table (§3.9.2), including type ids, `extendsId` and flattened field indices.
2. **Scripted mutation sequences** on a server-side `RoomState`, after each step
   `encoder.encode()` (patch) and `encoder.encodeAll()` (full); expected = JS `Decoder` applied
   to the same bytes, dumped with `state.toJSON()`. Required cases:
   - map add/remove/re-add of characters, pets, karts, tvScreens (incl. removing and adding in
     one patch, and `CLEAR`);
   - every field type at its boundaries: strings of length 0, 31, 32, 255, 256, 65 536 and
     non-ASCII (2-, 3-, 4-byte UTF-8); `number` as small int, 127/128, 255/256, 65 535/65 536,
     2^31-1, 2^31, negative fixint edges (-1, -32, -33), -128/-129, fractional values that pick
     float32 vs float64, NaN and ±Infinity; `int32` negative; `uint32` 2^32-1; `int16` ±32767;
     `uint16` 628 and 65 535;
   - `furnitureOn` grow, shrink via `pop`, in-place replace, empty; `slicks` replaced via
     `splice(0, n, …)` with longer, shorter, equal and empty sets; `delays` push;
   - a `race` record change.
   Assertion: native decoded tree == JS `toJSON()` after every frame, and the native "add /
   change / remove" event stream matches the JS `getDecoderStateCallbacks` events (onAdd,
   onChange, onRemove per collection and per entry).
3. **ROOM_DATA payloads:** for each server→client message in §3.11/§3.12, the bytes msgpackr
   (`useRecords:false`) produces from a representative object (including `undefined` fields and
   `bin`), and the expected decoded value. For each client→server message in §3.10, the native
   encoder's bytes must `unpack` (msgpackr 2.0.6) to the exact intended object — run the unpack in
   Node as the oracle.
4. **Frame headers:** JOIN_ROOM with and without handshake, ERROR (`526 unauthorized`,
   `524 seat reservation expired.`), PING, LEAVE_ROOM.

### 8.2 Live transcripts (isolated server)

Start per the ground rules (`PIXEL_STREAM_DATA_DIR` under `native/target/test-data/<port>`,
`PIXEL_ADMIN_TOKEN=nativetest12`, `MOCK=8`), obtain a bearer from `POST /desktop/token`
(`{username, password, token: <admin token>}`, as `server/scripts/wire-load.mts` does), and record
with a Node recorder using the real SDK alongside a raw socket tap:

1. **Join transcript:** every frame (direction, code, length, decoded content) for a join into
   `uponu`; native must produce the same sequence of client frames (POST body, WS URL shape, ack
   byte, no unexpected messages) and reach the same decoded state as the SDK after the full
   state and after each of the first N patches (compare `toJSON()` with positions to 1e-6).
2. **Two-client consistency:** SDK client and native client in the same zone for 60 s with
   `MOCK=8`; sample both decoded trees at the same patch boundary and require equality.
3. **Behaviour probes, each with an expected observable:** `playerMove` (own character's `x,y`
   change), `chat` (own `chat` echo with `id = playerId`; a second line within 700 ms is not
   echoed), `command afk` (system line + `afk=true`), `setAlertVolume 5` then reconnect
   (`settingsLoaded.alertVolume == 1`), `portalGo` (reply `zoneTransition`), `meetingRoomList`.
4. **Error paths:** no token and bad token → ERROR 526 `unauthorized` + close 4002 → native shows
   the re-sign-in path; expired seat → 524/4002; `/kick` from an admin session → 4100 → Kicked
   state with no reconnect; `setPassword` → 4100; server SIGTERM → 4001 → disconnected overlay,
   `/health` polling, restart after the server is back; `kill -9` of the server (by its PID) →
   1006 → retries → 4003 or exhaustion → same overlay; an unregistered type sent by a test hook →
   4002 (the shipping native client must have no code path that does this — enforce with a test
   that enumerates every type the client can send against the §3.10 list).
5. **Version gate:** a fake server (scripted WS speaking the frames of §3.7) that sends
   `viewerIdentity.protocol` = 30, 31, 32 and none, and a state with `dir = 7`; expected chip
   states per §4.4.
6. **Cadence/budget:** with nothing moving, count frames for 20 s — expect 0 data frames (pings
   only) and therefore no renderer wake-ups; in a race zone expect patches at ≤ 60/s.
7. **Meeting-area call (WIRE-42):** with LiveKit unset, walk the native player onto a
   meeting-area tile of a map that has one → expect a `meetingRoomMembers {source:'tile'}` listing
   the own id, exactly one `meetingRoomToken {source:'tile', col,row}` sent with the roster's
   address, and the `error:'not-configured'` reply; a second client entering the same area must
   not cause a second token request; walking out must end the local call. Same for a monitor:
   `actionApproach` → roster → one `meetingRoomToken {source:'furniture'}`.
8. **Command routing (WIRE-43, WIRE-44):** typing each of `/help`, `/reload`, `/matrix`,
   `/admin-site`, `/nosuch` and (as a non-admin) `/kick x` must send **no** frame (tap the
   socket); `/afk` must send exactly `command {name:'afk', args:''}`. Pressing the race HUD
   speaker must send `setSoundEnabled` and never a frame of type `__sound`.
9. **Teardown (WIRE-45):** a portal/zone change records, on the old socket, a client-initiated
   close (or `LEAVE_ROOM`) before the new matchmake POST, and no disconnect overlay appears.
10. **Oversize (WIRE-46):** a test hook sending a 13 MiB `arcadeSavePut` gets close 1009 and the
    client enters the WIRE-15 path; a 5 MiB save is accepted and a following `arcadeSaveGet`
    returns the previous save (or `null`).
11. **Ignored values (WIRE-47):** the fake server of probe 5 sends `actionReady {kind:'spawnPoint'}`,
    an unknown `'m'` subtype and a map with `D4 00 00` members — expect no error, no UI, and the
    session to stay up.
12. **Race setup bounds:** `raceSetup {laps: 99, countdownSec: 4, difficulty: 'x', gadgets:[9,2,2]}`
    in an idle track zone → state shows `setupLaps 30`, `setupCountdown 5`, `setupDifficulty 1`,
    `setupGadgets 0b010`; the same message during a countdown changes nothing.
13. **Name binding (WIRE-49):** offline fixture from a Node script that defines a variant of
    `CharacterSync` with one extra field inserted in the middle and one field removed, encodes a
    full state and a patch with `@colyseus/schema` 5.0.19, and records the JS SDK's decoded
    `toJSON()`. The native decoder, given those bytes, must produce the same values for every
    field it knows, zero values for the removed one, ignore the extra one, and keep running.
14. **Numeric tolerance (WIRE-50):** live — a `chat` line's `at` arrives as `CB …` and is decoded
    to the same epoch ms the SDK shows; offline — the §8.1 item 3 payload fixtures include
    `4294967295`, `4294967296`, `-2147483648`, `-3000000000` and `1732700000000`.
15. **zoneList refresh (WIRE-52):** with two native sessions in different zones, flip a zone
    private via `PUT /admin/zone/:id/private` (admin bearer) → no `zoneList` arrives on either
    socket; open the "space" menu on one → exactly one `requestZones` is sent and the reply shows
    `private: true`; then `zoneSetPrivate` from the other session → only that session's room
    broadcasts.
16. **Chimes (WIRE-53):** with `MOCK=8` and an account whose display name equals the mock agents'
    owner label, record the sequence of `bubble` transitions and assert one "done" cue per
    transition to `'waiting'`, none with `soundEnabled = false`; with a differing display name,
    none at all (current behaviour).
17. **Hung join (WIRE-51):** a fake server that accepts the upgrade and never sends `JOIN_ROOM`
    → the native client stays in its connecting state (parity) or, if a timeout was adopted,
    reaches §3.14 case 4 after the documented time — whichever `OPEN.md` records.

### 8.3 What counts as done

A native wire layer is done when every fixture in 8.1 passes byte-for-byte or value-for-value,
every probe in 8.2 shows the expected observable, and the §3.10 enumeration test passes. A stub,
a skipped probe or an untested op code (e.g. array `REVERSE`, map `CLEAR`, `TYPE_ID`) is reported
as not done, even though this server does not emit some of them today.
