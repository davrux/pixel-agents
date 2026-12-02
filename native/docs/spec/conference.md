# Spec: LiveKit conferencing, meetings and media

Scope: everything a viewer does with a LiveKit call: the in-world conference
monitor, walk-in meeting areas, the "Meeting Room Kiosk" and its shareable
`/meet/<slug>` guest rooms, the call window, in-call chat, reactions, mute
requests, device and sink selection, screen sharing, camera background
filters, the microphone processing chain, the audio settings panel that owns
the persistent device/sink choice, and the client-side TV picture packer
(`client/src/media/*`: GIF decoding and frame-grid packing, section 2.K; the
television DIALOG itself is in `ui.md`, which explicitly did not read the
packer). Mumble (`client/src/voice/Mumble*`) and the world renderer are NOT
covered here; where they touch a call, only the touch point is specified.

The server is the fixed contract and is read-only. Nothing below proposes a
server change. Where behaviour looks wrong it is recorded in section 6 or in
"Open questions" at the end, and the native client reproduces it.

Source references use `path:line` against the tree at 2026-11-26. `OS` =
`client/src/scenes/OfficeScene.ts`, `LKC` = `client/src/conference/LiveKitConference.ts`,
`CUI` = `client/src/conference/ConferenceUI.ts`, `SR` = `server/src/rooms/SimRoom.ts`,
`MA` = `client/src/ui/meetingArea.ts`, `VF` = `client/src/conference/videoFilters.ts`,
`ASUI` = `client/src/voice/AudioSettingsUI.ts`, `TVP` = `client/src/media/tvPicture.ts`,
`GIF` = `client/src/media/gifDecode.ts`, `TVS` = `shared/src/office/tvScreen.ts`,
`LK` = `node_modules/.pnpm/livekit-client@2.22.0*/node_modules/livekit-client/src`.

IDs added by the completeness review (2026-11-26) take free numbers inside their
section where one existed, else the range CONFERENCE-130 and up; no existing ID
was renumbered.

---

## 1. Purpose and boundaries

### 1.1 What this subsystem does

1. Lets a viewer who is *standing at* a meeting source (a conference monitor,
   or inside a meeting-area tile region) obtain a LiveKit access token from the
   world server and join a LiveKit room as a participant.
2. Publishes the viewer's processed microphone, optionally camera and screen,
   and renders every other participant (video tile or initials placeholder) and
   every screen share.
3. Carries ephemeral chat, emoji reactions and "please mute" requests over the
   LiveKit data channel. None of that touches the world server.
4. Lets the same call be shown either as a small ambient popup (meeting areas)
   or the full-window conference UI, without reconnecting.
5. Lets a signed-in viewer mint, list, delete and copy links for password
   protected guest rooms, and lets a guest (no account) join one from a
   standalone page (a BROWSER page served by the server; the Electron app never
   shows it, see CONFERENCE-35).
6. Turns any picture or GIF a player chooses into the normalised frame-grid PNG
   a television accepts (2.K). This is client logic driven by numbers in
   `shared/` and must be ported exactly.

### 1.2 Authority split (important for a native port)

- The world server owns **who is allowed in** (membership) and **what the room
  is called** (room-name derivation). The client never computes a LiveKit room
  name, never mints a token, never decides membership.
- LiveKit owns media transport, participant list, active speakers, track
  mute state and the data channel.
- The client owns everything presentational: layout, tile focus, device choice,
  volumes, filters. None of it is synced anywhere except what is published on
  the LiveKit connection itself (tracks, name, data packets).
- Membership is the only call state that is server-synced (`meetingRoomMembers`
  broadcast on the Colyseus `m` channel). Everything else lives and dies with
  the LiveKit connection.

### 1.3 Out of scope / other specs

- The Colyseus wire (room join, `m` message framing, `actionApproach`,
  `actionReady`): the transport spec. This spec only names the messages the
  conference needs and their payloads.
- Meeting-area geometry (`computeActionAreas`, `meetingAreaAt`, flood fill,
  same-name merging): the server computes it and sends membership; the client
  reads `tileActions[row*cols+col].meetingRoomName` from the layout for titles.
- Mumble suspend/resume: touch points listed in 4.6 only.
- Platform capture backends (V4L2/AVFoundation, PipeWire, CoreAudio): section 7.

---

## 2. Feature inventory

IDs are stable. "Status" is deliberately absent: this is a spec of the current
behaviour, not of implementation progress.

### 2.A Getting into a call (server-mediated)

- CONFERENCE-01: Conference monitor join is explicit: clicking a furniture
  `meetingRoom` action asks a confirm dialog `Join the conference “<label>”?`
  (confirm label `Join`), then sends `actionApproach {col,row}`; the server adds
  the avatar to the room on arrival and broadcasts `meetingRoomMembers`.
- CONFERENCE-02: Clicking the monitor again while joined sends `meetingRoomLeave
  {col,row}` and tears the call down locally; the window's Leave button does the
  same.
- CONFERENCE-03: Monitor media connects only after the roster broadcast shows
  our own player id AND a pending monitor with the same `"col,row"` key exists;
  only then is `meetingRoomToken {col,row,source:'furniture'}` sent.
- CONFERENCE-04: Walk-in meeting area join is automatic: the first roster
  broadcast (`source:'tile'`) that contains our player id for a key we were not
  already in starts the call (token request, popup shown). Later broadcasts for
  the same key do not restart it.
- CONFERENCE-05: Leaving a meeting area's tile (server drops us from the roster)
  tears the call down. Hanging up while still standing in the area does NOT
  re-join until the viewer walks out and back in.
- CONFERENCE-06: A server-initiated removal (despawn, zone change, walk away)
  of our id from our own call's roster tears down the local call (monitor and
  area alike).
- CONFERENCE-07: Only one call at a time: joining an area while in a monitor
  call leaves the monitor call first (`meetingRoomLeave` + local teardown);
  joining a monitor while in an area leaves the area first.
- CONFERENCE-08: The server hands out a LiveKit token only to a current member
  of that source; non-members get NO reply at all (silent refusal).
- CONFERENCE-09: Token reply carries `{source,col,row,url,token,room,video}`;
  the client applies it only if `col,row` equals its current call's key.
- CONFERENCE-10: `error:'not-configured'` (no LiveKit env on the server), or a
  reply lacking string `url`/`token`, shows the status text
  `Video not configured on the server.` and does not connect.
- CONFERENCE-11: `video:false` on the reply (meetingRoom action with video
  disabled) means audio+chat only: no camera is requested on join; the Cam
  button still works if the viewer turns it on.
- CONFERENCE-12: Meeting roster message `meetingRoomMembers` also carries each
  member's own area anchor so the area popup can list who is "elsewhere in this
  room" (same-named areas share one call).
- CONFERENCE-13: A call title comes from the layout, not the server: furniture
  name/`meetingRoomName` (monitor), or tile `meetingRoomName` (area); generic
  fallbacks `Monitor (col, row)` and `🤝 Meeting area` / `Meeting area`.
  Exact strings: the monitor's name is `action.meetingRoomName ?? placement.name`
  (`OS:2279-2283`), labelled by `conferenceLabel(name,col,row)` =
  `name.trim() || 'Monitor (<col>, <row>)'`. The full window always prefixes
  `📹 ` (`CUI:887`), so a monitor window reads `📹 <label>`, an expanded area
  `📹 <meetingRoomName|'Meeting area'>`, a guest call `📹 Meeting room (<name>)`.
  The area popup reads `🤝 <meetingRoomName>` or `🤝 Meeting area` (`MA:145-147`).
- CONFERENCE-14: Click routing (`OS:2247-2307`). A single left-button release
  on a `meetingRoom` furniture action calls the toggle (CONFERENCE-01/02). The
  SECOND click of a double click on any action, appliance or seat is swallowed
  (it would otherwise toggle the join straight back off). `pendingConference` is
  cleared by: a double click on a free kart, a click on any other action
  (`actionApproach`), a click on a seat (`playerSitAt`), a double click on floor
  (`playerMove`), and a right-click warp (`playerWarp`). It is NOT cleared by an
  appliance click (`applianceApproach`) or a single click on bare floor. A
  `meetingRoom` TILE action (area) is never clicked; areas are joined by
  walking only.
- CONFERENCE-15: If the server admits us to a furniture roster while no
  matching `pendingConference` exists (pending was cleared after the approach
  was sent but the avatar still arrived), the client does nothing: the server
  keeps the membership (until `meetingRoomLeave`, disconnect or zone change)
  but no token is requested and no media connects. Clicking the monitor again
  runs the normal join (confirm, approach, arrival re-adds, token).
- CONFERENCE-16: Walking from area A straight into area B relies on the
  server's ordering (`SR:917-935`): the old key's roster (without us) is
  broadcast BEFORE the new key's (with us), so the client tears A down
  (`leaveMeetingAreaLocal`) before `joinMeetingAreaVideo(B)`;
  `joinMeetingAreaVideo` itself only leaves a MONITOR call, not a previous
  area call. Walking between two areas that share one named call changes no key,
  so the server broadcasts nothing; the member's own anchor (`col,row` in
  rosters) and therefore every client's "elsewhere" line stay stale until the
  next broadcast for that key.
- CONFERENCE-17: The roster's `video` field is ignored by the client; only the
  token reply's `video` decides whether the camera starts. Furniture rosters are
  kept in a map (`conferenceMembers`, `OS:360,4187`) that nothing reads; native
  need not keep it.

### 2.B Guest meeting rooms (kiosk + /meet)

- CONFERENCE-20: A `meetingManager` kiosk opens the "Your meeting rooms" dialog
  by sending `meetingRoomList`; the answer lists the caller's own rooms.
- CONFERENCE-21: Create dialog: expiry choice 1/7/14/30/90/180 days (default 7),
  optional password (min 8, max 128 characters), show/hide toggle, generator;
  sends `meetingRoomCreate`; the answer is a link dialog with copy-to-clipboard.
- CONFERENCE-22: Server-side create rules: signed-in account required, the kiosk
  tile re-checked, at most 100 active rooms per owner, password length 8..128
  when given, ttl clamped to 1..180 days (default 7 if NaN/0).
- CONFERENCE-23: Delete is click-to-arm (`Delete` -> `Confirm?`) then
  `meetingRoomDelete {slug}`; only the owner may delete; rows vanish on success,
  reset on error.
- CONFERENCE-24: Share link format is `<origin>/meet/<encodeURIComponent(slug)>`
  where origin is the serving origin (see 6.12 for the desktop caveat).
- CONFERENCE-25: Guest page `GET /meet/<slug>` (HTML) is public; the page reads
  the slug from the last non-empty path segment (URI-decoded).
- CONFERENCE-26: `GET /meet/<slug>/info` -> `{exists:false}` or
  `{exists:true, needsPassword, authenticatedAs}`; the gate shows a name field
  only when `authenticatedAs` is null, a password field only when
  `needsPassword`.
- CONFERENCE-27: `POST /meet/<slug>/join {name,password}` returns
  `{token,url,room,name}`; the identity is `meet-<uuid>` (random per
  connection); a signed-in caller's account display name overrides any
  submitted name.
- CONFERENCE-28: Password failures are throttled per IP+slug: 10 failures in a
  sliding 60 s window then 401 regardless of correctness until the window ends.
- CONFERENCE-29: Guest gate error texts: `Wrong password.`, `Video is not
  configured on this server.`, `Enter a name to continue.`, otherwise `Could
  not join — try again.`; dead/expired link text is `This link no longer works —
  the room does not exist or has expired.`
- CONFERENCE-30: After joining, the guest page opens the same call window as the
  monitor (titled `Meeting room (<name>)`), tab title `Meeting — <room>`; Leave
  disconnects and shows `You left the meeting. Reopen the link to rejoin.` with
  tab title `Meeting ended`.
- CONFERENCE-31: Kiosk trigger (`OS:996`, `SR:2333-2339`): clicking a
  `meetingManager` action sends `actionApproach {col,row}`; the dialog opens
  only when the server answers `actionReady {kind:'meetingManager',col,row}` on
  arrival. The client then remembers that kiosk and sends `meetingRoomList`; a
  `meetingRoomList` reply that arrives with no remembered kiosk is dropped
  (stale), and each reply consumes the remembered kiosk.
- CONFERENCE-32: "Your meeting rooms" dialog (`OS:1780-1866`): title
  `Your meeting rooms` plus ` (<n>)` when n > 0; empty text
  `You have no meeting rooms yet.`; list max height 16 rem, scrolls. Each row:
  label (or the first 8 characters of the slug when the label is empty) plus
  ` 🔒` when `hasPassword`; second line `expired` or `expires <date>` (the
  viewer's locale short date of `expiresAt`); `Copy link` (copies the share
  link, shows `✓ Copied` for 1500 ms; a clipboard failure is silent); `Delete`
  (CONFERENCE-23, the armed button gets the danger style and is disabled while
  the request is in flight). The single dialog button `+ New room` (primary)
  REPLACES this dialog with the create dialog (one modal at a time).
  `meetingRoomDeleted` for a row that is no longer on screen is a no-op.
