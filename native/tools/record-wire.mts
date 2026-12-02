/**
 * Record real wire sessions against an isolated server (default port 2700) into native/fixtures/wire/.
 *
 * Per session directory:
 *   frames.jsonl   one line per WebSocket frame, both directions: socket, t, dir, code, raw bytes
 *                  (base64), and `decoded` (ROOM_DATA type+payload via msgpackr, ERROR, JOIN_ROOM header,
 *                  and for ROOM_STATE / ROOM_STATE_PATCH the JS SDK's `state.toJSON()` AFTER applying it)
 *   http.json      every matchmaking / auth request and response (tokens redacted)
 *   sockets.json   the WebSocket URLs (token redacted) and their close codes
 *   handshake.json the reflection type table the JS decoder built from the JOIN_ROOM handshake
 *   meta.json      what was recorded, counts, server protocol version
 *
 * Nothing here is written by hand: every byte is what the unchanged server sent.
 */
import { join } from 'node:path';

import { ADMIN_TOKEN, FIXTURES, ORIGIN, importFromServer, log, packageVersion, writeJson, writeJsonl, REDACTED } from './lib/env.mts';
import { Tap } from './lib/tap.mts';

const tap = new Tap();
tap.installFetch();
tap.installWebSocket();

const sdk = await importFromServer<any>('@colyseus/sdk');
const { Client } = sdk;
const OUT = join(FIXTURES, 'wire');
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

const USER = 'fixtureuser';
const PASS = 'fixtureuser-pw12345';

async function bearer(user = USER): Promise<string> {
  const res = await fetch(`${ORIGIN}/desktop/token`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: user, password: PASS, token: ADMIN_TOKEN }),
  });
  const body = (await res.json()) as { token?: string };
  if (!body.token) throw new Error(`no bearer: ${JSON.stringify(body)}`);
  return body.token;
}

type Ctx = { room: any; client: any; patches: number; fulls: number };

/** Join and wire the state tap so each ROOM_STATE / ROOM_STATE_PATCH frame carries toJSON() after it. */
async function joinZone(zone: string, token: string | null, extra: Record<string, unknown> = {}): Promise<Ctx> {
  const client = new Client(ORIGIN.replace('http', 'ws'));
  if (token) client.auth.token = token;
  const ctx: Ctx = { room: null, client, patches: 0, fulls: 0 };
  let pending: number | null = null;
  tap.onFrame = (f) => {
    if (f.dir === 's2c' && (f.code === 14 || f.code === 15)) {
      pending = f.i;
      if (f.code === 14) ctx.fulls++;
      else ctx.patches++;
    }
  };
  ctx.room = await client.joinOrCreate('world', { zone, ...extra });
  ctx.room.onStateChange(() => {
    if (pending !== null) {
      tap.frames[pending].decoded = ctx.room.state.toJSON();
      pending = null;
    }
  });
  // The first ROOM_STATE can already have been applied by the time joinOrCreate resolves.
  if (pending !== null) {
    tap.frames[pending].decoded = ctx.room.state.toJSON();
    pending = null;
  }
  return ctx;
}

function reflectionTable(room: any): unknown {
  const ctx = room.serializer?.decoder?.context ?? room.serializer?.decoder?.state?.constructor?._context;
  const types = ctx?.types ?? {};
  const out: unknown[] = [];
  for (const id of Object.keys(types)) {
    const t = types[id] as any;
    const meta = t?.[Symbol.metadata] ?? t?.constructor?.[Symbol.metadata];
    const fields: unknown[] = [];
    if (meta) for (const k of Object.keys(meta)) if (/^\d+$/.test(k)) fields.push({ index: Number(k), ...stripFn(meta[k]) });
    out.push({ id: Number(id), name: t?.name, fields });
  }
  return out;
}
function stripFn(o: any): Record<string, unknown> {
  const r: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(o ?? {})) {
    if (typeof v === 'function') r[k] = (v as Function).name || 'function';
    else if (typeof v !== 'object') r[k] = v;
    else if (v && 'constructor' in (v as object) && (v as any).name) r[k] = (v as any).name;
  }
  return r;
}

