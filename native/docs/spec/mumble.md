# Mumble voice — compatibility spec

Status: reference spec for the native client. Written 2026-11-26 from the TypeScript
sources at commit `e830e13b`. Every constant and rule below is quoted from the code with a
`file:line` reference; paths are repo-relative. Abbreviations used for the source files:

| short | file |
|---|---|
| `varint` | `desktop/src/mumble/varint.ts` |
| `pb` | `desktop/src/mumble/protobuf.ts` |
| `proto` | `desktop/src/mumble/protocol.ts` |
| `sess` | `desktop/src/mumble/session.ts` |
| `svc` | `desktop/src/mumble/service.ts` |
| `set` | `desktop/src/mumble/settings.ts` |
| `hk` | `desktop/src/mumble/hotkeys.ts` |
| `acc` | `desktop/src/mumble/accelerator.ts` |
| `ipc` | `desktop/src/ipc.ts` |
| `trust` | `desktop/src/certTrust.ts` |
| `tray` | `desktop/src/tray.ts` |
| `MV` | `client/src/voice/MumbleVoice.ts` |
| `MUI` | `client/src/voice/MumbleUI.ts` |
| `MSUI` | `client/src/voice/MumbleSettingsUI.ts` |
| `mic` | `client/src/voice/micGraph.ts` |
| `df` | `client/src/voice/deepFilter.ts` |
| `rhk` | `client/src/voice/hotkeys.ts` |
| `aset` | `client/src/voice/audioSettings.ts` |
| `OS` | `client/src/scenes/OfficeScene.ts` |

---

## 1. Purpose and boundaries

The desktop app contains a **Mumble client**: it connects directly to a Mumble (Murmur)
server chosen by the user, shows that server's channel tree, and carries two-way voice.
It is a feature of the desktop build only; the browser build renders nothing for it
(`MV:380-385`, `MUI:142-145`, `OS:3043`).

What it is **not**:

- **Not relayed by, or known to, the pixel-agents server.** The server is touched in exactly
  two places, both optional and both unchanged by this spec:
  1. `GET /mumble/config` — a *suggested* address for the settings form
     (`server/src/index.ts:271-280`, called from `MSUI:280-304`).
  2. Room message `voiceChannel` `{ name: string }` — the name of the Mumble channel the
     player sits in, shown to other viewers on hover (`OS:1765-1768`,
     `server/src/rooms/SimRoom.ts:1698-1710`, synced as `CharacterSync.voiceChannel`,
     protocol 11 per `shared/src/protocol.ts:58`).
  Everything else (TLS socket, credentials, certificate, audio) lives on the user's machine.
- **Not a full Mumble client.** It speaks the Mumble 1.4 TCP control protocol with voice
  tunnelled over TCP (`UDPTunnel`), Opus only, normal talk only (target 0). See §3.3 for the
  exact implemented subset.
- **Not a decision-maker for the world.** Nothing here affects gameplay; the only world-facing
  output is the cosmetic `voiceChannel` string.

Architecture in the current client (for orientation only — a native client need not copy the
split): the Electron **main** process owns the TLS socket and protocol (`sess`, `svc`) and
never decodes audio (`sess:9`); the **renderer** owns capture, Opus encode/decode, jitter
buffers, mixing and all UI (`MV:1-11`). Opus packets cross IPC opaque. In a native client both
halves are one process; the behavioural contracts below still apply, and the IPC-boundary
validations (§3.8) become ordinary input sanitisation.

**Audio flow end to end** (added by review; every step is specified further down):

```
SEND   mic device ─getUserMedia(AEC on, NS on unless filter, AGC off)─► 48 kHz AudioContext
       ─► [DeepFilterNet3 worklet] ─► Gain(0..20) ─┬─► Limiter ─► capture worklet (128-sample quanta)
                                                   └─► Analyser (50 ms meter + VAD gate)
       ─► 960-sample accumulator ─► encode iff micOn && gate open ─► WebCodecs Opus 32 kbit/s 20 ms
       ─► IPC [0x00, opus…] ─► main: packAudio(seq, opus, false) ─► UDPTunnel frame on the TLS socket
       gate closes / mic off ─► encoder.flush() ─► IPC [0x01] ─► packAudio(seq, [], true), seq := 0
RECV   TLS socket ─► FrameReader ─► type 1 ─► unpackAudio ─► IPC {session, sequence, terminator, opus}
       ─► per-session AudioDecoder (OpusHead pre-skip 0) ─► f32 mono ─► per-session playout ring
       (target 80 ms / max 250 ms / cap 500 ms) ─► per-user Gain (local mute/volume)
       ─► master Gain (0 if deafened) ─► 48 kHz output AudioContext (sinkId = chosen speaker)
```

Control flow: the renderer never sees protobuf; main decodes control messages into the
`MumbleEvent` union (§3.8) and the renderer answers through the bridge commands. Nothing in
this feature passes through the pixel-agents server except §3.9.

---

## 2. Feature inventory

Each item is a user-visible or wire-visible behaviour. IDs are stable.

### Availability and connection lifecycle

- **MUMBLE-01 Desktop-only availability.** Voice exists only where the desktop bridge and an
  Opus encoder+decoder exist (`MV:380-385`). Otherwise no panel, no toolbar button
  (`OS:3043`), no network activity.
- **MUMBLE-02 Enable toggle and auto-start.** A switch in the panel header enables/disables
  voice; the choice is persisted as `pa-mb-enabled` (`MV:441-453`). At startup: if the toggle
  was ever touched, its stored value decides; otherwise the `autoConnect` setting decides; and
  in either case a connection is attempted only if a host is configured (`MV:420-439`).
  The voice object is created and `autoStart`ed together with the world scene, **whether or
  not the Mumble window is open** (`OS:704-713`) — the window is only a view. If the stored
  toggle is `'1'` but no host is configured, nothing connects, the toggle is drawn *off*
  (in-memory `enabled=false`), and the stored `'1'` is left untouched (`MV:432-438`).
- **MUMBLE-03 TLS connection.** TLS to `host:port`; SNI is sent only when the host is not an IP
  literal; chain validation is off and replaced by fingerprint pinning (MUMBLE-04); optional
  PKCS#12 client identity with passphrase; without one (or if the file is unreadable) the user
  connects as a guest (`sess:131-170`, `svc:207-232`, `set:144-153`).
- **MUMBLE-04 Certificate trust-on-first-use.** On every connect the server's leaf certificate
  SHA-256 fingerprint is checked against a per-host store shared with the app's own HTTPS trust
  store; an unknown fingerprint opens a modal prompt (default *Cancel*); acceptance is
  remembered; refusal stops voice (toggle switched off, no retry) with status text
  "certificate not trusted" (`set:155-185`, `trust:60-127`, `MV:663-672`).
- **MUMBLE-05 Handshake.** After trust: send `Version` (1.4.0) then `Authenticate`
  (username, server password, no access tokens, opus=true) (`sess:184-188`, `proto:99-112`).
  Username falls back to `player` when unset (`svc:222`).
- **MUMBLE-06 Keep-alive.** A `Ping` carrying the wall-clock ms timestamp every 15 s from the
  moment the handshake is sent (`sess:42`, `sess:189`).
- **MUMBLE-07 Handshake timeout.** If `ServerSync` has not arrived 10 s after the socket was
  opened, the connection fails with "the server did not respond in time" (`sess:43`,
  `sess:154-156`).
- **MUMBLE-08 Roster sync.** Channel/user states received before `ServerSync` are folded into
  local state silently; `ServerSync` then publishes the complete roster at once. After sync,
  each change is published individually (`sess:262-317`).
- **MUMBLE-09 Auto-join configured channel.** On `ServerSync`, if a channel name is configured,
  the first channel whose name equals it case-insensitively (after trimming the configured
  name) is joined (`sess:305`, `sess:387-395`).
- **MUMBLE-10 Reconnect with backoff.** While enabled and not suspended, a failed connect or a
  closed connection schedules a retry: 1 s, doubling, capped at 30 s; reset to 1 s on a
  successful sync or an explicit cancel (`MV:64-65`, `MV:528-544`, `MV:557`, `MV:683`).
- **MUMBLE-11 Failure reporting.** Rejects, socket errors and protocol failures surface as a
  one-line status text in the panel header (`proto:155-172`, `sess:499-511`, `MUI:589-600`).
- **MUMBLE-12 Suspend while in a meeting.** Joining a LiveKit conference or meeting area fully
  disconnects Mumble (a real leave on the server); leaving it reconnects if voice is still
  enabled. Multiple reasons nest (`MV:455-469`; callers `OS:4340`, `OS:4180`, `OS:4516`,
  `OS:4451`, reasons `'conference'` and `'meetingArea'`).
- **MUMBLE-13 Session survives a world reload.** The voice connection is not tied to the world
  connection: a page navigation/reload (which the world does on every pixel-agents server
  restart and zone change) keeps the Mumble socket; the returning page is replayed the roster
  as if it were a fresh `ServerSync`. If nobody re-attaches within 30 s the session is closed
  (`svc:10-21`, `svc:56-67`, `svc:110-145`, `svc:372-395`).
- **MUMBLE-14 Clean leave.** Closing the window, quitting the app or an explicit disconnect
  ends the TLS session gracefully (`end`, then force-destroy after 1 s) (`sess:446-457`,
  `svc:147-151`, `desktop/src/main.ts:644-650`).

### Roster model

- **MUMBLE-15 Channel model.** Channels are merged from `ChannelState` deltas with defaults
  `parent=0`, `name="channel <id>"`, `position=0` (`sess:262-275`); removed on
  `ChannelRemove`.
- **MUMBLE-16 User model.** Users are merged from `UserState` deltas: every absent field keeps
  its previous value (never resets to a default); `listening` is a running set updated by
  add/remove deltas (`sess:277-296`, `sess:491-497`); removed on `UserRemove`. A session seen
  for the first time takes these defaults for absent fields: `name = "user <session>"`,
  `channel = 0`, `selfMute = selfDeaf = mute = deaf = suppress = false`, `userId` absent,
  `listening = []` (`sess:279-291`).

### Own controls

- **MUMBLE-17 Mic toggle.** Toggles transmit. Turning the mic on while deafened also un-deafens
  (`MV:1403-1412`). State persisted as `pa-mb-micon`.
- **MUMBLE-18 Deafen toggle.** Deafening silences all playback and turns the mic off,
  remembering whether it was on; un-deafening restores that remembered mic state
  (`MV:1414-1428`). State persisted as `pa-mb-deaf`.
- **MUMBLE-19 Self state on the wire.** Every toggle and every sync sends
  `UserState{session, self_mute = !micOn, self_deaf = deafened}` (`MV:579`, `MV:1667-1670`).
