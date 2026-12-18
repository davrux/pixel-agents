# Matrix chat (Element-compatible) — compatibility spec

Status: specification only. Nothing in this document is implemented in `native/` yet.

Completeness review (2026-11-26): added MATRIX-97…100 and §3.12; corrected the read-marker ordering
(MATRIX-53, §4.8), the threads-list fetch cache (MATRIX-82) and the upload error wording (§4.11);
documented the `m.mentions`-on-reply interop consequence (§3.4.1, §8.4) and filled in exact
wording, keyboard and focus rules across MATRIX-02…92.

Second completeness review (2026-11-27): added MATRIX-101…103. Corrected several displayed error
texts that the first pass took from the throw site rather than from what reaches the screen — every
status-0 `MatrixError` that goes through `describeError` is shown as the CORS/network sentence
(MATRIX-13, MATRIX-101), which changes MATRIX-26, 62, 78, 89 and §3.4.3/§6.3; corrected the
threads-list wire behaviour (MATRIX-82, §3.3: limit 30, two parallel list requests, one fetch per
room per run because of the SDK's `threadsReady`), the receipt `thread_id` rule (§4.8: derived from
the target event, so a thread with only its root loaded sends `main`), the own-avatar source
(MATRIX-44), MATRIX-28's field clearing, MATRIX-29's empty-file line, the emoji count (MATRIX-67);
documented `/versions`-driven thread support and the SDK's background requests (§3.3), the
soft-logout device-id carry-over limits (MATRIX-14, §6.1) and the Element formatting features that
are silently flattened (MATRIX-103).

Source of truth (read-only reference): `client/src/matrix/` (23 files, 15 863 lines), the host
integration in `client/src/scenes/OfficeScene.ts`, the desktop bridge (`client/src/desktop/bridge.ts`,
`desktop/src/main.ts`, `desktop/src/tray.ts`) and the library the TypeScript delegates most protocol
work to: `matrix-js-sdk` **42.2.0** (installed version; `sdk.ts` comments still say 42.1.0) with
`@matrix-org/matrix-sdk-crypto-wasm` ^18.4.0 (the WASM build of the Rust `matrix-sdk-crypto`).
File references below are `path:line` relative to `client/src/matrix/` unless a path says otherwise;
`SDK:` references are relative to `client/node_modules/matrix-js-sdk/lib/`.

Conventions used in this document:

- "UTF-16 length" means JavaScript `String.length`. Several truncations are by UTF-16 code unit and
  can split a surrogate pair; where that matters it is called out. A native port that wants
  byte-identical output must count the same way.
- Regular expressions are quoted verbatim in JavaScript syntax. JS semantics apply: without the `u`
  flag `\w` is `[A-Za-z0-9_]`, `\s` is the full ECMAScript whitespace set (includes U+00A0, U+FEFF,
  U+2028/2029 and the Unicode `Zs` category), `.` excludes line terminators. Several patterns use
  look-behind/look-ahead, which the Rust `regex` crate does not support (see §7 and §8).
- "Toast" = a transient status line (4 s, click to dismiss — MATRIX-95).
- Quoted UI strings are exact, including typographic apostrophes (’) and ellipses (…).

---

## 1. Purpose and boundaries

### 1.1 What it is

A complete, self-contained Matrix client embedded as the left-hand docked window of the
pixel-agents desktop app. It talks **directly to the user's own homeserver**; the pixel-agents
server never relays Matrix traffic and holds no Matrix credentials (docs/design.md:288-290). It must
stay interoperable with Element on the same homeserver: same event shapes for messages, replies,
edits, reactions, threads, mentions, formatted bodies, encrypted attachments; same room-key export
file format; same secret-storage (4S) / key-backup / cross-signing objects.

### 1.2 The only coupling to the pixel-agents server

- The pixel-agents user id (`paUserId`) namespaces every stored Matrix artefact on the device. It
  arrives in the server's `viewerIdentity` room message (`m.userId`, OfficeScene.ts:938-942). When
  that message has not arrived (server down), Matrix still starts if **exactly one** stored session
  exists on the device (MATRIX-02).
- Nothing else. No pixel-agents message, route or `PROTOCOL_VERSION` is involved. Matrix keeps
  working while the pixel-agents server is unreachable.

### 1.3 In scope

Password login with well-known discovery; session persistence; end-to-end encryption (Olm/Megolm
via `matrix-sdk-crypto`), recovery key/phrase unlock (4S), recovery set-up, server key backup,
Element room-key file import/export, a read-only device list; room list (DMs, groups, invitations);
timeline with local echo, pagination, read receipts, typing; composer with markdown subset,
@-mentions, replies, edits, reactions, deletion, emoji picker; attachments (pictures, files, video
playback) with encrypted-attachment codec; threads; members, media overview, room info; create DM,
create group, join by alias/id; profile picture; desktop notifications and unread badges.

### 1.4 Explicitly NOT implemented (behaviour when encountered is part of the contract — MATRIX-96)

SSO/OIDC/token login, registration, spaces (no hierarchy; a space room is listed as an ordinary
group), interactive (SAS/emoji/QR) verification, verifying other devices, cross-signing reset, room
settings editing (name/topic/history/power levels), kick/ban, presence display, calls, polls,
stickers (not rendered at all), inline images/custom emotes (rendered as `[alt]` text), spoilers
and text colours (rendered as plain text — MATRIX-103), voice
messages (downloadable file), location, read-marker line, message search, room upgrades/tombstones,
per-room notification settings, multiple concurrent accounts, nested threads, sending `m.audio`/
`m.video`/`m.notice`/`m.emote`, message forwarding, pinned events, typing in threads (room-scoped).

---

## 2. Feature inventory

Every user-visible or wire-visible behaviour. IDs are stable; the structured summary uses the same
IDs. Each item names the source; §3 holds the exact payloads, §4 the ordering, §6 the edge cases.

### Host integration and lifecycle

- **MATRIX-01 — Panel handle API.** The feature is created with
  `createMatrixClient(mount, {paUserId, onUnreadChange(n), onRequestClose()})` and returns
  `{setDocked(bool), ownsFocus(): bool, openDm(mxid), destroy()}` (index.ts:13-39). `setDocked`
  tells it the window opened/closed (only affects the 60 s time refresh, MATRIX-48, and notification
  attention, MATRIX-90). `ownsFocus` is true when keyboard focus is anywhere inside the panel; the
  host uses it to stop WASD/Enter reaching the game and zone chat (OfficeScene.ts:2395-2405,5641).
  `openDm(mxid)` ignores input not matching `^@[^:\s]+:[^:\s]+$` (MatrixUI.ts:112,390-400); signed
  out, it remembers the target and replays it after the next successful login (MATRIX-17).
  `destroy()` runs on `pagehide` and must never delete stored data (store.ts:770-778).
- **MATRIX-02 — Identity resolution.** `paUserId` = server's `viewerIdentity.userId` once received;
  before that, the single stored session's id if exactly one `pa-mx:*` key exists, else none and the
  ✉ button is disabled with title `Connecting…`; once an identity exists it is enabled with title
  `Matrix chat` (OfficeScene.ts:1595-1608, sessionProbe.ts:45-57).
  When the identity later arrives and differs from the one Matrix was started under, the running
  client is destroyed, unread is reset to 0, and it is restarted under the right identity, reopening
  the window if it was open (OfficeScene.ts:1616-1626). `storageKey('')` is `pa-mx:_`.
- **MATRIX-03 — Background auto-start.** As soon as an identity is known, if a stored session exists
  for it (`pa-mx:<id>` present) or the window was open last time (`pa-mx-win-open` = `1`), the client
  is started without being shown, so sync, unread badge and notifications run with the panel closed;
  a previously open window is reopened (OfficeScene.ts:1662-1685, 719-724). Matrix is started
  before the pixel-agents connection is attempted. If loading/constructing the client fails, zone
  chat gets the system line `Could not load Matrix chat — try reloading.` and the ✉ button stays
  usable for another attempt (OfficeScene.ts:1658-1663). Clicking ✉ (or `/matrix`) loads the client
  if needed and toggles the window; the button carries an `active` style while open.
- **MATRIX-04 — Unread badge.** On every coalesced `rooms` signal the panel reports
  `totalUnread + inviteCount` to the host, where `totalUnread` = sum of `unread` over listed rooms
  (MATRIX-45) and `inviteCount` = number of rooms with membership `invite` (MatrixUI.ts:441-442,
  1449-1451). The host shows it on the ✉ button (`99+` above 99, hidden at 0) and forwards it to the
  desktop tray: tray icon switches to the "unread" icon, tooltip `Pixel Agents — 1 new message` /
  `Pixel Agents — N new messages` / `Pixel Agents`, and the macOS dock badge (`app.badgeCount`) is set
  (OfficeScene.ts:1695-1711; desktop/src/tray.ts:131-135,193-200,298-310). Reported as 0 on logout.
- **MATRIX-05 — `/matrix [@user:server]` command.** In zone chat: refused with
  `Still connecting — try again in a moment.` before identity; argument must match
  `^@[^:\s]+:[^:\s]+$` else `Usage: /matrix [@user:server]`; otherwise loads and opens the window and,
  with an argument, `openDm(arg)` (OfficeScene.ts:5660-5676).
- **MATRIX-06 — Escape and focus rules.** Escape inside the panel: if the top view is `rooms` (or
  signed out) the host is asked to close the window, else navigate back one frame
  (MatrixUI.ts:342-347,870-877). Popovers (menu, emoji picker, mention list) consume Escape first,
  and so does the composer (MATRIX-100: it cancels reply/edit or blurs, never navigates).
  Opening a room or thread focuses the composer; opening info/encryption focuses the section; closing
  a popover returns focus to its anchor unless an entry was chosen; after modal dialogs and reactions
  focus returns to the composer (`refocusComposer`, MatrixUI.ts:2559-2563). Rule: focus must never
  fall to "nowhere" while the panel is in use, or the next keystroke walks the avatar.
- **MATRIX-07 — Teardown.** `destroy()` stops sync, releases the single-instance lock, zeroes cached
  secrets, revokes every media object URL, drops pending notifications; it never deletes storage
  (store.ts:756-778, crypto.ts:688-698, media.ts:599-604).

### Login and session

- **MATRIX-08 — Homeserver address normalisation** (session.ts:36-63). Trim; empty → error
  `That doesn't look like a server address.`; no `://` → prefix `https://`; unparsable → same error;
  scheme must be `https:` or `http:` with host `localhost`, `127.0.0.1` or `[::1]` (case-insensitive)
  else `HTTPS is required; this page is served over a secure connection.`; drop query and fragment;
  strip one trailing `/` from the path; result `baseUrl = <scheme>//<host[:port]><path>`,
  `origin` = lower-cased origin.
- **MATRIX-09 — Well-known discovery** (session.ts:65-101). GET
  `<origin>/.well-known/matrix/client`, redirects treated as errors, 10 s timeout, abortable. Any
  failure, non-2xx, non-JSON or missing/non-string `m.homeserver.base_url` → fall back to the typed
  value. A present `base_url` is re-run through MATRIX-08 and **its** result (including an error) is
  used. On blur/change of the homeserver field (debounced 300 ms) discovery runs in the background
  and, when the discovered origin differs from the typed origin, shows hint
  `Signing in to <discovered origin>` (MatrixUI.ts:1151-1191).
- **MATRIX-10 — Login-flow probe; SSO unsupported.** GET `<baseUrl>/_matrix/client/v3/login`; if no
  flow has `type == "m.login.password"`, the form is hidden and replaced by
  `This homeserver requires single sign-on, which this client does not support yet.` plus a button
  `Try a different homeserver` that restores the form (session.ts:138-146, MatrixUI.ts:1114-1128,
  1225-1230).
- **MATRIX-11 — Password login** (session.ts:148-174, MatrixUI.ts:1212-1260). Submit by button or
  Enter in any of the three fields; while busy all inputs disabled and button reads `Signing in…`.
  Order: discovery (MATRIX-09) → flow probe → POST login (§3.2) with the user field **untrimmed**,
  `initial_device_display_name: "pixel-agents"`, and `device_id` only when re-logging after a soft
  logout (MATRIX-14). Success: session saved, password field cleared, store started, view reset to
  rooms, pending DM replayed. A second submit while one is running is ignored. Errors go to the
  login error line; `<host>` in MATRIX-13 is derived from the **raw field** (`hostFromInput`,
  MatrixUI.ts:1193-1201): trimmed; if it has no `scheme://` prefix (`^[a-z][a-z0-9+.-]*:\/\/`, case
  insensitive) `https://` is prepended; the parsed URL's `host`, else the trimmed input. The user
  field has `autocomplete=username`, the password `current-password`, the homeserver field no
  spellcheck. A hint shown by MATRIX-09 is hidden at the start of each background discovery and only
  re-shown when the **typed** value normalises successfully and its origin differs.
- **MATRIX-12 — Session persistence.** The session JSON (§5) is saved per `paUserId` and loaded at
  construction; an invalid/mistyped record is treated as absent (session.ts:176-212). A stored
  session starts the store immediately and restores the last view (MATRIX-94).
- **MATRIX-13 — Error wording** (session.ts:224-233). Network/CORS/redirect failure (status 0) →
  ``Could not reach `<host>`. Check the address — the homeserver may also be refusing requests from
  this app (CORS).`` (host = `host[:port]` of the typed or session URL, backticks literal);
  `M_FORBIDDEN` → `Wrong user name or password.`; `M_LIMIT_EXCEEDED` →
  `Too many attempts — try again in a moment.`; `M_UNKNOWN_TOKEN` or `soft_logout:true` →
  `Your Matrix session expired — sign in again.`; else the server's `error` text, else HTTP status
  text, else `Something went wrong talking to the homeserver.`. The same function words almost every
  other error toast in the panel. `<host>` differs by caller: the login view uses the raw field
  (MATRIX-11); the rest of the panel uses `host[:port]` of the session's `hsBaseUrl` (`''` when
  signed out, MatrixUI.ts:4019-4030); the **encryption view** uses the part of the own MXID after the
  first `:` (`hostFromMxid`, EncryptionUI.ts:1020-1023), i.e. the server name, not the base URL.
  **The mapping is keyed on status and errcode, never on the throw site's message** (types.ts:23-63,
  session.ts:224-233): "network" means `status == 0`, and `MatrixError.from` gives status 0 to
  *every* non-SDK error (a plain `Error`, a `ConnectionError`, an abort, and every
  `new MatrixError(0, '', '<display text>')` the TypeScript throws locally). So any locally worded
  error that is routed through this function is **displayed as the `Could not reach …` sentence**,
  and any homeserver `M_FORBIDDEN` is displayed as `Wrong user name or password.` and any
  `M_LIMIT_EXCEEDED` as `Too many attempts — try again in a moment.`, whatever the action was.
  Where each surface routes its errors is MATRIX-101; reproduce that routing exactly or record a
  deliberate fix in §8.4 — do not "fix" individual strings ad hoc.
- **MATRIX-14 — Soft logout** (store.ts:639-653, MatrixUI.ts:525-557). A request failing with
  `soft_logout: true`: session record deleted, store torn down **without** wiping the crypto store,
  view reset, login shows `Your Matrix session expired — sign in again.`, and the next login sends
  the previous `device_id` so the same device (and its keys) is re-adopted.
  The carried device id lives **only in memory** (`pendingReloginDeviceId`, MatrixUI.ts:127,531,
  1241-1243): it is `currentDeviceId`, else the stored session's id, and it is consumed by the next
  successful login whatever account is typed. Two consequences (§6.1): after an app restart the
  re-login gets a **new** device id while the namespace (§5.1 — it does not contain the device id)
  still holds the old device's crypto store; and a re-login as a *different* account sends the old
  account's device id. A failed login keeps it for the next attempt.
- **MATRIX-15 — Remote (hard) logout.** `M_UNKNOWN_TOKEN` without soft logout: sync stopped, local
  crypto store wiped (MATRIX-16 wipe sequence, no `/logout` call), session deleted, login shows the
  expired message; the next login never reuses the device id.
- **MATRIX-16 — Manual sign-out** (MatrixUI.ts:1041-1053, store.ts:2425-2480). Buttons ⎋ (top strip,
  title `Sign out — invalidates this session on the homeserver`) and `Sign out` (encryption view)
  ask: `Sign out of Matrix? This deletes this device's encryption keys from this browser. Without a
  recovery key or an exported key file you will not be able to read old encrypted messages here
  again.` (danger, confirm label `Sign out`). Then: stop sync; POST `/logout` unless the token is
  already known dead, waiting at most 5 s; wipe (storage key first, then session record, view/draft
  breadcrumbs, crypto databases); status `Signed out`; login view. If any database could not be
  deleted a non-dismissable banner stays for the rest of the run: `Some encryption data could not be
  deleted from this browser. Close other tabs of this app and reload.`
- **MATRIX-17 — Deferred DM.** `openDm` while signed out stores the MXID; after the next successful
  login it opens/creates that DM (MatrixUI.ts:390-400,1249-1253).

### Boot

- **MATRIX-18 — Single writer per crypto store.** Before anything else an exclusive, non-waiting
  lock named after the crypto DB prefix is requested; if held elsewhere the boot is refused
  (`locked-out`) with `Matrix is already open in another tab of this app. Close the other tab and
  reload this one.` shown in the login view's error area (client.ts:50-98). If the platform has no
  lock primitive, boot continues with warning `Can't detect other tabs on this browser — keep Matrix
  open in only one tab.` (client.ts:51-56).
- **MATRIX-19 — Pending wipe and "Start fresh".** At boot every database name recorded as
  "wipe pending" is deleted again; if one belonging to this namespace still cannot be deleted, boot
  is refused (`wipe-pending`) with `Sign-out did not finish on this browser. Reload with other tabs of
  this app closed.` plus a `Start fresh` button and hint `Start fresh — this device gets new
  encryption keys. Old messages need your recovery key or an exported key file.`; Start fresh bumps
  the namespace generation and reboots (client.ts:105-121, storage.ts:113-125, MatrixUI.ts:675-689).
- **MATRIX-20 — Crypto store open.** Open the persistent crypto store with the per-namespace 32-byte
  storage key; on failure fall back to an in-memory store with warning `Encryption keys can't be
  saved on this device — you'll be asked to unlock again after a reload.` (appended after the lock
  warning with a space if both); if both fail, boot state `failed`, message
  `Encryption unavailable — <reason>` shown in the login view (client.ts:136-175). Never "no crypto".
- **MATRIX-21 — Sync.** Initial sync with timeline limit 20, lazy-loaded members, thread support,
  long-poll 30 s, pending events kept out of the timeline (client.ts:193-199). Sync state is held in
  memory only, so **every launch performs a full initial sync** (client.ts:130).
- **MATRIX-22 — Connection strip** (MatrixUI.ts:883-1023, store.ts:382-406,697-722). Dot + label +
  `Retry now` link + own avatar (click = change picture, MATRIX-78) + own MXID + 🔐 + 🔔 + ⎋. Labels:
  `Connecting…`, `Syncing…`, `Connected`, `Reconnecting…`, `Offline`, `Signed out`; during boot the
  label is the boot phase (`Starting encryption…`). Dot class: connected=live (green), offline=off,
  syncing/reconnecting/connecting=warn. `Retry now` (shown when reconnecting/offline) retries the sync
  immediately; the OS going online also retries; OS offline sets `Offline`. The crypto warning
  (MATRIX-20) is shown as a banner under the strip. 🔐 carries an attention marker whenever crypto
  state ≠ `ready`.

### Encryption

- **MATRIX-23 — Crypto state** (crypto.ts:311-389). One of `unavailable`, `memory-only`, `unknown`,
  `never-set-up`, `locked`, `unlocking`, `wrong-key`, `ready`; derivation in §4.4.
