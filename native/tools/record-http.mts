/**
 * Record the HTTP routes the desktop client uses (native/docs/spec/http.md) against the isolated server:
 * status, headers and body of each response, plus the request that provoked it. Bearer tokens, passwords,
 * the admin token, TOTP secrets/codes/tickets and recovery codes are redacted before anything is written.
 *
 *   fixtures/http/<scenario>.json   [{ name, request, response }]  (headers lower-cased; Date/ETag are as served)
 *   fixtures/http/bodies/<sha256>.<ext>   binary bodies (PNG art) and large HTML pages, referenced by sha256
 *   fixtures/http/index.json
 *
 * Accounts created here exist only in the throwaway data directory of the isolated instance.
 */
import { createHmac } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { ADMIN_TOKEN, FIXTURES, ORIGIN, REDACTED, REPO, importFromServer, importShared, log, redactBody, redactHeaders, redactUrl, sha256, writeBytes, writeJson } from './lib/env.mts';

const OUT = join(FIXTURES, 'http');
const BODIES = join(OUT, 'bodies');
const { PNG } = await importFromServer<any>('pngjs');
const effects = await importShared('office/effects.ts');
const kartArt = await importShared('office/race/kartArt.ts');
const tv = await importShared('office/tvScreen.ts');

type Rec = { name: string; request: Record<string, unknown>; response: Record<string, unknown> };
let scenario: Rec[] = [];
const index: Record<string, { requests: number; statuses: number[] }> = {};
const startScenario = () => { scenario = []; };
function endScenario(name: string): void {
  writeJson(join(OUT, `${name}.json`), scenario);
  index[name] = { requests: scenario.length, statuses: scenario.map((r) => (r.response as any).status) };
  log(`http/${name}.json (${scenario.length} requests)`);
}

/** The TV ticket is a one-use capability: blank it in the recorded request header. */
function redactTv(h: Record<string, string>): Record<string, string> {
  const v = h['x-pixel-tv'];
  if (!v) return h;
  try { const o = JSON.parse(v); if (o && typeof o === 'object' && 'ticket' in o) o.ticket = REDACTED; return { ...h, 'x-pixel-tv': JSON.stringify(o) }; } catch { return h; }
}

type CallOpts = {
  name: string;
  method?: string;
  path: string;
  bearer?: string | null;
  headers?: Record<string, string>;
  json?: unknown;
  body?: Uint8Array | string;
};
type Result = { status: number; headers: Headers; json: any; bytes: Uint8Array; text: string };

async function call(o: CallOpts): Promise<Result> {
  const method = (o.method ?? 'GET').toUpperCase();
  const headers: Record<string, string> = { ...(o.headers ?? {}) };
  if (o.bearer) headers.authorization = `Bearer ${o.bearer}`;
  let body: any;
  if (o.json !== undefined) { body = JSON.stringify(o.json); headers['content-type'] ??= 'application/json'; }
  else if (o.body !== undefined) body = o.body;
  const t0 = performance.now();
  const res = await fetch(`${ORIGIN}${o.path}`, { method, headers, body, redirect: 'manual' });
  const bytes = new Uint8Array(await res.arrayBuffer());
  const ms = Math.round(performance.now() - t0);
  const ct = res.headers.get('content-type') ?? '';
  const text = /json|text|html|javascript|xml/.test(ct) ? Buffer.from(bytes).toString('utf8') : '';
  let json: any = null;
  try { json = JSON.parse(text); } catch { /* not json */ }
  const resHeaders: Record<string, string> = {};
  res.headers.forEach((v, k) => (resHeaders[k] = v));
  // Body representation: JSON inline (redacted), small text inline, everything else by hash into bodies/.
  let bodyRec: Record<string, unknown>;
  if (json !== null) bodyRec = { kind: 'json', value: redactBody(json) };
  else if (text && bytes.length <= 4096) bodyRec = { kind: 'text', value: text };
  else if (bytes.length > 0) {
    const h = sha256(bytes);
    const ext = /png/.test(ct) ? 'png' : /html/.test(ct) ? 'html' : 'bin';
    writeBytes(join(BODIES, `${h}.${ext}`), bytes);
    bodyRec = { kind: 'file', file: `bodies/${h}.${ext}`, sha256: h, bytes: bytes.length };
  } else bodyRec = { kind: 'empty' };
  let reqBody: unknown = null;
  if (o.json !== undefined) reqBody = redactBody(o.json);
  else if (o.body !== undefined) {
    const b = typeof o.body === 'string' ? Buffer.from(o.body) : Buffer.from(o.body);
    const h = sha256(b);
    if (b.length > 64) writeBytes(join(BODIES, `${h}.req`), b);
    reqBody = { kind: b.length > 64 ? 'file' : 'inline', ...(b.length > 64 ? { file: `bodies/${h}.req` } : { text: b.toString('latin1') }), sha256: h, bytes: b.length };
  }
  scenario.push({
    name: o.name,
    request: { method, path: redactUrl(o.path), headers: redactTv(redactHeaders(headers)), body: reqBody },
    response: { status: res.status, statusText: res.statusText, headers: redactHeaders(resHeaders), body: bodyRec, elapsedMs: ms },
  });
  return { status: res.status, headers: res.headers, json, bytes, text };
}

