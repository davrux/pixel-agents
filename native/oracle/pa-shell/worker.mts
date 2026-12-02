/**
 * One zone's worth of pa-shell fixtures. Run by gen.mts as a child with TZ=<zone> (the TypeScript's local
 * time is the process zone, which cannot be changed after start), and prints one JSON document.
 *
 *   node --import tsx --import preload.mjs worker.mts <kind> <zone>
 *
 * kind = dates | requests | snapshots | scenarios
 */
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { REPO } from '../../tools/lib/env.mts';
import { extractFn } from '../../tools/lib/extract.mts';

const TT = join(REPO, 'desktop/src/timetracking');
// AbortSignal.timeout's timer is unref'd: without something ref'd the process would exit during a hang.
const keepAlive = setInterval(() => undefined, 1000);
const kind = process.argv[2];
const zone = process.argv[3] ?? 'UTC';

// ---- a Date whose clock is ours ------------------------------------------------------------------------
const RealDate = Date;
let fakeNow = RealDate.UTC(2024, 2, 13, 12, 0, 0);
class FakeDate extends RealDate {
  constructor(...a: any[]) {
    if (a.length === 0) super(fakeNow);
    else super(...(a as [any]));
  }
  static now(): number {
    return fakeNow;
  }
}
(globalThis as any).Date = FakeDate;
const setNow = (ms: number): void => {
  fakeNow = ms;
};

// ---- a stubbed fetch with a script -----------------------------------------------------------------------
interface Resp {
  status?: number;
  json?: unknown;
  text?: string;
  pad?: number; // a JSON object whose one string is this long
  headers?: Record<string, string>;
  throw?: string;
  hang?: boolean;
}
interface Logged {
  method: string;
  target: string;
  accept: string | null;
  contentType: string | null;
  authorization: string | null;
  body: string | null;
}
let script: Record<string, Resp[]> = {};
let logged: Logged[] = [];
let inFlight = 0;
const used: Record<string, number> = {};

function pickResp(method: string, pathname: string, body: string | null): Resp | null {
  const keys: string[] = [];
  if (body) {
    try {
      const g = JSON.parse(body)?.grant_type;
      if (typeof g === 'string') keys.push(`${method} ${pathname}#${g}`);
    } catch {
      /* not JSON */
    }
  }
  keys.push(`${method} ${pathname}`);
  for (const k of keys) {
    const list = script[k];
    if (!list || list.length === 0) continue;
    const i = Math.min(used[k] ?? 0, list.length - 1);
    used[k] = (used[k] ?? 0) + 1;
    return list[i];
  }
  return null;
}

globalThis.fetch = (async (input: any, init: any = {}) => {
  const url = new URL(String(input));
  const headers: Record<string, string> = {};
  for (const [k, v] of Object.entries(init.headers ?? {})) headers[k.toLowerCase()] = String(v);
  const body = typeof init.body === 'string' ? init.body : null;
  const method = init.method ?? 'GET';
  logged.push({
    method,
    target: url.pathname + url.search,
    accept: headers['accept'] ?? null,
    contentType: headers['content-type'] ?? null,
    authorization: headers['authorization'] ?? null,
    body,
  });
  const r = pickResp(method, url.pathname, body);
  inFlight++;
  try {
    if (!r || r.throw) throw new TypeError(r?.throw ?? 'fetch failed');
    if (r.hang) {
      await new Promise((_, rej) => {
        init.signal?.addEventListener('abort', () => rej(init.signal.reason));
      });
    }
    const status = r.status ?? 200;
    let text: string | null;
    if (r.pad !== undefined) text = `{"a":"${'x'.repeat(r.pad)}"}`;
    else if (r.text !== undefined) text = r.text;
    else if (r.json !== undefined) text = JSON.stringify(r.json);
    else text = status === 204 ? null : '';
    return new Response(status === 204 || status === 304 ? null : text, { status, headers: r.headers ?? {} });
  } finally {
    inFlight--;
  }
}) as typeof fetch;

const settle = async (): Promise<void> => {
  let last = -1;
  for (let i = 0; i < 400; i++) {
    await new Promise((r) => setTimeout(r, 15));
    if (inFlight === 0 && logged.length === last) return;
    last = logged.length;
  }
};

// ---- the electron stub ------------------------------------------------------------------------------------
const handlers = new Map<string, (e: unknown, arg?: unknown) => unknown>();
let pushes: { ch: string; payload: unknown }[] = [];
let keychain = true;
let userData = '';
(globalThis as any).__electronStub = {
  app: { getPath: () => userData },
  safeStorage: {
    isEncryptionAvailable: () => keychain,
    encryptString: (s: string) => Buffer.from(`enc:${s}`),
    decryptString: (b: Buffer) => {
      const t = b.toString();
      if (!t.startsWith('enc:')) throw new Error('cannot decrypt');
      return t.slice(4);
    },
  },
  ipcMain: { handle: (ch: string, fn: any) => handlers.set(ch, fn) },
  BrowserWindow: {
    getAllWindows: () => [{ isDestroyed: () => false, webContents: { send: (ch: string, payload: unknown) => pushes.push({ ch, payload }) } }],
  },
};