- **MUMBLE-20 Join channel.** Clicking a channel row (or its menu's *Join*) sends
  `UserState{session, channel_id}` (`MUI:847`, `MUI:884`, `sess:382-385`).
- **MUMBLE-21 Listen ("place an ear").** A channel menu offers *Listen* where the Listen (or
  Write) permission is known to be granted and it is not our own channel, and *Stop listening*
  wherever we currently have an ear (even if permission was revoked). Sends
  `UserState{session, listening_channel_add|remove=[id]}`. On entering a channel we have an
  ear in, the ear is removed automatically (`MV:1506-1531`, `MV:612-616`, `MUI:879-900`).
  Our **own** ear row in the tree (MUMBLE-41) is clickable and removes that ear; its tooltip
  is `You are listening in here from <our channel> — click to stop`; another user's ear row
  reads `<name> is listening in here from <their channel>` (` from …` omitted when the
  channel is unknown) (`MUI:948-975`). Listen/stop is a no-op while not connected.
- **MUMBLE-22 Permission discovery.** Each channel row asks the server for our permissions in
  that channel once per session (`PermissionQuery`); answers are cached; a server flush clears
  the cache and rows re-ask on the next repaint. The `ServerSync` permissions seed the landing
  channel. Write (0x1) counts as every bit (`MV:1486-1504`, `MV:647-655`, `sess:314-316`).
  **Precisely**: the query is triggered from the tree repaint for **every channel walked from
  a root** (the tree has no collapsing, and it is repainted whether or not the Mumble window
  is open), so a server with N channels receives up to N `PermissionQuery` frames right after
  sync (minus the landing channel, which the `ServerSync` answer already marked asked), and
  again within one 200 ms tick after a flush. Gated on `connected`; one outstanding ask per
  channel (`permsAsked`); an unsolicited answer for a channel never asked is stored too.
- **MUMBLE-23 Self-register.** A *Register me* button (hidden once we are registered) sends
  `UserState{session, user_id=0}`; a refusal shows the server's text plus the hint
  "ask a server admin to register your certificate" (`MV:1548-1552`, `MUI:623`).
- **MUMBLE-24 Refusal notice.** Any `PermissionDenied` is shown as a note at the bottom of the
  panel (`MV:643-646`, `MUI:637-641`); it is cleared before the next ear/register/filter
  action — and **only** then: a sync, a close, a disconnect or a reconnect leaves it on
  screen (`clearNotice` has exactly three callers: `toggleListen`, `selfRegister`,
  `setNoiseFilter`). The noise-filter failure (MUMBLE-31) uses the same note slot.
- **MUMBLE-25 Text messages: received, not shown.** Incoming `TextMessage` is decoded and
  forwarded but the renderer discards it (`MV:641-642`). A send path exists in the bridge
  (`ipc:193`, `svc:305-309`) but **no UI calls it**.
- **MUMBLE-26 Welcome text: kept, not shown.** The `ServerSync` welcome text is stored and
  replayed on re-attach but never displayed (`sess:121-123`, `MV:553-583` ignores it).

### Capture and send path

- **MUMBLE-27 Capture chain.** Chosen input device (or system default), echo cancellation on,
  browser noise suppression on unless the neural filter is active, automatic gain control off,
  48 kHz; then [optional filter] → gain (0..20×, default 4×) → hard limiter → output, with a
  meter tap after the gain (`mic:80-149`, `mic:280-287`, `MV:82`).
- **MUMBLE-28 Voice-activity gate and level meter.** Every 50 ms an RMS level in 0..1 (dB
  mapped −60→0, −10→1) is computed; the gate opens whenever the level ≥ threshold (threshold 0
  = always) and closes 250 ms after the last qualifying sample (`mic:14-17`, `mic:255-274`).
  The level drives the meter; gate closing ends a talk spurt.
- **MUMBLE-29 Opus encoding.** 20 ms mono frames of 960 samples at 48 kHz, 32 kbit/s,
  transmitted only while mic is on and the gate is open (`MV:27-30`, `MV:1101-1151`).
- **MUMBLE-30 Outgoing voice packets.** Legacy voice packet (Opus codec id 4, target 0) inside a
  `UDPTunnel` frame; sequence starts at 0 and grows by 2 per frame; a talk spurt ends with an
  **empty** packet carrying the terminator bit, sent only after all pending encoded frames,
  after which the sequence restarts at 0 (`proto:290-304`, `sess:375-380`, `MV:1161-1178`).
- **MUMBLE-31 Neural noise filter (optional).** *Noise filter* checkbox enables DeepFilterNet3
  (attenuation limit 100 dB) between source and gain; toggling rebuilds a running mic; a
  failure keeps the mic working without the filter and shows
  "Noise filter unavailable: <reason>"; the checkbox is disabled when the model is not in the
  build (`df:27-142`, `MV:1580-1605`, `MUI:531-536`). Persisted as `pa-mb-denoise`, default
  off.

### Receive and playback path

- **MUMBLE-32 Incoming voice.** `UDPTunnel` payloads are parsed as legacy voice packets; non-Opus
  packets are dropped (one console warning per session); trailing positional data is ignored
  (`proto:313-335`, `sess:330-347`).
- **MUMBLE-33 Per-speaker decode and jitter buffer.** One decoder and one jitter buffer per
  remote session; buffer target 80 ms, ceiling 250 ms (overflow trims back to the target by
  discarding the oldest audio), capacity 500 ms; output is silent until the target depth is
  reached and after any underrun until it is reached again (`MV:31-38`, `MV:903-991`,
  `MV:1904-1983`).
- **MUMBLE-34 Packet timing.** A packet's duration is read from its Opus TOC byte, not assumed;
  a gap in sequence numbers within a spurt is counted as loss (diagnostic only); a terminator
  (with or without audio) ends the talking state and resets the gap counter (`MV:862-901`,
  `MV:2096-2129`).
- **MUMBLE-35 Per-user volume and mute (local).** Each other user's row has a local mute button
  and a volume dropdown (0 %…200 %); both apply only to what this client hears, keyed by
  display name; volumes persist (`pa-mb-uservol`), mutes do not (`MV:1614-1634`,
  `MUI:987-1056`, `MUI:68`).
- **MUMBLE-36 Master volume.** 0..200 % slider, persisted as `pa-mb-master`; deafened forces
  effective master to 0 (`MV:1554-1559`, `MV:1672-1674`).
- **MUMBLE-37 Talking indicators.** A remote user shows as talking until 300 ms after their last
  non-empty packet, or until their terminator; we show as talking while mic is on and the gate
  is open (`MV:62-63`, `MV:1866-1877`).
- **MUMBLE-38 Output device selection.** The chosen speaker is applied to the output graph with
  up to 5 retries 2 s apart; while it fails or is unplugged, the system default plays
  (`MV:39-43`, `MV:816-843`).
- **MUMBLE-39 Device hot-plug recovery.** Device-list changes (event, settled 750 ms, plus a poll
  every 2 s) rebuild only the side that moved; a mic that failed to open is retried every 5
  health checks; a graph whose clock stops for 2 consecutive checks is rebuilt; a suspended
  graph is resumed (`MV:49-60`, `MV:1242-1393`).
- **MUMBLE-40 Live input switch.** Choosing another microphone swaps the source without
  rebuilding the graph; if the new device cannot be opened the old one keeps working
  (`MV:1636-1641`, `mic:194-215`).

### UI, notifications and integration

- **MUMBLE-41 Channel tree.** Hierarchical tree; members sorted by name; children by `position`
  then name; member count per channel; our channel highlighted; ears drawn as dashed rows
  under the listened channel; per-user mic/headphone state icons with self vs forced
  distinction (`MUI:680-776`, `MUI:1095-1123`).
- **MUMBLE-42 Channel row menu.** ⋯ button or right-click opens a menu with *→ Join* and
  *👂 Listen* / *👂 Stop listening*; the ⋯ is hidden when the menu would be empty
  (`MUI:821-928`).
- **MUMBLE-43 Activity log.** Tab listing, newest first, joins/leaves/moves (server-wide) and
  mic/sound toggles (own channel only), capped at 300 entries, reset on each sync, with an
  unseen-count badge on the tab (`MV:145-185`, `MV:1755-1837`, `MUI:197-215`,
  `MUI:797-810`, `MUI:1125-1184`).
- **MUMBLE-44 Join/leave OS notifications.** When someone enters or leaves *our* channel, an OS
  notification is raised, coalesced over 600 ms, naming up to 4 people or counting beyond
  that; on by default, persisted as `pa-mb-joinalerts` (`MV:68-72`, `MV:1718-1753`).
- **MUMBLE-45 Status line.** Header shows a live dot and one of: the error text, "Connected —
  <host>", "Connecting…", "Off", "Not configured — open ⚙" (`MUI:585-600`).
- **MUMBLE-46 Tray mirror.** While connected, the tray menu shows *Mute microphone* and
  *Silence everyone* checkboxes mirroring and toggling mic/deafen (`tray:143-162`,
  `tray:313-326`). *Mute microphone* is **checked when the mic is off** (`!micOn`);
  *Silence everyone* is checked when deafened. A click never flips the item itself: it asks
  the renderer (`mumbleCommand`), which applies the same guard as the panel (connected only)
  and reports its new state back, which redraws the menu. The menu is rebuilt only when one
  of the three booleans changed (rebuilding closes an open menu). Full contract §3.12.
- **MUMBLE-47 Hotkeys.** Two optional accelerators (mute mic, deafen) are registered
  system-wide where the OS allows it, with an in-window fallback while focused; grammar
  forbids combos that would swallow typing (`hk`, `acc`, `rhk`, `MV:1439-1454`).
- **MUMBLE-48 Settings view.** Server, port, name, channel, server password, PKCS#12 identity
  (file picker), passphrase, two hotkey recorders, *Connect on start*; secrets write-only;
  save validates and reconnects (`MSUI:136-238`). Form bounds (client-side only — main does
  not bound the two secrets): host `maxlength 255`, port 5 characters, name 64, channel 128,
  password 128, passphrase 128. Placeholders: host `mumble.example.com`, port `64738`, name
  `(your display name)` (**misleading**: an empty name connects as `player`, see §6.35),
  channel `(stay where you land)`, identity `(none — connect as a guest)`, hotkeys
  `(none — click, then press keys)`; secret fields show `••••••••` when a value is stored,
  `(none)` otherwise, and are always emptied on refresh. *Clear* empties the identity path and
  the passphrase field. The keychain warning ("No system keychain — the password and
  passphrase can't be saved and will be asked for each time.") shows when
  `keychainAvailable` is false. Hotkey recorder: MUMBLE-58.
- **MUMBLE-49 Server suggestion.** With an empty host field, the settings view offers the
  pixel-agents server's suggested Mumble address as a clickable link (`MSUI:83-104`,
  `MSUI:272-304`).
- **MUMBLE-50 Report channel to the world.** Whenever the (connected) channel name changes —
  including to `''` on disconnect — send room message `voiceChannel {name}`; after every room
  (re)connect re-send the last value **only if it is non-empty** (`MUI:577-581`, `OS:708-712`,
  `OS:877`, `OS:1765-1768`). "Changes" is computed on every state emit as
  `connected ? channelName : ''` against the previous emit, so a rename of our current
  channel is reported too. A send while no room is connected is dropped (`room?.send`).
- **MUMBLE-51 Docked window persistence.** The Mumble window is a right-docked panel whose open
  state and width persist (`pa-mb-win-open`, `pa-mb-win-w`) and which reopens at start if it
  was open (`OS:3146-3154`, `OS:716`, `client/src/ui/dockWindow.ts:47`).
- **MUMBLE-52 Mic gain one-time lift.** A stored mic gain from before the 20× ceiling is raised to
  at least 4 once, flagged by `pa-mb-gain-v2` (`MV:2153-2172`).
- **MUMBLE-53 Diagnostics.** Console diagnostics: output clock ratio warning (>2 % off,
  checked every 5 s, once), rate/channel mismatch warnings (once each), per-peer jitter stats
  when `pa-mb-audiodebug` = `1` (`MV:44-48`, `MV:781-807`, `MV:962-987`). Not user-visible.

### Added by the completeness review (2026-11-26)

- **MUMBLE-54 Panel controls and their ranges.** Buttons `🎤 Mic` (lit red = mic **off**),
  `🔊 Sound` (lit = deafened), `Register me` (hidden while `registered`); selects *Mic* and
  *Speaker* (MUMBLE-59); sliders *Mic boost* `0..2000 step 5` → gain `/100` (0..20),
  *Volume* `0..200` → master `/100`, *Threshold* `0..100` → `/100`; a *Level* meter with a
  marker at the threshold, the bar green when `level >= threshold && level > 0.001`; checkboxes
  *Noise filter* and *Join/leave alerts* (both settable while disconnected). Boost readout:
  `off` at 0, else `<g.toFixed(g<10 ? 1 : 0)>x` with tooltip `±<20·log10 g, 1 dp> dB`
  (`MUI:520-560`, `MUI:612-660`). Tooltips that explain the mic/deafen coupling: mic button
  `Mute your microphone` / `Unmute — this also un-silences everyone` (when deafened) /
  `Your microphone is muted`; sound button `Silence everyone — this also mutes your mic` /
  `Everyone is silenced, and your mic with them` (`MUI:611-622`). The control block and the
  tree are dimmed and inert while not connected; the activity log is not (`MUI:602-604`).
- **MUMBLE-55 Voice is independent of window visibility.** Connection, capture, playback,
  alerts, hotkeys and tray toggles keep working while the Mumble window is closed, the main
  window is minimized, or the app is hidden to the tray (close-to-tray hides; it does not
  destroy the WebContents, so `svc` keeps the session — `svc:372-381`). Only quit, window
  destruction, an explicit toggle-off, a suspend (MUMBLE-12) or the reattach-grace expiry ends
  it. Consequence for the resource budget: "hidden ≈ 0 % CPU" cannot apply while voice is
  connected — the 15 s ping, the 2 s health check and live audio keep running; nothing
  *visual* (tree tick, meter, talking dots) may run while hidden.
- **MUMBLE-56 Every failure except a refused certificate retries.** `Reject` (wrong
  password, name taken, banned, certificate required…), a kick (`UserRemove` of our own
  session followed by the socket closing), a wrong PKCS#12 passphrase, DNS failure and the
  handshake timeout all end in `status error` → `status closed` → reconnect with the
  MUMBLE-10 backoff, **forever**, while enabled. Only `certificate-rejected` switches voice
  off (`MV:663-686`). A native client reproducing this will reconnect to a server that banned
  it every 30 s; that is the current behaviour, not a bug to fix silently (see §9.8).
- **MUMBLE-57 Saving settings always reconnects.** *Save* calls `reconnect()`
  unconditionally (`MUI:542`): while enabled that is a full disconnect + connect — a
  leave/rejoin visible to everyone on the Mumble server — even when only a hotkey changed.
  Hotkey grabs are re-applied by main at save time, independently (`svc:318-322`).
- **MUMBLE-58 Hotkey recorder.** Each hotkey field is a read-only input that, while focused,
  swallows every keydown (`preventDefault` + `stopPropagation`, so the in-window hotkey
  fallback and page shortcuts never see it). `Escape` blurs and keeps the current value; a
  keydown that forms a valid accelerator (§3.11) stores it and blurs; unmodified
  `Backspace`/`Delete` clear the value; anything else is ignored (a half-pressed combo).
  Save refuses two equal non-empty hotkeys (§6.28); main additionally clears the deafen key
  if a crafted patch makes them equal (`MSUI:249-270`, `set:94-95`).
- **MUMBLE-59 Device pickers.** Each select lists the input (resp. output) devices in
  enumeration order, label = device label or `Device <n>` (1-based); the selected entry is the
  **chosen** id (what was picked, even while it is unplugged and the default plays), not the
  device actually in use; an empty list shows one disabled `—` entry (`MUI:1193-1210`).
  Lists are refreshed on sync, after a mic start, after a device switch and after every
  recovery pass, and emptied by an explicit disconnect only (a `closed` status leaves the
  stale list, §4.3). Picking an input switches the live capture (MUMBLE-40) and stores the id
  in the shared `pa-zv-mic`; picking an output re-applies the sink (MUMBLE-38) and stores
  `pa-zv-speaker` (`MV:1636-1654`).

---

## 3. Contracts

### 3.1 TCP framing

`proto:5`, `proto:45-81`:

```
offset 0  uint16 BE  message type
offset 2  uint32 BE  payload length N
offset 6  N bytes    payload (protobuf, or a raw voice packet for type 1)
```

- Reassembly is independent of TCP chunking (`proto:58-81`; test `protocol.test.ts:192-218`
  checks every split point and byte-at-a-time).
- Maximum payload: `MAX_MESSAGE_BYTES = 8 * 1024 * 1024` (`sess:44`). A larger declared length
  throws; the session fails with **"the server sent an oversized message"** (`sess:194-201`).
- Each complete frame is dispatched independently; an exception while decoding one frame is
  swallowed and the connection continues (`sess:202-209`).
- Writes are dropped silently if the socket is gone/closed (`sess:441-444`).

### 3.2 Protobuf codec (control messages)

Standard protobuf wire format, minimal (`pb`):

- Writer: varint fields as LEB128; negative numbers as 64-bit two's complement (`pb:26-34`);
  bool = varint 0/1; strings UTF-8 length-delimited. Fields are written **only when present**,
  in the order the encoders below list them.
- Reader (`pb:69-111`): collects every occurrence per field number in order. Wire types 0, 1,
  2, 5 understood; on field number 0, an unknown/group wire type (3/4), a length past the end,
  or a truncated/overlong (>70 bits shift) varint it **stops and returns what it parsed so
  far** — it never throws. Varints above 2^53−1 are kept as bigints and converted with loss
  where read as numbers.
- Accessors: a missing field reads as the default (`pbNum` 0, `pbBool` false, `pbStr` `''`)
  except the `…Opt` variants, which report absence (`pb:128-157`). Repeated numeric fields
  drop non-numeric occurrences (`pb:159-163`). **Absent vs default matters** for UserState and
  PermissionQuery (§3.4).

### 3.3 Message types: what is implemented

Type ids (`proto:20-37`). "Recv" = what the client does on receipt; "Send" = when it sends.

| id | name | Recv | Send |
|---:|---|---|---|
| 0 | Version | ignored | once, after trust (§3.4.1) |
| 1 | UDPTunnel | voice packet → MUMBLE-32 | each encoded frame + terminator |
| 2 | Authenticate | — | once, right after Version |
| 3 | Ping | ignored (no RTT/stat bookkeeping) | every 15 s |
| 4 | Reject | connection fails with reason | — |
| 5 | ServerSync | completes handshake | — |
| 6 | ChannelRemove | remove channel | — |
| 7 | ChannelState | merge channel | — |
| 8 | UserRemove | remove user | — |
| 9 | UserState | merge user | join / self-state / listen / register |
| 10 | BanList | ignored | — |
| 11 | TextMessage | decoded, forwarded, **discarded by UI** | API only, no UI caller |
| 12 | PermissionDenied | notice | — |
| 13 | ACL | ignored | — |
| 14 | QueryUsers | ignored | — |
| 15 | CryptSetup | ignored (no UDP) | never |
| 16-19 | ContextActionModify, ContextAction, UserList, VoiceTarget | ignored | never |
| 20 | PermissionQuery | permission cache | per channel row, once |
| 21 | CodecVersion | if `opus` (field 4, default **true**) is false: console warning only | — |
| 22 | UserStats | ignored | never |
| 23 | RequestBlob | — | never (long comments/descriptions are not fetched) |
| 24 | ServerConfig | ignored (no bandwidth/message-length limits honoured) | — |
| 25-26 | SuggestConfig, PluginDataTransmission | ignored | — |
| other | — | ignored | — |

**Not implemented** (deliberately): UDP transport and OCB2 crypt (`sess:5-7`), the Mumble 1.5
protobuf voice format and `version_v2` (`proto:94-98`), whisper/shout targets (only target 0,
`proto:289`), positional audio (ignored on receive, never sent), CELT/Speex, access tokens
(`tokens: []`, `svc:224`), `client_type`, avatars/comments/textures, channel/ACL editing,
kick/ban/move-others, priority speaker, recording flag, listening volume adjustment, ping
statistics. Also absent (review): **push-to-talk** — transmission is decided only by the mic
toggle plus the voice-activity gate; the two hotkeys *toggle*, they never key the mic while
held; **local loopback / audio test** (no "hear yourself" mode); **text chat UI**; honouring
`ServerSync.max_bandwidth` (field 2, not read) or `ServerConfig` limits; **packed** repeated
fields — the reader accepts only the unpacked (proto2) encoding Murmur emits for
`listening_channel_add/remove`, a packed occurrence arrives as a length-delimited value and
is silently dropped by `pbNums` (`pb:159-163`); any codec but Opus on send or receive.

### 3.4 Message payloads

Protobuf field numbers are Mumble's `Mumble.proto` numbers. Golden byte vectors below were
produced by running the TypeScript encoders (§8.1).

#### 3.4.1 Sent

**Version** (`proto:99-106`): field 1 `version` varint = `0x00010400` (1.4.0, chosen because
Murmur only forwards ChannelListener fields to ≥1.4.0 clients and 1.5 switches to the protobuf
voice format); field 2 `release` = `"pixel-agents"` (`svc:229`); field 3 `os` =
Node `process.platform` (`linux` / `darwin` / `win32`, `svc:230`); field 4 `os_version` =
Electron version string (`svc:231`). **No field 5.**
`encodeVersion('pixel-agents','linux','44.0.0')` →
`08808804 120c706978656c2d6167656e7473 1a056c696e7578 220634342e302e30`.
A native client keeps fields 1–3 identical; field 4 is free text (use the native app version).

**Authenticate** (`proto:108-112`): field 1 `username` (string, always written, may not be
empty: `settings.username || 'player'`); field 2 `password` (string, always written, `''` when
none); field 3 `tokens` repeated (none sent); field 5 `opus` bool **true**.
`encodeAuthenticate('player','',[])` → `0a06706c61796572 1200 2801`.

**Ping** (`proto:114-116`): field 1 `timestamp` uint64 varint = wall-clock milliseconds since
epoch. No other fields. `encodePing(1700000000000)` → `0880d095ffbc31`.

**UserState** (`proto:118-141`), written in this field order when present: 1 `session`,
4 `user_id`, 5 `channel_id`, 9 `self_mute`, 10 `self_deaf`, 21 `listening_channel_add`
(repeated), 22 `listening_channel_remove` (repeated). Always carries our own `session`. The four
uses:

| use | fields | example (session 42) |
|---|---|---|
| join channel 7 | session, channel_id | `082a2807` |
| self state mute, not deaf | session, self_mute, self_deaf (both always written) | `082a48015000` |
| self-register | session, user_id = 0 | `082a2000` |
| add ear in 3 / remove ear in 3 | session, listening_channel_add / _remove | `082aa80103` / `082ab00103` |

**PermissionQuery** (`proto:145-147`): field 1 `channel_id`. `encodePermissionQuery(12)` → `080c`.

**TextMessage** (`proto:149-151`): field 3 `channel_id` (current channel), field 5 `message`.
`encodeTextMessage(3,'hi')` → `18032a026869`. (Reachable only through the API; see MUMBLE-25.)

Full framed example: Ping with timestamp 5 → `0003 00000002 0805`.

#### 3.4.2 Received

**Reject** (`proto:155-172`): field 1 `type`, field 2 `reason`. Text shown = `reason` if
non-empty, else by type: 0 `no reason given`, 1 `unsupported client version`, 2 `that name is
already taken on the server`, 3 `invalid username`, 4 `wrong user password`, 5 `wrong server
password`, 6 `a user with this certificate is already connected`, 7 `the server does not allow
this certificate`, 8 `the server requires a certificate`, 9 `you are banned from this server`,
else `connection rejected`. The connection then fails with that text.

**ServerSync** (`proto:174-183`): field 1 `session` (ours), field 3 `welcome_text`, field 4
`permissions` (optional — absent stays absent). Field 2 `max_bandwidth` is not read. A
missing `session` reads as 0.

**ChannelState** (`proto:193-202`): 1 `channel_id` (default 0), 2 `parent`, 3 `name`,
5 `description`, 9 `position` — all optional. Nothing else is read: in particular not
`links` (4), `temporary`, `max_users`, `is_enter_restricted`, and not `description_hash`
(10) — Murmur sends only the hash for a long description, and since `RequestBlob` is never
sent, such a channel simply has no description (no tooltip text).

**ChannelRemove** (`proto:204-206`): field 1 `channel_id`.

**UserState** (`proto:225-240`): 1 `session`, 3 `name`, 4 `user_id`, 5 `channel_id`, 6 `mute`,
7 `deaf`, 8 `suppress`, 9 `self_mute`, 10 `self_deaf`, 21 `listening_channel_add`[],
22 `listening_channel_remove`[]. Every scalar is optional; absent means **unchanged** (test
`protocol.test.ts:59-70`). Decoding `082a` gives `{session:42, listenAdd:[], listenRemove:[]}`.

**UserRemove** (`proto:268-271`): field 1 `session`, field 3 `reason` (decoded, unused).

**TextMessage** (`proto:273-276`): field 1 `actor`, field 5 `message`.

**PermissionDenied** (`proto:278-281`): text = field 4 `reason` if non-empty, else
`permission denied (type <field 5>)` (e.g. `2801` → `permission denied (type 1)`).

**PermissionQuery** (`proto:254-266`): field 1 `channel_id` (optional — an unsolicited
**flush** has none), field 2 `permissions` (optional), field 3 `flush` (bool, default false).
Forwarded as `{channel, permissions: channel===undefined ? undefined : (permissions ?? 0),
flush}` and only after sync (`sess:319-328`).

**CodecVersion** (`proto:283-285`): field 4 `opus`, default **true** when absent.

#### 3.4.3 ACL bits (`MV:96-114`, `proto:242-253`)

write 0x1, traverse 0x2, enter 0x4, speak 0x8, muteDeafen 0x10, move 0x20, makeChannel 0x40,
linkChannel 0x80, whisper 0x100, textMessage 0x200, makeTempChannel 0x400, listen 0x800;
root-only: kick 0x10000, ban 0x20000, register 0x40000, selfRegister 0x80000,
resetUserContent 0x100000. Only **listen** (with write as blanket grant) is consulted:
`allowed(id,bit) = perms known && (perms & (bit | 0x1)) != 0` (`MV:1501-1504`).

### 3.5 Voice packet layout (legacy format, carried in UDPTunnel)

Mumble varint (big-endian, prefix-coded — **not** protobuf LEB128), `varint:11-68`:

| first byte | total bytes | value |
|---|---|---|
| `0xxxxxxx` | 1 | 7 bits |
| `10xxxxxx` | 2 | 14 bits |
| `110xxxxx` | 3 | 21 bits |
| `1110xxxx` | 4 | 28 bits |
| `111100__` (0xF0) | 5 | next 4 bytes, uint32 BE |
| `111101__` (0xF4) | 9 | next 8 bytes, uint64 BE (lossy above 2^53) |
| `111110__` (0xF8) | 1+inner | bitwise NOT of the following varint |
| `111111xx` (0xFC) | 1 | bitwise NOT of `xx` |

Decode must test the 0xF0 family before 0xE0/0xC0 (`varint:30-31`). The encoder only produces
non-negative values and uses the shortest form; values ≥ 2^28 use the 5-byte 0xF0 form.
Golden encodings: 0→`00`, 127→`7f`, 128→`8080`, 16383→`bfff`, 16384→`c04000`,
2097151→`dfffff`, 2097152→`e0200000`, 268435455→`efffffff`, 268435456→`f010000000`,
4294967295→`f0ffffffff`. Truncated input throws (`varint:22-24`).

**Outgoing** (client → server) (`proto:290-304`):

```
byte 0        header = (4 << 5) | 0 = 0x80     codec Opus, target 0 (normal talk)
varint        sequence
varint        (opus_length & 0x1FFF) | (terminator ? 0x2000 : 0)
opus_length   Opus packet bytes
```

No session id, no positional data. Examples: `packAudio(0,[aa bb],false)` → `80 00 02 aabb`;
`packAudio(2,[aa],false)` → `80 02 01 aa`; terminator with empty payload at seq 4 →
`80 04 a000`.

**Incoming** (server → client) (`proto:313-335`): same, but a varint **session** (the
speaker) follows the header byte: `header, session, sequence, length|terminator, opus[,
positional floats ignored]`. Dropped (return null) if: empty; `header >> 5 != 4`; any varint
truncated; `start + length > buffer`. Length uses only the low 13 bits.
Example: `80 05 04 a000` → `{session 5, sequence 4, opus [], terminator true}`;
`80 05 04 02 1122 0102` → `{session 5, sequence 4, opus 1122, terminator false}` (trailing
`0102` ignored).

**Sequence rule** (`sess:45-46`, `sess:375-380`): the counter starts at 0 per session; each
sent packet carries the current value; after a non-terminator packet it grows by
`SEQ_PER_FRAME = 2` (10 ms units, 20 ms frames); after a terminator it resets to 0. Packets are
not sent before `ServerSync` (`sess:376`).

### 3.6 Audio parameters

Send (`MV:26-30`, `MV:1101-1121`, `mic:14-21`, `mic:96-117`):

| item | value |
|---|---|
| sample rate | 48 000 Hz everywhere (capture context, encoder, decoder, output context) |
| channels | 1 |
| frame | 20 ms = 960 samples (`FRAME_SAMPLES`); encoder `frameDuration` 20 000 µs |
| bitrate | 32 000 bit/s (`OPUS_BITRATE`) |
| other Opus knobs | not set: WebCodecs defaults (see §7) |
| max encoded packet sent | 1024 bytes (`MV:67`); larger is dropped |
| input gain | `clampMicGain`: 0..20, non-finite → 1 (`mic:290-293`); default 4 (`MV:82`) |
| limiter | threshold −6 dBFS, knee 0, ratio 20, attack 3 ms, release 250 ms (`mic:99-104`) |
| meter | every 50 ms, 512-sample time-domain window post-gain/pre-limiter; `rms = sqrt(mean(x²))`, `db = 20·log10(rms || 1e-7)`, `level = clamp((db+60)/50, 0, 1)` (`mic:255-265`) |
| gate | `if threshold <= 0 or level >= threshold: openUntil = now + 250ms`; `open = now < openUntil`; edge → `onGate(open)` (`mic:266-272`) |
| threshold | 0..1, default 0 (`MV:344`, `clamp01`) |

Framing of captured audio (`MV:1123-1151`): audio blocks (128-sample render quanta in the
current client) are concatenated into a 960-sample accumulator; each time it fills, the frame
is encoded **iff** `micOn && gate open`, otherwise discarded. Encoder timestamps advance by
20 000 µs per *encoded* frame only. Accumulated partial frames are **not** cleared when the
gate closes (only on mic stop, `MV:1204`).

Receive (`MV:31-38`, `MV:903-1026`, `MV:1894-1983`, `MV:1986-2000`):

| item | value |
|---|---|
| decoder | Opus, mono, 48 kHz, with an OpusHead: `"OpusHead"`, version 1, channels 1, **pre-skip 0**, input rate 48000 LE, gain 0, mapping family 0 (19 bytes) |
| jitter target | 0.08 s → 3840 samples |
| jitter max | 0.25 s → 12000 samples |
| ring capacity | 0.5 s → 24000 samples |
| push | if `n<=0 or n>cap` ignore; if `depth+n > max` drop oldest `depth+n-target` (bounded by depth); append |
| pull (per output block of n) | if not primed: primed when `depth >= target`, else silence; if `depth < n`: underrun++, primed=false, silence; else read n |
| channels | decoder output channel 0 only (warn once if >1) |
| rate mismatch | linear resample `out[i] = src[j] + (src[j+1]-src[j])·(i/ratio - j)`, `j=floor(i/ratio)` clamped, `len = max(1, round(len·ratio))`, warn once (`MV:2136-2151`) |
| peer gain | 0 if name locally muted else stored volume (default 1) (`MV:1676-1681`) |
| master gain | 0 if deafened else `master` 0..2, default 1 (`MV:1672-1674`, `MV:2179-2182`) |

Opus packet duration (`MV:2096-2129`): `perFrame = TABLE[toc >> 3]` with TABLE (µs) =
SILK configs 0–11: 10/20/40/60 ms ×3; hybrid 12–15: 10/20/10/20 ms; CELT 16–31:
2.5/5/10/20 ms ×4. Then by `toc & 3`: 0 → 1 frame; 1, 2 → 2 frames; 3 → `count = byte1 &
0x3F` frames (empty packet, missing byte 1 or count 0 → 20 000 µs). Empty packet → 20 000 µs.

Loss accounting per peer (`MV:873-879`, diagnostic only): on a non-empty packet,
`expected = lastSeq + duration_us/10000`; if `lastSeq >= 0 && seq > expected`,
`lost += seq - expected`; `lastSeq = seq`. Terminator sets `lastSeq = -1`.

### 3.7 Neural noise filter contract (`df`)

- Model: DeepFilterNet3 ONNX archive `DeepFilterNet3_onnx.tar.gz` (8 MB) plus runtime, loaded
  from the **client bundle** (`/deepfilter/df_bg.wasm`, `/deepfilter/df.js`,
  `/deepfilter/DeepFilterNet3_onnx.tar.gz`), never from the server (`df:10-30`). Available ⇔
  a HEAD on the model URL succeeds (`df:77-82`); otherwise the checkbox is disabled with the
  title "The noise filter model is not in this build — run `pnpm vendor:deepfilter` and
  rebuild the desktop app." (`df:84-85`).
- Requires 48 kHz (`df:100`); attenuation limit 100 dB (`df:38`); hop = model frame length
  (480 samples, 10 ms); one hop of silence primes the output FIFO, so added buffering latency
  is one hop plus the model's own algorithmic latency (`df:156-163`).
- Start must report ready within 10 s or the filter counts as failed (`df:126-133`).
- On a mid-stream failure the filter outputs **silence** (never unfiltered audio)
  (`df:191-196`) and reports; the mic is then rebuilt without it for this session (stored
  preference unchanged) (`MV:1596-1605`).
- With the filter active, the device's own noise suppression is requested **off**
  (`mic:136`, `mic:280-287`).

### 3.8 Bridge contract (`ipc`) — the control surface

The native client has no IPC, but this is the complete list of operations and events the
voice logic relies on; a native implementation must offer the same operations internally.

Commands (renderer → main, request/response; `ipc:35-45`, `ipc:183-209`):

| channel | args | main-side validation and effect |
|---|---|---|
| `pixelDesktop:mumbleConnect` | — | no args by design; host/creds come from storage. Live session → re-attach caller, `{ok:true}`; else start new; `{ok:false, error:'no server configured'}` if host empty (`svc:192-270`) |
| `pixelDesktop:mumbleDisconnect` | — | stop session (no owner check) (`svc:278`) |
| `pixelDesktop:mumbleJoinChannel` | `id` | caller must own session; `id` integer 0..0xFFFFFFFF; requires synced (`svc:280-283`, `svc:402-405`) |
| `pixelDesktop:mumbleSetListening` | `id, listening` | owner; valid id; `listening === true`; id must be a channel the server announced (`svc:289-292`, `sess:406-415`) |
| `pixelDesktop:mumbleQueryPermissions` | `id` | owner; valid id; known channel (`sess:419-422`) |
| `pixelDesktop:mumbleSelfState` | `{selfMute, selfDeaf}` | owner; object; each `=== true` (`svc:299-303`) |
| `pixelDesktop:mumbleSendText` | `message` | owner; string; `slice(0,500)` then `trim()`; empty → nothing (`svc:55`, `svc:305-309`) |
| `pixelDesktop:mumbleSelfRegister` | — | owner (`svc:311-314`) |
| `pixelDesktop:mumbleGetSettings` | — | returns `MumbleSettingsView` = settings + `hasPassword`, `hasPassphrase`, `keychainAvailable` (no owner check) |
| `pixelDesktop:mumbleSetSettings` | patch | no owner check; a non-object patch is treated as `{}`; sanitize + save (§5.1), re-apply hotkeys from what was kept, then save each secret that is a **string** (`''` clears it; other types ignored; **no length bound**); a keychain failure is swallowed and shows only as `keychainAvailable:false`; returns view (`svc:318-334`) |
| `pixelDesktop:mumblePickCertFile` | — | no owner check; native open dialog (modal to the main window when one exists), title "Choose your Mumble certificate", single file, filter "Mumble identity" `p12, pfx`; path or null; the path is not stored until *Save* (`svc:336-345`) |

Fire-and-forget (`ipc:46-50`):

| channel | dir | payload |
|---|---|---|
| `pixelDesktop:mumbleSendAudio` | → main | `Uint8Array [flags, ...opus]`, flags bit 0 = terminator; length 1..1025 else dropped; owner only (`svc:53`, `svc:347-352`) |
| `pixelDesktop:mumbleVoiceState` | → main | `{connected, micOn, deafened}` each coerced `=== true`; drives tray (`svc:358-366`) |
| `pixelDesktop:mumbleEvent` | → renderer | `MumbleEvent` (below) |
| `pixelDesktop:mumbleAudio` | → renderer | `{session, sequence, terminator, opus: Uint8Array}` (`ipc:130-137`) |
| `pixelDesktop:mumbleCommand` | → renderer | `{action: 'toggleMic' \| 'toggleDeafen'}` (`ipc:171-173`) |

`MumbleEvent` (`ipc:107-127`):

```
{t:'status', state:'connecting'|'connected'|'error'|'closed', error?}
{t:'sync', session, welcome?, channels: Channel[], users: User[]}
{t:'channel', channel}            {t:'channelRemove', id}
{t:'user', user}                  {t:'userRemove', session}
{t:'text', actor, message}        {t:'permission', reason}
{t:'permissions', channel?, permissions?, flush}
Channel = {id, parent, name, description?, position?}
User    = {session, name, channel, selfMute, selfDeaf, mute, deaf, suppress, userId?, listening: number[]}
```

### 3.9 HTTP and room contracts with the pixel-agents server (unchanged)

`GET {serverHttpOrigin}/mumble/config` (`MSUI:280-304`, `server/src/index.ts:271-280`):

- Request: `cache: no-store`, `credentials: omit`, header `Authorization: Bearer <desktop
  token>` when a token exists.
- 401 `{"error":"unauthorized"}` when login is enabled and neither a session cookie nor a
  valid bearer is presented.
- 200 `{"host": string|null, "port": number, "channel": string|null}` from env
  `MUMBLE_HOST`, `MUMBLE_PORT` (default 64738), `MUMBLE_CHANNEL`.
- Client: any non-2xx, network error, or `host` not a non-empty string → no suggestion; port
  taken only if an integer else 64738; channel only if a non-empty string.

Room message `voiceChannel` (`OS:1765-1768`): payload `{ name: string }`; `''` means "not in a
channel". Server applies `cleanName(name, 32)` (whitespace collapsed, trimmed, cut to 32 UTF-16
units without a dangling high surrogate) and keys it by the sender's own avatar
(`SimRoom.ts:1698-1710`, `shared/src/protocol.ts:242-265`). Sent from MUMBLE-50 only.

