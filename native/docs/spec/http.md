# Spec: HTTP surface and authentication

Status: compatibility spec for the native Rust client. Describes what the current
Electron client (`desktop/` + `client/`) does against the UNCHANGED server. The server and
`PROTOCOL_VERSION` (31 at the time of writing, `shared/src/protocol.ts:111`) are the fixed
contract. Where this document says "observed", the behaviour was checked on 2026-11-26
against an isolated server (`PIXEL_STREAM_PORT=25917`, scratch data dir, `MOCK=8`, stopped
afterwards by PID). Everything else is quoted from code, with `file:line`.

Revised 2026-11-26 by a completeness review against the code (added HTTP-37..HTTP-44 and
sections 3.9a, 3.10a, 3.10b, 3.18a-c, 3.21, 3.22; corrected 3.4, 3.6, 3.14-3.20 and the
fixtures). Items marked "from code" in that revision were read, not observed live.

Line references are to the repository state at commit `e830e13b`. `auth.ts` means
`server/src/auth.ts`, `signin.ts` means `client/src/screens/signin.ts`, and so on.

---

## 1. Purpose and boundaries

### 1.1 What this spec covers

Everything the client does over plain HTTP(S), and everything that decides whether a request
is allowed to happen:

- choosing and validating the server (origin), probing `/health`;
- obtaining a session: password, admin-token registration, TOTP second step, OIDC desktop
  pairing;
- holding the session (bearer token) and attaching it to every request;
- ending the session (sign-out, change server, reauth after a rejected token);
- the matchmake HTTP step and the auth part of the WebSocket join (not the room protocol);
- every HTTP fetch of art (`sets.json`, tilesets, atlas, ref images, `/art/*`, TV pictures);
- every HTTP upload (character/pet/avatar sheets, TV pictures);
- session revocation as seen by the client, request ordering and retry policy;
- the network environment Chromium supplied implicitly (proxy, trust store, timeouts);
- which routes and resources the desktop client must NOT fetch from the server;
- account routes the world UI calls (TOTP settings, SSO link);
- TLS certificate trust (trust on first use);
- the small amount of on-disk state the shell keeps (server URL, token, trusted certs).

### 1.2 What it does not cover (see sibling specs)

| Not here | Where |
|---|---|
| Colyseus room protocol after the seat reservation: join frame layout, schema decode, `m` messages, patches, reconnect | wire/room spec |
| What `layoutLoaded`, `characterSpritesLoaded`, `tvScreens` etc. contain | wire/room spec (this spec only says how the URLs inside them are FETCHED) |
| Rendering, the atlas, texture handling | renderer spec |
| Mumble (TLS socket to a voice server), TimeTracking, Matrix, LiveKit | their own specs; they appear here only where they call the pixel-agents server |
| Auto-update (`desktop/src/updater.ts`) | updater spec |
| Admin panel screens (`client/src/admin/`) | admin spec; its HTTP calls are listed in 3.12 |

### 1.3 Ground rules inherited from the repo

- The client never decides who it is. Every authorization outcome is resolved server-side from
  the session (AGENTS.md "Security"). The native client sends a bearer and nothing else about
  identity.
- Desktop auth is **bearer only**. The Electron renderer runs from `app://bundle`, a different
  origin from the server, so no cookie is ever stored or sent (`room.ts:28-45`,
  `room.ts:111-120`). The native client has no cookie jar and must not implement one.
- No relative URLs to the server: every path is joined onto the configured origin
  (`room.ts:37-45`). In native this is simply "one function builds all URLs".

---

## 2. Feature inventory

IDs are stable. Section 3 gives the exact contract for each.

| ID | Behaviour |
|---|---|
| HTTP-01 | Server origin: user text is validated to an `http:`/`https:` URL with a host and reduced to its bare origin; all HTTP paths and the WebSocket endpoint derive from that single origin (`http`->`ws`, `https`->`wss`). |
| HTTP-02 | Health probe: `GET {origin}/health`, `cache: no-store`, success means a 2xx status, any exception means "down". No authentication. |
| HTTP-03 | Boot routing: saved URL skips the connection screen; saved non-empty token skips sign-in; an unreadable token counts as absent. |
| HTTP-04 | Connection screen: validate, set origin, probe, persist; rollback of the origin on any failure; two fixed error strings. |
| HTTP-05 | Login id normalization (trim, lowercase, strip non-printable-ASCII, cap 32) applied before sending, byte-identical to the server's. |
| HTTP-06 | Password sign-in: `POST /desktop/token` `{username,password}` -> `{token}`. |
| HTTP-07 | Account creation / admin promotion: same endpoint with `token` (admin token) present; client refuses an empty token locally. |
| HTTP-08 | Sign-in result interpretation, including the exact (lossy) handling of 401 / 403 / 429 / network failure. |
| HTTP-09 | TOTP second step: 401 `{totpRequired,ticket}` -> `POST /desktop/token/totp` `{ticket,code}`; restart rule via `ticketAlive`. |
| HTTP-10 | Provider probe: `GET /auth/oauth/config` decides whether the "Sign in with <label>" button exists. Any failure = no button. |
| HTTP-11 | OIDC desktop pairing: `POST /desktop/oauth/start`, open `authUrl` in the SYSTEM browser, poll `POST /desktop/oauth/token`, cancel, deadline. |
| HTTP-12 | Token storage: persisted only encrypted by an OS secret store; if none exists the sign-in cannot complete and a specific message is shown. |
| HTTP-13 | Authenticated GET/POST helper (`serverFetch`): path joined onto the origin, absolute http(s) URLs pass through, `Authorization: Bearer <token>` added when a token exists. |
| HTTP-14 | Room join auth: matchmake POST with bearer and `credentials: omit`, body `{zone,arrive,zonePassword}`; WebSocket query `_authToken`. |
| HTTP-15 | Join failure classification (`isAuthError`, `isForbiddenError`, `isZoneLockedError`) and the exact consequence of each. |
| HTTP-16 | Reauth after a rejected token: clear token, show sign-in, reload. |
| HTTP-17 | Sign-out: best-effort `POST /desktop/signout`, always clear the local token, show sign-in, reload. |
| HTTP-18 | Change server: confirm, best-effort signout, clear token AND server URL, reload (returns to the connection screen). |
| HTTP-19 | Session lifetime: server session is 7 days from its LAST USE — sliding since 2026-12-18 (any authenticated HTTP call or join past half-life renews it server-side); no refresh call exists or is needed, the token itself never changes. |
| HTTP-20 | The server's GET gate: what a native client sees without / with a bearer (401 JSON for non-HTML requests). |
| HTTP-21 | `sets.json`: fetched once per run, shared by two loaders, a failure is not cached. |
| HTTP-22 | Tileset art: baked sheets, furniture atlas manifest + image, ref images, with the exact cache policy and the atlas size cross-check. |
| HTTP-23 | Art GET `/art/<kind>/<id>[?v=hash]` for character, pet, effect, vehicle sheets; ETag / 304 / immutable caching. |
| HTTP-24 | Art save: `POST /art/avatar`, `POST /art/asset/<type>/<name>` with PNG body and `X-Pixel-Sheet` header; error reason shown to the user. |
| HTTP-25 | Television upload: ticket from the room (`tvScreenReady`), `POST /tv/screen` and `POST /tv/screen/clear` with `X-Pixel-Tv`; client-side packing rules. |
| HTTP-26 | Television picture fetch: `GET /tv/<zone>/<tile>/<hash>` with bearer, URL taken from synced state. |
| HTTP-27 | Two-factor settings: `/account/totp*` routes, status, setup, enable, cancel, disable, recovery. |
| HTTP-28 | SSO account link from Settings: `/auth/oauth/link/{status,start,poll,disconnect}`; the confirmation happens in the system browser. |
| HTTP-29 | Other bearer REST calls the desktop shell makes (`/mumble/config`, `/timetracking/config`, `/arcade/*`, `/admin/*`) and which of them need a bearer. |
| HTTP-30 | TLS trust on first use: verify normally; for a failing certificate ask the user, remember (host, fingerprint). |
| HTTP-31 | `trusted-certs.json` format and fingerprint format. |
| HTTP-32 | Per-user state directory and its three files (`pixel-config.json`, `pixel-token.bin`, `trusted-certs.json`). |
| HTTP-33 | External links: only `http:`/`https:` URLs are opened (system browser), everything else ignored; the app never navigates itself to a server page. |
| HTTP-34 | Server-gone recovery: after the socket closes with a code other than 1000 and not the kick code, poll `/health` every 2 s (first after 1.5 s), then reload the app. |
| HTTP-35 | Zone selection inputs to the join (`zone` slug validation, last-zone memory, one-shot `arrive`). |
| HTTP-36 | Protocol-version gate input: the `protocol` number the room sends after join; mismatch handling is client UI but is triggered by data on this path. |
| HTTP-37 | Session revocation: every server-side event that kills the bearer (own password change, admin password reset, disable, delete, signout, 7 days without use) and what the client sees for each, including the misleading "An admin kicked you" card after the user's OWN password change. |
| HTTP-38 | Client-bundle resources (`fonts/`, `sounds/`, `charparts/`, `deepfilter/`, `mediapipe/`, `jsdos/`, `emulatorjs/`) are never fetched from the server by the desktop client; the native client bundles what it needs. |
| HTTP-39 | Loading-phase request ordering: atlas (and with it `sets.json`), effect and vehicle sheets start BEFORE the join; tilesets after the layout message; ref images after that; character/pet/avatar sheets on their messages; 15 s deadline. |
| HTTP-40 | URLs pointing at the server that are SHOWN to the user (meeting-room share link) are built from the server origin; the Electron client builds them from `location.origin` and therefore hands out `app://bundle/meet/<slug>` (bug, not parity). |
| HTTP-41 | Routes the desktop client never calls (browser-only or third-party): `/`, `/login`, `/login/totp`, `/register`, `/logout`, `/auth/oauth/start`, `/auth/oauth/callback`, `/auth/oauth/link/confirm`, `/meet/*`, zone push, `/feed`. |
| HTTP-42 | Network environment the Electron client inherits from Chromium and the native client must decide explicitly: OS proxy configuration, OS trust store, request timeouts (none client-side today). |
| HTTP-43 | In-world `iframe` actions: only `https://` URLs, shown EMBEDDED in a side panel or overlay (sandboxed iframe), not in the system browser; popups from inside go external. |
| HTTP-44 | Failure/retry policy per fetched resource class (sets.json retried on next call, tilesets all-or-nothing, atlas optional, ref images 3 tries, placement images re-requested on rebuild, character/pet sheets NOT retried, TV pictures retried on next reconcile, effect/vehicle sheets once). |

---

## 3. Contracts

### 3.1 Server origin (HTTP-01)

`normalizeServerOrigin(raw)` (`client/src/screens/connection.ts:32-44`):

1. `trim()`; empty -> invalid.
2. Parse as a URL (WHATWG). Parse failure -> invalid. Note: input without a scheme
   (`server.example.com`) FAILS to parse and is therefore invalid; there is no scheme guessing.
3. `protocol` must be exactly `https:` or `http:` (`connection.ts:21`). Everything else
   (`javascript:`, `file:`, `data:`, `ftp:`) -> invalid.
4. `hostname` must be non-empty.
5. Result is `url.origin`: scheme + host + port only, lowercased scheme/host, default ports
   elided (`https://x:443` -> `https://x`), path, query, fragment and embedded credentials
   (`user:pw@`) dropped.

Error strings, exact (`connection.ts:23-24`):

- invalid: `Enter a valid http(s) server URL`
- probe or persist failed: `Server unreachable — check the URL` (em dash U+2014)

Derived endpoints (`room.ts:18-20`, `room.ts:100-127`):

- HTTP base = the origin.
- WebSocket/Colyseus endpoint = origin with the leading `http` replaced by `ws`
  (`https://h` -> `wss://h`, `http://h:2567` -> `ws://h:2567`).
- Path join for HTTP (`room.ts:43`): if the argument matches `^https?://` it is used verbatim,
  otherwise `origin + ('/' if the path does not start with '/') + path`.

Browser-only special case, NOT applicable to native: when the page port is 5173 the origin is
`protocol//hostname:2567` (`room.ts:13`). Native has no page; ignore.

### 3.2 Health probe (HTTP-02)

`isServerUp()` (`room.ts:48-55`): `GET {origin}/health` with `cache: 'no-store'`. Returns
`res.ok` (status 200-299); any thrown error (DNS, refused, TLS rejected, abort) returns `false`.
No headers added, no bearer.

Server: `app.get('/health', ...)` -> `200 {"ok":true}` (`server/src/index.ts`, registered before
the auth gate; also on the anonymous allow-list `auth.ts:614`). Observed:
`HTTP/1.1 200`, `Content-Type: application/json; charset=utf-8`, body `{"ok":true}`.

