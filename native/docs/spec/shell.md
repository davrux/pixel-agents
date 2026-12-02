# Spec: Desktop shell and time tracking

Status: written 2026-11-26 from the TypeScript in `desktop/src/`, `desktop/electron-builder.yml`,
`client/src/timetracking/`, `client/src/desktop/` and the server's `workStatus` / `/timetracking/config`
surface. Everything quoted is `file:line` against the tree at that date. Where this document states a
fact about Electron/Chromium that is not visible in the repository, it is marked **[external]** and has
not been verified against this code; section 9 lists them.

Revised the same day by a completeness review against `desktop/src/`, `client/src/timetracking/`,
`client/src/desktop/` and `desktop/electron-builder.yml`: SHELL-54..60, sections 3.11-3.14, 4.8.1, 4.11,
E20-E24, U5-U7, F-15/F-16, O-08/O-09, Q-07..Q-09, P-08..P-10 were added, and SHELL-32, the per-booking
message count (4.8) and the first-report path (4.1, 4.9) were corrected. No existing ID was renumbered.

The native client is a second client. The server and `PROTOCOL_VERSION` are the fixed contract. Nothing
in this document requires a server change.

---

## 1. Purpose and boundaries

### 1.1 What "the shell" is

The Electron main process (`desktop/src/*`) is everything around the page: the window and its
lifecycle, one process per user, the tray, OS notifications, the unread badge, the TLS trust store, the
bearer-token and server-URL persistence, the screen-capture source choice, the updater, and the
TimeTracking integration (credential, third-party HTTP, poller). The renderer reaches all of it through
one typed bridge, `window.pixelDesktop` (`desktop/src/ipc.ts:316-366`, `preload.ts:36-92`).

In the native client there is no renderer and no IPC boundary, but the **bridge is still the contract**:
each bridge method below is a behaviour the rest of the native client calls in process, and the
native version must answer the same questions with the same results.

### 1.2 In scope

- Window lifecycle, single instance, close-to-tray, quit (SHELL-01..11).
- Persistence in the userData directory and its formats (SHELL-12..16, section 5).
- Tray, unread badge, notifications (SHELL-17..24).
- Screen-share source selection (SHELL-25).
- Updater (SHELL-26..32).
- TimeTracking: settings, secrets, HTTP client, status derivation, bookings, poller, clock UI behaviour,
  and the one-word status forwarded to the server (SHELL-33..49).
- Packaging identity (SHELL-50..52) and the desktop boot flow's use of the shell (SHELL-53).
- Added by the completeness review: attention query (SHELL-54), liveness while hidden (SHELL-55),
  permission posture (SHELL-56), updater consumers (SHELL-57), desktop-only HUD controls (SHELL-58),
  window identity (SHELL-59), certificate-trust scope (SHELL-60).

### 1.3 Out of scope (owned by other specs, referenced only where they touch the shell)

- Mumble: `desktop/src/mumble/*`, channels `mumble*`. The shell only owns the tray's mirror of the voice
  state (SHELL-22) and the shared trust store (SHELL-16). Mumble's own files (`mumble.json`,
  `mumble-secrets.bin`) are listed in section 5 so nothing is overlooked, but their formats belong to the
  voice spec.
- The Matrix client that computes the unread count and the notification text (`client/src/matrix/*`).
  The shell receives a number and `{title, body, silent}`.
- Sign-in screens, `/desktop/token`, `/desktop/signout`, the connection screen. SHELL-53 states only
  what they require from the shell.
- The version gate's protocol comparison (`client/src/ui/versionGate.ts`) and the Settings panel's
  "Check for updates" button (`OfficeScene.ts:4944-5000`). SHELL-26..32 state what the updater must
  answer; SHELL-57 lists all three updater consumers, because one of them checks without a click.
- Rendering, the room, wire schemas.

### 1.4 Hard constraints inherited from the task

- The native client reads the Electron userData directory **read-only** and never writes into it
  (section 5.6). It keeps its own state in its own directory.
- It must not point its updater at the Electron release feed (SHELL-26).
- Platform-specific code is cfg-gated behind a trait; Windows must remain possible. Linux and macOS are
  first. Every behaviour below names what is platform-specific.

---

## 2. Feature inventory

Each ID is stable and is cited by the later sections. "Wire-visible" means something outside this
process (server, TimeTracking install, update feed, OS bus) can observe it.

### Window and process lifecycle

| ID | Behaviour |
|---|---|
| SHELL-01 | App identity: display name `Pixel Agents`; data directory name `pixel-agents` (constant, not derived from the name); app id `org.pixelagents.desktop`; Linux executable `pixel-agents`; desktop file `pixel-agents.desktop`. |
| SHELL-02 | userData location: `<appData>/pixel-agents`. A legacy `<appData>/@pixel/desktop` is migrated by the Electron app on first run. The native client never migrates or writes either. |
| SHELL-03 | Single instance per user. A second launch does not open a second window; it asks the first to reveal its window, then exits. |
| SHELL-04 | Main window: 1280x800, background `#14161c`, no application menu bar, no remembered size or position, no minimum size, resizable, no explicit `title` or `icon` option (title comes from the page: `pixel-agents · MetroCity`, `client/index.html:7`; see SHELL-59), created once at ready, re-created on demand if it no longer exists. |
| SHELL-05 | Start-up order (what waits for what), see 4.1. |
| SHELL-06 | `reveal`: the single way back to the window (tray Show, tray click, second launch, macOS activate): recreate if gone, restore if minimised, show if hidden, focus. |
| SHELL-07 | Close-to-tray: when enabled, every route to closing the window hides it instead; default off; forced off when there is no tray or the session bus says nothing draws one; never intercepts a real quit. |
| SHELL-08 | Quit semantics: window-all-closed quits except on macOS; `Quit` quits outright; quit sets `quitting` first, then tears down voice, the TimeTracking poller and the tray. |
| SHELL-09 | macOS: dock/launcher activation reveals the window (also re-creates it after it was closed while the app kept running). |
| SHELL-10 | Navigation allow-list: the page may navigate only inside its own bundle origin; any `http:`/`https:` link opened by the page or by a blocked navigation goes to the system browser; everything else is dropped. |
| SHELL-11 | Window-control bridge calls: `closeWindow` (same path as the titlebar close, so it honours close-to-tray), `reload` (reload the current document), `toggleDevTools`. |

### Persistence and trust

| ID | Behaviour |
|---|---|
| SHELL-12 | `pixel-config.json`: `{serverUrl?, closeToTray?}`, per-field validation, serialised read-modify-write, `undefined` removes a key. Bridge: `getServerUrl`, `setServerUrl`, `clearServerUrl`. |
| SHELL-13 | Bearer token at rest in `pixel-token.bin` as OS-keystore ciphertext; never plaintext; unreadable means absent. Bridge: `getToken`, `setToken` (throws without a keystore), `clearToken`. |
| SHELL-14 | `keychainAvailable`: whether the keystore can encrypt right now. |
| SHELL-15 | `probeServer(url)`: reachability of `/health` performed by the shell, true only for a 2xx. |
| SHELL-16 | TLS trust on first use: per host and certificate fingerprint, a native warning dialog, persisted in `trusted-certs.json`, shared with Mumble. |

### Tray, badge, notifications

| ID | Behaviour |
|---|---|
| SHELL-17 | Tray icon with two images (idle, unread) and a tooltip. |
| SHELL-18 | Tray context menu: exact items, order, labels, enabled/checked rules. |
| SHELL-19 | Tray click (Windows, macOS) reveals the window; on Linux the click opens the menu instead. **[external]** On macOS a tray that has a context menu set opens that menu on a left click; whether `click` still fires there is unverified (P-08), so on macOS "Show Pixel Agents" in the menu and the dock (`activate`) are the reliable ways back. No `double-click` or `right-click` handler exists. |
| SHELL-20 | Tray availability probe on Linux (`StatusNotifierWatcher`) and the rule that forces close-to-tray off. |
| SHELL-21 | Unread count: normalisation, change-detection, tray icon/tooltip/menu line, dock badge. |
| SHELL-22 | Tray mic/deafen items mirror renderer-reported voice state; clicks only ask the renderer. |
| SHELL-23 | `notify`: validation, truncation, silent flag, "no service means no-op". |
| SHELL-24 | Notification click: restore, show, focus the owning window. |
| SHELL-25 | Screen-share source choice: explicit pick, one-shot consumption, default `screen:` source, deny when none. The explicit `pickScreenSource()` is **never called by the client** (grep over `client/src`: only the declaration in `bridge.ts`), so in practice only the default rule (first `screen:` source, else first source) is exercised. |

### Updater

| ID | Behaviour |
|---|---|
| SHELL-26 | Support matrix: who may self-update, with the exact `unsupported` reasons. Feed identity and channel. |
| SHELL-27 | `updates.check()` result shapes and the wording of the one German string. |
| SHELL-28 | `updates.download()` result shape; requires a prior successful check. |
| SHELL-29 | `updates.install()`: quit, install silently, relaunch. |
| SHELL-30 | `updatesEvent` push: `progress`, `downloaded`, `error`. |
| SHELL-31 | Tray "Check for updates..." interactive flow with native dialogs and re-entry guard. |
| SHELL-32 | No periodic or boot-time check and no automatic download; `autoInstallOnAppQuit` for an already-downloaded update. **Correction:** "nothing checks by itself" is true of the shell but not of the app: the version gate issues one `check()` without a click when it detects a protocol mismatch where this build is (or may be) the older side (SHELL-57). |

### TimeTracking

| ID | Behaviour |
|---|---|
| SHELL-33 | `timetracking.json` settings: normalisation of the server address, username bounds, load/save rules. |
| SHELL-34 | `timetracking-secrets.bin`: the password, keystore-encrypted, replayable, cleared by `''`. |
| SHELL-35 | `getSettings` view: `hasPassword`, `keychainAvailable`, `configured`. |
| SHELL-36 | `setSettings`: exact validation order, save-before-verify, real login as the test, error texts. |
| SHELL-37 | `disconnect`: deletes both files, drops the session, publishes the empty snapshot, stops the poller. |
| SHELL-38 | Session: login, refresh-then-login fallback, expiry margin, 401 retry once, account id caching. |
| SHELL-39 | Status refresh: which two requests, how `WorkSnapshot` is derived, error handling that keeps the last good status. |
| SHELL-40 | `statusFromEntry`: entry to coarse `WorkStatus`. |
| SHELL-41 | `bookingForAction`: button to booking, and null (disabled) rules. |
| SHELL-42 | `book(action)`: the full booking sequence and its error messages. |
| SHELL-43 | Poller: 60 s, runs exactly while configured, unref'd, immediate first refresh. |
| SHELL-44 | `getStatus` cache rule. |
| SHELL-45 | Every refresh is pushed to every window on `ttStatusEvent`. |
| SHELL-46 | TimeTracking HTTP contract: endpoints, headers, bodies, query encoding, date formats, timeouts, caps. |
| SHELL-47 | Clock UI behaviour: three panel states, local ticking, busy state, settings view, suggestion. |
| SHELL-48 | The one thing that leaves the machine: `workStatus` room message, when it is sent, heartbeat, reconnect re-send, server TTL. |
| SHELL-49 | `GET /timetracking/config` address suggestion. |

### Packaging identity and boot

| ID | Behaviour |
|---|---|
| SHELL-50 | Package targets and artifact naming (what users download), platform trust posture. |
| SHELL-51 | Windows AppUserModelID. |
| SHELL-52 | Linux keystore backend forcing (`gnome-libsecret`). |
| SHELL-53 | Boot flow's contract with the shell: server URL, then token, then world; reauth and sign-out clear the token and reload. |

### Added by the completeness review (2026-11-26)