/**
 * `viewerIdentity` carries the account's agent token, the one per-account secret on this wire. It is replaced
 * by a same-length run of `R` in the raw bytes AND in the decoded JSON, so every frame stays well-formed and
 * every length is unchanged. Nothing else is altered. (The throwaway account lives in a data directory that
 * is deleted on every run; this is about not committing a credential-shaped string.)
 */
function redactSecrets(): number {
  const secrets = new Set<string>();
  for (const f of tap.frames) {
    const p = (f.decoded as any)?.payload;
    if (f.code === 13 && f.dir === 's2c' && p && typeof p.agentToken === 'string' && p.agentToken.length >= 8) secrets.add(p.agentToken);
  }
  let n = 0;
  for (const secret of secrets) {
    const needle = Buffer.from(secret, 'utf8');
    const filler = Buffer.alloc(needle.length, 0x52); // 'R'
    for (const f of tap.frames) {
      const raw = Buffer.from(f.b64, 'base64');
      let at = raw.indexOf(needle);
      while (at >= 0) { filler.copy(raw, at); n++; at = raw.indexOf(needle, at + needle.length); }
      f.b64 = raw.toString('base64');
      const p = (f.decoded as any)?.payload;
      if (p && p.agentToken === secret) p.agentToken = filler.toString('utf8');
    }
  }
  return n;
}

function save(name: string, meta: Record<string, unknown>, extra: Record<string, unknown> = {}): void {
  const redactedSecrets = redactSecrets();
  if (redactedSecrets) meta = { ...meta, agentTokenRedactions: redactedSecrets, redactionNote: 'agentToken in viewerIdentity replaced by same-length R-run in raw bytes and decoded' };
  const dir = join(OUT, name);
  writeJsonl(join(dir, 'frames.jsonl'), tap.frames);
  writeJson(join(dir, 'http.json'), tap.http);
  writeJson(join(dir, 'sockets.json'), tap.sockets);
  for (const [k, v] of Object.entries(extra)) writeJson(join(dir, `${k}.json`), v);
  const byCode: Record<string, number> = {};
  for (const f of tap.frames) byCode[`${f.dir}:${f.codeName}`] = (byCode[`${f.dir}:${f.codeName}`] ?? 0) + 1;
  const types: Record<string, number> = {};
  for (const f of tap.frames) {
    if (f.code === 13) {
      const t = String((f.decoded as any)?.type);
      types[`${f.dir}:${t}`] = (types[`${f.dir}:${t}`] ?? 0) + 1;
    }
  }
  writeJson(join(dir, 'meta.json'), {
    session: name,
    server: ORIGIN,
    frameCount: tap.frames.length,
    framesByCode: byCode,
    roomDataTypes: types,
    ...meta,
  });
  log(`${name}: ${tap.frames.length} frames`, JSON.stringify(byCode));
}

/** Wait until `n` patch frames have arrived, nudging our own pawn so the world has something to say. */
async function collectPatches(ctx: Ctx, n: number, maxMs: number): Promise<void> {
  const t0 = Date.now();
  let k = 0;
  const targets = [{ col: 28, row: 40 }, { col: 40, row: 47 }, { col: 20, row: 30 }];
  while (ctx.patches < n && Date.now() - t0 < maxMs) {
    if (k % 40 === 0) ctx.room.send('playerMove', targets[(k / 40) % targets.length | 0]);
    k++;
    await sleep(100);
  }
}

/* ------------------------------------------------------------------ 1. the main join, uponu */
{
  tap.reset();
  const token = await bearer();
  const ctx = await joinZone('uponu', token);
  log('joined uponu, session', ctx.room.sessionId);
  await sleep(1500);
  // Client messages worth having a real byte-level example of.
  ctx.room.send('playerMove', { col: 28, row: 40 });
  await sleep(300);
  ctx.room.send('chat', { text: 'hello from the fixture recorder' });
  await sleep(300);
  await collectPatches(ctx, 260, 150_000);
  const handshake = reflectionTable(ctx.room);
  save('join-uponu', { zone: 'uponu', patches: ctx.patches, fulls: ctx.fulls, ownSessionId: ctx.room.sessionId, mock: 'MOCK=8' }, { handshake });
  await ctx.room.leave(true);
  await sleep(500);
}