### 3.10 Timing constants (all)

| constant | value | ref |
|---|---|---|
| ping interval | 15 000 ms | `sess:42` |
| handshake timeout | 10 000 ms (from socket open to ServerSync) | `sess:43` |
| close → force destroy | 1 000 ms | `sess:454` |
| reattach grace | 30 000 ms | `svc:67` |
| reconnect backoff | 1 000 ms ×2 … 30 000 ms | `MV:64-65` |
| sink retry | 2 000 ms × max 5 | `MV:42-43` |
| clock watch | every 5 000 ms, tolerance 2 % | `MV:45-48` |
| device settle | 750 ms (debounced, restarts on each event) | `MV:52` |
| health check | every 2 000 ms; stall after 2 checks; mic retry every 5 checks | `MV:54-60` |
| talk hold | 300 ms after last non-empty packet | `MV:62` |
| tree refresh tick | 200 ms while connected | `MV:63` |
| alert coalesce | 600 ms; >4 moves → counts | `MV:70-72` |
| activity cap | 300 entries | `MV:78` |
| level/gate tick | 50 ms; gate hold 250 ms | `mic:14-17` |
| filter start deadline | 10 000 ms | `df:127` |
| playout stats report | every 100 render quanta (debug) | `MV:1973-1980` |
| sink retry after mic start | retries counter reset to 0, one immediate re-apply | `MV:1085-1090` |
| DeepFilter asset load | once per page; a failed load is not cached | `df:46-75` |