const tagged = (v: unknown): unknown => JSON.parse(JSON.stringify(v, (_k, x) => (x === undefined ? { $undefined: true } : x)));

// ---- the client, imported as it is ----------------------------------------------------------------------------
const client: any = await import(pathToFileURL(join(TT, 'client.ts')).href);
const protocol: any = await import(pathToFileURL(join(TT, 'protocol.ts')).href);
const zonedTimestamp = extractFn<(d: Date) => string>(join(TT, 'client.ts'), 'zonedTimestamp', { offsetTimestamp: client.offsetTimestamp }).fn;

const BASE = 'https://tt.example.com';
const out: Record<string, unknown> = { zone, source: 'desktop/src/timetracking/{client,service,settings}.ts' };

// =====================================================================================================================
if (kind === 'dates') {
  const instants = [
    0, 1, 86_399_999, 1_000_000_000_000, 951_782_400_000, 1_709_164_799_999, 1_711_846_799_000, 1_711_846_800_000,
    1_711_850_399_000, 1_711_850_400_000, 1_730_074_799_000, 1_730_074_800_000, 1_730_078_399_000, 1_730_078_400_000,
    1_718_454_896_789, 946_684_799_000, 2_147_483_648_000, 1_700_000_000_000, 1_704_067_199_999, 1_704_067_200_000,
    1_735_689_599_999, 1_719_792_000_000, 1_742_000_000_000, 1_750_000_000_000,
  ];
  out.helpers = instants.map((ms) => {
    const d = new Date(ms);
    const from = new Date(d);
    from.setHours(0, 0, 0, 0);
    const to = new Date(d);
    to.setHours(23, 59, 59, 0);
    return {
      ms,
      offsetTimestamp: client.offsetTimestamp(d),
      zonedTimestamp: zonedTimestamp(d),
      localDay: client.localDay(d),
      offsetMinutes: -d.getTimezoneOffset(),
      startOfDay: from.getTime(),
      endOfDay: to.getTime(),
    };
  });
  const strings = [
    '2017-01-08T17:00:00+01:00', '2017-01-08T17:00:00Z', '2017-01-08T17:00:00z', '2017-01-08t17:00:00Z', '2017-01-08T17:00:00.123+01:00',
    '2017-01-08T17:00:00.1Z', '2017-01-08T17:00:00.1234567Z', '2017-01-08T17:00:00', '2017-01-08T17:00', '2017-01-08', '2017-01', '2017',
    '2017-01-08 17:00:00', '2017-01-08T17:00:00+0100', '2017-01-08T17:00:00-03:30', '2017-01-08T17:00:00+05:30', '+002017-01-08T17:00:00Z',
    '2017-01-08T24:00:00Z', '2017-01-08T24:00:01Z', '2017-01-08T25:00:00Z', '2017-02-30T00:00:00Z', '2017-02-31T10:00:00Z', '2017-04-31T00:00:00Z',
    '2017-13-01', '2017-00-10', '2017-01-32', '2017-01-00', 'garbage', '', ' ', '2017-01-08T17:00:00 +01:00', '2017-01-08T17:00:00+01',
    '2017-01-08T17:60:00Z', '2017-01-08T17:00:60Z', '2024-03-31T02:30:00', '2024-03-31T03:30:00', '2024-10-27T02:30:00', '2024-10-27T01:30:00',
    '2017-01-08T17:00:00+24:00', '2017-01-08T17:00:00+23:59', '2017-01-08T17:00:00.Z', '2017-01-08T17:00:00,5Z', '-000001-01-01T00:00:00Z',
    '-000000-01-01T00:00:00Z', '2017-1-8', '2017-01-8T17:00:00Z', '0001-01-01T00:00:00Z', '9999-12-31T23:59:59Z', '2017-01-08T7:00:00Z',
  ];
  out.parse = strings.map((s) => ({ input: s, ms: Number.isFinite(Date.parse(s)) ? Date.parse(s) : null }));
}