const tokenFor = async (name: string, pw: string, admin = false): Promise<string> => {
  const r = await call({ name: `setup: sign in ${name}`, method: 'POST', path: '/desktop/token', json: { username: name, password: pw, ...(admin ? { token: ADMIN_TOKEN } : {}) } });
  if (!r.json?.token) throw new Error(`no token for ${name}: ${r.status} ${r.text}`);
  return r.json.token as string;
};

/* RFC 6238 (SHA-1, 30 s, 6 digits): the one thing a client has to compute itself. */
function b32decode(s: string): Buffer {
  const A = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';
  let bits = '';
  for (const c of s.replace(/=+$/, '').toUpperCase()) bits += A.indexOf(c).toString(2).padStart(5, '0');
  const out: number[] = [];
  for (let i = 0; i + 8 <= bits.length; i += 8) out.push(parseInt(bits.slice(i, i + 8), 2));
  return Buffer.from(out);
}
function totp(secret: string, offsetSteps = 0): string {
  const counter = Math.floor(Date.now() / 30000) + offsetSteps;
  const buf = Buffer.alloc(8);
  buf.writeBigUInt64BE(BigInt(counter));
  const h = createHmac('sha1', b32decode(secret)).update(buf).digest();
  const o = h[h.length - 1] & 15;
  const n = ((h[o] & 0x7f) << 24) | (h[o + 1] << 16) | (h[o + 2] << 8) | h[o + 3];
  return String(n % 1_000_000).padStart(6, '0');
}
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/* ================================================================== 1. health, gate, sign-in, sign-out */
startScenario();
await call({ name: 'health', path: '/health' });
const adminTok = await tokenFor('fixtureuser', 'fixtureuser-pw12345', true); // creates-or-signs-in as admin
await call({ name: 'sign-in again without the admin token', method: 'POST', path: '/desktop/token', json: { username: 'fixtureuser', password: 'fixtureuser-pw12345' } });
await call({ name: 'sign-in: normalised login id (upper case, spaces)', method: 'POST', path: '/desktop/token', json: { username: '  FixtureUser ', password: 'fixtureuser-pw12345' } });
await call({ name: 'wrong password', method: 'POST', path: '/desktop/token', json: { username: 'fixtureuser', password: 'wrong-password' } });
await call({ name: 'unknown account', method: 'POST', path: '/desktop/token', json: { username: 'nobody-here', password: 'whatever1' } });
await call({ name: 'empty body', method: 'POST', path: '/desktop/token', json: {} });
await call({ name: 'wrong admin token on a new account', method: 'POST', path: '/desktop/token', json: { username: 'newbie', password: 'newbie-pw123', token: 'not-the-admin-token' } });
await call({ name: 'right admin token, password too short', method: 'POST', path: '/desktop/token', json: { username: 'newbie', password: 'abc', token: ADMIN_TOKEN } });
await call({ name: 'right admin token, password 129 chars', method: 'POST', path: '/desktop/token', json: { username: 'newbie', password: 'p'.repeat(129), token: ADMIN_TOKEN } });
await call({ name: 'sets.json without a bearer (JSON client)', path: '/assets/tiled/sets.json' });
await call({ name: 'sets.json with a bearer', path: '/assets/tiled/sets.json', bearer: adminTok });
await call({ name: 'sets.json, HTML navigation, no bearer', path: '/assets/tiled/sets.json', headers: { accept: 'text/html' } });
await call({ name: 'sets.json with a bad bearer', path: '/assets/tiled/sets.json', bearer: 'not-a-real-token-0123456789012345678901234' });
const sets = (await call({ name: 'sets.json again (revalidation headers)', path: '/assets/tiled/sets.json', bearer: adminTok })).json;
const setsEtag = scenario[scenario.length - 1].response as any;
await call({ name: 'sets.json If-None-Match', path: '/assets/tiled/sets.json', bearer: adminTok, headers: { 'if-none-match': setsEtag.headers.etag ?? '' } });
for (const s of (sets.sheets ?? []).slice(0, 2)) await call({ name: `sheet ${s.name}`, path: `/assets/tiled/${s.img || `png/baked/${s.name}.png`}`, bearer: adminTok });
await call({ name: 'atlas manifest', path: `/assets/tiled/${sets.atlas || 'png/baked/atlas-furniture.json'}`, bearer: adminTok });
await call({ name: 'tiled assets without bearer (gated)', path: '/assets/tiled/sets.json?x=1' });
{
  // The client BUILD is the one public prefix (AGENTS.md "The GET gate is an allow-list"): fetch a real file of it, no bearer.
  const { readdirSync } = await import('node:fs');
  const first = readdirSync(join(REPO, 'client', 'dist', 'assets')).filter((f) => f.endsWith('.js')).sort()[0];
  await call({ name: 'client build file, no bearer (public)', path: `/assets/${first}` });
}
await call({ name: 'matchmake without a bearer', method: 'POST', path: '/matchmake/joinOrCreate/world', json: { zone: 'uponu' } });
await call({ name: 'matchmake with a bearer', method: 'POST', path: '/matchmake/joinOrCreate/world', bearer: adminTok, json: { zone: 'uponu' } });
await call({ name: 'matchmake unknown method', method: 'POST', path: '/matchmake/nosuchmethod/world', bearer: adminTok, json: {} });
await call({ name: 'matchmake unknown room', method: 'POST', path: '/matchmake/joinOrCreate/nosuchroom', bearer: adminTok, json: {} });
endScenario('signin-and-gate');