### 3.11 Hotkey accelerator grammar (`acc`, `rhk`) — added by review

The stored form (in `mumble.json`) is Electron's accelerator syntax and must stay
byte-identical so an existing file keeps working:

- `accelerator = [mod "+"]* key`, mods drawn from `Ctrl`, `Alt`, `Shift`, `Super`, each at most
  once, **emitted in that canonical order** whatever order they were typed in
  (`Shift+Ctrl+M` → `Ctrl+Shift+M`).
- `key ∈ A–Z | 0–9 | F1–F24 | Space | Up | Down | Left | Right | Home | End | PageUp |
  PageDown | Insert | Delete` (regex `acc:24`). Case-sensitive.
- At least one modifier other than `Shift` is required unless the key is an F-key (`F5`,
  `Shift+F5` are legal; `M`, `Shift+M` are not).
- Total length ≤ 40 after trimming; anything else (non-string, unknown token, duplicate
  modifier, empty) sanitises to `''` = no hotkey (`acc:34-46`).
- Recording from a key event (renderer): the key comes from the **physical** `KeyboardEvent.code`
  — `KeyX`→`X`, `DigitN`→`N`, `F1`…`F24`, `Space`/`Home`/`End`/`PageUp`/`PageDown`/`Insert`/
  `Delete` as-is, `ArrowUp`→`Up` etc.; modifiers from `ctrlKey`, `altKey`, `shiftKey`,
  `metaKey`→`Super` (`rhk:31-53`). Golden cases: `accelerator.test.ts`.