- **MATRIX-24 — Unlock with recovery key or phrase** (crypto.ts:452-533, EncryptionUI.ts:661-690).
  Input is tried as a recovery key (base58, spaces ignored); if that fails and the key has passphrase
  info, as a passphrase (PBKDF2-SHA-512 with the 4S key's salt/iterations); if it fails and there is
  no passphrase info → `This account uses a recovery key, not a phrase.`. Checked against the 4S key
  description; wrong → state `wrong-key`, text `That recovery key or phrase didn't work.`; right →
  `ready`, then best-effort: bootstrap cross-signing (no reset), load backup key from 4S, enable
  backup. Input is cleared before the check. Button reads `Checking…` while busy.
  An empty input does nothing. When no 4S key description can be found, the derivation fails, or
  the check itself throws, the result is `error` and the line reads `Couldn't check that key — try
  again.` (EncryptionUI.ts:672-686; an exception escaping `unlock()` instead goes through MATRIX-13).
  Focus returns to the input after every attempt. The input is a password-type field submitted by
  Enter; a `Cancel` button resolves a pending secret request with "no key", clears the input and the
  local error and leaves the crypto state as it was (EncryptionUI.ts:703-708). The unlock panel is
  shown for states `locked`, `wrong-key` and `unlocking`; `ready` shows `Recovery is set up and this
  device is unlocked.`.
- **MATRIX-25 — Secret-storage request broker** (crypto.ts:216-247). When the crypto layer needs the
  4S key and it is not cached, state → `locked`, the panel jumps to the encryption view with the
  unlock field focused, label `Recovery key or phrase` (or `Recovery key` when no key offers a
  passphrase). The request waits up to 5 min, then resolves "no key". Cancel resolves "no key". At
  most one request outstanding; a new one cancels the old.
- **MATRIX-26 — Set up recovery** (crypto.ts:541-624, EncryptionUI.ts:628-659). Shown when
  `never-set-up`: text `Your account has no encryption recovery. Without it, signing in on a new
  device can't read your encrypted history.` + `Set up recovery`. Bootstraps cross-signing; if the
  homeserver demands user-interactive auth and offers a single-stage `m.login.password` flow, prompts
  `Confirm your password to set up recovery.` (cancel → thrown `Cancelled.`; no such flow → thrown
  `Your homeserver needs a sign-in method this client doesn't support.`; both are status-0 errors and
  are therefore **displayed** under the button as ``Could not reach `<server name>`. Check the
  address — the homeserver may also be refusing requests from this app (CORS).`` — MATRIX-13/101,
  crypto.ts:561-571, EncryptionUI.ts:646-647; the same holds for `Not signed in.`, `Encryption is not
  available in this browser session.` and any plain SDK/WASM error); then creates 4S with a newly
  generated recovery key and creates a new key backup **only if the account has none**. The key is
  revealed once (`Recovery key`, read-only field, `Copy`, warning `Save this now. It is the only way
  back into your encrypted history.`, button `I've saved it` which clears it). If 4S already existed,
  toast `Recovery is already set up on this account — unlock it below.` and focus the unlock field.
  UIA details (crypto.ts:549-581): the device-signing upload is first tried with no auth; on an SDK
  `MatrixError` whose `data.flows` contains a flow whose stages are exactly `["m.login.password"]`
  the password prompt is shown and the upload repeated with
  `{"type":"m.login.password","identifier":{"type":"m.id.user","user":"<own MXID>"},"password":"<as
  typed>","session":"<data.session or ''>"}`; any other error is rethrown. The generated key is
  random (no passphrase). The `Set up recovery` button is disabled while running; errors are shown
  under it with MATRIX-13 wording (host per MATRIX-13's encryption-view rule). `I've saved it` also
  repaints the strip (🔐 marker). While the key is revealed, the never-set-up and ready panels and the
  KEY BACKUP group are hidden. The copy button toasts `Copied.` / `Could not copy — select and copy
  manually.`.
- **MATRIX-27 — Key backup** (crypto.ts:264-309,626-645, EncryptionUI.ts:476-509,710-747). At boot the
  backup engine is re-armed from the stored backup key (best effort). In the encryption view (state
  `ready` only): chip `Backup v<version> — active` / `Backup active` / `Not connected`;
  `Connect backup` (busy `Connecting…`) and `Restore from backup` (enabled only when active; busy
  `Restoring…` / `Restoring… <pct>%`; result `Restored <imported> of <total> keys.`). Errors from
  connect/restore are toasts (MATRIX-13). The backup status is fetched once per crypto instance and
  again after `Connect backup`; a failed status read shows `Not connected`. The KEY BACKUP group is
  hidden while a freshly generated recovery key is being revealed (MATRIX-26).
  **Progress percentage** (crypto.ts:146-155, shared with MATRIX-29): the SDK's `Fetch` stage is
  indeterminate (no number); the `LoadKeys` stage gives `(successes + failures) / total × 100`
  (indeterminate when `total` is 0). The TypeScript prints that number **unrounded** with JS
  `Number→String` (e.g. `Restoring… 33.33333333333333%`); see §8.4 for whether to reproduce.
- **MATRIX-28 — Room-key export** (EncryptionUI.ts:837-888, keyfile.ts). Passphrase + confirm;
  errors `Enter a passphrase.`, `Passphrase must be at least 8 characters.` (UTF-16 length),
  `Passphrases don't match.`. Exports all room keys as JSON, encrypts to the Element file format
  (§3.6.1, 500 000 PBKDF2 rounds), saves as
  `pixel-agents-matrix-keys-<localpart>-<YYYY-MM-DD>.txt` (localpart lower-cased, chars outside
  `[a-z0-9._-]` removed, `user` if empty; date = UTC ISO date). Button `Encrypting…` while busy;
  toast `Exported room keys.`. Validation order (EncryptionUI.ts:837-856): either field empty →
  `Enter a passphrase.`; then length; then mismatch. A **validation** failure returns early and
  leaves both fields as typed; once the export is attempted both fields are cleared whether it
  succeeds or fails. No upper length bound on the export passphrase. Export/encrypt errors go
  through `describeError` (MATRIX-101), i.e. they read as the CORS sentence. The file is
  `text/plain`, saved via the download/save path (§7). Warning line:
  `Anyone with this file and its passphrase can read your encrypted messages.`
- **MATRIX-29 — Room-key import** (EncryptionUI.ts:749-835). `Choose file…` (`.txt,text/plain`),
  file > 32 MiB → `That file is too large to be a key export.`; shows `<name> (<kB with 1 decimal>
  kB)` in a read-only field (placeholder `(none selected)`), where kB = bytes / **1024** with
  `toFixed(1)` (EncryptionUI.ts:1016-1018); `Clear` (also clears the passphrase, error and result). `Import keys` with passphrase (max 256 chars): no file → `Choose a key file first.`;
  decrypt errors `That passphrase didn't open the file.` / `That doesn't look like an Element
  room-key export.` / `That file is damaged.`; JSON parse failure → `That file is damaged.`; empty
  array → `The file contained no keys.` (no import) — shown in the **result** line, not the error
  line (EncryptionUI.ts:809-813). Valid JSON that is not an array is handed to the crypto import
  unchanged. Any non-key-file error (from decrypting or from the import itself) goes through
  `describeError` (MATRIX-101). Progress `Importing…` / `Importing… <pct>%`.
  Result `Imported <n> keys.` or `Imported <i> of <t> keys — <f> could not be read.` or
  `Imported keys.` (no counts), each followed by ` Older messages should now be readable.`
  Passphrase field cleared after the decrypt attempt. Hint: `Use the file Element exports with
  Settings → Encryption → Export room keys.`
- **MATRIX-30 — Device panel (read-only)** (crypto.ts:391-450, EncryptionUI.ts:372-402,530-585).
  This device: device id, ed25519 fingerprint grouped in 4-char groups separated by spaces, chip
  `Verified ✓` / `Not verified` (verified = cross-signing verified), `This device belongs to
  <paUserId>.`, buttons `Verify this device` (only focuses the unlock field) and `Sign out`.
  `OTHER DEVICES (<n>)`: per device display name (or id), id, verified chip; `Loading devices…` until
  both own and other device queries settle; `This is the only device on your account.` when none.
  Refreshed whenever the crypto layer reports device-list changes.
- **MATRIX-31 — Incoming verification requests.** Never accepted. On arrival: toast and a persistent
  line `Another device asked to verify. This client can't do emoji verification yet — unlock with
  your recovery key instead.` (crypto.ts:278-284, EncryptionUI.ts:610-620).
- **MATRIX-32 — Undecryptable rows** (crypto.ts:100-139,675-686, timeline.ts:1012-1032). In-flight →
  `🔒 Decrypting…`. Failure → text by failure code (§3.7.3), row tooltip = the code, and for codes
  with an action a link `Unlock` or `Verify` that opens the encryption view and focuses unlock. No
  retry button. Also applies to content with `msgtype: "m.bad.encrypted"`.
- **MATRIX-33 — Late keys.** When a key arrives later (backup, import, forwarded), the event is
  re-decrypted and the row/list re-render with no user action (store.ts:612-630).
- **MATRIX-34 — Encryption indicators** (MatrixUI.ts:1484-1489,1944-2010). Encrypted rooms show 🔒
  (list row instead of the time; header). The lock is "warn" with title `End-to-end encrypted — this
  device can't read it yet` when crypto state is `locked` or `unavailable`, else `End-to-end
  encrypted`. Room notice priority: (1) one-shot `This room is now end-to-end encrypted.` when a room
  previously seen unencrypted in this run becomes encrypted; (2) `Unlock encryption to read older
  messages. Unlock` (link) when encrypted and state `locked` — the same sentence is also the
  timeline's top notice; (3) `Encryption isn't available in this browser session.` when encrypted
  and `unavailable`. When state is `unavailable` the whole composer (text, send, 📎, 😊, reply/edit
  bar) is hidden and `Encryption isn't available in this browser session — reload to try again.` is
  shown; reply/thread/edit menu entries are withheld; pasted/dropped files are refused with
  `Sending isn't available in this browser session.`.
- **MATRIX-35 — Outbound encryption policy.** Messages in encrypted rooms are encrypted automatically;
  room keys are shared with **all** devices of the recipients including unverified ones
  (`globalBlacklistUnverifiedDevices = false`, device-based strategy, no error on verified-user
  problems — client.ts:182, SDK:rust-crypto/rust-crypto.js:78,97, SDK:rust-crypto/RoomEncryptor.js:209-230).
  Attachments in encrypted rooms are encrypted client-side (MATRIX-73).

### Room list

- **MATRIX-36 — Which rooms.** All rooms the client knows with membership `join` or `invite`; left
  rooms are hidden (store.ts:1139-1157). No room-type filter: a joined space (`m.space`) appears as an
  ordinary group.
- **MATRIX-37 — People / Groups.** Two tabs `People (<n>)` and `Groups (<n>)` (default People, not
  persisted). A room is a DM when: its id appears in any list of the account's `m.direct` data, or
  our own member event has `is_direct: true`, or joined+invited member count ≤ 2 (store.ts:1037-1048).
  Invites are in neither tab (MATRIX-40).
- **MATRIX-38 — Sorting.** Rooms with `unread > 0` first; then newest `lastTs` first; (store order:
  rooms with `lastTs == 0` last, ties by room id ascending) (store.ts:1147-1155, MatrixUI.ts:1339-1346).
- **MATRIX-39 — Filter.** Placeholder `Filter rooms…`; case-insensitive substring of the room name;
  applies to both tabs and pinned invites (MatrixUI.ts:1331-1337).
- **MATRIX-40 — Invitations** (MatrixUI.ts:1370-1412,1437-1576). Pinned above the active tab under
  `Invitation` / `Invitations (<n>)`, then a `People`/`Groups` label before the tab's rows. Second line:
  DM invite → `<inviter> wants to chat with you` (or `Wants to chat with you` when no inviter name or
  it equals the room name); otherwise `Invited by <inviter>` / `You were invited`. Buttons `Accept`
  and `Decline` (disabled while busy). Accept joins, and if the invite was `is_direct` adds the room to
  `m.direct[inviter]`; if the room list is still on screen afterwards the room opens. Decline = leave.
  Errors shown under the row. Inviter = sender of our own `invite` member event; name = their member
  name in the stripped state, else the MXID.
  Invite rows are **not** clickable or focusable (only their buttons are), carry no unread badge,
  show the same right-side `🔒`/time slot as other rows, and their second line has the line itself
  as tooltip. When invites are pinned and the active tab has no (matching) rooms, nothing follows
  the invitations — no tab label and no empty-state notice (MatrixUI.ts:1394-1402). An accept that
  fails, or one finishing while another view is on top, re-renders the list instead of opening.
- **MATRIX-41 — Room row** (MatrixUI.ts:1453-1538). Avatar, name (tooltip), preview line, right-side
  `🔒` (encrypted) or relative time of `lastTs` (MATRIX-48), unread badge (count; `hl` style when
  `highlight > 0`; hidden at 0). Row has `unread`/`here` styles. Click/Enter/Space opens the room.
- **MATRIX-42 — Preview text** (store.ts:1019-1033,1050-1105). Newest event of the live timeline that
  is not cancelled, not an edit, and classifies as a message row; plus the newest thread reply
  (MATRIX-79) if it is newer, prefixed `🧵 `. Text: deleted → `(message deleted)`; encrypted/undecryptable
  → `🔒 Encrypted message`; `m.image` → `🖼 <body>` or `🖼 Picture`; `m.file`/`m.audio`/`m.video` →
  `📎 <body>` or `📎 File`; else body with every whitespace run collapsed to one space, trimmed,
  truncated to 80 UTF-16 units + `…`. For a reply, the body after fallback stripping (MATRIX-61).
  A message with no string `body` previews as `''`. The thread prefix is added even then (`🧵 `
  alone). The thread candidate is each known thread's newest non-cancelled, non-reaction, non-edit
  event other than the root, **including our own pending echoes**, and it replaces the main
  preview only when its timestamp is strictly newer (store.ts:1076-1100, 1777-1790). This same
  `previewText` function also produces reply-quote text (MATRIX-61) and thread-summary/threads-list
  text (MATRIX-79, MATRIX-82).
- **MATRIX-43 — Names.** Room name and member display names follow matrix-js-sdk's algorithms exactly
  (§3.8), because they are visible everywhere (list, header, typing strip, notifications, tooltips).
- **MATRIX-44 — Avatars** (matrixSkin.ts:15-117, store.ts:1127-1137,1281-1299). Every avatar is an
  initials square with a coloured inset ring (tint from a hash of the seed — room id or MXID), with
  the picture layered on top when it loads (64×64 crop thumbnail). Initials: strip one leading
  `@`/`#`/`!`, trim, first `[A-Za-z0-9]` of each of the first two whitespace-separated words; if none,
  the first `[A-Za-z0-9]` anywhere; else `?`; max 2 chars, upper-cased. Tint: FNV-1a 32-bit over UTF-16
  code units (offset 0x811c9dc5, prime 0x01000193, `Math.imul`), index = hash mod 8 into
  `#c51a1b,#7c2634,#a86a2e,#5aa348,#4998c0,#e7da00,#37342f,#818586`. Room avatar = `m.room.avatar`, else
  for ≤2-member rooms the other member's avatar. Own avatar = last one set this run, else the SDK
  `User` object's `avatarUrl` (populated only from presence — **no** `GET /profile` request is made,
  and homeservers with presence off never fill it), else our member avatar in the first room (SDK
  room order) where we have one (store.ts:1281-1299).
- **MATRIX-45 — Unread counts** (store.ts:1085-1117,1682-1754,1850-1859). Per room
  `unread = mainTotal + threadsTotal`, `highlight = mainHighlight + threadsHighlight`, where thread
  totals = (room total incl. threads) − (main-timeline total). Counts come from sync
  (`unread_notifications`, `unread_thread_notifications`) and, for encrypted rooms, are recomputed
  client-side after decryption (SDK:client.js:6907). After a read receipt for the newest event is
  accepted (or was already sent), locally raised counts for that room/thread are forced to 0 if that
  event is still the newest.

### Room view

- **MATRIX-46 — Header** (MatrixUI.ts:1597-1660,1905-1951). `◀`, room avatar (button; opens the
  full-size room picture in the lightbox when the room has one, else disabled), thread tag `🧵`
  (thread only), name, 🔒, `🧵` threads button (title `Threads in this chat` / `Threads in this chat —
  <n> unread`, highlighted when any thread unread/highlight), `🖼` media, `👥 <joinedCount>` members,
  `ℹ️` info. Inside a thread: avatar, 🖼, 👥, ℹ️, 🧵 and the rail are hidden; title tooltip
  `Thread in <room>`.
- **MATRIX-47 — Rail** (MatrixUI.ts:2050-2170). Left column of avatar squares: joined rooms (any
  kind) by `lastTs` desc, max 100; the open room always included (replacing the 100th). Pending
  invites collapse into one top square `✉️` with count (`9+` above 9) and title `<n> invitation(s) —
  show` → back to the room list. Hidden when < 2 squares and no invites. Unread rooms get a dot
  (`hl` when highlight); tooltip `<name> — <n> unread`. The open room is marked and scrolled into
  view minimally. Clicking the open room's square does nothing; another square opens that room
  (MATRIX-94 `openRoomView`, which also leaves any open thread). Rail order ties keep store order.
- **MATRIX-48 — Timeline layout** (timeline.ts:84-130,1405-1451,1621-1641). Only message and
  encrypted rows are drawn. A day separator before the first row of each local calendar day:
  `Today`, `Yesterday`, `<d> <Mon>`. Rows are grouped under a header (avatar, display name, relative
  time; tooltip = full local date-time) while the sender is unchanged and each row is within 5 min of
  the previous row in the group. Relative time: `now` (<60 s), `<m>m` (<1 h), `<h>h` (<24 h),
  `<Ddd> HH:MM` (<7 d, local), else `<d> <Mon>`. Group times refresh every 60 s while the window is
  docked, the app visible and a room open (MatrixUI.ts:327-333,2650-2660). Precisely: the 60 s
  interval is (re)started by **every** room open (MatrixUI.ts:713) regardless of docked/visible
  state, and stopped by a visibility change to hidden, `setDocked(false)` or leaving the room; it is
  restarted on visibility/dock changes only while a room is open. (A native port should simply not
  tick while the window is hidden — see MATRIX-99.) Weekday and month names are the fixed English
  abbreviations `Sun…Sat` / `Jan…Dec`, not locale-dependent; hours/minutes zero-padded 24 h.
- **MATRIX-49 — Row kinds** (timeline.ts:334-349,984-1079). In order of precedence: deleted →
  `(message deleted)`; decrypting / undecryptable (MATRIX-32); `m.notice` styled notice; `m.emote`
  prefixed `* `; `m.image` with an address → picture (MATRIX-75); `m.file`/`m.audio`/`m.video` with an
  address → file chip (MATRIX-76/77); attachment msgtype without `url`/`file` → `📎 <body> (this
  attachment has no address)`; formatted body (MATRIX-68) else linkified plain body (MATRIX-69).
  Unknown msgtypes render their `body`. Edited → `(edited)` appended (not on pictures). Pending echo
  dimmed; failed echo shows `Failed — Retry` (MATRIX-55). Each row has a `⋯` button when any action
  applies (MATRIX-66), a reply quote (MATRIX-61), reaction chips (MATRIX-63), a thread summary
  (MATRIX-79) and a status gutter (MATRIX-52).
- **MATRIX-50 — Scrolling** (timeline.ts:1288-1484). "At bottom" = within 24 px. Rendering keeps the
  reader pinned when at bottom, otherwise keeps the topmost visible row at the same offset. At most 400
  rows exist; above that the window slides: pinned → newest 400; reading history → 200 rows above the
  anchor row. Sending (text or attachment) pins to bottom even when reading history; scrolling away
  cancels an unfulfilled pin. Opening a room/thread always lands at the newest message. Pictures that
  finish loading and composer growth keep a pinned reader pinned.
- **MATRIX-51 — Back-pagination** (store.ts:1567-1638, timeline.ts:1233-1264,1523-1527,1587-1619). 80
  events per page. Opening a room with ≤1 loaded event and a back token loads one page. Top element:
  `Load earlier messages` (click), `Loading…`, `Beginning of the room.` / `Start of this thread.` at
  start, or `Could not load messages. <error> Retry`. Automatic loading when the top element comes
  within 300 px of view, re-checked after every render; never automatic after an error. Empty room:
  `No messages yet — say hello.`; empty thread: `Loading this thread…`.
- **MATRIX-52 — Status gutter** (timeline.ts:808-863,1390-1449). Our newest confirmed, non-deleted
  own row shows `✓` (title `Sent`). Rows that other members' read receipts point at show up to 3
  reader avatars, then `+<n>` (tooltip lists the rest one per line); title `Read by <names>`. Readers
  replace the check. Our own receipt never shown. Order of readers: by user id (localeCompare).
  Only **currently joined** members' receipts are considered (`room.getJoinedMembers()`; for a
  thread, the thread's own receipts of joined members — store.ts:1231-1255,1977-2000); names are
  their disambiguated member names. Each reader avatar's tooltip is its name. A receipt pointing at
  an event that is not a drawn row is simply not shown.
- **MATRIX-53 — Sending read receipts** (store.ts:1640-1754, MatrixUI.ts:2029-2034). After every room
  view render, if the app is visible and the timeline is at bottom, a receipt is scheduled for the
  newest event of the main timeline (or of the open thread: newest thread reply or the root),
  debounced 1 s per room/thread. The receipt (`m.read`, with `thread_id` `main` or the root id) is
  skipped if the same event was already acknowledged; on success it is remembered. For the main
  timeline the fully-read marker is also moved. Failures are silent and retried on the next render.
  **Which event**: for the main timeline it is the last event of the live timeline **of any type**
  (state events, reactions, edits and redactions included — not the newest drawn row); for a thread
  it is the newest thread event that is the root or carries an `m.thread` relation
  (store.ts:1669-1680). The `read_markers` POST is fired **in parallel with** the receipt POST
  whenever a receipt is POSTed for the main timeline — not after its success — and its own failure is
  ignored and not retried (store.ts:1736-1752). Gate on the panel side: `!document.hidden` and
  timeline at bottom; app focus and docked state are **not** checked.
  Quirk: with the window closed but a room still open, arriving messages in that room are marked
  read if the app is visible (§6.4).
- **MATRIX-54 — Typing** (store.ts:1257-1264,1589-1619, MatrixUI.ts:2041-2048). Incoming: strip under
  the timeline: `<A> is typing…`, `<A> and <B> are typing…`, `<n> people are typing…` (others only;
  room-wide even inside a thread). Outgoing (when the device setting allows): every input event with
  non-empty text → `typing:true, timeout 10000`, at most once per 6 s per room; empty text, send,
  edit save, closing the room or switching rooms → `typing:false` if one is standing. Errors ignored.
  "Non-empty" is the **untrimmed** textarea length (a lone space advertises typing). Typing names are
  every room member (any membership) with the typing flag except self, in the SDK's member order,
  using disambiguated member names (store.ts:1257-1264). Turning the device setting off does not
  withdraw an advertisement already standing; it only stops new ones. Opening a different room sends
  `typing:false` for the old one before switching.
- **MATRIX-55 — Local echo and retry.** Sent messages appear immediately as pending; failure leaves a
  failed row with `Failed — Retry` (click/Enter/Space resends the same transaction). A pending echo
  is the same row as the confirmed event (row identity keyed by transaction id then event id,
  timeline.ts:1643-1677). Thread replies' echoes appear only in the thread.
- **MATRIX-56 — Composer** (MatrixUI.ts:1716-1868,2172-2272). Textarea auto-growing 1–5 rows; Enter
  sends, Shift+Enter newline, Escape cancels reply/edit then blurs. Body is trimmed; empty → nothing
  (in edit mode toast `An edited message cannot be empty — delete it instead.`). Draft per room or per
  thread saved on every input in session storage and restored when the room/thread is opened; cleared
  on send. Buttons stacked: `😊`, `📎`, `➤` (`✓` / title `Save the edit` in edit mode).
  While editing, the draft is **not** saved (the edit text never reaches storage); saving or
  cancelling the edit puts the stashed draft back (cancel also re-saves it). On save the composer is
  reset to the stashed draft *before* the edit is sent, so a failed edit loses the edited text and
  only shows the toast. A reply is cleared before sending. Sending pins the timeline to the bottom;
  saving an edit does not. The context bar (`↩ Replying to <name>` + whitespace-collapsed body, not
  truncated; or `✎ Editing your message` / `Enter saves · Esc cancels`) has a `✕` (title `Cancel`)
  that cancels it. Starting a reply while editing cancels the edit first; starting an edit drops a
  reply and keeps an existing stash. Keyboard details and quirks: MATRIX-100.
- **MATRIX-57 — Markdown** (markdown.ts). Composer text → `formatted_body` subset (§3.5.2) only when
  markup or a mention is present; `body` is always the literal text.
- **MATRIX-58 — Mention autocomplete** (mentions.ts:36-103, MatrixUI.ts:2471-2513, mentionList.ts).
  When the caret (no selection, composer focused) is inside an `@query` (§3.5.3) a list of up to 8
  joined members (excluding self) opens above the composer, ranked; ↑/↓ move, Enter/Tab pick, Escape
  closes, mouse picks without blurring. Picking replaces `@query` with `@<display name> `. The first
  time per room the full member list is requested. List refreshes on keystrokes, caret moves, member
  and timeline updates, and closes on blur.
  Details (mentionList.ts, MatrixUI.ts:1730-1745,1858-1862): ↑/↓ **wrap** around; a refresh keeps
  the highlighted entry by user id (else the first); hovering a row highlights it; picking uses
  `mousedown` with default prevented so the textarea keeps focus. Caret-move refresh happens on
  click and on key-up of ←/→/Home/End only. Keys are only intercepted while the list is open and the
  keyboard is **not composing** (IME); Enter/Tab with Shift fall through to the composer. Enter/Tab
  with no active entry fall through too. Rows: avatar, name, MXID. The list is hidden when the
  composer is hidden (crypto `unavailable`) and whenever a draft is (re)loaded.
- **MATRIX-59 — Mentions on send** (mentions.ts:141-166, markdown.ts, store.ts:2016-2036,2069-2094).
  `@<display name>` or a bare MXID of a joined member (outside code) is a mention: linked in HTML to
  `https://matrix.to/#/<mxid>` and listed in `m.mentions.user_ids` (plus the sender of the replied-to
  message if not self). Edits list only newly-added user ids at the top level.
- **MATRIX-60 — User card** (MatrixUI.ts:2342-2403, timeline.ts:1182-1191,1224-1229). Clicking a
  matrix.to **user** link (in any message) opens a card: avatar, name, MXID, `💬 Message` (not for
  self; opens/creates the DM), `@ Mention` (only when composer usable; inserts `@<name> ` or the MXID
  when the name equals the MXID, preceded by a space if needed), `⧉ Copy user ID` (toast
  `Copied to clipboard.`). Middle-click on such links is suppressed. Other links open externally.
  The card is an anchored popover with the same dismissal/keyboard rules as the message menu
  (MATRIX-66) and replaces an open menu; clicking the same link again closes it. The name is the
  member display name in the open room (MXID if unknown). "Composer usable" = crypto state not
  `unavailable` and the composer visible. `Message` goes through `openDm` (MATRIX-01: ignored unless
  the id matches the MXID pattern). Copy failure toasts the clipboard error text (MATRIX-65) or
  `Couldn't copy.`.
- **MATRIX-61 — Replies** (store.ts:239-267,1533-1551,2001-2049, timeline.ts:867-880). Menu `↩ Reply`
  sets a bar `Replying to <name>` + one-line body; sent with `m.in_reply_to` only (no fallback
  body/HTML). Incoming replies: a leading `>`-quoted fallback block (and following blank lines) is
  stripped from `body` unless nothing would remain; `<mx-reply>` is dropped from HTML. Quote above the
  row: sender name + preview text; when the target is not loaded: `Quoted message` / `not loaded —
  scroll up to find it`. Clicking scrolls the target into view (centred) and flashes it, else toast
  `That message isn't loaded — load earlier messages to reach it.` Relation read from the wire
  (cleartext) `m.relates_to` first, then from decrypted content.
  The quote's text is `previewText` of the target (MATRIX-42: 80-unit truncation, `🖼`/`📎`
  prefixes, `(message deleted)`, `🔒 Encrypted message`); the name is the target sender's member
  name, else MXID. "Not loaded" means `room.findEventById` finds nothing (any loaded timeline of the
  room). Quote tooltip: `In reply to <name>: <text>` (`: <text>` omitted when empty), or
  `That message isn't loaded yet` when missing. A deleted row draws no quote. The flash is a 1.1 s
  background fade (`rgba(231,218,0,.22)` → transparent) that restarts on every click; the scroll
  centres the row in the timeline's own scroller only. The reply bar's body is the source row's
  displayed (fallback-stripped) body.