/* ------------------------------------------------------------------ 2. a race zone */
{
  tap.reset();
  const token = await bearer();
  const ctx = await joinZone('raceway', token);
  await sleep(1000);
  await collectPatches(ctx, 40, 20_000);
  save('join-raceway', { zone: 'raceway', patches: ctx.patches, fulls: ctx.fulls });
  await ctx.room.leave(true);
  await sleep(500);
}

/* ------------------------------------------------------------------ 2b. the other race zone, for its layout */
{
  tap.reset();
  const token = await bearer();
  const ctx = await joinZone('monza', token);
  await sleep(1000);
  await collectPatches(ctx, 20, 15_000);
  save('join-monza', { zone: 'monza', patches: ctx.patches, fulls: ctx.fulls });
  await ctx.room.leave(true);
  await sleep(500);
}

/* ------------------------------------------------------------------ 3. reconnect */
{
  tap.reset();
  const token = await bearer();
  const ctx = await joinZone('uponu', token);
  await collectPatches(ctx, 30, 20_000);
  await sleep(6000); // the SDK only retries a connection that lived >= 5 s (minUptime)
  const before = tap.frames.length;
  const reconnectionToken = ctx.room.reconnectionToken;
  // Abnormal drop: 4010 is the SDK's "network offline" code, which takes the transparent-reconnect path.
  const dropped = new Promise<void>((res) => ctx.room.onLeave(() => res()));
  ctx.room.onError?.(() => {});
  const ws = ctx.room.connection.transport.ws;
  ws.close(4010, 'fixture drop');
  await Promise.race([dropped, sleep(30_000)]);
  await sleep(14_000); // let the SDK's retry ladder (200 ms, 400 ms, ...) play out against a seat that is gone
  save('reconnect-attempt', {
    zone: 'uponu',
    note: 'client closes its socket with 4010; the SDK retries with reconnectionToken+skipHandshake against a room that holds no seat (wire.md WIRE-16)',
    framesBeforeDrop: before,
    reconnectionTokenShape: typeof reconnectionToken === 'string' ? reconnectionToken.replace(/[^:]+$/, REDACTED) : null,
  });

  // The rejoin the app performs after the overlay's /health poll answers: a fresh session, full state again.
  tap.reset();
  const again = await joinZone('uponu', token);
  await collectPatches(again, 30, 20_000);
  save('rejoin-after-drop', { zone: 'uponu', patches: again.patches, fulls: again.fulls });
  await again.room.leave(true);
  await sleep(300);
}

/* ------------------------------------------------------------------ 4. error paths */
{
  // 4a. no bearer: matchmake succeeds, the WebSocket gets ERROR 526 'unauthorized' then close 4002.
  tap.reset();
  try { await joinZone('uponu', null); } catch (e) { log('no-token join rejected as expected:', (e as Error).message); }
  await sleep(500);
  save('error-no-token', { expect: 'ERROR 526 unauthorized, close 4002' });

  // 4b. bad bearer.
  tap.reset();
  try { await joinZone('uponu', 'not-a-real-token-0123456789012345678901234'); } catch (e) { log('bad-token join rejected as expected:', (e as Error).message); }
  await sleep(500);
  save('error-bad-token', { expect: 'ERROR 526 unauthorized, close 4002' });

  // 4c. an expired/unknown seat: matchmake with a good bearer, then connect with a made-up sessionId.
  tap.reset();
  const token = await bearer();
  const mm = await fetch(`${ORIGIN}/matchmake/joinOrCreate/world`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
    body: JSON.stringify({ zone: 'uponu' }),
  });
  const seat = (await mm.json()) as { roomId: string; processId: string };
  const WS = globalThis.WebSocket;
  const ws = new WS(`${ORIGIN.replace('http', 'ws')}/${seat.processId}/${seat.roomId}?sessionId=NOSUCHSEAT&_authToken=${token}`);
  ws.binaryType = 'arraybuffer';
  await new Promise((r) => { ws.onclose = () => r(null); setTimeout(r, 5000); });
  save('error-bad-seat', { expect: 'ERROR 524 seat reservation expired., close 4002' });
}

writeJson(join(OUT, 'index.json'), {
  sessions: ['join-uponu', 'join-raceway', 'join-monza', 'reconnect-attempt', 'rejoin-after-drop', 'error-no-token', 'error-bad-token', 'error-bad-seat'],
  msgpackr: packageVersion('@colyseus/sdk', 'msgpackr'),
});
log('wire done');
process.exit(0);
