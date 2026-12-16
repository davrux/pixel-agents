#!/usr/bin/env node
/**
 * Security section of the mmo-readiness check — the part that must not be a
 * reading exercise.
 *
 * AGENTS.md § Security says every access-control decision is resolved
 * server-side from the account/session, and that shared/admin actions go through
 * permissions.ts. That is a contract about code that EXISTS, so it can be
 * checked like any other invariant instead of being left to whoever remembers to
 * look. What a human still has to judge is listed at the end as `? CHECK`, and
 * that list is deliberately short.
 *
 * The shape of every check here is the same: find the surface through which a
 * client can reach a resource — an HTTP route, a room message, a voice token, a
 * chat line — and require the gate to be present in the code that serves it. A
 * surface that is public on purpose is named in an allow-list WITH its reason, so
 * "this one is fine" is a decision somebody wrote down rather than an absence.
 *
 * Exit code: 1 if any hard check fails, else 0. Output is the same PASS/FAIL/
 * WARN/CHECK vocabulary as check.sh, which calls this.
 */
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';

const ROOT = process.cwd();
let failed = 0;
const pass = (m) => console.log(`  \x1b[32m✓ PASS\x1b[0m  ${m}`);
const bad = (m) => {
  console.log(`  \x1b[31m✗ FAIL\x1b[0m  ${m}`);
  failed = 1;
};
const warn = (m) => console.log(`  \x1b[33m! WARN\x1b[0m  ${m}`);
const check = (m) => console.log(`  \x1b[36m? CHECK\x1b[0m ${m}`);
const listing = (items) => items.forEach((i) => console.log(`        - ${i}`));

// ── Reading the tree ────────────────────────────────────────────────────────

function sources(dir, out = []) {
  let entries;
  try {
    entries = readdirSync(join(ROOT, dir));
  } catch {
    return out;
  }
  for (const e of entries) {
    const rel = join(dir, e);
    const st = statSync(join(ROOT, rel));
    if (st.isDirectory()) sources(rel, out);
    else if (e.endsWith('.ts') && !e.includes('.test.')) out.push(rel);
  }
  return out;
}

/**
 * Comments blanked out, everything else — including offsets and line breaks — left
 * alone, so a reported line number still points at the real line.
 *
 * Not cosmetic: prose says things like "then broadcast (and keep recent history)",
 * and a scanner that reads that as a call reports a leak in a sentence. Strings and
 * template literals are stepped over rather than blanked, because a route path and a
 * message name ARE string literals and the checks read them. Regex literals are
 * recognised by what precedes them, so the `//` inside a URL stays a URL.
 */