- **MATRIX-62 — Edits** (store.ts:186-189,1446-1463,2051-2103, MatrixUI.ts:2580-2606). Offered only on
  own, confirmed, readable `m.text`/`m.emote`/`m.notice` rows. The composer takes the current body
  (caret at end), the current draft is stashed and restored on cancel or save; bar `✎ Editing your
  message` / `Enter saves · Esc cancels`. Edit events are never rows; the original row shows the
  newest valid replacement and `(edited)`. Errors → toast through `describeError` (MATRIX-101): a
  target that is no longer loaded is thrown as `That message is no longer loaded.` (status 0) and is
  therefore **shown as the `Could not reach …` sentence**; an `M_FORBIDDEN` reads `Wrong user name
  or password.`.
- **MATRIX-63 — Reactions** (store.ts:1466-1531,2105-2133, timeline.ts:917-980, messageMenu.ts:21-24).
  Quick set `👍 👎 😄 🎉 😕 ❤️ 🚀 👀` plus `＋` (emoji picker). Chips under a row: key (first 8 code points
  + `…`), count; `mine` style; `pending` style while my reaction is unconfirmed; tooltip `<names>
  reacted with <key>`. Clicking a chip/entry toggles: send an annotation if not mine, redact mine if
  confirmed, do nothing if mine is still pending. Aggregated only from reactions in the loaded window
  (MATRIX-63 rules in §3.4.6). Errors → toast.
- **MATRIX-64 — Delete** (MatrixUI.ts:2629-2648). `🗑 Delete` when redaction is permitted (own message
  or sufficient power level, not pending): confirm `Delete this message for everyone?` (danger,
  `Delete`); cancels a reply/edit pointing at it; redacts; row immediately reads `(message deleted)`.
- **MATRIX-65 — Copy** (clipboard.ts, MatrixUI.ts:2525-2553). `⧉ Copy text` copies plain `body`
  (toast `Copied to clipboard.`); `⧉ Copy image` puts the picture on the clipboard as PNG (re-encoded
  if needed; toast `Picture copied to clipboard.`). Code blocks in formatted messages have a hover
  `⧉` copy button (copies the block text minus one trailing newline; shows `✓`/`✕` for 1.5 s).
  Failure wording (clipboard.ts:12-78), shown as the toast (copy text/image) or, for the code button,
  as nothing but the `✕` (tooltip `Couldn't copy`): no clipboard API → `This browser doesn't offer
  clipboard access here.`; write refused → `Couldn't copy — the browser refused clipboard access.`;
  no image clipboard → `This browser can't copy pictures to the clipboard.`; image write refused →
  `Couldn't copy the picture — the browser refused clipboard access.`; undecodable →
  `Couldn't decode this picture to copy it.`; re-encode failure → `Couldn't re-encode this picture
  to copy it.`; anything else `Couldn't copy.` / `Couldn't copy the picture.`. The image is the
  downloaded (decrypted) picture of MATRIX-74, re-encoded to PNG unless its blob type already is
  `image/png` (first frame for GIF). Both copy actions refocus the composer afterwards. A native port
  keeps the texts for the failure kinds that can occur on its platform.
- **MATRIX-66 — Message menu** (timeline.ts:233-265, messageMenu.ts, MatrixUI.ts:2278-2340). Entries
  (in order): reaction row, `⧉ Copy text`, `⧉ Copy image`, `↩ Reply`, `🧵 Reply in thread`, `✎ Edit`,
  `🗑 Delete`. Availability in §3.9. Opening the same row's `⋯` again closes it; arrow keys/Home/End
  move; Escape/Tab/outside press close; follows its row when the timeline scrolls; closes when the row
  leaves the panel.
- **MATRIX-67 — Emoji picker** (emojiPicker.ts, emojiData.ts). Used for composer insertion and
  "react with any". Search field (`Search — or paste any emoji`, max 64) over a curated set of 9
  categories (`Smileys`, `Gestures & people`, `Hearts`, `Animals & nature`, `Food & drink`,
  `Activities`, `Travel & places`, `Objects`, `Symbols`; exactly **422** entries, each
  `[emoji, keywords]`, to be copied verbatim and in order from emojiData.ts:17-485 — order is
  observable in the grid and in search results) plus a
  `Recent` row (max 16, most recent first, shared across rooms). Search = lower-cased trimmed query is
  a substring of the keywords, or equals the emoji. No hits: `Press Enter to use “<q>”` when the query
  looks like an emoji (≤ 8 code points and no ASCII letter/digit) else `No matches — paste any emoji
  instead`. Enter picks the first hit (only with a query) or the pasted emoji. 8-column grid with
  arrow-key navigation.
  Exact behaviour (emojiPicker.ts:33-256): with an empty query the sections are `Recent` (only if
  non-empty) then the nine categories; with a query a single section headed `Results` lists the hits
  in category/entry order. The keyword test uses the lower-cased trimmed query; the emoji test
  compares against the trimmed but **not** lower-cased query. Each cell's tooltip is its keyword
  string (empty for recents), its accessible name the keywords or the emoji. `looksLikeEmoji(q)` =
  non-empty, ≤ 8 code points, no `[a-z0-9]` (case-insensitive). Enter with a query and hits picks the
  first hit; Enter with an empty query does nothing. Keys: ↓ in the search field focuses the first
  cell; in the grid → / ← step ±1, ↓ +8 clamped to the last cell, ↑ −8 and above the first row
  returns to the search field; Escape closes (consumed). A press outside the popover and its anchor
  closes it; focus returns to the anchor unless an emoji was picked. Picking saves the emoji to the
  front of `Recent` (deduped, cap 16, entries > 16 UTF-16 units or non-strings dropped on read)
  **before** the pick is acted on. Placement: above the anchor (gap 4 px) when there is room ≥ 6 px
  from the panel top or no room below, else below; right-aligned to the anchor, clamped 6 px inside
  the panel; re-placed on panel scroll and window resize, and closed when the anchor scrolls out of
  the panel. The composer's `😊` toggles it (second press closes); a pick inserts the emoji at the
  caret (replacing a selection) and saves the draft.
- **MATRIX-68 — Formatted body rendering** (richHtml.ts). `org.matrix.custom.html` bodies are parsed
  inert and rebuilt from an allow-list (§3.5.4); unknown tags unwrapped; dangerous tags dropped whole;
  `<img>` → `[alt]`/`[image]`; limits 4000 nodes / depth 32 with
  `(message shortened — it was too large to display in full)`; falls back to the plain body when
  nothing renders. Every attribute other than the three listed in §3.5.4 is dropped, which makes
  several Element features render differently — see MATRIX-103.
- **MATRIX-69 — Plain-text linkify and links** (timeline.ts:44-63,365-393). `https?://[^\s<]+` becomes a
  link, minus trailing `[.,!?;:]+`. All links open in the system browser; a matrix.to user link opens
  the user card instead (MATRIX-60).

### Attachments and media

- **MATRIX-70 — Attachment intake** (MatrixUI.ts:1769-1890,2662-2753,4060-4246). Sources: `📎`
  (any file, single), paste into the composer, drop anywhere on the room view. Only the first file is
  used. Refusals before the dialog: crypto unavailable; `Still sending the last file…`; size > 50 MiB
  → `That file is too big (limit 50 MB).`. Confirm dialog: title `Send this picture?`/`Send this
  file?`, preview (picture types PNG/JPEG/GIF by declared type) or 📎, name, `<size> · <SUBTYPE>`
  (`0 B` for empty), `To <room>`, `🔒 Encrypted before it leaves this device` / `Sent unencrypted`,
  and when several were picked `Only this one of <n> files will be sent — one at a time for now.`;
  `Cancel`/`Send` (Send focused; Esc/backdrop cancel). Status line `Sending <name>…` then
  `Sending <name>… <pct>%`; errors shown there. The upload goes to the room/thread that was open when
  the file was picked. Nameless clipboard files are named `pasted.png|jpg|gif` (by declared type) or
  `pasted-file`.
  Precise wording and order (MatrixUI.ts:2671-2753,4130-4246): the crypto refusal reads `Sending
  isn't available in this browser session.`; all three refusals go to the status line under the
  composer with error style. The dialog's `<size>` is `fmtBytes` (MATRIX-76) or `0 B`; `<SUBTYPE>` is
  taken from the **raw OS type** with `^[\w.+-]+\/([\w.+-]{1,24})$`, upper-cased, and — unlike the
  file chip — `OCTET-STREAM` is not suppressed; the name shown is the raw file name (tooltip too);
  the preview is a local image for declared `image/png|jpeg|gif` (its object URL revoked on close).
  The header `✕` has tooltip `Cancel (Esc)`. Status lines use the **raw** (unsanitised) file name;
  the percentage is `round(loaded / total × 100)` (0 when total is unknown) and is only painted while
  the same room/thread is still open; the status hides on success. Upload/send errors show
  `err.message` (§4.11), else `Couldn't send that file.`. While uploading, `📎` is disabled; the
  upload is not cancellable. Pasting files into the composer prevents the text paste; files are
  taken from `clipboardData.files`, else from file-kind items. Dragging files over the room view
  marks it as a drop target (`mx-dropping`) until the drag leaves the view or drops.
- **MATRIX-71 — Picture upload** (media.ts:541-597,636-654). If the bytes sniff as PNG/JPEG/GIF with
  readable dimensions it is sent as `m.image` (cap 16 MiB: `That picture is too big (limit 16 MB).`),
  mimetype and `w`/`h` from the bytes, name = sanitised filename or `image.png|jpg|gif`.
- **MATRIX-72 — File upload** (media.ts:567-597,850-887). Anything else is `m.file` with name =
  sanitised basename (fallback `file`) and declared mimetype from the OS type, downgraded to
  `application/octet-stream` when malformed or markup/script (§3.4.8). Bytes are never inspected.
- **MATRIX-73 — Encrypted attachments** (media.ts:308-369). In encrypted rooms bytes are encrypted
  with AES-256-CTR before upload and sent as an `EncryptedFile` (§3.6.2); uploaded as
  `application/octet-stream` without filename. Downloads are SHA-256-verified before decryption.
- **MATRIX-74 — Media download & cache** (media.ts:466-777,805-842). Authenticated media first,
  legacy fallback; token in header only; size caps (pictures 16 MiB, clicked files/videos 250 MiB);
  blob type never from the server (allow-lists). One download per (kind, mxc), shared by concurrent
  callers, kept until sign-out. Our own upload is pre-seeded so it never downloads back.
- **MATRIX-75 — Picture rows and lightbox** (timeline.ts:575-700, MatrixUI.ts:4329-4395). Pictures
  download automatically (lazy decode), box reserves the aspect ratio from `info.w/h` with max width
  `min(18rem, <w>px)`, or an 8rem placeholder. Caption while loading `📎 <name>`; failure `📎 <name>
  — <error> (click to retry)`; a downloaded but undecodable picture → `this client can't display that
  picture format`. Click opens the lightbox: name, `Copy` (`✓ Copied` / `Couldn't copy` for 1.5 s),
  `Save` (save dialog, original name), `Close`; backdrop/Esc close.
- **MATRIX-76 — File rows** (timeline.ts:702-799,351-363). Chip `📎 <name>` + `<size> · <SUBTYPE> ·
  click to save` (size decimal units, subtype upper-cased if it matches `^[\w.+-]+\/([\w.+-]{1,24})$`
  and is not `octet-stream`). Nothing is downloaded until clicked; then `Downloading…`, then the save
  dialog; error `<error> — click to retry`.
  `fmtBytes(n)` exactly (timeline.ts:101-112): non-finite or ≤ 0 → `''` (segment omitted);
  n < 1000 → `<round(n)> B`; else v = n/1000 with unit `KB`, and while v ≥ 999.5 and a larger unit
  exists divide by 1000 and step to `MB`, `GB`; output `v.toFixed(1)` when v < 10 else `round(v)`,
  then a space and the unit (e.g. `999 B`, `1.0 KB`, `10 KB`, `1.0 MB`). Chip tooltip/accessible
  name `Save <name>` (`Play <name>` for video; just `<name>` while downloading).
- **MATRIX-77 — Video** (media.ts:94-102,448-458,496-508, MatrixUI.ts:4248-4327). Declared type
  `video/mp4`, `video/webm`, `video/ogg` → chip `▶ … · click to play`; click downloads and opens a
  player (autoplay, controls, `Save`, `Close`); undecodable → `This client can't decode that video —
  save it and open it in a player.`; closing stops playback.
- **MATRIX-78 — Profile picture** (store.ts:1301-1319, MatrixUI.ts:905-927,3984-3998). Click own
  avatar in the strip → file picker (PNG/JPEG/GIF) → upload unencrypted (picture rules) → set profile
  `avatar_url`; toast `Profile picture updated.` or the error.
  Unlike MATRIX-70 the bytes **must** sniff as PNG/JPEG/GIF (thrown: `That file is not a PNG, JPEG or
  GIF.`); > 16 MiB (thrown: `That picture is too big (limit 16 MB).`); no `content_uri` (thrown: `The
  homeserver did not return an address for that picture.`). The toast runs every one of these
  through `describeError` (MatrixUI.ts:3984-3998, MATRIX-101), so what the user **sees** is: all
  three of those, an upload network failure and `Not connected.` → ``Could not reach `<host>`. Check
  the address — the homeserver may also be refusing requests from this app (CORS).``; upload
  `M_FORBIDDEN` → `Wrong user name or password.`; upload `M_TOO_LARGE` → `The homeserver rejected
  that picture as too large.`; `M_LIMIT_EXCEEDED` → `Too many attempts — try again in a moment.`;
  any other homeserver error → its `error` text. The avatar button
  is disabled while an upload runs. The new mxc overrides the displayed own avatar for the rest of
  the run (no wait for `/sync`). The room header's avatar button opens the room picture (MATRIX-46)
  via an **original-size** download of the room's (or DM partner's) avatar mxc, accepted only if the
  bytes sniff as PNG/JPEG/GIF/WebP (else `Not a displayable picture.`), cap 16 MiB; failure → toast
  through `describeError` (MatrixUI.ts:3507-3518): not displayable, too large and unreachable →
  the `Could not reach …` sentence; 404 → `This picture is no longer on the server.`; 403 →
  `Wrong user name or password.`; other HTTP status → `Couldn't load this picture.`.