- CONFERENCE-33: Create dialog (`OS:1890-1957`): title `Create a meeting room`;
  field `Expires after` (select, options `1 day`, `7 days` (default), `14 days`,
  `30 days`, `3 months`=90, `6 months`=180; sent as `Number(value) || 7`);
  field `Password (optional, min 8 chars)`, input maxlength 128, placeholder
  `leave empty for no password`; 👁/🙈 show-hide toggle (titles `Show password`
  / `Hide password`); `🎲 Generate` fills a 12-character password drawn from
  `ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789` (56 symbols) with
  `byte % 56` over CSPRNG bytes and switches the field to shown
  (`client/src/shared/generatePassword.ts`). Client-side check is the MINIMUM
  only: a non-empty password shorter than 8 shows inline (under the field, not a
  second modal) `Password must be at least 8 characters (or leave it empty).`
  and keeps the dialog open; typing clears it. `Create` sends
  `meetingRoomCreate {col,row,ttlDays,password}` with `password` omitted
  (undefined) when empty.
- CONFERENCE-34: Create result (`OS:1961-1990`): `{error}` -> alert
  `Could not create the meeting room: <error>.`; `{slug}` -> dialog
  `Meeting room ready`, read-only field `Share this link` holding the link, one
  button `Copy link` (primary; keeps the dialog open; selects the text; feedback
  `✓ Copied to clipboard.` in `#7fbf6a`, or `Could not copy automatically — the
  text above is selected, copy it manually.` in `#f0a6a2`). A reply with neither
  `error` nor a non-empty `slug` is ignored. `expiresAt` in the reply is unused.
- CONFERENCE-35: The guest page is a BROWSER surface only. The Electron window
  loads `app://bundle` and never navigates to `/meet/<slug>`; any http(s) link
  it is asked to open goes to the system browser (`desktop/src/main.ts:491-512`).
  Native parity is therefore "open `<server>/meet/<slug>` in the system
  browser"; a native in-app guest join (3.5 routes) is optional and recorded as
  D-4. The admin overview `GET /admin/meeting-rooms` and
  `DELETE /admin/meeting-rooms/:slug` (`server/src/adminApi.ts:330-354`, global
  admin only) belong to the admin site, not this client.

### 2.C Media session

- CONFERENCE-40: Connect with LiveKit client options `adaptiveStream: true`,
  `dynacast: true`, audio capture defaults `echoCancellation:true`,
  `noiseSuppression:true`, `autoGainControl:false`, plus `deviceId` when the
  viewer stored a mic id. These MERGE over LiveKit's own `audioDefaults`
  (`LK/room/defaults.ts`), so the combined camera+mic capture also carries
  `voiceIsolation: true`, and the stored id is passed as a plain string (an
  "ideal", not `{exact}`); with no stored id it stays `{ideal:'default'}`.
  The graph's own capture (`publishProcessedMic`, `switchMic`) uses
  `{exact:id}` and no `voiceIsolation` (`micGraph.ts:280-287`). So the two mic
  paths differ in constraints; parity means: echo cancellation on, noise
  suppression on, AGC off on both, voice isolation on only for the combined
  capture.
- CONFERENCE-41: Only the signalling connect is fatal; a connect failure
  notifies state `{connected:false,..., error: <message or 'connection failed'>}`
  and rethrows (the caller swallows it).
- CONFERENCE-42: Publishing is best-effort and degrades: camera+mic from ONE
  capture request; on permission denial retry mic alone once (no camera retry);
  on device error retry mic then camera separately; failures set camOn/micOn
  false and show a notice. The control bar never claims a device that is not
  published.
- CONFERENCE-43: No `mediaDevices` at all (insecure origin) => watch/listen only,
  notice `Camera and microphone need an https connection — you can watch and
  listen, but not publish.`
- CONFERENCE-44: The published microphone is always the processed graph
  (gain -> limiter -> voice gate), never the bare device; if the swap of the
  combined capture fails, an unprocessed mic is re-enabled rather than staying
  silent.
- CONFERENCE-45: Mic mute/unmute toggles the publication (mute/unmute), not a
  republish; if the mic was never obtained, unmute retries acquisition; if
  LiveKit owns an unprocessed fallback mic, toggling disables that one instead.
- CONFERENCE-46: Camera toggle uses LiveKit `setCameraEnabled`; failure leaves
  camera off with notice `Camera unavailable. <grant hint>`; mic failure sets mic
  off with `Microphone unavailable. <grant hint>`.
- CONFERENCE-47: Screen share toggle via `setScreenShareEnabled`; any failure
  (cancel, denied) sets screenOn false silently.
- CONFERENCE-48: State callback shape `{connected,camOn,micOn,screenOn,error?}`
  is emitted on connect, every toggle, every disconnect/teardown. On teardown
  all three flags are reset to false BEFORE the notify.
- CONFERENCE-49: Teardown (own disconnect, server drop, network drop) stops the
  mic graph and releases the device, removes all tiles/screens/audio elements,
  clears per-call volume, mute and reaction-throttle maps, cancels the pending
  device re-read timer, and destroys the camera filter processor.
- CONFERENCE-130: What goes on the wire is decided by LiveKit 2.22.0 defaults the
  client never overrides (`LK/room/defaults.ts`, `LK/room/track/options.ts`,
  `LK/room/participant/publishUtils.ts`); a native publisher must match them for
  the Electron peers to receive the same thing:
  camera capture 1280x720 @30 (`VideoPresets.h720`, 1.7 Mbit/s top layer),
  simulcast ON with layers h180 (320x180, 160 kbit/s, 20 fps) and h360 (640x360,
  450 kbit/s, 20 fps), codec VP8 with `backupCodec: true`; microphone preset
  `music` (48 kbit/s Opus), `dtx: true`, `red: true`, mono
  (`forceStereo:false`), `stopMicTrackOnMute: false`; screen share capture
  ideal 1920x1080 @30 (`ScreenSharePresets.h1080fps30.resolution`), encoded at
  `h1080fps15` (2.5 Mbit/s, 15 fps), `audio: false`; room
  `stopLocalTrackOnUnpublish: true`, `singlePeerConnection: true`; connect
  `autoSubscribe: true`, `maxRetries: 1`, `peerConnectionTimeout` and
  `websocketTimeout` 15 000 ms; reconnect delays (ms)
  `0, 300, 1200, 2700, 4800, 7000, 7000, 7000, 7000, 7000` then give up
  (Disconnected).
- CONFERENCE-131: A screen share the OS or capture backend ends by itself (the
  user pressed the system "stop sharing", the window closed) is unpublished by
  LiveKit (`LK/room/participant/LocalParticipant.ts:2084-2088`), its tile goes,
  but `screenOn` is NOT updated: the bar keeps showing `Stop`. The next press
  calls `setScreenShareEnabled(false)` (a no-op) and flips it to `Share`.
  Native: reproduce, or fix and record as a deviation; never leave a live share
  with the button saying `Share`.
- CONFERENCE-132: A connect failure (CONFERENCE-41) and a `Disconnected` the
  client did not ask for both leave Mumble suspended and the window open until
  the viewer leaves (Mumble resumes only in `leaveConferenceLocal` /
  `leaveMeetingAreaLocal`). After an unrequested `Disconnected` the status reads
  `… connecting` (state `connected:false` with no `error`), the stage is empty,
  the top-bar mic button is hidden, and nothing re-requests a token, not even
  for an area the viewer is still standing in.
- CONFERENCE-133: A received mute request calls LiveKit
  `setMicrophoneEnabled(false)`, which mutes whatever publication has source
  `Microphone`, i.e. our processed track (`LK/.../LocalParticipant.ts:600-622`,
  `track.mute()`), not a second capture; unmuting later goes through
  CONFERENCE-45 on that same publication.

### 2.D Tiles, speakers, participants

- CONFERENCE-50: One tile per participant identity (local one labelled `You`,
  remote labelled by LiveKit name else identity), initials placeholder when no
  video (1 word -> first two letters uppercased; 2+ words -> first letter of
  first and last; empty -> `?`).
- CONFERENCE-51: Screen shares are separate tiles, keyed by track sid, labelled
  `🖥 <You|name>`, drawn "contain" (never cropped); the local camera is
  mirrored, a local screen is not.
- CONFERENCE-52: Camera mute (track muted, not unpublished) shows a black
  "camera off" tile with the placeholder and hides the frozen video; unmute
  restores it. Unpublishing the camera track restores the placeholder too.
- CONFERENCE-53: Active-speaker highlight on tiles (local included) from LiveKit
  `ActiveSpeakersChanged`.
- CONFERENCE-54: A mic-off badge (`🚫`) shows on a tile while that participant's
  microphone is not enabled.
- CONFERENCE-55: The participants list (identity, name, local flag, micOn,
  camOn, volume 0..1, mutedLocally) is re-emitted on connect/disconnect of any
  participant, any track (un)publish or (un)subscribe, any mute change, and any
  volume or local-mute change.
- CONFERENCE-56: Remote audio tracks are attached as hidden elements; they are
  routed to the chosen output device when known and their volume is applied.
- CONFERENCE-57: Participant count subtitle `· N person|people`.
- CONFERENCE-58: People panel rows (`CUI:971-1047`). Order: the local row first,
  then remotes in LiveKit's map order; a row is created the first time an
  identity is seen and then updated in place (never reordered), and rows for
  identities no longer listed are removed. Every row: name (`You` for local) and
  status icons `🎙|🔇` + space + `📷|🚫`. Remote rows add `Mute for all`
  (title `Turn their microphone off for everyone (they can unmute themselves)`,
  disabled while their mic is already off) and a volume row: a mute-for-me
  toggle showing `🔊` (title `Mute for me`) or `🔇` with a red style (title
  `Unmute for me`), a 0..100 slider (value = round(volume*100)) and a `N%`
  readout. A slider that has keyboard/pointer focus is not overwritten by an
  incoming participant update.
- CONFERENCE-59: Speaking highlight and the mic-off badge apply to participant
  tiles only, never to screen-share tiles. Our own tile highlights too.

### 2.E Chat, reactions, mute requests (data channel)

- CONFERENCE-60: Chat: `{t:'chat',text,at}` reliable broadcast; own message is
  echoed locally as `from:'You'`; remote sender label is LiveKit name else
  identity else `?`; `at` falls back to receive time when not a number.
- CONFERENCE-61: Chat log shows `HH:MM` local time, bold sender, escaped HTML,
  capped at 200 lines (oldest dropped), auto-scrolls only when within 24 px of
  the bottom. Sending trims the input and ignores empty text; Enter sends.
- CONFERENCE-62: Reactions: exactly five ids (`up`,`heart`,`laugh`,`clap`,
  `party`). Wire `{t:'react',r:<id>}` reliable broadcast. Receiver ignores
  unknown ids silently. One reaction per participant per 900 ms (both on send
  and receive; own sends also gated).
- CONFERENCE-63: Reaction effect: up to 11 rising emoji particles (global cap 90
  alive), one hero emoji with the sender's name (replaces any previous hero),
  a chiptune jingle, and a 2.6 s badge on the sender's tile.
- CONFERENCE-64: Mute request: `{t:'mute',target:<identity>}` reliable, sent to
  that destination identity only. A receiver that is the target and has mic on
  switches its own mic off and shows `<name> muted you. Press 🎙 Mic to unmute.`;
  the sender sees `Asked <name> to mute.` Not enforcement; no moderator concept.
- CONFERENCE-65: Malformed data packets (not UTF-8 JSON, wrong shape) are
  ignored; unknown `t` values are ignored.
- CONFERENCE-66: The chat input has `maxlength="500"` (UTF-16 code units), so the
  UI cannot send more than 500; the transport and the receiver impose no limit.
  Its keydown never reaches the game or zone-chat handlers (propagation
  stopped). Enter sends the trimmed text if non-empty and clears the input in
  every case. Opening the Chat tab focuses the input.
- CONFERENCE-67: The reaction jingle goes through `sound.ts`: it is silent while
  the viewer's sound is disabled (`soundEnabled=false` -> no AudioContext) and
  scaled by `alertVolume` (0..1). It plays even when the full window is hidden
  (area call in the mini popup), where the visual effect lands in an invisible
  layer (see CONFERENCE-108).

### 2.F Per-listener audio

- CONFERENCE-70: Per-participant playback volume 0..1 and local "mute for me";
  effective element volume = 0 if locally muted else `min(1, volume * master)`;
  master (0..2) comes from shared audio settings.
- CONFERENCE-71: Per-participant volumes persist by display name (else identity)
  across calls, in the store key `pa-conf-peervol`.
- CONFERENCE-72: Audio settings (mic id, speaker id, master, mic gain, VAD
  threshold) are global, persisted under the legacy `pa-zv-*` keys, and changes
  reach a running call: speaker switch, mic switch (only if id changed), gain and
  threshold live, volumes re-applied.