`desktop().probeServer(url)` (`desktop/src/main.ts:308-324`) is an IPC that does the same from
Node (any non-http(s) scheme -> false; `new URL('/health', base)`), but **the connection screen
does not use it** (it calls `isServerUp`, i.e. the renderer's own `fetch`). That distinction
matters for TLS: the renderer fetch goes through the Chromium certificate verify hook (3.13),
the Node fetch in `probeServer` does not. Native must use ONE path (the trust-aware one) for the
probe.

### 3.3 Boot routing and connection screen (HTTP-03, HTTP-04)

`runDesktopBootFlow()` (`client/src/desktop/boot.ts:24-50`), in order:

1. Read saved server URL (`getServerUrl()`); a thrown/failed read = absent.
2. If saved URL is non-null and non-empty: set it as the configured origin **without
   re-validating or probing** (`boot.ts:32-34`). Otherwise show the connection screen, which
   sets the origin and persists on success.
3. Read saved token (`getToken()`); a thrown read = absent.
4. If token is null or `''`: show the sign-in screen (which stores the token on success).
5. Boot the world (`connect()` reads origin and token from the shell).

Connection screen submit (`connection.ts:170-205`), exact order:

1. Clear error. `normalizeServerOrigin(input)`; null -> show invalid message, focus, stop.
2. Remember `previous = configuredOrigin`. Disable input and button, label `Checking…`.
3. Set configured origin = candidate **before** probing (so `isServerUp()` derives from it).
4. Probe. If down: restore `previous`, re-enable, show unreachable message, stop.
5. Persist the origin via `setServerUrl(origin)`. If that throws: restore `previous`, show the
   same unreachable message, stop.
6. Remove the screen, resolve.

The input is pre-filled with the saved URL if any (`connection.ts:149-154`) and the text is
selected on mount when pre-filled. The input uses autocomplete `url`, placeholder
`https://server.example.com`. Title `Connect to server`, hint `Enter the address of the
pixel-agents server you want to join.` The screen never rejects; it loops until success.

### 3.4 Sign-in: password, registration, TOTP (HTTP-05 .. HTTP-09)

#### Login id normalization (HTTP-05)

Client (`signin.ts:76-82`) and server (`server/src/userStore.ts:61-67`) are the same function:

```
trim -> lowercase -> remove every char NOT in 0x21..0x7e -> slice(0, 32)
```

`toLowerCase` is Unicode lowercase (JS); after the strip only ASCII printable remains, so the
only Unicode-sensitive step is lowercase applied BEFORE the strip (e.g. `İ` lowercases to
`i` + U+0307, the combining mark is then stripped, leaving `i`). A native implementation must
lowercase with full Unicode case mapping first, then filter, then truncate to 32 ASCII chars
(truncation is by UTF-16 code unit in JS, equal to by char here because only ASCII remains).
Golden fixtures in section 8.

An empty result is rejected client-side with `Enter a login id.` (`signin.ts:54`) and never
sent. No password length check is done client-side (the constant `MIN_PASSWORD_LEN = 6` at
`signin.ts:51` is documentation only).

#### `POST {origin}/desktop/token` (HTTP-06, HTTP-07)

Request (`signin.ts:399-436`): `Content-Type: application/json`, `cache: 'no-store'`, no
Authorization. Body is JSON `{"username": <normalized id>, "password": <raw password>}`; the
key `"token"` is added **only** when the admin-token field is non-empty (register mode).
Password is sent exactly as typed (no trim). Admin token is `trim()`med
(`signin.ts:645`).

Register mode with an empty (after trim) token is refused locally with
`An admin token is required to create an account.` (`signin.ts:59`, `:646-650`), because the
server would otherwise treat a token-less body as a sign-in and answer
"Invalid login id or password.".

Server behaviour (`auth.ts:544-559`, `:341-347`, `:353-422`):

- Body parsed by `express.json()` (default 100 kB limit). `username` normalized as above,
  `password` = `String(body.password ?? '').slice(0, 256)`, `token` = first 512 chars.
- `String(body.token ?? '') !== ''` selects registration, else login (`auth.ts:420-422`).
- Login (`verifyLogin`):
  - empty id -> 401 `{"error":"Enter a login id."}` (observed)
  - throttled -> 429 `{"error":"Too many attempts — wait a minute and try again."}`
  - unknown id or wrong password -> 401 `{"error":"Invalid login id or password."}` (observed)
  - disabled account (checked after the password) -> 403 `{"error":"This account has been disabled."}`
- Registration (`verifyRegistration`):
  - server has no admin token configured -> 403 `Account creation is disabled on this server.`
  - empty id -> 401 `Enter a login id.`; throttled -> 429 (per-account throttle, and a
    global token-guess throttle of 20 failures / 60 s sliding)
  - wrong token -> 401 `Invalid admin token.`
  - token right, account exists and disabled -> 403 `This account has been disabled.`
  - token right, account exists -> becomes admin, returns it (a sign-in)
  - token right, new account, password not valid -> 401
    `A password (min 6 chars) is required to create a user.`; otherwise account created as admin.
    "Valid" is `isValidPassword` (`server/src/userStore.ts:17-19,70-72`): length (UTF-16 code
    units) between `MIN_PASSWORD_LEN = 6` and `MAX_PASSWORD_LEN = 128` inclusive, measured AFTER
    the 256-unit truncation above. So a 129..256-character password is refused with the
    (misleading) "min 6" text, and a password longer than 256 is cut to 256 and refused too.
    Login truncates to 256 the same way before the scrypt check. The native client sends the
    password untouched and does not pre-validate (parity: no client-side length check).
- Throttle constants: `MAX_LOGIN_FAILS = 10`, `LOGIN_FAIL_WINDOW_MS = 60_000` sliding, per
  login id, in memory (`auth.ts:282-283`); `MAX_TOKEN_FAILS = 20` global (`auth.ts:308`).
- If the account has TOTP on (`afterFirstFactor`, `auth.ts:432-434`): **401** with
  `{"error":"Two-factor sign-in is on for this account — update the app to enter your code.","totpRequired":true,"ticket":"<24 random bytes base64url>"}` (`auth.ts:548-556`).
- Otherwise: `200 {"token":"<sid>"}`. The token is a 32-byte random value, base64url
  (43 chars; observed length 43), and IS a row in the server's `sessions` table
  (`appStore.ts:123-129`).

#### Interpretation on the client (HTTP-08)

Quote of `requestToken` logic (`signin.ts:399-436`), to be reproduced exactly:

1. Transport exception -> error `Sign-in failed — check your connection and try again.`
   (`NETWORK_ERROR_MESSAGE`, `signin.ts:53`).
2. Status **401** only: parse JSON body (failure -> null).
   - `totpRequired === true` and `ticket` is a non-empty string -> go to the TOTP step with that
     ticket (the body's `error` is NOT shown).
   - else error = `body.error` if it is a string, otherwise the generic network message.
3. Any other non-2xx (including **403** disabled and **429** throttled) -> the generic network
   message. **The server's specific text for those two is therefore never shown by the
   current client.** This is a quirk; it is recorded here as the parity behaviour. A native
   client MAY improve it (show `error` for 403/429), which would be a deliberate divergence and
   must be noted in OPEN.md rather than done silently.
4. 2xx: parse JSON; `token` must be a non-empty string, otherwise generic network message.

While a request is in flight: all inputs and buttons are disabled; submit label becomes
`Signing in…`, `Creating account…` (register) or `Verifying…` (TOTP).

On success the token is stored (3.5) and the screen resolves; after a failure the login input
is focused and the error text is shown inline.

#### `POST {origin}/desktop/token/totp` (HTTP-09)

Request (`signin.ts:443-462`): `Content-Type: application/json`, `cache: 'no-store'`, body
`{"ticket": <string from step 1>, "code": <input text, UNMODIFIED>}`. The code input has
`maxLength = 16`, `inputmode=numeric`, placeholder `123456 or a recovery code`. Server body
limit 2 kB (`auth.ts:562`).

What the server accepts as `code` (`server/src/totp.ts`, `totpStore.ts:115-140`):
`normalizeCode` = `String(raw).slice(0,64)` with whitespace and `-` removed. If the result is
exactly 6 digits it is checked as RFC 6238 TOTP (SHA-1, `TOTP_STEP_SEC = 30`, 6 digits,
`TOTP_DRIFT_STEPS = 1`, i.e. the previous, current and next step) and a step is accepted only
if it is later than the last accepted one (a code cannot be used twice, also not by two
concurrent sign-ins). Otherwise it is tried as a recovery code: 10 codes per enrolment, shown
as `xxxxx-xxxxx` (10 characters from `abcdefghjkmnpqrstuvwxyz23456789` plus a dash),
normalized by lower-casing and dropping everything outside `[a-z0-9]`, single use. The client
therefore must not strip, trim or upper-case anything itself.

Server (`auth.ts:441-456`, `:562-568`; ticket store `server/src/mfaTickets.ts`):

- ticket = `String(body.ticket).slice(0, 64)`; unknown/expired ->
  401 `{"error":"That sign-in expired — enter your password again.","ticketAlive":false}`.
- account throttled -> 429 `{"error":"Too many attempts — wait a minute and try again.","ticketAlive":true}`.
- wrong code -> 401 `{"error":"That code is not right.","ticketAlive":<ticket still alive>}`;
  each wrong code counts on the per-account throttle AND on the ticket (`MFA_TICKET_MAX_TRIES = 5`
  spends the ticket).
- right code -> ticket consumed; if the account was disabled meanwhile
  403 `{"error":"This account has been disabled."}` (note: no `ticketAlive` field here, see below);
  else `200 {"token":"<sid>"}`.
- Ticket TTL `MFA_TICKET_TTL_MS = 5 min` (`mfaTickets.ts:14`), cap 10 000, in memory.

Client interpretation (`signin.ts:455-462`):

- `res.ok` and non-empty string `token` -> token.
- Otherwise error text = `body.error` if string else the generic network message, and
  `restart = res.ok || body.ticketAlive !== true`. So: a body with `ticketAlive: true` keeps the
  code step (select the code input, show the error); anything else (ticket gone, disabled
  account without the field, unparsable body, a 2xx without token) sends the user back to the
  password step, clears the password field, shows the error.
- Transport exception -> generic message, `restart: false` (stay on the code step).

Mode switching rules (`signin.ts:594-608`, `:751-753`): leaving the TOTP mode, or pressing
"Change server" while in it, discards the ticket ("a ticket belongs to the server that issued
it"); the typed login id and password carry between sign-in and register modes; the admin
token field is cleared when returning to sign-in.

### 3.5 Token storage (HTTP-12, HTTP-32)

Electron (`desktop/src/main.ts:109-300`, `:431-435`):

- File `pixel-token.bin` in the user-data dir (3.14), content = `safeStorage.encryptString(token)`
  ciphertext (OS keychain backed). The plaintext is never written and never logged.
- `writeToken` THROWS when `safeStorage.isEncryptionAvailable()` is false:
  `safeStorage encryption unavailable; refusing to persist token in plaintext`.
- `readToken` returns `null` when encryption is unavailable, the file is missing, or
  decryption throws (corrupt, other OS key). Null is "absent": the boot flow goes to sign-in.
- `clearToken` = `rm -f pixel-token.bin`.
- Linux: forces `--password-store=gnome-libsecret` so any Secret Service provider is used
  regardless of desktop-environment name (`main.ts:515-523`). macOS/Windows use Keychain/DPAPI.

Client reaction to a failed store (`signin.ts:674-694`): the exchange already succeeded, so ask
`keychainAvailable()`; if false (or the call itself fails: assume true) show

- no keychain: `No system keyring available, so your sign-in cannot be stored securely. On Linux, start a keyring service (gnome-keyring or KWallet) and try again.` (`signin.ts:66-68`)
- keychain fine but write failed: the generic network message

and the screen STAYS (the user is not let in with a token that cannot survive a restart).

Parity statement for native: persist the bearer only through a platform secret store
(Secret Service / Keychain / Credential Manager), never in a plaintext file; if none exists,
fail sign-in with the no-keyring message. The native client does NOT need to read Electron's
`pixel-token.bin` (its encryption key lives in Electron's own keychain entry); the user simply
signs in once. This is a decision, not an oversight; see OPEN.md note in section 6.

### 3.6 OIDC desktop pairing (HTTP-10, HTTP-11)

#### Probe `GET {origin}/auth/oauth/config` (HTTP-10)

Client (`signin.ts:470-483`): `fetch(..., {cache:'no-store'})`, no auth. `!res.ok` -> no
button. JSON must have `enabled === true`; label = `data.label` if a non-empty string else
`single sign-on`. Any exception or parse failure -> no button. Button text
`Sign in with <label>`. The probe is repeated on: screen mount, every return from the TOTP
mode, after "Change server", and after a pairing ends (`refreshProvider`).

Server (`oidc/routes.ts:208-210`): always answers `200 {"enabled":<bool>,"label":"<string>"}`
(observed with no provider: `{"enabled":false,"label":"Zitadel"}`). Public.

The button and the "or sign in with a password" separator are hidden in the TOTP mode.

#### Pairing

1. `POST {origin}/desktop/oauth/start`, `Content-Type: application/json`, body `{}`,
   `cache: no-store` (`signin.ts:490-517`). Server body limit 1 kB. Success `200`:

   ```json
   {"authUrl":"<provider authorize URL>","deviceCode":"<43 char base64url>",
    "intervalSeconds":2,"expiresInSeconds":600,"label":"<label>"}
   ```
   (`routes.ts:247-253`, constants `pending.ts:31,33`). Failure statuses: `404
   {"error":"no identity provider is configured"}` (observed), `502 {"error":"Signing in with
   the identity provider failed. Try again, or use a password."}`.

   Client: `!res.ok` -> show `body.error` if string else
   `Could not start the sign-in — check your connection and try again.`
   (`PROVIDER_START_ERROR`, `signin.ts:65`); missing/non-string `authUrl` or `deviceCode` ->
   same message; `intervalSeconds`/`expiresInSeconds` default to 2 / 600 when not numbers;
   exception -> same message.

2. The client opens `authUrl` with `window.open(url, '_blank', 'noopener,noreferrer')`
   (`signin.ts:723`), which the Electron shell converts to `shell.openExternal` for http(s) URLs
   only (3.15). Native: open in the system default browser; never an embedded webview (a
   documented requirement: MFA/passkeys, and providers refuse webviews).

3. While waiting the OIDC button is the Cancel button, label
   `Cancel — waiting for your browser…`, and every other control is disabled except
   `Developer tools`, which `setLoading` deliberately never disables (`signin.ts:560-563`).
   The browser is opened only AFTER `/desktop/oauth/start` answered; a start failure shows the
   error and never opens anything.

4. Poll loop (`signin.ts:525-551`): `intervalMs = max(1000, intervalSeconds*1000)`;
   `deadline = now + expiresInSeconds*1000`; loop `while now < deadline`: **sleep first**, then
   if cancelled return, then `POST {origin}/desktop/oauth/token` with JSON `{"deviceCode":"..."}`
   (`no-store`):
   - HTTP **202** -> continue polling (server body `{"status":"pending"}`; the body is not read).
   - 2xx with non-empty string `token` -> success.
   - anything else (any other status, OR a 2xx whose body lacks a non-empty string `token`) ->
     stop with `body.error` if a string, else the generic network message
     `Sign-in failed — check your connection and try again.`. Server statuses: 401
     `{"error":...}` for expired/denied/unknown/refused-at-the-provider (observed:
     `{"error":"This sign-in request has expired — try again."}`; others carry the message the
     callback recorded, e.g. `The identity provider refused this sign-in.` or a provisioning
     refusal), 400 `that request is not a sign-in`.
   - a transport exception (the `fetch` itself throws) -> `continue` (keep waiting; the user is
     mid-login in a browser tab). An UNPARSABLE body on a non-202 is NOT retried: `res.json()`
     failing yields `null`, which lands in the previous bullet (generic message, pairing
     abandoned).
   - deadline reached -> `The sign-in took too long — try again.` The deadline is checked
     before each sleep only, so one last poll can go out up to `intervalMs` after it.
5. Cancel (click the button again): sets a flag; the loop notices after its current sleep;
   nothing is sent to the server, the pairing simply expires there. The screen stays in its
   waiting look (inputs disabled) until that sleep ends, i.e. for up to `intervalMs`; then it
   re-enables and re-probes `/auth/oauth/config` to restore the button label. If the user
   had already finished at the provider, the session the callback parked on the pairing is
   never collected: a live but orphaned `sessions` row exists until its 7-day expiry (nobody uses it, so it never slides)
   (harmless, nobody holds the sid).
6. On success the token goes through the same storage path as the password flow.

Server pairing semantics (`oidc/pending.ts`): flow and pairing TTL 10 min, cap 500 entries each
(oldest dropped), device code consumed on the first successful poll (`ready` is handed out
once), `MAX_POLLS = 600` per pairing then it dies with the expired message
(`pending.ts:185-217`). At the advertised 2 s interval 600 polls need 20 min, longer than the
TTL, so the cap is never reached by a conforming client. The token never appears in a URL.
The browser side ends on a self-contained "You are signed in — you can close this tab" page
(`routes.ts:489-492`).

### 3.7 Bearer attachment (HTTP-13, HTTP-14, HTTP-19, HTTP-20)

`serverFetch(path, init)` (`room.ts:37-45`):

```
headers = copy of init.headers
token   = await getToken()                 // from the secret store, read EVERY call, never cached
if token (non-null, non-empty): headers.set('Authorization', 'Bearer ' + token)
url     = path if ^https?:// else origin + '/'? + path
return fetch(url, { ...init, headers })    // default credentials mode, default cache mode
```

Notes: the header is overwritten if the caller set one. The token is re-read per call, so a
sign-out takes effect for the next request. No retry, no refresh, no 401 interception in this
helper: each caller decides what a 401 means. Callers that use it: every art fetch, `sets.json`,
tilesets, atlas, ref images, TV pictures, art saves, TV upload, TOTP settings, SSO link
(`client/src/art/sheet.ts:52`, `render/sprites.ts:380,572`, `net/tiledSheets.ts:45,94,134`,
`scenes/OfficeScene.ts:567,3447,5328,5399,5408,5426`, `ui/totpSettings.ts:44,83`,
`ui/tvDialog.ts` through the injected `fetch`, `render/tvScreens.ts` through the injected
fetch).

Server resolution of a bearer (`auth.ts:75-92`): `Authorization` must start with exactly
`Bearer ` (capital B, one space); the remainder (may be empty -> undefined) is the sid. The
session must exist, not be expired, and its user must exist and not be disabled; **a disabled or
deleted account stops working immediately for every route and for room joins.** Session TTL is
7 days from creation, hard expiry, no sliding renewal (`appStore.ts:22,123-141`). There is no
refresh endpoint; the only way to get a new token is to sign in again.

Server GET gate (`auth.ts:611-682`), what a native client must expect:

- Allowed without a session: `/login`, `/register`, `/health`, `/matchmake*`, paths under the
  client-build dirs `/assets/` (EXCEPT `/assets/tiled/`, refused), `/fonts/`, `/sounds/`,
  `/charparts/`, and files ending `.ico`/`.webmanifest`. `/arcade/content/` is never public.
  `/assets/tiled/**` is gated, so **sets.json, sheets, the atlas and ref images need the
  bearer** (observed: `GET /assets/tiled/sets.json` without a bearer -> `401
  {"error":"unauthorized"}`, with it -> 200).
- Every other GET without a valid cookie or bearer: if the request's `Accept` header contains
  `text/html` the answer is the login page (200 HTML) or, with SSO auto-redirect on, a 302 to
  `/auth/oauth/start`; otherwise `401 {"error":"unauthorized"}`. **A native client must never
  send `Accept: text/html`** on data fetches (a gate miss would then be `200 HTML`, which is
  what the gate comment warns about: "HTML-as-200 cached as data").
- POST routes authorize themselves (3.8 onwards) and answer `401 {"error":"unauthorized"}`.

### 3.8 Joining the room: HTTP part (HTTP-14, HTTP-15, HTTP-35)

`connect(zone, arrive, opts)` (`room.ts:100-127`) uses `@colyseus/sdk` 0.18.2 against server
`@colyseus/core` 0.18.8. The HTTP and auth facts, with the SDK's behaviour taken from
`node_modules/@colyseus/sdk/src/Client.ts:417-490` and `HTTP.ts:492-565`:

1. Bearer is set as the SDK auth token and `credentials` forced to `omit`
   (`room.ts:111-120`). The reason is stated in code: the SDK defaults to `include`, the
   server never sends `Access-Control-Allow-Credentials`, so a credentialed cross-origin
   request fails its preflight. Native has no such constraint; "no cookies" is the equivalent.
2. `POST {origin}/matchmake/joinOrCreate/world` with headers `Accept: application/json`,
   `Content-Type: application/json`, `Authorization: Bearer <token>` and JSON body
   `{"zone":"<slug>","arrive":<bool>,"zonePassword":<string|absent>}`
   (`JSON.stringify` drops an undefined `zonePassword`). Room name `world`
   (`WORLD_ROOM`, `shared/src/protocol.ts:7`).
3. Success `200`, body `{"name":"world","sessionId":"<9 chars>","roomId":"<9 chars>","processId":"<9 chars>"}`
   (observed; `publicAddress`, `reconnectionToken`, `protocol`, `fingerprint` may appear).
4. WebSocket URL is
   `{ws|wss}://{host[:port]}{pathname}/{processId}/{roomId}?sessionId=<sessionId>&_authToken=<bearer>`
   (`Client.ts:455-490`; `_authToken` is added when the HTTP client has a token; extra seat
   options are appended as `name=value`, not URL-encoded by the SDK, so tokens are base64url,
   which is query-safe). If the seat reservation carries `publicAddress` it replaces
   host+port+path.
5. **The matchmake POST succeeds without any credentials** (observed: no bearer -> 200 with a
   seat; unknown zone -> 200). Authentication is decided only when the WebSocket is opened:
   `SimRoom.onAuth` (`server/src/rooms/SimRoom.ts:474-500`) reads the cookie, else the bearer
   (the SDK `Bearer ` token reaches the room as `context.token`), else throws `unauthorized`.
   Observed on the wire: socket opens, first server frame is hex
   `0b cd 0e 02 ac 75 6e 61 75 74 68 6f 72 69 7a 65 64` (protocol byte 11 = ERROR, code
   uint16 LE `0x020e` = 526 `APPLICATION_ERROR`, msgpack-style fixstr length 12
   `unauthorized`), then the server closes with code **4002** (`WITH_ERROR`). A good bearer
   instead yields a first frame starting `0a 09 <reconnectionToken…> 06 "schema"` (JOIN_ROOM).
   The exact framing belongs to the wire spec; this document records only what the HTTP/auth
   layer needs: the join error has a numeric code and a message string.
6. Room-entry policy after a valid session (`SimRoom.ts:507-527`): private zone and not
   owner/zone-admin/ACL/global-admin -> `forbidden`; password-locked zone and not admin and
   password missing/wrong -> `zone-locked` (throttled per user+zone); success returns identity.

Classification the client applies to the thrown error (`room.ts:57-88`). All message tests are
on `message.toLowerCase()`:

| Function | True when |
|---|---|
| `isZoneLockedError` | message contains `zone-locked` |
| `isForbiddenError` | message contains `forbidden` |
| `isAuthError` | NOT zone-locked and NOT forbidden, AND (`code == 525` (AUTH_FAILED) OR `code == 401` OR message contains `unauthorized` OR message contains `onauth`) |

Consequences (`OfficeScene.ts:1054-1087`):

- auth error on desktop: status text `session expired — signing in…` then **HTTP-16** reauth.
  (Browser build redirects to the login page; not applicable.)
- forbidden: if the requested zone is not `uponu` (`DEFAULT_ZONE`), status
  `that zone is private — returning to the default zone…`, store `uponu` as last zone, put
  `?zone=uponu` into the page URL, reload; if it already was `uponu`, status
  `this zone is private` and a dialog `This zone is private — ask its owner to add you to the
  access list or invite you in.`
- zone-locked and every other error: status `connection failed: <message>`; **nothing prompts
  for a zone password**. `connect()` accepts `opts.zonePassword` but the only call site
  (`OfficeScene.ts:872`, `connect(zone, arriving)`) never passes one, so a password-locked zone
  is unenterable for non-admins from this client. Recorded as current behaviour; do not invent
  a prompt without noting it as a divergence.

Zone and arrive inputs (HTTP-35):

- Zone id shape check, client side only (`OfficeScene.ts:238-240`): `^[a-z0-9-]{1,32}$`. The
  server is authoritative and falls back to the default zone for unknown ids (observed: unknown
  zone slug still yields a seat).
- Chosen zone = `?zone=` URL parameter if valid, else the stored `pa-last-zone`, else `uponu`
  (`OfficeScene.ts:255-265`). The chosen zone is written back to `pa-last-zone` on every
  connect (`:857-862`).
- `arrive` = true iff the one-shot `sessionStorage['pa-arrive']` equals the zone; it is read and
  removed on connect (`:865-873`) and set by `goToZone` (`:5231-5252`, menu/portal switch).
  A plain reload keeps the player's stored spot.
- Native replacement for URL param / localStorage / sessionStorage: a per-profile "last zone"
  value plus an in-memory one-shot `arrive` flag set when the player travels. Behaviour to keep:
  restart => same zone, spot preserved; travel => `arrive:true` once.
- Switching zones = leave the room and join a new one in a new `joinOrCreate` (`goToZone` sets
  `leavingIntentionally` so the close is not treated as a drop, then reloads).

### 3.9 Session end: reauth, sign-out, change server (HTTP-16, 17, 18)

`POST {origin}/desktop/signout` (server `auth.ts:572-576`): reads the bearer, deletes that
session row if it exists, always answers **204 No Content**, never reveals whether the sid
existed (observed 204 with and without a token). Client call
(`boot.ts:65-83`, `OfficeScene.ts:5015-5023`): plain `fetch` (not `serverFetch`; same effect),
`method POST`, header `Authorization: Bearer <token>`, `cache: no-store`, only if a token is
stored; wrapped in try/catch and ignored on any failure.

- **Sign-out** (menu "Log out"): best-effort signout, then `clearToken()`, then show the sign-in
  screen, then reload. The sign-in screen's "Change server" still works from there.
- **Reauth** (`boot.ts:55-59`): `clearToken()` first, show the sign-in screen, reload. The reload
  re-runs the boot flow, which now finds the new token.
- **Change server** (`OfficeScene.ts:5004-5026`): confirmation dialog
  `Disconnect and connect to a different server? You will need to sign in again.` with button
  `Change server`; on yes: best-effort signout, `clearToken()`, `clearServerUrl()` (removes only
  the `serverUrl` key from the config file; other keys such as `closeToTray` are kept), reload.
  With no URL saved the boot flow lands on the connection screen, then sign-in.
- The sign-in screen has its own "Change server" button that detours through the connection
  screen (pre-filled) and returns with the new origin set (`signin.ts:751-770`). It does not
  clear the stored token (there is none at that point) and refreshes the provider probe.
- Reload semantics: "reload" means re-run the whole boot flow in the same process (re-read the
  saved URL and token, build a fresh world). Native: tear down room, textures and HTTP caches
  that depend on origin/identity, then restart the connect sequence. Origin-scoped caches that
  MUST be dropped on change of server: `sets.json` promise (3.10), art caches keyed by URL,
  the trusted-cert decision store is NOT dropped (it is keyed per host).

Server-side effect to know: the sid is removed from the sessions table on signout; a
subsequently reused token yields `401` on any route and `unauthorized` at room join.

**Sign-out does NOT leave the room.** `desktopSignOut` (`boot.ts:65-83`) neither calls
`room.leave()` nor sets `leavingIntentionally`, and the server does not kick a client whose
session row was deleted (`onAuth` runs only at join). So while the sign-in screen is shown the
old WebSocket stays open and the player's avatar stays in the world, visible to everybody,
until the user signs in again (then `reloadApp()` tears the page down) or quits the app. The
browser build differs (`gotoLogout` navigates away, closing the socket). Native should leave
the room with a consented close (code 1000) before showing sign-in; that is a deliberate
divergence to record in OPEN.md. The same applies to the "Change server" path only for the
duration of the signout request (it reloads right after).

**No timeout on the signout request.** It is a plain `fetch`; against a black-holed host it
waits for the OS/Chromium connect timeout before local sign-out proceeds. Native should bound
it (a few seconds): the outcome is identical, only faster.

### 3.9a Session revocation (HTTP-37)

The bearer stops working (401 on every route, `unauthorized` at the next join) when any of
these happens server-side. None of them is announced to the client over HTTP; the client finds
out at its next request or join, except where a kick closes the socket.

| Event | Where | Socket effect | What the desktop user sees |
|---|---|---|---|
| Own password change in Settings (room message `setPassword`) | `SimRoom.ts:1834-1844` | ALL sessions of the account deleted (including the one in use), then `KICK_EVENT` -> close **4100** | The client already showed `Password changed.`; the kick card then says `An admin kicked you out of the world. Reload to rejoin.` (misleading text, parity); Reload -> join `unauthorized` -> HTTP-16 reauth -> sign-in. |
| Admin resets the password (`PATCH /admin/users/:id` with `password`) | `adminApi.ts:144-152` | all sessions deleted + kick 4100 | kick card; Reload -> sign-in |
| Admin disables the account | `adminApi.ts:156-171` | sessions kept but rejected (every lookup re-checks `disabled`), kick 4100 | kick card; Reload -> `unauthorized` -> sign-in; sign-in then fails with 403 shown as the GENERIC message (HTTP-08) |
| Admin deletes the account (`DELETE /admin/users/:id`) / `/delete` command | `adminApi.ts:180-194`, `accountCommands.ts:84-88` | sessions deleted by `ON DELETE CASCADE`, kick 4100 | as above; sign-in answers `Invalid login id or password.` |
| `/kick` command (NOT a revocation, listed to tell it apart) | `accountCommands.ts:107-112` | kick 4100 only; the session stays valid | kick card; Reload rejoins with the same token |
| Sign-out (`POST /desktop/signout`) | `auth.ts:572-576` | none (see above) | sign-in screen |
| 7 days after the token was last USED (sliding: use past half-life renews it, `appStore.getSession`) | `appStore.ts` `SESSION_TTL_MS`, `getSession` | none; an open socket keeps working until it closes | next HTTP call 401 / next join `unauthorized` -> reauth |

An expired or revoked token in the MIDDLE of a session (socket still open) therefore shows up
first as failing art/TV/settings calls (each caller handles its own 401, mostly by logging or
hiding a block), never as a forced sign-in; the forced sign-in happens only at the next join.
Native must not invent a global "401 -> sign-in" interceptor without recording it as a
divergence.

### 3.10 Tileset and sheet art (HTTP-21, HTTP-22)

All of the following go through `serverFetch` (bearer) and are plain GETs.

`sets.json` (`net/tiledSheets.ts:89-104`, server `index.ts:368-388`): `GET /assets/tiled/sets.json`.
The in-flight promise is cached for the run; a non-2xx or exception rejects AND clears the cache
so a later call retries. Observed body:

```json
{"sheets":[{"name":"collision","columns":1,"spacing":0,"margin":0,"img":"png/src/collision.png","tileWidth":16,"tileHeight":16}, ...],
 "atlas":"png/baked/atlas-furniture.json"}
```
`sheets[]` is sorted by `name` (`localeCompare`), `margin`, `tileWidth`, `tileHeight` may be
absent on older servers (fallbacks `0`, `FLOOR_TILE_W`, `FLOOR_TILE_H` = 16, 16). The server
re-reads the registry per request (no restart needed for a pushed tileset), so the client
needs no hard-coded tileset names.

Sheets (`tiledSheets.ts:150-199`): choose `sheets` whose `name` is in the layout's wanted set
(`floorSets`/`wallSets`) when a wanted set is given (missing names are warned and left blank);
fetch each `GET /assets/tiled/<img || 'png/baked/<name>.png'>` in parallel; any single failure
makes the whole call return `[]` and log (floor/wall fall back to a flat fill). Rows per sheet
= `round((bitmapHeight - 2*margin + spacing) / (tileH + spacing))`. Fetch uses the DEFAULT cache
mode, never force-cache: the static server sends `Cache-Control: public, max-age=0` with
ETag/Last-Modified, and the client relies on revalidation so a re-baked sheet shows at once
(rationale `tiledSheets.ts:119-129`). Native: revalidate with `If-None-Match` / `If-Modified-Since`,
never serve a cached sheet without revalidation.

Atlas (`tiledSheets.ts:39-61`): manifest path = `sets.atlas` else `png/baked/atlas-furniture.json`;
`GET /assets/tiled/<manifest>`; JSON `{image,width,height,gap,extrude,frames:{id:{x,y,w,h}}}`
must have at least one frame; then `GET /assets/tiled/<manifest.image>`; the decoded bitmap's
width and height must equal `manifest.width`/`height` or the atlas is rejected (different
bakes). Any failure returns null and the client falls back to sprites carried by the catalog
message (a slower path, never the only one).

Ref images (`render/sprites.ts:560-600`): `GET /assets/tiled/<img>` (the `img` string comes from
the catalog message's id -> `{img,x,y,w,h}` table, `img` is path-under-assets/tiled), at most
`MAX_REF_ATTEMPTS = 3` tries per image per run, a failure deletes the marker so a later draw may
retry. The loading phase prefetches every ref image the layout's furniture (including each
piece's ON variant via `resolveOnState`) and decals name, all in parallel with no concurrency
cap (`prefetchRefImages`, `sprites.ts:611-625`).

Placement images (`PlacedImage`, layout v3): `PhaserRenderer.ts:388` calls
`ensureImageTexture(scene, imageId, '/assets/tiled/' + pi.src)`; a `source` starting `data:` is
decoded locally with no request, anything else is `serverFetch(source)` -> blob -> `Image`
decode (`sprites.ts:356-400`). One request per image id at a time; a failure clears the
pending marker without an attempt counter, so the next static rebuild requests it again.

Path building: every path above is the raw string concatenation `origin + '/assets/tiled/' +
<server-provided relative path>`; the client applies no percent-encoding of its own (the WHATWG
URL parser inside `fetch` escapes spaces and other non-URL characters; Express decodes them).
Native must produce the same bytes on the wire: join, then parse with a WHATWG-conformant
parser, and do NOT encode `/` or other reserved characters.

`sets.json` field fallbacks use `||`, not `??`: a `tileWidth`/`tileHeight` of `0` (not just
an absent one) also falls back to 16. `margin` uses `??` (0 stays 0).

Server static mount: `/assets/tiled/png` is `express.static` of `assets/tiled/png`
(`index.ts:360-363`), so the three paths above all resolve under that mount plus `sets.json`.

### 3.10a Loading-phase request order (HTTP-39)

`OfficeScene.create()` starts `runLoadingPhase()` (`OfficeScene.ts:583`) BEFORE `open()` joins
the room (`:727`), so the first HTTP requests after sign-in run in parallel with the
matchmake POST. Order of issue (`OfficeScene.ts:744-800`):

1. `loadFurnitureAtlas()` -> `GET /assets/tiled/sets.json` (the first and only network fetch of
   it this run) -> manifest -> atlas image.
2. `loadEffectSheets()`: `GET /art/effect/<id>` for every `EFFECT_SHEETS` entry, in parallel,
   WITHOUT `?v=` (so `private, no-cache`, revalidated each run).
3. `loadVehicleSheets()`: `GET /art/vehicle/<id>` for every `VEHICLE_ART` entry, same shape.
4. (parallel, from `open()`) matchmake POST, WebSocket.
5. Wait until the catalog, layout and character-sprites messages have all arrived, or
   `LOADING_DEADLINE_MS = 15_000` passes (`OfficeScene.ts:233`). This is a UI deadline, not an
   HTTP timeout: requests still in flight keep running.
6. Await 1-3, then `GET /assets/tiled/<sheet>` for each `floorSets`/`wallSets` name not yet
   loaded (parallel).
7. Unless the deadline fired: all ref images the layout names (parallel).
8. Independently, each `characterSpritesLoaded` / `petSpritesLoaded` / `playerAvatar` message
   triggers `GET <entry.url>` (an `/art/character|pet/<id>?v=<hash>` path) for every entry in
   it, in parallel (`net/bridge.ts:47-115`).

A later layout message (map re-push, zone switch is a reload) fetches only newly named sheets.
The parity oracle (8.4) compares these as phases: {1,2,3,4}, {8}, {6}, {7}.

### 3.10b Failure and retry policy per resource class (HTTP-44)

| Resource | On failure | Retried? |
|---|---|---|
| `sets.json` | rejects; the cached promise is cleared | yes, by the next caller (next `loadTiledSheets`) |
| Tileset sheets (one call) | whole call returns `[]`, cells draw a flat fill | only when a later layout names a still-missing set |
| Atlas manifest/image | null, catalog-message sprites are used | no (once per run) |
| Ref image | marker deleted, redraw nudged | yes, up to 3 attempts per image per run |
| Placement image | pending marker deleted | yes, on the next static rebuild, unbounded |
| Character / pet / avatar sheet | logged, entry kept WITHOUT art (character not drawn) | **no**; only a later message announcing that entry (e.g. a new `?v=`) fetches again |
| Effect / vehicle sheet | logged; that effect/vehicle has no art | no (once per run) |
| TV picture | logged, `loading` marker cleared | yes, whenever the TV layer reconciles again (next `tvScreens` change or layout); no timer, no attempt cap |

No resource class uses a timer-based retry; all retries are driven by a later event. Keep it
that way (render-on-demand, 4.3).

### 3.11 Art GET (HTTP-23)

`GET /art/<kind>/<id>` (server `artApi.ts:233-258`), session-gated by the general GET gate
(no extension on purpose).

- `kind`: `character`, `pet`, `effect`, `vehicle`; anything else -> 404 `{"error":"not found"}`.
- `id`: character = gallery skin id (`char_N` or a user-added id) or `pa:<userId>` for a player
  avatar; pet = `^(dog|cat|bird)_(\d+)$`; effect = id from `EFFECT_SHEETS`; vehicle = id from
  `VEHICLE_ART`. Ids are looked up in tables, never used as a path. Unknown -> 404.
- Response: `Content-Type: image/png`, `ETag: "<12 hex of sha1>"`, and `Cache-Control`
  `private, max-age=31536000, immutable` if the query has a non-empty `v`, else
  `private, no-cache`. Observed for `char_0` without `v`: `private, no-cache`,
  `ETag: "5e4d8da8d77b"`.
- `If-None-Match` equal to the ETag string (exact string compare, quotes included) -> `304`
  with no body. (Only an exact single-value match is honoured; a list or a weak `W/` validator
  never matches.)
- URLs reach the client inside synced/handshake messages (`/art/<kind>/<id>?v=<hash>`); the
  client treats them as opaque paths and passes them to `serverFetch`. The constants for effect
  and vehicle ids are fixed by the build (`shared/office/effects.ts`, `race/kartArt.ts`): the
  client fetches `/art/effect/<id>` for every effect sheet and `/art/vehicle/<id>` for every
  vehicle sheet during its loading phase (`art/effects.ts:21-41`, `art/vehicles.ts:20-39`), in
  parallel, failure of one is logged and tolerated.
- A non-2xx makes `fetchSheetBitmap` throw `<url>: HTTP <status>` (`art/sheet.ts:51-54`).
- A pet or character sheet PNG layout (rows = down, up, right, left; frames across) is the
  renderer/wire spec's business.

### 3.12 Art save (HTTP-24)

Client (`OfficeScene.ts:3430-3475`) builds, for every save path, the same request:

```
POST <path>            // through serverFetch: bearer attached
content-type: application/octet-stream
x-pixel-sheet: JSON.stringify({ name, spec?, petConfig? })     // spec/petConfig keys omitted when absent
body: <PNG bytes>      // 8-bit, non-interlaced
```

Paths used: `/art/asset/character/<encodeURIComponent(name)>` and `/art/asset/pet/...` (gallery
editor, admin), `/art/avatar` (own avatar editor, "copy as avatar"/generator via
`saveSheetQuietly`, `OfficeScene.ts:667,684,688`) and `/art/asset/character/<id>` when saving an
avatar as a template (`:3579`).

Result mapping (`:3445-3452`): 2xx -> `{ok:true}`; otherwise `{ok:false, error: body.error ??
'HTTP <status>'}`; thrown error -> `{ok:false, error: err.message || 'could not reach the server'}`.
The editor displays the error text. `saveSheetQuietly` only logs.

Server (`artSaveApi.ts:86-126`):

- Body limit `MAX_SHEET_PNG_BYTES = 2 * 1024 * 1024`; content type is ignored (`type: () => true`).
- Auth: bearer (or cookie). None -> `401 {"error":"unauthorized"}`.
- `/art/avatar` writes the CALLER's avatar; no id anywhere. `/art/asset/:type/:name` requires
  an admin account (else `403 {"error":"forbidden"}`), `type` in `ASSET_TYPES` (else `400
  {"error":"unknown type"}`), `name` matching `^[A-Za-z0-9_:-]{1,40}$` (else `400 {"error":"bad name"}`).
- Metadata header `x-pixel-sheet`: required (`missing sheet metadata`), at most 4096 bytes
  (`sheet metadata too long`), valid JSON object (`sheet metadata is not JSON`,
  `...is not an object`); frame size comes from `spec.frame.{w,h}` if integers, else default
  16x32 (characters/avatar) or 16x16 (pets). Observed: `POST /art/avatar` with body `x` and no
  header -> `400 {"error":"missing sheet metadata"}`.
- PNG gate (`art/sheetPng.ts:130-170`) in this order: is bytes; <= 2 MiB (`over 2097152 bytes`);
  PNG signature + IHDR (`not a PNG`); bit depth 8 (`bit depth N`); not interlaced
  (`interlaced`); width and height >= 1 (`empty`); `width*height <= MAX_SHEET_CELLS =
  4*24*64*64 = 393216` (`...is over N pixels`); frame w,h in 1..`MAX_CHAR_DIM = 64`
  (`frame WxH`); width % frame.w == 0 and height % frame.h == 0 (`...is not a whole number of
  WxH cells`); frames per row <= `MAX_TRACK_FRAMES = 64`; rows <= 4. Only then is it decoded and
  re-encoded. Decoded colour type is not constrained beyond what pngjs decodes (RGBA, RGB,
  palette, grey all pass; the server writes RGBA).
- Name/spec/petConfig are validated by `validSheetMeta` (`invalid name, spec or pet config`).
  A native sheet editor must produce what the spec says; it can only learn the exact rules from
  `server/src/art/characterDataGuard.ts` and `shared/office/sprites/characterSpec.ts` (the
  character/pet-editor spec is outside this document).
- Success `200 {"ok":true}`; the server emits a bus event so every room re-announces the art
  at a new content hash; the client re-fetches by the new `?v=`.

### 3.13 TV upload and picture (HTTP-25, HTTP-26)

Flow:

1. The player walks to a television tile. The ROOM (not HTTP) issues a one-use ticket and sends
   the `m` message `{type:'tvScreenReady', ticket:<string>, showing:<bool>}`
   (`SimRoom.ts:2310-2323`, client `OfficeScene.ts:999-1003`). Ticket: 24 random bytes
   base64url, TTL `TV_TICKET_TTL_MS = 10 min`, cap 10 000, bound to (account, zone, tile)
   (`tvTickets.ts`). No account => no ticket.
2. The client opens a dialog titled `Television` with buttons `Choose picture…` (primary) and,
   if `showing`, `Switch off` (danger). The file chooser must be opened from the click (user
   gesture; a native client has no such constraint but must not open it on arrival).
3. Upload `POST /tv/screen` (through `serverFetch`):
   ```
   content-type: image/png
   x-pixel-tv: {"ticket":"<t>","frameW":<int>,"frameH":<int>,"delays":[<ms>,...]}
   body: <packed PNG>
   ```
   Switch off: `POST /tv/screen/clear` with `x-pixel-tv: {"ticket":"<t>"}` and no body.
4. Success -> dialog closes. Non-2xx -> status line `Refused: <body.error | HTTP status>` (error
   colour `#e2585a`); thrown -> the error message or `That did not work.`; clear thrown ->
   `The server did not answer.` While busy a second action is ignored.

Server rules (`tvScreenApi.ts:61-115`): bearer required (`401`); `x-pixel-tv` required, <= 2048
bytes, JSON object (`400 missing or malformed metadata`); ticket must exist, be unexpired and
belong to the caller (`403 {"error":"walk up to the television again"}`; observed for a bogus
ticket); `delays` array length 1..48 (`400 bad frame count`), each delay normalized
(`tvFrameDelay`: rounds, `<=10` or non-finite -> 100, capped 10000); body limit 3 MiB
(`MAX_TV_PNG_BYTES`); then `screenFromPng` with bounds 128x96 per frame, <= 48 frames, sheet
pixels <= the grid of the largest legal picture, and the PNG's DECLARED size must equal
`tvGrid(frameW, frameH, frames)` exactly. The ticket is spent only on success, so a refused
upload (too big, wrong format) can be retried without walking away. Observed: ticketless
`POST /tv/screen/clear` -> `403 walk up to the television again`, ticketless `POST /tv/screen`
without header -> `400 missing or malformed metadata`.

Packing (`client/src/media/tvPicture.ts`, constants `shared/src/office/tvScreen.ts:19-60`),
must be reproduced if the native client lets a player pick a file:

- max file read 50 MiB (`That file is too big (50 MB at most).`);
- frame size = source size scaled by `min(1, 128/w, 96/h)`, each side rounded, minimum 1,
  never upscaled;
- grid: `cols = max(1, min(frames, floor(2048 / frameW)))`, `rows = ceil(frames/cols)`, sheet
  size `cols*frameW x rows*frameH`; frame `i` at `((i % cols)*frameW, floor(i/cols)*frameH)`;
- GIF: own decoder (all frames, disposal, per-frame delay), more than 48 frames are thinned:
  keep source frame `floor(k*n/48)` for k in 0..47 and each kept frame's delay is the sum of
  `tvFrameDelay` of the frames it stands for (capped 65535); a still image is one frame with
  delay `tvFrameDelay(0) = 100`;
- other formats: whatever the platform decodes, first frame only;
- frames drawn with smoothing on, high quality; PNG 8-bit non-interlaced.

Picture fetch (HTTP-26): the room syncs `RoomState.tvScreens` entries carrying a `src` of the
form `/tv/<encodeURIComponent(zoneId)>/<col,row>/<24 hex>` plus frame size and delays
(`tvScreenSrc`, `tvScreenApi.ts:135-137`). Client fetches it with `serverFetch`, one request
per picture however often reconcile runs (`render/tvScreens.ts:59-70,168`). Server
(`tvScreenApi.ts:117-131`): bearer required (401); `screen` must match `^\d{1,4},\d{1,4}$`
(note: the comma travels URL-encoded or raw, Express decodes both), hash `^[0-9a-f]{24}$`
(404 otherwise); only the CURRENT hash is served (404 for an old URL); response PNG with
`ETag: "<hash>"` and `Cache-Control: private, max-age=31536000, immutable`.

### 3.14 Account routes called from Settings (HTTP-27, HTTP-28)

All of these resolve the account from the bearer; `401 {"error":"unauthorized"}` otherwise.

Two-factor (`server/src/totpApi.ts`, client `ui/totpSettings.ts`). JSON bodies, 2 kB limit,
client sends `Content-Type: application/json` and `cache: no-store`; a transport error shows
`Could not reach the server — try again.`; any answer body is parsed leniently (`{}` on
failure) and `error` is shown when it is a string.

| Call | Body | Success body | Failures (observed/coded) |
|---|---|---|---|
| `GET /account/totp` | - | `{enabled,pending,recoveryCodesLeft,hasPassword}` (observed `{"enabled":false,"pending":false,"recoveryCodesLeft":0,"hasPassword":true}`, `Cache-Control: no-store`) | non-2xx or exception -> the whole block is hidden |
| `POST /account/totp/setup` | `{}` | `{secret,uri,qrSvg}` (`Cache-Control: no-store`; `uri` is `otpauth://totp/...` whose account part is `<userId>@<the Host header the server saw>`, `totpApi.ts:40-45`) | 409 `Set a password first — two-factor protects signing in with it.` / `Two-factor sign-in is already on.`; 500 `Could not start the setup.`; client requires string `secret` and `qrSvg`, else alerts `error ?? 'Could not start the setup.'` |
| `POST /account/totp/enable` | `{code,password}` | `{ok:true,recoveryCodes:[...]}` (shown ONCE) | 409 `Start the setup first.`, password errors 403 `Your password is not right.`, 429, 400 `That code is not right — check the time on your phone and try the next one.` |
| `POST /account/totp/cancel` | `{}` | `{ok:true}` | sent when the setup dialog is dismissed |
| `POST /account/totp/disable` | `{code,password}` | `{ok:true}` | 409 `Two-factor sign-in is not on.`, 403/429 |
| `POST /account/totp/recovery` | `{code,password}` | `{ok:true,recoveryCodes:[...]}` | same |

UI rules that matter: the block is hidden unless the status call succeeded; `Set up` disabled
when `hasPassword` is false; the QR is shown from `qrSvg` as an image (never parsed as markup),
the secret text is grouped in fours; an enrolment dialog loops on error until success or cancel;
cancel posts `/account/totp/cancel`. The `disable` and `recovery` dialogs loop the same way;
every dialog's fallback error is `That did not work — try again.`; the status is re-fetched
after every dialog closes. The form fields post as `code` and `password` (raw strings).

Native note on the QR: `qrSvg` is generated by the server from `uri`
(`QRCode.toString(uri, {type:'svg', margin:2, errorCorrectionLevel:'M'})`). Rendering an
equivalent QR locally from `uri` (same content, ECC level M, quiet zone 2) is an acceptable
replacement for rasterising server SVG and avoids an SVG renderer dependency; the visible
content is identical. The `uri` must never be logged (it contains the secret).

SSO link (`oidc/routes.ts:274-381`, client `OfficeScene.ts:5315-5455`):

- `GET /auth/oauth/link/status` (`no-store`) -> `{enabled,label,linked,connectedAt,canDisconnect,disconnectBlockedReason}`
  (observed with no provider: `{"enabled":false,"label":"Zitadel","linked":false,"connectedAt":null,"canDisconnect":false,"disconnectBlockedReason":null}`).
  Any failure hides the Settings block. Block shown only when `enabled`.
- `POST /auth/oauth/link/start` (no body, no content-type) -> `{authUrl,deviceCode,intervalSeconds,expiresInSeconds,label}`;
  `409 {"error":"This account is already connected to <label>."}` when linked. Client requires
  string `authUrl` and `deviceCode`, else `alert(body.error ?? 'Could not start the connection — try again.')`.
- Then the same system-browser open and poll as 3.6, but the poll route is
  `POST /auth/oauth/link/poll` with `{"deviceCode":...}` and `Content-Type: application/json`
  through `serverFetch` (default cache mode, no `no-store` flag); interval/expiry from the
  start answer with the same 2 s / 600 s defaults and the same `max(1000, …)` clamp. `202` =
  still waiting; ANY other 2xx = done (the `status` field is not checked; the server sends
  `200 {"status":"linked"}`); a non-2xx shows `body.error ?? 'The connection did not
  complete.'` (server: `400 {"error":...}` for an expired pairing or a refused confirmation such
  as `That account no longer exists.`, `401 unauthorized` if the session died meanwhile); then
  the status is re-fetched. A transport exception is retried (`continue`). Cancel: clicking
  the button (now labelled `Cancel`) again clears the flag and re-renders at once; the loop
  exits silently after its sleep. Reaching the deadline exits silently too (no message; the
  block re-renders as before). While waiting the state line reads `<label>: waiting for your
  browser…` and the hint `Finish signing in to <label> in the tab that opened, then confirm the
  connection there.`
- `POST /auth/oauth/link/disconnect` (no body) -> `{ok:true}` or `400 {"error":...}`; the client
  confirms first (`Disconnect <label> from this account? You will sign in with your password
  again.`, danger, button `Disconnect`) and shows `body.error ?? 'Could not disconnect.'` on a
  non-2xx. A thrown fetch here is NOT caught (the promise rejects unhandled, nothing is shown):
  native should show `Could not disconnect.` instead, a harmless divergence. The server refuses
  when the account has no password; the button is disabled up front when `canDisconnect` is
  false and the hint shows `disconnectBlockedReason`.
- Button/state texts (`OfficeScene.ts:5348-5372`): `<label>: connected` / `<label>: not
  connected`, button `Disconnect` / `Connect <label>`.
- The final "Connect?" confirmation is a page the server renders in the SYSTEM browser; it
  posts `/auth/oauth/link/confirm` itself (urlencoded `token`). The native client never calls
  that route.

### 3.15 Other bearer REST calls made by the shell (HTTP-29)

Listed so nothing is missed; their bodies belong to the owning specs. None of these goes
through `serverFetch`: where a bearer is sent it is attached by hand as
`Authorization: Bearer <token>`. `/mumble/config`, `/timetracking/config` and `/admin/*` also
set `credentials: 'omit'` and `cache: 'no-store'`; the arcade calls set `no-store` only; the
two public arcade calls send no bearer at all.

| Call | Auth | Notes |
|---|---|---|
| `GET /mumble/config` | bearer, else 401 (checked by the route itself; registered before the gate, `index.ts:271-282`) | `{host,port,channel}`; `host`/`channel` are `null` when unset; `port` is `Number(MUMBLE_PORT ?? 64738)` (a non-numeric env value serializes as `null`); client ignores the answer unless `host` is a non-empty string, uses `port` only if it is an integer (else 64738), `channel` only if non-empty. Any failure = no suggestion |
| `GET /timetracking/config` | bearer, else 401 (same) | `{baseUrl}` (`null` when unset); used only if a non-empty string |
| `GET /arcade/catalog` | **public** (registered before the gate) | `{games:[...]}`; sent without a bearer; the result of the FIRST attempt is cached for the run, success or not (a non-2xx or a thrown fetch caches `[]`, i.e. an empty launcher until the next reload, `ArcadeUI.ts:211-221`) |
| `GET /arcade/allowed-games?zone=&cabinet=` | **public** | `{gameIds:[...]}`; never errors: a missing zone or a cabinet not matching `^\d+,\d+$` simply yields the global default list. Not cached; any failure = `null` = show every game (fail open) |
| `GET /arcade/content/<file>?v=` | bearer (gated) | desktop downloads the bytes with the bearer into memory and hands the emulator a blob; `401` -> "sign in required", other failure -> "not installed"; js-dos bundles must begin `PK` |
| `/admin/*` (`client/src/admin/api.ts:121-185`) | bearer; admin only | JSON in/out, `credentials: omit`, `cache: no-store`; result type `{ok,status,data,error}`; a thrown fetch -> status 0 |

### 3.16 Certificate trust, trust on first use (HTTP-30, HTTP-31)

Electron hook (`desktop/src/main.ts:250-272`) covers ALL Chromium traffic of the app: HTTP
fetches, the Colyseus WebSocket, images, and also every THIRD-PARTY host the renderer talks to
(the Matrix homeserver, LiveKit signalling/media over TLS, an `iframe` action page). The store is
keyed by host only, so a trust decision is not specific to the pixel-agents server. It does
NOT cover main-process Node traffic: `probeServer` (unused) and the TimeTracking client
(`desktop/src/timetracking/client.ts`) use Node `fetch` with Node's default verification and no
prompt; the Mumble socket uses the same store through its own check (`mumble/settings.ts:154-185`,
`what: 'voice server'`). The installation happens before the first window loads
(`main.ts:590-594`), so the very first request is already covered. Decision per TLS
handshake, in order:

1. Chromium's own verification result is `net::OK` -> accept as normal (return `-3`, "defer").
2. else if `isTrusted(hostname, certificate.fingerprint)` -> accept (return `0`).
3. else ask the user (`ensureTrusted`, `certTrust.ts:112-127`); accepted -> remember and
   accept (`0`), declined -> fail the connection (`-2`, `net::ERR_FAILED`).

So a self-signed or private-CA server works after a one-time explicit decision, and a
certificate that CHANGES for a host is a new prompt (the old fingerprint remains trusted too:
`rememberTrust` adds to a set).

Every verification failure reaches step 2/3, not only an unknown issuer: an expired
certificate (`net::ERR_CERT_DATE_INVALID`), a name mismatch (`net::ERR_CERT_COMMON_NAME_INVALID`)
and a revoked or otherwise invalid one are all offered for TOFU, and once trusted the
(host, fingerprint) pair is accepted regardless of the reason it failed, including after the
certificate expires. Native parity: the custom verifier must route ANY chain/name/date error of
the platform verifier to the store/prompt, and accept on a stored match without re-checking
dates or names. (Signature verification of the TLS handshake itself, i.e. proof of possession
of the leaf key, is still done by TLS; only the certificate-validity decision is replaced.)

Key definitions:

- `hostname` = the request host WITHOUT port (`certificate`'s Chromium `request.hostname`).
  Two servers on one host with different ports share trust. Keep this.
- `fingerprint` = Chromium `Certificate.fingerprint`: the string `sha256/` followed by the
  base64 (standard alphabet, with `=` padding) of the SHA-256 of the DER-encoded LEAF
  certificate. Example shape `sha256/jp8wJ...=`. Native must compute exactly this so a
  user's existing `trusted-certs.json` keeps working.
- Dialog (`certTrust.ts:84-108`): warning type, buttons `['Cancel','Trust and Connect']`,
  default and cancel both index 0 (Enter or closing the window does NOT trust), title
  `Untrusted <what> certificate` (`what` defaults to `server`), message
  `Trust the certificate for <host>?`, detail text:
  ```
  <host> presented a certificate that is not trusted by the system (<because>).

  Subject: <subject>
  Issuer:  <issuer>
  Fingerprint: <fingerprint>

  Only trust this if you recognize the <what>. The certificate will be remembered for this host; if it ever changes you will be asked again.
  ```
  (`(<because>)` is omitted when empty; `because` is Chromium's result string such as
  `net::ERR_CERT_AUTHORITY_INVALID`.) Native should use the equivalent rustls/webpki error
  text for `because`.
  `<subject>` and `<issuer>` on this (Chromium) path are Electron's `Certificate.subjectName` /
  `issuerName`, i.e. the COMMON NAME only (e.g. `localhost`), not the full DN. The Mumble path
  formats them itself as `CN=…`-style parts with fallbacks `(unknown)` / `(self-signed)`
  (`mumble/settings.ts:166-176`). Native: CN only, as on the Chromium path, for HTTP/WebSocket.
  The dialog is modal to the main window when one exists, else app-modal.
- De-duplication: concurrent prompts for the same `host|fingerprint` share one dialog
  (`pendingTrust` map, entry removed when the decision settles). A declined decision is NOT
  remembered; the next request prompts again.
- Persisted decisions are loaded at startup (`loadTrustedCerts`).

`trusted-certs.json` (`certTrust.ts:19-58`): UTF-8 JSON object `{ "<host>": ["sha256/...", ...], ... }`
in the user-data dir, written without pretty-printing with `JSON.stringify`. Loader tolerates:
missing file (empty store), invalid JSON (empty store, "a rejected cert will simply re-prompt"),
`null` or a primitive (ignored), non-array host entry (skipped), non-string array members
(dropped). Exact quirk: the test is `parsed && typeof parsed === 'object'`, which an ARRAY
passes, and `Object.entries` of an array yields index keys; so `[["sha256/x"]]` loads as host
`"0"` trusting `sha256/x` (harmless, no real host is named `0`), while `["a"]` loads nothing.
The fixture in 8.1 must record that, and native may reproduce it or treat a top-level array as
empty (no observable difference for any real hostname). Fingerprint strings are not validated
on load; matching is exact string equality.
Write failures are swallowed ("trust still holds for this session"); the write is a whole-file
overwrite after each remembered decision (no locking, no atomic rename). Native should write
atomically (temp file + rename); that is a safe improvement with an identical file format.

### 3.17 Per-user state (HTTP-32)

Directory: `<appData>/pixel-agents` (`desktop/src/userDataDir.ts:19`, `appPaths.ts`), where
`appData` is `~/.config` (Linux, honouring `XDG_CONFIG_HOME` as Electron does),
`~/Library/Application Support` (macOS) or `%APPDATA%` (Windows). The directory name is a
constant, deliberately not derived from the app's display name (`Pixel Agents`). A legacy
directory `<appData>/@pixel/desktop` is migrated onto it once (`userDataDir.ts`); the native
client does not need to do that migration but must not use either location for different
semantics: share the directory name only if file formats stay identical (see below), otherwise
use its own directory (decision in section 6).

Files:

| File | Format | Notes |
|---|---|---|
| `pixel-config.json` | JSON object `{ "serverUrl"?: string, "closeToTray"?: boolean }`; each key validated on its own, a bad value does not hide the others; whole file corrupt -> `{}` | Writes are read-merge-write, serialized through one promise chain so overlapping writes cannot drop a key; `undefined` removes the key (`mergeConfig`, `main.ts:171-179`) |
| `pixel-token.bin` | opaque Electron safeStorage ciphertext | not readable by another implementation; see 3.5 |
| `trusted-certs.json` | 3.16 | same format is safe to share |

These are the three files THIS spec owns. The same directory also holds Chromium's own profile
(including the renderer's Local Storage, where `pa-last-zone` and other per-viewer
conveniences live, see section 5), the Mumble and TimeTracking settings (their specs) and
updater state. Native neither reads nor writes Chromium's profile data; a user switching from
Electron therefore starts with the default zone once.

`serverUrl` is stored exactly as `normalizeServerOrigin` produced it (an origin, no trailing
slash). The boot flow does not re-normalize it; a hand-edited value with a path would be used
as-is, and `getServerHttpOrigin` would then build `https://h/path/health`. Native should
normalize on read as hardening (an origin never contains a path, so valid files are unaffected).

### 3.18 External links and navigation (HTTP-33)

`openExternalIfWeb` (`main.ts:506-512`): parse; scheme `http:` or `https:` -> open in the system
browser; anything else or a parse failure -> do nothing, no error. The window may navigate only
within `app://bundle`; any other navigation is cancelled and routed through the same function;
`window.open` always returns "deny" after routing (`main.ts:489-503`). Native: one function,
`open_external(url)`, with this exact scheme allow-list, used for the OIDC `authUrl` (sign-in
and account link), chat/help links, and popups opened from inside an `iframe` action page. It
is NOT what the Electron client does with the `iframe` action itself; see 3.18a.

### 3.18a In-world `iframe` actions (HTTP-43)

The room sends `m {type:'actionReady', kind:'iframe', url, col, row}` when the player arrives at such a tile
(`OfficeScene.ts:997`). `openActionIframe` (`client/src/ui/actionIframe.ts:73-115`):

- `url` must be a string starting with exactly `https://` (case-sensitive prefix test);
  anything else (including `http://`) is ignored silently.
- The page is shown EMBEDDED, not in the system browser: a sandboxed `<iframe>`
  (`allow-scripts allow-same-origin allow-forms allow-popups`) in a right-hand side panel
  (`DEFAULT_WIDTH_PERCENT = 35` % of the viewport width, clamped 15-70 %) or, with the viewer setting
  `iframeOverlay`, as an overlay over the game. A bar shows the URL and `✕ Close`; Escape
  closes it. Opening another one replaces the current one. Toggling the setting re-opens the
  current URL in the other shape (a reload of the page).
- No pixel-agents credential is sent: it is a third-party page loaded by the embedded frame,
  with that frame's own cookies (Chromium's profile).

Native: this needs an embedded web view (e.g. a system WebView via a cross-platform crate) to
be at parity. If the native client ships without one, opening the URL with `open_external`
instead is a DIVERGENCE to record in OPEN.md, not parity, and it must still apply the
`https://`-only rule.

### 3.18b URLs pointing at the server that the user is shown (HTTP-40)

The meeting-room share link (`Copy link` in the meeting list, the "Share this link" dialog after
creating one, and the admin overlay's meeting list: `OfficeScene.ts:1839,1966`,
`admin/main.ts:875`) is built as `${location.origin}/meet/${encodeURIComponent(slug)}`. In the
browser that is the server. In the Electron app `location.origin` is the `app://bundle` origin
(or the string `null` for a non-special scheme), so the desktop client today hands out a link
that does not work for anybody. That is an invariant-10 bug in the Electron client, not parity:
native builds every such link from the configured server origin
(`<origin>/meet/<percent-encoded slug>`), and records the divergence in OPEN.md.

### 3.18c Routes the desktop client never calls (HTTP-41)

A native implementation should not grow calls to these; they exist for browsers, tools or the
system browser:

| Route | Used by |
|---|---|
| `GET /` and any HTML navigation, `GET /login`, `POST /login`, `POST /login/totp`, `GET/POST /register`, `GET /logout` | browser cookie flow; desktop uses `/desktop/token*` and `/desktop/signout` |
| `GET /auth/oauth/start`, `GET /auth/oauth/callback` | the system browser during pairing / linking (the provider redirects there) |
| `POST /auth/oauth/link/confirm` | the confirmation page in the system browser |
| `GET /meet/:slug`, `GET /meet/:slug/info`, `POST /meet/:slug/join` | the public guest meeting page (`client/src/meet/main.ts`, relative URLs, browser only) |
| zone push routes (`server/src/tiled/zonePushApi.ts`, admin-token header) | `scripts/push-zones.sh` |
| `/feed` (WebSocket ingest, agent token) | agent processes, not the viewer |
| client-build paths (HTTP-38) | browsers only |

### 3.19 Server-gone recovery (HTTP-34)

`room.onLeave(code)` (`OfficeScene.ts:891-895`): kick code **4100** (`KICK_CLOSE_CODE`,
`shared/src/commands.ts:18`) -> show the "kicked" card with a Reload button and do NOT
reconnect. Code **1000** or `leavingIntentionally` -> nothing. Anything else ->
`handleDisconnect()` (`:5157-5181`): show overlay `Connection lost — reconnecting…`,
and after **1500 ms** begin polling `isServerUp()` every **2000 ms**; the first success ->
`reloadApp()` (full reboot of the connect sequence, token and origin reread). The curtain only
covers the world, not the docked Matrix/Mumble windows. Only one reconnect loop runs
(`reconnecting` flag). The poll is unbounded: no backoff, no give-up, no attempt counter, and
no request timeout of its own (each probe waits as long as the OS connect attempt does, then
the next is scheduled 2 s after it settled). A healthy `/health` is the only exit besides
quitting. Because a restarted server keeps its `sessions` table, the reload normally rejoins
with the same token; if the token died meanwhile the join fails and HTTP-16 applies.

### 3.20 Protocol gate input (HTTP-36)

After join the room sends (`SimRoom.ts:736-750`) a field `protocol: PROTOCOL_VERSION` in the
`m {type:'viewerIdentity', …}` message (not necessarily the first `m` message: a broadcast
`system` line such as `<name> entered the zone.` can precede it). The client compares it with
its own constant; mismatch is shown as a top-bar chip (`ui/versionGate.ts`). Direction
matters (`behind` = client older; `ahead` = server older). The native client must carry its
own `PROTOCOL_VERSION` equal to the server's build it targets (31 now) and must implement the
same classification; the wording and the update action belong to the updater/UI specs.

### 3.21 Client-bundle resources stay local (HTTP-38)

The Electron renderer is served from `app://bundle` (`desktop/src/main.ts:30-92`, files of
`client/dist`), so every ROOT-RELATIVE or `document.baseURI`-relative URL in the client resolves
to the packaged copy, never to the server:

| Resource | Client reference | Server equivalent (browsers only) |
|---|---|---|
| UI font `FS Pixel Sans` | `/fonts/FSPixelSansUnicode-Regular.ttf` (`client/index.html:11`) | `/fonts/` public |
| `client/public/sounds/*.ogg` | shipped in the build but referenced by no code in `client/src` today (grep for `.ogg`/`sounds/` finds none) | `/sounds/` public |
| Character-generator part sheets | `new URL('charparts/<p>', document.baseURI)` (`editor/characterParts.ts:51-54`) | `/charparts/` public |
| Noise suppression (DeepFilterNet wasm, glue, model) | `/deepfilter/df_bg.wasm`, `/deepfilter/df.js`, `/deepfilter/DeepFilterNet3_onnx.tar.gz` (`voice/deepFilter.ts:27-30`) | gated |
| Video background segmentation | `/mediapipe/selfie_segmenter.tflite` (`conference/videoFilters.ts:47`) | gated |
| DOS / console emulators | `/jsdos/…`, `/emulatorjs/data/…` | gated (`auth.ts:649-657`) |

Only `/arcade/content/**`, `/assets/tiled/**`, `/art/**`, `/tv/**` and the REST routes in this
spec are fetched from the server. The native client must ship (or replace with native
equivalents) whatever of the left column it uses, and must not fetch any of it from the server:
the gated ones would 401 without a bearer, and depending on the server for them would break
when the server and client versions differ.

### 3.22 Network environment (HTTP-42)

What Electron inherits from Chromium and the native client therefore has to decide explicitly
(none of it is configured anywhere in `desktop/`):

- **Proxy.** Chromium uses the OS proxy configuration (GNOME/KDE settings or env on Linux,
  System Settings and PAC on macOS, WinINET on Windows) for HTTP and WebSocket alike. A native
  HTTP client typically honours only `HTTP(S)_PROXY`/`NO_PROXY` environment variables. Minimum
  for native: honour those variables for HTTP AND the WebSocket; system-proxy/PAC support is an
  OPEN.md item.
- **Trust store.** Chromium verifies against the OS store (Keychain on macOS, the system CA
  bundle plus the NSS user database `~/.pki/nssdb` on Linux, CryptoAPI on Windows). A native
  verifier built on the platform verifier (for example the `rustls-platform-verifier` crate,
  0.7.x at the time of writing) matches macOS/Windows; on Linux it reads the system CA bundle but
  not the user's NSS database, so a CA a user added only to Chromium's NSS store is trusted by
  Electron and produces a TOFU prompt in native (3.16). Acceptable, but record it.
- **Timeouts.** The Electron client sets no request timeout anywhere on this surface (no
  `AbortSignal`); waits are bounded only by the OS/Chromium connect timeout. The only time
  limits are UI-level: the 15 s loading deadline (3.10a), the pairing/link deadline
  (`expiresInSeconds`). Native should set a connect timeout and an idle-read timeout on every
  request (the long transfers here are at most a few MB), but must not turn a slow successful
  pairing poll or upload into a failure; chosen values go in OPEN.md.
- **Redirects.** `fetch` follows redirects (method kept for 307/308). No API route of this
  surface redirects; a reverse proxy redirecting `http://` to `https://` would be followed for
  `/health` while the saved origin stays `http://` and the WebSocket (`ws://`) would then fail.
  Parity is to follow redirects; native must not silently rewrite the saved origin.
- **HTTP version and compression.** Chromium negotiates HTTP/2 via ALPN where the proxy offers
  it and accepts gzip/br. The server itself speaks HTTP/1.1 (Express), behind Caddy possibly
  HTTP/2. Nothing depends on either; native may use HTTP/1.1.
- **No `Origin` header.** Electron sends `Origin: app://bundle` on cross-origin fetches and the
  WebSocket; the server uses it only for CORS echoing (`desktopCors`), never for authorization.
  Native sends none; nothing changes.
- **Server observation, not a client requirement:** the GET gate tests
  `req.method === 'GET'` only (`auth.ts:664`), while Express answers `HEAD` through the same
  GET routes and static mounts, so `HEAD` requests are not gated (headers such as ETag and
  Content-Length of gated files are reachable anonymously). From code, not observed. Native
  never sends `HEAD` to the server.

---

## 4. State machines and ordering rules

### 4.1 Desktop boot / authentication machine

```
START
  |
  v
[saved serverUrl?] --no--> CONNECT_SCREEN --(validate -> set origin -> probe /health -> persist)--> ORIGIN_SET
  | yes (no probe!)                                   ^ failure: restore previous origin, stay
  v
ORIGIN_SET --[token present & non-empty?]--yes--> WORLD_CONNECT
  | no
  v
SIGNIN_SCREEN
  |-- password ok, no 2FA ----------------------------> STORE_TOKEN
  |-- 401 + totpRequired+ticket ------> TOTP_STEP --code ok--> STORE_TOKEN
  |                                        | ticketAlive!=true --> back to password (password cleared)
  |-- provider button --> PAIRING (open browser, poll) --token--> STORE_TOKEN
  |-- "Change server" --> CONNECT_SCREEN --> back to SIGNIN_SCREEN (ticket discarded)
STORE_TOKEN --ok--> WORLD_CONNECT
            --fail--> stay on SIGNIN_SCREEN with keyring/generic message

WORLD_CONNECT: matchmake POST (bearer) -> seat -> WebSocket (_authToken)
   |-- joined --> IN_WORLD
   |-- isAuthError --> clear token -> SIGNIN_SCREEN -> reload -> START
   |-- forbidden (zone != uponu) --> store uponu, reload; (zone == uponu) --> message only
   |-- other --> "connection failed: <msg>" (no automatic retry)

IN_WORLD:
   socket closes (not 1000, not intentional) --> overlay; after 1.5 s poll /health every 2 s --> reload -> START
   kick 4100 --> kicked card (manual Reload) -> reload -> START
              (after a password change / disable / delete the token is dead: START -> WORLD_CONNECT
               -> isAuthError -> SIGNIN_SCREEN; see 3.9a)
   Log out --> best-effort POST /desktop/signout -> clear token -> SIGNIN_SCREEN -> reload
              (the room socket stays OPEN while SIGNIN_SCREEN shows; Electron quirk, 3.9)
   Change server --> confirm -> best-effort signout -> clear token + url -> reload -> CONNECT_SCREEN
   token revoked/expired while connected --> nothing until the next HTTP call (401, handled per
              caller) or the next join (isAuthError)
```

### 4.2 Ordering rules that were bugs once

1. **Set origin before probing, restore on failure** (connection screen) - otherwise
   `isServerUp()` probes the old server.
2. **Persist the token only after the exchange succeeded, and do not leave the sign-in screen
   until it persisted.** A token that cannot survive a restart is not accepted.
3. **Clear the token BEFORE showing sign-in on reauth/sign-out**, otherwise `serverFetch` keeps
   attaching the dead token to the sign-in screen's own provider probe (the probe uses plain
   `fetch` without a bearer, but the world's calls after reload would).
4. **Signout is best-effort and must not block local sign-out**; the local token is deleted
   regardless of the HTTP outcome.
5. **Token is read from the secret store on every request**, never captured at startup, so that
   sign-out, reauth and change-server take effect on the very next request (`serverFetch`).
6. **Origin-scoped caches die with the origin**: `sets.json` promise, art/atlas caches.
   `Change server` goes through a full reload for exactly this reason.
7. **Join: seat first (HTTP), auth at the socket.** Do not treat a 200 matchmake as "authenticated";
   the first WebSocket frame decides.
8. **A TOTP ticket never survives leaving the TOTP mode or changing server.**
9. **OIDC poll sleeps before it polls**, checks cancellation after the sleep, and a transport
   failure during polling is retried, not fatal.
10. **The TV file chooser opens only from a user click, the ticket arrives on walk-up** - the
    ticket is not requested by the client; it is pushed by the room.
11. **Probe first, then send credentials.** `/health` is answered without TLS being forgiven: if the
    certificate is untrusted the trust prompt appears on this very first request; declining
    surfaces as `Server unreachable — check the URL`.
12. **Art fetches start before the join** (3.10a): the atlas, `sets.json`, effect and vehicle
    sheets are requested in parallel with the matchmake POST, not after the room is joined.
    With a dead token they 401 while the join fails; that is expected and harmless (the reauth
    reload refetches them).
13. **An expired session is discovered at the next join, not proactively.** No caller of
    `serverFetch` turns a 401 into a sign-in; only the join does (3.9a).

### 4.3 Wake-up relationships (for render-on-demand)

HTTP completions are the only time an otherwise idle native client has work to do besides
socket frames and input: a finished art fetch must wake the renderer once (the Electron client
does this through `wake()` after registering textures and through the TV layer's `wake`
callback, `OfficeScene.ts:565-570`). Nothing in this spec requires polling timers while the
world is connected, except: (a) the OIDC pairing/link poll (2 s while the user is in the
browser), (b) the `/health` poll during connection loss (2 s), (c) nothing else. In particular
there is no periodic session refresh, no keep-alive and no token-expiry timer, and no
timer-driven art retry (3.10b). (Third-party long-polls such as Matrix `/sync` are not on this
server and belong to their own specs.)

---

## 5. Persistent data

| What | Where | Format | Written by | Read at |
|---|---|---|---|---|
| Server origin | `pixel-config.json` key `serverUrl` | JSON string, origin form | connection screen success; removed by Change server | boot |
| Close-to-tray preference | `pixel-config.json` key `closeToTray` | JSON boolean | tray menu (outside this spec) | boot |
| Bearer token | `pixel-token.bin` (Electron) / platform secret store (native) | ciphertext / secret | after any successful sign-in | every authenticated request |
| Trusted certificates | `trusted-certs.json` | `{host: ["sha256/b64", ...]}` | after the user trusts a certificate | startup, then in memory |
| Last zone | browser `localStorage['pa-last-zone']` | slug string `^[a-z0-9-]{1,32}$` | every connect, `goToZone`, forbidden fallback | zone selection |
| One-shot arrive flag | browser `sessionStorage['pa-arrive']` | zone slug | `goToZone` | next connect, then deleted |

Not persisted (and must stay so): the password, the admin token, the TOTP ticket, the device
code, ticket for TVs. Never log the bearer token, password, admin token, ticket or device code.

Server-side state this spec depends on (for fixtures): `sessions(sid, user_id, expires)`
7-day rows; in-memory MFA tickets (5 min), pairings/flows (10 min), TV tickets (10 min); a server
restart loses all in-memory ones but keeps sessions.

---

## 6. Edge cases and error handling the current client actually has

Behaviours to preserve (with reference), unusual ones first.

1. **403/429 on `/desktop/token` show the generic message**, not the server text
   (`signin.ts:431`). See HTTP-08.
2. **The TOTP restart rule** is `res.ok || ticketAlive !== true`; a disabled-account 403 on the
   second step has no `ticketAlive` field, so it restarts and shows its text.
3. **A pairing poll transport failure is swallowed**; a non-202 non-JSON reply is not
   (generic message, pairing abandoned).
4. **Connection screen probe uses TLS trust**; the `probeServer` IPC (no trust) exists but is
   unused by the screen.
5. **A saved server URL is trusted without a probe at boot.** An unreachable saved server shows
   up later as a failed join (`connection failed: ...`) and the reconnect overlay path does NOT
   apply (no socket ever opened); the user must Change server via the menu, which is only
   reachable once the world UI exists. (If the world UI builds before the join fails, it does.)
   Native should at least offer a way out; record any improvement in OPEN.md.
6. **The matchmake 200 does not authenticate** (3.8.5), and an expired token therefore shows up
   as a socket error after join, never as a 401 on the POST.
7. **`isAuthError` deliberately excludes `forbidden`/`zone-locked`** because those share code
   526 with `unauthorized` (APPLICATION_ERROR); only the message text separates them, hence
   the substring tests (`room.ts:70-88`). Native must classify by message, not by code alone.
   The `'onauth'` substring matches the SDK's wrapper text for authentication errors raised
   by the framework.
8. **A zone password prompt does not exist** (3.8). A locked zone yields `connection failed:
   zone-locked` for non-admins.
9. **Sign-in screen is the only way out of a rejected token on desktop**; it never loops: the
   token is cleared before the screen is shown.
10. **Disabled account**: password path -> generic message (see 1); an online user is kicked
    (close 4100, kick card); an existing session of a disabled account fails at the next request
    with 401 and at join with `unauthorized`, i.e. the same path as an expired session (3.9a).
11. **`Accept: text/html` must never be sent on data fetches** (3.7).
12. **`ETag` handling is exact-match only** for `/art/*` (3.11). A client that sends a list or
    weak validator never gets a 304 and simply downloads again; harmless but wasteful.
13. **Tileset fetch is all-or-nothing per call** (`loadTiledSheets` returns `[]` if any sheet
    fails), the atlas is optional, ref images retry a bounded number of times
    (`MAX_REF_ATTEMPTS = 3`, `render/sprites.ts:535`).
14. **Server is asked for tilesets the layout names only**, but `sets.json` always lists all of
    them; a wanted name not in `sets.json` is warned about and left blank, not an error.
15. **Large-body limits are enforced by the server before parsing**: sheets 2 MiB, TV 3 MiB, JSON
    routes 100 kB default, TOTP/pairing routes 1-2 kB. A native client should not rely on the
    message but on the status: Express answers `413` for an oversized body (not exercised here;
    the client treats any non-2xx as failure with `error ?? 'HTTP <status>'`).
16. **Empty-string tokens count as absent** both in storage (`getToken()` returns null or `''`)
    and in `serverFetch` (`if (token)`).
17. **Own password change kills the session in use** (3.9a): the user is told `Password
    changed.`, then kicked with the "An admin kicked you" text, then has to sign in again with
    the new password. Parity is that sequence; a clearer message is a recordable divergence.
18. **Sign-out keeps the avatar in the world** until the next sign-in or quit (3.9).
19. **The meeting share link is broken on desktop** (`app://bundle/meet/…`, 3.18b); do NOT
    reproduce.
20. **Arcade catalog failure sticks for the run** (3.15): one failed `/arcade/catalog` means an
    empty launcher until the next reload.
21. **A character sheet that failed to load is not retried** (3.10b); that character stays
    undrawn until the server re-announces its art.
22. **SSO disconnect: a thrown request is unhandled** and shows nothing (3.14).
23. **The account is created with a password of up to 128 characters** but the form accepts
    more; a 129+ character password produces the "min 6 chars" error (3.4).

### 6.1 Open items (not decided by the original; native must choose and record)

These belong in `native/docs/OPEN.md` when the implementation starts; nothing here requires a
server change.

- **Token storage compatibility.** Electron's `pixel-token.bin` is not portable; native signs in
  once and uses its own secret store entry. If sharing the user-data directory with the Electron
  app is wanted, `pixel-config.json` and `trusted-certs.json` are safe to share (identical
  formats); the token file must not be written by native under that name.
- **No keyring.** The original refuses to continue. Native Linux without Secret Service must do
  the same (message above) unless a deliberate, documented fallback is added.
- **Server text for 403/429 on sign-in** (item 1 above): replicate or improve consciously.
- **Zone password prompt** (item 8): replicate (none) or add.
- **Saved-but-unreachable server at boot** (item 5).
- **Leave the room on sign-out** (item 18): recommended divergence (consented close 1000
  before showing sign-in).
- **Meeting share link from the server origin** (item 19): required divergence (bug fix).
- **Embedded `iframe` actions** (3.18a): needs a web view for parity; opening externally is a
  divergence.
- **Request timeouts, proxy support, Linux NSS trust** (3.22): values and scope to choose.
- **Bounded signout request** (3.9): recommended (same outcome, no hang).
- **SSO disconnect error handling** (item 22): show `Could not disconnect.` on a thrown
  request.

---

## 7. What depended on a browser or Electron API, and what it was doing

| API / mechanism | What it did for this surface | Native equivalent |
|---|---|---|
| `fetch` (renderer) | all HTTP, redirects followed by default, JSON/blob decode, `AbortSignal` not used for these calls | a single HTTP client (reqwest or ureq; rustls) used for EVERYTHING, with redirects allowed (the server redirects only browser navigations; API routes do not redirect) and no cookie store |
| `URL` / `URLSearchParams` | origin normalization, zone parameter | `url` crate; the WHATWG-conformant parser is required (the `url` crate is). Check scheme-less input fails |
| Chromium certificate stack + `setCertificateVerifyProc` | trust decisions for HTTP and WebSocket, `fingerprint` string, `hostname` without port | rustls `ServerCertVerifier` wrapper: delegate to the platform verifier first, on failure consult the trust store, then the prompt callback; compute `sha256/` + base64 of leaf DER |
| Electron `dialog.showMessageBox` | the TOFU prompt | a native modal on the UI thread, default = Cancel, same text |
| `safeStorage` | encrypting the bearer at rest, `isEncryptionAvailable()` | `keyring` crate (Secret Service / macOS Keychain / Windows Credential Manager), report unavailable honestly |
| `window.open` -> `shell.openExternal` | OIDC authorize URL (sign-in AND account link) in the system browser; popups from iframe pages and chat links | `open` crate (xdg-open / `open` / ShellExecute), http(s) allow-list |
| IPC preload (`window.pixelDesktop.*`) | getServerUrl/setServerUrl/clearServerUrl, token CRUD, keychainAvailable, reload | plain functions on a `Profile` object; "reload" = restart the connect sequence |
| `reloadApp()` / `app.reload` | re-run the whole boot flow | explicit state reset + restart; origin- and identity-scoped caches cleared |
| `localStorage` / `sessionStorage` | last zone, arrive flag | profile file value + in-memory flag |
| `createImageBitmap` / `Image` decode | decoding art PNGs, TV pictures, any user image format | `image` / `png` crates; the TV picker needs a GIF decoder (frames, disposal, delays) and any formats the platform should open |
| `Blob`, canvas `toBlob` | build the PNG upload body (`image/png`) and sheet saves | `png` crate encoder; 8-bit RGBA, non-interlaced |
| `Headers`, `Authorization` handling | build requests | trivial |
| Chromium network stack (system proxy, OS trust store incl. NSS on Linux, HTTP/2, connect timeouts) | inherited silently, configured nowhere in `desktop/` | explicit choices, 3.22 |
| `<iframe sandbox>` side panel / overlay | in-world `iframe` action pages | an embedded web view, or a recorded divergence (3.18a) |
| `<img src="data:image/svg+xml,…">` of the server's `qrSvg` | TOTP enrolment QR | render a QR locally from `uri` (ECC M, quiet zone 2) or rasterise the SVG |
| `app://` protocol handler serving `client/dist` | every root-relative client asset (fonts, emulators, ML models) never touches the server | files shipped with the native binary or native replacements (3.21) |
| CORS / preflight (`desktopCors`, Colyseus default headers) | only relevant because the renderer is cross-origin: `Access-Control-Allow-Headers` extended with `x-pixel-sheet`, `x-pixel-tv`; `Allow-Credentials` deliberately absent; `credentials: 'omit'` | not applicable: a native HTTP client sends no `Origin`, has no preflight. Observed: the server answers a preflight for `/art/avatar` with 204 and `Access-Control-Allow-Headers: Origin, X-Requested-With, Content-Type, Accept, Authorization, x-pixel-sheet, x-pixel-tv`. Ignore |
| Browser HTTP cache (`cache: 'no-store'` flags, default cache mode, ETag revalidation) | the three cache policies in 3.10-3.13 | a small disk cache keyed by absolute URL storing ETag + Last-Modified; policy table: `no-store` for auth/probe/status calls, revalidate-always for `/assets/tiled/**` and `/art/*` without `v`, immutable-forever for `?v=` art and `/tv/.../<hash>` |
| `navigator.clipboard` | copy recovery codes | `arboard` or platform clipboard; optional |
| `setTimeout` loops | pairing poll, `/health` poll | timers on the async runtime; the world loop sleeps otherwise |
| Electron `app.requestSingleInstanceLock` / `userData` pinning | stable profile directory | `directories`-style constant dir `pixel-agents`; do not derive from the display name |

---

## 8. Parity oracle

How to prove a native implementation behaves like the original. All of it runs against an
isolated server (never production), per the ground rules:
`cd server && PIXEL_STREAM_PORT=<p> PIXEL_STREAM_HOST=127.0.0.1 PIXEL_STREAM_DATA_DIR=<repo>/native/target/test-data/<p> PIXEL_ADMIN_TOKEN=nativetest12 MOCK=8 node --import tsx src/index.ts`.
Stop it by the PID owning the port.

### 8.1 Pure functions: golden fixtures from the TypeScript original

Record by running the original function over a table of inputs and storing `input -> output` as
JSON under `native/crates/<name>/tests/fixtures/`.

| Fixture | Source of truth | Inputs to include |
|---|---|---|
| `login_id.json` | `normalizeLoginId` (`userStore.ts:61`, same as `signin.ts:76`) | empty, spaces only, `Alice`, `  ALICE  `, 40 chars, 33 chars of `a`, embedded space/tab/NUL/DEL (0x7f), Unicode letters (`é`, `Ünal`, `İ`, `ß`, CJK, emoji), the KELVIN SIGN U+212A (lowercases to ASCII `k`, so `Kate` -> `kate`), `ABC DEF` and `ABC DEF` (both -> `abcdef`: no-break space and plain space are both stripped, not kept), 31/32/33-char boundary with a stripped char inside |
| `server_origin.json` | `normalizeServerOrigin` (`connection.ts:32`) | `https://x`, `HTTPS://X.COM:443/a?b#c`, `http://u:p@h:80`, `http://h:2567/`, `server.example.com`, `ftp://h`, `javascript:alert(1)`, `file:///x`, `http://`, ` `, IPv6 `http://[::1]:2567`, IDN host, trailing spaces; expected: origin string or null |
| `join_url.json` | `path join` (`room.ts:43`) and `endpoint` (`room.ts:18`) | origin x path (`/a`, `a`, `https://other/x`, `http://o/x`) |
| `auth_error_class.json` | `isAuthError`/`isForbiddenError`/`isZoneLockedError` (`room.ts:57-88`) | `{code,message}` pairs: (525,''), (401,''), (526,'unauthorized'), (526,'Unauthorized'), (526,'forbidden'), (526,'zone-locked'), (526,'onAuth failed'), (4002,''), (undefined,undefined), message containing both `unauthorized` and `forbidden` |
| `tv_pack.json` | `fitFrame`, `thinFrames`, `tvGrid`, `tvFrameRect`, `tvFrameDelay` | sizes 1x1, 128x96, 129x97, 1000x10, 10x1000; delays arrays of 1, 47, 48, 49, 100, 1000 entries including 0, 10, 11, 10000, 10001, NaN-like |
| `sets_rows.json` | the rows formula in `tiledSheets.ts:183` | per sheet from a real `sets.json` + decoded PNG heights |
| `cert_fingerprint.json` | Electron `Certificate.fingerprint` for a fixed PEM | the sha256/base64 string; generate with `openssl x509 -outform der | openssl dgst -sha256 -binary | base64` |
| `trusted_certs_load.json` | `loadTrustedCerts` | valid, empty file, invalid JSON, `null`, a number, array of strings (loads nothing), array of arrays (loads host `"0"`, see 3.16), host with non-array value, array with numbers |
| `iframe_url.json` | the `https://` prefix test in `openActionIframe` | `https://x`, `HTTPS://x` (rejected: case-sensitive), `http://x`, `javascript:…`, non-string |
| `meet_link.json` | native share-link builder vs the BROWSER output of `${origin}/meet/${encodeURIComponent(slug)}` | slugs with `-`, digits, and characters `encodeURIComponent` escapes |

Each fixture file is generated by a script kept in `native/tools/` that imports the TypeScript
original (via `tsx`), so regenerating after a server change is one command and "ported exactly"
is testable.

### 8.2 Live server contract tests (record the observable output)

Run the same scripted sequence with a reference client (Node `fetch`) and with the native
client's HTTP layer, and compare status, selected headers and JSON bodies. Items already
observed on 2026-11-26 are marked (obs).

1. `GET /health` -> 200 `{"ok":true}` (obs).
2. `POST /desktop/token` register `{username:"Alice",password:"secret1",token:"nativetest12"}` ->
   200 `{token}` of 43 base64url chars (obs); wrong password -> 401 `Invalid login id or password.`
   (obs); empty body -> 401 `Enter a login id.` (obs); wrong admin token -> 401
   `Invalid admin token.`; short password on create -> 401 min-6 message; 11th failure within a
   minute -> 429.
3. TOTP: enable 2FA through `/account/totp/setup` + `/enable` with a code computed from the
   returned `secret` (RFC 6238, SHA-1, 30 s, 6 digits), then `POST /desktop/token` -> 401 with
   `totpRequired:true` and a ticket; `POST /desktop/token/totp` wrong code -> 401
   `ticketAlive:true`; right code -> 200 token; 5 wrong codes -> `ticketAlive:false`;
   recovery code path.
4. Gate: `GET /assets/tiled/sets.json` without bearer -> 401 `{"error":"unauthorized"}` (obs); with
   bearer -> 200 JSON as in 3.10 (obs); with `Accept: text/html` and no bearer -> 200 HTML
   login page (obs, status 200 `content-type` html).
5. `POST /desktop/signout` -> 204 with a token and without (obs); afterwards the token gives 401
   on the gated GET (obs).
6. Matchmake: `POST /matchmake/joinOrCreate/world` with and without a bearer -> 200 with
   `{name,sessionId,roomId,processId}` (obs both); WebSocket with a bad or absent
   `_authToken` -> first frame ERROR 526 `unauthorized` then close 4002 (obs, bytes in 3.8);
   good token -> first frame begins `0a 09` (JOIN_ROOM).
7. Art: `GET /art/character/char_0` -> 200 PNG, `ETag: "<12 hex>"`, `private, no-cache` (obs); with
   `?v=x` -> immutable header; `If-None-Match: "<etag>"` -> 304; `/art/pet/zzz` -> 404
   `{"error":"not found"}` (obs); `/art/effect/<id>` and `/art/vehicle/<id>` for each id in the
   shared tables.
8. Art save: no header -> 400 `missing sheet metadata` (obs); header but non-PNG -> 400 `not a
   PNG`; PNG 3x3 pixels with frame 16x32 -> 400 not whole cells; real sheet as non-admin on
   `/art/asset/...` -> 403 `forbidden`; as the registered admin -> 200 `{ok:true}` and the new
   `ETag` differs.
9. TV: ticketless `POST /tv/screen/clear` -> 403 `walk up to the television again` (obs); join
   a room, walk a player to a television, receive `tvScreenReady`, upload a grid PNG ->
   200, a second upload with the spent ticket -> 403, GET the synced `src` -> 200 PNG with
   `immutable`, GET with another hash -> 404.
10. `GET /auth/oauth/config` -> 200 `{"enabled":false,"label":"Zitadel"}` (obs);
    `POST /desktop/oauth/start` -> 404 `no identity provider is configured` (obs);
    `POST /desktop/oauth/token` with unknown code -> 401 expired message (obs);
    `GET /account/totp` -> `{enabled,pending,recoveryCodesLeft,hasPassword}` with
    `Cache-Control: no-store` (obs); `GET /auth/oauth/link/status` shape (obs).
11. OIDC full flow requires an OIDC provider; the repo's own test
    `server/src/oidc/oidcLogin.int.test.ts` has a fake provider that can be reused as the
    harness for the pairing test (start -> complete callback in a plain HTTP client -> poll gives
    the token exactly once, second poll 401).

Contract tests compare: status, `content-type`, the `error`/`token`-shape of JSON (token value
masked), and cache headers. They must never print real tokens.

### 8.3 Behavioural tests (no server needed, injected HTTP/secret/trust fakes)

- Boot machine: matrix of (saved URL x token present/empty/unreadable) -> expected screen
  sequence (3.3, 4.1).
- Connection screen order: origin is set before probe and restored on probe failure and on
  persist failure.
- Sign-in interpretation table (3.4): (status, body) -> (outcome) for 200, 200 without token, 401
  with error, 401 with `totpRequired`, 401 with `totpRequired` but empty ticket, 403, 429, 500,
  non-JSON body, transport error.
- TOTP step table: (status, body) -> (token | stay | restart + message).
- OIDC poll loop with a fake clock: 202 x N then token; cancel after sleep; transport error then
  token; 401 error; deadline; min interval clamp (`interval < 1 s` -> 1 s).
- Token storage: store failure with keychain present vs absent -> exact messages; sign-in
  screen stays.
- `serverFetch` analogue: attaches the bearer, overwrites a caller-supplied Authorization, passes
  absolute URLs, re-reads the token per call (assert the secret-store fake was read N times for
  N calls).
- Sign-out ordering: signout request failure still clears the token; signout is not sent when no
  token; change server also removes only `serverUrl`.
- Trust store: `trusted-certs.json` tolerant loader (8.1), TOFU: untrusted -> prompt -> accept ->
  remembered, decline -> not remembered and next request prompts again, concurrent requests
  share one prompt, a changed fingerprint prompts again, `net::OK` equivalent never prompts.
- Reconnect timing with a fake clock: 1.5 s then every 2 s, stops on first healthy probe, exactly
  one loop at a time, kick code 4100 disables it, no give-up after any number of failures.
- Revocation (3.9a) against the live server: change the password through the room message ->
  close 4100 -> rejoin with the old token fails `unauthorized` -> sign-in screen; admin disable
  -> 4100 -> sign-in shows the generic message.
- Loading-phase order (3.10a): with a recording HTTP fake, `sets.json`, atlas, effect and
  vehicle requests are issued before the matchmake POST resolves; tileset requests only after
  the layout message; character sheets only after their message.
- Retry policy table (3.10b): one test per row, driven by events, never by a timer.
- Cache policy: `no-store` calls never write the disk cache; `/assets/tiled/**` revalidates
  (sends `If-None-Match`) and a 304 serves the cached body; `?v=` art is never re-requested
  within a run.

### 8.4 Observable outputs worth snapshotting

Strings: every user-visible message in sections 3.3-3.14 (exact bytes, including U+2014 em
dashes and U+2026 ellipses). Headers: `Authorization` presence/absence per call, `Content-Type`
per upload, `x-pixel-sheet` / `x-pixel-tv` exact JSON (key order as built:
`name, spec?, petConfig?` and `ticket, frameW, frameH, delays`). Files: the three files in
3.17 after a scripted session (token excluded). Network: a recorded sequence of requests
(method, path, key headers) for boot -> sign in -> join -> load art -> travel -> sign out; the
native sequence must match as a set per phase (parallel fetches may reorder inside a phase),
with the phases of 3.10a. The native recording must contain no request for a client-bundle
path (3.21) and none of the routes in 3.18c.

### 8.5 Resource-budget hooks (from the project goals)

Idle means no HTTP: assert that after the loading phase a connected, still world issues zero
requests per minute (the only periodic requests are the two polls in 4.3, which run only during
sign-in/linking and connection loss). Measure with the contract-test proxy request log.