### Threads

- **MATRIX-79 — Thread summary on root** (store.ts:1758-1817, timeline.ts:518-543,882-915). A message
  that roots a thread shows a button: `🧵`, `Thread` (0 replies) / `1 reply` / `<n> replies`, and
  `<last sender>: <last preview>` when the last reply is loaded; styles unread/highlight/mine; title
  `Open thread — <n> unread` / `Open thread — you are in it` / `Open thread`. Not on deleted roots.
- **MATRIX-80 — Thread view** (MatrixUI.ts:742-791, store.ts:1372-1398,1899-1972). Same room view
  with the thread's rows (root first once paginated to the start), own draft slot, pagination, read
  receipts, pending echoes. `◀` returns to the room. Hopping thread→thread replaces the frame. A root
  no longer loaded → error `That message isn't loaded any more.`. `🧵 Reply in thread` on any readable
  main-timeline message creates/opens its thread.
- **MATRIX-81 — Sending in a thread.** Messages, attachments, reactions, edits and deletions made in
  the thread view carry the thread context (§3.4.2).
- **MATRIX-82 — Threads list** (MatrixUI.ts:2824-2937, store.ts:1819-1897). `🧵 Threads`; opening
  the list fetches the server's thread list (one page, via `createThreadsTimelineSets` +
  `fetchRoomThreads`) **unless the last successful fetch was for this same room** — the
  "already fetched" mark is a single slot, so visiting another room's threads list makes the next
  visit here fetch again; a failed fetch is retried on the next opening; the mark is cleared when the
  room is forgotten and on sign-out (store.ts:1870-1889). **That mark only gates the store's call,
  not the network:** `room.fetchRoomThreads()` returns at once once the SDK has set the room's
  `threadsReady` (after its first successful fetch, SDK:models/room.js:1818-1868), so a room's
  thread list is requested **at most once per run**; a revisit after another room's list only
  cycles the `Loading threads…` state (visible only while the list is empty) with no request.
  `fetchRoomThreads` is also a no-op when the client was not started with thread support. The
  requests themselves are in §3.3 (two in parallel when the server has list support). There is no "load more". The list itself is
  every thread the SDK knows for the room (fetched or seen in sync), so it can show rows while
  loading. Rows: `<root sender>: <root
  preview>` (or sender / `Thread`), `<n reply|replies> · <last sender>: <last preview>`, relative time,
  unread badge; unread first, then newest. Status texts: `Couldn't load older threads — <error>`,
  `Loading threads…`, `No threads here yet. Pick ⋯ on a message and "Reply in thread" to start one.`
  Status precedence: error (shown above any rows) → `Loading threads…` only while loading **and** the
  list is empty → the empty text → none. The count reads `1 reply` for one and `<n> replies` for
  every other n, **including `0 replies`** (the root summary says `Thread` instead). The `· <last
  sender>: <last preview>` part is omitted when no reply is loaded; the time is omitted when no reply
  is loaded (tooltip: full local date-time); the badge only when unread > 0 (`hl` when highlight).
  Row tooltip `You are in this thread` / `Open thread`. A row is a button opening the thread
  (MATRIX-80); the list is reachable only from a room (not from inside a thread).
- **MATRIX-83 — Thread receipts and unread.** Threads have their own receipts, counts, and read
  marking; reading the room does not clear threads and vice versa.

### Other views

- **MATRIX-84 — Members** (MatrixUI.ts:2759-2818,3130-3250, store.ts:2261-2300). Loads full member
  list (`Loading members…`; error + `Retry`). `MEMBERS (<n>)` (joined, avatar/name/MXID) and
  `INVITED (<n>)` (dimmed, `invited`), joined first then by display name. `INVITE` field
  (`@user:server`, validated, error `Enter an address like @user:server.`), `Invite` → refresh. `Leave
  room` → confirm `Leave <name>?` (`Leave`) → back to the room list; errors toast.
  The list is a **snapshot**: fetched (`loadMembersIfNeeded`, then joined + invited members) when
  the view opens, after a successful invite and on `Retry` — it does not follow later membership
  changes while open. It includes the own user. Sort: joined before invited, then display name by
  `localeCompare`. A cached list from an earlier opening is drawn immediately while a refresh runs
  (no `Loading members…` then). The invite input is trimmed and validated against
  `^@[^:\s]+:[^:\s]+$`; there is **no Enter-to-submit** (button only, disabled while inviting); the
  input clears on success; invite errors are shown under the field (MATRIX-13 wording — so the
  common "you lack the power level to invite" refusal, `M_FORBIDDEN`, reads `Wrong user name or
  password.`; the same holds for a refused leave, MATRIX-101). The leave
  confirm uses the room name at render time (else the id). Retry is a link (Enter/Space).
- **MATRIX-85 — Media overview** (MatrixUI.ts:3252-3503). Every picture and file in the loaded room
  window and loaded thread windows, deduped, newest first: `PICTURES (<n>)` grid (click = lightbox;
  failure retry), `FILES (<n>)` list (click = save/play). Empty `No pictures or files in the loaded
  messages yet.`. `Load older messages` (main timeline; hidden at start; `Loading…`). Footer: error,
  `That covers this whole conversation.` or `Showing what this session has loaded — older messages may
  hold more.`. Tooltips `<name> · <sender> · <relative time>`.
- **MATRIX-86 — Room info** (MatrixUI.ts:2939-3128, store.ts:1164-1205). Read-only:
  avatar, name, `Direct message` or `<n> member(s)[, <k> invited]`; `DESCRIPTION` (topic, or `No
  description — a direct message rarely has one.` / `No description set.`); `PRIVACY`: encryption fact
  and history-visibility fact with notes (exact texts §3.10).
  Header `◀` + `ℹ️ About this chat`; the section takes focus when opened. Member line exactly:
  `Direct message` when the room is a DM (MATRIX-37), else `1 member` / `<n> members` (joined
  count) followed by `, <k> invited` when k > 0. Repaints on every `rooms` signal while on top, so a
  topic or history-visibility change by someone else shows live. Topic text is shown verbatim
  (multi-line, plain text, no linkify), muted when absent.
- **MATRIX-87 — New chat (DM)** (MatrixUI.ts:3520-3670, store.ts:1339-1348,2335-2351,2394-2416).
  Search field `Search people or paste @user:server`, 300 ms debounce, user directory (limit 20),
  stale responses discarded. A valid MXID gets a `Start a chat with <mxid>` row; results show name,
  MXID, `Chat` (`Starting…`). Texts `Search by name or paste an @user:server address.`, `Searching…`,
  `No matches.`, error text. Choosing reuses an existing DM from `m.direct` (first listed room the
  client knows) else creates one (trusted private chat, invite) and records it in `m.direct`.
  The `m.direct` write after a successful `createRoom` (and after accepting a DM invite, MATRIX-40)
  is best effort: its failure is swallowed, the room still opens, and it is then a DM only by the
  member-count rule of MATRIX-37 (store.ts:2315,2346).
  The term is the trimmed input; an empty term clears results without a request. Directory rows
  skip the entry whose id equals the term (it already has the `Start a chat with` row); a result's
  name falls back to its id. Precedence of the status line: error → `Searching…` (only when no rows)
  → `No matches.` (no rows). Only one choice runs at a time (others ignored); a failure toasts
  (MATRIX-13). The input and results persist between openings of the view; no Enter handling. The
  view's `◀` returns to the room list.
- **MATRIX-88 — New group** (MatrixUI.ts:3676-3770, store.ts:2353-2369). Name (required: `Name is
  required.`), `Private`/`Public` (hint `Private rooms are invite-only. Public rooms can be found and
  joined by anyone.`), public-only `Address (optional)` alias localpart. `Create` → room opens.
  Name and alias are trimmed (an empty alias is omitted). An alias already in use comes back as
  `M_ROOM_IN_USE` and is shown as the server's `error` text; `M_FORBIDDEN` (e.g. room creation
  restricted) reads `Wrong user name or password.` (MATRIX-101). Opening the view clears the name, alias
  and error but **keeps** the last Private/Public choice (default Private; the alias row visible only
  for Public). No Enter-to-submit; `Create` is disabled while the request runs; server errors show
  under the form (MATRIX-13 wording).
- **MATRIX-89 — Join room** (MatrixUI.ts:3776-3820,3926-3952, store.ts:2371-2392). Field `#room:server
  (or !roomid:server via.example.org)`; Enter or `Join`; parsing in §3.4.10; errors `You are not
  invited to that room, and it is not public.` (M_FORBIDDEN), `No such room — a room id usually also
  needs the server to join through, e.g. !abc:example.org matrix.org.` (M_NOT_FOUND),
  else MATRIX-13. **Correction:** the bad-input case is thrown as `MatrixError(0, 'M_BAD_INPUT',
  'Enter an address like #room:server.')` and `joinErrText` maps only `M_FORBIDDEN` and
  `M_NOT_FOUND` itself, so input whose first token starts with neither `#` nor `!` is **displayed**
  as ``Could not reach `<host>`. Check the address — the homeserver may also be refusing requests
  from this app (CORS).`` (store.ts:2391, MatrixUI.ts:3944-3952, MATRIX-101). `M_LIMIT_EXCEEDED`
  reads `Too many attempts — try again in a moment.`.
  Hint under the field: `An address like #room:server is enough. A raw room id also needs the server
  to route through, separated by a space.`. An empty (trimmed) input does nothing; `Join` is disabled
  while joining; success clears the input and opens the room before its name may be known (the
  header shows the room id until the next `rooms` signal). The error line is cleared when the view
  is opened.

### Notifications and preferences

- **MATRIX-90 — Desktop notification pipeline** (store.ts:810-928, notify.ts). Only for live
  `m.room.message` events from others in joined rooms, after the first complete sync, not redacted,
  readable (ciphertext waits for decryption; permanent failures never notify), and only when the
  homeserver's push rules say `notify`. Then: notifications enabled; not when the window is open, the
  app focused and that room on screen; ordinary (non-highlight, non-DM) messages not while the window
  is open and the app focused; coalesced per room over 1.2 s; deduped by event id.
- **MATRIX-91 — Notification text** (notify.ts:113-137,291-315). Title = room name (sanitised, max
  64) or `Matrix`. Body rules in §3.11. Message text only when "Show the message text" is on.
- **MATRIX-92 — Invite notifications** (store.ts:896-928, notify.ts:217-243). One per new invite
  received after the first complete sync, unless the window is open and the app focused; not subject
  to push rules. DM: `<inviter> wants to chat with you` (or `Wants to chat with you`); else
  `<inviter> invited you` / `You were invited`. Title room name, else inviter, else `Matrix`.
  For an invite, "DM" is **only** our own invite member event's `is_direct: true` — not the
  MATRIX-37 rule (store.ts:921-926). Inviter and room name are each `clean(…, 64)` (§3.11) before
  use; `Wants to chat with you` is used when the cleaned inviter is empty or equals the cleaned room
  name. Notifications must be enabled; a new invite is not deduplicated beyond the per-sync queue
  (§4.7), so leaving and being re-invited announces again.
- **MATRIX-93 — Preferences view** (MatrixUI.ts:3822-3924, storage.ts:148-197). `🔔` toggles a view:
  `Notify me about new messages` (default on), `Show the message text` (default off, disabled when
  notifications off), `Let others see when I’m typing` (default on), each with an explanatory hint
  (§3.10). Device-scoped, survive sign-out. 🔔 dimmed when notifications are off (title
  `Desktop notifications — off`). In the browser build only the typing row exists; the native client
  is a desktop build and shows all three.

### Navigation and misc

- **MATRIX-94 — Navigation and restore** (MatrixUI.ts:563-603,691-868). Stack: `rooms` root; `room`
  (optionally with `threadId`) on top of it; `members`/`media`/`threads`/`info` on a room;
  `newdm`/`newgroup`/`join`/`encryption`/`notifications` directly on `rooms`. 🔐 and 🔔 toggle (second
  press returns to rooms). The top frame is persisted per app session and restored at startup (zone
  travel reloads the page): `room`(+thread), `members`, `media`, `threads`, `info`; anything else →
  rooms. Leaving a room saves its draft, closes the thread, withdraws typing, drops reply/edit and menus.
- **MATRIX-95 — Toasts.** One at a time, 4 s, click dismisses (MatrixUI.ts:4032-4052).
- **MATRIX-96 — Unsupported features, observable behaviour.** SSO-only homeserver → MATRIX-10 message.
  Space rooms → listed as groups, timeline usually empty (state events are not drawn). Stickers,
  polls, location and all non-`m.room.message` event types → not drawn at all. Incoming verification
  → MATRIX-31. `m.audio`/`m.video` → downloadable/playable file chips. Custom emotes → `[alt]`.
- **MATRIX-97 — Tooltips and accessible names.** Every control carries the tooltip and accessible
  name listed in §3.12; remote strings (names, previews, file names) reach them only as plain text.
  Remote text is laid out with per-string direction detection (`dir="auto"`: room names, message
  bodies, quote parts, thread lines, member/file names).
- **MATRIX-98 — Compact layout** (matrixSkin.ts:959-997, ui/dockWindow.ts:54-64,133-138). Below a
  window width of 23 rem the panel switches to a compact layout that changes **no** font, avatar or
  button size; it only: hides the own MXID in the connection strip (it stays on the avatar's
  tooltip), hides the room list's preview line except on invitation rows, tightens gutters/gaps of
  the strip, views, subhead, timeline, composer, typing strip and rail, lets pictures use 100 % of
  the column instead of `min(18rem, w)`, caps a list row's right-hand `small` at 28 % of the row, and
  tightens the message-menu reaction buttons so all nine fit on one line.
- **MATRIX-99 — Time-driven redraws (render-on-demand budget).** Besides network/sync events and
  input, the only things that change the panel over time are: the 60 s relative-time refresh
  (MATRIX-48), the 4 s toast, the 1.5 s copy feedback (MATRIX-65/75), the 1.1 s reply-jump flash
  (MATRIX-61), the 300 ms discovery/search debounces, the 1 s read-receipt debounce, the 1.2 s
  notification coalescing (no redraw) and a **1.4 s infinite opacity pulse** (0.55 ↔ 0.85, ease-in-out)
  on a picture or media-overview tile while it is downloading (matrixSkin.ts:573-575,644). Animated
  GIF/APNG pictures and a playing video animate by themselves. A native port must render these on
  demand and stop all of them (including the pulse and animated pictures) while the window is hidden
  or occluded; nothing else may tick.
- **MATRIX-100 — Composer keyboard rules and quirks** (MatrixUI.ts:342-347,1730-1760). Enter without
  Shift sends; the mention list (when open and not composing) gets ↑/↓/Enter/Tab/Escape first. The
  Enter-to-send path does **not** check IME composition (`isComposing`), so on platforms where the
  key that commits a composition arrives as Enter the message is sent with the uncommitted text —
  treat as a defect to fix, not reproduce (§8.4). Escape in the composer cancels a reply/edit if one
  is set, otherwise **blurs** the textarea; it is consumed, so it never navigates back. After that
  blur focus is on no element inside the panel, which contradicts the rule in MATRIX-06 (the next
  key reaches the game); §8.4. Every Escape keydown inside the panel is stopped from reaching the
  host.
- **MATRIX-101 — Error routing per surface** (MatrixUI.ts:1255,1550,1571,2260,2420,2646,3139,3230,
  3248,3516,3575,3665,3765,3944-3952,3993; EncryptionUI.ts:647,684,719,741,829,875,1045-1057;
  timeline.ts:646,756; store.ts:1633,1884). Two kinds of sink exist and which one a surface uses is
  part of the contract, because MATRIX-13 rewrites status-0 and `M_FORBIDDEN`/`M_LIMIT_EXCEEDED`
  errors:
  - **Through `describeError` (MATRIX-13 rewrite):** login error line (host from the raw field);
    invite Accept/Decline error under the row; edit-save, reaction-toggle, delete, leave-room,
    create-DM, profile-picture and room-picture toasts; members load error and invite error; DM
    directory search error; new-group error; join error (after its own `M_FORBIDDEN`/`M_NOT_FOUND`
    mapping); in the encryption view (host = MXID server name): set-up-recovery error, an exception
    escaping unlock, connect/restore-backup toasts, key-import errors other than the three key-file
    kinds, key-export errors.
  - **Raw `message` (no rewrite):** picture-row caption and file/video chip error (timeline),
    media-overview tile/file error, upload status line under the composer (§4.11, fallback
    `Couldn't send that file.`), clipboard toasts and the lightbox copy tooltip (MATRIX-65), the
    timeline's `Could not load messages. <error>` line, the threads list's `Couldn't load older
    threads — <error>`, the thread error `That message isn't loaded any more.`, unlock's own
    `Couldn't check that key — try again.` / `This account uses a recovery key, not a phrase.`.
  Consequence to reproduce (or deliberately fix, §8.4): a locally worded status-0 error in the
  first group never reaches the screen with its own words. A native port should model errors as
  `{status, errcode, message}` with the same "status 0 = network" rule so both groups behave
  identically.
- **MATRIX-102 — Server feature discovery.** Before the first `/sync` the client asks
  `/_matrix/client/versions` (§3.3) and derives three switches from it: thread support (MSC3440 /
  v1.4), server thread list (MSC3856 / v1.4) and thread forward pagination (MSC3715 / v1.4). With
  no thread support a thread's history is not paginated from the server (only what sync delivered
  is shown) and the threads list makes no request; without list support the list falls back to
  the filtered `/messages` sweep (§3.3). If `/versions` fails, sync still starts and all three are
  off for the run. The client-side thread model (filing replies into threads, `thread_id` on
  receipts, thread unread counts) is on regardless, because the client is created with
  `threadSupport: true`. Authenticated media is **not** decided here: every download tries the
  authenticated route first and falls back on 400/401/404 (§3.2).
- **MATRIX-103 — Element formatting that is flattened, observable behaviour** (richHtml.ts:35-77,
  217-235). Because the sanitiser keeps only `code class`, `ol start` and `a href`:
  `<span data-mx-spoiler>` is rendered as **plain visible text** (Element hides it behind a
  click — the spoiler is revealed here, including in an E2E room); `data-mx-color`,
  `data-mx-bg-color` and `<font color>` lose their colour (`font` is unwrapped); `<img>` custom
  emotes become `[alt]`; `<a>` to matrix.to **rooms/events** and `matrix:` URIs open in the system
  browser (only matrix.to *user* links open the user card, MATRIX-60); a `<span>` used by
  Element for LaTeX (`data-mx-maths`) shows its fallback content; `ol start` is parsed with
  `parseInt` (`"5abc"` → 5) and kept only for 1…999 999. `m.emote` rows show `* <body>` without
  the sender's name in front (the group header names the sender). Reproduce as is; the spoiler
  case is the one an owner may want changed (§8.4).