| ID | Behaviour |
|---|---|
| SHELL-54 | Attention query: the Matrix notifier asks "is the app focused" as `!document.hidden && document.hasFocus()` (`client/src/matrix/MatrixUI.ts:433`) and suppresses notifications for the room being read / ordinary chatter while the chat panel is open **and** the app is focused (`matrix/notify.ts:185-190`). The native shell must answer this from real window state: focused and not hidden/minimised. Hidden to tray, minimised, or no window counts as not focused. See 3.12. |
| SHELL-55 | Liveness while hidden: hiding (close-to-tray, "Hide to tray", minimise) only removes the window from view. The session keeps running — room connection, `workStatus` forwarding, the TimeTracking poller, Matrix sync (unread count and notifications), Mumble voice. Rendering may stop. On macOS after the window is *closed* (not hidden) the page is gone: nothing forwards `workStatus` (the server's 5-minute TTL then blanks it), the tray's unread count freezes at its last value, Mumble is torn down; only the shell-side TimeTracking poller keeps running. See 4.11. |
| SHELL-56 | Page permission posture: no `setPermissionRequestHandler`/`setPermissionCheckHandler` is installed, so **[external]** Electron grants the page's permission requests (microphone, camera, notifications, clipboard) without any in-app prompt. The only prompts are the OS's own (macOS TCC for microphone, camera and screen recording). The native client must show no permission prompt of its own and must carry the macOS usage-description keys the OS needs to ask at all (P-09). |
| SHELL-57 | Updater consumers, all three: the version-gate chip (one automatic `check()` on a `behind`/`unknown` protocol mismatch, then a click-driven check, download, install), the Settings panel's "Check for updates" (click only, confirms before download), and the tray item (SHELL-31, native dialogs). See 3.13. |
| SHELL-58 | Desktop-only HUD controls owned by the shell contract: the menubar's `🛠` (title `Toggle developer tools`, calls `toggleDevTools`) and `✕` (title `Close app`, class `pa-close`, calls `closeWindow`), appended after the `☰` menu only when `isDesktop()` (`OfficeScene.ts:3099-3114`); the sign-in screen also offers a DevTools toggle (`screens/signin.ts:611`). The time clock lives in a panel titled `Time Clock`, docked right (`OfficeScene.ts:3176-3185`). See 3.14. |
| SHELL-59 | Window identity on the desktop: title `pixel-agents · MetroCity` (page `<title>`; Electron has no `title` option here), Linux app_id / `WM_CLASS` derived from `desktopName` `pixel-agents.desktop` (**[external]**: Electron uses it as the Wayland app_id and X11 class `pixel-agents`), application icon `desktop/build/icon.png` 512x512 RGBA. Whether the native client reuses `pixel-agents` as its app_id (and therefore groups under the Electron `.desktop` entry) is Q-08. |
| SHELL-60 | Certificate-trust scope: the verify proc is installed on Chromium's default session, so it governs **every** connection the page makes — the Colyseus WebSocket, HTTP art and API fetches, `/timetracking/config`, the Matrix homeserver, LiveKit signalling (WSS), arcade content. A declined certificate is **not** remembered; the next connection that fails verification prompts again. See 3.6. |

---

## 3. Contracts

### 3.1 The bridge: names and semantics

Channel names are `pixelDesktop:<name>` (`ipc.ts:17-66`). All are invoke/handle (request/response)
except where marked. A native client has no wire here, but the **semantics** column is binding.

| Bridge call | Channel | Returns | Semantics (ref) |
|---|---|---|---|
| `getServerUrl()` | `getServerUrl` | `string \| null` | `config.serverUrl ?? null` (`main.ts:189-191`) |
| `setServerUrl(url)` | `setServerUrl` | void | merge `{serverUrl}`; no validation here (`main.ts:193-195`; the connection screen validates scheme+host before calling) |
| `clearServerUrl()` | `clearServerUrl` | void | remove only `serverUrl` key (`main.ts:200-202`) |
| `probeServer(url)` | `probeServer` | `boolean` | see SHELL-15. **The client never calls it** (grep over `client/src`: only the type declaration, `bridge.ts:232`); the connection screen probes `/health` itself. Implement for parity, low priority. |
| `getToken()` | `getToken` | `string \| null` | decrypt; any failure is `null` (`main.ts:277-290`) |
| `setToken(token)` | `setToken` | void, **rejects** | throws `safeStorage encryption unavailable; refusing to persist token in plaintext` when no keystore (`main.ts:294-300`) |
| `clearToken()` | `clearToken` | void | delete the file, no error if absent (`main.ts:302-304`) |
| `keychainAvailable()` | `keychainAvailable` | `boolean` | `safeStorage.isEncryptionAvailable()` (`main.ts:435`) |
| `pickScreenSource()` | `pickScreenSource` | `{id} \| null` | SHELL-25. **The client never calls it** either (only the declaration in `bridge.ts`); the display-media default is the live path. |
| `closeWindow()` | `closeWindow` | void | `BrowserWindow.fromWebContents(sender)?.close()` (`main.ts:437-439`) |
| `toggleDevTools()` | `toggleDevTools` | void | `event.sender.toggleDevTools()` (`main.ts:440-442`) |
| `reload()` | `reload` | void | `event.sender.reload()` (`main.ts:443-448`) |
| `notify(n)` | `notify` | void | SHELL-23 |
| `setUnreadCount(n)` | `setUnreadCount` | void | SHELL-21 |
| `timeTracking.getSettings()` | `ttGetSettings` | `TimeTrackingSettingsView` | SHELL-35 |
| `timeTracking.setSettings(patch)` | `ttSetSettings` | `{ok:true,view,displayName} \| {ok:false,error}` | SHELL-36 |
| `timeTracking.disconnect()` | `ttDisconnect` | `TimeTrackingSettingsView` | SHELL-37 |
| `timeTracking.getStatus()` | `ttGetStatus` | `WorkSnapshot` | SHELL-44 |
| `timeTracking.book(action)` | `ttBook` | `{ok:true,snapshot} \| {ok:false,error}` | SHELL-42 |
| `timeTracking.onStatus(cb)` | `ttStatusEvent` (main to renderer) | `WorkSnapshot` | SHELL-45 |
| `updates.check()` | `updatesCheck` | `UpdateCheckStatus` | SHELL-27 |
| `updates.download()` | `updatesDownload` | `{ok, error?}` | SHELL-28 |
| `updates.install()` | `updatesInstall` | void | SHELL-29 |
| `updates.onEvent(cb)` | `updatesEvent` (main to renderer) | `UpdateEvent` | SHELL-30 |

`PixelDesktopApi.isDesktop` is the literal `true` and marks the desktop build (`ipc.ts:322`); the
renderer's `timeTrackingApi()`/`updatesApi()` return `null` outside it (`bridge.ts:294-305`). A native
client is always "desktop", so the clock's "browser build" and "app too old" messages (SHELL-47) are
unreachable but must not be removed from a pixel-compatible UI port.

Bridge value types (`ipc.ts:217-261`):

```
WorkStatus  = '' | 'working' | 'break' | 'homeoffice' | 'trip' | 'away'
WorkAction  = 'start' | 'pause' | 'end'
TimeTrackingSettings       { baseUrl: string; username: string }
TimeTrackingSettingsView   TimeTrackingSettings + { hasPassword: bool; keychainAvailable: bool; configured: bool }
TimeTrackingSettingsPatch  Partial<TimeTrackingSettings> & { password?: string }   // '' clears, undefined keeps
WorkSnapshot {
  configured: bool
  status: WorkStatus
  runningSince: number | null      // epoch ms
  completedMs: number              // today's closed working time, ms
  can: { start: bool; pause: bool; end: bool }
  asOf: number                     // epoch ms, 0 = never fetched
  error: string | null
}
UpdateCheckStatus = {status:'available',version} | {status:'none',version}
                  | {status:'unsupported',reason} | {status:'error',error}
UpdateEvent       = {t:'progress',percent,transferredBytes,totalBytes} | {t:'downloaded',version} | {t:'error',message}
DesktopNotification { title: string; body: string; silent?: bool }
```

### 3.2 Constants (all of them)

| Constant | Value | Ref |
|---|---|---|
| App display name | `Pixel Agents` | `appPaths.ts:42` |
| userData dir name | `pixel-agents` | `userDataDir.ts:19` |
| Legacy dir | `<appData>/@pixel/desktop` | `userDataDir.ts:23` |
| App scheme / host | `app` / `bundle` (Electron only; no native analogue) | `main.ts:29-33` |
| Window size | 1280 x 800 | `main.ts:459-460` |
| Window background | `#14161c` | `main.ts:461` |
| webPreferences | contextIsolation true, nodeIntegration false, sandbox true, devTools true | `main.ts:462-470` |
| Config file | `pixel-config.json` | `main.ts:116` |
| Token file | `pixel-token.bin` | `main.ts:115` |
| Close-to-tray default | `false` | `main.ts:218` |
| Trust file | `trusted-certs.json` | `certTrust.ts:19` |
| Notification title cap | 120 UTF-16 code units | `main.ts:410` |
| Notification body cap | 500 UTF-16 code units | `main.ts:411` |
| Tray probe timeout | 2000 ms | `tray.ts:248` |
| Tray tooltip | idle `Pixel Agents`; unread `Pixel Agents — <label>` (em dash U+2014) | `tray.ts:199` |
| Tray images | `desktop/assets/tray.png`, `tray-unread.png` (32x32 RGBA), with `@2x` siblings (64x64 RGBA); generated by `desktop/build/gen-tray-icons.py` | `tray.ts:67-68`, `desktop/assets/` |
| App icon | `desktop/build/icon.png`, 512x512 RGBA (all three platforms; `.ico`/`.icns` derived by electron-builder) | `electron-builder.yml:105,117,137` |
| Window title | `pixel-agents · MetroCity` (U+00B7), from the page's `<title>` | `client/index.html:7` |
| Tray probe binary | `gdbus` (absent binary = `unknown`) | `tray.ts:284` |
| Matrix notification caps (sender side) | title 64, body 140 chars, `…` appended on truncation, coalesced 1200 ms per room | `client/src/matrix/notify.ts:101-107` |
| Updater cache dir | outside userData, chosen by electron-updater **[external]** | — |
| AUMID (Windows) | `org.pixelagents.desktop` | `main.ts:585` |
| Linux password store switch | `gnome-libsecret` | `main.ts:526` |
| TT settings file | `timetracking.json` | `settings.ts:22` |
| TT secrets file | `timetracking-secrets.bin` | `settings.ts:23` |
| TT base URL max length | 300 (raw), username max 200 | `settings.ts:48, 71, 83` |
| TT poll interval | 60 000 ms | `service.ts:48` |
| TT request timeout | 10 000 ms | `client.ts:24` |
| TT body cap | 2 097 152 bytes (2 MiB) | `client.ts:26` |
| TT access-token lifetime default | 300 s; renewed `max(30, expires_in - 30)` s after issue | `client.ts:199-203` |
| TT booking source | `APP` | `client.ts:30` |
| Clock repaint | 1000 ms | `TimeTrackingUI.ts:37` |
| Secret placeholder | `••••••••` (8 x U+2022) | `TimeTrackingUI.ts:35` |
| Server work-status TTL | 300 000 ms (5 min) | `server/src/rooms/SimRoom.ts:96` |
| Update feed | generic provider, `https://github.com/davrux/pixel-agents/releases/download/latest`, channel `latest` | `electron-builder.yml:58-67` |

### 3.3 Tray menu (SHELL-18), exact

Built fresh on every `render()` (`tray.ts:137-191`). Items in order:

1. Disabled label: `No new messages` (count <= 0), `1 new message`, or `<n> new messages` (`tray.ts:131-135`).
2. Separator.
3. **Only while `voice.connected`**: checkbox `Mute microphone`, `checked = !micOn`; checkbox
   `Silence everyone`, `checked = deafened`; separator. Click on either calls the hook that sends
   `mumbleCommand {action:'toggleMic'|'toggleDeafen'}` to the renderer (`main.ts:609-612`); the tray itself
   flips nothing.
4. `Show Pixel Agents` (reveal).
5. `Hide to tray` (hides the window; does not touch the preference).
6. Separator.
7. `Check for updates…` (U+2026) (SHELL-31).
8. Separator.
9. Checkbox `Close button hides to tray`, `checked = closeToTray` read at build time. Click: set the
   preference (persists, fire-and-forget), then **rebuild** the menu rather than trusting the item's own tick.
10. `Quit` (quit the app; `before-quit` sets `quitting`).

`render()` re-applies image, tooltip and menu together: image `tray-unread` when `unread > 0` else
`tray`; if the asset fails to decode, the image is left unchanged (`tray.ts:194-201`).

### 3.4 Notification contract (SHELL-23/24)

```
notify({title, body, silent}):
  if notifications unsupported on this platform: return              // main.ts:409
  title = String(title ?? '').slice(0, 120)                           // main.ts:410
  body  = String(body  ?? '').slice(0, 500)                           // main.ts:411
  if title == '' and body == '': return                               // main.ts:412
  show Notification{title, body, silent: (silent === true)}          // main.ts:413
  on click: if window gone: nothing; else restore if minimised, show, focus   // main.ts:414-419
```

`slice` counts UTF-16 code units and may split a surrogate pair; for exact parity the native cap is on
UTF-16 units, not scalar values. The senders already bound their text (Matrix: title 64, body 140 chars,
collapsed whitespace, `client/src/matrix/notify.ts:106-136`; Mumble join/leave: no cap), so the shell cap
is a backstop. The notification is attributed to the window of the *calling* web contents, falling back
to the main window (`main.ts:449-451`). It has no action buttons, no icon argument (the platform default
app icon is used), no urgency, no id and no replacement semantics.

Facts about the callers that bound what the native sink must handle:

- **Senders.** Exactly two: the Matrix notifier (`matrix/store.ts:368`, `send: (title, body) =>
  notifyDesktop(title, body)`) and Mumble's join/leave alerts (`voice/MumbleVoice.ts:1737,1744`, title
  `Mumble` or `Mumble · <channel>`, body one `<name> joined|left` per line joined with `\n` up to
  `ALERT_MAX_NAMES` = 4, else `<n> joined, <m> left`; coalesced 600 ms, `MumbleVoice.ts:70-72`). The body can therefore contain newlines; pass them
  through.
- **`silent` is never `true` today**: `notifyDesktop(title, body, silent = false)` (`bridge.ts:325`) and
  neither sender passes a third argument. Every current notification plays the platform sound. Keep the
  flag; it is part of the contract.
- **Focus gating happens in the sender, not here** (SHELL-54): the shell shows whatever it is asked to
  show, including while the window is focused.
- **[external]** On Linux the notification's `app_name` is the app name (`Pixel Agents`, set by
  `app.setName`). The `Notification` object is not retained after `show()`; whether Electron keeps the
  click handler alive until the user clicks is not verified here (P-10). A native implementation must
  keep the click route alive until the notification is dismissed or clicked.

### 3.5 Unread (SHELL-21)