- Matching in the window (fallback) is a string compare of the recorded form against the two
  stored strings; `e.repeat` and editable targets are skipped; a match calls
  `preventDefault` (`MV:1439-1454`).
- Global registration (`hk`): only the two stored accelerators, mic first; a settings change
  unregisters exactly the accelerators that changed (never "unregister all"); registration
  failure or exception is silent; everything is released on quit. Registered at app ready
  from the stored settings, **independently of whether voice is enabled or connected**; a
  press only *asks* the renderer (`mumbleCommand` to the main window), which ignores it unless
  connected. `Super` is the Cmd key on macOS and the Windows/Super key elsewhere (Electron
  semantics).

### 3.12 Tray integration (`tray`, `svc:356-366`) — added by review

- Renderer → main report `{connected, micOn, deafened}` on **every** state emit; main
  normalises each to `=== true`, remembers which page reported, and rebuilds the menu only on
  a change. When the reporting page is destroyed, the mirror resets to all-false (items
  disappear).
- The two items (MUMBLE-46) are present only while `connected`; they sit after the unread
  count line and its separator. Clicking sends `toggleMic` / `toggleDeafen` to the main
  window's renderer — the same path as a global hotkey.

---

## 4. State machines and ordering

### 4.1 Session (protocol side)

```
            connect()
  Idle ─────────────────► Opening ──(TLS secureConnect)──► Verifying
                             │                                 │ verifyPeer(cert) awaited
                             │                                 ├─ refused/throws → fail('certificate-rejected')
                             │                                 └─ accepted → send Version, Authenticate;
                             │                                               start 15 s ping
                             ▼                                 ▼
               (handshake timer 10 s armed at connect())   Authenticating
                                                               │ ServerSync
                                                               ▼
                                                            Synced ──► Closed
  any state: socket error / Reject / oversized / timeout → fail(text) → Closed
```

Rules (`sess:131-317`, `sess:446-483`):

1. The handshake timer is armed when the socket is created and cleared only by ServerSync. The
   **trust prompt's time counts** against it.
2. If the session closed while `verifyPeer` was pending, the late answer is ignored
   (`sess:179`).
3. `fail(text)`: mark closed, stop timers, destroy socket, emit `error(text)` **then**
   `close`. `close()` (graceful): mark closed, stop timers, `end()`, destroy after 1 s, emit
   `close` only. A socket `close` event after either emits nothing more (`sess:163-169`).
   Each emits at most once.
4. Before ServerSync, ChannelState/UserState/ChannelRemove/UserRemove only update the maps.
   PermissionQuery before sync is dropped. TextMessage and PermissionDenied are forwarded at
   any time.
5. On ServerSync, in this order (`sess:298-317`): record our session; `currentChannel` = our
   user's channel from the map (0 if unknown); store welcome; synced = true; clear handshake
   timer; **send the auto-join** UserState if a channel name is configured and matches;
   publish `sync` snapshot (channels and users in map insertion order); then, if ServerSync had
   `permissions`, publish `permissions {channel: currentChannel (the LANDING channel — the
   join is not yet echoed), permissions, flush:false}`.
6. `currentChannel` changes only when a UserState for our session carries `channel_id`
   (`sess:292-294`); TextMessage goes to `currentChannel`.
7. A snapshot is null before sync or after close.
8. (review) The auto-join UserState is sent on **every** ServerSync that matches a configured
   channel, even when we already landed in that channel; it is **not** re-sent on a re-attach
   (the replayed snapshot is not a new ServerSync). Name matching uses map insertion order
   (the order Murmur announced the channels), so with duplicate names the first announced wins.
9. (review) Incoming `UDPTunnel` audio is forwarded regardless of sync state (`sess:330-347`
   has no `synced` gate); the renderer discards it until its output graph exists (§4.9).
   `Reject` and `CodecVersion` are also acted on in any state.
10. (review) No write backpressure: `send` writes to the socket and Node buffers without
    bound. During a TCP stall outgoing voice is **queued, not dropped**, and reaches the
    server late in a burst (receivers trim it with their jitter ceiling). A native client
    that drops instead diverges audibly only under congestion; either way it must not block
    the audio thread on the socket.
11. (review) `sendAudio` requires synced, so frames encoded during the handshake are dropped
    (in practice none: the renderer starts the mic only on sync).

### 4.2 Session ownership and re-attach (service side)

At most one session per app (`svc:79`). `connect` with a live session re-attaches instead of
reconnecting (`svc:201-204`). On re-attach the new holder receives `sync` (snapshot) then
`status connected`, or `status connecting` if the snapshot is null (`svc:132-145`). Event
order for a new session: `status connecting` → … → `sync` → `status connected` →
[`permissions`] → deltas … → on failure `status error(text)` → `status closed`.

(review) An explicit `disconnect` (and `stop()` generally) clears `active` **before**
closing the session, so the session's `close` is never forwarded: the caller receives no
`status closed` for a disconnect it asked for. Only failures and server-side closes reach the
renderer as `error`/`closed`. A connect with a session that is live but not yet synced also
re-attaches (it does not start a second handshake).

Detach triggers (`svc:372-395`): main-frame, non-same-document navigation start, or renderer
crash → detach (stop forwarding, start 30 s grace). WebContents destroyed → stop. Grace
expiry → stop. While detached, audio and events are not delivered. A native client has no
page reloads; the equivalent contract is: **the voice session must not be torn down by a
world reconnect or zone change**, and is closed on window close / app quit / explicit
disable.

### 4.3 Renderer voice state

States: `Disabled` (enabled=false) and, when enabled: `Suspended` (any suspend reason),
`Connecting`, `Connected`, `Waiting` (reconnect timer armed).

- `connect()` runs only if enabled, not suspended, not already connecting/connected
  (`MV:471-486`). It sets connecting, clears error, re-reads settings (host, hotkeys),
  subscribes to events, then calls connect; on `{ok:false}` → error text, reconnect scheduled.
- `disconnect()` (`MV:488-504`): unsubscribe **first** (so the resulting `closed` is not seen),
  disconnect, tear down audio, clear alerts, reset session/channel/registered, clear
  channels/users/permissions, emit state, emit empty tree, emit empty device lists.
- `status connecting` → connecting=true, error cleared. `status error` → error=text; if text is
  `certificate-rejected` → error `certificate not trusted`, enabled=false (persisted `0`),
  reconnect cancelled. `status closed` → connected=connecting=false, tear down audio, clear
  alerts and permissions, session=0, clear roster, emit tree, schedule reconnect if enabled
  and not suspended (`MV:659-686`). Note `status connected` changes no field.
  (review) `status closed` does **not** reset `myChannel`, `registered`, `error`, `notice` or
  the device lists — unlike `disconnect()`. Observable results: the *Register me* button keeps
  its last visibility, the header keeps showing the last error text through the backoff wait
  (`error && !connected` wins the status line), and `state.channel` keeps the stale id while
  `channelName` is `''` (the roster is gone), so MUMBLE-50 reports `''`. Every `status`
  event, including `connected`, ends with a state emit (tray report included).