/* sign-out: a throwaway session so the main bearer stays valid */
startScenario();
const so = await tokenFor('signoutuser', 'signoutuser-pw12345', true);
await call({ name: 'gated GET with the session', path: '/assets/tiled/sets.json', bearer: so });
await call({ name: 'sign-out with a token', method: 'POST', path: '/desktop/signout', bearer: so });
await call({ name: 'gated GET after sign-out', path: '/assets/tiled/sets.json', bearer: so });
await call({ name: 'sign-out without a token', method: 'POST', path: '/desktop/signout' });
endScenario('signout');

/* ================================================================== 2. art */
startScenario();
const tok = adminTok;
await call({ name: 'art character char_0', path: '/art/character/char_0', bearer: tok });
const et = (scenario[scenario.length - 1].response as any).headers.etag as string;
await call({ name: 'art character char_0 with ?v= (immutable)', path: '/art/character/char_0?v=x', bearer: tok });
await call({ name: 'art character char_0 If-None-Match', path: '/art/character/char_0', bearer: tok, headers: { 'if-none-match': et } });
await call({ name: 'art character char_0 If-None-Match stale', path: '/art/character/char_0', bearer: tok, headers: { 'if-none-match': '"000000000000"' } });
await call({ name: 'art character char_0 without bearer', path: '/art/character/char_0' });
for (let i = 0; i <= 6; i++) if (i) await call({ name: `art character char_${i}`, path: `/art/character/char_${i}`, bearer: tok });
for (const k of ['dog', 'cat', 'bird']) for (const i of [0, 1]) await call({ name: `art pet ${k}_${i}`, path: `/art/pet/${k}_${i}`, bearer: tok });
for (const e of effects.EFFECT_SHEETS) await call({ name: `art effect ${e.id}`, path: `/art/effect/${e.id}`, bearer: tok });
for (const v of kartArt.VEHICLE_ART) await call({ name: `art vehicle ${v.id}`, path: `/art/vehicle/${v.id}`, bearer: tok });
for (const bad of ['/art/pet/zzz', '/art/effect/zzz', '/art/vehicle/zzz', '/art/bogus/x', '/art/character/..%2Fetc', '/art/character/', '/art/character/char_99', '/art/avatar/nobody']) await call({ name: `art 404: ${bad}`, path: bad, bearer: tok });