- **MATRIX-104 — Mark all read** (store.ts `markAllRead`/`markRoomAllRead`, MatrixUI.ts
  `handleMarkAllRead`). The room list's head row carries `✓ Read all` (tooltip and accessible name
  `Mark all messages as read`) beside the People/Groups tabs. It is offered only while a **joined**
  room (either tab; invitations excluded) has `unread > 0` or `highlight > 0` by the list's own
  counts, threads summed in; while it runs it reads `Marking…` and is disabled. For every such room
  it sends **one unthreaded** `m.read` receipt (no `thread_id`; spec v1.4 / MSC3771 acknowledges the
  main timeline and every thread, loaded or not) on the room's newest event that has a server id —
  the main timeline's newest and every known thread's newest compared by `origin_server_ts` — and
  moves `m.fully_read` to the **main** timeline's newest (best effort, failure ignored). At most 4
  rooms are in flight. A refused room stays unread and is counted; only failures are said, in the
  panel's error box: `One room could not be marked as read.` / `N rooms could not be marked as
  read.`. After a room's receipt succeeds, and only if its newest event is still the acknowledged
  one, its local unread state (main and threads) is cleared as the per-room path does (MATRIX-53),
  and the server's thread counts of the marked rooms are fetched again so the badge of a thread
  that was never loaded goes away too (DEV-MXM-05). Works for rooms that are not open.

---

## 3. Contracts

### 3.1 Host-facing contract (native equivalent of the JS handle)

| Item | Contract | Source |
|---|---|---|
| Inputs | `paUserId: string` (may be `''`, stored as `_`), `onUnreadChange(n: u32)`, `onRequestClose()` | index.ts:13-19 |
| Outputs | `setDocked(bool)`, `ownsFocus() -> bool`, `openDm(mxid)`, `destroy()` | index.ts:21-27 |
| Unread → OS | `setDesktopUnreadCount(n)` → tray icon/tooltip, `app.badgeCount = n` (floored, ≥0) | bridge.ts:340-345, tray.ts:298-310 |
| Notification → OS | `notify({title, body, silent:false})`; main truncates title to 120 and body to 500 chars, skips when both empty or unsupported; click restores/shows/focuses the window — it does **not** open the Matrix window or navigate to the room (the notification carries no room id) | bridge.ts:325-330, desktop/src/main.ts:401-421 |
| Window | Left dock window titled `Matrix` with a ✕ that closes it (same as ✉), key `pa-mx-win`, default 26 rem, min 20 rem, compact below 23 rem (MATRIX-98); persists `pa-mx-win-w` (px) and `pa-mx-win-open` (`1`/`0`) | OfficeScene.ts:3158-3172, ui/dockWindow.ts:47,173-206 |

### 3.2 First-party HTTP requests (not via the SDK)

All with `redirect: 'error'` (a redirect is a network failure, status 0). No cookies, no pixel-agents
credentials ever attached.

| Purpose | Request | Response handling | Source |
|---|---|---|---|
| Discovery | `GET <origin>/.well-known/matrix/client` (10 s timeout) | JSON `m.homeserver.base_url` (string) → MATRIX-08; anything else → typed URL | session.ts:67-101 |
| Login flows | `GET <baseUrl>/_matrix/client/v3/login` | `flows[].type == "m.login.password"` → password supported | session.ts:138-146 |
| Login | `POST <baseUrl>/_matrix/client/v3/login`, `Content-Type: application/json`, body below | `{user_id, device_id, access_token}` | session.ts:148-174 |
| Media (auth) | `GET <baseUrl-origin>/_matrix/client/v1/media/download/<server>/<mediaId>?allow_redirect=true` or `/thumbnail/<server>/<mediaId>?width=<px>&height=<px>&method=crop&allow_redirect=true`; header `Authorization: Bearer <token>`; `credentials: omit`, `referrerPolicy: no-referrer` | 2xx → body; 400/401/404 → try legacy; other → error | media.ts:758-776, SDK:content-repo.js:56-104 |
| Media (legacy) | same paths under `/_matrix/media/v3/` with no auth header | 2xx → body; else error | media.ts:771-775 |

Login body:

```json
{"type":"m.login.password","identifier":{"type":"m.id.user","user":"<as typed>"},
 "password":"<as typed>","initial_device_display_name":"pixel-agents","device_id":"<only after soft logout>"}
```

Error body parsing (session.ts:103-136): non-2xx → `{errcode?, error?, retry_after_ms?, soft_logout?}`
tolerated as non-JSON; normalised error = `(status, errcode or '', error or statusText,
retryAfterMs, softLogout)`. A fetch exception → status 0 `M_NETWORK`.

mxc parsing for media URLs: `mxc://<server>/<mediaId>`; server must match
`^(?:(?:\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})|(?:\[[\dA-Fa-f:.]{2,45}])|(?:[A-Za-z\d\-.]{1,255}))(?::\d{1,5})?$`,
mediaId `^[\w-]+$`, no extra path segments; otherwise no URL (error `This <what> has an address
this client cannot read.`). The media path is resolved against the homeserver base URL as an
absolute path (a base path component is dropped). Width/height are `Math.round`ed.

Media response handling (media.ts:805-830): network failure → `Couldn't reach the homeserver to load
this <what>.`; `Content-Length` > cap or body > cap → `That <what> is larger than this client will
download (limit <cap MiB> MB).`; 404 → `This <what> is no longer on the server.` (M_NOT_FOUND); 403 →
`You don't have access to this <what>.`; other → `Couldn't load this <what>.`. `<what>` ∈ `picture`,
`file`, `video`.

### 3.3 CS-API calls made through the SDK

The TypeScript calls matrix-js-sdk; these are the requests that reach the homeserver as a result
(paths under `/_matrix/client/v3` unless stated). A native implementation must produce equivalent
requests. Transaction ids are opaque and unique per session.

| Action | Request (body) | Source |
|---|---|---|
| Sync | filter created via `POST /user/{me}/filter` with `room.state.lazy_load_members: true` and, if supported, `room.timeline.unread_thread_notifications: true`; first `/sync` uses an inline filter with `timeline.limit: 20` and no `since`; `timeout=30000` | client.ts:193-199, SDK:sync.js:155-212,600-625 |
| Server versions | `GET /_matrix/client/versions` (authed) once at `startClient`, **before** the first `/sync`; its result decides thread support: `versions` contains `v1.4` → threads, thread list and forward pagination all stable; else from `unstable_features` `org.matrix.msc3440(.stable)` (threads), `org.matrix.msc3856(.stable)` (thread list), `org.matrix.msc3715(.stable)` (fwd pagination); a failure is logged and sync starts anyway with no server thread support. Also polled (unauthed, `/_matrix/client/versions`) as the keep-alive while sync is reconnecting | SDK:client.js:612-623,4511-4593, SDK:sync.js:1369-1400 |
| SDK background requests | `GET /capabilities` (ServerCapabilities service, refreshed periodically), the cached `/.well-known/matrix/client` poll and the MatrixRTC transports lookup are started by `startClient`; nothing in this client reads their results. A native client need not send them (no visible effect) — listed so a wire recording is not mistaken for a gap | SDK:client.js:535,566-567,634-641 |
| Push rules | `GET /pushrules/` at start; evaluated locally per event | SDK:sync.js |
| Send message | `PUT /rooms/{room}/send/m.room.message/{txn}` (content §3.4) — encrypted rooms: `m.room.encrypted` megolm payload with `m.relates_to` copied in clear | store.ts:2037-2048 |
| Send reaction | `PUT /rooms/{room}/send/m.reaction/{txn}` `{"m.relates_to":{"rel_type":"m.annotation","event_id":"<target>","key":"<emoji>"}}` (encrypted rooms: encrypted, relation in clear) | store.ts:2121-2124 |
| Redact | `PUT /rooms/{room}/redact/{event}/{txn}` `{}` (no reason) | store.ts:2125-2126,2141-2142 |
| Resend | same `PUT` with the same txn id | store.ts:2202-2213 |
| Typing | `PUT /rooms/{room}/typing/{me}` `{"typing":true,"timeout":10000}` / `{"typing":false}` | store.ts:1612,1617, SDK:client.js:2618-2632 |
| Read receipt | `POST /rooms/{room}/receipt/m.read/{event}` `{"thread_id":"main"|"<rootId>"}` — `thread_id` is computed by the SDK **from the target event** (`threadIdForReceipt`): `main` for anything that lives in the main timeline (incl. a thread root and redactions), else that event's thread root; see §4.8 | store.ts:1740-1747, SDK:client.js:2476-2498,6986-7000 |
| Fully read | `POST /rooms/{room}/read_markers` `{"m.fully_read":"<event>"}` (main timeline only) | store.ts:1751, SDK:client.js:5316-5327 |
| Back-paginate room | `GET /rooms/{room}/messages?dir=b&limit=80&from=<token>&filter={"lazy_load_members":true}` | store.ts:1631 |
| Back-paginate thread | `GET /_matrix/client/v1/rooms/{room}/relations/{root}/m.thread?dir=b&limit=80&from=…` (server thread support per the `/versions` row) | store.ts:1951 |
| Thread list | With server list support: two requests **in parallel**, `GET /_matrix/client/v1/rooms/{room}/threads?limit=30&dir=b&include=all` and the same with `include=participated` (unstable prefix `/unstable/org.matrix.msc3856` if only unstable support), no `from`; the returned `next_batch` is stored but never used (no "load more"). Without list support but with thread support: `POST /user/{me}/filter` for `{"room":{"timeline":{"related_by_rel_types":["m.thread"]}}}` (plus `related_by_senders:[me]` for the second set) and one `GET /rooms/{room}/messages?dir=b&limit=9007199254740991&filter=<id>`. Without thread support: no request. At most once per room per run (SDK `threadsReady`, MATRIX-82) | store.ts:1870-1889, SDK:models/room.js:1749-1868,1938-1959, SDK:client.js:3466-3499 |
| Members | `GET /rooms/{room}/members?at=<sync token>&not_membership=leave` (once per room, lazy-load completion) | store.ts:2265, 2233 |
| Invite | `POST /rooms/{room}/invite` `{"user_id":"<mxid>"}` | store.ts:2284-2290 |
| Leave / decline | `POST /rooms/{room}/leave` `{}` | store.ts:2292-2321 |
| Accept invite | `POST /join/{roomId}` `{}` then, if `is_direct`, `PUT /user/{me}/account_data/m.direct` | store.ts:2302-2333 |
| Join | `POST /join/{#alias or !id}?via=<server>&server_name=<server>` (only when a via is known) | store.ts:2371-2392, SDK:client.js:1430-1444 |
| Create DM | `POST /createRoom` `{"is_direct":true,"preset":"trusted_private_chat","invite":["<mxid>"]}` then `PUT /user/{me}/account_data/m.direct` (merged map, room appended to that user's list) | store.ts:2335-2351 |
| Create group | private `{"name":…,"preset":"private_chat","visibility":"private"}`; public `{"name":…,"preset":"public_chat","visibility":"public","room_alias_name"?:…}` | store.ts:2353-2369 |
| Directory | `POST /user_directory/search` `{"search_term":"<term>","limit":20}` | store.ts:2394-2416 |
| Upload | `POST /_matrix/media/v3/upload[?filename=<encodeURIComponent(name)>]` with `Content-Type` = type, `Authorization: Bearer`; encrypted: type `application/octet-stream`, **no** filename; plain: filename = sanitised name (note: value is percent-encoded once by the SDK and again by query encoding), type = sniffed/declared mimetype; 30 s inactivity timeout extended on progress | media.ts:656-699, SDK:http-api/index.js:48-131 |
| Profile avatar | `PUT /profile/{me}/avatar_url` `{"avatar_url":"<mxc>"}` | store.ts:1312 |
| Logout | `POST /logout` `{}` (capped at 5 s, skipped when token known dead) | store.ts:2461-2480 |
| Crypto | `/keys/upload`, `/keys/query`, `/keys/claim`, `/sendToDevice/{type}/{txn}`, `/room_keys/version`, `/room_keys/keys`, `/keys/device_signing/upload` (UIA), `/keys/signatures/upload`, account data `m.secret_storage.default_key`, `m.secret_storage.key.<id>`, `m.cross_signing.master|self_signing|user_signing`, `m.megolm_backup.v1` | crypto.ts (via SDK/rust crypto) |

Note on created DMs: no `initial_state` is sent, so a DM created by this client is **not encrypted**
unless the homeserver's own default enables encryption (Element encrypts new DMs by default). This
is current behaviour; changing it is a product decision (§8.4).

### 3.4 Event content produced

#### 3.4.1 Text message (store.ts:2010-2049)

```json
{
  "msgtype": "m.text",
  "body": "<composer text, trimmed>",
  "format": "org.matrix.custom.html",            // only when toHtml() != null
  "formatted_body": "<toHtml(body, mentions)>",  // only when toHtml() != null
  "m.relates_to": {"m.in_reply_to": {"event_id": "<target>"}},  // only for a reply
  "m.mentions": {"user_ids": ["<mxid>", ...]}    // only when ≥1 mention found
}
```

`m.mentions.user_ids` = distinct user ids of the found mentions (first-occurrence order), plus the
replied-to event's sender (if known locally and not self), appended last. No reply fallback text.
Keys are inserted in the order above (JSON key order is not semantically relevant).

**Interop consequence (intentional mentions, MSC3952).** `m.mentions` is omitted entirely when the
text contains no member mention — including for a **plain reply**: the replied-to sender is only
added when at least one other mention was found (store.ts:2028-2036). Receivers (Synapse push rules,
Element) treat an event *without* `m.mentions` with the legacy rules (`.m.rule.contains_display_name`
etc.), and since no reply fallback is sent either, the author of the replied-to message is **not**
highlighted by a reply from this client unless it also names someone. Element itself always sends
`m.mentions` (possibly `{}`) and puts the replied-to sender in it. Reproduce as is unless the owner
decides otherwise (§8.4); either way it must be covered by an interop check (§8.3). The same holds
for edits: no top-level/`m.new_content` `m.mentions` when the new text names nobody.

#### 3.4.2 Thread context (SDK:client.js:1729-1747)

When sent from a thread view with thread root `R` and the content has no `rel_type`:
`m.relates_to` becomes `{...existing, "rel_type":"m.thread","event_id":R,"is_falling_back": !isReply}`
and when not a reply, `"m.in_reply_to":{"event_id": <newest confirmed thread reply id, else R>}`.
Applies to text, attachments. Reactions/edits already carry a `rel_type` and are left alone; they are
routed to the thread only for local-echo placement. Redactions likewise.

#### 3.4.3 Edit (store.ts:2062-2103)

```json
{
  "msgtype": "<original msgtype if m.text|m.emote|m.notice, else m.text>",
  "body": "* <new text>",
  "format": "org.matrix.custom.html",          // when toHtml(new) != null
  "formatted_body": "* <toHtml(new)>",
  "m.mentions": {"user_ids": [<ids in new text not in the ORIGINAL event's m.mentions.user_ids>]},
  "m.new_content": {
    "msgtype": "...", "body": "<new text>",
    "format"/"formatted_body": <when html>,
    "m.mentions": {"user_ids": [<distinct ids in new text>]}   // only when ≥1
  },
  "m.relates_to": {"rel_type": "m.replace", "event_id": "<ORIGINAL event id>"}
}
```

Top-level `m.mentions` is present (possibly with an empty list) whenever the new text has ≥1 mention.
"Before" is read from the original event's current content (`getContent()`, i.e. after any earlier
edit was applied). Rejects with `That message is no longer loaded.` (status 0) when the target is
not in memory — displayed as the `Could not reach …` sentence (MATRIX-62, MATRIX-101). Saving an
edit also withdraws a standing typing advertisement (`typing:false`) before the send.

#### 3.4.4 Reaction / 3.4.5 Redaction — see §3.3 rows.

#### 3.4.6 Reaction aggregation rules (store.ts:1488-1531)

Walk the windows (room: live timeline + pending echoes not belonging to a thread; thread: thread
events + room live timeline + thread's pending echoes). For each `m.reaction` that is not cancelled,
not redacted, not locally redacted, with relation `rel_type: m.annotation`, non-empty `event_id`,
`key`, sender: record `target → key → sender → id`, where id = event id if confirmed else `''`; a
confirmed entry overwrites a pending one, a pending one never overwrites. Output per target: keys in
first-seen order; `count` = distinct senders; `mine` = I am a sender; `myEventId` = my reaction's id or
`''`; `senderNames` = member display names (or MXIDs) in insertion order. Deleted messages show no
reactions. Toggle decision uses the same windows.

#### 3.4.7 Picture (`m.image`) (media.ts:126-134,636-654)

```json
{"msgtype":"m.image","body":"<name>","info":{"mimetype":"image/png|image/jpeg|image/gif","size":<bytes>,"w":<px>,"h":<px>},
 "url":"mxc://…"}                       // unencrypted room
 // or "file": EncryptedFile (§3.6.2)    // encrypted room
```

`name` = sanitised basename, default `image.png`/`image.jpg`/`image.gif`.

#### 3.4.8 File (`m.file`) (media.ts:567-597,850-887)

`{"msgtype":"m.file","body":"<name>","info":{"mimetype":"<declared>","size":<bytes>},"url"|"file"}`.

- Sanitised name: last segment after `/` or `\`, remove `[\u0000-\u001f\u007f]`, trim, first 120
  UTF-16 units; empty → `file` (pictures: their default).
- Declared type: OS type trimmed, lower-cased, cut at `;`, trimmed; if not matching
  `^[a-z0-9][a-z0-9!#$&^_.+-]{0,62}\/[a-z0-9][a-z0-9!#$&^_.+-]{0,62}$` or in
  {`image/svg+xml`,`text/html`,`text/xml`,`application/xml`,`application/xhtml+xml`,`text/javascript`,
  `application/javascript`} → `application/octet-stream`.

#### 3.4.9 Account data `m.direct`

Map `mxid → [roomId…]`; on accept of a DM invite or DM creation the room id is appended to the
inviter's/target's list if absent; the whole map is written back.

#### 3.4.10 Join input parsing (store.ts:2371-2392)

Split trimmed input on whitespace. First token starting `#` → join alias, via = second token if any.
Starting `!` → via = second token, else the part after the first `:` of the id (if any); join with
`via` when non-empty. Anything else → error `M_BAD_INPUT` `Enter an address like #room:server.`.

### 3.5 Content consumed

#### 3.5.1 Classification of an event into a row (store.ts:936-1017)

Order is load-bearing (never dispatch on type first):

1. decryption in progress → encrypted row `decrypting`.
2. decryption failed → encrypted row with failure (§3.7.3).
3. clear content `msgtype == "m.bad.encrypted"` → encrypted row with failure.
4. type `m.room.message` → message row.
5. type still `m.room.encrypted` → `decrypting` (never a blank row).
6. anything else → no row (state, reactions, stickers, polls, …).

Additionally never rows: cancelled local echoes, `m.reaction`, any event whose relation is
`m.replace` (edits; the target shows the replacement). Pending echo status QUEUED/SENDING/ENCRYPTING/SENT
→ `pending`; NOT_SENT → `failed`. `redacted` = server-redacted or a redaction of ours in flight.
Content is exposed only for readable message rows; for replies the body's fallback is stripped
(§3.5.5) on a copy.

#### 3.5.2 Markdown → HTML (`toHtml(src, mentions)`, markdown.ts:166-284)

Return `null` when there are no mentions and `hasMarkup(src)` is false. `hasMarkup` (markdown.ts:153-164)
is true if any of:

```
/```/   /`[^`\n]+`/   /\*\*[^\n]+\*\*|~~[^\n]+~~/   /(^|[^\w*])\*[^\s*][^\n*]*\*(?!\w)/
/(^|\s)_[^\s_][^\n_]*_(?=$|[\s.,!?;:)])/   /\[[^\]\n]*\]\([^\s)]+\)/
/^\s{0,3}(#{1,6}\s|>\s?|[-*+]\s|\d{1,9}[.)]\s|(-{3,}|\*{3,}|_{3,})\s*$)/m   /(https?:\/\/[^\s<>()[\]]+)/
```

(The last is a global regex in the TS whose `lastIndex` is reset by the following linkify pass;
evaluate it statelessly.) Algorithm: remove U+0000–U+0002 from the input; normalise `\r\n?` to `\n`;
split lines; then loop:

- **Fence**: line `^\s{0,3}(`{3,}|~{3,})\s*([A-Za-z0-9_+#.-]{0,32})\s*$`. Collect following lines until
  a line `^\s{0,3}<same char>{≥ opening length,}\s*$` (consumed) or end. Emit
  `<pre><code class="language-<lang>">…</code></pre>` (class only when lang non-empty), body joined by
  `\n` and escaped.
- **Rule**: `^\s{0,3}(-{3,}|\*{3,}|_{3,})\s*$` → `<hr />`.
- **Heading**: `^\s{0,3}(#{1,6})\s+(.*)$` → `<hN>inline(trimmed text)</hN>`.
- **Quote**: consecutive lines `^\s{0,3}>` each stripped of `^\s{0,3}>\s?` → `<blockquote>` lines
  `inline()`-ed joined by `<br />` `</blockquote>`.
- **List**: bullet `^\s{0,3}[-*+]\s+(.*)$` or numbered `^\s{0,3}(\d{1,9})[.)]\s+(.*)$`; type decided by
  the first line; consecutive lines of the same type become `<li>inline()</li>`; a different type ends
  the list. `<ol start="N">` when N ≠ 1 and N > 0. Wrapper `<ul>`/`<ol>`.
- **Paragraph**: consecutive lines that are not a block start (fence opener `^\s{0,3}(`{3,}|~{3,})`,
  heading `^\s{0,3}#{1,6}\s`, `^\s{0,3}>`, bullet `^\s{0,3}[-*+]\s`, number `^\s{0,3}\d{1,9}[.)]\s`,
  rule); trim blank lines at both ends; `<p>` + lines `inline()`-ed joined by `<br />` + `</p>`.
  (Blank lines inside a paragraph run are kept as empty lines between `<br />`.)

Output = blocks concatenated with no separator; empty → `null`.

`inline(text)` (markdown.ts:87-137), exact order:

1. Code: `/``([^\n]*?)``|`([^`\n]+)`/g` → `<code>esc(code)</code>`, replaced by `\u0000<i>\u0000`.
2. Links: `/\[([^\]\n]*)\]\(([^\s)]+)\)/g`; href must parse as an absolute URL with scheme in
   {http, https, ftp, mailto, matrix, magnet, tel, xmpp} (else left as text) and is serialised
   (WHATWG `URL.toString()`); `<a href="esc(url)">esc(label) or esc(url)</a>` → `\u0001<i>\u0001`.
3. Mentions: the mention token regex (§3.5.3) → `<a href="esc(https://matrix.to/#/<mxid>)">esc(name)</a>`
   → `\u0002<i>\u0002`.
4. Autolink + escape: `/(https?:\/\/[^\s<>()[\]]+)/g`; text between matches escaped; trailing
   `[.,!?;:]+` moved out of the URL; `<a href="esc(url)">esc(url)</a>` + esc(tail).
5. Emphasis on the escaped string, in this order:
   `/~~(?=\S)([^\n]*?\S)~~/g → <del>$1</del>`;
   `/\*\*(?=\S)([^\n]*?\S)\*\*/g → <strong>$1</strong>`;
   `/(^|[\s(])__(?=\S)([^\n]*?\S)__(?=$|[\s.,!?;:)])/g → $1<strong>$2</strong>`;
   `/(^|[^\w*])\*(?=\S)([^\n*]*?\S)\*(?!\w)/g → $1<em>$2</em>`;
   `/(^|[\s(])_(?=\S)([^\n_]*?\S)_(?=$|[\s.,!?;:)])/g → $1<em>$2</em>`.
6. Splice back mentions, then links, then code (`\u0002(\d+)\u0002`, `\u0001…`, `\u0000…`).

`esc()` replaces `& < > " '` with `&amp; &lt; &gt; &quot; &#39;`.

#### 3.5.3 Mentions (mentions.ts)

- **Query at caret** (`mentionQueryAt`, :50-59): `head` = text[max(0, caret−65) .. caret]; `at` = last
  `@` in head (none → null); `start` = absolute index; if `start > 0` the preceding char must match
  `/[\s([{"'“‘]/`; query = text[start+1 .. caret]; null if query matches `/\n|\s\s|^\s/`.
- **Ranking** (`rankCandidates`, :73-98, limit 8): `fold(s)` = NFKD, remove U+0300–U+036F, lower-case.
  q = fold(trimmed query). rank 0: empty q, or name or MXID-localpart (`userId.slice(1)`, i.e. the whole
  id without `@`, including `:server`) starts with q; rank 1: any word of name split on `/[\s._-]+/`
  starts with q; rank 2: name or localpart contains q; else excluded. Sort by rank, then recency index
  (position in "recent senders", missing = ∞), then `name.localeCompare`. Recent senders = senders of the
  room's live timeline (then the open thread's events, which are read first), newest first, distinct,
  excluding self (store.ts:2238-2257).