// =====================================================================================================================
if (kind === 'requests') {
  const at = new RealDate(RealDate.UTC(2024, 2, 31, 11, 5, 9, 500)); // the DST day of Europe/Berlin
  setNow(at.getTime());
  const cases: unknown[] = [];
  const run = async (name: string, resp: Resp, call: () => Promise<unknown>): Promise<void> => {
    logged = [];
    let result: unknown;
    let error: unknown = null;
    script = new Proxy({}, { get: () => [resp] }) as any;
    try {
      result = await call();
    } catch (e: any) {
      error = { name: e?.name, kind: e?.kind, message: e?.message, status: e?.status };
    }
    cases.push({ name, request: logged, result: tagged(result), error });
  };
  const ok = (json: unknown): Resp => ({ json });
  await run('authorize', ok({ access_token: 'AT', refresh_token: 'RT', expires_in: 300 }), () => client.authorize(BASE, 'eve', 'pw "q" \\ é 😀'));
  await run('refresh', ok({ access_token: 'AT2', expires_in: 100 }), () => client.refresh(BASE, 'RT'));
  await run('getMyUser', ok({ id: 42, displayName: 'Eve' }), () => client.getMyUser(BASE, 'AT'));
  await run('getCurrentEntry', ok({ id: 7, account: { id: 42 }, beginningDate: '2024-03-31T08:00:00+02:00', allowedBookings: [{ bookingType: 'BREAK', bookingDirection: 'ENDING' }] }), () => client.getCurrentEntry(BASE, 'AT'));
  await run('getEntriesForDay', ok([]), () => client.getEntriesForDay(BASE, 'AT', new Date()));
  await run('beginEntry', ok({ id: 8 }), () => client.beginEntry(BASE, 'AT', 42, 'COMING', new Date()));
  await run('completeEntry', ok({ id: 8 }), () => client.completeEntry(BASE, 'AT', 8, 'BREAK', new Date()));
  await run('completeEntry fractional id', ok({ id: 8 }), () => client.completeEntry(BASE, 'AT', 8.5, 'LEAVING', new Date()));
  await run('base with path', ok({ id: 1 }), () => client.getMyUser(`${BASE}/tt`, 'AT'));
  await run('empty token', ok({ id: 1 }), () => client.getMyUser(BASE, ''));
  // F-06: token lifetimes
  const tokens: unknown[] = [];
  for (const v of [undefined, 0, 29, 30, 31, 59, 60, 300, 301, 1000, '300', null, -5, 1.5, 3600]) {
    logged = [];
    script = new Proxy({}, { get: () => [{ json: v === undefined ? { access_token: 'A' } : { access_token: 'A', expires_in: v } }] }) as any;
    const t = await client.authorize(BASE, 'u', 'p');
    tokens.push({ expiresIn: tagged(v), expiresAtMinusNow: t.expiresAt - fakeNow, refreshToken: t.refreshToken });
  }
  out.tokens = tokens;
  const tokenErrors: unknown[] = [];
  for (const body of [{}, { access_token: '' }, { access_token: 5 }, null, 'x', [], { access_token: 'A', refresh_token: 7 }]) {
    script = new Proxy({}, { get: () => [{ json: body }] }) as any;
    try {
      const t = await client.authorize(BASE, 'u', 'p');
      tokenErrors.push({ body, ok: { refreshToken: t.refreshToken } });
    } catch (e: any) {
      tokenErrors.push({ body, kind: e.kind, message: e.message });
    }
  }
  out.tokenBodies = tokenErrors;
  // F-07: entries and allowed bookings
  const entryBodies: unknown[] = [
    { id: 1 }, { id: '1' }, {}, null, [], 'str', 5, { id: 1, account: null }, { id: 1, account: { id: 'x' } }, { id: 1, account: 'acc' },
    { id: 1, account: [] }, { id: 1, account: { id: 9 } }, { id: 1.5, beginningDate: 'a', endingDate: 'b' },
    { id: 1, beginningDate: 'x' }, { id: 1, beginningDate: '', endingDate: 'y' }, { id: 1, beginningDate: 'x', endingDate: '' },
    { id: 1, firstBookingType: 'COMING', lastBookingType: 'LEAVING' }, { id: 1, firstBookingType: 5, lastBookingType: '' },
    { id: 1, allowedBookings: 'x' }, { id: 1, allowedBookings: {} }, { id: 1, allowedBookings: [] },
    { id: 1, allowedBookings: [null, 5, 'x', [], {}, { bookingType: '' }, { bookingType: 5 }, { bookingType: 'A' }, { bookingType: 'B', bookingDirection: 'ENDING' }, { bookingType: 'C', bookingDirection: 'ending' }, { bookingType: 'D', bookingDirection: 'WEIRD' }, { bookingType: 'E', bookingDirection: 'BEGINNING' }] },
    { id: 1, allowedBookings: [{ bookingType: 'COMING', bookingDirection: 'BEGINNING' }, { bookingType: 'COMING', bookingDirection: 'BEGINNING' }] },
    { id: 1e308 }, { id: -1 }, { id: 0 },
  ];
  out.entries = [];
  for (const body of entryBodies) {
    script = new Proxy({}, { get: () => [{ json: body }] }) as any;
    out.entries = [...(out.entries as unknown[]), { body: tagged(body), parsed: tagged(await client.getCurrentEntry(BASE, 'T')) }];
  }
  out.entryLists = [];
  for (const body of [[], [{ id: 1 }, { nope: 1 }, null, { id: 2, beginningDate: 'b' }], {}, null, 'x', [[]], 5]) {
    script = new Proxy({}, { get: () => [{ json: body }] }) as any;
    out.entryLists = [...(out.entryLists as unknown[]), { body, parsed: tagged(await client.getEntriesForDay(BASE, 'T', new Date())) }];
  }
  // my user
  out.users = [];
  for (const body of [{ id: 3, displayName: 'D', userName: 'U' }, { id: 3, userName: 'U' }, { id: 3 }, { id: 3, displayName: '', userName: 'U' }, { id: '3' }, {}, null, [], 'x']) {
    script = new Proxy({}, { get: () => [{ json: body }] }) as any;
    try {
      out.users = [...(out.users as unknown[]), { body, user: await client.getMyUser(BASE, 'T') }];
    } catch (e: any) {
      out.users = [...(out.users as unknown[]), { body, kind: e.kind, message: e.message }];
    }
  }
  // transport behaviour
  const transport: unknown[] = [];
  const t = async (name: string, resp: Resp): Promise<void> => {
    script = new Proxy({}, { get: () => [resp] }) as any;
    try {
      const r = await client.getCurrentEntry(BASE, 'T');
      transport.push({ name, ok: tagged(r) });
    } catch (e: any) {
      transport.push({ name, kind: e.kind, message: e.message, status: e.status ?? null });
    }
  };
  await t('401', { status: 401 });
  await t('403', { status: 403, json: { x: 1 } });
  await t('404', { status: 404 });
  await t('500', { status: 500, json: { error: 'boom' } });
  await t('302 without location', { status: 302 });
  await t('200 empty', { status: 200, text: '' });
  await t('200 whitespace', { status: 200, text: ' \n\t ' });
  await t('204', { status: 204 });
  await t('not json', { status: 200, text: 'hello' });
  await t('json null', { status: 200, text: 'null' });
  await t('declared too large', { status: 200, text: '{"id":1}', headers: { 'content-length': '2097153' } });
  await t('declared at the cap', { status: 200, text: '{"id":1}', headers: { 'content-length': '2097152' } });
  await t('body too large', { status: 200, pad: 2_097_152 });
  await t('body at the cap', { status: 200, text: ` ${'x'.repeat(0)}{"id":1}${' '.repeat(2_097_152 - 8 - 1)}` });
  await t('network', { throw: 'fetch failed' });
  out.transport = transport;
  out.requests = cases;
}