// art save
const sheetOf = async (kind: string, id: string) => new Uint8Array((await call({ name: `setup: fetch ${kind}/${id}`, path: `/art/${kind}/${id}`, bearer: tok })).bytes);
scenario.pop(); // the setup fetch is not part of the contract being recorded
const char0 = await sheetOf('character', 'char_0');
// char_0's sheet is 7 columns wide: the saved spec's tracks must sum to the sheet's frame count (artSaveApi).
const spec0 = { frame: { w: 16, h: 32 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }, { name: 'typing', frames: 2, play: 'loop' }, { name: 'reading', frames: 2, play: 'loop' }] };
const meta = (o: unknown) => JSON.stringify(o);
const png = (w: number, h: number) => { const p = new PNG({ width: w, height: h }); p.data.fill(200); return new Uint8Array(PNG.sync.write(p)); };
await call({ name: 'avatar save: no metadata header', method: 'POST', path: '/art/avatar', bearer: tok, body: 'x' });
await call({ name: 'avatar save: not a PNG', method: 'POST', path: '/art/avatar', bearer: tok, headers: { 'x-pixel-sheet': meta({ name: 'x' }) }, body: 'this is not a png' });
await call({ name: 'avatar save: 3x3 PNG with 16x32 frames', method: 'POST', path: '/art/avatar', bearer: tok, headers: { 'x-pixel-sheet': meta({ name: 'x', spec: spec0 }) }, body: png(3, 3) });
await call({ name: 'avatar save: metadata not JSON', method: 'POST', path: '/art/avatar', bearer: tok, headers: { 'x-pixel-sheet': '{nope' }, body: char0 });
await call({ name: 'avatar save: metadata too long', method: 'POST', path: '/art/avatar', bearer: tok, headers: { 'x-pixel-sheet': meta({ name: 'x'.repeat(5000) }) }, body: char0 });
await call({ name: 'avatar save: no bearer', method: 'POST', path: '/art/avatar', headers: { 'x-pixel-sheet': meta({ name: 'x', spec: spec0 }) }, body: char0 });
await call({ name: 'asset save: unknown type', method: 'POST', path: '/art/asset/nosuch/fixture-skin', bearer: tok, headers: { 'x-pixel-sheet': meta({ name: 'fixture skin', spec: spec0 }) }, body: char0 });
await call({ name: 'asset save: bad name', method: 'POST', path: '/art/asset/character/bad%20name!', bearer: tok, headers: { 'x-pixel-sheet': meta({ name: 'x', spec: spec0 }) }, body: char0 });