- **Candidates**: joined members except self: `{userId, name: disambiguated display name, avatar}`.
- **Pick** inserts `@<name> `.
- **Token regex** (`mentionTokenRe`, :105-120): tokens deduped, sorted by length desc, regex-escaped
  (`[.*+?^${}()|[\]\\]`), pattern `(?<=^|[\s([{"'“‘])(?:<alts>)(?=$|[\s.,!?;:)\]}"'”’])`, global.
- **Find on send** (`findMentions`, :141-166): if body has no `@` → `[]`. Token table: for each member
  `@<name>` (when name non-empty) and `<userId>` (later members overwrite earlier ones with the same
  token). Match against `withoutCode(body)`: lines inside a fence (opener `^\s{0,3}(`{3,}|~{3,})`,
  closed by the same char with ≥ length) become empty, inline code spans `` `[^`\n]+` `` become one
  space. Output one entry per **distinct token** in match order: `{userId, name: name or userId,
  token}` — a user named twice by different tokens appears twice (send/edit dedupe ids).
- **Permalink → user** (`userIdFromPermalink`, :177-192): host `matrix.to`, hash starts `#/`,
  percent-decoded first path part before `?`, must match `^@[^:\s/]+:[^\s/]+$`.

#### 3.5.4 Formatted body sanitiser (richHtml.ts)

Rendered only when `format == "org.matrix.custom.html"` and `formatted_body` is a non-empty string.
Parse as an inert HTML document; walk body children with a budget of 4000 nodes (each child node
visited costs 1; exhausted → stop, mark truncated) and depth 32 (an allowed element at depth ≥ 32 →
truncated, skipped; unknown elements beyond depth are dropped silently).

- Text node: inside `pre`/`code` as literal text; elsewhere linkified (MATRIX-69).
- Comments etc.: dropped.
- Dropped whole: `script style noscript template iframe object embed svg math mx-reply form input
  button select textarea link meta base title head`.
- `img` → `<span class="mx-inline-img">[<alt or title>]</span>` or `[image]`.
- Allowed (attributes): `p br div span b strong i em u s del sup sub code(class) pre blockquote ul
  ol(start) li hr h1–h6 a(href) table thead tbody tr th td caption details summary`.
- Other elements: children copied in place (unwrapped).
- `a href`: trimmed, absolute URL, scheme in {http, https, ftp, mailto, matrix, magnet, tel, xmpp},
  serialised; else the anchor is unwrapped. Kept anchors open externally (`noopener noreferrer
  nofollow`).
- `code class`: only `^language-([A-Za-z0-9_+#.-]{1,32})$` (after trim) → `language-<x>`.
- `ol start`: `Number.parseInt(value, 10)` (leading digits, so `"5abc"` → 5, `" 7"` → 7), kept when
  1..999 999. All other attributes on every element (incl. `data-mx-*`, `style`, `color`) are
  dropped — MATRIX-103.
- Emote prefix `* ` added before the fragment; truncation note appended. Nothing renderable → plain.

#### 3.5.5 Reply fallback stripping (store.ts:259-267)

If `body` starts with `>`: skip all leading lines starting with `>`, then all following lines whose
trim is empty; return the rest joined by `\n`, or the original body if the rest is empty.

#### 3.5.6 Attachment content validation (media.ts:373-458)

- `EncryptedFile` accepted when object with `url` starting `mxc://`, `key.k` string, `iv` string,
  `hashes.sha256` string; `v` defaults to `v2`.
- `m.image`: needs `file` or `url` (`mxc://`); `body` default `image`; `info.mimetype` string or `''`,
  `size` number or 0, `w`/`h` only when positive numbers.
- `m.file|m.audio|m.video`: same, `body` default `file`, `size` only when > 0.
- Playable video: declared mimetype exactly in {`video/mp4`,`video/webm`,`video/ogg`}.
- Cache key = `file.url` else `url`.

### 3.6 Byte layouts

#### 3.6.1 Element "MEGOLM SESSION DATA" key file (keyfile.ts)

```
-----BEGIN MEGOLM SESSION DATA-----\n<base64 of body, wrapped at 64 cols with \n>\n-----END MEGOLM SESSION DATA-----
body = 0x01 | salt[16] | iv[16] | rounds u32 BE | ciphertext | hmac[32]
k = PBKDF2-HMAC-SHA-512(passphrase UTF-8, salt, rounds, 64 bytes); aesKey = k[0..32], hmacKey = k[32..64]
ciphertext = AES-256-CTR(aesKey, counter block = iv, 64-bit counter) over the UTF-8 room-key JSON
hmac = HMAC-SHA-256(hmacKey, body[0 .. len-32])
```

Export: salt/iv random, `iv[8] &= 0x7f`, rounds 500 000, no trailing newline after the footer.
Import: header and footer located by substring (footer must follow header), all whitespace removed
between them, base64 decode (failure → corrupt); length < 69 → corrupt; version ≠ 1 → corrupt; rounds
< 1 or > 2 000 000 → corrupt (Element has no upper bound; files from Element use 500 000); HMAC mismatch
→ bad passphrase; then decrypt. Derived key bytes zeroed after use.

#### 3.6.2 EncryptedFile (attachments, media.ts:106-114,318-369)

```json
{"url":"mxc://…","key":{"kty":"oct","key_ops":["encrypt","decrypt"],"alg":"A256CTR","k":"<base64url unpadded 32 bytes>","ext":true},
 "iv":"<base64 unpadded 16 bytes>","hashes":{"sha256":"<base64 unpadded SHA-256 of ciphertext>"},"v":"v2"}
```

IV: 8 random bytes followed by 8 zero bytes; AES-256-CTR with a 64-bit counter. Padding is mandatory
to omit (Element compares hash strings). Decrypt: `v` must be `v1` or `v2` (else `Unsupported
encrypted-file version "<v>".`); hash missing → `This picture is missing its integrity hash.`;
SHA-256(ciphertext) compared as **bytes** after tolerant base64 decoding (accepts `-_` alphabet and
any/no padding) → mismatch `This picture failed its integrity check and was not opened.`; then
decrypt with `k`/`iv` decoded tolerantly.

#### 3.6.3 Image sniffing (media.ts:188-306)

- PNG: magic `89 50 4E 47 0D 0A 1A 0A`; ≥24 bytes; bytes 12..16 = `IHDR`; w = u32 BE @16, h = u32 BE @20;
  both > 0.
- JPEG: `FF D8 FF` (length > 3). Walk from offset 2 while `i+3 < len`: non-`FF` → i++; `FF FF` → i++;
  markers `01` or `D0`–`D9` → i += 2; `DA` → fail; seg len = u16 BE @i+2 (< 2 → fail); SOF = `C0`–`CF`
  except `C4`,`C8`,`CC`: need `i+9 ≤ len`, h = u16 BE @i+5, w = u16 BE @i+7, both > 0; else
  i += 2 + segLen.
- GIF: ≥10 bytes, `GIF87a`/`GIF89a`; w = u16 LE @6, h = u16 LE @8; both > 0.
- Type-only sniff for avatars additionally accepts WebP (`RIFF`…`WEBP` @8, ≥12 bytes).

#### 3.6.4 Recovery key (SDK:crypto-api/recovery-key.js)

Decode: remove spaces (only U+0020), base58 (Bitcoin alphabet), XOR of all bytes must be 0, prefix
`8B 01`, total length 35, key = bytes 2..34. Passphrase path: PBKDF2-SHA-512(passphrase, 4S
`passphrase.salt`, `passphrase.iterations`) → 32 bytes. The generated key is shown in the SDK's
encoded form (base58, grouped in blocks of 4 separated by spaces).

#### 3.6.5 Crypto store storage key

32 random bytes, stored base64 (standard, padded) under `pa-mx-ck:<ns>`; an existing value that does
not decode to exactly 32 bytes is replaced by a fresh key (storage.ts:80-103).

### 3.7 Constants

#### 3.7.1 Timing and limits

| Constant | Value | Source |
|---|---|---|
| Discovery timeout | 10 000 ms | session.ts:65 |
| Login-field discovery debounce | 300 ms | MatrixUI.ts:1153 |
| IndexedDB delete timeout | 3 000 ms | storage.ts:34 |
| Initial sync timeline limit | 20 | client.ts:194 |
| Sync long-poll | 30 000 ms | client.ts:197 |
| Read-receipt debounce | 1 000 ms | store.ts:88 |
| Typing timeout / refresh | 10 000 / 6 000 ms | store.ts:95-96 |
| Pagination page | 80 events | store.ts:107 |
| Logout HTTP cap | 5 000 ms | store.ts:108 |
| Pending-decrypt notify set cap | 500 | store.ts:856 |
| Preview length | 80 UTF-16 units + `…` | store.ts:1032 |
| Directory search | limit 20, debounce 300 ms | store.ts:2399, MatrixUI.ts:3541 |
| 4S unlock wait | 5 min | crypto.ts:141 |
| Key file rounds / max | 500 000 / 2 000 000 | keyfile.ts:19,26 |
| Key file max size | 32 MiB | EncryptionUI.ts:51 |
| Export passphrase min | 8 UTF-16 units | EncryptionUI.ts:846 |
| Import passphrase max | 256 | EncryptionUI.ts:328 |
| Notification coalesce | 1 200 ms | notify.ts:101 |
| Notification body / title | 140 / 64 chars | notify.ts:106-107 |
| Notification dedupe set | 500 (FIFO) | notify.ts:111 |
| Picture cap (send + auto-download) | 16 MiB | media.ts:67 |
| File upload cap | 50 MiB | media.ts:75 |
| Clicked download cap | 250 MiB | media.ts:88 |
| Upload inactivity timeout | 30 s, reset on progress | SDK:http-api/index.js:69-104 |
| Timeline DOM cap / keep-above | 400 / 200 rows | timeline.ts:153,160 |
| Group window | 5 min | timeline.ts:162 |
| At-bottom epsilon | 24 px | timeline.ts:164 |
| Auto-paginate margin | 300 px above | timeline.ts:1261 |
| Receipt avatars | 3 + `+N` | timeline.ts:332 |
| Reaction key display | 8 code points | timeline.ts:275-278 |
| HTML budget | 4 000 nodes / depth 32 | richHtml.ts:88-89 |
| Mention query max | 64 | mentions.ts:38 |
| Mention list | 8 | mentions.ts:77 |
| Emoji recents | 16, each ≤ 16 UTF-16 units | emojiPicker.ts:39,49 |
| Emoji grid columns | 8 | emojiPicker.ts:66 |
| Rail max | 100 | MatrixUI.ts:2054 |
| Time refresh | 60 000 ms | MatrixUI.ts:2652 |
| Toast | 4 000 ms | MatrixUI.ts:4043 |
| Copy feedback | 1 500 ms | timeline.ts:429-434, MatrixUI.ts:4367 |
| Composer rows | 1–5 | MatrixUI.ts:2172-2179 |
| Avatar fetch size | 64 px crop | matrixSkin.ts:71 |
| Popover gap / edge | 4 / 6 px | messageMenu.ts:66-67, emojiPicker.ts:33-34 |
| Compact layout threshold | window narrower than 23 rem | OfficeScene.ts:3169 |
| Reply-jump flash | 1.1 s ease-out, `rgba(231,218,0,.22)` → transparent | matrixSkin.ts:330-334 |
| Loading pulse (picture, media tile) | 1.4 s ease-in-out infinite, opacity .55 ↔ .85 | matrixSkin.ts:573-575,644 |
| Key-file size display | bytes / 1024, 1 decimal, `kB` | EncryptionUI.ts:1016 |
| Upload progress | `round(loaded/total × 100)` %, 0 when total unknown | MatrixUI.ts:2725-2728, media.ts:668-669 |
| Key import / backup restore progress | `(successes+failures)/total × 100`, unrounded | crypto.ts:146-155 |
| Typing strip | names for 1–2 typists, a count for ≥ 3 | MatrixUI.ts:2041-2048 |
| Unread badge on ✉ | `99+` above 99 | OfficeScene.ts:1700-1711 |
| Rail invite count | `9+` above 9 | MatrixUI.ts:2130 |

#### 3.7.2 Allow-lists

- Renderable picture blob types: `image/png image/jpeg image/gif image/webp image/apng image/bmp`
  (media.ts:92). Any other declared type → opaque blob that will not decode (failure caption).
- Playable video types: `video/mp4 video/webm video/ogg` (media.ts:102).
- Link schemes (both directions): `http: https: ftp: mailto: matrix: magnet: tel: xmpp:`.
- Editable msgtypes: `m.text m.emote m.notice` (store.ts:189).

#### 3.7.3 Decryption failure texts (crypto.ts:103-139)

| Code | Text | Action |
|---|---|---|
| `MEGOLM_UNKNOWN_INBOUND_SESSION_ID` | `🔒 Waiting for this message's key…` | Unlock |
| `OLM_UNKNOWN_MESSAGE_INDEX` | `🔒 Sent to this room before this point — your key doesn't cover it.` | Unlock |
| `HISTORICAL_MESSAGE_BACKUP_UNCONFIGURED` | `🔒 Sent before you signed in on this device, and you have no key backup.` | Unlock |
| `HISTORICAL_MESSAGE_NO_KEY_BACKUP` | `🔒 Sent before you signed in on this device — not in your key backup.` | Unlock |
| `HISTORICAL_MESSAGE_WORKING_BACKUP` | `🔒 Fetching this message's key from your backup…` | — |
| `HISTORICAL_MESSAGE_USER_NOT_JOINED` | `🔒 Sent before you joined this room.` | — |
| `MEGOLM_KEY_WITHHELD` | `🔒 The sender chose not to share this message's key.` | — |
| `MEGOLM_KEY_WITHHELD_FOR_UNVERIFIED_DEVICE` | `🔒 The sender only shares keys with verified devices.` | Verify |
| `SENDER_IDENTITY_PREVIOUSLY_VERIFIED` | `🔒 The sender's identity changed — this message can't be trusted.` | — |
| `UNSIGNED_SENDER_DEVICE`, `UNKNOWN_SENDER_DEVICE` | `🔒 Can't confirm which device sent this.` | — |
| any other / none | `🔒 Couldn't decrypt this message.` (code `UNKNOWN_ERROR` if none) | — |

Both actions open the encryption view and focus the unlock field (MatrixUI.ts:1687-1693). The JS codes
come from matrix-sdk-crypto's failure classification as surfaced by matrix-js-sdk; a native port must
build the same mapping from the Rust crate's UTD reason/cause types (risk, §8.4).

### 3.8 Algorithms delegated to matrix-js-sdk that are visible

These are not in `client/src/matrix/` but their output is on screen; a native port must reproduce
them exactly (the Rust `matrix-sdk` computes some of them differently — do not rely on its defaults):

- **Room name** (SDK:models/room.js:3061-3160,3026-3050,3421-3439): `m.room.name` (non-empty string);
  else canonical alias; else from heroes (sync summary) — hero display name, else member name, else
  MXID — or, without heroes, up to 5 other joined/invited members sorted by user id (`Intl.Collator`)
  using member names; count = joined + invited − 1 (functional members excluded). Format:
  0 names → `Empty room`; 1 name and count ≤ 1 → name; 2 names and count ≤ 2 → `A and B`; else
  `A and <count> others` / `A and 1 other`. Zero others: third-party invites → `Inviting …`; else
  left members → `Empty room (was …)`; else `Empty room`. A room id is shown only when the room is
  unknown.
- **Member display name** (SDK:models/room-member.js:325-370): no name or name == MXID → MXID; name
  disambiguated as `<name> (<mxid>)` when the name (hidden chars removed) looks like an MXID, contains
  LTR/RTL override characters, or another member has the same name; direction-override characters
  removed; a name empty after hidden-character removal → MXID.
- **Edit application**: the newest valid `m.replace` (same sender as the original, same room, original
  not a state event, replacement not itself redacted) supplies `m.new_content` as the displayed
  content; the row is marked edited.
- **Thread filing**: thread replies and relations to them live only in the thread; roots appear in
  both; reactions to a root stay in the main timeline.
- **Push rules**: `getPushActionsForEvent(event, recalculate)` with the account's push rules;
  `notify` and the `highlight` tweak drive notifications and highlight counts.
- **Client-side unread recount for encrypted rooms** (SDK:client.js:6907) and local echo receipts.
- **Redaction permission** (`maySendRedactionForEvent`): joined, event not pending, and own event with
  power ≥ level to send `m.room.redaction`, or others' event with power ≥ `redact` level.
- **Avatar fallback member**: for a room with ≤ 2 joined+invited members, the other member.

### 3.9 Message-menu availability (timeline.ts:233-265, MatrixUI.ts:2292-2313)

`settled` = has event id, not an echo, not deleted. `readable` = settled and not decrypting/failed.
`react` = settled; `copy` = readable, not an attachment msgtype, body non-blank; `copyImage` = readable
and valid `m.image`; `reply` = readable; `thread` = readable and not drawn inside a thread; `edit` =
`canEdit` (own, confirmed, readable, editable msgtype); `remove` = `canRedact`. The panel additionally
removes reply/thread/edit when crypto state is `unavailable`. No entry → no `⋯` button.

### 3.10 Fixed texts not listed above

- Info encryption facts: `🔒 End-to-end encrypted` — `Only the people in this chat can read what is
  said here — the homeserver keeps the messages, but not the keys.`; `🔓 Not encrypted` — `Whoever
  runs the homeserver can read what is said here.` History: `world_readable` 🌐 `Anyone can read the
  history` / `Even somebody who never joins can read what was said here, from the beginning.`;
  `shared` 📖 `New members see the whole history` / `Somebody who joins later can read every earlier
  message.`; `invited` 📨 `New members see the history from their invite` / `Somebody who joins later
  can read messages from the moment they were invited, and nothing before that.`; `joined` 🚪 `New
  members see nothing older` / `Somebody who joins later can only read messages sent after they
  joined.`. Notes: missing/unknown value (treated as `shared`) → `This chat never set this, so it is
  Matrix's default.`; encrypted and not `joined` → `Because this chat is encrypted, reading older
  messages also needs the keys for them — a new member may still see "unable to decrypt" instead.`;
  room unknown → `This chat isn't loaded on this device, so its settings can't be shown.`
  (MatrixUI.ts:3043-3098).
- Notification preference hints (MatrixUI.ts:3872-3904): verbatim in source; reproduce exactly.
- Encryption view static texts: EncryptionUI.ts:178-402 (labels `RECOVERY`, `KEY BACKUP`,
  `ROOM KEY FILE`, `EXPORT`, `THIS DEVICE`, `OTHER DEVICES (<n>)`; `Couldn't check your recovery
  status.` + `Retry`; `Recovery is set up and this device is unlocked.`; status banners for
  `unavailable` (`Encryption isn't available in this browser session — reload to try again.`) and
  memory storage). Copy of the revealed key: toast `Copied.` / `Could not copy — select and copy
  manually.`.
- Login view: labels `HOMESERVER`, `ACCOUNT`; placeholders `https://matrix.org`, `user`, `password`;
  hint `Enter your homeserver's address. HTTPS required.`.
- Rooms foot: `✚ New chat`, `⊞ New group`, `⇥ Join room`; empty `No rooms yet.` (+ `✚ New chat` on
  an empty People tab), `No rooms match "<term>".`; three skeleton rows while syncing with no rooms.

### 3.11 Notification wording (notify.ts:291-315)

`clean(s, max)`: remove `<` `>`; replace `[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2066-\u2069]` (JS `u` flag, notify.ts:130-137)
with space; collapse `\s+`; trim; if UTF-16 length > max → first `max−1` units + `…`.
`who` = clean(last sender, 64). For one message: show-body on and preview non-blank → DM:
clean(preview,140), room: clean(`<who>: <clean(preview,140)>`, 140); else highlight → `Mentioned you` /
`<who> mentioned you`; picture → `Sent a picture` / `<who> sent a picture`; file → `Sent a file` /
`<who> sent a file`; else `New message` / `<who> sent a message` (DM / room). Several: `<n> new messages
from <who>` (single sender, not DM) or `<n> new messages`, plus `, including a mention` if any was a
highlight. Kind: `m.image` → picture; `m.file|m.audio|m.video` → file; else message. Preview = raw
`body` of the event (not fallback-stripped). `isDm` uses MATRIX-37.

Further rules (notify.ts:175-243): an event id is remembered as "seen" (FIFO 500) **before** the
enabled check, so an event dropped while notifications were off never notifies later. Within one
coalescing window per room, `isDm` is taken from the **first** message, while room name, last
sender, last preview and last kind follow the newest; the sender set counts distinct sender
**display names**. One flush sends one notification per pending room in insertion order. The body
uses `showBody` as read at flush time.

### 3.12 Tooltips and accessible names (MATRIX-97)

`T` = tooltip (`title`), `A` = accessible name (`aria-label`) when it differs; "same" = both.

| Control | Text |
|---|---|
| ✉ bar button (host) | T `Matrix chat` / `Connecting…` (disabled) |
| Own avatar (strip) | same `Change your profile picture` |
| 🔐 | T `Encryption and keys`, A `Encryption` |
| 🔔 | T `Notifications` / `Desktop notifications — off`, A `Notifications` |
| ⎋ | T `Sign out — invalidates this session on the homeserver`, A `Sign out` |
| Encryption/notification views `◀` | same `Back to chats` |
| Any avatar square | T = the label it was drawn for (room or member name, MXID) |
| Room-list name / invite second line | T = the text itself |
| Room-list 🔒 / header 🔒 | T `End-to-end encrypted` or `End-to-end encrypted — this device can't read it yet` (warn) |
| Room-list unread badge | A `<n> unread` |
| Rail | A (landmark) `Recent chats`; square same `<name>` or `<name> — <n> unread`; invite square same `1 invitation — show` / `<n> invitations — show` |
| Header room avatar | same `View this chat's picture` when the room has one, else none (disabled) |
| Header thread tag 🧵 | T `You are in a thread`, A `Thread` |
| Header name | T `<room name>` or `Thread in <room name>` (room id when unknown) |
| Header 🧵 | same `Threads in this chat` / `Threads in this chat — <n> unread` |
| Header 🖼 | T `Pictures & files shared in this chat`, A `Pictures and files shared in this chat` |
| Header ℹ️ | same `About this chat` |
| 📎 | T `Send a file — or paste/drop one into the message box`, A `Send a file` |
| 😊 | same `Insert an emoji` |
| ➤ / ✓ | T `Send` / `Save the edit` |
| Context bar ✕ | same `Cancel` |
| Row `⋯` | same `Message actions` (menu popup) |
| `(edited)` | T `This message was edited` |
| Reply quote | T `In reply to <name>[: <text>]` / `That message isn't loaded yet` |
| Thread summary | T `Open thread — <n> unread` / `Open thread — you are in it` / `Open thread`; A `<count text>[, <n> unread]. Open thread.` |
| Reaction chip | T `<names, comma-separated> reacted with <key≤8>`; A `React <key>, <count>` or `Remove your reaction <key>, <count>` |
| Status ✓ | same `Sent` (on the gutter: T `Sent`) |
| Status readers | gutter T `Read by <names, comma-separated>`; `+<n>` T = remaining names one per line |
| Group header time / thread-list time | T = full local date-time (`toLocaleString`) |
| Undecryptable row | T = the failure code |
| Picture | T = file name |
| File chip | T `Save <name>` / `Play <name>` (`<name>` while downloading); A `Save <name>` / `Play <name>` |
| Code block `⧉` | same `Copy code` → `Copied` / `Couldn't copy` for 1.5 s |
| Message menu | A `Message actions` (menu); quick reaction same `React <emoji>`; `＋` same `React with any emoji` |
| User card | A = the member name |
| Mention list | A `People to mention` (listbox) |
| Emoji picker | A `Emoji picker` (dialog); search A `Search emoji`; cell T = keywords, A = keywords or emoji |
| Media overview tile | T `<name> · <sender> · <relative time>` (failed: `<name> — couldn't load (click to retry)`); A `Open <name>` |
| Media overview file | T as tile; A `Save <name>` / `Play <name>` |
| Thread-list row | T `You are in this thread` / `Open thread` |
| Member row name, info name | T = the name |
| Attachment dialog | header ✕ T `Cancel (Esc)`; name T = file name; `To <room>` T = room name |
| Lightbox `Couldn't copy` | T = the clipboard error text |

---

## 4. State machines and ordering rules

### 4.1 Boot (client.ts:81-202, store.ts:457-491)

1. Derive namespace `ns` (§5.1) and DB prefix `pa-mx-crypto:<ns>`.
2. Acquire exclusive non-waiting lock named by the prefix → refused: state `locked-out`, status
   `offline`, stop.
3. Drain pending wipes; if any still-failing name starts with the prefix → `wipe-pending`, release
   lock, stop.
4. Create client (base URL, token, user id, device id, `Authorization` header, in-memory sync store).
5. Phase label `Starting encryption…`; open crypto store (persistent with storage key → memory →
   `failed`). Crypto must exist before the first `/sync` because to-device key traffic arrives on it.
6. Attach crypto facade; set "do not blacklist unverified devices".
7. Start the client: `GET /_matrix/client/versions` and thread-support decision (MATRIX-102), then
   sync (MATRIX-21). Listeners are wired only after `startClient` has resolved (store.ts:485-490).
   Status `connecting` → `syncing` (until first Prepared); the phase label is cleared when boot
   returns, so the strip reads `Connecting…` until the first sync-state event.
8. In parallel after attach: `refresh()` crypto state, then `checkKeyBackupAndEnable()` then
   `refresh()` again (ignored if destroyed meanwhile).

A boot state other than `ok` gates the UI to the login view showing the boot message (MATRIX-18-20).

### 4.2 Sync status (store.ts:697-722)

Before the first `PREPARED`: always `syncing`. `PREPARED`/`SYNCING` → `connected` (sets
`everPrepared`). `RECONNECTING`/`CATCHUP`/`ERROR` → `reconnecting` (an `M_UNKNOWN_TOKEN` marks the token
dead). `STOPPED` → `signedout` only while wiping, else unchanged. Every sync event also re-emits the
rooms signal and announces new invites (§4.7).

### 4.3 Signals and coalescing (store.ts:784-808)

The store exposes `status`, `rooms`, `timeline(roomId)`, `typing(roomId)`, `loggedOut{expired,soft}`,
`crypto`, `secretRequest`. `rooms` and `timeline` are coalesced: any number of triggers within one
event-loop turn produce one `rooms` and one `timeline` per dirty room, after the current task.
Triggers: rooms ← new/deleted room, name, my membership, room state, `m.direct`, timeline events,
replacements, decryption, unread changes, thread new/update, sync state. timeline ← timeline events,
timeline reset, local echo updates, redactions, replacements, receipts, decryption, thread changes,
pagination start/finish. Handlers in the panel (MatrixUI.ts:436-499):

- `status` → repaint the connection strip (MATRIX-22, incl. the boot-gate check that may switch to
  the login view) and the room list if on top (its skeleton rows depend on the status).
- `rooms` → report unread (MATRIX-04); repaint list if on top; repaint room view if a room/members
  frame is on top (new rooms get their names); repaint info if on top; refresh open mention list.
- `timeline(r)` for the open room → repaint room view / media / threads list (whichever is on top);
  refresh open mention list.
- `typing(r)` for the open room with room view on top → repaint typing strip only.
- `crypto` → repaint strip; encryption view; open room view.
- `secretRequest` → push encryption view, note passphrase availability, focus unlock.

### 4.4 Crypto state (crypto.ts:311-389)

```
no client/crypto            -> unavailable
memory-only store           -> memory-only
GET default 4S key id fails -> unknown        (aborts silently if destroyed during the request)
no default key              -> never-set-up
key cached in memory        -> ready
backup decryption key in store -> ready       (unlocked on an earlier launch)
otherwise                   -> locked
unlock(): -> unlocking -> ready | wrong-key | locked (on check exception)
secret request (uncached)   -> locked
```

Notes: `refresh()` reports `memory-only` regardless of 4S status, while a successful `unlock()` sets
`ready` directly (until the next `refresh()`). In `memory-only` the encryption view's RECOVERY group
shows none of its panels (not unknown/never-set-up/locked/ready) — only the memory-storage banner —
so an unlock is reachable there only through a secret request (MATRIX-25). The 🔐 attention marker
is on for every state except `ready`; rooms show the unlock notice only for `locked`.

### 4.5 Logout / wipe (storage.ts:257-300, store.ts:2418-2480)

Manual: guard `wiping`; stop client & listeners (drop pending notifications); `POST /logout`
(skip if token dead; race against 5 s); then wipe: **(1) delete storage key first**, (2) delete session
record, (3) clear `pa-mx-view` and every `pa-mx-draft:*`, (4) delete DB names
`<prefix>::matrix-sdk-crypto` and `<prefix>::matrix-sdk-crypto-meta` plus any existing DB whose name
starts with the prefix (where enumerable), each with a 3 s timeout (blocked = failed), (5) failed names
are merged into `pa-mx-wipe-pending`; then `clearStores`; if the wipe had failures, retry the pending
list once and report only this namespace's still-failing names; release lock; zero secrets; status
`signedout`; emit `loggedOut{expired:false, soft:false}`. Remote hard logout = same without step
`/logout`, emitting `expired:true`. Soft logout: emit `{expired:true, soft:true}` only; the panel
clears the session record and tears down without wiping.

### 4.6 Notification pipeline (store.ts:559-574,615-630,840-894, notify.ts:175-289)

```
live timeline event (not back-pagination, liveEvent true)
  -> not everPrepared? drop
  -> being decrypted OR type still m.room.encrypted? park id in awaitingDecrypt (cap 500) and stop
  -> decryption failure? drop
  -> no id/sender, own, type != m.room.message, redacted, my membership != join? drop
  -> push actions (recalculated if this came from the decrypted path).notify != true? drop
  -> notifier.consider({eventId, roomId, roomName, isDm, senderName, isHighlight, preview=body, kind})
Decrypted event whose id was parked -> remove from park -> same checks with recalculate=true
consider: seen? drop; remember (FIFO 500); prefs.enabled? ; engaged = panelOpen && appFocused;
  engaged && openRoom == room -> drop; engaged && !highlight && !dm -> drop;
  add to pending[room] (count, senders, last*, anyHighlight); arm a 1.2 s timer if none
timer -> flush: for each pending room send(title, bodyFor(...)) with showBody read at flush time
```

The park is a plain set with a hard cap (store.ts:856): while it holds 500 ids a further ciphertext
event is **not parked at all** (no eviction), so it can never notify. Parked ids are removed only
when the event decrypts or on stop; an event that never decrypts stays until then.

`appFocused` = document visible AND window has focus; `panelOpen` = window docked open; open room =
the room whose view is open (not the thread). Stop/sign-out drops pending (never flushes) and clears
the park and invite queue.

### 4.7 Invites (store.ts:526-537,911-928)

On my membership becoming `invite` (from anything else) after `everPrepared`, the room id is queued;
any other transition removes it. After each sync event the queue is drained: rooms still `invite` are
announced (MATRIX-92) with the room name computed by then.

### 4.8 Read receipts (store.ts:1640-1754)

```
render at bottom & visible -> sendReadUpTo(key = roomId | rootId)
  if no target id: return; (re)start 1 s timer for key
timer: target = newest (re-read now)
  lastSent[key] == target -> clear local counts if target still newest; done
  else POST receipt (thread_id per §3.3)            -- not awaited before the next line
       key == roomId -> POST read_markers {m.fully_read: target} at once, in parallel; errors ignored
       receipt success (same client) -> lastSent[key]=target, clear counts if target still newest
       receipt failure -> nothing (the next render retries)
```

"Newest" for `key == roomId` is the last event of the room's live timeline whatever its type; for a
thread it is the newest thread event that is the root or has an `m.thread` relation. A pending
(unsent) target is never chosen because pending events are not in either list. The SDK also records
a local-echo receipt for our own user when POSTing (not displayed, MATRIX-52). `thread_id` is
always sent (the client is created with thread support), but its **value comes from the target
event, not from the view** (`threadIdForReceipt`, SDK:client.js:6986-7000): the main timeline's
target is always `main`; a thread view's target is its newest `m.thread`-related event → the root
id, **except** when no such reply is loaded and the target is the root itself → `main`, i.e. a
main-timeline receipt on the root. `lastSent[rootId]` and the local count clearing for that thread
still happen in that case. Timers and `lastSent` are cleared on stop.
"Clear counts" sets the room's (or thread's) total and highlight notification counts to 0 locally,
only if they are > 0 (store.ts:1682-1700).