function blankComments(src) {
  // split(''), NOT [...src]: the spread iterates CODE POINTS, so one emoji becomes a
  // single element while every index here counts UTF-16 code units. This file's own
  // targets are full of emoji ('🤝 Meeting area'), and the drift blanked live code a
  // few characters off — which is worse than a missed comment, because blanked code is
  // code the checks never see.
  const out = src.split('');
  let i = 0;
  let prev = '';
  const blank = (from, to) => {
    for (let k = from; k < to && k < out.length; k++) if (out[k] !== '\n') out[k] = ' ';
  };
  while (i < src.length) {
    const c = src[i];
    const next = src[i + 1];
    if (c === '/' && next === '/') {
      const end = src.indexOf('\n', i);
      blank(i, end < 0 ? src.length : end);
      i = end < 0 ? src.length : end;
      continue;
    }
    if (c === '/' && next === '*') {
      const end = src.indexOf('*/', i);
      blank(i, end < 0 ? src.length : end + 2);
      i = end < 0 ? src.length : end + 2;
      continue;
    }
    if (c === "'" || c === '"' || c === '`') {
      i++;
      while (i < src.length && src[i] !== c) i += src[i] === '\\' ? 2 : 1;
      i++;
      prev = c;
      continue;
    }
    if (c === '/' && /[(,=:[!&|?{};+\n]/.test(prev || '(')) {
      // Regex literal: skip to the unescaped closing slash on the same line.
      i++;
      while (i < src.length && src[i] !== '/' && src[i] !== '\n') i += src[i] === '\\' ? 2 : 1;
      i++;
      continue;
    }
    if (!/\s/.test(c)) prev = c;
    i++;
  }
  return out.join('');
}

const read = (rel) => {
  try {
    return blankComments(readFileSync(join(ROOT, rel), 'utf8'));
  } catch {
    return '';
  }
};

/**
 * The text of the call that starts at `open` (the index of its `(`), parens
 * balanced. Strings, template literals and comments are skipped so a `)` inside
 * one cannot end the call early — which matters here, because half the bodies we
 * inspect build LiveKit room names out of template literals.
 */
function callText(src, open) {
  let depth = 0;
  let i = open;
  const tmpl = []; // template-literal nesting: how many `${` we are inside
  while (i < src.length) {
    const c = src[i];
    const next = src[i + 1];
    if (c === '/' && next === '/') {
      i = src.indexOf('\n', i);
      if (i < 0) break;
      continue;
    }
    if (c === '/' && next === '*') {
      i = src.indexOf('*/', i) + 2;
      continue;
    }
    if (c === "'" || c === '"') {
      const quote = c;
      i++;
      while (i < src.length && src[i] !== quote) i += src[i] === '\\' ? 2 : 1;
      i++;
      continue;
    }
    if (c === '`') {
      i++;
      while (i < src.length) {
        if (src[i] === '\\') i += 2;
        else if (src[i] === '`') break;
        else if (src[i] === '$' && src[i + 1] === '{') {
          tmpl.push(1);
          i += 2;
          // Code inside ${…}: fall back to the outer scanner until it closes.
          let d = 1;
          while (i < src.length && d > 0) {
            if (src[i] === '{') d++;
            else if (src[i] === '}') d--;
            i++;
          }
          tmpl.pop();
        } else i++;
      }
      i++;
      continue;
    }
    if (c === '(') depth++;
    else if (c === ')') {
      depth--;
      if (depth === 0) return src.slice(open, i + 1);
    }
    i++;
  }
  return src.slice(open);
}

/** Every `<obj>.<verb>(…)` call in `src`, with its first string argument. */
function calls(src, pattern) {
  const out = [];
  const re = new RegExp(pattern, 'g');
  let m;
  while ((m = re.exec(src))) {
    const open = src.indexOf('(', m.index + m[0].length - 1);
    if (open < 0) continue;
    const text = callText(src, open);
    const first = /^\(\s*['"]([^'"]+)['"]/.exec(text);
    out.push({ groups: m.slice(1), name: first ? first[1] : null, text, at: m.index });
    re.lastIndex = m.index + m[0].length;
  }
  return out;
}

const lineOf = (src, at) => src.slice(0, at).split('\n').length;

// ── 1. HTTP routes ──────────────────────────────────────────────────────────
//
// The session gate in auth.ts covers GET only (a navigation must land on the
// login page), so every other verb authorizes itself — and a GET that is served
// BEFORE the gate is installed, or whose path matches the asset/api exemptions,
// is not covered either. Both cases are real: /meet/<slug> and /mumble/config
// are registered pre-gate on purpose. So the rule is: a route either shows a
// gate in its own body, or its path is named below with the reason it may be
// reached without one.

/** Paths anybody may reach, and why. Adding one is a security decision. */
const PUBLIC_ROUTES = new Map([
  ['GET /health', 'liveness probe; returns {ok:true} and nothing about the world'],
  ['POST /login', 'the credential check itself (throttled, length-bounded)'],
  ['GET /login', 'the sign-in form; the page an ungated navigation is answered with anyway'],
  ['GET /register', 'the account-creation form; an account is what a caller comes here to get'],
  ['POST /register', 'the admin-token check itself — creating an account IS what it authorizes'],
  ['GET /logout', 'drops the session it was sent with; nothing to authorize'],
  ['POST /desktop/token', 'same credentials as /login, issues the bearer (throttled)'],
  ['POST /desktop/signout', 'revokes the presented bearer; idempotent by design'],
  // Two-factor second step (auth.ts verifySecondFactor). On the way IN, so no session: it
  // authorizes on the one-time ticket the password step issued (5 min TTL, 5 tries, spent on
  // use), takes the account FROM the ticket, and counts wrong codes on the /login throttle.
  ['POST /login/totp', 'second sign-in step: ticket from the password step + a valid code (throttled)'],
  ['POST /desktop/token/totp', 'same second step as /login/totp, answered with a bearer'],
  // OIDC login (oidc/routes.ts). All five are on the way IN, so none of them can have a session
  // to check — what each authorizes on instead:
  ['GET /auth/oauth/config', 'says only whether a provider button exists and what it is called'],
  ['GET /auth/oauth/start', 'mints a state + PKCE verifier and redirects; hands out nothing'],
  [
    'GET /auth/oauth/callback',
    'the credential check itself — a code the provider issued for a state this server made, plus the matching cookie',
  ],
  ['POST /desktop/oauth/start', 'begins a desktop pairing; the device code is worthless until a login completes'],
  ['POST /desktop/oauth/token', 'the device code IS the credential, consumed on success (one-shot)'],
  [
    'POST /auth/oauth/link/confirm',
    'the one-time token from the page a link ends on IS the credential — that page may be in a system browser with no session',
  ],
  ['GET /meet/:slug', 'the invite landing page — a guest has no account yet'],
  ['GET /meet/:slug/info', 'says only whether the slug exists and needs a password'],
  ['GET /assets/tiled/sets.json', 'the tileset table; art is served openly (see the asset exemption)'],
]);

/** GET routes that rely on the central gate in auth.ts rather than their own. */
const CENTRALLY_GATED = new Set([
  'GET /arcade/catalog',
  'GET /arcade/allowed-games',
  // Character/NPC/avatar PNGs. No file extension on purpose, so the gate covers it —
  // /assets/*.png is exempt BY EXTENSION and would serve personal avatars to anyone.
  // Any signed-in viewer may fetch any avatar: players see each other in the world.
  'GET /art/:kind/:id',
]);

/** What a gate looks like: the helpers that resolve identity or a capability. */
const AUTH_PRIMITIVES = [
  'hasValidSession',
  'hasValidBearerSession',
  'reqUserId(',
  'admin(req',
  'authorized(req',
  'zoneCapabilityAuth(',
  'zoneGrantAdminAuth(',
  'verifyCredentials(',
  'secretEquals(',
  'can(',
  'may(',
  'verifyPassword(',
  // The owner behind an agent's bearer token (ingest/agentEvents.ts).
  'agentOwner(',
];
const hasGate = (body) => AUTH_PRIMITIVES.some((p) => body.includes(p));

/**
 * `--list-handlers` prints every message type a client may send, one per line.
 *
 * Section 4 of check.sh used to grep this list itself and required the name on the
 * same line as `onMessage(` — so the two registrations written across lines,
 * 'meetingRoomCreate' and 'meetingRoomToken', never appeared on the list a human is
 * asked to review. They are the two that hand out access to a call. One parser for
 * both sections is the fix; a second way of counting is how a gap like that hides.
 */
const LIST_ONLY = process.argv.includes('--list-handlers');

if (!LIST_ONLY) console.log('\n\x1b[1m5b. Security — no unauthorized access to a resource\x1b[0m');

const serverFiles = sources('server/src');

if (LIST_ONLY) {
  const found = [];
  for (const file of serverFiles) {
    const src = read(file);
    for (const c of calls(src, String.raw`\bonMessage\s*\(`)) if (c.name) found.push(c.name);
  }
  found.sort().forEach((n) => console.log(n));
  process.exit(0);
}

const routes = [];
for (const file of serverFiles) {
  const src = read(file);
  for (const c of calls(src, String.raw`\bapp\.(get|post|put|patch|delete)\s*\(`)) {
    if (!c.name) continue;
    routes.push({ file, line: lineOf(src, c.at), verb: c.groups[0].toUpperCase(), path: c.name, body: c.text });
  }
}
const ungated = routes.filter((r) => !hasGate(r.body));
const unexplained = ungated.filter((r) => {
  const key = `${r.verb} ${r.path}`;
  return !PUBLIC_ROUTES.has(key) && !(r.verb === 'GET' && CENTRALLY_GATED.has(key));
});
if (routes.length === 0) {
  warn('no HTTP routes found — the parser or the layout changed; this check is blind');
} else if (unexplained.length) {
  bad(`${unexplained.length} HTTP route(s) neither authorize themselves nor are on an allow-list:`);
  listing(unexplained.map((r) => `${r.verb} ${r.path}  (${r.file}:${r.line})`));
  console.log('        Add the gate, or name the path in PUBLIC_ROUTES/CENTRALLY_GATED with its reason.');
} else {
  pass(`all ${routes.length} HTTP routes gated or explicitly public (${ungated.length} on the allow-lists)`);
}

// The central gate must still exist, and what it lets through anonymously must not grow
// unnoticed: every entry is a path served without a session.
//
// The list used to be an EXEMPTION list (`isApi`) beside a rule that made anything under
// `/assets/` or ending in an asset extension public. That was measured on 2026-08-20 and it
// published the whole world's art — every tileset sheet, sets.json, and every picture a
// pushed map wrote to disk. It is an allow-list now (`isPublicGet`), so this rule reads the
// paths and prefixes IT names and compares them against the signed-off set. A new entry
// there fails here until somebody adds it below on purpose.
const authSrc = read('server/src/auth.ts');
const gateFn = /const\s+isPublicGet\s*=[\s\S]*?\n  };/.exec(authSrc);
const buildDirs = /const\s+BUILD_DIRS\s*=\s*\[([^\]]*)\]/.exec(authSrc);
if (!/needsAuth[^;]*hasValidSession|hasValidSession[^)]*\)\s*&&\s*!hasValidBearerSession/.test(authSrc.replace(/\n/g, ' '))) {
  bad('the central session gate in auth.ts no longer checks hasValidSession/hasValidBearerSession');
} else if (!gateFn) {
  bad("auth.ts has no `isPublicGet` allow-list — the gate's shape changed; re-read it before shipping");
} else {
  // Every quoted path in the allow-list, plus the client build's directories.
  const listed = [
    ...[...gateFn[0].matchAll(/['"](\/[^'"]*)['"]/g)].map((m) => m[1]),
    ...(buildDirs ? [...buildDirs[1].matchAll(/['"](\/[^'"]*)['"]/g)].map((m) => m[1]) : []),
  ];
  /** Public without a session, each for a reason stated at isPublicGet. */
  const SIGNED_OFF = [
    '/login', // the page an ungated navigation is answered with, and the form it posts to
    '/register', // the account-creation form: unreachable behind a session, and POST /register still demands the admin token
    '/health', // ops liveness
    '/matchmake', // Colyseus seat reservation; the room authorizes itself in onAuth
    '/assets/', // the client build (minus /assets/tiled/, refused above it)
    '/fonts/',
    '/sounds/',
    '/charparts/',
    '/jsdos/',
    '/emulatorjs/',
    // Refusals, listed so a `return false` line cannot be mistaken for an exemption.
    '/assets/tiled/',
    '/arcade/content/',
  ];
  const extra = listed.filter((p) => !SIGNED_OFF.includes(p));
  // The two that must stay CLOSED, whatever else the list says.
  const closed = ['/assets/tiled/', '/arcade/content/'];
  const notRefused = closed.filter((p) => !new RegExp(`startsWith\\('${p}'\\)\\)\\s*return false`).test(gateFn[0]));
  if (extra.length) {
    bad(`the session gate would serve path(s) nobody signed off on: ${[...new Set(extra)].join(', ')}`);
  } else if (notRefused.length) {
    bad(`the gate no longer refuses ${notRefused.join(', ')} — world art and operator content must need a session`);
  } else {
    pass(`session gate intact; anonymous GETs limited to ${listed.filter((p) => !closed.includes(p)).sort().join(', ')}`);
  }
}