// a non-admin account
await call({ name: 'setup: create a non-admin account (admin API)', method: 'POST', path: '/admin/users', bearer: tok, json: { loginId: 'plainuser', password: 'plainuser-pw12345' } });
const plain = await tokenFor('plainuser', 'plainuser-pw12345');
await call({ name: 'asset save as non-admin', method: 'POST', path: '/art/asset/character/fixture-skin', bearer: plain, headers: { 'x-pixel-sheet': meta({ name: 'fixture skin', spec: spec0 }) }, body: char0 });
await call({ name: 'avatar save as non-admin (own avatar is allowed)', method: 'POST', path: '/art/avatar', bearer: plain, headers: { 'x-pixel-sheet': meta({ name: 'plain avatar', spec: spec0 }) }, body: char0 });
await call({ name: 'avatar art as served after the save', path: '/art/character/pa:plainuser', bearer: plain });
await call({ name: 'asset save as admin', method: 'POST', path: '/art/asset/character/fixture-skin', bearer: tok, headers: { 'x-pixel-sheet': meta({ name: 'fixture skin', spec: spec0 }) }, body: char0 });
await call({ name: 'asset art as served after the save', path: '/art/character/fixture-skin', bearer: tok });
endScenario('art');

/* ================================================================== 3. television (ticketless refusals; a real ticket needs a map with a television) */
startScenario();
await call({ name: 'tv clear without ticket', method: 'POST', path: '/tv/screen/clear', bearer: tok, headers: { 'x-pixel-tv': JSON.stringify({ ticket: 'bogus' }) } });
await call({ name: 'tv clear without header', method: 'POST', path: '/tv/screen/clear', bearer: tok });
await call({ name: 'tv upload without header', method: 'POST', path: '/tv/screen', bearer: tok, headers: { 'content-type': 'image/png' }, body: png(16, 16) });
await call({ name: 'tv upload with a bogus ticket', method: 'POST', path: '/tv/screen', bearer: tok, headers: { 'content-type': 'image/png', 'x-pixel-tv': JSON.stringify({ ticket: 'bogus', frameW: 16, frameH: 16, delays: [100] }) }, body: png(16, 16) });
await call({ name: 'tv upload without bearer', method: 'POST', path: '/tv/screen', headers: { 'content-type': 'image/png', 'x-pixel-tv': JSON.stringify({ ticket: 'bogus', frameW: 16, frameH: 16, delays: [100] }) }, body: png(16, 16) });
await call({ name: 'tv picture GET, no screen there', path: '/tv/uponu/5,14/000000000000000000000000', bearer: tok });
await call({ name: 'tv picture GET, bad screen key', path: '/tv/uponu/x,y/000000000000000000000000', bearer: tok });
await call({ name: 'tv picture GET, bad hash', path: '/tv/uponu/5,14/nothex', bearer: tok });
await call({ name: 'tv picture GET, no bearer', path: '/tv/uponu/5,14/000000000000000000000000' });
void tv;
endScenario('tv');