### 4.9 Navigation and room open (MatrixUI.ts:691-868)

`openRoomView(r)`: stack = [rooms, room r]; close thread; timeline reset (drop rows, pin bottom);
hide upload status; close menus; drop reply/edit; `store.openRoom(r)` (withdraw typing in a different
room, set open room, paginate one page if ≤ 1 event); start 60 s refresh; render; load draft; focus
composer. `openThreadView(root)` (from a room or the threads list): save draft; pop a thread frame if
on one; push room frame with thread; reset timeline; drop reply/edit; `store.openThread` (create the
thread if unknown and the root is loaded; paginate one page if ≤ 1 event); render; load draft; focus.
Back from a thread frame: save draft, close thread, reset timeline, load room draft. Back from a room:
save draft, close thread/room, stop refresh, drop composer context. Every render persists the top frame.

### 4.10 Timeline render (timeline.ts:1339-1484)

1. Consume pin; `keepBottom` = at bottom or pinned; else capture anchor (first row whose bottom is
   below the viewport top, with its key and offset).
2. Top element per MATRIX-51.
3. Filter renderable; apply the 400-row window (MATRIX-50).
4. Notice slot (crypto warning).
5. Sent-check target (MATRIX-52).
6. Build day separators and groups; reuse rows by key: an echo's transaction id
   (`unsigned.transaction_id` or local txn) first, then event id, else new row keyed `txnId ?? eventId`;
   a row found by txn id is re-keyed to the event id. Set status gutter on every row.
7. Remove rows not in this render. Empty message (MATRIX-51).
8. Restore: pinned → scroll to bottom; else restore anchor. Re-check auto-pagination.

Row state that must survive re-renders: focus, text selection, retry/action links, image load state,
file download state, open-menu/flash markers, reaction chip focus (refocus same key, else the row's ⋯).

### 4.11 Attachment send (MatrixUI.ts:2671-2742, store.ts:2148-2174)

Capture room+thread → gates → confirm dialog (await) → re-check store & not uploading → uploading=true,
📎 disabled, status line, pin bottom (if still there) → `uploadAttachment` (size cap → read bytes →
sniff → encrypt if room encrypted → upload with progress) → send message (failure becomes a failed
echo, not an error) → pin again (if still there), hide status. Upload errors (display-ready) shown in
the status line: `The homeserver rejected that <picture|file> as too large.` (M_TOO_LARGE), `The
homeserver won't accept uploads from this account.` (M_FORBIDDEN), `Couldn't reach the homeserver to
upload that <…>.` (network), else the normalised error's own message — the homeserver's `error`
text, else the SDK/HTTP message — **not** the MATRIX-13 mapping (media.ts:832-843); an empty
message falls back to `Couldn't send that file.`. Pre-upload refusals from the media layer (picture >
16 MiB after sniffing: `That picture is too big (limit 16 MB).`) appear there too. A failure of the
**send** step after a successful upload is not shown in the status line (the status hides as on
success) — it surfaces only as the failed echo row.

### 4.12 Media load per row (timeline.ts:604-700)

`idle → loading → ok | error`; a repaint with the same mxc never restarts a load; a resolved load for
a row that now shows a different mxc is discarded; click on `error` retries (forced); `ok` + decode
error → `error` with the format message.

---

## 5. Persistent data

### 5.1 Keys and formats (Electron build)

| Store | Key | Value | Lifetime | Source |
|---|---|---|---|---|
| localStorage | `pa-mx:<paUserId or _>` | JSON `{"hsBaseUrl","hsOrigin","userId","deviceId","accessToken","savedAt"(ms epoch)}`; all strings except `savedAt` number | until logout | session.ts:176-212 |
| localStorage | `pa-mx-ck:<ns>` | base64 of 32 random bytes (crypto store key) | deleted first on wipe | storage.ts:80-111 |
| localStorage | `pa-mx-nsgen:<paUserId or _>` | decimal integer ≥ 0 (default 0), read with `parseInt(…, 10)` (leading digits win: `3x` → 3; negative/NaN → 0) | bumped by Start fresh | storage.ts:36-44,117-125 |
| localStorage | `pa-mx-wipe-pending` | JSON array of DB names | until deleted | storage.ts:127-146 |
| localStorage | `pa-mx-notify`, `pa-mx-notify-body`, `pa-mx-send-typing` | `'1'`/`'0'`; defaults 1, 0, 1 apply only when the key is **absent**; any present value other than `'1'` reads as off. Global — not namespaced by `paUserId` | device-scoped; not wiped | storage.ts:148-197 |
| localStorage | `pa-mx-emoji-recent` | JSON array of ≤ 16 strings | forever | emojiPicker.ts:38-62 |
| localStorage | `pa-mx-win-w`, `pa-mx-win-open` | px width; `'1'`/`'0'` | host | ui/dockWindow.ts:47 |
| sessionStorage | `pa-mx-view` | JSON `{"view","roomId"?,"threadId"?}` | app session; wiped on logout | MatrixUI.ts:563-603 |
| sessionStorage | `pa-mx-draft:<roomId>` / `pa-mx-draft:<roomId>:<threadId>` | raw draft text (removed when empty) | app session; wiped on logout | MatrixUI.ts:2185-2228 |
| IndexedDB | `pa-mx-crypto:<ns>::matrix-sdk-crypto`, `…::matrix-sdk-crypto-meta` | rust-crypto store, encrypted with `pa-mx-ck:<ns>` | until wipe | storage.ts:58-65 |

`ns` = `[paUserId || '_', hsOrigin, mxUserId, String(nsgen)]` each `encodeURIComponent`-ed, joined with
`|` (storage.ts:52-56). Sync state, room state and timelines are **not** persisted (memory store).
Secrets in memory only: unlocked 4S key cache (zeroed on destroy). Never persisted: passwords,
recovery key/phrase, passphrases.

`storedSessionUserIds()` lists every localStorage key starting `pa-mx:` (colon), which cannot collide
with the `pa-mx-…` keys (sessionProbe.ts:45-57).

### 5.2 Native mapping (requirements, not implementation)

- Keep the same logical records and the same namespace derivation so behaviour (Start fresh,
  wipe-pending, per-pixel-user separation, device-scoped prefs) is identical. Physical storage under
  the platform data directory; per-viewer "session" breadcrumbs (`pa-mx-view`, drafts) must survive
  zone travel but not an app restart (Electron sessionStorage semantics: per window, cleared on quit).
- The wipe ordering (storage key destroyed before the store files) is a security property: a store
  that survives a failed wipe must be undecryptable.
- Electron data is in Chromium's profile (LevelDB localStorage, IndexedDB). There is no supported way
  to carry the rust-crypto store over; a native client starts as a **new device** (fresh login). It
  must not reuse the Electron device id (it would present changed keys under a stable id).
- The access token was stored in plaintext localStorage; a native store may protect it better (OS
  keychain) without changing behaviour.

---

## 6. Edge cases and error handling the current client actually has

### 6.1 Login/session
- Discovery returning an `http://` non-local `base_url` produces the HTTPS error even though the
  typed URL was fine (session.ts:94).
- Login user field is not trimmed; password not trimmed.
- A stored session with any field of the wrong type is silently ignored (login screen).
- Storage write failures (private mode/quota) are swallowed: session does not survive reload;
  storage key regenerated each run (behaves like memory-only on the next launch).
- `/logout` failures and timeouts are ignored; the wipe always runs.
- Logout while the token is known dead skips `/logout`.
- Wipe failures surface only as the sticky banner; the next boot retries and may refuse with
  `wipe-pending`.
- Soft logout, then the app is restarted before re-login: the carried device id is gone (memory
  only, MATRIX-14) and the session record was already deleted, so the login mints a **new** device
  while the namespace `[paUserId, hsOrigin, mxUserId, nsgen]` is unchanged and still holds the old
  device's rust-crypto store. Opening a store for a different device is expected to fail in
  `initRustCrypto`, which drops the client to the memory-only fallback with the MATRIX-20 warning
  (not reproduced live — record it in the §8.2 recording); the old store is never wiped. Soft
  logout followed by a login as a *different* Matrix account sends the previous account's
  `device_id`.
- Login with a successful but non-JSON response body throws a parse error (not a `MatrixError`),
  which MATRIX-13 words as the `Could not reach …` sentence.
- `normaliseHomeserverUrl` uses WHATWG URL parsing: the host is lower-cased and IDNA-encoded
  (punycode), a default port (`:443`, `:80`) is dropped, dot segments are resolved and the path
  percent-encoded before the one trailing `/` is stripped (`https://Example.org:443/` →
  `https://example.org`). A native port must use a WHATWG-conformant parser (e.g. the `url` crate)
  to keep `hsOrigin` — and with it the crypto namespace — identical.

### 6.2 Crypto
- `getDefaultKeyId` network error → `unknown` with `Couldn't check your recovery status.` + `Retry`;
  never misreported as `never-set-up`.
- Unlock with no broker pending fetches the default key itself; with a pending broker prefers the
  default key id if it is in the request, else the first requested key.
- Wrong key while a request is pending leaves the request open (another try possible).
- `setUpRecovery` never resets existing cross-signing and never replaces an existing backup.
- Store unreadable when checking for the backup key → reported `locked`.
- Device-list fetch failures produce empty fields / empty list (no error shown).
- Encrypted-room composer gating only on `unavailable`; `locked` rooms still send.

### 6.3 Timeline/sending
- Text send failures never throw to the UI; they become failed echo rows.
- Reaction toggle on my still-pending reaction does nothing.
- Edit target not loaded → thrown `That message is no longer loaded.`, **toasted as the
  `Could not reach …` sentence** (MATRIX-62, MATRIX-101).
- The composer has no length limit. A message whose event exceeds the homeserver's limit (65 536
  bytes per event in the spec) is refused by the server and becomes a failed echo with `Failed —
  Retry`; retrying fails the same way.