```
setUnreadCount(count):
  next = Number.isFinite(count) ? max(0, floor(count)) : 0        // tray.ts:299
  if next == unread: return                                        // tray.ts:300
  unread = next
  render()                                                         // icon + tooltip + menu line
  app.badgeCount = unread                                          // tray.ts:309
```

Notes: a non-number (for example the string `"5"`) is not finite and becomes 0; `Infinity` and `NaN`
become 0; 2.9 becomes 2. The badge count is set even with no tray. `app.badgeCount` is a dock badge on
macOS; on Linux it only has an effect on Unity-API launchers and otherwise reads back 0 (comment at
`tray.ts:303-308`); Windows has a different mechanism that this code does not use (taskbar overlay is
**not** implemented). `setTrayUnread` is invoked even when no tray exists (`render()` returns early on
`!tray`, but `unread` and the badge still update).

The renderer's own HUD badge text is `n > 99 ? '99+' : String(n)` and hides at 0
(`OfficeScene.ts:1708-1710`); the tray shows the exact number.

Who reports, and when (`OfficeScene.ts:1694-1711`): `setMatrixUnread(n)` reports to the shell **before**
it looks for the HUD button, so a count that arrives before the HUD exists still reaches the tray, and an
identity change reports the reset to 0. The Matrix store syncs in the background whether or not the
chat panel was ever opened; a session with no Matrix client never reports and the tray stays at
`No new messages`. After a page reload (or a re-created window on macOS) the shell's `unread` survives
from the previous page until the new page reports; because of change detection, a new page reporting
the same number causes no redraw.

### 3.6 Certificate trust (SHELL-16)

Verify-proc logic for the page's own HTTPS/WSS traffic (`main.ts:250-272`):

```
if verificationResult == 'net::OK'          -> defer to the platform verdict (accept as valid)   [callback(-3)]
else if isTrusted(hostname, fingerprint)    -> accept                                            [callback(0)]
else ensureTrusted(window, {host, subject, issuer, fingerprint, because: verificationResult})
        accepted -> accept  [callback(0)]    declined -> reject [callback(-2)]
```

- Key is the **hostname only** (no port), compared as the string Chromium passes.
- Fingerprint string is Chromium's `certificate.fingerprint`: **[external]** `sha256/` followed by
  standard base64 (with padding) of the SHA-256 of the DER certificate. The store compares strings, so a
  native client must produce the identical form to honour an existing `trusted-certs.json`.
- Dialog (`certTrust.ts:84-108`): native message box, type warning, buttons `["Cancel","Trust and Connect"]`,
  `defaultId 0`, `cancelId 0`, title `Untrusted <what> certificate` (`what` defaults to `server`), message
  `Trust the certificate for <host>?`, detail exactly:

  ```
  <host> presented a certificate that is not trusted by the system[ (<because>)].

  Subject: <subject>
  Issuer:  <issuer>
  Fingerprint: <fingerprint>

  Only trust this if you recognize the <what>. The certificate will be remembered for this host; if it ever changes you will be asked again.
  ```

  Trust only if response index is 1; Enter, close or Cancel all decline.
- Concurrent requests for the same `host|fingerprint` share one dialog (`certTrust.ts:112-126`, map keyed
  `${host}|${fingerprint}`, entry removed when the decision settles). An accepted decision is remembered
  after the dialog resolves, once per waiter (idempotent set insert + one file write each).
- No negative cache (SHELL-60): a declined certificate is not recorded anywhere; the next connection
  that fails verification for that host asks again. A user who declines therefore sees the dialog again
  on the page's next reconnect attempt. **[external]** Chromium caches verification results for a while,
  so "next connection" is not necessarily "next request".
- Any verification failure is overridable, not only an unknown issuer: an expired certificate or a
  hostname mismatch also reaches the dialog, with `because` set to Chromium's error string (for example
  `net::ERR_CERT_AUTHORITY_INVALID`, `net::ERR_CERT_DATE_INVALID`, `net::ERR_CERT_COMMON_NAME_INVALID`)
  **[external: exact strings]**. The native verifier must offer the same override for the same classes
  and put its own reason text in the parenthesis.
- The dialog is parented to the main window when one exists, else free-standing (`ensureTrusted(getWindow(), …)`).
- Which connections it covers (SHELL-60): everything on Chromium's default session — the room WebSocket,
  every HTTP fetch the page makes (art, API, `/timetracking/config`, `/desktop/*`), the Matrix
  homeserver, LiveKit signalling and arcade content. WebRTC media (DTLS) is not certificate-verified by
  this proc. The native client must route **every** HTTP and WebSocket client it owns through one
  verifier that consults this store.
- Scope limit: this covers Chromium's stack only. TimeTracking and `probeServer` use Node `fetch` in the
  main process, which **does not** consult this store (section 6, TT-E8). Mumble's `tls` socket checks the
  store itself and sets `rejectUnauthorized: false` (`mumble/session.ts:132-143`), which is the voice
  spec's concern.

### 3.7 TimeTracking HTTP contract (SHELL-46)

Vendor: Herrmann & Lenz TimeTracking REST API v2.29.8 (`client.ts:2`). Only "my" endpoints.

Common request behaviour (`client.ts:101-133`):

- URL = `<baseUrl><path>`, then each query pair added with `URLSearchParams.set` (so the query is
  `application/x-www-form-urlencoded`: space as `+`, and `:` `+` `[` `]` `/` percent-encoded as `%3A %2B %5B %5D %2F`).
  Keys are set in insertion order; a repeated key would overwrite, none repeat.
- Headers: `Accept: application/json`; `Content-Type: application/json` **only when a body is present**;
  `Authorization: Bearer <token>` only when a token is supplied.