/* ================================================================== 3b. television, happy path (uponu places one now) */
startScenario();
{
  const sc = JSON.parse(readFileSync(join(FIXTURES, 'sharedlogic', 'scene_queries.json'), 'utf8'));
  const target = sc.uponu_allOff?.tvTargets?.[0]?.key as string | undefined;
  if (!target) { log('!!! no television on uponu: the TV happy path is NOT recorded'); }
  else {
    const [col, row] = target.split(',').map(Number);
    const { Client } = await importFromServer<any>('@colyseus/sdk');
    const client = new Client(ORIGIN.replace('http', 'ws'));
    client.auth.token = tok;
    const room = await client.joinOrCreate('world', { zone: 'uponu' });
    const tickets: string[] = [];
    room.onMessage('m', (msg: any) => { if (msg?.type === 'tvScreenReady') tickets.push(msg.ticket); });
    const waitTicket = async (n: number) => { for (let i = 0; i < 600 && tickets.length < n; i++) await sleep(100); return tickets[n - 1]; };
    room.send('actionApproach', { col, row });
    const t1 = await waitTicket(1);
    if (!t1) log('!!! no tvScreenReady arrived within 60 s: the TV happy path is NOT recorded');
    else {
      const gridOf = tv.tvGrid; // the original's own grid function decides the packed size
      const mk = (frameW: number, frameH: number, frames: number) => {
        const g = gridOf(frameW, frameH, frames);
        const p = new PNG({ width: g.width, height: g.height });
        for (let y = 0; y < g.height; y++) for (let x = 0; x < g.width; x++) { const i = (y * g.width + x) * 4; p.data[i] = (x * 7) & 255; p.data[i + 1] = (y * 13) & 255; p.data[i + 2] = (Math.floor(x / frameW) * 90) & 255; p.data[i + 3] = 255; }
        return new Uint8Array(PNG.sync.write(p));
      };
      const hdr = (o: unknown) => ({ 'content-type': 'image/png', 'x-pixel-tv': JSON.stringify(o) });
      await call({ name: 'tv upload: wrong grid size is refused (ticket survives)', method: 'POST', path: '/tv/screen', bearer: tok, headers: hdr({ ticket: t1, frameW: 32, frameH: 24, delays: [100, 250] }), body: mk(16, 16, 2) });
      await call({ name: 'tv upload: bad frame count is refused', method: 'POST', path: '/tv/screen', bearer: tok, headers: hdr({ ticket: t1, frameW: 32, frameH: 24, delays: [] }), body: mk(32, 24, 1) });
      await call({ name: 'tv upload: frame wider than 128 is refused', method: 'POST', path: '/tv/screen', bearer: tok, headers: hdr({ ticket: t1, frameW: 129, frameH: 24, delays: [100] }), body: mk(129, 24, 1) });
      const up = await call({ name: 'tv upload: two frames 32x24, delays 100 and 250', method: 'POST', path: '/tv/screen', bearer: tok, headers: hdr({ ticket: t1, frameW: 32, frameH: 24, delays: [100, 250] }), body: mk(32, 24, 2) });
      await call({ name: 'tv upload: the spent ticket again', method: 'POST', path: '/tv/screen', bearer: tok, headers: hdr({ ticket: t1, frameW: 32, frameH: 24, delays: [100, 250] }), body: mk(32, 24, 2) });
      await sleep(1500);
      const entry = room.state.tvScreens?.get?.(target)?.toJSON?.();
      scenario.push({ name: 'synced RoomState.tvScreens entry after the upload (from the room, not HTTP)', request: { method: 'STATE', path: `tvScreens[${target}]`, headers: {}, body: null }, response: { status: 0, statusText: '', headers: {}, body: { kind: 'json', value: entry ?? null }, elapsedMs: 0 } });
      if (entry?.src) {
        const g = await call({ name: 'tv picture GET (current hash)', path: entry.src, bearer: tok });
        await call({ name: 'tv picture GET, If-None-Match', path: entry.src, bearer: tok, headers: { 'if-none-match': g.headers.get('etag') ?? '' } });
        await call({ name: 'tv picture GET, another hash', path: entry.src.replace(/[0-9a-f]{24}$/, '0'.repeat(24)), bearer: tok });
        await call({ name: 'tv picture GET, encoded comma', path: entry.src.replace(',', '%2C'), bearer: tok });
        await call({ name: 'tv picture GET, no bearer', path: entry.src });
      }
      room.send('actionApproach', { col, row });
      const t2 = await waitTicket(2);
      if (t2) {
        await call({ name: 'tv clear', method: 'POST', path: '/tv/screen/clear', bearer: tok, headers: { 'x-pixel-tv': JSON.stringify({ ticket: t2 }) } });
        await sleep(1000);
        if (entry?.src) await call({ name: 'tv picture GET after clear', path: entry.src, bearer: tok });
      } else log('!!! second tvScreenReady did not arrive: tv clear not recorded');
      void up;
    }
    await room.leave(true);
  }
}
endScenario('tv-flow');