- CONFERENCE-73: Live mic level (0..1, 50 ms cadence, dB-scaled) is reported
  while a call is live, for the bar equaliser and the audio panel meter; it is
  parked at 0 when no call.
- CONFERENCE-74: Keyboard `M` toggles the active call's mic (not while typing).
  Exact gate (`OS:2394-2500`): `KeyM`, not a repeat, no Ctrl/Meta/Alt held, a
  player id exists, the arcade is not open, focus is not an input, textarea or
  select (the `blocked()` helper), and an active call object exists — it does
  NOT require the call to be connected, so it also toggles while connecting.
  The top-bar mic button calls the same `toggleMic` of the active call.
- CONFERENCE-75: The call window's own device pickers (full window and mini
  popup) switch the RUNNING call only; they never write the shared audio
  settings (`switchMic`/`switchSpeaker`/`switchCamera` do not call
  `setAudioSettings`; the `ASUI:82-84` comment saying they do is wrong). Two
  consequences to reproduce: the next call starts on the stored device again;
  and any later settings change during the call (even dragging the gain or
  volume slider) re-applies the STORED mic and speaker when they differ from
  what the call is on, undoing the in-call choice (`LKC:890-899`). Choosing
  `System default` (`''`) in the audio panel during a call does not switch the
  running call at all (only non-empty ids are applied).