- (review) While enabled but suspended, the header shows `Off` (or a stale error) even though
  the switch is drawn on: `disconnect()` does not touch `enabled`.
- `sync` (`MV:553-583`), in order: connected, error cleared, backoff reset, session stored,
  alerts cleared, activity cleared, permissions cleared, roster replaced, myChannel and
  registered derived from our user, start tree tick, start health watch, start playback, start
  mic if micOn, **push self state**, enumerate devices, emit state, emit tree.
- `suspend(r)`: first reason → cancel reconnect + disconnect. `resume(r)`: last reason removed
  and enabled → connect (`MV:457-469`).
- `reconnect()` (after settings save): if disabled, just refresh host; else disconnect,
  cancel backoff, connect (`MV:1656-1665`).

### 4.4 Event handling rules (`MV:585-656`)

- `channel`: upsert; if it is our channel emit state (name may have changed); emit tree.
- `channelRemove`: delete; emit tree.
- `user` (with `before` = previous entry):
  - `switched = before exists && before.channel != new.channel`.
  - If it is **us**: `moved = myChannel != new.channel`; update myChannel and registered
    (`userId !== undefined`); if moved: clear pending alerts and, if we have an ear in the new
    channel, send listen-remove for it. Emit state.
  - Else if `before?.channel != new.channel` (arrival or move): alert `joined` if new channel is
    ours; else alert `left` if before was in ours; if no `before`, log `joined`.
  - If `switched` (us or others): log `moved` with from/to **names at that moment**
    (`channel <id>` when unknown).
  - If `before` exists: log audio toggles (§4.6).
  - Emit tree.
- `userRemove`: delete, drop that peer's audio; if known and not us: alert `left` if they were
  in our channel; log `left`. Emit tree.
- `text`: ignored. `permission`: notice = reason; emit state.
- `permissions`: if flush, clear cache **first**; then if channel and permissions both
  defined, store and mark asked.

### 4.5 Mic/deafen coupling (`MV:1397-1469`)

- `toggleMic`: `on = !micOn`; log own toggle (`on ? (deafened ? 'undeafened' : 'unmuted') :
  'muted'`); if on, set deafened=false; set micOn=on; push self state; emit state.
- `toggleDeafen`: log (`deafened ? 'undeafened' : 'deafened'`); if deafened: deafened=false,
  micOn=micOnBeforeDeafen; else micOnBeforeDeafen=micOn, deafened=true, micOn=false; push;
  emit.
- Startup: `micOnBeforeDeafen = stored micOn`; if stored deafened, micOn=false
  (`MV:345-350`).
- Setting micOn starts/stops capture; setting deafened applies master gain; each persisted.
- External toggles (tray, hotkeys) are ignored unless connected (`MV:1433-1437`).

### 4.6 Activity log rules (`MV:1757-1837`)

Entry = `{seq, ts (ms epoch), name ('' → 'Someone'), kind, from?, to?, forced?}`; `forced` is
present only when true. Only while connected. `seq` starts at 1 after each sync. Cap 300,
oldest dropped. Kinds: joined, left, moved, muted, unmuted, deafened, undeafened.