/* ================================================================== 4. account, OIDC, config */
startScenario();
await call({ name: 'oauth config', path: '/auth/oauth/config' });
await call({ name: 'desktop oauth start (no provider)', method: 'POST', path: '/desktop/oauth/start', json: {} });
await call({ name: 'desktop oauth token, unknown code', method: 'POST', path: '/desktop/oauth/token', json: { code: 'unknown' } });
await call({ name: 'totp status', path: '/account/totp', bearer: tok });
await call({ name: 'totp status, no bearer', path: '/account/totp' });
await call({ name: 'oauth link status', path: '/auth/oauth/link/status', bearer: tok });
await call({ name: 'oauth link status, no bearer', path: '/auth/oauth/link/status' });
await call({ name: 'oauth link start', method: 'POST', path: '/auth/oauth/link/start', bearer: tok, json: {} });
await call({ name: 'oauth link poll', method: 'POST', path: '/auth/oauth/link/poll', bearer: tok, json: { id: 'unknown' } });
await call({ name: 'oauth link disconnect', method: 'POST', path: '/auth/oauth/link/disconnect', bearer: tok, json: {} });
await call({ name: 'mumble config', path: '/mumble/config', bearer: tok });
await call({ name: 'mumble config, no bearer', path: '/mumble/config' });
await call({ name: 'timetracking config', path: '/timetracking/config', bearer: tok });
await call({ name: 'timetracking config, no bearer', path: '/timetracking/config' });
const cat = await call({ name: 'arcade catalog (public)', path: '/arcade/catalog' });
await call({ name: 'arcade allowed-games, global', path: '/arcade/allowed-games' });
await call({ name: 'arcade allowed-games, zone + cabinet', path: '/arcade/allowed-games?zone=uponu&cabinet=3,4' });
await call({ name: 'arcade allowed-games, bad cabinet', path: '/arcade/allowed-games?zone=uponu&cabinet=x' });
const firstGame = cat.json?.games?.[0]?.file;
await call({ name: 'arcade content, no bearer', path: `/arcade/content/${firstGame ?? 'none.zip'}` });
await call({ name: 'arcade content, bearer', path: `/arcade/content/${firstGame ?? 'none.zip'}`, bearer: tok });
await call({ name: 'arcade content, path traversal', path: '/arcade/content/..%2F..%2Fpackage.json', bearer: tok });
endScenario('account-config');

/* ================================================================== 5. HTML pages the desktop never loads, for the gate's record */
startScenario();
await call({ name: 'GET / no session (HTML)', path: '/', headers: { accept: 'text/html' } });
await call({ name: 'GET / no session (JSON client)', path: '/', headers: { accept: 'application/json' } });
await call({ name: 'GET /login', path: '/login' });
await call({ name: 'GET /register', path: '/register' });
await call({ name: 'GET /logout', path: '/logout' });
await call({ name: 'GET /meet/<slug>/info (nonexistent)', path: '/meet/no-such-room/info' });
await call({ name: 'GET /meet/<slug> (nonexistent)', path: '/meet/no-such-room' });
await call({ name: 'POST /meet/<slug>/join (nonexistent)', method: 'POST', path: '/meet/no-such-room/join', json: { name: 'x' } });
await call({ name: 'admin route as non-admin', path: '/admin/users', bearer: plain });
await call({ name: 'admin route without bearer', path: '/admin/users' });
await call({ name: 'admin route as admin', path: '/admin/users', bearer: tok });
endScenario('pages-and-admin');