- CONFERENCE-76: The audio panel (`ASUI`), the one place the persistent device
  and sink choice is made: rows `Mic` and `Speaker` (selects: first option
  `System default` = `''`, then each device's label else `Device <1-based
  index>`; with no devices of that kind a single disabled `—`; the stored id is
  selected if present, else `System default`); `Mic sens.` slider 0..2000
  (`micGain = value/100`, so 0..20); `Volume` slider 0..200 (`master =
  value/100`); `Threshold` slider 0..100 (`micThreshold = value/100`); every
  input writes `setAudioSettings` immediately (the call follows via
  CONFERENCE-72). `Level` meter: width = round(level*100) %, a threshold marker
  at round(threshold*100) %, lit when `level > 0.001 && level >= threshold`.
  `Test` opens its own mic graph on the stored device (label `Stop` while
  running; failure shows `No mic` for 2000 ms) and re-enumerates devices after it
  succeeds (labels appear only after a grant). While a call feeds the meter,
  `Test` is disabled with title `A call is using the mic — this is its live
  level` and a running test is stopped. Device lists refresh on `devicechange`.
  Sliders that have focus are not overwritten by incoming settings.

### 2.G Devices

- CONFERENCE-80: Device lists (cameras, mics, speakers) are read WITHOUT
  triggering a permission prompt; reported on connect, on `devicechange` and
  again 800 ms after (settle), after each switch, and on LiveKit's
  `ActiveDeviceChanged`.
- CONFERENCE-81: Pickers render only for kinds with 2+ devices; the option label
  is the device label else `<icon> <1-based index>`; the active device is
  selected.
- CONFERENCE-82: Active mic id reported = the capture the graph is on right now,
  else the remembered id, else LiveKit's active input.
- CONFERENCE-83: Switching mic swaps the graph's source without republishing;
  switching camera and speaker use LiveKit `switchActiveDevice`; speaker choice
  is also applied to every audio element the client attached.
- CONFERENCE-84: A speaker change LiveKit made by itself (headset became
  default) updates the client's speaker bookkeeping and element sinks, and the
  picker.
- CONFERENCE-85: The full window's device popover (`CUI:939-969`) has rows
  labelled `📷 Camera`, `🎙 Microphone`, `🔊 Speaker`; with no kind having 2+
  devices it shows `No selectable devices.` The mini popup's own popover
  (`MA:279-300`) differs: labels are the bare icons `📷`, `🎙`, `🔊`, an
  unlabelled device shows the icon alone (no index), it is opened/closed by its
  `⚙` button only (no outside-click close), and it closes when the popup is
  hidden or minimised.
- CONFERENCE-86: Device-switch failure paths: `switchCamera` does not catch (a
  failed `switchActiveDevice` is an unhandled rejection; the camera stays as it
  was and the picker is not re-emitted). `switchMic` with a graph keeps the
  working source when the new device cannot be opened, but still records the
  requested id as `micId`; the picker then shows the device actually captured
  (CONFERENCE-82). `switchSpeaker` swallows LiveKit's error and still routes the
  attached elements.

### 2.H Camera background filters

- CONFERENCE-90: Seven filters: `none`, `blur` (radius 10), `blur-strong` (25),
  `bg-blue`, `bg-office`, `bg-space` (generated 1280x720 images), `bg-custom`
  (viewer's image, cover-fit to 1280x720, JPEG q 0.82, stored if the data URL is
  <= 1,400,000 chars).
- CONFERENCE-91: The chosen filter is remembered (`pa-conf-filter`) and
  re-applied to every freshly published camera track.
- CONFERENCE-92: Any failure (unsupported, assets missing, image bad, processor
  error) falls back to `none`, persists `none`, shows a notice, and leaves the
  camera and meeting untouched.
- CONFERENCE-93: Selecting a filter with no camera published remembers it and
  notices `Filter saved — it applies as soon as your camera is on.`
- CONFERENCE-94: Filter apply/attach calls are serialised.
- CONFERENCE-95: Filter picker (`CUI:724-809`), titled `Camera background`: a
  4-column grid of equal cards (one per filter, in table order), each a preview
  plus caption (the label). Previews: image presets show their background;
  blur presets show the generated `office` background CSS-blurred by
  `blurRadius/6` px (1.7 / 4.2); `none` shows its icon `🚫`. `bg-custom` with no
  stored image captions `Pick…` and opens the file chooser instead of selecting.
  Below the grid `🖼️ Choose an image…` (file chooser, `image/*`); a picked image
  is converted (CONFERENCE-90), the grid rebuilt and `bg-custom` selected. When
  filters are unsupported every card except `none` is disabled and the note
  shows the unsupported hint; when the asset probe fails the note shows the
  missing-assets hint (7.5 for both texts). Picking a card closes the popover.
  The bar's `Filter` button stays lit (`on`) while the filter in force is not
  `none`.
- CONFERENCE-96: Filter notice texts besides CONFERENCE-93: a preset whose
  image cannot be produced -> `That background image could not be loaded.`;
  processor failure -> `Background filter failed: <message|'unknown error'>`;
  a custom image the platform cannot decode -> `That image could not be used as
  a background.` (the previous filter stays). An unknown id given to `select`
  resolves to `none`. Each call constructs its filter state from the store
  (`savedFilter()`), so a choice made in one call carries into the next.

### 2.I Call window (ConferenceUI)

- CONFERENCE-100: Full-viewport window with head (title, `· N people`, status
  `● live` / `… connecting` / error), tiled stage, side panel (Chat/People
  tabs), bottom control bar (Mic, Cam, Share/Stop, Reactions, Filters, Chat,
  People, Devices, Fullscreen, Leave) and a toast banner.
- CONFERENCE-101: Three nested layouts grid -> focus -> theatre; Esc or
  double-click pops exactly one level (popover, then theatre, then focus).
- CONFERENCE-102: Grid picks the column count that maximises 16:9 tile width
  within the stage (gap 8, pad 8, min tile width 120, floor the width).
- CONFERENCE-103: A new screen share focuses itself once per share; a focused
  tile that disappears falls back to another share, else the grid.
- CONFERENCE-104: Theatre = focused picture only, browser-fullscreen; control
  bar fades after 2600 ms of pointer stillness (held while a popover is open);
  leaving fullscreen by any route leaves theatre.
- CONFERENCE-105: Toast notices show for 4 s then fade, replaced by the next one.
- CONFERENCE-106: Meeting-area popup (14 rem wide, draggable by its header,
  position persisted `pa-meet-pos`, minimisable) with mic, cam, devices, expand,
  leave; "expand" retargets the same live call into the full window with no
  reconnect; "minimise" in the full window retargets back.
- CONFERENCE-107: A screen share appearing while the area call is in the popup
  forces expand.
- CONFERENCE-108: Expand and minimise are NOT lossless for the window's own
  state. `ConferenceUI.open()` (on expand) and `close()` (on minimise) empty the
  chat log and the People rows (`CUI:885-907`), so chat received while the call
  was in the popup is gone on expand and the People panel stays empty until the
  next participant event (the `· N people` subtitle is NOT cleared and shows the
  last count, also across calls). Notices raised while the popup is the visible
  view (including every join notice of 4.4, e.g. `Camera blocked — …`) are toasts
  in the hidden window and are never seen; `open()` removes any pending toast
  and in-flight reaction effect. Status, device lists and the filter mark survive.
  (This corrects the earlier claim in 4.2 that the window "is current when
  expanded".)
- CONFERENCE-109: Window controls not listed in CONFERENCE-100: the side panel is
  closed at first with the Chat tab selected; a bar `Chat`/`People` press, or a
  panel tab press, toggles the panel off when that same tab is already showing,
  else shows it on that tab. The focused tile carries three overlay buttons: `▦`
  (title `Back to the grid (Esc)`, back to grid), `👥` (show/hide the filmstrip,
  class `strip-collapsed`; an empty filmstrip is hidden too) and `⛶` (theatre).
  In theatre `▦`, `👥` and the bar's `Full` are hidden. `Full` toggles fullscreen
  of the window and is lit while the window holds fullscreen; `close()` leaves
  fullscreen if the window holds it. Bar paint (`CUI:922-937`): Mic icon `🎙️`
  or `🔇` (dimmed `off` when off), Cam `📷` or `🚫` (dimmed when off), Share
  label `Share` or `Stop` (lit `on` while sharing); the Devices/React/Filter
  buttons are lit while their popover is open. Leave is the danger-coloured
  `🚪 Leave`. The minimise button `🗕` (title `Minimize`) shows only when the
  handler set provides `minimize` (area calls).
- CONFERENCE-135: Meeting-area popup details (`MA`): fixed bottom-right (inset
  0.75 rem, shifted left by docked side windows), width 14 rem; header = title,
  status (`● live` / `… connecting` / error), minimise button `🗕`/`🗖` (titles
  `Minimise (the call keeps running)` / `Restore`). Minimised = header only, the
  stage stays mounted so media keeps playing (and adaptive stream pauses the
  hidden video). Initial and post-leave state `{connected:false, micOn:true,
  camOn:true}`. Controls: `🎙`/`🔇`, `📷`/`🚫` (dark red background when off),
  `⚙` devices, `⛶` expand (title `Switch to full meeting view`), `📵` leave
  (danger). Stage: 2-column grid of 4:3 tiles, max height 14 rem, scrolls; the
  screens container is never shown in the popup. "Elsewhere" line: hidden when
  the list is empty, else `📍 elsewhere in this room: ` + the first 3 names
  joined by `, ` + ` +<rest>` when more, with a tooltip listing all names; it is
  recomputed on every roster that contains us (members whose own anchor is
  known and differs from ours) and is NOT cleared when the call ends. Drag by
  the header (not from its button): position clamped to the window, stored as
  `pa-meet-pos` on release, re-applied (clamped) on every show.

### 2.J Desktop screen-share source

- CONFERENCE-110: In Electron, `getDisplayMedia` is answered by the main
  process: the first `screen:` source (else first source of any kind) is granted;
  a one-shot pending choice from `pickScreenSource` wins if still present.
  No source or enumeration failure => request rejected => screenOn false.
- CONFERENCE-111: `pickScreenSource()` (preload bridge) picks `sources[0]` and
  records it for the next display-media request; it is never called by the
  shipped client (see 6.14).
- CONFERENCE-112: The Electron app registers no permission request or check
  handler (`desktop/src/main.ts` has no `setPermissionRequestHandler`,
  `setPermissionCheckHandler` or `askForMediaAccess`), so camera and microphone
  requests are granted by Electron's default without any in-app prompt; the only
  gate is the OS (macOS TCC camera/microphone/screen-recording consent). The
  Firefox/browser `grantHint` texts therefore never apply on desktop (D-3). It
  also sets no Chromium switch for Wayland/PipeWire capture; whatever its bundled
  Chromium does by default is the reference behaviour.
- CONFERENCE-113: Screen-share source selection on desktop is "whole primary
  screen" with no user choice (CONFERENCE-110): the first source whose id starts
  `screen:` is the one Chromium lists first, with window sources skipped unless
  no screen exists.

### 2.K TV picture packing (client media pipeline)

The television dialog, its strings and the upload request are in `ui.md`
(Television bullet). This section is the PACKER the dialog calls
(`packTvPicture(file)`, `TVP:73-117`), which `ui.md` did not read, plus the
wire bounds it packs to. All numbers come from `TVS` and are shared with the
server's gate, so they are the contract.

- CONFERENCE-120: Input: a file larger than 50 MiB (52 428 800 bytes) is refused
  with `That file is too big (50 MB at most).` before reading. A file whose first
  6 bytes are `GIF87a` or `GIF89a` goes through the own GIF decoder (every
  frame); anything else through the platform image decoder as ONE still frame
  (an animated WebP/APNG yields its first frame); a decode failure throws
  `That file is not a picture this browser can open.` The platform decode
  (`createImageBitmap`) applies EXIF orientation by default, so a rotated JPEG
  is packed upright; native must do the same.
- CONFERENCE-121: Frame size: `s = min(1, 128/w, 96/h)`, `frameW = max(1,
  round(w*s))`, `frameH = max(1, round(h*s))` — aspect kept, never upscaled. For a
  GIF `w,h` is the logical screen size, not a frame's.
- CONFERENCE-122: Sheet layout `tvGrid(frameW, frameH, n)`: `cols = max(1,
  min(n, floor(2048 / max(1, frameW))))`, `rows = max(1, ceil(n / cols))`,
  `width = cols*frameW`, `height = rows*frameH`; frame `i` at
  `x = (i mod cols)*frameW`, `y = floor(i/cols)*frameH`. The server rejects a PNG
  whose dimensions differ from exactly this.
- CONFERENCE-123: Delays: `tvFrameDelay(ms) = n = round(Number(ms)); n
  non-finite or n <= 10 -> 100; else min(n, 10000)`. A still image is one frame
  with delay `[100]`. A GIF delay is its GCE value x 10 ms (0 when there is no
  GCE).
- CONFERENCE-124: Thinning (`thinFrames`, `TVP:43-55`): with n <= 48 frames keep
  all, delays mapped through `tvFrameDelay`. With n > 48 keep source indices
  `floor(k*n/48)` for k = 0..47; kept frame k lasts the SUM of `tvFrameDelay`
  over source frames `[keep[k], keep[k+1])` (the last one to n), capped at 65 535.
  The server re-applies `tvFrameDelay` to every delay, so a sum above 10 000 is
  stored as 10 000 (the loop then runs shorter than the original; reproduce).
- CONFERENCE-125: GIF parse (`GIF:52-129`): logical screen 1..4096 on each side
  else error `GIF is <w>×<h>`; global palette when flag 0x80 (size
  `3*2^((flags&7)+1)`); background colour index and aspect ignored. Blocks:
  `0x3B` ends; a missing trailer is tolerated (end of data ends); `0x21 0xF9`
  GCE: transparent index if flag bit 0, disposal `(flags>>2)&7`, delay; the GCE
  applies to the NEXT image only and then resets; every other extension
  (including NETSCAPE loop count — a television always loops) is skipped;
  `0x2C` image: left, top, w, h, local palette when 0x80, interlace 0x40, LZW
  minimum code size must be 1..11 (`bad LZW code size`); any other block ->
  `unknown GIF block 0x<hex>`; reading past the end -> `GIF ends early`. Limits:
  more than 5000 frames -> error; 0 frames -> `GIF has no frames`;
  `frames*W*H > 400 000 000` -> `GIF is too large to decode`.
- CONFERENCE-126: GIF decode and compositing (`GIF:131-252`): LZW with code
  widths up to 12, clear/EOI codes, the KwKwK case, garbage before the first
  literal skipped, and a SHORT stream tolerated (unfilled indices stay 0); a
  dictionary or stack overrun ends that frame. Interlaced rows map through passes
  (0,8),(4,8),(2,4),(1,2). Compositing onto a W x H RGBA screen initialised to
  transparent black: a pixel is written (alpha 255) unless its index is the
  transparent one or falls outside the palette; pixels outside the screen are
  dropped. After a frame is handed out: disposal 2 clears the frame's rectangle
  to TRANSPARENT (not the background colour), disposal 3 restores the snapshot
  taken just before this frame was drawn, 0/1 leave it. Every frame is
  composited even when not kept; only kept frames are emitted.
- CONFERENCE-127: Output: each kept full-screen frame (or the still bitmap) is
  drawn scaled into its cell with high-quality smoothing, the sheet is encoded as
  an 8-bit RGBA non-interlaced PNG (the server refuses other bit depths and
  interlacing) and returned as `{png, frameW, frameH, delays}`. The result must
  stay within the server's 3 MiB byte cap (`MAX_TV_PNG_BYTES`); the largest legal
  sheet (48 frames of 128x96 = 2048x288) is about 2.36 MB raw RGBA, so any
  non-pathological PNG encoder fits.
- CONFERENCE-128: Upload and fetch contract (summary; the dialog flow is in
  `ui.md`): `POST /tv/screen`, body = the PNG, header `x-pixel-tv` = JSON
  `{"ticket","frameW","frameH","delays"}` (header at most 2048 bytes);
  `POST /tv/screen/clear` with `x-pixel-tv: {"ticket"}`. Server answers
  (`server/src/tvScreenApi.ts`): 401 `unauthorized`; 400 `missing or malformed
  metadata`, `bad frame count` (0 or > 48 delays) or the gate's reason (`not
  bytes`, `over 3145728 bytes`, `not a PNG`, `bit depth <n>`, `interlaced`,
  `empty`, `<w>×<h> is too many pixels`, `frame <w>×<h>`, `<n> frames`,
  `<w>×<h> is not <n> frames of <fw>×<fh>`, `undecodable (<msg>)`); 403 `walk up
  to the television again` (ticket missing, expired after 10 min, used, or
  issued to another account); 200 `{ok:true}`. Authentication is the session
  cookie in a browser and `Authorization: Bearer` on desktop (the server accepts
  either), and the server's cross-origin preflight allows the `X-Pixel-Tv`
  header for the desktop origin. The picture itself is fetched from the synced
  `/tv/<zone>/<col,row>/<hash>` URL with the same authentication; only the
  current hash answers (others 404), `Cache-Control: private, max-age=31536000,
  immutable`.
- CONFERENCE-129: The packer runs on the viewer's own file; its bounds exist so
  an absurd file fails with a message rather than exhausting memory. Native must
  keep the same bounds (50 MiB read cap, 4096 side, 5000 frames, 4e8 work
  pixels) and must not block the render loop while decoding (run it off the UI
  thread; the browser version blocks the tab, which the budget does not allow).

---

## 3. Contracts

### 3.1 Colyseus messages (channel `m`, server -> client, plus client -> server)

All client -> server handlers are untrusted-input handlers; see the server
checks recorded beside each.

#### 3.1.1 Client -> server

| Message | Payload | Server behaviour | Ref |
|---|---|---|---|
| `actionApproach` | `{col,row}` (furniture anchor tile) | walks the avatar to the item; on arrival a `meetingRoom` action adds the avatar to key `furniture:col,row` and broadcasts `meetingRoomMembers` | `SR:2276-2286` |
| `meetingRoomLeave` | `{col,row}` | removes the avatar from `furniture:<col,row>` (floor of `Number`), broadcasts roster; unknown key is a no-op | `SR:1352-1358` |
| `meetingRoomToken` | `{source:'furniture'\|'tile', col, row, password?}` | see 3.1.3 | `SR:1444-1491` |
| `meetingRoomList` | none | needs `userId`; replies `meetingRoomList` | `SR:1405-1417` |
| `meetingRoomCreate` | `{col,row,ttlDays,password?}` | see 3.2 | `SR:1367-1403` |
| `meetingRoomDelete` | `{slug}` | owner only; replies `meetingRoomDeleted` | `SR:1419-1432` |
| `voiceChannel` | `{name}` | Mumble channel report, unrelated | `SR:1698` |

`password` on `meetingRoomToken` is accepted in the type and never read.
The `meetingRoomJoin` message no longer exists (membership is by presence).

Exact client payloads: the monitor path spreads its remembered anchor, so
`meetingRoomToken` is sent as `{col,row,name,source:'furniture'}` and the
`meetingRoomLeave` that precedes switching calls as `{col,row,name}`
(`OS:4165,4199,4424`); the clicked-again leave is `{col,row}`
(`OS:4154`). The area path sends `{col,row,source:'tile'}`. The server ignores
`name`; a native client may omit it (wire-compatible). `meetingRoomCreate` sends
`{col,row,ttlDays,password}` with `password` absent when empty.

#### 3.1.2 Server -> client

`meetingRoomMembers` (`SR:884-905`), broadcast to all clients in the zone when a
roster changes and sent to each joining client once per existing roster
(`SR:676`):

```
{ type:'meetingRoomMembers',
  source:'furniture'|'tile',
  col:int, row:int,            // roster address: furniture anchor, or the tile
                               // area's canonical anchor (named calls) / anchor
  video:boolean,
  members:[{ id:int, name:string, col?:int, row?:int }] }  // col,row = member's OWN area anchor (tile)
```

- An empty `members` array means the roster emptied (the server deletes the set).
- `name` is the avatar's `folderName` else `Guest`.
- `source` is `'furniture'` when the key cannot be parsed and cannot be mapped.
- The client keys rosters by the string `"<col>,<row>"` of the message address.
  Keys for `furniture` and `tile` share one namespace on the client for the
  call-state variables but are dispatched to different handlers
  (`OS:915-918`).

`meetingRoomToken` reply (`SR:1478-1489`, `SR:1461`):

```
success: { type:'meetingRoomToken', source, col, row, url:string, token:string,
           room:string, video:boolean }
config:  { type:'meetingRoomToken', source, col, row, error:'not-configured' }
```

`col,row` echo the REQUEST values (after `Math.floor(Number(...))`), and the
client matches on them. `source` is `'tile'` only if the request said exactly
`'tile'`, otherwise `'furniture'` (any other string is treated as furniture).
`room` is informational for the client (the client never uses it to connect
other than for the guest page title).

`meetingRoomCreated` -> `{slug, expiresAt}` or `{error:string}`; `meetingRoomList`
-> `{rooms:[{slug,label,createdAt,expiresAt,hasPassword,expired}]}`;
`meetingRoomDeleted` -> `{slug}` or `{slug,error:'not found'}`.

Error strings the create path can produce: `sign-in required`,
`too many active rooms — close one first`,
`weak password (must be 8-128 characters)`.

#### 3.1.3 Token minting and gate (`meetingRoomToken`)

Order (`SR:1444-1491`):

1. Must have a player id for this session, else silent return.
2. `col,row = Math.floor(Number(msg.col|row))` (NaN is not rejected here; a NaN
   produces a key that no roster contains and the call returns silently).
3. `key`: for `tile`, the key of the meeting area at (col,row) (named call:
   `tile:n:<slug>:v<0|1>`; unnamed: `tile:<anchorCol>,<anchorRow>`), or `''`
   when no area is there; for `furniture`, `furniture:<col>,<row>`.
4. If our player id is not in `meetingRooms[key]`: return, NO reply.
5. If `LIVEKIT_URL`, `LIVEKIT_API_KEY` or `LIVEKIT_API_SECRET` is unset: reply
   `error:'not-configured'`.
6. Room name (3.3) then mint; if `mintVoiceToken` returns null, return, no reply.

Silence in steps 1, 2/4 and 6 is a contract: the native client must not treat
"no token reply" as an error value and must tolerate waiting indefinitely
(status text stays `… connecting`).

### 3.2 `meetingRoomCreate` rules (`SR:1367-1403`)

- `userId` from the authenticated session; missing => `sign-in required` reply.
- `actionAt(col,row)?.kind` must be `'meetingManager'`; otherwise silent return.
- `countActiveByOwner(userId) >= 100` => `too many active rooms — close one first`.
- `password` coerced to `''` unless a string; if non-empty and `length < 8` or
  `> 128` => `weak password (must be 8-128 characters)`. (Lengths are UTF-16
  code units.)
- `ttlDays = min(180, max(1, floor(Number(msg.ttlDays)) || 7))`.
- Row: slug `randomBytes(16).toString('base64url')` (22 chars), `label ''`,
  `expiresAt = now + ttlDays * 86400000`, `pw_hash` scrypt-hashed
  (`meetingRoomStore.ts:85-97`). Expiry grace for deletion is 24 h after expiry,
  hourly sweep.
- Reply is only `{slug, expiresAt}`; the client builds the link itself.

### 3.3 LiveKit room name and identity

Derivation (`voice/livekit.ts:16-18`, `SR:1465-1476`, `meetingRoomApi.ts:88`):

```
voiceRoomName(ns, suffix) = (ns + '-' + suffix).replace(/[^A-Za-z0-9_-]/g, '-')
ns = PIXEL_VOICE_PREFIX (trimmed) else persisted settings key 'voiceNs'
     ('v' + 8 hex chars, created once)

monitor (furniture):  suffix = <zoneId> + '-' + conferenceKey(name,col,row)
                      conferenceKey = 'n:' + slug   if meetingSlug(name) != ''
                                      'p:' + col + ',' + row  otherwise
                      meetingSlug(n) = trim, lowercase, [^a-z0-9]+ -> '-',
                                       strip leading/trailing '-', slice(0,32)
                      (shared/src/protocol.ts:333-345)
                      the `name` is the PLACED item's `name` found at exactly
                      (col,row) in the server's layout, else undefined.

area, named:          key = 'tile:n:<slug>:v<0|1>'
                      suffix = <zoneId> + '-meet:' + 'n:<slug>:v<0|1>'
area, unnamed:        suffix = <zoneId> + '-meet:' + '<col>,<row>'
                      where col,row are the REQUEST values (not recomputed)

guest room:           suffix = 'meet-' + <slug>      (no zone id)
```

The client never computes any of this. A native client sends the address it
received in the roster and trusts `url`, `token`.

Identity and name inside the token (`livekit.ts:23-30`, `SR:1023-1025`):

| Where | identity | name |
|---|---|---|
| zone call | `p<avatarId>` | avatar `folderName`, else `Guest-<id>` |
| guest page | `meet-<uuid v4>` | submitted/cleaned name or account display name |

Grants: `roomJoin: true, room, canPublish: true, canSubscribe: true,
canUpdateOwnMetadata: true`; TTL `'1h'`. `canPublishData` is not set, so the
LiveKit default (true) applies. The token's expiry is not re-requested by the
client; a call longer than one hour relies on LiveKit's own token refresh
(server pushes refreshed tokens to the connected client), which the native SDK
must also honour.

The identity form `p<id>` is stable for proximity features and is the ONLY thing
the client may rely on to map a LiveKit participant to an avatar; the client
conference code does not do that mapping today.

### 3.4 LiveKit data channel (all clients)

Transport: `localParticipant.publishData(bytes, {reliable:true[,
destinationIdentities]})`, no topic. Payload is UTF-8 JSON, object with a string
`t`.

| `t` | Fields | Sender emits | Receiver accepts when |
|---|---|---|---|
| `chat` | `text:string, at:number(ms epoch)` | `{"t":"chat","text":...,"at":Date.now()}` | `typeof text === 'string'`; `at` number else now |
| `mute` | `target:string` (identity) | with `destinationIdentities:[target]` | `target === own identity`; receiver acts only if its mic is on |
| `react` | `r:string` | `{"t":"react","r":"<id>"}` | `r` among the five ids AND not within 900 ms of that sender's previous accepted reaction |

Key order in emitted JSON is exactly as written in the table (`chat`:
`t,text,at`). There is no `from` field; the sender is whoever LiveKit says sent
the packet (`p?.name || p?.identity`). A packet with no sender (server-originated)
is labelled `?` for chat and ignored for mute; for react it is keyed under `?`.
There is no rate limit on chat, and no length limit in the transport or on
receive; the only bound is the UI input's `maxlength` of 500 UTF-16 units
(CONFERENCE-66), so the shipped UI never SENDS more than 500 but accepts any
length from others. Receive-side rendering escapes `& < > " '`.

Reaction table (id, emoji, label, jingle notes `freq Hz,start s,dur s,vol,wave`,
peak shared `V = 0.1`):

| id | emoji | label | notes |
|---|---|---|---|
| `up` | 👍 | Thumbs up | 523.25,0,0.1,V,tri; 783.99,0.09,0.16,V,tri |
| `heart` | ❤️ | Love it | 659.25,0,0.18,0.9V,sine; 987.77,0.08,0.3,0.8V,sine |
| `laugh` | 😂 | Funny | 880,0,0.07,V,sq; 1108.73,0.08,0.07,V,sq; 880,0.16,0.1,V,sq |
| `clap` | 👏 | Applause | 1500,0,0.04,0.8V,sq; 1300,0.07,0.04,0.8V,sq; 1600,0.13,0.05,0.8V,sq |
| `party` | 🎉 | Celebrate | 523.25,0,0.07,V,tri; 659.25,0.07,0.07,V,tri; 783.99,0.14,0.07,V,tri; 1046.5,0.21,0.22,V,tri |

Note-playing: each note has `peak = vol * alertVolume` (the viewer's alert
volume from `client/src/sound.ts`), an immediate gain at peak and an exponential
ramp to 0.001 at `start + dur`; skip when peak <= 0. (`sound.ts:74-89`). Nothing
plays while the viewer's sound toggle is off (`audioContext()` returns null).

Effect constants: particles per reaction 11, global particle cap 90, particle
lifetime cap 4200 ms, hero 1700 ms (+300 ms safety), tile badge removed after
2600 ms (animation 2.2 s). Particle left 3..94 %, size 1.6..3.1 rem, drift -90..90
px, rotation -40..40 deg, duration 2.4..3.4 s, delay 0..0.5 s, all uniform
random. Hero shown at 50 % x, 44 % y. `prefers-reduced-motion` hides the rising
particles but keeps the hero.

### 3.5 Guest REST API (public, pre-auth)

All paths are on the server's one port, registered before the login gate
(`index.ts:296-300`), CSP/frame rules are the server's.

`GET /meet/:slug` -> `text/html` of `client/dist/meet.html` (`404 not built` if
absent). The Electron app never uses any of the three routes (CONFERENCE-35);
they are listed because a native in-app guest join (optional, D-4) would speak
the two JSON routes, and because the share link the kiosk copies points at the
HTML route.

`GET /meet/:slug/info` (`meetingRoomApi.ts:62-66`):

```
200 {"exists":false}                                     unknown/expired/owner disabled
200 {"exists":true,"needsPassword":bool,"authenticatedAs":string|null}
```

`authenticatedAs` is the account display name when the request carries a valid
session cookie or a valid desktop `Authorization: Bearer <token>`; else null.
Client treats any non-2xx or network error as `{exists:false}`. Request headers
used by the client: `credentials: 'include'`, `cache: 'no-store'`, plus
`Authorization: Bearer <token>` on desktop when a token is stored.

`POST /meet/:slug/join` (`meetingRoomApi.ts:68-101`), JSON body limit 4 KiB,
`Content-Type: application/json`, body `{"name":string,"password":string}`:

| Status | Body | Cause |
|---|---|---|
| 200 | `{token,url,room,name}` | success |
| 400 | `{error:'name required'}` | no authenticated name and cleaned submitted name is empty |
| 401 | `{error:'wrong password'}` | locked room and wrong password, OR throttled |
| 404 | `{error:'not found'}` | unknown, expired, or owner disabled |
| 500 | `{error:'token mint failed'}` | mint threw |
| 503 | `{error:'not-configured'}` | LiveKit env missing or mint returned null |

Order of checks: room exists/usable (404) -> name (400) -> password (401, only if
locked) -> voice configured (503) -> mint. Name is `cleanName(name, 32)`:
whitespace runs collapsed to one space, trimmed, cut to 32 UTF-16 units, trailing
lone high surrogate dropped. An authenticated caller's display name is used
verbatim and the submitted name ignored. `res.ok ? data : {error: data.error ??
'error <status>'}` is how the page reads it; the page ignores anything else.

Throttle key: `meet:<slug>:<req.ip>`; a wrong guess or a throttled attempt calls
`noteFail`; a correct one `clearFails`. Limit 10 failures per key in a sliding
60 s window (`throttle.ts:8-9,16-39`); every failure extends the window; the map
is cleared if it exceeds 10 000 keys. `req.ip` depends on the server's trust
proxy setting; a native client must not try to spoof it.

Name coupling: when the client receives `name` it displays it as the call title
suffix `Meeting room (<name>)`.

### 3.6 Constants (all in one place)

| Constant | Value | Ref |
|---|---|---|
| Reaction min gap | 900 ms | `LKC:109` |
| Device settle re-read | 800 ms | `LKC:114` |
| Token TTL | 1 h | `livekit.ts:27` |
| Meeting-room active cap per owner | 100 | `meetingRoomStore.ts:37` |
| Meeting-room password min / max | 8 / 128 | `meetingRoomStore.ts:42`, `userStore.ts:19` |
| Create ttl choices / hard clamp | 1,7,14,30,90,180 d / 1..180 d | `OS:1900-1910`, `SR:1393` |
| Guest join body limit | 4 KiB | `meetingRoomApi.ts:57` |
| Guest name max | 32 | `meetingRoomApi.ts:73` |
| Join password throttle | 10 / 60 s | `throttle.ts:8-9` |
| Mic level tick | 50 ms | `micGraph.ts:14` |
| Gate hold | 250 ms | `micGraph.ts:17` |
| Mic gain ceiling | 20 | `micGraph.ts:21`, `audioSettings.ts:19` |
| Limiter | threshold -6 dBFS, knee 0, ratio 20, attack 0.003 s, release 0.25 s | `micGraph.ts:100-104` |
| Analyser | fftSize 512 | `micGraph.ts:108` |
| Mic context rate | 48000 Hz | `micGraph.ts:127,141` |
| Level scale | `clamp((20*log10(rms or 1e-7) + 60) / 50, 0, 1)` | `micGraph.ts:263-264` |
| Grid gap / pad / min tile | 8 / 8 / 120 px | `CUI:332-335` |
| Dblclick ignore after focus | 700 ms | `CUI:337` |
| Theatre idle hide | 2600 ms | `CUI:339` |
| Toast visible / removed | 4000 / 4500 ms | `CUI:1057-1061` |
| Chat log cap | 200 lines | `CUI:1072` |
| Particle cap / per reaction | 90 / 11 | `reactions.ts:102-103` |
| Filter background size | 1280x720 | `videoFilters.ts:51-52` |
| Custom bg store cap | 1 400 000 chars | `videoFilters.ts:57` |
| Blur radius | 10 / 25 | `videoFilters.ts:61-62` |
| Chat input max length | 500 UTF-16 units (UI only) | `CUI:420` |
| Copy-link feedback (manage row) | 1500 ms | `OS:1842` |
| Generated password | 12 chars, 56-symbol alphabet, `byte % 56` | `generatePassword.ts:4-9` |
| Create dialog password input maxlength | 128 | `OS:1905` |
| Elsewhere line | first 3 names, then ` +N` | `MA:162-164` |
| Mini popup width / stage max height | 14 rem / 14 rem | `MA` CSS |
| Audio panel slider ranges | gain 0..2000, volume 0..200, threshold 0..100 (all /100) | `ASUI:47-49` |
| `Test` failure label | `No mic` for 2000 ms | `ASUI:130-131` |
| LiveKit publish/capture defaults | see CONFERENCE-130 | `LK/room/defaults.ts` |
| TV frame bound | 128 x 96, never upscaled | `TVS:21-22` |
| TV frames | at most 48 (thinned evenly) | `TVS:24` |
| TV sheet max width | 2048 px | `TVS:26` |
| TV delay | <= 10 ms -> 100; max 10 000 ms; thinned sum cap 65 535 | `TVS:34-41`, `TVP:53` |
| TV source file cap | 50 MiB | `TVP:30` |
| GIF bounds | side 4096, 5000 frames, 4e8 work pixels | `GIF:21-24` |
| TV PNG upload cap / header cap | 3 MiB / 2048 bytes | `sheetPng.ts:179`, `tvScreenApi.ts:38` |
| TV ticket TTL | 10 min | `tvTickets.ts:20` |

### 3.7 Shared audio settings (cross-feature contract)

Defaults and clamps (`audioSettings.ts:44-66,82-96`):

| Field | Key | Type | Default | Clamp |
|---|---|---|---|---|
| `micId` | `pa-zv-mic` | string | `''` (system default) | none |
| `speakerId` | `pa-zv-speaker` | string | `''` | none |
| `master` | `pa-zv-master` | number | 1 | 0..2 |
| `micGain` | `pa-zv-micgain` | number | 1 | 0..20 |
| `micThreshold` | `pa-zv-micthresh` | number | 0 | 0..1 |

Non-finite parse falls back to the default of that field (for `setAudioSettings`
to the previous value). `setAudioSettings` writes only changed keys, notifies
every listener with a copy, and a no-change patch notifies nobody. Storage
failure is silent; settings stay live in memory. `pa-zv-proximity` is NOT part
of this and no longer exists.

Device ids are WebView/browser opaque ids. A native client has a different id
space (see 5 and 7). Which of the following is chosen is a **decision to make
once**: either define native device ids as stable strings and keep the keys
(stored ids from the Electron client will simply not match and fall back to
default), or keep a parallel set of native keys. Either way an id that no longer
exists must degrade to the system default, never to failure.

### 3.8 Camera filter store keys

| Key | Value | Notes |
|---|---|---|
| `pa-conf-filter` | one of the seven ids | invalid -> `none`; `bg-custom` with no stored image -> `none` |
| `pa-conf-filter-image` | `data:image/jpeg;base64,...` | at most 1 400 000 chars; larger images live only in memory for the session |
| `pa-conf-peervol` | JSON object name-or-identity -> 0..1 | non-finite values dropped, rest clamped |
| `pa-meet-pos` | `{left,top}` | area popup position, clamped on use to the window |

### 3.9 Segmentation assets (filters)

Self-hosted by the server's client build, never a CDN: model
`GET /mediapipe/selfie_segmenter.tflite` (about 250 KB), WASM fileset under
`/mediapipe/wasm/` (`vision_wasm_internal.{js,wasm}`,
`vision_wasm_nosimd_internal.{js,wasm}`). Availability probe is
`HEAD /mediapipe/selfie_segmenter.tflite` with `cache: 'no-store'`, once per
page, `r.ok`. This path is part of the client BUILD (public allow-list), and
the server is fixed, so a native client may fetch the same model over
`serverFetch` semantics but SHOULD vendor it instead (see section 8).
The processor modes used are `background-blur {blurRadius}` and
`virtual-background {imagePath}`. Filter images are JPEG q 0.86 for generated
presets.

Generated presets (colours/geometry, deterministic): `blue` linear gradient
(0,0)->(0.3w,h) `#2f66b0` 0, `#1d3f74` 0.55, `#0d1b33` 1, plus radial spot at
(0.5w,0.42h) radius 0.7h `rgba(120,175,235,0.35)`->0, vignette 0.35. `office`
vertical gradient `#3a3531` 0, `#262422` 0.62, `#1b1917` 0.62001, `#141312` 1;
wall grid 32 px `rgba(255,255,255,0.025)` 1 px; poster rect `#c51a1b` at
(0.08w,0.16h,0.11w,0.22h) with 6 px `#0a0908` stroke; plant of 7 ellipses
`#2f5d3a` centred (0.88w,0.52h) radii (0.012w,0.13h) angles `-pi/2 + (i-3)*0.32`,
pot `#6b4a2f` rect (0.86w,0.55h,0.04w,0.09h); vignette 0.5. `space` fill
`#05060b`, nebula radial at (0.72w,0.28h) radius 0.6w stops
`rgba(90,60,160,0.5)`, `rgba(40,30,90,0.25)` at 0.5, `rgba(5,6,11,0)`; 420 stars
from an LCG (`s = (s*1664525 + 1013904223) >>> 0`, seed `0x51a5e`, value
`s/4294967296`), size 2 (90 %) else 3, alpha `0.25 + r*0.75`, position
`floor(r*w), floor(r*h)` in draw order size-test, alpha, x, y; vignette 0.35.
Vignette = radial gradient from `(w/2,h/2)` radius `min(w,h)*0.2` to radius
`max(w,h)*0.72`, black alpha 0 -> strength.

### 3.10 Desktop IPC (reference; native does not need it)

Channel `pixelDesktop:pickScreenSource` returns `{id}|null`
(`desktop/src/ipc.ts:26,340`, `main.ts:355-366,436`). The display-media handler
is `session.defaultSession.setDisplayMediaRequestHandler` (`main.ts:373-390`):
`desktopCapturer.getSources({types:['screen','window'], thumbnailSize:0x0})`;
choose pending id if found, else first id with prefix `screen:`, else
`sources[0]`; grant `{video: source}`; no audio is granted; on empty or error
`callback({})`. Selection is NOT shown to the user in Electron (no picker UI). On
Wayland the portal draws its own picker.

---

## 4. State machines and ordering rules

### 4.1 Monitor call (furniture source)

```
IDLE
  click monitor -> confirm dialog
     cancel                         -> IDLE
     ok: [leave current monitor/area call if any]
         pendingConference = {col,row,name}
         send actionApproach{col,row}                    -> WALKING
WALKING
  meetingRoomMembers(source:furniture) for key==pending and our id in members
     -> myConference = pending; pending = null
        send meetingRoomToken{col,row,source:'furniture'} -> AWAITING_TOKEN
  another action / seat / double-click floor / right-click warp / kart
    (exact list: CONFERENCE-14; NOT an appliance click or a single floor
    click)                                     -> pending cleared -> IDLE
  roster contains us but pending was cleared  -> nothing (CONFERENCE-15)
AWAITING_TOKEN
  token reply, matching col,row:
     error or missing url/token -> open window, status 'Video not configured on the server.' (never connects)
     ok -> open window (title), construct conference, Mumble suspend('conference'), connect
  roster drops us                -> LEAVING
CONNECTED
  leave (button / click monitor) -> send meetingRoomLeave, LEAVING
  roster drops us                -> LEAVING
LEAVING (local)
  disconnect, close window, Mumble resume('conference'), refresh bar -> IDLE
```

A token reply for a different `col,row` than `myConference` is ignored. The
`window` is opened BEFORE the conference object is constructed because the window
owns the stage container the tiles render into.

### 4.2 Meeting-area call (tile source)

```
OUTSIDE
  roster(source:tile) contains us and key != myMeetingAreaKey
     -> myMeetingAreaKey = key
        joinMeetingAreaVideo(anchor = {col,row} of the message)
IN_AREA_NO_CALL      (briefly)
  [leave monitor call first if in one]
  myMeetingArea = anchor; expanded=false; popup title=meetingRoomName(col,row)
  popup visible, mini handlers set
  send meetingRoomToken{col,row,source:'tile'}
IN_AREA_CALL
  token reply (match col,row): construct conference into popup stage/screens,
     Mumble suspend('meetingArea'), connect
  roster again for same key       -> no restart
  our id missing from roster for our key
     -> myMeetingAreaKey = null (if equal) and teardown
  leave button                    -> local teardown only; myMeetingAreaKey stays;
                                     no auto re-join until a roster without us arrives and
                                     one with us arrives again
  screen count 0 -> >0 while mini -> expand
EXPANDED
  retarget tiles/screens/audio elements into the window's stage, popup hidden,
  window opened with title; minimise -> retarget back, window closed
```

Notes: the popup title comes from `layout.tileActions[row*cols+col].meetingRoomName`
at the message address (canonical anchor for named merges). Timing/ordering
hazard preserved on purpose: state/devices/participants/chat/reaction callbacks
are forwarded to the full window even while the popup is the visible view; the
popup itself gets only state and devices. This keeps the window's status and
device lists current, but NOT its chat log, People rows or toasts, which
`open()` clears on expand (CONFERENCE-108). Area-to-area walks depend on the
server broadcasting the old key first (CONFERENCE-16). Callbacks from a conference instance that is
no longer `this.conf`/`this.meetingConf` MUST be ignored for `onState` and
`onMicLevel` (guard by identity); the other callbacks are not guarded.

### 4.3 `connect()` ordering (`LKC:185-253`)

1. `camOn := (video !== false)`.
2. Read shared audio settings; remember `speakerId` if set; subscribe to settings
   changes (previous subscription dropped).
3. Create the LiveKit `Room` with the options in CONFERENCE-40 and register event
   handlers (3 below).
4. `room.connect(url, token)`; on failure: notify state with the error text and
   rethrow. (The caller swallows it; the UI shows the error in the status field
   and stays up. There is no automatic retry by the client; reconnect on
   transient loss is the LiveKit SDK's own behaviour.)
5. `publishLocalMedia(enableCamera)` (4.4).
6. Ensure a tile for the local participant, then every remote participant.
7. `notify()`; `emitParticipants()`; report the remembered filter via
   `onVideoFilter`; `await emitDevices()` (labels unlocked by the publish).

Event wiring: `TrackSubscribed`/`TrackUnsubscribed` -> add/remove (remote);
`LocalTrackPublished` -> add (and re-apply the camera filter for camera source);
`LocalTrackUnpublished` -> remove; `TrackMuted`/`TrackUnmuted` -> cam-off state +
participants; `ParticipantConnected` -> ensure tile + participants;
`ParticipantDisconnected` -> drop tile + participants; `ActiveSpeakersChanged`;
`DataReceived`; `MediaDevicesChanged`; `ActiveDeviceChanged`; `Disconnected` ->
cleanup. Subscriptions are the SDK default (auto-subscribe all).

### 4.4 `publishLocalMedia`

```
no mediaDevices                 -> camOn=micOn=false, notice (CONFERENCE-43), return
video disabled                  -> camOn=false; micOn = publishProcessedMic()
                                   if !micOn: notice 'No microphone: device unavailable.'
else try enableCameraAndMicrophone (ONE capture request):
     ok   -> micOn = processPublishedMic() || micOn
     fail NotAllowedError:
            camOn=false; micOn = publishProcessedMic()
            notice: micOn ? 'Camera blocked — joined with microphone only. <hint>'
                          : 'Camera and microphone blocked. <hint>'
     fail other:
            micOn = publishProcessedMic()   (mic first)
            camOn = setCameraEnabled(true) ok?
            dead = ['camera' if !camOn, 'microphone' if !micOn] joined ' or '
            notice 'No <dead>: <error message || device unavailable>' if any dead
```

`processPublishedMic`: take LiveKit's raw mic track from the combined capture;
unpublish it WITHOUT stopping it; start the graph on that same stream; publish
the graph output as the Microphone source; on any failure stop the graph and
re-enable LiveKit's own mic (`setMicrophoneEnabled(true)`), return false.
`publishProcessedMic`: start the graph on the stored/default device; publish its
track as Microphone; on failure stop the graph. The two exist so that the first
capture is done ONCE (one OS permission prompt) - the native client may collapse
them when its platform has no such prompt, but must keep the observable result:
the track on the wire is the processed graph's output, mic is off only after a
real failure.

`grantHint()` text: Firefox `Allow it in the address-bar prompt, and tick
"Remember this decision" so Firefox stops asking each time.`, everything else
`Allow it in the address-bar prompt.` (In a native client the browser-specific
wording has no referent; see 7.)

### 4.5 Mic toggle decision (`LKC:781-806`)

```
lkMic = LiveKit's own Microphone publication
if no micPub and lkMic exists   -> setMicrophoneEnabled(next); micOn = next
elif no micPub                  -> micOn = next ? publishProcessedMic() : false
else                            -> next ? micPub.unmute() : micPub.mute(); micOn = next
catch                           -> micOn=false, notice 'Microphone unavailable. <hint>'
then notify(); emitParticipants()
```

### 4.6 Touch points with other subsystems

- Entering any call: `mumble.voice.suspend('conference'|'meetingArea')` before
  `connect`; leaving: `resume(<same reason>)`. Suspend/resume is a reason-set;
  Mumble reconnects only when the set becomes empty (and Mumble is enabled). A
  leave for a reason that was not suspended is a no-op. Suspension outlives a
  failed connect or an unrequested `Disconnected` until the viewer leaves
  (CONFERENCE-132). `not-configured` never suspends.
- The top bar reads the ACTIVE call = `meetingConf ?? conf` and derives its
  state by asking (`isConnected()` + `currentState()`), never from a remembered
  callback payload. Bar mic button visible only while connected; `danger` class
  while `!micOn`; title `Mute your mic` / `Unmute your mic`. Audio-dot `live`
  class while connected. With no call: equaliser level 0 and the audio panel's
  meter released to its own test.
- Mic level callbacks feed the bar equaliser and the audio panel meter only for
  the current instance.
- Audio settings subscription is created in `connect`, removed in `disconnect`.

### 4.7 Teardown order (`LKC:941-986`)

`disconnect()`: take `room` and set `this.room = null` first; drop the settings
subscription; `await filters.destroy()`; `await room.disconnect()`; then
`cleanup()`. `cleanup()` also runs on `Disconnected`, so a server/network drop
releases the mic. Cleanup: destroy filters (idempotent), set cam/mic/screen
false, clear the settle timer, stop the graph, clear mic id, remove tiles,
screens, audio elements, volume/mute/reaction maps, then `notify()`. The saved
per-name volumes (`savedVolumes`) are NOT cleared (they are persistence).

### 4.8 Device events

- `MediaDevicesChanged`: `emitDevices()` now, and again after 800 ms (a second
  event inside that window restarts the timer).
- `ActiveDeviceChanged(kind, id)`: if `kind==='audiooutput'` and `id` non-empty
  and different from `speakerId`: remember it and route every attached audio
  element to it; always `emitDevices()`.
- `applyAudioSettings` order: speaker (if non-empty and different), mic (if
  non-empty and different from `micId`, errors swallowed), gain, threshold,
  re-apply volume of every audible identity.
- `switchSpeaker`: set `speakerId` first, `switchActiveDevice('audiooutput')`
  (errors swallowed), route elements, emit devices.
- `emitDevices` swallows every error and leaves the pickers as they are.

### 4.9 Layout state (ConferenceUI)

- `focused` tile or null; entering focus moves the tile into the focus container
  and remembers its next sibling so it returns to its old slot, not the end.
- A "screen" tile key (`s:<sid>`) is auto-focused the first time it is seen
  (`knownScreens`); the set is pruned when a key disappears so the same sid
  reappearing is auto-focused again.
- Click on a non-focused tile focuses it; double-click on the focused tile
  pops a level unless `< 700 ms` since the focusing click.
- `Esc` (ignored when the window is hidden or the browser is in fullscreen):
  open popover -> close it; else theatre -> leave it; else focus -> grid.
- `resetStage()` on open/close: clear toast and reaction layer, leave theatre
  (which releases fullscreen only if theatre took it), clear focus, known
  screens and cached tile width.
- Popovers (devices / reactions / filters) are mutually exclusive; they close on
  any click outside them and on Esc. Opening the reactions popover primes audio
  (user-gesture unlock). The filter grid is built lazily on first open and
  rebuilt after a custom image is picked and on every `open()`.
- Grid column choice: for `cols` in `1..n`, `rows = ceil(n/cols)`,
  `tw = min((w - 8*(cols-1))/cols, ((h - 8*(rows-1))/rows) * 16/9)`; take the
  max `tw`; tile width = `max(120, floor(best))`; `w`/`h` are the stage's
  client size minus 16. Nothing is written when the width did not change.

---

## 5. Persistent data

All of it is client-local presentation state. None of it is on the server and
none is secret. Browser origin note: the browser and the Electron app have
different origins, so nothing is shared between them; the native client starts
empty unless it imports (not required; see 8.4).

| Key / file | Content | Written when | Failure mode |
|---|---|---|---|
| `pa-zv-mic`, `pa-zv-speaker` | device id string | any change through settings | silent; live only in memory |
| `pa-zv-master`, `pa-zv-micgain`, `pa-zv-micthresh` | decimal string | any change | same |
| `pa-conf-peervol` | JSON object `{ "<name|identity>": 0..1 }` | after each `setParticipantVolume` | start empty; corrupt JSON ignored |
| `pa-conf-filter` | filter id | each selection and each failure fallback to `none` | `none` |
| `pa-conf-filter-image` | JPEG data URL | on custom image pick (only if <= 1.4 M chars) | in-memory only |
| `pa-meet-pos` | `{"left":n,"top":n}` | on drag end | docked default |

Server-side persistence the client depends on but does not write:
`meeting_rooms(slug PK, owner_id FK cascade, label, created_at, expires_at,
pw_hash)` and the settings key `voiceNs`.

There is no session resumption: a restart loses the call (membership is also
dropped by the server on disconnect, `SR:779,1974`).

The native client SHOULD store these in its own preference file with the same
logical keys so a later migration tool can map them. Per-peer volume keys remain
display names, not identities (identities `p<id>` change every session).

---

## 6. Edge cases and error handling the current client really has

### 6.1 Silent token refusal

Server sends nothing for a non-member or a failed mint. The client sits at
`… connecting` forever in the area popup. For a monitor, the window is not even
opened until a reply arrives. Native: same; do not synthesise an error.

### 6.2 `not-configured` handling differs between sources

Monitor: opens the full window and sets state `{connected:false, camOn:true,
micOn:true, screenOn:false, error:'Video not configured on the server.'}`.
Area: sets popup state with the same text and leaves the window closed. Both
leave the call object unconstructed and Mumble NOT suspended.

### 6.3 Stale reply / stale instance

A token reply is dropped if the current call's `col,row` differs. After
replacing one call by another quickly, `onState` and `onMicLevel` of the old
instance are ignored. Without this the new call's popup got blanked by the old
call's teardown notify.

### 6.4 Camera permission semantics

- Permission denied on the combined capture: retry mic only, do not retry cam.
- Other failures: retry both separately, mic first.
- Camera toggle on: `setCameraEnabled(true)`; a failure leaves `camOn=false`.
- Muting a camera stops the hardware light (LiveKit stops the track); unmuting
  re-acquires the device, which is where a failure can appear.
- `enumerateDevices` is called with `requestPermissions:false` on purpose
  (otherwise a second prompt and mic grab just to read labels).

### 6.5 Mic specifics

- A failed microphone start is reported as "no microphone", never thrown.
- If the combined capture's mic is swapped into the graph and the swap fails,
  LiveKit's unprocessed microphone is re-enabled.
- `unpublishTrack(raw, false)` must not stop the captured track: it is the
  graph's input.
- The graph runs on a dead source when the capture track ends (device
  unplugged); the current client does NOT pass `onEnded` for conferences, so
  there is no automatic reopen. Native should do at least as well.
- Mic level callback fires 0 when the graph stops.
- The gate: open when `threshold <= 0 || level >= threshold`; stays open for
  250 ms after the last open sample. NOTE: the conference path only reads
  `onLevel`; it never passes `onGate`, and nothing in the conference path
  actually mutes the published track when the gate is closed - the gate state is
  tracked but not applied to the audio path in the current graph (the output
  node is always connected). See 6.13.

### 6.6 Reaction flooding

Receive and send share one table keyed by identity (own identity included), so
sending twice within 900 ms silently drops the second send. Unknown id, missing
sender or too-soon packets are dropped without any UI.

### 6.7 Mute requests

Anyone can ask anyone. The target app acts only when it is the identity named and
its own `micOn` is true; otherwise silently ignores. No acknowledgement packet.

### 6.8 Local volume

`setParticipantVolume` clamps to 0..1 (non-finite -> 1), stores by name key, and
re-applies. Volume of a participant with several audio tracks applies to all of
their elements. `applyVolume` runs on attach and on every audio-settings change.
Local playback gain above 1 (master up to 2) is only reachable through master;
element volume is capped at 1.

### 6.9 Screen-share edge cases

- Tile key is the track sid, falling back to `<identity>-screen` when the sid is
  not yet known.
- Removal looks up by sid only; a track without a sid never removes its tile.
- Screens go into the "screens" container, which is hidden in the popup; a
  new share forces expand.
- Audio from screen shares is never captured: LiveKit calls `getDisplayMedia`
  with `audio: false` by default and the client passes no options
  (`LK/room/track/utils.ts:221-222`), so no browser and not the desktop app
  publishes `ScreenShareAudio`. A REMOTE peer of another implementation might;
  the receive path attaches any subscribed audio track like a microphone (same
  per-participant volume and sink), and native must do the same.
- A share ended from outside the app leaves the button on `Stop`
  (CONFERENCE-131).

### 6.10 Chat

No length limit, no history for late joiners (the data channel is ephemeral),
messages from before you joined are lost. Local echo is not re-sent to self by
LiveKit (the data channel does not loop back).

### 6.11 Guest page

- A missing slug (empty path) shows `No room link given.`
- Any failure of `/info` (network, non-2xx) is displayed as "link no longer
  works", indistinguishable from an expired room.
- Name field `maxLength 32`; Enter in name/password inputs submits.
- Button is disabled while the request is in flight.
- A reply missing `token`, `url` or `room` is treated as `Could not join`.
- The guest page uses `isDesktop()`/bridge only to add a Bearer header; there is
  no other desktop coupling.

### 6.12 Share-link origin

The link is built from `location.origin`. In the Electron client the origin is
`app://bundle`, so the copied link would be unusable there. This is existing
behaviour; the native client has no `location`. Native MUST build the link from
the configured server base URL (the server the client is connected to), which is
the corrected behaviour and a strict superset for the browser case. Record as a
deliberate deviation (D-1).

### 6.13 Voice gate

See 6.5. The gate's open/closed state is computed (`onGate` hook, never wired in
LKC) but the `out` node is not gated. Therefore the threshold setting changes
only the meter's notion of "speaking", not the transmitted audio, in the
conference path. A native implementation must decide explicitly: (a) reproduce
as-is (threshold does nothing to the signal) or (b) implement a real gate.
Default for parity is (a); a real gate is a behaviour change and goes in OPEN.md
first. Header comments claim the opposite ("the gate cuts and reopens"), and the
code, not the comment, is the contract here.

### 6.14 Unused desktop picker

`pickScreenSource` is declared in `bridge.ts:242` and exposed, but nothing in the
client calls it. The only effective screen-source policy is the main-process
default in 3.10 (no user choice in the Electron app). A native client has no
such constraint and SHOULD offer a picker on platforms that cannot show one
natively (see 7.4); that is an additive deviation (D-2).

### 6.15 Persisted-state robustness

Every read and write of the keys in 5 is wrapped; absence of storage never
breaks a call. A stale filter id is `none`.

### 6.16 Token lifetime

One hour. The client has no explicit refresh code. A call open longer relies on
the SDK. Test this explicitly for the native stack (7.1).

### 6.17 Unreachable but present behaviours

- `DataPacket_Kind` is imported only so older typings do not complain.
- `ConferenceUIHandlers.minimize` is optional; the window shows the minimise
  button only if provided (meeting areas only).
- A room reaching `Disconnected` outside our own `disconnect()` (server kicked,
  network loss beyond reconnect) shows nothing but the state `connected:false`
  with no error, which the status renders as `… connecting` (misleading, but the
  current behaviour); the window stays open, empty, until the user leaves.
  Native: same (CONFERENCE-132). LiveKit's intermediate `Reconnecting` state is
  not surfaced at all: no `notify` fires on it, and the top bar is refreshed only
  from `onState` and on leave, so both the window (`● live`) and the bar keep
  their last state although `isConnected()` is false meanwhile.

---

## 7. What depended on a browser or Electron API, and what it was doing

| Dependency | Where | What it did | Native requirement |
|---|---|---|---|
| `livekit-client` 2.22 (`Room`, events) | `LKC` | signalling, WebRTC transport, simulcast, adaptive stream, dynacast, reconnect, token refresh, data channel, active speakers, track mute state | a LiveKit client with equivalent features; see 7.1 |
| `navigator.mediaDevices.getUserMedia` | LKC, micGraph | capture of camera/mic; one prompt for both; constraint `echoCancellation:true, noiseSuppression:true, autoGainControl:false` (mic) | OS capture + echo cancellation + noise suppression; AGC OFF; see 7.2 |
| WebAudio graph | micGraph | source -> gain (0..20) -> analyser tap + limiter -> output; 48 kHz | native DSP chain with the same parameters (3.6) |
| `MediaStreamDestination` track | micGraph | made the graph output a publishable track | native audio source feeding the LiveKit audio track |
| `HTMLMediaElement.volume`, `setSinkId` | LKC | per-participant volume, output device routing for remote audio | per-stream gain and per-stream/device output; see 7.3 |
| `enumerateDevices`, `devicechange` | LKC, `AudioSettingsUI` | device lists, hot-plug | OS enumeration with hot-plug notification (cpal host events, V4L2 udev, etc.) |
| `getDisplayMedia` + Electron `setDisplayMediaRequestHandler` + `desktopCapturer` | LKC, main.ts | screen capture and source choice | 7.4 |
| `@livekit/track-processors` + MediaPipe selfie segmenter, WebGL2, WebCodecs `VideoFrame`, `MediaStreamTrackProcessor` | videoFilters | per-frame person mask, blur or background replace on the camera track before encoding | 7.5 |
| `AudioContext` + `OscillatorNode` | sound.ts, reactions | chiptune reaction jingle at `alertVolume` | any small synth |
| Fullscreen API | CUI | window fullscreen, theatre fullscreen | OS window fullscreen toggle |
| `localStorage` | LKC, videoFilters, audioSettings | persistence (section 5) | preference file |
| Canvas `toDataURL`, `createImageBitmap` | videoFilters | generated and custom backgrounds | image decode + cover-fit + JPEG encode |
| DOM `ResizeObserver`, `MutationObserver` | CUI | re-layout grid on size and tile changes | layout recompute on window resize and on tile set change |
| `navigator.clipboard.writeText` | OS (kiosk) | copy share link | OS clipboard |
| `fetch(..., credentials:'include')` + bearer | meet/main | guest API with the viewer's session | the client's authenticated HTTP helper (cookie jar or bearer) |
| `crypto.randomUUID` | server, not client | guest identity | n/a (server) |
| `createImageBitmap` (EXIF-aware), canvas `drawImage` with high-quality smoothing, `canvas.toBlob('image/png')` | TVP | decode any still image, scale frames into the grid, encode the 8-bit RGBA PNG | image decoders for PNG/JPEG/WebP (+EXIF orientation), a good downscaler, a PNG encoder; GIF stays our own decoder (2.K) |
| `File.arrayBuffer`, `<input type=file>` | TVP, CUI | read a chosen file (TV picture, custom background) | OS file dialog (portal on Wayland, NSOpenPanel on macOS) behind the platform trait |
| `shell.openExternal` | desktop main | `/meet` and any http(s) link open in the system browser | open URL in the default browser |

### 7.1 LiveKit client

The server is fixed to LiveKit (token uses LiveKit `AccessToken`, grants in
3.3). Feature requirements of the client side:

- Connect with signalling URL `url` (from the reply, `wss://` or `ws(s)`) and
  the JWT; auto-subscribe all published tracks.
- Adaptive stream and dynacast (receivers and senders adjust layers).
- Publish Audio (source `Microphone`), Video (source `Camera`) and screen share
  (source `ScreenShare`); mute without unpublish; unpublish; republish.
- Receive remote tracks with source and sid; participant `name` and `identity`;
  `isMicrophoneEnabled`, `isCameraEnabled`; `ActiveSpeakersChanged`;
  `TrackMuted/Unmuted`; `ParticipantConnected/Disconnected`.
- Data channel: reliable publish with optional destination identities;
  receive with sender participant.
- Automatic reconnect and token refresh after the 1 h TTL.
- Candidate: the `livekit` Rust crate (confirmed current: 0.12.1 on crates.io,
  2026-11-26) with `libwebrtc` 0.4.2. NOT verified here: that it builds on Linux
  and macOS without system packages, that its screen-share and video capture
  APIs match section 7.4, that adaptive stream and dynacast are implemented, and
  that data `destinationIdentities` and token refresh work. These are
  acceptance tests (section 8), not assumptions. If the crate cannot satisfy
  them, the fallback is an embedded webview (it contradicts the resource
  budget) and must be raised in OPEN.md before any code relies on it.

### 7.2 Capture

Mic: the graph requests device by exact id when one is stored (`deviceId:
{exact}`), else the OS default. Echo cancellation on, noise suppression on, AGC
off. A stored id that no longer exists must NOT make the call fail: the
current code swallows the failure in `switchMic` and falls back (graph keeps the
working source; `switchDevice` returns false and keeps the old one). In
`publishProcessedMic` a failure there yields "no microphone".
Camera: default device unless chosen; LiveKit default capture settings
(the code sets none).

### 7.3 Output

Every remote audio track is an independent stream with its own volume and a
per-stream sink. Native requirement: per-participant gain 0..1 on top of master
0..2, with the effective value `min(1, vol*master)`, output device selectable
at runtime, and device switches applied to streams already playing.

### 7.4 Screen share

Browser flow: `setScreenShareEnabled(true)` triggers `getDisplayMedia`. Native
flow must produce a video track tagged `ScreenShare` from a user-visible
capture source. Requirements: Linux X11 (XShm/XComposite) and Wayland (xdg
desktop portal + PipeWire - the portal shows its own picker), macOS
(ScreenCaptureKit; permission is a system "Screen Recording" grant). If no
source is available or the user cancels: `screenOn=false`, no notice, no
exception. No audio from the share. Windows is expected later; keep the capture
backend behind a trait.

### 7.5 Background filters

Dependencies are MediaPipe selfie segmenter float16 (`selfie_segmenter.tflite`)
and a compositor. Native options (decide and record): an ONNX/TFLite runtime
with the same model, or a different segmenter (this changes pixel output and is
a deviation). Rules that must survive any implementation: the filter applies to
the PUBLISHED camera track (others see it), it re-applies on every new camera
track, a failure falls back to `none` with a notice and never affects audio or
the call, and the picker is disabled with a reason when unsupported
(`This browser cannot run background filters (needs WebCodecs + WebGL2). Try
current Chrome, or Firefox 133+.` - native wording may differ, but must state
the reason; assets-missing wording: `Background filters need the segmentation
model — run \`pnpm vendor:mediapipe\` on the server and rebuild the client.`).
Blur strength mapping: radius 10 / 25 in MediaPipe/LiveKit units.

---

## 8. Parity oracle

### 8.1 What can be proven offline (no media)

Record golden fixtures from the TypeScript original by running it in Node:

1. **Room-name derivation**: call `voiceRoomName`, `meetingSlug`,
   `conferenceKey` with a table of (ns, zone, name, col, row) including empty
   names, unicode names, 40-char names, characters outside `[A-Za-z0-9_-]`, leading
   and trailing punctuation. Native does not compute these, but the fixtures pin
   the server for any test double the native tests use.
2. **Token claims**: mint with a fixed key/secret and decode the JWT payload:
   `identity`, `name`, `video` grant fields, `exp - iat == 3600`, issuer = api
   key. A native token consumer test double validates what it receives against
   these.
3. **Audio settings**: a table of (stored strings, patch) -> (resulting
   settings, set of changed keys, listener notified or not); includes `NaN`,
   `Infinity`, negative, > max, missing keys, whitespace strings, `'1e2'`.
4. **Initials**: table of names -> placeholder text.
5. **Grid layout**: table (n, stage w, stage h) -> tile width px; 1..40 tiles,
   stage sizes from 300x200 to 3840x2160, including degenerate (w or h <= 0
   returns without writing).
6. **Data packet codec**: encode of chat/react/mute produces byte-identical JSON
   (key order, no spaces) from the same inputs; decode table of valid, invalid,
   oversized, wrong-type packets -> accepted/ignored and the resulting callback.
7. **Reaction throttle**: sequences of (identity, time) -> accepted/dropped.
8. **Effective volume**: table (vol, master, muted) -> element volume.
9. **Level scale and gate**: table of RMS values -> level in 0..1; sequence of
   (time, level, threshold) -> gate open/closed with 250 ms hold.
10. **Generated backgrounds**: render `blue`, `office`, `space` and store the
    RGBA at 1280x720 as PNG fixtures (from the TS canvas path in a headless
    browser); native must match within a stated per-channel tolerance (gradients
    and anti-aliasing differ by renderer), and the `space` star positions must be
    exact (the LCG is integer arithmetic).
11. **Filter store**: table of stored values -> `savedFilter()`.
12. **Guest API**: run the server (isolated instance as in the ground rules, with
    `LIVEKIT_URL/KEY/SECRET` set to dummy values so mint succeeds without a real
    LiveKit) and record, for the request table: no-name, name, over-long name,
    unknown slug, expired room, locked room with right/wrong/missing password,
    11 consecutive wrong passwords then the right one, authenticated by cookie and
    by bearer, no LiveKit env. Fixture = (request, status, body shape). Native HTTP
    client tests run against the same server instance and must produce the same
    outcomes and show the same error strings. (Only needed if the optional
    in-app guest join of D-4 is built; parity alone needs just the share-link
    format.)
13. **Membership gate**: headless Colyseus client(s) join an isolated server with
    a map containing a `meetingRoom` furniture and a `meetingRoom` tile area (the
    seed map has them or build one under `native/target/test-data/`); record the
    exact message sequence for: approach+arrive -> roster -> token; token before
    arrival (silent); token for a non-existent key (silent); `meetingRoomLeave`;
    disconnect -> roster emptied; two players in one named area; `not-configured`
    with env unset; a tile token request with a non-anchor tile in an unnamed area
    (observe the resulting room name); walking from one area into an adjacent
    one (assert old-key roster precedes new-key roster, CONFERENCE-16); walking
    between two same-named areas (assert no broadcast).
14. **TV packer** (2.K), run in Node with the TS sources (`tvScreen.ts`,
    `thinFrames`, `gifDecode.ts` are DOM-free; only the final scale/encode needs
    a canvas): tables for `tvFrameDelay` (`0, 10, 10.4, 10.6, 11, '50', NaN,
    Infinity, -5, 10000, 10001, 1e9`), the fit formula (sizes 1x1 .. 4096x4096,
    extreme aspects), `tvGrid`/`tvFrameRect` (frame widths 1..128, n 1..48) and
    `thinFrames` (n = 1, 48, 49, 97, 5000; delays including 0 and huge). A GIF
    corpus (generate one per feature: global/local palette, interlace, each
    disposal 0..3, transparency, frame offsets outside the screen, KwKwK codes,
    a truncated stream, a missing trailer, 0 frames, 5001 frames, an oversize
    screen, a bad block) -> the parse result (or error text) and the RGBA of every
    composited frame: these must match BYTE-EXACTLY (integer decoder). The final
    scaled sheet is compared with a per-channel tolerance (smoothing differs by
    scaler), but its dimensions, frame size and delays exactly, and the native
    PNG must pass the server's `screenFromPng` (run it).
15. **Audio panel and in-call pickers**: script `setAudioSettings` sequences and
    in-call switches and record which device each call ends up on
    (CONFERENCE-75), including the gain-slider-reverts-the-mic case and the
    `System default` no-op.

### 8.2 What needs a real LiveKit server

LiveKit's server is not part of the repo. Use LiveKit's own `livekit-server
--dev` (single binary; no cloud). The dev key pair is `devkey` / `secret`. Run on
a loopback port chosen by the test; stop by PID. Only then:

- Native joins with a token minted by the isolated world server (set the three env
  vars) and a TypeScript/Node LiveKit client (the Electron client code run under
  `livekit-client` in headless Chromium, as the existing `micGraph` verification
  did) acts as the second participant.
- Observable outputs, each asserted on BOTH sides: participant appears with the
  right `name` and `identity`; native publishes a Microphone track whose RTP
  packets decode to the expected tone after gain (sine in, expected RMS out, gain
  1 and gain 4); a Camera track (a synthetic test pattern source) arrives; the
  active-speaker flag toggles for the tone; mute/unmute flips the remote's
  `isMicrophoneEnabled` without a republish (same track sid); screen share
  arrives as `ScreenShare`; the publish parameters of CONFERENCE-130 (codec,
  simulcast layers, bitrates, frame rates, Opus 48 kbit/s with DTX/RED) as seen
  in the receiving peer's `getStats()`; chat, react and mute packets round-trip in both
  directions with identical bytes; `destinationIdentities` delivers only to the
  target; per-participant volume changes the played level by the formula (loopback
  capture or a null sink); a 61-minute connection is not needed - set the token
  TTL via a test token with a short `exp` and verify refresh or a clean
  `Disconnected` state.
- Failure paths: bad token (state `error` text, no crash); wrong URL; LiveKit
  stopped mid-call (state `connected:false`, window stays); mic device missing
  (notice text exact); camera device missing; both missing (call stays up).

### 8.3 UI-level oracle

Native UI cannot be compared by DOM. Record from the TS client in headless
Chromium (offscreen; never on the user's session): screenshots of each state at
1280x720 and 2560x1440 - grid with 1, 2, 3, 5, 9 tiles; focus mode; theatre;
camera-off tile; speaking tile; mic-off badge; each popover; chat with long and
HTML-bearing messages; reactions at t=0.3, 1.0, 2.0 s; toast; area popup mini and
minimised. Compare layout geometry (tile rectangles, which come from 4.9) rather
than pixels; check text strings and state transitions exactly; check colours
against the token table in CLAUDE.md (tokens are shared with the rest of the
chrome, see the UI spec). Assert the toast durations, theatre idle timing and
the 900 ms reaction gap with a fake clock.

### 8.4 Interop check with the Electron client

Run the TS client and the native client in the same LiveKit room and verify, in
both directions: both see each other's tiles and names; chat, reactions, mute
requests work; the native client's published audio/video decodes in the browser.
Persisted-key compatibility is not required (different stores); if a migration is
wanted later, the logical keys in section 5 are the mapping.

### 8.5 Budget checks (from the ground rules)

Standing in an area call with 2 participants (audio only): CPU well under the 5 %
budget including capture and encode (Opus); video call 720p30 is a separate
budget and must be measured and recorded in OPEN.md rather than assumed.
Hidden or occluded window: tiles stop being rendered and remote video receivers
pause (adaptive stream) while audio keeps playing. Heap with a call: record.

---

## Deviations decided in this spec

- D-1: Share links are built from the configured server base URL instead of
  `location.origin` (6.12).
- D-2: A screen-source picker MAY be offered where the OS has none (6.14).
- D-3: `grantHint()` browser wording is replaced by OS-permission wording
  appropriate to the platform; the surrounding notice templates are unchanged.
  (On desktop the Electron app never prompts in-app either, CONFERENCE-112.)
- D-4: The guest join page is not a desktop surface (CONFERENCE-35). Parity is
  opening `<server>/meet/<slug>` in the system browser; an in-app guest join is
  an optional addition and, if built, must follow 3.5 and CONFERENCE-26..30.

## Open questions for native/docs/OPEN.md

1. Does the Rust `livekit` 0.12.1 + `libwebrtc` 0.4.2 stack build on Linux and
   macOS without system packages and meet 7.1? Unverified here.
2. Segmentation runtime for background filters (model reuse vs different
   segmenter). Affects parity of CONFERENCE-90..94.
3. Voice-gate behaviour (6.13): reproduce "threshold does not gate the signal"
   or implement a real gate.
4. Camera capture crate for Linux/macOS (nokhwa 0.10.11 exists; its macOS/Linux
   behaviour and format support are unverified here).
5. Wayland screen capture requires a portal; whether the chosen stack can drive
   PipeWire is unverified here.
6. The `meetingRoomToken` silent refusal means a native client cannot
   distinguish "refused" from "slow"; any timeout UI would be an addition.
7. Parity-or-fix decisions on observed defects, each to be recorded before
   implementation: in-call device picks not persisted and reverted by unrelated
   settings changes (CONFERENCE-75); chat/People/notices lost across
   expand/minimise (CONFERENCE-108); `Stop` stuck after an externally ended
   share (CONFERENCE-131); `… connecting` shown for a dead call and Mumble left
   suspended (CONFERENCE-132); stale "elsewhere" line (CONFERENCE-16).
8. Native video codec/simulcast parity (CONFERENCE-130): whether the Rust
   LiveKit stack publishes VP8 with h180/h360 simulcast layers and Opus with
   DTX+RED by default is unverified.
9. Image decoding for the TV packer and the custom background (PNG, JPEG with
   EXIF orientation, WebP; first frame of APNG/animated WebP): pure-Rust crate
   choice unverified here.