// ---- the service, in scenarios ------------------------------------------------------------------------------
interface Step {
  call: 'getSettings' | 'setSettings' | 'disconnect' | 'getStatus' | 'book';
  arg?: unknown;
  advanceMs?: number;
}
interface Scenario {
  name: string;
  now: number;
  settings?: { baseUrl: string; username: string; password?: string } | null;
  keychain?: boolean;
  routes: Record<string, Resp[]>;
  steps: Step[];
  boot?: boolean;
  timeoutMs?: number;
}

let counter = 0;
async function runScenario(sc: Scenario): Promise<unknown> {
  userData = mkdtempSync(join(tmpdir(), 'pa-shell-gen-'));
  keychain = sc.keychain !== false;
  setNow(sc.now);
  script = sc.routes;
  for (const k of Object.keys(used)) delete used[k];
  logged = [];
  pushes = [];
  handlers.clear();
  if (sc.settings) {
    writeFileSync(join(userData, 'timetracking.json'), JSON.stringify({ baseUrl: sc.settings.baseUrl, username: sc.settings.username }));
    if (sc.settings.password) writeFileSync(join(userData, 'timetracking-secrets.bin'), Buffer.from(`enc:${JSON.stringify({ password: sc.settings.password })}`));
  }
  const svc: any = await import(`${pathToFileURL(join(TT, 'service.ts')).href}?s=${counter++}`);
  svc.registerTimeTrackingIpc();
  const files = (): unknown => ({
    settings: existsSync(join(userData, 'timetracking.json')) ? readFileSync(join(userData, 'timetracking.json'), 'utf8') : null,
    password: existsSync(join(userData, 'timetracking-secrets.bin')) ? JSON.parse(readFileSync(join(userData, 'timetracking-secrets.bin')).toString().slice(4)).password : null,
  });
  const take = (): { requests: Logged[]; pushes: unknown[] } => {
    const r = { requests: logged, pushes: pushes.map((p) => p.payload) };
    logged = [];
    pushes = [];
    return r;
  };
  await settle();
  const boot = take();
  const steps: unknown[] = [];
  const names: Record<string, string> = {
    getSettings: 'pixelDesktop:ttGetSettings', setSettings: 'pixelDesktop:ttSetSettings', disconnect: 'pixelDesktop:ttDisconnect',
    getStatus: 'pixelDesktop:ttGetStatus', book: 'pixelDesktop:ttBook',
  };
  for (const s of sc.steps) {
    if (s.advanceMs) setNow(fakeNow + s.advanceMs);
    const h = handlers.get(names[s.call]);
    if (!h) throw new Error(`no handler for ${s.call}`);
    const result = await h({}, s.arg);
    await settle();
    steps.push({ call: s.call, arg: tagged(s.arg), advanceMs: s.advanceMs ?? 0, result: tagged(result), ...take(), files: files() });
  }
  svc.shutdownTimeTracking();
  const res = { name: sc.name, now: sc.now, settings: sc.settings ?? null, keychain, routes: sc.routes, boot, steps, timeoutMs: sc.timeoutMs ?? null };
  rmSync(userData, { recursive: true, force: true });
  return res;
}