- Body: `JSON.stringify(body)`, keys in the order listed below, no pretty-printing.
- Timeout 10 s for the whole request (headers + body read is **not** covered after the fetch resolves;
  `AbortSignal.timeout` aborts the fetch, and the abort also cancels the body stream while it is being
  read in Node's fetch; treat the 10 s as total).
- No retry, no proxy handling, no custom CA store, redirects followed by the platform fetch default.
- Status mapping: network/abort/TLS failure -> kind `network` (message = underlying message or
  `request failed`); 401 -> `auth` (`not authorized`, 401); 403 -> `forbidden` (`missing permission`, 403);
  any other non-2xx -> `http` (`HTTP <status>`, status); 2xx with empty/whitespace body -> `null`;
  non-JSON -> `malformed` (`response was not JSON`); `Content-Length` > 2 MiB or text length > 2 MiB ->
  `malformed` (`response too large`). The cap on the text uses UTF-16 length, not bytes.

Endpoints:

| Function | Method, path | Query | Body (in order) | Parsed result |
|---|---|---|---|---|
| authorize | `POST /api/auth/authorize` | none | `{grant_type:'password', username, password}` | tokens |
| refresh | `POST /api/auth/authorize` | none | `{grant_type:'refresh_token', refresh_token}` | tokens |
| getMyUser | `GET /api/users/my` | none | none | `{id, displayName}` |
| getCurrentEntry | `GET /api/working_time/entries/current` | none | none | entry or null |
| getEntriesForDay | `GET /api/working_time/entries` | `fromDate`, `toDate`, `fromBalanceDate`, `toBalanceDate` | none | entry[] (non-array becomes `[]`) |
| beginEntry | `POST /api/working_time/entries/my` | none | `{accountId, beginningDate, firstBookingType, bookingSourceBegin:'APP', balanceDay, manualBooking:'N'}` | entry or null |
| completeEntry | `PUT /api/working_time/entries/complete/<entryId>/my` | `adoptWorkingTime=false` | `{endingDate, lastBookingType, bookingSourceEnd:'APP'}` | entry or null |

Parsing rules (`client.ts:146-205`):

- `str(v)` is a non-empty string else null; `num(v)` is a finite number else null.
- tokens: `access_token` must be a non-empty string else `malformed` (`no access token in response`);
  `refresh_token` defaults to `''`; `expires_in` defaults to 300 if not a finite number;
  `expiresAt = now + max(30, expires_in - 30) * 1000`. Note `expires_in` of 0 or negative becomes 30 s.
- user: `id` finite number else `malformed` (`no user id in response`); `displayName` = `displayName`
  else `userName` else `''`.
- entry: needs finite `id` else the whole entry is `null`. `accountId` from `account.id`
  (`num`), `firstBookingType`/`lastBookingType`/`beginningDate`/`endingDate` via `str`.
  `running = beginningDate !== null && endingDate === null`. `allowedBookings`: array items that are
  objects with a non-empty `bookingType`; `bookingDirection` is `'ENDING'` only if exactly that string,
  otherwise `'BEGINNING'` (**unknown directions become BEGINNING**). Non-array becomes `[]`.
- Booking types are *not* validated against the enum; any non-empty string passes.

Date formats (they are not interchangeable):

- **Body timestamp** `offsetTimestamp(d)`: local wall clock `YYYY-MM-DDTHH:MM:SS` then `+HH:MM`/`-HH:MM`
  from the **current** offset of `d` (`-getTimezoneOffset()`); seconds precision, no milliseconds
  (`client.ts:70-79`). Offset minutes beyond whole hours are kept (`+05:30`).
- **Query timestamp** `zonedTimestamp(d)`: `offsetTimestamp(d)` + `[<IANA zone>]` where the zone is
  `Intl.DateTimeFormat().resolvedOptions().timeZone`, falling back to `UTC` (`client.ts:82-85`).
- **Day** `localDay(d)`: `YYYY-MM-DD` local.
- `getEntriesForDay(day)`: `from` = day at 00:00:00.000 local, `to` = same day at 23:59:59.000 local
  (note: no milliseconds, so 23:59:59.500 is excluded); `fromBalanceDate = localDay(from)`,
  `toBalanceDate = localDay(to)`.

### 3.8 The `workStatus` message and `/timetracking/config` (SHELL-48/49)

- Room message `workStatus`, payload `{status: WorkStatus}`. Sent by the renderer through
  `reportWorkStatus(status)`; `status` is `snapshot.configured ? snapshot.status : ''`
  (`OfficeScene.ts:3179-3183`, `1750-1753`).
- Server: the message is validated against the closed set `['', 'working','break','homeoffice','trip','away']`
  (`shared/src/timetracking.ts:16-23`), keyed by the sender's own avatar, stored with a timestamp
  (`SimRoom.ts:1683-1688`); a value older than **5 minutes** reads as `''` (`SimRoom.ts:2391-2401`), and
  it is cleared on leave (`SimRoom.ts:782, 1977`). Only HUMAN-controlled characters get one
  (`SimRoom.ts:2435`).
- `GET /timetracking/config` -> `200 {baseUrl: string|null}` from `TIMETRACKING_URL` (trimmed; empty is
  null), `401 {error:'unauthorized'}` when login is enabled and neither a valid session cookie nor a valid
  bearer exists (`server/src/index.ts:289-294`). The desktop sends `Authorization: Bearer <token>` if it
  has one, `cache: 'no-store'`, **no credentials** (`TimeTrackingUI.ts:411-431`).

### 3.9 Client display tables (`@pixel/shared/timetracking`, `shared/src/timetracking.ts:28-53`)

```
WORK_STATUS_ICON  '':''  working:🟢  break:⏸  homeoffice:🏠  trip:✈  away:🔴
WORK_STATUS_LABEL '':''  working:'Working'  break:'On a break'  homeoffice:'Home office'
                  trip:'Business trip'  away:'Off the clock'
formatWorkedTime(ms): mins = max(0, floor(ms/60000)); `${floor(mins/60)}:${pad2(mins%60)}`   // 3:07, 0:42, 12:00
```

`✈` is U+2708 with no variation selector; `⏸` is U+23F8 with none. A native font must have glyphs for
these or fall back; the clock must show them as written.

### 3.10 Updater

Result shapes in 3.1. The strings:

- `unsupported` reasons (`updater.ts:90-99`), checked in this order: `development start (not packaged)`;
  macOS: `macOS refuses updates without a real signature`; Linux without `APPIMAGE` env:
  `not running as an AppImage`; otherwise supported (Windows packaged, Linux AppImage).
- check with a null updater result: `{status:'error', error:'Updater ist in dieser Umgebung inaktiv'}`
  (German, `updater.ts:106`; shown verbatim by the English UI).
- Tray flow dialogs (`updater.ts:157-197`): see SHELL-31.

### 3.11 Packaging (SHELL-50, SHELL-51, SHELL-52), exact

From `desktop/electron-builder.yml` and `desktop/package.json`:

| Item | Value |
|---|---|
| `appId` | `org.pixelagents.desktop` (also the Windows AUMID, SHELL-51) |
| `productName` | `Pixel Agents` |
| `executableName` | `pixel-agents` (an `@` in the derived name aborted the AppImage build) |
| `desktopName` | `pixel-agents.desktop`, with `linux.syncDesktopName: true` |
| Version | `package.json` says `0.1.0`; CI master builds carry a semver prerelease such as `0.1.1-master.42.g…` (`electron-builder.yml:62-63`). `app.getVersion()` is what the update dialogs print. |
| Linux | target `AppImage` only, category `Network`, icon `build/icon.png` |
| Windows | target `nsis`, arch `x64` only; `oneClick: false`, `allowToChangeInstallationDirectory: true`, `perMachine` default (false: per-user, no elevation prompt) |
| macOS | target `dmg`, arch `x64` **and** `arm64`; category `public.app-category.social-networking`; `identity: "-"` (ad-hoc signed — required for arm64 to launch at all); `hardenedRuntime: false`; `notarize: false`; `publish: null` (no feed in a mac package) |
| Artifact name | `pixel-agents-${version}-${arch}.${ext}` |
| Signing | none anywhere; users meet Gatekeeper (un-quarantine), SmartScreen, or `chmod +x` |
| Feed | `publish.provider: generic`, `url: https://github.com/davrux/pixel-agents/releases/download/latest`, `channel: latest`; channel files `latest.yml` (Windows) and `latest-linux.yml` (Linux) beside the versioned artifacts; no mac channel file |
| Excluded from the package | `dist/test-build/**`, `client/dist/jsdos/bundles/**` (arcade bundles come from the server at runtime) |
| Native rebuilds | none: main imports only `electron`, `node:` builtins and the bundled pure-JS updater |

Consequences for the native client: its artifacts must not collide with these names in the same release
(an `*.AppImage` named `pixel-agents-<ver>-x86_64.AppImage` beside the Electron one would be picked up by
whatever downloads by name) — the native naming is part of Q-03. The macOS arm64 ad-hoc-signing lesson
applies unchanged to any native arm64 binary. SHELL-52 (`gnome-libsecret`) has no native switch; its
obligation is in section 7.

### 3.12 Attention (SHELL-54)

```
appFocused() = window exists && window visible && !minimised && window has keyboard focus
```

Mirrors `!document.hidden && document.hasFocus()` (`MatrixUI.ts:433`). It is read at fire time by the
notifier (`notify.ts:185, 233`), so it must be a cheap synchronous query, not an event the caller must
have subscribed to. With no window at all (macOS after close) there is no page and no caller.

### 3.13 Updater consumers (SHELL-57)

| Consumer | Trigger | Calls | Visible strings |
|---|---|---|---|
| Version-gate chip (`ui/versionGate.ts`) | **automatic**: `flag(detail, standing)` with `standing !== 'ahead'` calls `askFeed()` once, which calls `check()` without a click and records `available`/`none` (an `unsupported`/`error` answer is not recorded, so a later mismatch asks again) | `check`; on click `check`, `download`, `install`, `onEvent` (progress) | chip labels `Update`, `Server old`, `Mismatch`, `Checking…`, `Downloading…`, `<n> %` (`Math.round(percent)`), `Restarting…`; tooltips as in `paint()`/`onClick()`, `versionGate.ts:166-285` |
| Settings panel button (`OfficeScene.ts:4951-5000`) | click only; re-entry guard `updateRunInFlight` | `check`; confirm dialog; `download`; `install` | `Self-update is not available here: <reason>.`, `Update check failed: <error>`, `You are up to date (published: <version>).`, confirm `Update to <version>? The app downloads the update and restarts.` with confirm label `Update and restart`, button `Downloading… <n> %`, `Download failed: <error or 'unknown error'>`, `Installing <version> — the app restarts itself.`; missing api: `This build cannot self-update yet — update it by hand once, from the release page.` |
| Tray (SHELL-31) | menu click | `check`, `download`, `install` | 4.10 |

The three can overlap: each has its own re-entry guard, none knows of the others, and electron-updater
serialises nothing between them. Two concurrent `download()` calls are possible; their behaviour is
**[external]** (library-internal). Progress events go to the main window regardless of who started the
download, so every subscribed consumer sees them.

### 3.14 Desktop-only HUD controls and panel host (SHELL-58)

- Menubar order on desktop: `… ☰` then `🛠` then `✕`. `🛠`: title `Toggle developer tools`, action
  `toggleDevTools()`. `✕`: title `Close app`, class `pa-close`, deliberately no `.danger`, action
  `closeWindow()` (so it obeys close-to-tray). Neither exists in the browser build.
- In the native client there are no web DevTools. The `🛠` control must still exist for layout parity;
  what it toggles (a native debug overlay, or nothing) is Q-09.
- The time clock panel: `mkPanel('Time Clock', 'right')`, body is the `TimeTrackingUI` element
  `#pa-tt`; the `TimeTrackingUI` is constructed when the HUD is built at scene start (not when the panel
  first opens), which is what starts the status subscription (4.8, 4.9).

---

## 4. State machines and ordering rules

### 4.1 Start-up (SHELL-05), in order

1. Linux only: add the `password-store=gnome-libsecret` switch (before app init) (`main.ts:525-527`).
2. Register the `app` scheme as standard + secure (Electron only) (`main.ts:531-536`).
3. `configureAppPaths()`: set app name `Pixel Agents`; resolve userData = `<appData>/pixel-agents`
   (migrating the legacy dir if it holds data and the target holds nothing); create it; pin it
   (`appPaths.ts:50-65`). Logs `[paths] ...` when the outcome is not `pinned`.
4. `requestSingleInstanceLock()`. Failure: quit immediately (`main.ts:551-553`). **The lock is keyed off
   userData**, hence step 3 first. **[external]** On Linux Chromium implements it with
   `SingletonLock`/`SingletonSocket`/`SingletonCookie` in userData (all three are present on the
   development machine's `~/.config/pixel-agents`).
5. On `second-instance`: `reveal()`.
6. On ready (async, in order): drop the application menu; Windows: set AUMID; register the bundle
   protocol handler; register IPC handlers (Mumble, TimeTracking, updater, then the shell's own);
   register the display-media handler; **load trusted certs, then install the verify proc** (so the first
   connection is already intercepted); **load the close-to-tray preference** (so the window's `close`
   handler can never read an unloaded default); **create the window**; create the tray; apply the two
   "no tray means close-to-tray off" rules; start the Mumble hotkeys; register `activate`.
7. `registerTimeTrackingIpc()` ends by starting the poller and an immediate refresh if an account is
   configured, **at registration time, before the window exists** (`service.ts:347`). That boot-time
   refresh's `publish` goes to `BrowserWindow.getAllWindows()`, which is empty (or holds a page that has
   not subscribed yet), so **its push is lost**; the page obtains the status through its own
   `load()` -> `getStatus()` instead, which serves the cached snapshot if it is under 60 s old and carries
   no error (4.9).

Consequences a native implementation must preserve: the trust store is loaded before any network use;
the close preference is loaded before the window can close; TimeTracking starts polling with no window
and no user action; the tray is created after the window and never gates it.

### 4.2 Close, hide, quit (SHELL-07/08/09)

State: `closeToTray` (bool, in memory, initialised from config), `quitting` (bool, false until
`before-quit`).

```
on window 'close' event:
   if quitting or not closeToTray: let the close proceed
   else: cancel it; hide() the window                   // hide, not minimise: leave taskbar/dock too
on closeWindow IPC, titlebar X, Alt/Cmd+F4:  all of these raise the same 'close' event
on 'before-quit':   quitting = true; shutdown voice; shutdown TimeTracking (stop poller, drop session); destroy tray
on 'window-all-closed':  if platform != macOS: quit        // macOS keeps running with no window
tray 'Quit' -> app.quit() -> before-quit
OS session logout / quitAndInstall -> app.quit() -> before-quit  (so they are never swallowed)
```

`closeToTray` evolution:

- initial value: `config.closeToTray ?? false`.
- tray checkbox: sets the in-memory value immediately, writes the config in the background, ignores a
  write failure.
- `createTray(...)` returned false (asset did not decode): force `closeToTray = false` for this run,
  **stored value untouched**.
- Linux probe says `absent` (asynchronous, not awaited): force `closeToTray = false` for this run, log
  `[tray] no StatusNotifier host on this session; close-to-tray disabled`, stored value untouched.
  Until the probe returns, a close can still hide the window (documented, accepted race).
- A later tray-checkbox toggle sets it true again for the run and persists; the force is not sticky.

Recovery from a hidden window: tray Show, tray click (Win/macOS), a second launch (`reveal`), macOS
activate. The second launch is the documented way out if the tray is invisible.

### 4.3 reveal (SHELL-06)

```
if no window or window destroyed: create it; done
if minimised: restore
if not visible: show
focus
```

On macOS with the last window closed and the app alive, `reveal` creates a fresh window, which reloads
the whole app (boot flow runs again). The newly created window has no remembered geometry.

### 4.4 Tray availability (SHELL-20)

`probeTrayHost()`:
- Not Linux: `present` (no question to ask).
- Linux: run `gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus
  --method org.freedesktop.DBus.NameHasOwner org.kde.StatusNotifierWatcher`, 2 s timeout.
  Error/timeout: `unknown`. Output without the word `true` (regex `\btrue\b`): `absent`.
- Then `gdbus call --session --dest org.kde.StatusNotifierWatcher --object-path /StatusNotifierWatcher
  --method org.freedesktop.DBus.Properties.Get org.kde.StatusNotifierWatcher IsStatusNotifierHostRegistered`.
  Error: `unknown` (a watcher that answered is evidence something is there). `true`: `present`, else
  `absent`.
- Only `absent` has an effect. `unknown` is never treated as absence.
- Not detectable and deliberately accepted: a host that registers the item and then discards it
  (tray.ts comment: gnome-shell appindicator extension and Chromium's missing `IconName`). Hence the
  default stays off.

### 4.5 TimeTracking session and status (SHELL-38..45)

State (module level, one account): `session {tokens, accountId} | null`, `snapshot` (initially EMPTY),
`poller` handle.

`config()`: loads settings; if `baseUrl` or `username` is empty -> null; loads the password; empty ->
null; else `{baseUrl, username, password}`. "Configured" is therefore exactly "all three present".

`ensureSession(cfg)` (`service.ts:103-116`):

```
if session and now < session.tokens.expiresAt: return session
tokens = null
if session?.tokens.refreshToken (non-empty): tokens = refresh(...) ; any error -> null
if tokens == null: tokens = authorize(baseUrl, username, password)      // errors propagate
accountId = session?.accountId ?? getMyUser(baseUrl, tokens.accessToken).id
session = {tokens, accountId}
```

`withSession(cfg, fn)`: run `fn(ensureSession)`. If it throws a `TimeTrackingError` of kind `auth`:
`session = null`, then run `fn(ensureSession)` **once** more; any other error, or a second failure,
propagates. Only `auth` retries; `forbidden`, `http`, `network` do not.

`refreshStatus()` (`service.ts:180-222`):

```
cfg = config(); if null: session = null; return publish(EMPTY)
try:
   next = withSession: in PARALLEL  current = GET entries/current ;  today = GET entries?day=now
      dayStart = local midnight today
      running  = current?.running ? current : (first of today with running) ?? null
      runningBegin = running ? parseTime(running.beginningDate) : null          // ISO parse; non-finite -> null
      allowed  = current?.allowedBookings ?? []
      snapshot = { configured:true,
                   status: statusFromEntry((running ?? current)?.firstBookingType ?? null,
                                            current?.lastBookingType ?? null, running !== null),
                   runningSince: runningBegin == null ? null : max(runningBegin, dayStart),
                   completedMs: completedMsToday(today, dayStart),
                   can: {start: bookingForAction('start', allowed) != null, pause: ..., end: ...},
                   asOf: now, error: null }
   return publish(next)
catch err:
   return publish({ ...snapshot, configured:true, error: describe(err) })   // keeps last good fields and old asOf
```

`completedMsToday(entries, dayStart)`: for each entry with both `beginningDate` and `endingDate` parsing to
finite times, add `max(0, min(end, dayStart + 86 400 000) - max(begin, dayStart))`; entries lacking either
are skipped (still running, counted live by the clock). The day is a fixed 24 h from local midnight, so on
a DST change day the window is 23 or 25 wall hours but always 24 h long; preserve that quirk.

Parallel requests: both GETs are issued concurrently; if one fails the whole refresh fails (the other
result is discarded).

`describe(err, rejected = 'TimeTracking rejected the stored login — re-enter your password.')`
(`service.ts:161-177`):

| kind | message |
|---|---|
| auth | `rejected` (default above; `TimeTracking rejected that username or password.` when called from setSettings) |
| forbidden | `Your TimeTracking account lacks the permission to book its own working time.` |
| network | `Could not reach the TimeTracking server.` |
| malformed | `The TimeTracking server sent an unexpected response.` |
| http (default) | `TimeTracking returned <status>.` or `TimeTracking returned an error.` when no status |
| not a TimeTrackingError | `TimeTracking request failed.` |

The em dash in the default is U+2014.

`publish(next)`: `snapshot = next`, send `ttStatusEvent` with `next` to every open window; returns `next`.
Every refresh publishes, including failures, including the EMPTY one.

`getStatus` (SHELL-44): if not configured -> `publish(EMPTY)`; else if `snapshot.asOf > 0` and
`now - snapshot.asOf < 60 000` and `snapshot.error == null` -> return the cache unchanged (no publish);
else `refreshStatus()`.

Poller (SHELL-43): `syncPoller()` starts a 60 s interval when configured and none runs, stops it when not
configured and one runs. Called at registration (then `refreshStatus()` if a poller exists), after a
successful `setSettings`, and after `disconnect`. The timer does not keep the process alive
(`unref`). The interval does not guard against overlap: a slow refresh and the next tick may run
concurrently. `shutdownTimeTracking()` clears it and the session on quit.

### 4.6 Booking sequence (SHELL-42)

```
book(action):
  action not in {start,pause,end}                  -> {ok:false, error:'Unknown action.'}
  cfg = config(); null                             -> {ok:false, error:'TimeTracking is not configured.'}
  before = refreshStatus()                         // publishes; may fail
  before.error                                     -> {ok:false, error: before.error}
  try withSession:
       current = GET entries/current                // fresh, again
       booking = bookingForAction(action, current?.allowedBookings ?? [])
       none  -> throw http-error `TimeTracking does not allow "<action>" right now.`
       booking.direction == BEGINNING -> POST entries/my  {accountId: session.accountId, type}
       else: no current or not current.running -> throw http-error `no open entry to complete`
             PUT entries/complete/<current.id>/my with booking.bookingType
  catch err: message = (err is TimeTrackingError and kind == 'http') ? err.message : describe(err)
             -> {ok:false, error: message}
  -> {ok:true, snapshot: refreshStatus()}           // snapshot may carry .error if the re-read failed
```

Notes: an `http` error from a real server response (`HTTP 500`) is shown as `HTTP 500` verbatim, because
its kind is `http`. The `pause` booking is ENDING + BREAK and `end` is ENDING + LEAVING-or-any-non-BREAK, so
both close the entry; `start` opens one. The renderer never sends a booking type, an entry id or an
account id: only the action name.

### 4.7 setSettings sequence (SHELL-36), exact

```
p = patch if it is a non-null object else {}
merged   = loadSettings()
baseUrl  = p.baseUrl  !== undefined ? String(p.baseUrl)           : merged.baseUrl
username = p.username !== undefined ? String(p.username).trim()   : merged.username
password = typeof p.password === 'string' ? p.password            : loadPassword()   // '' is a string
!baseUrl   -> {ok:false, error:'Enter the TimeTracking server address as a full http(s) URL.'}
!username  -> {ok:false, error:'Enter your TimeTracking username.'}
!password  -> {ok:false, error:'Enter your TimeTracking password.'}
typeof p.password == 'string' and p.password != '' and no keychain
           -> {ok:false, error:'This system has no keychain, so the password cannot be stored securely.'}
normalized = saveSettings({baseUrl, username}).baseUrl         // WRITES timetracking.json NOW
!normalized -> {ok:false, error:'Enter the TimeTracking server address as a full http(s) URL.'}
try tokens = authorize(normalized, username, password); displayName = getMyUser(...).displayName
catch err -> {ok:false, error: describe(err, 'TimeTracking rejected that username or password.')}
if typeof p.password == 'string': savePassword(p.password)
session = null
syncPoller(); refreshStatus()
-> {ok:true, view: settingsView(), displayName}
```

Properties to preserve:

1. **Settings are written before the credentials are verified.** A failed login leaves the new
   `baseUrl`/`username` on disk and the old password untouched. The empty-address check happens before
   the write; an address that normalises to `''` is written as `''` and then refused. (Normalised-empty
   writes `baseUrl: ''` and so effectively disconnects the poller on the next `syncPoller`, which is
   *not* called on this error path; the running poller keeps going until its next tick finds `config()`
   null.)
2. An explicit empty-string password in the patch is rejected as "Enter your password" (it is a string,
   so it does not fall back to the stored one). The renderer avoids this by omitting `password` when the
   field is blank (`TimeTrackingUI.ts:331`). The `password === ''` branch of `savePassword` is therefore
   unreachable from `setSettings`; it only matters for hypothetical direct callers.
3. The password is stored only after the login succeeded and only if it was supplied.
4. `displayName` is returned for the UI but the shipped UI ignores it.

### 4.8 The clock panel (SHELL-47) as a state machine

`View` = `clock | settings`; `open` (panel visible), `busy` (a booking in flight). Triggers:

- Constructed: if there is no api -> render the "unavailable" state only. Otherwise subscribe to status
  pushes and run `load()`: `getSettings()` (errors become null); if `configured`, `refresh()`; render.
- Every pushed snapshot: store it, call `hooks.onStatus(snapshot)` (-> `workStatus` to the server,
  SHELL-48), re-render only if the panel is open.
- `setOpen(true)` (player walked up to a time-clock): view = `clock`, render, `refresh()` (calls
  `getStatus`, stores, forwards via `onStatus`), start the 1 s ticker. `setOpen(false)`: stop the ticker.
- Ticker: every 1000 ms, re-render only if `view == clock` and `snapshot.runningSince != null`. A paused
  or finished day repaints nothing.
- Panel states in `renderClock` (checked in this order):
  1. no api: show `unavailable`. Text depends on `isDesktop()`: `This copy of the desktop app is too old to
     punch the clock — update it and try again.` or the browser text (`... only works in the <b>pixel-agents desktop
     app</b> ...`). Hide clock, buttons, config button, error.
  2. not `settings.configured`: `unavailable` text is `This system has no keychain, so a TimeTracking
     password cannot be stored safely. The clock stays unavailable until one is available.` when
     `keychainAvailable === false`, else `No card in this clock yet. Connect your TimeTracking account to
     punch in and out from the world.` The config button is hidden iff `keychainAvailable === false` and
     reads `⚙ Connect your TimeTracking account`.
  3. configured: show total, glyph + label, error line (`snapshot.error`), three buttons, the config
     button (`⚙ Your TimeTracking account`).
- Total = `formatWorkedTime(completedMs + (runningSince == null ? 0 : max(0, now - runningSince)))`; with
  no snapshot, 0. The label is `WORK_STATUS_LABEL[status] || 'Unknown'`, or `Reading your card…` before the first
  snapshot; the glyph is `WORK_STATUS_ICON[status ?? ''] || ''`.
- Buttons `▶ Start`, `⏸ Pause`, `⏹ End`: disabled when `busy` or `snapshot?.can[action] !== true`; tooltip
  `TimeTracking doesn't allow this right now` when disabled and not busy.
- Book: ignored if `busy` or no api. Set `busy`, render, call `book`. On `ok`, the snapshot is replaced by
  the returned one; otherwise a modal alert shows `res.error` or `Could not book your working time.`
  (a rejected promise counts as no result). Then `onStatus(snapshot)` if one exists, render.
  **Correction:** the server is told **three** times per successful booking, not twice: main's `book`
  publishes once from its pre-booking `refreshStatus()` and once from its post-booking `refreshStatus()`
  (each push reaches `onStatus` -> `workStatus`), and the panel then calls `onStatus` itself. A refused
  booking still sends two (the pre-booking publish and the panel's own call). Likewise `setOpen(true)`
  sends two when `getStatus` refreshes (the push and `refresh()`'s own `onStatus`) and one when it is
  served from cache. Harmless, and part of the observable message stream (T-02).
- `setOpen(true)` calls `refresh()` even when not configured; `getStatus` then publishes EMPTY, so
  walking up to an unconfigured clock sends `workStatus {status:''}` (twice).
- Settings view: shown by the config button; fields Server (max 300), Username (max 200), Password
  (max 200, `autocomplete=new-password`); filling resets the password box to empty and sets its
  placeholder to `••••••••` iff `hasPassword`; the keychain warning `No system keychain — the password can't
  be saved on this machine.` shows iff `keychainAvailable === false`; Disconnect shows iff `hasPassword || baseUrl`;
  the save button reads `Reconnect` when configured, else `Connect`, and `Connecting…` while pending.
- Save: trims server and username, sends the password only if non-empty, shows `res.error` (or `Could not
  connect.`) under the form on failure, on success stores `res.view`, refreshes, returns to the clock.
- Disconnect: confirm `Disconnect TimeTracking? The stored login is deleted from this computer.`; on yes
  call `disconnect()` (on error keep the old settings), clear the snapshot, and **forward an empty status**
  `{configured:false,status:'',runningSince:null,completedMs:0,can:{all false},asOf:now,error:null}` so the
  server drops the glyph instead of waiting for the TTL; show the clock.
- Address suggestion: when the settings view opens and the server field is empty, ask
  `/timetracking/config`; if a non-empty `baseUrl` returns and the field is still empty, show
  `Suggested: <link>`; clicking fills the field and hides the hint. The suggestion is **not** normalised
  or validated client-side; it is filled verbatim and `setSettings` normalises it like typed input. Any
  failure (no token, network, non-2xx, non-JSON, non-string) shows nothing.
- After a successful save the save button keeps its `Connecting…` text until the settings view is next
  filled (which resets it); the user does not see it because the view switches to the clock.
- The server field is always sent (trimmed), even unchanged; an emptied field sends `baseUrl: ''` and is
  refused with the address error **before** anything is written (4.7).

#### 4.8.1 Clock panel look (`TimeTrackingUI.ts:366-408`), for a pixel-compatible port

| Element | Rule |
|---|---|
| `[hidden]` | `display:none !important` inside `#pa-tt` |
| `.unavailable` | 0.9rem, `#adb0b2`, line-height 1.55, margin `0.2rem 0 0.8rem`; `<b>` in `#f1efec` |
| `.clock` | column, centred, gap 0.2rem, margin `0.2rem 0 0.8rem` |
| `.total` | 2.6rem, line-height 1, `#f5f3f0`, letter-spacing 1px |
| `.state` | row, gap 0.4rem, 0.95rem, `#adb0b2` |
| `.acts` | row, gap 0.4rem, margin-bottom 0.7rem; buttons `flex:1` (class `pa-b`); disabled opacity 0.4 |
| `.err` | 0.8rem, `#f0696e`, margin `0.3rem 0 0.5rem`, line-height 1.45 |
| `.cfg` | full width, bg `#262422`, border `2px solid #0a0908`, text `#adb0b2`, radius 0.35rem, 0.85rem font, padding 0.45rem, bevel `inset 0 2px 0 #4a4744, inset 0 -3px 0 #050505` |
| `.subhead` | row, gap 0.5rem, padding-bottom 0.5rem, bottom border `2px solid #0a0908` plus `inset 0 -1px 0 #2c2a28`; title 1rem `#f1efec`; `◀` back button bg `#262422`, 0.9rem, padding `0.2rem 0.5rem` |
| labels | block, `#818586`, 0.85rem, margin `0.55rem 0 0.15rem` (label above field) |
| `.hint` | 0.8rem `#818586`, line-height 1.5 |
| `.warn` | 0.8rem `#e0b062` |
| `.suggest` | 0.8rem `#818586`; link `#4998c0`, underlined |
| `.save` / `.off` | full width, margin-top 0.6rem, bg `#292725`, text `#ece9e4`, 0.95rem, padding 0.5rem, bevel `inset 0 2px 0 #4a4744, inset 0 -3px 0 #141210`; `.off` bg `#7c2634`, text `#f1d0d6`, bevel `#b34a5a`/`#45111a`; disabled save opacity 0.5 |

Font everywhere `'FS Pixel Sans', monospace`. The settings hint text is fixed:
`Stored on this computer only — the address and username in the app's own data, the password in your
system keychain. The pixel-agents server never receives them; it only learns whether you are working, on
a break or off the clock, so your character can show it.` (`TimeTrackingUI.ts:167`). Back button
title/aria-label `Back to the clock`; settings title `Your TimeTracking account`; server placeholder
`https://timetracking.example.com`.

### 4.9 What reports the status to the server (SHELL-48)

```
any snapshot from main (poll, booking, settings save, disconnect, getStatus)
   -> OfficeScene.reportWorkStatus(snapshot.configured ? snapshot.status : '')
   -> room.send('workStatus', {status})            // no de-duplication: sent on every snapshot
on every (re)connect to a room (zone change, reconnect): if the last status is non-empty, send it again
server: stores {status, at=now}; reads back '' once older than 5 min; cleared on leave
```

So the status is a **heartbeat**: the main poller's 60 s cadence keeps it under the 5-minute TTL.
**Correction to an earlier version of this paragraph:** the first report does not come from the boot-time
poll (its push reaches no subscriber, 4.1 step 7). It comes from the clock panel's `load()`, which runs
when the HUD is built at scene start: `getSettings()`, and if configured `refresh()` -> `getStatus()` ->
`hooks.onStatus`. If the room is not connected yet, `reportWorkStatus` only stores the value
(`this.room?.send`), and the connect path re-sends it (`OfficeScene.ts:876`). From then on the 60 s poll
pushes keep it fresh. An initial
`''` is never re-sent on connect (guarded by `if (this.workStatus)`), which is fine because the server
default is `''`. On error the snapshot keeps the last good `status` (SHELL-39), so a VPN outage does not
blank the glyph for others; the clock shows the error text instead, and the server's 5-minute TTL is the
backstop if main stops answering entirely.

### 4.10 Interactive update (SHELL-31)

```
if a run is in flight: return                         // re-entry guard
found = check()
unsupported -> info box  'Self-update is not available here.'            detail: reason
error       -> warning   'Update check failed.'                           detail: error
none        -> info      'You are up to date.'  detail 'Installed: <app version> — published: <feed version>'
available   -> question  'Update to <version>?'  detail 'Installed: <app version>. The app downloads the update and restarts.'
                buttons ['Update and restart','Later'], default 0, cancel 1
               response != 0 -> stop
               dl = download(); failure -> warning 'Update download failed.' detail dl.error ?? ''
               install()
any thrown error: log '[updater] interactive check failed:'; never rethrows; in-flight flag cleared in finally
```

Boxes are attached to the main window when it exists and is not destroyed, otherwise free-standing
(works while hidden to tray).

### 4.11 Hidden, minimised, closed (SHELL-55)

| Window state | Page alive | Room / `workStatus` / Matrix / voice | Tray unread | TT poller (shell) | Rendering |
|---|---|---|---|---|---|
| visible | yes | running | live | running | per frame (Electron) / on demand (native budget) |
| minimised | yes | running | live | running | **[external]** Chromium throttles timers and stops rAF for a hidden/minimised page (`backgroundThrottling` default) |
| hidden (close-to-tray, `Hide to tray`) | yes | running | live | running | as minimised |
| closed, macOS only (app alive) | **no** | gone; server blanks `workStatus` after 5 min; Mumble session torn down when its web contents is destroyed | frozen at last value | running, publishing to no window | none |
| closed, Linux/Windows | — | app quits | — | — | — |

Native obligations: hidden and minimised must keep every network session and heartbeat running while
drawing nothing (this is the "hidden window near 0 % CPU" budget — rendering stops, networking does not).
Whether the native client reproduces the macOS "closed but alive" state, or treats a macOS close like a
hide, is Q-07. A `reveal()` from the closed state creates a fresh window and re-runs the boot flow
(E2).

---

## 5. Persistent data

All paths are under userData. On Linux that is `$XDG_CONFIG_HOME` (default `~/.config`) + `/pixel-agents`;
macOS `~/Library/Application Support/pixel-agents`; Windows `%APPDATA%\pixel-agents`
(`appPaths.ts:53-56`, the three-platform parent is Electron's `appData`). File modes are the process
umask; measured on the development machine all of them are `0644` (not `0600`), including the secrets
files, which are protected by encryption and not by permissions.

### 5.1 Files and what they hold

| File | Format | Owner of semantics | Native may |
|---|---|---|---|
| `pixel-config.json` | UTF-8 JSON object `{serverUrl?: string, closeToTray?: boolean}`, written with `JSON.stringify(next)` (compact, no trailing newline) | SHELL-12 | read |
| `pixel-token.bin` | opaque safeStorage ciphertext of the bearer token (UTF-8 string) | SHELL-13 | read (decrypt) |
| `trusted-certs.json` | JSON object `{ "<host>": ["sha256/<b64>", ...] }`, compact | SHELL-16 | read |
| `timetracking.json` | JSON `{"baseUrl": string, "username": string}`, compact | SHELL-33 | read |
| `timetracking-secrets.bin` | safeStorage ciphertext of the UTF-8 JSON text `{"password":"<pw>"}` | SHELL-34 | read (decrypt) |
| `mumble.json`, `mumble-secrets.bin` | voice spec | voice | read |
| `Local State` | Chromium JSON; on **Windows** it holds `os_crypt.encrypted_key` (DPAPI-protected), without which neither `.bin` file can be decrypted **[external]** | Chromium | read on Windows only, only for secret import (5.3); ignore elsewhere |
| `SingletonLock/Socket/Cookie`, Chromium profile directories (`Cache`, `Local Storage`, `Session Storage`, `IndexedDB`, `Network`, `Preferences`, `Cookies`, ...) | Chromium internals | none | **ignore** |

Outside userData, also not to be touched: electron-updater's download cache (a per-user cache directory
named from the package's `updaterCacheDirName`, **[external]** location) and, for an AppImage, the
AppImage file itself (`$APPIMAGE`), which the Electron updater replaces in place.

No other file is written into userData by `desktop/src` (checked: the only `writeFile` targets are
`pixel-config.json`, `pixel-token.bin`, `trusted-certs.json`, `timetracking.json`,
`timetracking-secrets.bin`, and Mumble's two files; besides those, only `appPaths.ts`/`userDataDir.ts`
create the directory and perform the one-time legacy move). Mumble's `certPath` is a path to a file the user
chose elsewhere; it is stored, not copied.

Local Storage matters indirectly: the page keeps `pa-zv-*` viewer keys in `localStorage` under the stable
`app://bundle` origin (`main.ts:25-28` comment). That is renderer state in Chromium's LevelDB. It is **not
a shell file and the native client does not import it**; whatever the client spec decides for those
settings, the shell spec says only that they are not in any file listed above.

### 5.2 `pixel-config.json` rules (SHELL-12)

- Read: missing/unreadable/non-JSON/non-object -> `{}`. Each field validated independently:
  `serverUrl` only if a string, `closeToTray` only if a boolean; anything else is dropped without
  affecting the other field (`main.ts:137-156`). Unknown keys are dropped on read (and therefore on the
  next write).
- Write: merge `patch` over the freshly-read config; keys whose value is `undefined` are deleted; write the
  whole object. All writes are chained through one promise so concurrent writes cannot lose each other, and
  a failed write does not poison later ones (`main.ts:163-187`). A write failure rejects only to its
  caller; the `closeToTray` caller swallows it.
- `serverUrl` is stored exactly as given (no trailing-slash or case normalisation at this layer).

### 5.3 Ciphertext format (SHELL-13, SHELL-34) **[external]**

`safeStorage.encryptString` is Chromium `os_crypt`. The first three bytes of `pixel-token.bin` on the
development machine are `76 31 31` (`v11`) (read: 3 bytes only), and the file is 51 bytes, i.e. `v11` +
48 bytes (three AES blocks), consistent with this layout:

- Linux, prefix `v11` (keyring-backed, selected by the `gnome-libsecret` switch): key = PBKDF2-HMAC-SHA1
  of the keyring-held secret with salt `saltysalt`, 1 iteration, 16 bytes; AES-128-CBC, IV = 16 bytes of
  `0x20`, PKCS#7 padding; ciphertext is the 3-byte prefix followed by the CBC output. Prefix `v10` means
  the fallback password `peanuts` and is what the "basic" store would have produced; this app never
  writes `v10` on Linux because it refuses to encrypt without a working backend.
- macOS, prefix `v10`: same cipher, key from PBKDF2-HMAC-SHA1 with 1003 iterations over the password in the
  login-keychain item `<Application Name> Safe Storage`.
- Windows: `v10`/`v11` AES-256-GCM, 12-byte nonce, key stored in `Local State` under `os_crypt.encrypted_key`
  protected by DPAPI.
- The **keyring item identity** on Linux (schema and attributes under which the secret is stored) depends on
  the application name Electron presents to Chromium. It is not in this repository and must be confirmed
  empirically before importing (section 8, P-07). Reading another application's keyring item requires
  that the keyring permits it; if it does not, the import must degrade to "token absent, sign in again".

The decision for the native client: **importing the Electron token is optional convenience, never a
requirement**. It must treat any failure as absence. It must not write a token back to
`pixel-token.bin`, and it stores its own token in its own directory with its own keystore entry. Whether
it should reuse the Electron keystore secret at all is OPEN (section 9, Q-02).

### 5.4 `timetracking.json` normalisation (SHELL-33)

`normalizeBaseUrl(raw)` (`settings.ts:47-58`):

```
if raw is not a string, or trim(raw) == '', or raw.length > 300           -> ''     // length is on the untrimmed input
url = new URL(trim(raw))    (WHATWG URL parser)       parse error          -> ''
protocol must be 'https:' or 'http:'                  otherwise            -> ''
path = url.pathname  with trailing '/'+ removed, then a trailing '/api' (case-insensitive) removed
return url.origin + path       // query and fragment are discarded
```

Order matters: slashes are trimmed first, then `/api`, so `https://h/api/` -> `https://h` and
`https://h/x/api` -> `https://h/x`, but `https://h/api/` after the `/api` strip is not re-trimmed
(`https://h/foo//api/`: first strip gives `/foo//api`, then `/foo/`, which stays `/foo/` with a trailing
slash — preserve). `url.origin` lowercases the host and drops default ports. A WHATWG-compatible URL
parser is required for byte parity (IDNA, percent handling, port dropping); a looser parser will diverge
on odd inputs.

`loadTimeTrackingSettings()`: missing/unreadable -> defaults; invalid JSON -> defaults; else
`{baseUrl: normalizeBaseUrl(parsed.baseUrl), username: (typeof string ? it : '').slice(0,200)}` (note: **no
trim** on load). `saveTimeTrackingSettings(patch)`: merge over current; `baseUrl` -> `normalizeBaseUrl(patch.baseUrl)`;
`username` -> `(string ? value : current).trim().slice(0,200)`; write compact JSON. Neither function checks
that the directory exists; Electron's userData always does.

### 5.5 `timetracking-secrets.bin`

Plaintext before encryption: `JSON.stringify({password})`. Load: no keychain -> `''`; file missing -> `''`;
decrypt failure or JSON failure -> `''` (so a blob written under another OS key means "ask again", not
"lock out"); `password` must be a string else `''`. Save: `''` removes the file; non-empty with no keychain
throws `no system keychain available; refusing to store the password in plaintext`. `clearTimeTracking`
removes both TT files. Only `''` means "no password": a password of whitespace is stored.

### 5.6 Rules for the native client's own state

- Own directory, never `pixel-agents`. The name is the native client's decision (Q-01); it must differ from
  `pixel-agents` and `@pixel/desktop` so that the two clients do not share a single-instance lock and
  neither can clobber the other.
- Import is a one-way, once-only, **read** operation: `serverUrl`, `closeToTray` from `pixel-config.json`;
  fingerprints from `trusted-certs.json`; TimeTracking `baseUrl` and `username` from `timetracking.json`.
  Imported values are validated again with the rules above. Secrets (`*.bin`) are imported only if
  decryption succeeds. After import, the native client's copy is authoritative and the Electron files are
  never touched, never locked, never deleted, never migrated.
- Never import the Chromium profile. Never take the Electron single-instance lock.
- If the Electron app is running during import, reading is still safe (the files are written whole by
  `writeFile`; the one hazard is reading a truncated file mid-write, which parses as invalid JSON and is
  treated as absent by the same rules, so retry once).

---

## 6. Edge cases and error handling the current client actually has

Numbered `E` items are behaviours to preserve; items marked **quirk** are things a rewrite might "fix"
and must not, or must fix knowingly (recorded in section 9).

### Window / lifecycle

- E1. A second launch reveals the first and exits, with no argument forwarding (the handler ignores
  argv/cwd).
- E2. `reveal` after the window object is destroyed creates a new window (macOS dock path) and a reload of
  the whole app. Between the close and that reveal nothing reports to the server or the tray (4.11).
- E3. `closeToTray` read synchronously at close time; nothing is awaited in the handler.
- E4. `closeWindow` honours close-to-tray (documented: "the HUD's X and the titlebar X behave alike",
  `ipc.ts:341-345`).
- E5. The window is never `show: false`; it is visible on creation. There is no splash, no remembered
  size, maximised state, or display.
- E6. `will-navigate` to a non-app origin is cancelled, and `http(s)` targets open in the system browser;
  `window.open`/target-blank is denied and the same rule applied. Malformed URLs are ignored; `file:`,
  `javascript:`, `mailto:` and others are dropped silently (`main.ts:491-513`). The origin check compares
  scheme and host, because a non-special scheme has an opaque origin.
- E7. DevTools are enabled; there is no keyboard shortcut and no menu (the menu is null, which also
  removes Alt-to-reveal). The bridge call is the only route; the page binds a key itself.
- E8. **quirk** The application menu is removed on Linux/Windows; on macOS Electron keeps a minimal system
  menu even with `setApplicationMenu(null)`? The code comment claims "macOS keeps a minimal system menu";
  Electron's behaviour on macOS with a null menu is **[external]**, not verified here. A known
  consequence on macOS (also **[external]**): the standard editing and app shortcuts (Cmd+C/V/X/A/Z,
  Cmd+Q, Cmd+W, Cmd+H) are implemented through menu roles, so with no application menu they may not
  work in the page's text inputs or for quitting; Dock "Quit" and the tray `Quit` still work. A native
  macOS build needs a real minimal menu (app menu with Quit/Hide, Edit menu with the clipboard roles);
  that is a deliberate deviation for parity of *usability*, recorded as P-02.
- E20. **quirk** `updater.ts` `sendEvent` reads `getWindow()?.webContents` and only then checks
  `isDestroyed()`; on a destroyed `BrowserWindow` the property access itself throws **[external]**. It is
  dormant because the only platform where the window can be destroyed while the app lives (macOS) never
  reaches the updater (`unsupported`). A native port should simply drop events with no window.
- E21. The single-instance check runs **after** `configureAppPaths()`, so a second instance launched during
  a legacy migration may itself attempt the migration before discovering it is second. Electron-only;
  the native client never migrates (SHELL-02).

### Persistence and secrets

- E9. Every read of config, token, trust store, TT settings and TT secrets treats failure as absence and
  never throws to the caller; every write surfaces its error except the close-to-tray write and the trust
  store write (best-effort, session-local trust still holds).
- E10. Token and TT password are refused (not downgraded) when the keystore is unavailable. The
  renderer distinguishes this from network failure through `keychainAvailable()` and shows
  `No system keyring available, so your sign-in cannot be stored securely. On Linux, start a keyring
  service (gnome-keyring or KWallet) and try again.` (`client/src/screens/signin.ts:62-65`).
- E11. Decrypt failures (different OS key, corrupt file) are absence: the user is routed to sign-in, never
  to a blank state.
- E12. **quirk** `probeServer` has no timeout of its own and is not subject to the trust store (Node
  `fetch` in main, not Chromium's stack). A self-signed server answers `false` through this call
  although the page itself could reach it after trusting. It is unused by the client today (SHELL-15), so
  the quirk is dormant.
- E13. `probeServer` resolves `/health` with `new URL('/health', base)`, so any path in `base` is
  discarded (`https://h/sub/` probes `https://h/health`); only `http:` and `https:` are accepted; any
  fetch error or non-2xx is `false`; a redirect is followed by the platform fetch.

### Tray / notifications

- E14. A missing or undecodable tray asset means "no tray", never a failed launch.
- E15. On Linux AppIndicator hosts a left click never fires `click`; the menu is the only way back
  (`tray.ts:45-47`).
- E16. The tray menu is rebuilt on every unread or voice change. Rebuilding closes an open menu, which is
  why both setters ignore unchanged values.
- E17. Voice mirror input is normalised to strictly-true booleans (`=== true`); a payload that is not an
  object counts as all-false. When the reporting web contents is destroyed, the tray is reset to
  `{connected:false, micOn:false, deafened:false}` (`mumble/service.ts:358-381`); a page that never
  reported leaves the default.
- E18. Notifications on a platform without a service are silently skipped; a notification with empty
  title and empty body is skipped; a notification's click after the window was destroyed does nothing.
- E19. Windows toasts need the AUMID (SHELL-51) or they are dropped or credited to `electron.exe`.
- E22. "Hide to tray" is always present and enabled, even when close-to-tray is off or the probe said
  `absent`. On a desktop with no visible tray it hides the window with only a second launch (or, on
  macOS, the dock) to bring it back — the same accepted risk as 4.2.
- E23. The tray icon itself carries only "badge or no badge"; the number reaches a Linux user only through
  the menu's first line (and a tooltip if the panel draws one). The tooltip and the disabled first line
  use the same `countLabel`.
- E24. A declined certificate re-prompts on the next failing connection (3.6); a page that reconnects
  automatically after a server restart can therefore show the dialog repeatedly until accepted. Concurrent
  failures for the same host and fingerprint still share one dialog.

### Screen share (SHELL-25), exact

- `pickScreenSource()`: enumerate `screen` and `window` sources with a 0x0 thumbnail; error -> `null`; none ->
  `null`; otherwise take **the first** (`sources[0]`), remember its id as a pending one-shot, return `{id}`.
  There is no list shown; the "picker" is "first source" (`main.ts:355-366`).
- Display-media request handler: enumerate again; choose with `selectScreenSource` — the pending id if it
  is still among the current sources, else the first source whose id starts with `screen:`, else the first
  source; clear the pending id **regardless of outcome** (including enumeration failure); grant
  `{video: source}`, or `{}` (denies, rejects the page's promise) when nothing is available or enumeration
  throws. Audio is never granted.
- Wayland: capture goes through the desktop portal and may show its own picker; if the portal refuses, the
  result is a denial. The native client's equivalent must resolve to "granted source" or "denied" and
  nothing else.

### TimeTracking

- TT-E1. A `book` first re-reads status and refuses with that status's error if it failed; so a booking
  during an outage is refused with the *described* error (for example `Could not reach the TimeTracking
  server.`), never attempted.
- TT-E2. The booking decision uses a **second** read of the current entry, not the cached snapshot, so a
  stale `can` never causes a rejected request; if the install no longer allows the action the user sees
  `TimeTracking does not allow "<action>" right now.`
- TT-E3. `completeEntry` is attempted only against `current` when `current.running`; if `current.running`
  is false but a running entry was found only in the day list (the `today.find` fallback in refresh),
  `book` for an ending action fails with `no open entry to complete`. **quirk**: refresh and book use
  different definitions of the running entry; preserve.
- TT-E4. Refresh keeps `status`, `runningSince`, `completedMs`, `can` and `asOf` from the last snapshot and
  only sets `configured: true` and `error`. If no good snapshot ever existed, those are EMPTY's values
  (status `''`, all `can` false, `asOf` 0) with `configured: true` and the error; the clock then shows
  the panel with error text and all buttons disabled.
- TT-E5. The error is cleared only by a successful refresh. A cached snapshot with an error is never
  served from `getStatus` (it re-fetches).
- TT-E6. A refresh that fails with `auth` after the retry (`withSession`) reports the *rejected* text
  `TimeTracking rejected the stored login — re-enter your password.`; the session is left null.
- TT-E7. Concurrency: `refreshStatus` is not serialised. Poll tick, `getStatus`, and `book` may overlap;
  each publishes; last writer wins. `session` is a plain variable with no lock, so two overlapping
  logins can both run. Preserve behaviour; do not add serialisation that would change the order of
  published snapshots without recording it. One consequence worth testing: a refresh in flight when
  `disconnect` runs can publish its (configured) snapshot **after** disconnect's EMPTY, so the page and
  the server briefly show a status for an account that is gone, until the next `getStatus`/poll — and the
  poller is already stopped, so "next" means the next time the panel is opened. The panel's own
  disconnect path forwards `''` explicitly (4.8), which usually lands after that late push but is not
  ordered against it.
- TT-E8. The TimeTracking client is the platform `fetch` in the main process: it uses the operating
  system's or Node's default TLS validation and **not** `trusted-certs.json`, so a TimeTracking install on a
  self-signed certificate fails with kind `network` (`Could not reach the TimeTracking server.`) even if the
  same host was "trusted" for the pixel-agents server. The native client may keep that behaviour; using the
  trust store would be an intentional extension and is OPEN (Q-05).
- TT-E9. **quirk** The poller does not stop on a persistent `auth` or `forbidden` error; it keeps logging in
  every 60 s with the stored credentials (and could contribute to account lockout on a rejected password).
- TT-E10. **quirk** `describe` for `http` uses `err.status`; the 403 path is `forbidden` and the 401 path is
  `auth` for every endpoint including login (so a wrong password on the login endpoint is `auth`).
- TT-E11. Time zone and clock: `completedMs` and the day window use the machine's local zone at the moment
  of the call; `offsetTimestamp` uses the offset at the booking instant; DST transitions are handled by the
  platform's date library, not by this code. A native implementation must use the same local-zone
  semantics, with the IANA name taken from the OS zone.
- TT-E12. `runningSince` is clamped to local midnight: an entry begun yesterday shows today's total from
  00:00 (and `completedMs` clamps closed entries the same way).
- TT-E13. `getEntriesForDay` drops entries without a finite `id` (`parseEntry` null) silently.
- TT-E14. Redirects: the platform fetch follows them; per the Fetch standard the `Authorization` header is
  stripped on a cross-origin redirect. The native client must not forward the bearer cross-origin.

### Updater

- U1. Nothing runs by itself in the shell (SHELL-32); the version gate's one automatic `check()` on a
  protocol mismatch is the exception, from the page (SHELL-57). A `check()` contacts the feed but
  downloads nothing.
- U2. `check()` and `download()` never reject: every failure is a result value. `install()` can throw if
  called with no downloaded update; the bridge returns whatever it returns, the client calls it only after a
  successful download.
- U3. `download()` without a preceding successful `check()` fails inside the library with
  `Please check update first` and is returned as `{ok:false, error}`.
- U4. A registered `error` listener always exists, to avoid an unhandled-event crash; the same error is
  also pushed as `{t:'error'}` and logged `[updater] <message>`. None of the three consumers subscribes
  to `error` events (they read the `check`/`download` results instead), so the push is informational.
- U5. The updater is constructed lazily on the first `check`/`download`/`install`, and only on a
  supported build (`support()` runs first), so an unsupported build never loads electron-updater at all.
- U6. `install()` without a prior successful `download()` is reachable only by a direct bridge call; no
  consumer does it. `quitAndInstall` triggers `before-quit`, so close-to-tray cannot swallow it.
- U7. The `progress` payload is electron-updater's raw numbers: `percent` is a float 0-100 (consumers round
  it), `transferredBytes`/`totalBytes` are bytes.

### Boot/sign-in contract with the shell (SHELL-53)

- B1. `getServerUrl()` returns null or `''` -> connection screen; the entered URL is validated by the
  screen and stored with `setServerUrl` on success.
- B2. `getToken()` returns null or `''` -> sign-in screen; the issued token is stored with `setToken`; if
  `setToken` rejects, the sign-in screen shows the keyring message and the user stays signed out.
- B3. Auth recovery and sign-out call `clearToken()` and then `reload()`; sign-out first sends
  `POST <origin>/desktop/signout` with `Authorization: Bearer <token>` and `cache: no-store`, best effort.
  The native client's reload is "re-run the boot flow in process".
- B4. The desktop sends bearer tokens on its own fetches because a cross-origin request from the bundle
  carries no cookie (`AGENTS.md`, security section); the native client has no cookie jar and must send the
  bearer on every authenticated HTTP request.

---

## 7. What depended on a browser or Electron API, and what that API was doing for it

| Electron / platform API used | Where | What it was doing | Native replacement obligation |
|---|---|---|---|
| `BrowserWindow` | `main.ts:457-504` | window, close event, hide/show/focus/restore/minimised state | native window with the same state queries; a veto-able close request |
| `app.requestSingleInstanceLock` + `second-instance` | `main.ts:551-571` | per-userData single instance and IPC to the first instance | a lock + local socket (or platform equivalent) in the **native** directory, forwarding "reveal" |
| `Tray`, `Menu`, `nativeImage` | `tray.ts` | StatusNotifierItem on Linux (D-Bus), menu bar item on macOS, notification area on Windows; HiDPI `@2x` pickup | cfg-gated tray behind a trait; Linux needs StatusNotifierItem + a DBusMenu with checkbox items; supply the `@2x` images; macOS template/colour handling is a native decision |
| `app.badgeCount` | `tray.ts:309` | dock badge (macOS), Unity launcher count (Linux) | macOS dock tile badge; on Linux a no-op unless a Unity-launcher-API provider exists; Windows overlay icon is a native decision (not previously implemented) |
| `Notification` | `main.ts:408-421` | libnotify / NSUserNotification / toast, with click callback | notification service with click action; Linux needs a daemon that reports clicks (capability-dependent) |
| `safeStorage` | `main.ts:277-304`, `settings.ts` | OS keystore-backed AES key + file ciphertext | Secret Service on Linux, Keychain on macOS, DPAPI/Credential store on Windows; refuse to persist plaintext |
| `session.setCertificateVerifyProc` | `main.ts:250-272` | intercepts failed verification of the page's own connections | the native HTTP/WS client's certificate verifier consults the trust store; accept-by-fingerprint without changing the platform's decision for valid certs |
| `dialog.showMessageBox` | `certTrust.ts`, `updater.ts` | native modal with buttons, default and cancel ids, optionally attached to a window | native modal dialogs with the same buttons and defaults |
| `desktopCapturer`, `setDisplayMediaRequestHandler` | `main.ts:342-399` | enumeration of screens/windows and granting one to `getDisplayMedia` | portal/native capture source choice (outside the shell spec's rendering scope); the id-prefix rule `screen:` and one-shot consumption are behaviours to keep if sources are enumerated |
| `shell.openExternal` | `main.ts:506-513` | open a URL in the default browser | same, `http`/`https` only |
| `protocol.handle('app')` + `registerSchemesAsPrivileged` | `main.ts:84-93, 531-536` | serve the Vite bundle from the asar with a stable secure origin | not applicable (no webview); the native client does not serve or load `client/dist` |
| `webContents.reload/toggleDevTools`, contextBridge/ipcRenderer | `preload.ts` | the renderer-to-main RPC | an in-process service API with the bridge semantics of 3.1 |
| `globalShortcut` | `mumble/hotkeys.ts` | system-wide mic/deafen hotkeys | voice spec |
| `Menu.setApplicationMenu(null)` | `main.ts:580` | no menu bar, no Alt-reveal | no menu bar (macOS minimal system menu is an OS requirement) |
| `app.setAppUserModelId` | `main.ts:585` | Windows toast attribution | set an equivalent AUMID in the Windows build |
| `app.commandLine.appendSwitch('password-store', ...)` | `main.ts:525-527` | force the libsecret backend regardless of DE name | the native keystore must work on tiling compositors with a Secret Service provider (gnome-keyring or KWallet's `org.freedesktop.secrets`), without keying off the desktop name |
| `electron-updater` (generic provider, AppImage swap, NSIS silent) | `updater.ts` | feed parsing (`latest*.yml`), download, signature/sha512 check, in-place replace, relaunch | native updater against a **native** feed (SHELL-26; Q-03) |
| `app.getPath('appData')`, `userData` | `appPaths.ts` | per-user directories | `directories`-style resolution of config dir per platform |
| Node `fetch`, `AbortSignal.timeout` | `client.ts` | HTTP with a 10 s ceiling | HTTP client with a total timeout, rustls or platform TLS |
| `Intl.DateTimeFormat().resolvedOptions().timeZone` | `client.ts:83` | IANA zone name for the query parameter | OS zone lookup (`/etc/localtime`, `TZ`, macOS system API) |
| `execFile('gdbus', ...)` | `tray.ts:281-289` | ask the session bus about the StatusNotifier host | prefer the D-Bus API directly; the answers (`absent`/`unknown`/`present`) are the contract |
| `setInterval(...).unref()` | `service.ts:240-241` | poll that does not hold the process open | a background task that does not prevent exit |
| DOM, `fetch`, timers, `innerHTML` | `TimeTrackingUI.ts` | the clock face | native UI reproducing 4.8 |
| `document.hidden`, `document.hasFocus()` | `matrix/MatrixUI.ts:433` | "is the user looking at the app" for notification suppression | a synchronous window-state query (SHELL-54, 3.12) |
| Chromium `backgroundThrottling` (default on) **[external]** | implicit | a hidden/minimised page stops rAF and throttles timers but keeps its sockets | render on demand; when hidden render nothing but keep networking and heartbeats (SHELL-55, 4.11) |
| No permission handler (Electron default: grant) **[external]** | implicit in `main.ts` | page gets mic/camera/notifications without an in-app prompt | no in-app prompt; macOS usage-description keys in the bundle (SHELL-56, P-09) |
| page `<title>`, `desktopName` | `client/index.html:7`, `package.json` | window title, Wayland app_id / X11 `WM_CLASS` | set title and app_id explicitly (SHELL-59, Q-08) |

---

## 8. Parity oracle

Everything below can be produced against the TypeScript original without a server change and without
touching the user's desktop. Fixtures live under `native/crates/<name>/tests/fixtures/` and are
generated by a script that calls the real TS code, never hand-written.

### 8.1 Pure-function golden fixtures (generate by running `desktop/src/timetracking/*` and `shared/src/timetracking.ts`)

- **F-01 `statusFromEntry`**: the full cross product of `firstBookingType` in the ten `BookingType`
  values plus `null` plus two unmapped strings, `lastBookingType` in the same set, `running` in
  {true,false}. Output: `WorkStatus`. (Existing tests assert only a subset, `protocol.test.ts`.)
- **F-02 `bookingForAction`**: for each action, allowed lists covering: empty; each single booking in each
  direction; COMING+HOMEOFFICE; BREAK+LEAVING; BREAK only; BUSINESS_TRIP ending; duplicates; unknown
  direction strings (after `parseAllowed`). Output: the chosen `{bookingType,bookingDirection}` or null.
- **F-03 `normalizeBaseUrl`**: ~60 inputs (the table in 5.4 plus IDN hosts, uppercase hosts, default
  ports, userinfo, query, fragment, `/api`, `/API`, `/api/`, `//`, 299/300/301 characters, whitespace, non-strings).
  `settings.ts` imports `electron` at module load, so the fixture generator must re-extract the
  function body (it is 12 lines) rather than import the module.
- **F-04 date helpers**: `offsetTimestamp`, `zonedTimestamp`, `localDay` for fixed instants in at least
  `Europe/Berlin` (across both DST transitions), `America/St_Johns` (`-03:30`), `Asia/Kolkata`
  (`+05:30`), `UTC`, and the epoch edge. Generate by running Node with `TZ=<zone>`.
- **F-05 query encoding**: the exact query string produced for `getEntriesForDay` and
  `completeEntry` (`fromDate=2017-01-08T00%3A00%3A00%2B01%3A00%5BEurope%2FBerlin%5D&...`).
- **F-06 token parse**: `expires_in` in {absent, 0, 29, 30, 31, 300, 301, string, null, negative};
  expected `expiresAt - now` (with an injected clock).
- **F-07 entry/allowed parse**: JSON entries with missing id, string id, null account, unknown directions,
  empty booking types, non-array `allowedBookings`.
- **F-08 snapshot derivation**: since `refreshStatus` and `completedMsToday` are not exported, the
  generator replicates their bodies verbatim (30 lines) in a harness that takes `{current, today, now,
  zone}` and prints `WorkSnapshot`. Cases: no entries; running entry that began yesterday; closed entries
  spanning midnight; `current.running` false with a running entry in the day list; malformed dates;
  DST-change day; entries on both sides of midnight.
- **F-09 `formatWorkedTime`**: 0, 59 999, 60 000, 3 599 999, 3 600 000, 12:00, negative, `NaN` (floor of
  NaN is NaN: `Math.max(0,NaN)` is NaN and the output is `NaN:NaN`; record it and decide, Q-06).
- **F-10 `notify` truncation and `setUnreadCount` normalisation**: strings with surrogate pairs at the
  cap boundaries; non-number counts (`'5'`, `NaN`, `Infinity`, `-3`, `2.9`).
- **F-11 tray menu**: the structure and labels for `(unread in {0,1,2,100}) x (voice.connected) x (micOn)
  x (deafened) x (closeToTray)` as data, from `buildMenu` (needs a recording shim for `Menu`).
- **F-12 config merge**: sequences of `writeConfig` patches (including `undefined`, unknown keys, corrupt
  prior content, two concurrent writes) with the resulting file bytes.
- **F-13 `userDataDir.resolveUserDataDir`** is pure and has its own test (`userDataDir.test.ts`); the
  native client does not migrate, so no fixture is needed beyond "never writes".
- **F-14 trust-store file**: round-trip files with mixed valid/invalid entries.
- **F-15 TimeTracking UI decisions**: the panel state chosen by `renderClock` and the button
  enabled/tooltip values for `(api present) x (settings null | configured | unconfigured with
  keychainAvailable true/false) x (snapshot null | each status | error) x (busy)`, generated by running
  `TimeTrackingUI` under a DOM shim (it touches only `document`, timers and the bridge). Includes the
  total-string for injected `now` / `runningSince` / `completedMs`.
- **F-16 updater-consumer strings**: for each consumer in 3.13, the label/tooltip/status text produced for
  every `check` result, `download` failure and progress value, from the TS functions with a fake
  `UpdatesApi`.

### 8.2 Recorded transcripts

- **T-01 mock TimeTracking server**: a small HTTP server (written for the test; no vendor install is
  available) that records method, path, query, headers and body for each request and returns scripted
  JSON/status/delay. Run the TS client (`desktop/src/timetracking/client.ts` is import-free of electron)
  and the native client through the scenarios: login ok; login 401; login 500; refresh ok; refresh fail
  then login; 401 on a data call then retry; 403; timeout (10 s, scripted delay); body > 2 MiB; empty 200;
  204; non-JSON; start; pause; end; booking not allowed; no open entry. Compare the **request
  transcripts** byte for byte (after masking timestamps and the zone) and the returned
  `{ok,error,snapshot}` values.
- **T-02 `workStatus` end to end**: an isolated server (per the task's start command), two headless
  clients; assert the sent messages for: first snapshot, repeated snapshots, disconnect (empty), zone
  change re-send, and that a read of the second client's synced `workStatus` goes `''` 5 minutes after the
  last report (use a shortened wait only by observing the server constant, not by changing it).
- **T-03 `/timetracking/config`** with and without a bearer, with and without `TIMETRACKING_URL`.
- **T-04 update dialogs**: transcripts of the sequence of dialogs for each `check` result using a fake
  feed (a local HTTP server serving `latest*.yml`) — for the native updater with its own feed.

### 8.3 Observable shell behaviour

- **O-01 tray over D-Bus**: with the native process running, `busctl --user tree
  org.freedesktop.StatusNotifierItem-<pid>-1`, then read `Id`, `Title`, `ToolTip`, `IconPixmap`, and the
  `com.canonical.dbusmenu` `GetLayout`. Expect: item present; `Id` containing no `/` and not
  `@pixel/desktop_...`; tooltip `Pixel Agents` or `Pixel Agents — N new messages`; menu items in 3.3
  order with the right `enabled`/`toggle-state`. Do this in a private D-Bus session with a test
  StatusNotifierWatcher (so nothing touches the user's panel).
- **O-02 single instance**: start two native processes in a private runtime dir; the second must exit
  without creating a window and the first must report one reveal; verify it does not touch
  `~/.config/pixel-agents` (compare a hash of that directory's file list and mtimes before and after).
- **O-03 read-only import**: run the native client against a **copy** of a recorded Electron userData
  directory (and, separately, against the real one with write permission removed via a read-only bind or a
  sandboxed `strace` assertion of no `open(O_WRONLY|O_RDWR|O_CREAT)` under it): the import must yield the
  same `serverUrl`, `closeToTray`, trust entries and TT settings as `readConfig`/`loadTimeTrackingSettings`.
- **O-04 safeStorage vectors**: generate ciphertexts with a real Electron against a scratch userData
  directory and a throwaway Secret Service (private D-Bus session with a test keyring daemon), headless
  (Electron's headless Ozone platform; never the user's compositor); record the keyring item's attributes,
  the ciphertext and the plaintext; assert the native decryptor reproduces the plaintext, and that
  decrypting the real files on the development machine (v11, 51 bytes) works **or degrades to absence**.
  Without a throwaway keyring the only honest evidence is the algorithm described in 5.3; mark that
  half untested in the result.
- **O-05 headless window**: with offscreen windowing, drive close with close-to-tray on/off, `closeWindow`,
  quit, reveal-after-hide, and assert window state transitions of 4.2.
- **O-06 notification**: capture the freedesktop `Notify` call on a private bus (`dbus-monitor`) and assert
  `summary`, `body`, and hints (`suppress-sound` for `silent`), plus truncation.
- **O-08 attention**: with the native window focused, unfocused, minimised and hidden, assert
  `appFocused()` returns true only in the first case, and that a Matrix notification for an ordinary
  message is suppressed only while the chat panel is open **and** the window is focused.
- **O-09 message count per booking**: against the mock TimeTracking server and an isolated pixel-agents
  server, assert the `workStatus` message sequence for: app start (configured), opening the clock,
  a successful booking (three sends), a refused booking (two), disconnect (EMPTY push plus the panel's
  explicit `''`). Part of T-02.
- **O-07 resource budget**: not a parity matter but a Why-this-rewrite one: with an account configured, the
  poller is the only periodic wakeup the shell owns (60 s); an idle shell must show no other timers. Record
  wakeups per minute with a tracer in the idle case.

### 8.4 What cannot be proven from here

- The vendor API itself (no install). The mock records what the Electron client sends, not what the real
  system accepts.
- macOS and Windows behaviour (dock badge, AUMID toasts, DPAPI) from a Linux machine.
- GNOME-with-extension behaviour of the tray (documented upstream issue).
- Wayland portal capture.

---

## 9. Open questions and unverified facts

These are not server changes, so none goes to `OPEN.md` as a blocker; they are decisions or facts the
implementer must settle. Each is also the reason a statement above is marked **[external]** or **quirk**.

- Q-01. Name of the native userData directory (must not be `pixel-agents`).
- Q-02. Whether to import the Electron `pixel-token.bin` and `timetracking-secrets.bin`. Needs the Linux
  keyring item attributes (P-07) and a decision on whether reusing another application's keyring secret
  is acceptable. Default recommendation: import non-secret settings only, and ask the user to sign in
  again.
- Q-03. Update feed for the native client: it must **not** be `releases/download/latest` with
  `latest*.yml`, which serves Electron packages. A different channel or path is required, which is a
  release-pipeline decision outside `native/`.
- Q-04. Whether the native client honours `pixel-config.json`'s `closeToTray` on import (a stored `true`
  from a user with a working tray).
- Q-05. Whether TimeTracking should use the trust store (TT-E8).
- Q-06. `formatWorkedTime(NaN)` renders `NaN:NaN`; a native port should map it to `0:00` only if the
  original never produces it. It cannot today: `completedMs` is a sum of finite numbers and `runningSince`
  is finite or null, so the input is always finite. Port as written; add a guard only if a type system
  forces one.
- P-01. Chromium `fingerprint` string form and whether `hostname` includes a port (5.3, 3.6).
- P-02. macOS behaviour of `Menu.setApplicationMenu(null)` (E8), including whether the clipboard and
  Cmd+Q/Cmd+W shortcuts survive it. The native macOS build ships a minimal real menu regardless.
- P-03. Whether the 10 s TimeTracking timeout covers body streaming in the runtime's fetch (3.7).
- P-04. Electron `safeStorage` formats per platform (5.3), verified only for the `v11` prefix and length on
  Linux.
- P-05. Windows taskbar unread indicator is not implemented in Electron here; whether the native client adds
  one is a design choice.
- P-06. The `Notification` icon: Electron uses the app icon; the native client needs an installed icon.
- Q-07. macOS window close: reproduce Electron's "closed but alive, page gone" state (4.11; workStatus
  expires, voice drops) or treat a macOS close like close-to-tray hide. The latter is kinder and cheaper;
  it is a deliberate deviation and must be recorded if chosen.
- Q-08. The native app_id / `WM_CLASS` / desktop-file name: reuse `pixel-agents` (groups under the
  Electron launcher entry and its pinned-taskbar slot) or a distinct one (both clients can be installed
  side by side). Tied to Q-01 and to whether both may run at once.
- Q-09. What the HUD's `🛠` does in the native client (no web DevTools): a native debug/perf overlay, or
  hide the button. Hiding it changes the menubar layout.
- P-08. macOS tray left-click: whether `click` fires when a context menu is set (SHELL-19).
- P-09. Electron's default macOS `Info.plist` usage descriptions (microphone, camera) and the screen
  recording TCC flow; the native bundle must supply its own `NSMicrophoneUsageDescription` and
  `NSCameraUsageDescription` or macOS denies access without asking.
- P-10. Lifetime of an Electron `Notification` that is not referenced after `show()` (click handler
  possibly lost to GC); and the exact `app_name`/`desktop-entry` hint values Electron sends to the
  freedesktop notification server.
- P-07. Linux keyring item identity for `gnome-libsecret` under app name `Pixel Agents` (it is set before ready
  by `app.setName`, but the moment Chromium reads the name for the keyring entry is **[external]**).

No stubs, `todo!()`, or untested paths exist as a result of this task: it is a specification only. Nothing
in `native/` other than this file was created, and nothing outside `native/` was modified.