- Read receipts never target a pending event; refused receipts are retried on the next render.
- A receipt is only sent while the newest event is still the target when the timer fires.
- Reply to an event outside the loaded window → `missing` quote; clicking → toast.
- Thread opened for a root no longer loaded → `That message isn't loaded any more.`
- Pagination producing no renderable rows still re-arms auto-loading.
- 400-row cap: an anchor that disappeared (redacted) → newest window.
- Unknown `history_visibility` value → treated as default `shared` and labelled defaulted.
- Redacted topic → "no description".
- Attachment message with neither `url` nor `file` → `(this attachment has no address)`.
- Image `info.mimetype` outside the allow-list → downloaded but fails to decode → format message.
- Avatars that are not PNG/JPEG/GIF/WebP by magic bytes are refused (initials kept).
- Media download for content with no mxc → `This picture has no address.` / `This file has no
  address.` / `This video has no address.`; video with a non-playable type → `This client can't play
  that video format.`.
- Media resolved after sign-out → URL revoked, error `Signed out.`.
- One upload at a time; a second pick while uploading is refused with a status message.
- Multiple files picked/dropped → only the first is sent, with a warning in the dialog.
- A zero-byte "file" (often a dropped folder) shows `0 B` in the dialog and is sent as `m.file`.
- `createDm`/`existingDmWith` may return a room the client has but has left (a room in `m.direct`
  that is still in memory); opening it shows its (left) timeline.
- `searchUsers`: directory disabled/rate-limited errors are shown (not "No matches."); aborted or
  superseded searches return nothing.
- New-group alias is sent unvalidated; server errors surface as text.
- A failed edit is lost: the composer already went back to the stashed draft before the request
  (MATRIX-56); only the toast remains.
- A send error after a successful attachment upload is invisible in the status line; the failed
  echo row is the only trace (§4.11).
- The members list does not follow membership changes while it is open (MATRIX-84).
- The threads list re-fetches when it is reopened after another room's threads list was shown
  (single-slot cache, MATRIX-82).
- Reaction chips, quotes, summaries and media overview are computed only from loaded windows: a
  reaction or reply target outside them is invisible / `missing`.
- `existingDmWith` takes the first room in `m.direct[mxid]` that the client knows at all, including
  rooms whose membership is `leave` or `invite`.
- A message whose `body` is not a string previews as empty, and a thread reply with such a body
  previews as `🧵 ` alone.
- Room-list filter, `No rooms match "<term>".`: the term is the raw (untrimmed) input; matching is a
  plain lower-cased substring test on the resolved room name.

### 6.4 Notifications/read state quirks (reproduce unless the owner decides otherwise)
- With the docked window **closed** while a room is still "open" (it stays open across closing the
  window), arriving messages in that room cause a render whose hidden timeline reports "at bottom"
  (zero-size box), so read receipts are sent and the badge clears even though nobody saw them, while
  a notification for the same message still fires (panel not open). Source: MatrixUI.ts:2029-2034 with
  ui/dockWindow.ts:202 (`display:none`) and timeline.ts:1288-1290.
- Notification `preview` is the raw body including any reply fallback.
- Invites are announced regardless of push rules (`.m.rule.invite_for_me` assumed).
- Initial-sync backlog never notifies; reconnect backlog does, coalesced per room.

### 6.5 Boot/identity
- Two or more stored sessions and no server → Matrix stays disabled.
- Lock unavailable → warning, continues.
- Both crypto store attempts fail → `failed`, login view shows `Encryption unavailable — <reason>`.
- Identity changes after an offline start → full restart under the new identity.

---

## 7. Browser/Electron APIs the TypeScript depends on, and what they do for it

| API | Used for | Native replacement requirement |
|---|---|---|
| `fetch` + `AbortController`, `redirect:'error'`, `credentials:'omit'`, `referrerPolicy:'no-referrer'` | discovery, login, media | HTTPS client that refuses redirects for discovery/login, sends no cookies/Referer; TLS trust per OS |
| XMLHttpRequest (inside the SDK) | upload with progress | streaming upload with progress callback and inactivity timeout |
| matrix-js-sdk + `@matrix-org/matrix-sdk-crypto-wasm` (≈7.8 MB WASM) | sync, rooms, timelines, threads, receipts, push rules, Olm/Megolm, 4S, backup, cross-signing | `matrix-sdk` / `matrix-sdk-crypto` (Rust, same crypto codebase; crates.io shows 0.20.0 for both on 2026-11-26) or ruma + matrix-sdk-crypto; visible algorithms of §3.8 must be ported from JS, not taken from the Rust SDK's defaults |
| IndexedDB | encrypted crypto store | SQLite (or equivalent) crypto store keyed by the 32-byte storage key; database deletion with failure reporting |
| `localStorage` / `sessionStorage` | §5.1 | files/DB; session-scoped breadcrumbs |
| `navigator.locks` (Web Locks) | single writer per crypto store across tabs/windows | inter-process exclusive, non-blocking lock per store (lock file with `flock`/`LockFileEx`); a second native instance on the same store must get the `locked-out` refusal. (The Electron app keeps its own store in its own profile, so it never contends with the native one.) |
| `indexedDB.databases()` (Chrome only) | prefix sweep on wipe | directory listing of store files with the prefix |
| WebCrypto: `getRandomValues`, PBKDF2-SHA-512, AES-CTR (64-bit counter), HMAC-SHA-256, SHA-256 | key file, attachments, storage key | pure-Rust crypto crates (all-platform) |
| `DOMParser` (inert HTML) | formatted body sanitiser | HTML5 parser producing a tree (e.g. html5ever) — must not fetch or execute anything |
| `IntersectionObserver`, `ResizeObserver`, scroll metrics | infinite scroll, stick-to-bottom, anchor | equivalent in the native UI toolkit |
| Clipboard API (`writeText`, `ClipboardItem` image/png), `createImageBitmap` + canvas `toBlob` | copy text/image | OS clipboard text + image (PNG); re-encode JPEG/GIF to PNG (first frame) |
| `<img>` decoding (PNG, JPEG, GIF animated, WebP, APNG, BMP) | pictures, avatars | image decoders for the same set incl. GIF/APNG animation; no SVG |
| `<video>` (MP4/H.264, WebM, Ogg; Firefox via OS codecs) | playback | a video player or "open externally"; failure path required (§MATRIX-77) |
| `<a download>` + Electron save dialog | save file/picture/key export | native save dialog with suggested name |
| `<dialog>.showModal`, `confirmDialog`, `passwordPromptDialog` (host ui/dialog.ts) | confirmations, UIA password | modal dialogs |
| `<input type=file>`, `File.arrayBuffer/text`, drag & drop `DataTransfer`, paste `clipboardData` | attachments, key import, avatar | file picker, drop target, clipboard paste of files/images (nameless → `pasted.*`) |
| `document.hidden`, `visibilitychange`, `document.hasFocus()` | notification attention, receipts gate, time refresh | window visibility/occlusion + focus state |
| `online`/`offline` events | retry sync / Offline status | OS network reachability events (optional; must at least retry on reconnect) |
| `URL.createObjectURL`/`revokeObjectURL` | media handoff to `<img>`/`<video>`/download, revoked on sign-out | in-memory media cache bounded per session; zero/drop decrypted bytes on sign-out |
| `Intl.Collator`, `localeCompare`, `toLocaleString`, `Date` local time, `String.normalize('NFKD')` | sorting, tooltips, relative time, mention folding | ICU-equivalent collation (or documented approximation), local time zone, Unicode normalisation |
| `queueMicrotask` | coalescing signals | end-of-turn batching in the event loop |
| Electron `Notification` via IPC (main truncates 120/500) | desktop notifications | OS notifications (libnotify/D-Bus, macOS UNUserNotification, Windows toast) with click-to-focus |
| Electron tray + `app.badgeCount` | unread badge | tray/dock badge |
| Electron `setWindowOpenHandler` | links open in the OS browser; `window.open` denied | open http(s)/mailto/etc. via the OS |
| CSS `dir="auto"` on remote text | bidi isolation of names/messages | bidi-aware text layout with per-string direction detection |

Regex engine: the TS relies on JS regex semantics including look-behind (`mentionTokenRe`) and
look-ahead (emphasis, mention end). Rust's `regex` crate has no look-around; use a backtracking
engine (`fancy-regex`) or hand-written scanners, and pin JS `\s`/`\w` semantics (§0 conventions).

---

## 8. Parity oracle

### 8.1 Golden fixtures from the TypeScript (pure functions, no network)

Record input → output tables by importing these modules under Node (tsx) with the JS SDK stubbed
where noted. Each needs edge cases from this document.

| Function | File | Fixture focus |
|---|---|---|
| `normaliseHomeserverUrl` | session.ts:36 | schemes, localhost variants, IPv6, ports, paths, query/fragment, trailing `/` |
| `describeError` + `MatrixError.from` | session.ts:224, types.ts:55-63 | each errcode, soft_logout, status 0; **every local status-0 text the TS throws** (`Cancelled.`, `That message is no longer loaded.`, `That file is not a PNG, JPEG or GIF.`, `M_BAD_INPUT`, …) to pin MATRIX-101; a plain `Error`, an `AbortError` |
| `toHtml`, `hasMarkup` (via toHtml null) | markdown.ts:172 | every block rule, nested emphasis, identifiers `a_b_c`, `2 * 3 * 4`, code with `**`, links with bad schemes, URLs with trailing punctuation, mentions with `_`/`*`, sentinels in input, CRLF |
| `mentionQueryAt`, `rankCandidates`, `mentionText`, `mentionTokenRe`, `findMentions`, `mentionHref`, `userIdFromPermalink` | mentions.ts | e-mail addresses, accents, CJK, `@Ann Lee` vs `@Ann`, code fences, encoded permalinks |
| `renderFormattedBody` (serialise output tree) | richHtml.ts:117 | each allowed/dropped tag, attributes, schemes, depth 33, 4001 nodes, `<img>`, `<mx-reply>`; run in jsdom/happy-dom with the same parser behaviour |
| `linkify`, `fmtRelative`, `fmtBytes`, `describeFile`, `messageActionsFor` | timeline.ts | boundaries 59 999/60 000 ms etc.; 999 499/999 500 B; fixed TZ (record TZ) |
| `stripReplyFallback`, `previewText`, `notifyKindOf`, `collectReactions` | store.ts (module-private: copy into a harness or export under test) | multi-line fallbacks, quote-only bodies, 80-unit truncation with surrogates |
| `MatrixNotifier` with injected `schedule` | notify.ts | all gates, coalescing, `bodyFor`, `clean`, invite wording |
| `encryptKeyFile`/`decryptKeyFile` | keyfile.ts | round trip, fixed salt/iv via seeded RNG, Element-produced file, all error kinds, rounds 0 / 2 000 001 |
| `encryptAttachment`/`decryptAttachment`, `sniffImage`, `sniffImageType`, `imageContentOf`, `fileContentOf`, `isPlayableVideo`, `declaredType`, `sanitizeFilename` | media.ts | padded/url-safe base64, hash mismatch, progressive JPEG, tiny/garbage files |
| `cryptoNamespace`, `cryptoDbNames` | storage.ts | ids with `|`, `%`, empty paUserId |
| `avatarTint`, `initialsOf` | matrixSkin.ts | non-ASCII seeds (UTF-16 units), sigils, emoji names |
| emoji search & `looksLikeEmoji` | emojiPicker.ts | queries, pasted emoji, ZWJ sequences |
| `buildExportFilename`, `fmtFingerprint`, `describeImportResult` | EncryptionUI.ts | |
| SDK room name / member name | SDK models | hero sets, counts, disambiguation, bidi names |
| `hostFromInput` (MatrixUI.ts:1193), `hostFromMxid`, `formatKb` (EncryptionUI.ts) | | error-host derivation per MATRIX-13; `formatKb` 0/1023/1024/1 048 576 |
| `pctFromProgress` (crypto.ts:146) | | Fetch stage, total 0, fractional results (string form) |
| `renderRail` selection (MatrixUI.ts:2068) | | 101 joined rooms with the open one 101st; invite square; hidden at < 2 |
| invite/room-row second lines (`inviteLine`), `infoMemberLine`, typing strip text | MatrixUI.ts | DM/non-DM, inviter equal to room name, 0/1/2/3 typists |

### 8.2 Wire recording (needs a homeserver)

There is no homeserver in this repository. Run one locally without system installs (e.g. a
Synapse virtualenv or a single-binary homeserver under `native/target/`), register two test users,
and record every HTTP request/response from both clients through a logging proxy. For each MATRIX item
with a wire effect compare: method, path, query, JSON body (key-order-insensitive), headers
(`Authorization`, `Content-Type`), and the absence of cookies/Referer. Required scenarios: login (and
SSO-only server), send text/markdown/mention/reply/edit/reaction/redaction, thread reply (fallback
`m.in_reply_to`), typing on/off cadence (timestamps), receipt + read marker with `thread_id`, upload
picture/file plain and encrypted, DM create + `m.direct`, accept/decline, join alias/id+via, group
create, profile avatar, logout, `/versions` + threads list (both `include` values, limit 30, only
once per room per run), soft logout → restart → re-login (device id, crypto-store outcome).

### 8.3 Interoperability checks against Element (Element Web on the same homeserver)

- Key file exported here imports in Element and vice versa.
- Encrypted picture/file sent here opens in Element ("Error decrypting image" is a failure), and
  Element attachments open here.
- Replies, edits (`(edited)`), reactions, threads (summary counts, thread unread), mentions (pills,
  highlight notifications) render correctly in both directions.
- Recovery set up here unlocks in Element; recovery set up in Element unlocks here (key and phrase).
- A reply sent here to an Element user, with and without an @-mention in the text: record whether
  Element highlights/notifies (documents the §3.4.1 consequence).
- Backup restored here decrypts history sent from Element.
- Element formatting sent to this client (spoiler, coloured text, custom emote, maths, room/event
  permalinks) renders as MATRIX-103 says — record each.
- Thread read state: open a thread here whose replies are not yet loaded and check in Element
  whether the receipt landed on `main` (§4.8) and the thread stays unread there.

### 8.4 Observable outputs to compare in UI-level tests, and open decisions

Observable: room list (order, tab counts, previews, badges), header texts, row texts per kind,
notification `(title, body)` calls with timestamps, unread values passed to the host, stored keys and
values (§5.1), clipboard contents, saved file names, error strings.

Open decisions/risks for the owner (no server change implied):
- Reproduce or fix the hidden-window read-receipt quirk (§6.4).
- DMs created unencrypted unless the server defaults otherwise (§3.3 note).
- Mapping Rust UTD reasons to the JS failure codes (§3.7.3) must be built and tested; some JS codes
  (`HISTORICAL_MESSAGE_*`) are SDK-level heuristics, not crypto-level reasons.
- The Rust SDK's own room/member display-name logic differs from matrix-js-sdk's; port the JS one.
- Every launch of the Electron client does a full initial sync (memory store); a native client that
  persists sync state must still suppress notifications until its first complete sync and must not
  re-announce invites already known.
- Replies and messages without member mentions carry no `m.mentions` (§3.4.1), so a plain reply
  does not highlight the replied-to author in Element: reproduce, or always send `m.mentions`
  (with the replied-to sender) as Element does. This is the one open item that changes another
  client's notifications.
- Unrounded progress percentages in the encryption view (`Importing… 33.33333333333333%`,
  MATRIX-27/29): reproduce verbatim or round — an observable difference, owner's call.
- Enter during IME composition sends the uncommitted text (MATRIX-100): recommended to fix (do not
  send while a preedit is active); it is not interoperability-relevant.
- Escape in the composer leaves focus on no panel element (MATRIX-100), contradicting MATRIX-06's
  rule; recommended to keep focus inside the panel (e.g. on the timeline) instead.
- The 60 s time refresh may run while the window is closed after a restored room open (MATRIX-48);
  the native client must not tick while hidden (MATRIX-99) — this changes nothing visible.
- Error-text collapse (MATRIX-13/101): locally worded errors (`Cancelled.`, `That message is no
  longer loaded.`, the profile-picture refusals, the join bad-input hint) are shown as the CORS
  sentence, and every `M_FORBIDDEN` outside login and join reads `Wrong user name or password.`.
  Reproducing it is byte-faithful but misleading; fixing it (route status-0 *local* errors to their
  own message, word `M_FORBIDDEN` per action) changes only this client's own screen — owner's call,
  and it must be decided once for all MATRIX-101 surfaces, not per string.
- Soft-logout re-login across a restart (MATRIX-14, §6.1) mints a new device on top of the old
  device's crypto store. A native port should persist the soft-logout device id with the session
  namespace (or wipe the namespace when a different device id is issued) — owner's call; it is not
  wire-visible to other clients beyond the new device appearing.
- Spoilers are shown in the clear (MATRIX-103). Hiding them is a presentation change with no
  wire effect.