const NOW = RealDate.UTC(2024, 2, 13, 12, 0, 0);
const CFG = { baseUrl: BASE, username: 'eve', password: 'secret' };
const tok = (n: number, extra: object = {}): Resp => ({ json: { access_token: `AT${n}`, refresh_token: `RT${n}`, expires_in: 300, ...extra } });
const me: Resp = { json: { id: 42, displayName: 'Eve' } };
const BREAK_END = { bookingType: 'BREAK', bookingDirection: 'ENDING' };
const LEAVE_END = { bookingType: 'LEAVING', bookingDirection: 'ENDING' };
const COME_BEG = { bookingType: 'COMING', bookingDirection: 'BEGINNING' };
const HOME_BEG = { bookingType: 'HOMEOFFICE', bookingDirection: 'BEGINNING' };
const running = (extra: object = {}): Resp => ({
  json: { id: 7, account: { id: 42 }, firstBookingType: 'COMING', beginningDate: '2024-03-13T07:00:00Z', allowedBookings: [BREAK_END, LEAVE_END], ...extra },
});
const closedBreak = (): Resp => ({
  json: { id: 7, account: { id: 42 }, firstBookingType: 'COMING', lastBookingType: 'BREAK', beginningDate: '2024-03-13T07:00:00Z', endingDate: '2024-03-13T10:00:00Z', allowedBookings: [COME_BEG] },
});
const day = (...entries: object[]): Resp => ({ json: entries });
const R = {
  auth: '/api/auth/authorize', me: '/api/users/my', cur: '/api/working_time/entries/current', day: '/api/working_time/entries',
};
const happy = (over: Record<string, Resp[]> = {}): Record<string, Resp[]> => ({
  [`POST ${R.auth}`]: [tok(1)],
  [`GET ${R.me}`]: [me],
  [`GET ${R.cur}`]: [running()],
  [`GET ${R.day}`]: [day({ id: 6, beginningDate: '2024-03-13T05:00:00Z', endingDate: '2024-03-13T06:30:00Z' })],
  ...over,
});