Audio toggles from a UserState (only if the user's new channel is ours):

- not us: if `selfDeaf` changed → deafened/undeafened; else if `selfMute` changed →
  muted/unmuted.
- anyone (incl. us): additionally, if `deaf` changed → deafened/undeafened forced; else if
  `mute` changed → muted/unmuted forced.
- Our own self toggles are logged at the press, never from the server echo.

Display (`MUI:1127-1184`): time as local HH:MM (full timestamp in tooltip); text per kind
`joined`, `left`, `🎤 muted`, `🎤 unmuted`, `🎧 deafened`, `🎧 undeafened`, plus ` by admin`
if forced; move shows `→ <to>` with `<name>: <from> → <to>` tooltip. Newest first. Empty log
shows "Nothing has happened yet." (connected) or "Not connected.". Unseen count: entries with
`seq > seenSeq`; `seenSeq` advances to the newest seq whenever the Activity tab is shown or
repainted while shown; a newest seq lower than `seenSeq` resets it to 0; tab label
`Activity (N)` when N > 0.

### 4.7 Join/leave alerts (`MV:1720-1753`)

`queueAlert(name, joined)`: ignored if alerts disabled; push `{name || 'Someone', joined}`;
start a 600 ms timer if none. Flush: take all; if none, alerts disabled, or not connected →
drop. Title `Mumble · <our channel name>` or `Mumble`. ≤ 4 moves: body = one line per move
`<name> joined` / `<name> left`, joined by `\n`. > 4: `<J> joined, <L> left` omitting a zero
part. Notification not silent; title ≤120 chars and body ≤500 chars (desktop clamp,
`desktop/src/main.ts:408-420`); clicking it restores/shows/focuses the window. Pending alerts
are cleared on sync, on our own move, on disable of alerts, on close and disconnect.
(review) Delivery is best-effort: no notification at all where the platform has no
notification service (`Notification.isSupported()` false), and the body is the flushed
batch only — a person who joins and leaves within one 600 ms window yields two lines. The
alert queue holds only moves across **our** channel's edge; a move between two other
channels never alerts (it is still logged, MUMBLE-43).

### 4.8 Capture/send ordering

1. Mic starts only when connected and micOn and not already starting (`MV:1045`).
2. After the capture graph is up: start encoder, reset sink retries and re-apply the output
   sink (mic permission unlocks non-default sinks in Chromium), enumerate devices
   (`MV:1085-1091`).
3. Gate close → `endSpurt()`: only if a spurt is open; mark closed; wait for the encoder to
   flush all frames already submitted; **then** send `[0x01]` (terminator, empty)
   (`MV:1165-1178`). `stopMic` calls `endSpurt` first and closes the encoder only after that
   flush (`MV:1180-1208`).
4. Each encoded chunk is sent as `[0x00, ...opus]` unless > 1024 bytes (`MV:1153-1159`).

### 4.9 Receive ordering

Audio is ignored until the output graph exists (`MV:863-864`); the output graph is published
only after the playout processor is registered (`MV:709-711`). A peer is created on its first
packet; a decoder in a non-configured state is replaced on the next packet (`MV:903-910`). A
decode exception with a dead decoder drops the peer (`MV:887-891`).

(review) Additional receive rules:

- A peer (decoder + ring + gain) is kept across talk spurts and dropped only on that user's
  `UserRemove`, a decoder failure, or output-graph teardown. The ring's `primed` flag and any
  leftover samples (< one output block after the last underrun) therefore carry into the next
  spurt.
- The pull rule in §3.6 is evaluated **per 128-frame render quantum** (Web Audio's fixed
  block). The underrun/re-prime outcome depends on the block size `n`, so a native audio
  callback with another buffer size must run the ring in 128-frame sub-blocks to match the
  fixtures (§8.1 "jitter ring").
- Local per-user mute, volume 0 and deafen act on **gain only**: the audio is still decoded,
  and the talking dot (MUMBLE-37) still lights for a locally muted user and while deafened.
- An empty terminator packet still creates the peer if none exists.
- One shared playout module is registered per output context; if it fails to load, voice
  stays connected with no playback at all (§6.18).

### 4.10 Device recovery (`MV:1240-1393`)

- `devicechange` (or track `ended`) → debounce 750 ms → `recoverDevices`.
- `recoverDevices` (connected only): enumerate; compute input/output signatures (sorted lines
  `deviceId\tlabel`); if micOn and not starting: no mic → start; mic track not live → rebuild;
  inputs moved → if the wanted device (chosen unless absent) differs from what the mic was
  opened with, or the capture is on the default device, rebuild. If outputs moved and
  playback not starting: rebuild playback (or start it if absent). Re-emit device lists.
- Health check every 2 s: poll the device list (schedule recovery if signatures moved and no
  settle pending); mic on but closed → every 5th check try again; output context suspended →
  resume, else clock unchanged for 2 consecutive checks while running → rebuild; same for the
  mic context (track not live → rebuild).
- "Absent" = a chosen non-`default` id not in the list, but **unknown** (enumeration fails, or
  any device has an empty id because permission is missing) counts as present
  (`MV:2047-2056`).

### 4.11 UI repaint cadence

The tree is re-emitted every 200 ms while connected (to animate talking dots) and on every
roster change; rows are updated in place, never rebuilt (`MUI:669-776`). A native client must
reproduce the *visible* result (dot off ≤ talk-hold + one repaint after the last packet) but
should repaint only when the talking set or roster actually changed (resource budget).

---

## 5. Persistent data

### 5.1 `<userData>/mumble.json` (`set:19`, `set:42-99`)

`<userData>` = `<appData>/pixel-agents` (`desktop/src/userDataDir.ts:19`, `:68`; Linux
`~/.config/pixel-agents`, macOS `~/Library/Application Support/pixel-agents`, Windows
`%APPDATA%\pixel-agents`). UTF-8 JSON, one object, written with `JSON.stringify` (no
whitespace) in this key order:

```json
{"host":"","port":64738,"username":"","channel":"","certPath":null,"autoConnect":false,"hotkeyMuteMic":"","hotkeyDeafen":""}
```

Load (missing or unparsable file → defaults above): `host` string as-is; `port` integer in
1..65535 else 64738; `username` string cut to 64; `channel` string cut to 128; `certPath`
non-empty string else null; `autoConnect` `=== true`; hotkeys through `sanitizeHotkey`.
Save (patch over current): `host` trim, cut 255; `port` as above; `username` trim, cut 64;
`channel` trim, cut 128; `certPath` non-empty string else null; `autoConnect === true`;
hotkeys sanitized; then if `hotkeyDeafen` equals `hotkeyMuteMic`, `hotkeyDeafen` = `''`.
Non-string values for string fields keep the current value.

### 5.2 `<userData>/mumble-secrets.bin` (`set:20`, `set:105-140`)

Electron `safeStorage.encryptString(JSON.stringify({password, passphrase}))` — OS-keychain
backed encryption (on Linux forced to the libsecret backend, `desktop/src/main.ts:515-527`).
Rules: unavailable keychain → load returns empties and save **throws** (never plaintext);
undecryptable blob → empties (user re-enters); both empty after a save → file deleted. The
settings view exposes only `hasPassword` / `hasPassphrase` / `keychainAvailable`
(`svc:181-190`).

Native compatibility: the blob is Chromium `os_crypt` ciphertext. Reading an existing file
requires reimplementing that format per platform (not verified in this repo; see §9).
Behaviour-compatible fallback that the current code already defines: treat as undecryptable →
empty secrets → the user re-enters them once.

### 5.3 `<userData>/trusted-certs.json` (`trust:19-69`)

`{"<host>": ["sha256/<base64 of 32-byte SHA-256 of the leaf DER>", ...], ...}`; shared with
the app's HTTPS trust. Host key is the configured Mumble host string exactly. Corrupt file →
start empty. Accepting appends and rewrites the whole file.

### 5.4 Renderer `localStorage` (origin `app://bundle`)

| key | values | default | ref |
|---|---|---|---|
| `pa-mb-enabled` | `'1'` / `'0'`; absent = never touched | absent | `MV:430`, `MV:444`, `MV:450`, `MV:670` |
| `pa-mb-micon` | `'1'`/`'0'` | off | `MV:345`, `MV:1459` |
| `pa-mb-deaf` | `'1'`/`'0'` | off | `MV:346`, `MV:1467` |
| `pa-mb-master` | number string, clamp 0..2 | 1 | `MV:342`, `MV:1556` |
| `pa-mb-micgain` | number string, clamp 0..20 | 4 | `MV:2159-2172`, `MV:1563` |
| `pa-mb-gain-v2` | `'1'` once lifted | absent | `MV:2163-2167` |
| `pa-mb-micthresh` | number string, clamp 0..1 | 0 | `MV:344`, `MV:1570` |
| `pa-mb-joinalerts` | `'0'` disables | on | `MV:353`, `MV:1609` |
| `pa-mb-denoise` | `'1'` enables | off | `MV:356`, `MV:1583` |
| `pa-mb-uservol` | JSON `{"<display name>": number}`; non-numbers skipped; clamp 0..2 | `{}` | `MV:1687-1704` |
| `pa-mb-audiodebug` | `'1'` enables peer stats logs | off | `MV:333` |
| `pa-zv-mic` | input deviceId, `''` = default (shared with meetings) | `''` | `aset:36-42`, `MV:361-363`, `MV:1638` |
| `pa-zv-speaker` | output deviceId, `''` = default (shared) | `''` | same, `MV:1645` |
| `pa-mb-win-open`, `pa-mb-win-w` | dock window open flag and width | — | `client/src/ui/dockWindow.ts:47`, `OS:3146-3154` |

Number keys are parsed with `Number()`; non-finite falls back (master→1, threshold→0, gain→1
via `clampMicGain` after the lift). (review) Mumble shares **only** the two device ids with
the meetings' audio store; it does **not** read or write `pa-zv-master`, `pa-zv-micgain` or
`pa-zv-micthresh` — its master, boost and threshold are its own `pa-mb-*` keys. Every
`localStorage` write in `MV` is unguarded except `pa-mb-uservol` and the gain lift; a
native preference store should simply never fail a toggle because a write failed. Per-user mute is **not** persisted (in-memory, survives
reconnects within a page life). Device ids are browser-scoped ids and will not be meaningful
to a native audio backend (see §7).

### 5.5 Nothing else

No Mumble state is stored on the pixel-agents server beyond the transient `voiceChannel`
string. The PKCS#12 file stays where the user keeps it; only its path is stored, and it is
re-read (max 64 KiB, non-empty) on every connect (`set:22`, `set:144-153`).

---

## 6. Edge cases and error handling (as the current client actually behaves)

Connection:

1. **Error texts** (`sess:499-511`): `ENOTFOUND` → "server not found — check the address";
   `ECONNREFUSED` → "connection refused — check the address and port"; `ETIMEDOUT` →
   "connection timed out"; message matching `/mac verify failure|wrong final block|bad
   decrypt/i` → "wrong certificate passphrase"; else the raw message or "connection failed".
   Plus "the server did not respond in time", "the server sent an oversized message",
   "certificate-rejected" (→ "certificate not trusted"), Reject texts (§3.4.2),
   "no server configured", "connect failed" (bridge call threw).
2. **No host configured but toggle on**: `connect` returns `{ok:false,'no server
   configured'}` and the renderer keeps retrying with backoff up to every 30 s for as long as
   it stays enabled (`svc:208`, `MV:480-485`). Status line shows the error.
3. **Unreadable certificate file**: an `error` status "certificate file could not be read —
   connecting as a guest" is posted, immediately followed by `connecting`, which clears the
   error in the renderer — the message is effectively invisible (`svc:211-217`, `svc:267`,
   `MV:660-662`). Connection proceeds as guest.
4. **Trust prompt slower than 10 s**: the handshake timer fails the session; the renderer
   retries after the backoff; the dialog is shared per host+fingerprint
   (`trust:117-123`), so a later accept is remembered and the next attempt passes.
5. **Every certificate is prompted on first use**, including CA-valid ones — the Node socket
   never consults the system trust store (`sess:132-134`, `set:155-178`). A changed
   fingerprint prompts again; old fingerprints stay trusted.
6. Prompt contents (`trust:84-107`, `set:168-176`): title "Untrusted voice server
   certificate"; message "Trust the certificate for <host>?"; detail "<host> presented a
   certificate that is not trusted by the system.\n\nSubject: <CN=…, O=…|subjectaltname|
   (unknown)>\nIssuer:  <CN=…, O=…|(self-signed)>\nFingerprint: sha256/…\n\nOnly trust this
   if you recognize the voice server. The certificate will be remembered for this host; if it
   ever changes you will be asked again."; buttons "Cancel" (default, also on close) /
   "Trust and Connect". A fingerprint that is not 64 hex digits → reject without prompt.
7. A malformed single message never kills the connection; the protobuf reader never throws.
8. Non-Opus voice: dropped, one warning per session (`sess:330-338`). CodecVersion without
   Opus: console warning only.
9. Bridge input from the renderer is bounded: ids uint32, audio 1..1025 bytes, text ≤500,
   unknown channels refused for listen/permission queries; commands from a non-owner page are
   ignored (`svc:280-314`).

Roster:

10. A user's absent fields never reset; a UserState with no listen fields leaves the ear set
    untouched; duplicate adds are idempotent (`protocol.test.ts:72-92`).
11. A PermissionQuery flush with no channel must not be read as "root channel, no
    permissions" (`protocol.test.ts:105-111`). Unknown permissions ⇒ control hidden, never
    shown-and-refused.
12. A channel whose parent is itself or unknown is shown as a root (`MUI:698-706`).
13. Tree row titles: channel `<name> — <description>` or `Join <name>`; registered users get
    `<name> — registered on the server`.
14. Volume dropdown: steps 0, 25, 50, 75, 100, 125, 150, 200 %; a stored value not in the list
    is inserted in sorted order so opening the dropdown does not change it (`MUI:1034-1053`).
    Per-user settings key by display name, so a rename loses them.

Audio:

15. Mic open failure → error `mic unavailable: <message>`, retried every ~10 s while mic is
    on; a later success clears only an error with that prefix (`MV:1068`, `MV:1092-1095`,
    `MV:2004`).
16. Chosen device unplugged: capture opens the default instead (choice kept), output plays the
    default; returning device moves the graph back (`MV:1048-1051`, `MV:827-829`).
17. Output sink refused (Chromium before mic permission) → stay on default, retry 5×2 s, then
    warn "could not select the chosen speaker; using the system default" (`MV:834-837`).
18. Playout processor fails to load → no audio at all, connection stays up (`MV:734-741`).
19. Decoder error → that peer is rebuilt on the next packet (costs one spurt). Decoder rate ≠
    context rate → linear resample. Decoder channels > 1 → first channel.
20. Incoming terminator with audio (official Mumble) is decoded **and** ends the talk state;
    an empty terminator just ends it (`MV:893-900`).
21. Jitter overflow (TCP stall burst) discards oldest audio back to 80 ms; latency never stays
    above 250 ms.
22. Device lists are cleared (pickers show "—", disabled) on disconnect (`MV:503`,
    `MUI:1193-1210`). Device label fallback `Device <n>`.
23. **Device chosen in the Audio panel while Mumble runs is not picked up** by the running
    Mumble session: the ids are read once at construction (`MV:361-363`); only the Mumble
    panel's own pickers change them live.
24. Noise-filter toggling while the mic runs rebuilds the mic; a filter failure at start
    leaves the mic running unfiltered with the browser's suppression back on.
25. Potential race (not observed, inferred from code): if the gate reopens while an
    `endSpurt` flush is still pending, the deferred empty terminator can be sent after frames
    of the new spurt, resetting the sequence mid-spurt (`MV:1173-1177`, `sess:378`). A native
    implementation should send the terminator in-order on the same queue as the frames.
26. Deafened at startup: mic stays off even if `pa-mb-micon` is `1`; un-deafen restores it.

UI:

27. Tray items appear only while connected; tray state is reset to all-false when the
    reporting page is destroyed (`svc:378-381`); rebuild only on change (`tray:313-326`).
28. Settings save errors: port not integer 1..65535 → dialog "Port must be a number between 1
    and 65535."; equal hotkeys → "The two hotkeys must differ — one key cannot both mute the
    mic and silence everyone."; save failed → "Could not save the Mumble settings."; no
    keychain while a secret was entered → "Settings saved, but this system has no keychain, so
    the password could not be stored." (`MSUI:197-238`). Blank port field means 64738. Blank
    secret fields leave stored secrets alone; clearing the certificate also clears a stored
    passphrase.
29. Status line priority: error (when not connected) > `Connected — <host>` > `Connecting…` >
    `Off` (host set) > `Not configured — open ⚙` (`MUI:589-600`). Note text:
    `<notice>` + ` — <hint>.` when a hint exists.
30. Hotkeys: a global grab that the OS refuses fails silently; the in-window fallback ignores
    repeats, editable targets (input, textarea, select, contenteditable), and acts only when
    connected; where the global grab works the OS consumes the key so there is no double
    toggle (`hk:1-15`, `MV:1442-1454`).

Added by the completeness review:

31. **Retry forever** (MUMBLE-56): `Reject` of any type, a kick, a wrong passphrase, a corrupt
    PKCS#12 (the synchronous `tls.connect` throw), DNS failures — all reconnect with backoff
    while enabled. The header shows the reason during each wait.
32. **Mic errors are invisible while connected.** `mic unavailable: …` is stored in `error`,
    but the status line shows `error` only when not connected (`MUI:590-600`). While connected
    the only symptom is a mic that stays silent (no meter movement); after a later `closed` the
    stale mic error can become the displayed reason.
33. **Encoder failure**: the `AudioEncoder` error callback does nothing (`MV:1104-1106`); the
    mic keeps metering but transmits nothing until the mic is toggled or rebuilt (device
    recovery, filter toggle, reconnect).
34. **A stored server password cannot be removed from the UI**: an empty password field
    means "leave unchanged" (`MSUI:223`); only the passphrase has a clear path (clearing the
    identity). The bridge itself accepts `password: ''` as a clear.
35. **Empty username** connects as `player` (`svc:222`), despite the form's
    `(your display name)` placeholder — the world's display name is never used.
36. **Mic-gain lift runs on fresh profiles too**: `readMicGain` sets `pa-mb-gain-v2` only
    when it finds a stored gain without the flag. A first-ever launch stores nothing and sets
    no flag; if the user then lowers the boost below 4, the **next** launch lifts it back to 4
    once and sets the flag (`MV:2159-2177`). Parity means reproducing this, or recording it as
    a deliberate fix (§9.9).
37. **Physical vs layout keys** (inferred, not verified on a non-US layout): the recorder and
    in-window fallback use `KeyboardEvent.code` (physical US position), while Electron's
    `globalShortcut` resolves the same string by key *label* in the active layout. On QWERTZ,
    `Ctrl+Z` recorded by pressing the key labelled Y would be grabbed globally on the key
    labelled Z. See §9.10.
38. **Outgoing voice under TCP stall** is queued, never dropped (§4.1 rule 10).
39. **Channels in a parent cycle** that contains no self-parented or unknown-parent channel
    are never reached by the tree walk: not shown, not permission-queried (`MUI:690-760`).
    Murmur does not produce this; a scripted fake server can.
40. **Local mute is by display name and not persisted**; two users with the same name share
    one mute and one volume (`MV:1614-1634`).
41. **Settings saved while voice is off** do not connect; they only refresh the host and
    hotkey strings (`MV:1656-1660`).
42. **Hotkey fallback strings are stale until the next connect/reconnect**: the renderer
    re-reads them only in `autoStart`, `connect()` and `reconnect()`; since every save
    reconnects (MUMBLE-57) this is not observable in practice.

---

## 7. Browser / Electron APIs the feature depended on

| API | What it did | Native obligation |
|---|---|---|
| Node `tls.connect` (main) | TLS client, `rejectUnauthorized:false`, SNI except IP literals, PKCS#12 `pfx`+passphrase, `getPeerCertificate().fingerprint256`, `subject.CN/O`, `issuer`, `subjectaltname` | TLS client with a custom verifier that accepts any chain but exposes the leaf DER for SHA-256 pinning; PKCS#12 parsing with passphrase; map errors to §6.1 texts |
| Electron `safeStorage` | OS-keychain encryption of the secrets blob; `isEncryptionAvailable` | OS keychain (Secret Service / macOS Keychain / Windows Credential store or DPAPI); never plaintext; report availability |
| Electron `dialog.showMessageBox` | modal trust prompt | native modal dialog (or in-app modal) with the same text and Cancel default |
| Electron `dialog.showOpenDialog` | `.p12/.pfx` picker | native file picker |
| Electron `globalShortcut` | system-wide hotkeys, best effort | global hotkey registration where the platform allows; in-window fallback otherwise |
| Electron `Tray` menu | two checkbox items | tray integration (shared with the rest of the desktop shell) |
| Electron `Notification` | join/leave alerts, click focuses window | OS notifications |
| `app.getPath('userData')` | location of the three files | same directory, same file names |
| IPC + `contextBridge` | renderer↔main split, validation | disappears; keep the validations as input sanitisation |
| `getUserMedia({audio:{deviceId exact, echoCancellation:true, noiseSuppression, autoGainControl:false}})` | open mic **with WebRTC's echo canceller and noise suppressor** | native capture (48 kHz mono or resampled) **plus an AEC and NS stage** — without AEC, speakers leak back into the mic; this is the largest functional gap a native port must fill |
| `AudioContext({sampleRate:48000})` | graph clock; Chromium resampled to the device rate invisibly | native resampling between device rate and 48 kHz on both capture and playback |
| `AudioWorklet` (capture tap, playout ring, DeepFilter) | real-time processing off the main thread | real-time audio callback; jitter ring per peer with the exact push/pull rules of §3.6 |
| `GainNode`, `DynamicsCompressorNode`, `AnalyserNode` | input gain, limiter (−6 dB, 20:1, hard knee, 3/250 ms), meter tap (512-sample window) | equivalent DSP; the meter formula must match §3.6 exactly; limiter behaviour is Chromium's compressor — match parameters, exact curve not required |
| WebCodecs `AudioEncoder` (opus, 48 k, mono, 32 kbps, frameDuration 20 ms) | encoding; unspecified knobs take WebCodecs/Chromium defaults (per the W3C Opus codec registration: complexity implementation-defined, no in-band FEC, no DTX, `application` "audio", `signal` "auto" — **not verified against this Chromium build**) | libopus encoder at the same rate/frame/bitrate; `application` choice is open (§9) |
| WebCodecs `AudioDecoder` with OpusHead pre-skip 0 | decoding | libopus decoder, 48 kHz mono, no pre-skip |
| `AudioContext.setSinkId` / `HTMLMediaElement.setSinkId` | output device choice | native output device selection |
| `navigator.mediaDevices.enumerateDevices`, `devicechange`, track `ended` | pickers and hot-plug recovery | native device enumeration and change notification (or polling every 2 s, which the client already does as a fallback) |
| `localStorage` | preferences (§5.4) | native preference store; migration of existing values is optional (§9) |
| `fetch` | `/mumble/config` suggestion; DeepFilter assets | HTTP client with bearer; model file shipped with the app |
| WASM DeepFilterNet in a worklet | neural denoise | native DeepFilterNet3 runtime with the same model and 100 dB limit |
| `performance.now`, `setInterval/setTimeout` | timers | monotonic clock; timers only while needed (render-on-demand budget) |
| (review) Chromium media permission + Electron's default macOS `Info.plist` | the app's `electron-builder.yml` sets no `NSMicrophoneUsageDescription` and main installs no permission handler, so on Linux/Windows the mic opens without any prompt and on macOS the system TCC prompt comes from Electron's own bundled plist key (inferred from Electron's defaults, not verified in this repo) | macOS bundle **must** carry `NSMicrophoneUsageDescription` (and, if ever hardened-runtime signed, the `com.apple.security.device.audio-input` entitlement) or capture fails/crashes; a denied permission must surface as `mic unavailable: <reason>` (§6.15) and be retried like any other open failure; Linux/Windows: no prompt |
| (review) Electron `globalShortcut` on Wayland | grab fails or never fires (`hk:5-9`) | same best-effort contract; the in-window fallback is mandatory, not optional |
| (review) Electron close-to-tray (`desktop/src/main.ts`) | hides the window, keeps the renderer and therefore voice alive | hiding must not stop the voice pipeline (MUMBLE-55) |