/* ================================================================== 6. two-factor (a dedicated account) */
startScenario();
const T_USER = 'totpuser';
const T_PW = 'totpuser-pw12345';
const tt = await tokenFor(T_USER, T_PW, true);
const setup = await call({ name: 'totp setup', method: 'POST', path: '/account/totp/setup', bearer: tt, json: {} });
const secret = setup.json.secret as string;
await call({ name: 'totp enable, wrong code', method: 'POST', path: '/account/totp/enable', bearer: tt, json: { code: '000000', password: T_PW } });
await call({ name: 'totp enable, wrong password', method: 'POST', path: '/account/totp/enable', bearer: tt, json: { code: totp(secret), password: 'nope-nope' } });
const enabled = await call({ name: 'totp enable', method: 'POST', path: '/account/totp/enable', bearer: tt, json: { code: totp(secret), password: T_PW } });
const recovery = (enabled.json.recoveryCodes as string[])[0];
await call({ name: 'totp status after enable', path: '/account/totp', bearer: tt });
const needs = await call({ name: 'sign-in with 2FA on: ticket', method: 'POST', path: '/desktop/token', json: { username: T_USER, password: T_PW } });
const ticket = needs.json.ticket as string;
await call({ name: 'totp step, wrong code', method: 'POST', path: '/desktop/token/totp', json: { ticket, code: '000000' } });
await call({ name: 'totp step, unknown ticket', method: 'POST', path: '/desktop/token/totp', json: { ticket: 'nope', code: '000000' } });
// the code that enabled this account is spent (a step is accepted once), so use the next step
await call({ name: 'totp step, right code', method: 'POST', path: '/desktop/token/totp', json: { ticket, code: totp(secret, 1) } });
const n2 = await call({ name: 'sign-in with 2FA on: second ticket (recovery code path)', method: 'POST', path: '/desktop/token', json: { username: T_USER, password: T_PW } });
await call({ name: 'totp step, recovery code', method: 'POST', path: '/desktop/token/totp', json: { ticket: n2.json.ticket, code: recovery } });
const n3 = await call({ name: 'sign-in with 2FA on: third ticket (spent by wrong codes)', method: 'POST', path: '/desktop/token', json: { username: T_USER, password: T_PW } });
for (let i = 0; i < 5; i++) await call({ name: `totp step, wrong code #${i + 1} on one ticket`, method: 'POST', path: '/desktop/token/totp', json: { ticket: n3.json.ticket, code: '111111' } });
await call({ name: 'totp recovery regenerate, a code from the future step (refused)', method: 'POST', path: '/account/totp/recovery', bearer: tt, json: { code: totp(secret, 2), password: T_PW } });
log('waiting 31 s for the next TOTP step (a step is accepted once)');
await sleep(31_000);
const regen = await call({ name: 'totp recovery regenerate', method: 'POST', path: '/account/totp/recovery', bearer: tt, json: { code: totp(secret, 1), password: T_PW } });
await call({ name: 'totp disable, wrong password', method: 'POST', path: '/account/totp/disable', bearer: tt, json: { code: (regen.json.recoveryCodes as string[])[0], password: 'nope-nope' } });
await call({ name: 'totp disable (with a recovery code)', method: 'POST', path: '/account/totp/disable', bearer: tt, json: { code: (regen.json.recoveryCodes as string[])[0], password: T_PW } });
await call({ name: 'sign-in after disable', method: 'POST', path: '/desktop/token', json: { username: T_USER, password: T_PW } });
await call({ name: 'totp cancel (nothing pending)', method: 'POST', path: '/account/totp/cancel', bearer: tt, json: {} });
endScenario('totp');

/* ================================================================== 7. throttle (last: it can lock a login id for a minute) */
startScenario();
await tokenFor('throttleuser', 'throttleuser-pw12345', true);
for (let i = 0; i < 12; i++) await call({ name: `wrong password #${i + 1}`, method: 'POST', path: '/desktop/token', json: { username: 'throttleuser', password: `wrong-${i}` } });
await call({ name: 'right password while throttled', method: 'POST', path: '/desktop/token', json: { username: 'throttleuser', password: 'throttleuser-pw12345' } });
endScenario('throttle');

writeJson(join(OUT, 'index.json'), { origin: 'isolated instance', redactionMarker: REDACTED, scenarios: index, notNeedingRedaction: 'passwords in request bodies are replaced by the marker; response tokens, tickets, secrets, recovery codes likewise' });
log('http done');
process.exit(0);