if (kind === 'scenarios') {
  const sc: Scenario[] = [];
  const add = (s: Scenario): void => void sc.push(s);
  add({ name: 'boot configured, then status cached, then refreshed', now: NOW, settings: CFG, routes: happy(), steps: [{ call: 'getStatus' }, { call: 'getStatus', advanceMs: 61_000 }] });
  add({ name: 'not configured', now: NOW, settings: null, routes: {}, steps: [{ call: 'getSettings' }, { call: 'getStatus' }, { call: 'book', arg: 'start' }] });
  add({ name: 'settings without a password', now: NOW, settings: { baseUrl: BASE, username: 'eve' }, routes: {}, steps: [{ call: 'getSettings' }, { call: 'getStatus' }] });
  add({ name: 'login rejected', now: NOW, settings: CFG, routes: happy({ [`POST ${R.auth}`]: [{ status: 401 }] }), steps: [{ call: 'getStatus' }, { call: 'getStatus' }] });
  add({ name: 'login 500', now: NOW, settings: CFG, routes: happy({ [`POST ${R.auth}`]: [{ status: 500 }] }), steps: [{ call: 'getStatus' }] });
  add({ name: 'login without an access token', now: NOW, settings: CFG, routes: happy({ [`POST ${R.auth}`]: [{ json: { refresh_token: 'x' } }] }), steps: [{ call: 'getStatus' }] });
  add({ name: 'user without an id', now: NOW, settings: CFG, routes: happy({ [`GET ${R.me}`]: [{ json: {} }] }), steps: [{ call: 'getStatus' }] });
  add({ name: 'refresh after expiry', now: NOW, settings: CFG, routes: happy({ [`POST ${R.auth}#refresh_token`]: [tok(2)] }), steps: [{ call: 'getStatus' }, { call: 'getStatus', advanceMs: 271_000 }] });
  add({ name: 'refresh fails then login', now: NOW, settings: CFG, routes: happy({ [`POST ${R.auth}#refresh_token`]: [{ status: 401 }], [`POST ${R.auth}#password`]: [tok(1), tok(3)] }), steps: [{ call: 'getStatus' }, { call: 'getStatus', advanceMs: 271_000 }] });
  add({ name: 'no refresh token falls back to login', now: NOW, settings: CFG, routes: happy({ [`POST ${R.auth}`]: [{ json: { access_token: 'A1', expires_in: 100 } }] }), steps: [{ call: 'getStatus' }, { call: 'getStatus', advanceMs: 71_000 }] });
  add({ name: '401 on a data call retries once', now: NOW, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [{ status: 401 }, running()], [`POST ${R.auth}`]: [tok(1), tok(2)] }), steps: [{ call: 'getStatus' }] });
  add({ name: '401 twice is an error', now: NOW, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [{ status: 401 }] }), steps: [{ call: 'getStatus' }] });
  add({ name: '403 on a data call', now: NOW, settings: CFG, routes: happy({ [`GET ${R.day}`]: [{ status: 403 }] }), steps: [{ call: 'getStatus' }] });
  add({ name: '500 on a data call keeps the last good status', now: NOW, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [running(), { status: 500 }] }), steps: [{ call: 'getStatus' }, { call: 'getStatus', advanceMs: 61_000 }, { call: 'getStatus' }] });
  add({ name: 'network failure', now: NOW, settings: CFG, routes: happy({ [`GET ${R.day}`]: [{ throw: 'fetch failed' }] }), steps: [{ call: 'getStatus' }] });
  add({ name: 'timeout', now: NOW, settings: CFG, timeoutMs: 10_000, routes: happy({ [`GET ${R.day}`]: [day({ id: 6, beginningDate: '2024-03-13T05:00:00Z', endingDate: '2024-03-13T06:30:00Z' }), { hang: true }] }), steps: [{ call: 'getStatus', advanceMs: 61_000 }] });
  add({ name: 'empty current and not-an-array day', now: NOW, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [{ status: 204 }], [`GET ${R.day}`]: [{ json: {} }] }), steps: [{ call: 'getStatus' }] });
  add({ name: 'non-JSON answer', now: NOW, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [{ text: '<html>' }] }), steps: [{ call: 'getStatus' }] });
  add({ name: 'answer too large (declared)', now: NOW, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [{ text: '{}', headers: { 'content-length': '2097153' } }] }), steps: [{ call: 'getStatus' }] });
  add({ name: 'answer too large (read)', now: NOW, settings: CFG, routes: happy({ [`GET ${R.day}`]: [{ pad: 2_097_200 }] }), steps: [{ call: 'getStatus' }] });
  add({ name: 'closed break entry', now: NOW, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [closedBreak()] }), steps: [{ call: 'getStatus' }] });
  add({
    name: 'book start',
    now: NOW,
    settings: CFG,
    routes: happy({ [`GET ${R.cur}`]: [closedBreak(), closedBreak(), closedBreak(), running()], [`POST /api/working_time/entries/my`]: [{ json: { id: 9 } }] }),
    steps: [{ call: 'book', arg: 'start' }],
  });
  add({
    name: 'book start offers only home office',
    now: NOW,
    settings: CFG,
    routes: happy({ [`GET ${R.cur}`]: [{ json: { id: 7, beginningDate: '2024-03-13T07:00:00Z', endingDate: '2024-03-13T08:00:00Z', allowedBookings: [HOME_BEG] } }], [`POST /api/working_time/entries/my`]: [{ status: 204 }] }),
    steps: [{ call: 'book', arg: 'start' }],
  });
  add({ name: 'book pause', now: NOW, settings: CFG, routes: happy({ [`PUT /api/working_time/entries/complete/7/my`]: [{ json: { id: 7 } }] }), steps: [{ call: 'book', arg: 'pause' }] });
  add({ name: 'book end', now: NOW, settings: CFG, routes: happy({ [`PUT /api/working_time/entries/complete/7/my`]: [{ status: 204 }] }), steps: [{ call: 'book', arg: 'end' }] });
  add({ name: 'book not allowed', now: NOW, settings: CFG, routes: happy(), steps: [{ call: 'book', arg: 'start' }] });
  add({
    name: 'book with no open entry',
    now: NOW,
    settings: CFG,
    routes: happy({ [`GET ${R.cur}`]: [{ json: { id: 7, beginningDate: '2024-03-13T07:00:00Z', endingDate: '2024-03-13T08:00:00Z', allowedBookings: [BREAK_END] } }] }),
    steps: [{ call: 'book', arg: 'pause' }],
  });
  add({ name: 'book unknown action', now: NOW, settings: CFG, routes: happy(), steps: [{ call: 'book', arg: 'rest' }, { call: 'book', arg: 5 }, { call: 'book' }] });
  add({ name: 'book fails on the post', now: NOW, settings: CFG, routes: happy({ [`PUT /api/working_time/entries/complete/7/my`]: [{ status: 500 }] }), steps: [{ call: 'book', arg: 'pause' }] });
  add({ name: 'book forbidden on the put', now: NOW, settings: CFG, routes: happy({ [`PUT /api/working_time/entries/complete/7/my`]: [{ status: 403 }] }), steps: [{ call: 'book', arg: 'pause' }] });
  add({ name: 'book with the pre-read failing', now: NOW, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [{ status: 500 }] }), steps: [{ call: 'book', arg: 'pause' }] });
  add({
    name: 'book retries a 401 on the put with a fresh login',
    now: NOW,
    settings: CFG,
    routes: happy({ [`PUT /api/working_time/entries/complete/7/my`]: [{ status: 401 }, { json: { id: 7 } }], [`POST ${R.auth}`]: [tok(1), tok(2)] }),
    steps: [{ call: 'book', arg: 'pause' }],
  });
  add({
    name: 'set settings ok',
    now: NOW,
    settings: null,
    routes: happy(),
    steps: [
      { call: 'getSettings' },
      { call: 'setSettings', arg: { baseUrl: ' HTTPS://TT.Example.com:443/api/ ', username: '  eve  ', password: 'pw1' } },
      { call: 'getSettings' },
      { call: 'setSettings', arg: { username: 'eve2' } },
    ],
  });
  add({ name: 'set settings validation order', now: NOW, settings: null, routes: happy(), steps: [
    { call: 'setSettings', arg: {} }, { call: 'setSettings', arg: { baseUrl: BASE } }, { call: 'setSettings', arg: { baseUrl: BASE, username: 'eve' } },
    { call: 'setSettings', arg: { baseUrl: BASE, username: 'eve', password: '' } }, { call: 'setSettings', arg: 'junk' }, { call: 'setSettings', arg: null },
    { call: 'setSettings', arg: { baseUrl: 'ftp://x', username: 'eve', password: 'p' } }, { call: 'setSettings', arg: { baseUrl: 5, username: 'eve', password: 'p' } },
  ] });
  add({ name: 'set settings without a keychain', now: NOW, settings: null, keychain: false, routes: happy(), steps: [{ call: 'getSettings' }, { call: 'setSettings', arg: { baseUrl: BASE, username: 'eve', password: 'p' } }] });
  add({ name: 'set settings login rejected keeps the old password', now: NOW, settings: CFG, routes: happy({ [`POST ${R.auth}`]: [{ status: 401 }] }), steps: [{ call: 'setSettings', arg: { baseUrl: 'https://other.example.com', username: 'bob', password: 'new' } }] });
  add({ name: 'set settings unreachable', now: NOW, settings: CFG, routes: happy({ [`POST ${R.auth}`]: [{ throw: 'fetch failed' }] }), steps: [{ call: 'setSettings', arg: { username: 'bob' } }] });
  add({ name: 'set settings 403', now: NOW, settings: CFG, routes: happy({ [`GET ${R.me}`]: [{ status: 403 }] }), steps: [{ call: 'setSettings', arg: { username: 'bob' } }] });
  add({ name: 'set settings keeps the stored password', now: NOW, settings: CFG, routes: happy(), steps: [{ call: 'setSettings', arg: { username: 'frank' } }] });
  add({ name: 'disconnect', now: NOW, settings: CFG, routes: happy(), steps: [{ call: 'getStatus' }, { call: 'disconnect' }, { call: 'getStatus' }, { call: 'getSettings' }] });
  out.scenarios = [];
  for (const s of sc) (out.scenarios as unknown[]).push(await runScenario(s));
}