// No credentialed cross-origin surface. `desktopCors` echoes the request Origin on the
// paths the desktop app needs, and says in its own comment that it deliberately does NOT
// send Access-Control-Allow-Credentials — but Colyseus ships that header in its matchmaker
// defaults and its transport applies them to every response, so the contract was false in
// practice until index.ts removed it. Origin-echo plus credentials is exactly what lets any
// website read a cookie-authenticated response, so the removal is checked, not trusted.
const corsSrc = read('server/src/index.ts');
if (/delete\s*\(?\s*matchMaker\.controller\.DEFAULT_CORS_HEADERS[\s\S]{0,120}Access-Control-Allow-Credentials/.test(corsSrc)) {
  pass("Colyseus's default Access-Control-Allow-Credentials is removed (no credentialed cross-origin reads)");
} else {
  bad(
    'nothing removes Access-Control-Allow-Credentials from Colyseus\'s DEFAULT_CORS_HEADERS — ' +
      'combined with the Origin echo in desktopCors that is a cross-origin read of authenticated responses',
  );
}
if (/Access-Control-Allow-Credentials['"]?\s*[,:]\s*['"]?true/.test(corsSrc.replace(/\/\/[^\n]*/g, ''))) {
  bad('server code sets Access-Control-Allow-Credentials: true — see AC-012 at desktopCors');
}

// ── 2. Room messages ────────────────────────────────────────────────────────
//
// A message that acts on an id, name or slug taken from its own payload is the
// classic hole: the client picks whose data it edits. Such a handler must
// resolve the actor server-side (authOf / players.get(sessionId)) or check a
// capability (may) — the payload may then only say WHAT, never WHO.

const IDENTITY_PRIMITIVES = ['authOf(client', 'players.get(client.sessionId', 'this.may(client', 'mayRunCommand('];
const CLIENT_ID_FIELDS = /msg\??\.(id|userId|user|name|slug|zoneId|ownerId|owner|to|target|assetType)\b/;

const handlers = [];
for (const file of serverFiles) {
  const src = read(file);
  for (const c of calls(src, String.raw`\bonMessage\s*\(`)) {
    if (!c.name) continue;
    handlers.push({ file, line: lineOf(src, c.at), name: c.name, body: c.text });
  }
}
const identityOf = (h) => IDENTITY_PRIMITIVES.some((p) => h.body.includes(p));
const keyedByPayload = handlers.filter((h) => CLIENT_ID_FIELDS.test(h.body) && !identityOf(h));
if (handlers.length === 0) {
  warn('no onMessage handlers found — the parser or the room layout changed');
} else if (keyedByPayload.length) {
  bad(`${keyedByPayload.length} message handler(s) act on a client-supplied id without resolving the actor:`);
  listing(keyedByPayload.map((h) => `${h.name}  (${h.file}:${h.line})`));
} else {
  pass(`all ${handlers.length} message handlers resolve the actor server-side before using payload ids`);
}

// A message type nobody sends is a door with no visitors — and doors like that
// stop being maintained while staying open. 'meetingRoomJoin' was exactly this:
// dead since furniture meetings moved to "membership on arrival", and it added
// membership from any distance, which is a token for a call you are not standing
// at. Nothing sent it, so nothing noticed. Hence: every handler must have a
// sender in real client code, or be named below with the reason it has none.

/** Message types with no literal `send('…')` in client code, and why that is fine. */
const SENDERLESS_OK = new Map([
  // (empty on purpose — a dynamic-only sender goes here WITH its reason)
]);

const clientSideFiles = [...sources('client/src'), ...sources('desktop/src'), ...sources('shared/src')];
const clientSideText = clientSideFiles.map((f) => read(f)).join('\n');
const senderless = handlers.filter(
  (h) => !new RegExp(String.raw`send\(\s*['"\`]` + h.name + String.raw`['"\`]`).test(clientSideText) && !SENDERLESS_OK.has(h.name),
);
if (handlers.length === 0) {
  // already reported above
} else if (senderless.length) {
  bad(`${senderless.length} message handler(s) nobody sends — dead surface, remove or justify:`);
  listing(senderless.map((h) => `${h.name}  (${h.file}:${h.line})`));
  console.log('        A door nobody uses is a door nobody checks. Delete it, or add it to SENDERLESS_OK with the reason.');
} else {
  pass(`all ${handlers.length} message types are actually sent by client code (no dead surface)`);
}

// Privilege must never arrive in a payload.
const privFromPayload = [];
for (const h of handlers) {
  if (/\b(isAdmin|role|allowPixels|isSpectator|capabilit\w*)\s*[:=][^;\n]*\bmsg\b/.test(h.body)) {
    privFromPayload.push(`${h.name}  (${h.file}:${h.line})`);
  }
}
if (privFromPayload.length) {
  bad('privilege taken from a client payload (must come from the account/session):');
  listing(privFromPayload);
} else {
  pass('no handler derives isAdmin/role/capabilities from a client payload');
}

// Zone entry: private zones and the entry password are decided in onAuth, not
// by the client that asks to join.
const roomSrc = read('server/src/rooms/SimRoom.ts');
const entryOk =
  /canEnterPrivateZone/.test(roomSrc) && /zoneHasPassword/.test(roomSrc) && (roomSrc.match(/gateEntry\(/g) ?? []).length >= 3;
if (entryOk) pass('zone entry gated in onAuth (privacy ACL + entry password, both auth paths)');
else bad('SimRoom.onAuth no longer gates zone entry through gateEntry/canEnterPrivateZone/zoneHasPassword');

// ── 3. Meetings and voice ───────────────────────────────────────────────────
//
// A voice token IS the access to a call: whoever holds one is in the room. So
// the identity in it must be the server's answer, and the request must prove the
// caller is where the call is.

const tokenHandler = handlers.find((h) => h.name === 'meetingRoomToken');
if (!tokenHandler) {
  warn("no 'meetingRoomToken' handler found — in-world calls changed shape; re-check by hand");
} else if (!/meetingRooms\.get\([^)]*\)\?\.has\(/.test(tokenHandler.body)) {
  bad("'meetingRoomToken' does not check membership — any client could mint a token for any call");
} else {
  pass("'meetingRoomToken' mints only for a member of that call (membership is the gate)");
}

const mintSites = [];
for (const file of serverFiles) {
  const src = read(file);
  for (const c of calls(src, String.raw`\bmintVoiceToken\s*\(`)) {
    const args = c.text.slice(1, -1);
    if (/\bmsg\b|\breq\.body\b|\bbody\./.test(args)) mintSites.push(`${file}:${lineOf(src, c.at)}`);
  }
}
if (mintSites.length) {
  bad('a voice token takes its identity/room from client input (identity must be server-derived):');
  listing(mintSites);
} else {
  pass('every voice token is minted with a server-derived identity');
}

const meetApi = read('server/src/meetingRoomApi.ts');
const joinCall = calls(meetApi, String.raw`\bapp\.post\s*\(`).find((c) => c.name === '/meet/:slug/join');
if (!joinCall) {
  warn('no POST /meet/:slug/join found — guest access to meetings changed; re-check by hand');
} else {
  const missing = [];
  if (!/verifyPassword\(/.test(joinCall.text)) missing.push('password verification');
  if (!/isThrottled\(|noteFail\(/.test(joinCall.text)) missing.push('brute-force throttling');
  if (!/roomUsable\(|isExpired\(/.test(joinCall.text)) missing.push('expiry/owner check');
  if (missing.length) bad(`guest meeting join is missing: ${missing.join(', ')}`);
  else pass('guest meeting join verifies password, throttles guesses and honours expiry');
}

const roomStore = read('server/src/meetingRoomStore.ts');
if (!/randomBytes\(/.test(roomStore)) bad('meeting-room slugs are not generated from crypto randomness (a guessable link is the whole lock)');
else if (!/hashPassword\(|scrypt/.test(roomStore)) bad('meeting-room passwords are not hashed (pwhash.ts/scrypt)');
else pass('meeting-room links are crypto-random and their passwords are hashed');

// ── 4. Chat ─────────────────────────────────────────────────────────────────
//
// Chat reaches every viewer in the zone, so the sender must be the server's idea
// of who they are, the text must be bounded, and the rate must be capped.

const chat = handlers.find((h) => h.name === 'chat');
if (!chat) {
  warn("no 'chat' handler found — re-check the chat path by hand");
} else {
  const missing = [];
  if (/msg\??\.(from|name|author|id)\b/.test(chat.body)) missing.push('sender name comes from the payload');
  if (!/chatNameFor\(client|authOf\(client/.test(chat.body)) missing.push('sender not resolved from the session');
  if (!/\.slice\(0,\s*\d+\)/.test(chat.body)) missing.push('no length cap on the text');
  if (!/lastChatAt|Date\.now\(\)\s*-/.test(chat.body)) missing.push('no rate limit');
  if (missing.length) bad(`chat: ${missing.join('; ')}`);
  else pass('chat is session-attributed, length-capped and rate-limited');
}

// A client-supplied IMAGE is decoded by this server (art saves travel as a PNG), and an image
// decoder is the classic place to hide a decompression bomb: 25 bytes of header can promise a
// gigabyte. Two properties, and the second is the one that generalises.
//
// FIRST: the function that turns a client's bytes into pixels must bound them before it
// decodes — a byte cap and the header's own dimensions, both ahead of the decode call in the
// text, since order is the whole point. Checked by POSITION, not by mention: an earlier version
// of this rule looked for the constant anywhere in the file and was satisfied by its own doc
// comment, which the self-test caught.
//
// SECOND: no message handler may decode an image itself. That is what keeps the guard from
// being bypassed by the next path somebody adds, and it is the half that does not depend on
// knowing today's file names.

// `parsePng` is in here because the decode moved behind a named helper: pngjs's SYNC calls run
// zlib on the thread the world ticks on (47 ms for the largest legal sheet), so the gate now
// awaits a stream decode. The rule follows the code — a decode this list cannot name is a decode
// this check silently stops seeing, which is the failure mode the self-test exists for.
const DECODERS = /\b(?:PNG\.sync\.read|parsePng|decodeCharacterPng|decodePetPng|createImageBitmap|sharp)\s*\(/;
const GATE_FILE = 'server/src/art/sheetPng.ts';
const gateSrc = read(GATE_FILE);
if (!gateSrc) {
  warn(`${GATE_FILE} not found — re-check by hand where a client's image is decoded`);
} else {
  // EVERY `…FromPng` the gate file exports is a door for a client's image — the art sheet and the
  // television picture today — so each one is checked on its own. `async function` since the
  // decode went to the threadpool, so match either spelling rather than the exact one of the day.
  const gates = [...gateSrc.matchAll(/export\s+(?:async\s+)?function\s+(\w+FromPng)\b/g)];
  if (!gates.some((g) => g[1] === 'sheetFromPng')) bad(`${GATE_FILE}: sheetFromPng not found — has it moved?`);
  for (const g of gates) {
    const fn = g.index;
    // Only this function's own text: up to the next export, so one gate's checks cannot vouch for
    // another's decode.
    const next = gateSrc.slice(fn + 1).search(/\nexport\s/);
    const body = next >= 0 ? gateSrc.slice(fn, fn + 1 + next) : gateSrc.slice(fn);
    const decodeAt = body.search(DECODERS);
    const before = decodeAt >= 0 ? body.slice(0, decodeAt) : '';
    const missing = [];
    if (decodeAt < 0) missing.push('no decode call found — has it moved?');
    if (!/\.(?:length|byteLength)\s*>=?\s*[\w$]*MAX[\w$]*|[\w$]*MAX[\w$]*\s*<=?\s*[\w$.]+\.(?:length|byteLength)/.test(before)) {
      missing.push('no byte cap before the decode');
    }
    if (!/readPngHeader\s*\(|readUInt32BE\(\s*16\s*\)/.test(before)) missing.push('the header is not read before the decode');
    if (!/MAX_SHEET_CELLS|width\s*\*\s*height/.test(before)) missing.push('the declared dimensions are not bounded');
    if (missing.length) bad(`a client's image is decoded unsafely in ${g[1]}: ${missing.join('; ')}`);
    else pass(`a client's image is byte-capped and header-checked before it is decoded (${g[1]})`);
  }
}

const handlerDecodes = handlers.filter((h) => DECODERS.test(h.body));
if (handlerDecodes.length) {
  bad('a message handler decodes an image itself instead of going through the guard:');
  listing(handlerDecodes.map((h) => h.name));
} else {
  pass('no message handler decodes an image itself');
}

// ── 5. Secrets and identity plumbing ────────────────────────────────────────

const SECRET_NAMES = /LIVEKIT_API_SECRET|LIVEKIT_API_KEY|PIXEL_ADMIN_TOKEN|scryptSync|passwordHash|pwHash/;
const clientLeaks = [];
for (const file of sources('client/src')) {
  const src = read(file);
  src.split('\n').forEach((l, i) => {
    if (SECRET_NAMES.test(l)) clientLeaks.push(`${file}:${i + 1}  ${l.trim().slice(0, 80)}`);
  });
}
if (clientLeaks.length) {
  bad('a server secret is named in client code:');
  listing(clientLeaks);
} else {
  pass('no server secret named anywhere in client/src');
}

const sendLeaks = [];
for (const file of serverFiles) {
  const src = read(file);
  for (const c of calls(src, String.raw`\b(?:client\.send|broadcast)\s*\(`)) {
    if (/apiSecret|API_SECRET|adminToken|passwordHash|pwHash|scryptHash/.test(c.text)) {
      sendLeaks.push(`${file}:${lineOf(src, c.at)}`);
    }
  }
}
if (sendLeaks.length) {
  bad('a secret is put into a message sent to clients:');
  listing(sendLeaks);
} else {
  pass('no secret appears in a client.send/broadcast payload');
}

const indexSrc = read('server/src/index.ts');
if (!/define\(WORLD_ROOM,\s*SimRoom,\s*\{[^}]*authRequired:\s*true/.test(indexSrc)) {
  bad('the world room is defined without authRequired: true — there is no anonymous mode');
} else if (!/attachFeedServer\([^)]*authRequired:\s*true/.test(indexSrc)) {
  bad('the agent feed is attached without authRequired: true');
} else {
  pass('world room and agent feed both require an account');
}

const feed = read('server/src/ingest/feedServer.ts');
if (!/getByAgentToken\(/.test(feed)) bad("the feed does not resolve its owner from the agent token — an agent's identity would be self-declared");
else pass("the feed resolves an agent's owner from the per-user agent token");

// The mod's reports, the feed's successor: the same rule, on a route. An owner taken from the body
// would let anybody put characters into the world under somebody else's name.
const reports = read('server/src/ingest/agentEvents.ts');
if (!/getByAgentToken\(/.test(reports) || !/const owner = agentOwner\(req\.headers\.authorization\)/.test(reports)) {
  bad("POST /agents/events does not resolve the agent's owner from the bearer token");
} else pass("the mod's reports resolve an agent's owner from the bearer token");

// Messages between people's agents (rust/crates/pa-api/src/agent_mail, mods/pixel-agents). Two
// promises, each lost by one careless line: only a signed-in PERSON lets somebody write to them (no
// token an agent can hold), and no message reaches Claude without that person pressing the button.
const mail = read('rust/crates/pa-api/src/agent_mail/mod.rs') + read('rust/crates/pa-api/src/agent_mail/stream.rs');
const mailRoutes = [...mail.matchAll(/\.route\("(\/[^"]+)", (?:get|post)\((?:\w+::)?(\w+)\)\)/g)];
const openMail = mailRoutes.filter(([, path, fn]) => {
  const at = mail.search(new RegExp(String.raw`\basync fn ${fn}\(`));
  const src = at < 0 ? '' : mail.slice(at, at + mail.slice(at).search(/\n}\n/));
  return !(path.startsWith('/account/') ? /Viewer\(\w+\): Viewer/ : /\bmessenger\(&state, &headers\)\.await/).test(src);
});
if (!mailRoutes.length) bad('agent messages: no routes found, so their gates are unchecked');
else if (openMail.length) bad(`agent messages: a route without its gate: ${openMail.map(([, p]) => p).join(', ')}`);
else pass(`all ${mailRoutes.length} agent-message routes are gated; consent needs a session, not a token`);

const mod = read('mods/pixel-agents/hooks/register.tsx');
const settle = /\nasync function settle\([\s\S]*?\n}\n/.exec(mod)?.[0] ?? '';
const intoPrompt = [...mod.matchAll(/\$\.(?:prompt\.(?:submit|fill|suggest)|session\.append|model\.\w+|agent\.\w+)/g)].length;
const decisions = [...mod.matchAll(/(?<!function )\bsettle\(/g)].length;
const pressed = [...mod.matchAll(/onPress=\{\(\) => settle\(/g)].length;
if (intoPrompt !== 1 || !/if \(isMine && give\) await \$\.prompt\.submit\(/.test(settle) || decisions !== pressed) {
  bad('the Claude Code mod can pass a message to Claude without the person accepting it');
} else pass('the mod gives Claude a message only from the button the person presses');

// A WebSocket this server accepts itself (not through Colyseus, whose transport listens on its
// own) must have an 'error' listener BEFORE its connection handler can return. `ws` reports every
// protocol violation as an 'error' event on the socket — a frame over `maxPayload`, a bad opcode,
// a reset — and Node throws an 'error' nobody listens for, which ends the process. That is how one
// oversized frame on /feed, from a caller with no token, stopped every zone (2026-12-02): the
// frame cap that bounds an untrusted client was the way an untrusted client killed the server.
const deafSockets = [];
let rawSocketServers = 0;
for (const file of serverFiles) {
  const src = read(file);
  if (!/new\s+WebSocketServer\s*\(/.test(src)) continue;
  for (const c of calls(src, String.raw`\.on\s*\(`)) {
    if (c.name !== 'connection') continue;
    rawSocketServers++;
    const listens = /\.on\s*\(\s*['"]error['"]/.exec(c.text);
    const firstReturn = /\breturn\b/.exec(c.text);
    if (!listens) deafSockets.push(`${file}:${lineOf(src, c.at)} — no 'error' listener on the accepted socket`);
    else if (firstReturn && firstReturn.index < listens.index) {
      deafSockets.push(`${file}:${lineOf(src, c.at)} — the handler can return before the 'error' listener is attached`);
    }
  }
}
if (deafSockets.length) {
  bad("a raw WebSocket has no 'error' listener on every path — one bad frame ends the process:");
  listing(deafSockets);
} else if (rawSocketServers === 0) {
  bad("no raw WebSocket connection handler found — the 'error' listener rule no longer sees the feed");
} else {
  pass(`every raw WebSocket (${rawSocketServers}) listens for 'error' before its handler can return`);
}

// ── What a human still decides ──────────────────────────────────────────────
check('a NEW public route / message: is its allow-list entry above still the smallest thing that works?');
check('rate limits and length caps on anything a compromised client can repeat (scrypt paths especially)');
check('personal data added to a synced schema: does every viewer being able to read it match what it is?');

process.exit(failed);