Dependency availability checked on this machine 2026-11-26 (for planning; not a choice):
`pkg-config` reports libopus 1.6.1, webrtc-audio-processing-1 1.3, speexdsp, libpulse,
libpipewire-0.3. `cargo search` lists `opus 0.4.0`, `audiopus 0.3.0-rc.0`, `cpal 0.18.2`,
`webrtc-audio-processing 2.1.0`, `deep_filter 0.2.5`, `nnnoiseless 0.5.2`,
`tokio-rustls 0.26.6`, `p12-keystore 0.4.1`, `keyring 4.2.0`, `global-hotkey 0.10.0`,
`prost 0.14.6`. Suitability, maintenance and Windows/macOS support of each are **not**
evaluated here.

---

## 8. Parity oracle

### 8.1 Golden fixtures to record from the TypeScript original

Run the original modules under Node (`cd server && node --import tsx <script>` importing
`desktop/src/mumble/*.ts` and pure functions from `client/src/voice/*.ts`); store outputs as
JSON/hex under `native/` test fixtures. The vectors in §3.4/§3.5 were produced exactly this
way and are the first fixtures.

| fixture | source function | inputs |
|---|---|---|
| varint encode/decode | `encodeVarint`, `readVarint` | all width boundaries; negative forms `0xF8…`, `0xFC…`; truncations |
| protobuf encoders | `encodeVersion`, `encodeAuthenticate`, `encodePing`, `encodeUserState`, `encodePermissionQuery`, `encodeTextMessage` | each use in §3.4.1, unicode strings, empty strings |
| protobuf decoders | every `decode*` in `proto` | absent fields, repeated fields, flush-only PermissionQuery, garbage (`ff ff ff`, `0a 7f`) |
| frame reassembly | `FrameReader` | the stream of `protocol.test.ts:192-218` at every split point; oversize |
| voice packets | `packAudio`, `unpackAudio` | seq/len/terminator combos, non-Opus header, truncation, trailing bytes |
| listen delta | `applyListening` | the table in `protocol.test.ts:85-92` |
| hotkey grammar | `sanitizeHotkey`, `acceleratorFromEvent` | `accelerator.test.ts` cases; every `KeyboardEvent.code` class × modifier subsets |
| Opus duration | `opusDurationUs` (module-private: copy into the harness) | all 256 TOC bytes × code-3 counts 0..63, empty packet |
| resample | `resampleLinear` | rate pairs 44100→48000, 48000→44100, 16000→48000; lengths 1, 2, 960 |
| jitter ring | `VOICE_WORKLET` `PaVoicePlayout` (evaluate the string with a stub `AudioWorkletProcessor`) | scripted push/process sequences incl. burst > max, underrun, re-prime; record outputs and counters |
| meter + gate | `MicGraph` level loop (extract formula) | synthetic RMS sequences × thresholds × timestamps |
| settings sanitise | `loadMumbleSettings`, `saveMumbleSettings` logic (`set:50-99`, Electron-free copy) | malformed JSON, out-of-range ports, long strings, equal hotkeys; record resulting `mumble.json` bytes |
| fingerprint format | `toChromiumFingerprint` | hex with colons → `sha256/<b64>`; invalid lengths |
| roster/log/alerts | `MumbleVoice` event handling with stub bridge, `localStorage`, timers, `navigator` | scripted `MumbleEvent` sequences (sync, arrivals, moves, own move into a listened channel, admin mute, removals, flush) → record emitted states, trees, activity entries, alert bodies, outgoing bridge calls |

### 8.2 Wire-level black-box check

No Mumble server exists in the repo or on this machine (`murmurd`/`mumble-server` not
installed). Two ways to check a native build against the original:

1. **Scripted fake server** (preferred, deterministic): a TLS listener with a fixed
   self-signed certificate that, on connect, records every frame it receives and plays back a
   scripted sequence (ChannelState×N, UserState×N, ServerSync with permissions, later deltas,
   PermissionQuery answers and a flush, UDPTunnel voice from fake sessions, Reject variants).
   Run the Electron client and the native client against the same script; compare the recorded
   client→server frame sequences after normalising `os_version`, ping timestamps and Opus
   payload bytes. Expected invariants: Version→Authenticate order and bytes; self-state after
   sync; auto-join after sync; one PermissionQuery per channel reachable in the tree
   (all of them, window open or not, the landing channel excepted — MUMBLE-22); seq 0,2,4,… and the
   empty terminator `80 xx a000`; ping every 15 s ±; no frame before trust acceptance.
2. **Real Murmur 1.4/1.5** (needs installing outside this machine's system, or a container):
   interoperability with the official client, ChannelListener echo, self-register refusal
   text.

### 8.3 Observable outputs to compare

- Client→server frame transcript (above).
- `mumble.json` bytes after identical settings edits; `trusted-certs.json` after acceptance.
- Room messages sent to an isolated pixel-agents server (`voiceChannel` payloads and their
  order across connect, join, move, disconnect, room reconnect) — observable by a headless
  Colyseus client in the same zone reading `CharacterSync.voiceChannel`.
- OS notification titles/bodies (capture via a stub notifier).
- Activity log entries and status-line strings for the scripted event sequences.
- Audio: with a fake server playing known Opus packets (e.g. a 1 kHz tone with deliberate
  bursts and gaps), record the native output PCM and compare jitter-ring behaviour (priming
  delay ≈ 80 ms, burst trimmed to ≤ 250 ms, silence on underrun) against the ring fixture;
  outgoing audio: feed a WAV into capture and check frame count, seq, gate edges and the
  terminator timing.
- Resource budget (not a parity item but a requirement of the rewrite): idle connected session
  with no talking must not repaint or wake more than the 15 s ping and the timers a native
  design keeps.

---

## 9. Open questions (no server change needed for any of them)

1. **Secrets migration**: reimplementing Chromium `os_crypt` per platform to read the existing
   `mumble-secrets.bin`, versus the code's own fallback (re-enter once). Unverified in-repo.
2. **localStorage migration**: preferences live in Chromium's LevelDB for origin
   `app://bundle`; reading them is possible but brittle. Without it, a native first run uses
   the defaults in §5.4.
3. **Device identity**: browser `deviceId`s (`pa-zv-mic`, `pa-zv-speaker`) are opaque hashes
   and cannot be mapped to native device names; a native client stores its own identifiers.
4. **Echo cancellation / noise suppression**: the browser provided WebRTC AEC+NS for free.
   A native equivalent is required for parity; which implementation (and its Windows/macOS
   build story) is undecided.
5. **Opus encoder knobs**: the exact `application`, complexity and VBR mode Chromium's
   WebCodecs encoder used are not set by the code and were not measured; pick VOIP-appropriate
   values and verify against recordings.
6. **Trust prompt for CA-valid certificates**: the current behaviour prompts even for
   publicly-valid certificates (§6.5). Kept for parity unless the owner decides otherwise.
7. **Terminator ordering race** (§6.25): a native implementation can make it impossible; that is
   a deliberate, invisible divergence.
8. (review) **Infinite retry after Reject/ban** (MUMBLE-56): keep for parity, or stop retrying
   on Reject types that cannot heal by themselves (2 name taken, 4/5 wrong password, 6–9
   certificate/ban)? Owner decision; the server contract is unaffected either way.
9. (review) **Mic-gain lift on fresh profiles** (§6.36): reproduce, or fix by treating
   "no stored gain" as already lifted. Invisible to other users except as a louder mic.
10. (review) **Hotkey key semantics** (§6.37): the stored string must stay Electron syntax,
    but a native global-hotkey library must choose physical-position or layout-label
    resolution; the two current paths already disagree on non-US layouts. Recommend physical
    (scan-code) everywhere and document it.
11. (review) **Opus frame-duration fallback**: if the engine refused `opus.frameDuration`, the
    current client configured the encoder without it (`MV:1116-1120`) and then relied on the
    WebCodecs default (20 ms) while still advancing the sequence by 2 per packet. A native
    libopus encoder must emit exactly 20 ms packets, or advance the sequence by
    `duration/10 ms`, to keep the server's sequence semantics right.