if (kind === 'snapshots') {
  // F-08: refreshStatus's derivation, from the real service, for `now` and entries on this zone's own dates.
  const cases: Scenario[] = [];
  const mk = (name: string, now: number, current: Resp, today: Resp): void => {
    cases.push({ name, now, settings: CFG, routes: happy({ [`GET ${R.cur}`]: [current], [`GET ${R.day}`]: [today] }), steps: [{ call: 'getStatus' }] });
  };
  const U = (y: number, mo: number, d: number, h = 0, mi = 0, s = 0): string => new RealDate(RealDate.UTC(y, mo - 1, d, h, mi, s)).toISOString();
  const nowA = RealDate.UTC(2024, 2, 13, 12, 0, 0);
  mk('no entries', nowA, { status: 204 }, day());
  mk('running entry from yesterday', nowA, running({ beginningDate: U(2024, 3, 12, 6, 0) }), day());
  mk('running entry today with a closed one', nowA, running({ beginningDate: U(2024, 3, 13, 9, 30) }), day({ id: 1, beginningDate: U(2024, 3, 13, 7, 0), endingDate: U(2024, 3, 13, 8, 15) }));
  mk('closed entries spanning midnight', nowA, closedBreak(), day({ id: 1, beginningDate: U(2024, 3, 12, 20, 0), endingDate: U(2024, 3, 13, 3, 0) }, { id: 2, beginningDate: U(2024, 3, 13, 22, 0), endingDate: U(2024, 3, 14, 4, 0) }));
  mk('current not running but the day list has a running entry', nowA, closedBreak(), day({ id: 3, firstBookingType: 'HOMEOFFICE', beginningDate: U(2024, 3, 13, 8, 0) }));
  mk('malformed dates', nowA, running({ beginningDate: 'soon' }), day({ id: 1, beginningDate: 'x', endingDate: 'y' }, { id: 2, beginningDate: U(2024, 3, 13, 1, 0), endingDate: 'nope' }, { id: 4, beginningDate: '2024-02-30T00:00:00Z', endingDate: '2024-03-13T01:00:00Z' }));
  mk('negative interval counts as zero', nowA, closedBreak(), day({ id: 1, beginningDate: U(2024, 3, 13, 10, 0), endingDate: U(2024, 3, 13, 9, 0) }));
  mk('unmapped opening booking while running', nowA, running({ firstBookingType: 'CUSTOM_TYPE_1' }), day());
  mk('home office', nowA, running({ firstBookingType: 'HOMEOFFICE' }), day());
  mk('business trip', nowA, running({ firstBookingType: 'BUSINESS_TRIP' }), day());
  mk('closed with leaving', nowA, { json: { id: 7, firstBookingType: 'COMING', lastBookingType: 'LEAVING', beginningDate: U(2024, 3, 13, 7, 0), endingDate: U(2024, 3, 13, 15, 0), allowedBookings: [COME_BEG] } }, day({ id: 7, beginningDate: U(2024, 3, 13, 7, 0), endingDate: U(2024, 3, 13, 15, 0) }));
  mk('entry without a closing time at all', nowA, { json: { id: 7, allowedBookings: [] } }, day());
  mk('entry covering the whole day', nowA, closedBreak(), day({ id: 1, beginningDate: U(2024, 3, 12, 0, 0), endingDate: U(2024, 3, 15, 0, 0) }));
  mk('allowed: only ending breaks', nowA, running({ allowedBookings: [BREAK_END] }), day());
  mk('allowed: start and end', nowA, running({ allowedBookings: [COME_BEG, LEAVE_END, { bookingType: 'X', bookingDirection: 'WEIRD' }] }), day());
  // DST change days of Europe/Berlin (the same instants mean nothing in other zones, which is the point:
  // every zone is checked against the same absolute entries).
  const spring = RealDate.UTC(2024, 2, 31, 10, 0, 0);
  mk('spring-forward day (23 wall hours)', spring, running({ beginningDate: U(2024, 3, 30, 20, 0) }), day({ id: 1, beginningDate: U(2024, 3, 30, 22, 30), endingDate: U(2024, 3, 31, 9, 0) }));
  const fall = RealDate.UTC(2024, 9, 27, 10, 0, 0);
  mk('fall-back day (25 wall hours)', fall, running({ beginningDate: U(2024, 10, 26, 20, 0) }), day({ id: 1, beginningDate: U(2024, 10, 26, 21, 0), endingDate: U(2024, 10, 27, 9, 0) }));
  mk('instant just after midnight', RealDate.UTC(2024, 2, 13, 0, 0, 1), running({ beginningDate: U(2024, 3, 12, 23, 0) }), day());
  mk('now exactly at a zone midnight boundary of UTC', RealDate.UTC(2024, 2, 14, 0, 0, 0), running({ beginningDate: U(2024, 3, 13, 23, 0) }), day({ id: 1, beginningDate: U(2024, 3, 13, 22, 0), endingDate: U(2024, 3, 13, 22, 59) }));
  // a local-time string (no offset) is read in the zone
  mk('dates without an offset are local time', nowA, running({ beginningDate: '2024-03-13T07:00:00' }), day({ id: 1, beginningDate: '2024-03-13T05:00:00', endingDate: '2024-03-13T06:30:00' }));
  out.scenarios = [];
  for (const s of cases) (out.scenarios as unknown[]).push(await runScenario(s));
}

void protocol;
clearInterval(keepAlive);
process.stdout.write(JSON.stringify(out));
