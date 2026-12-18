// Sliding sessions: a session that is USED does not expire, one that is not still does, and the
// browser's cookie never ends a session the server still honours. See SESSION_TTL_MS in
// appStore.ts for why: an absolute seven days signed every daily user out once a week.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import type { AddressInfo } from 'node:net';
import type { Server } from 'node:http';

const DAY = 24 * 60 * 60 * 1000;

let appStore: typeof import('./appStore.js').appStore;
let SESSION_TTL_MS: number;
let userIdFromBearer: typeof import('./auth.js').userIdFromBearer;
let server: Server;
let baseUrl: string;
const USER = 'slider';

before(async () => {
  // Dynamic imports: db.ts must not open before test-data-dir.mjs has pointed it at a scratch dir.
  ({ appStore, SESSION_TTL_MS } = await import('./appStore.js'));
  const { userStore } = await import('./userStore.js');
  const auth = await import('./auth.js');
  userIdFromBearer = auth.userIdFromBearer;
  userStore.createUser(USER, 'correct horse battery');

  const express = (await import('express')).default;
  const app = express();
  auth.registerAuth(app, 'admin-token-for-tests');
  app.get('/', (_req, res) => void res.type('html').send('<p>world</p>'));
  app.get('/data', (_req, res) => void res.json({ ok: true }));
  await new Promise<void>((resolve, reject) => {
    server = app.listen(0, '127.0.0.1', (err?: Error) => (err ? reject(err) : resolve()));
  });
  baseUrl = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});

after(() => server?.close());

const sql = () => (appStore as unknown as { db: import('node:sqlite').DatabaseSync }).db;
const expiresOf = (sid: string) =>
  (sql().prepare('SELECT expires FROM sessions WHERE sid = ?').get(sid) as { expires: number } | undefined)?.expires;
const setExpires = (sid: string, at: number) => sql().prepare('UPDATE sessions SET expires = ? WHERE sid = ?').run(at, sid);

test('a fresh session is not rewritten on use (no write per request)', () => {
  const sid = appStore.createSession(USER);
  const before = expiresOf(sid)!;
  setExpires(sid, before - 1000); // a marker a rewrite would overwrite
  assert.equal(appStore.getSession(sid)?.userId, USER);
  assert.equal(expiresOf(sid), before - 1000, 'still more than half its life left: untouched');
});

test('a session used past its half-life is pushed out to a full TTL again', () => {
  const sid = appStore.createSession(USER);
  setExpires(sid, Date.now() + 1 * DAY); // six days after sign-in
  const t0 = Date.now();
  assert.equal(appStore.getSession(sid)?.userId, USER);
  const renewed = expiresOf(sid)!;
  assert.ok(renewed >= t0 + SESSION_TTL_MS && renewed <= Date.now() + SESSION_TTL_MS, 'renewed to now + TTL');
});

test('less than half its life left renews, more than half does not (the threshold is TTL/2)', () => {
  const a = appStore.createSession(USER);
  const b = appStore.createSession(USER);
  const atA = Date.now() + SESSION_TTL_MS / 2 - 60_000;
  const atB = Date.now() + SESSION_TTL_MS / 2 + 60_000;
  setExpires(a, atA);
  setExpires(b, atB);
  appStore.getSession(a);
  appStore.getSession(b);
  assert.ok(expiresOf(a)! > atA, 'less than half left: renewed');
  assert.equal(expiresOf(b), atB, 'more than half left: untouched');
});

test('an unused session still expires, and is deleted rather than renewed', () => {
  const sid = appStore.createSession(USER);
  setExpires(sid, Date.now() - 1);
  assert.equal(appStore.getSession(sid), undefined);
  assert.equal(expiresOf(sid), undefined, 'lazy-deleted: an expired session cannot be revived by use');
});

test('the desktop bearer slides through the same store', () => {
  const sid = appStore.createSession(USER);
  setExpires(sid, Date.now() + DAY);
  assert.equal(userIdFromBearer(`Bearer ${sid}`), USER);
  assert.ok(expiresOf(sid)! > Date.now() + SESSION_TTL_MS - 60_000);
});

function sessionSetCookie(res: Response): string | undefined {
  return (res.headers.getSetCookie?.() ?? []).find((c) => c.startsWith('pixel_stream_sid='));
}

test('a signed-in page load re-sends the cookie with the long browser lifetime', async () => {
  const sid = appStore.createSession(USER);
  const res = await fetch(`${baseUrl}/`, { headers: { cookie: `pixel_stream_sid=${sid}`, accept: 'text/html' } });
  assert.equal(res.status, 200);
  assert.equal(await res.text(), '<p>world</p>');
  const c = sessionSetCookie(res);
  assert.ok(c, 'cookie re-sent');
  assert.ok(c.startsWith(`pixel_stream_sid=${sid};`), 'the SAME session, not a new one');
  const maxAge = Number(/Max-Age=(\d+)/.exec(c)?.[1]);
  assert.ok(maxAge * 1000 > SESSION_TTL_MS, 'the browser keeps it longer than the row lives: the row decides');
  assert.match(c, /HttpOnly/);
  assert.match(c, /SameSite=Lax/);
});

test('no refresh for a programmatic fetch, and none for a dead session', async () => {
  const sid = appStore.createSession(USER);
  const api = await fetch(`${baseUrl}/data`, { headers: { cookie: `pixel_stream_sid=${sid}`, accept: 'application/json' } });
  assert.equal(api.status, 200);
  assert.equal(sessionSetCookie(api), undefined, 'no Set-Cookie on data responses');

  const dead = appStore.createSession(USER);
  appStore.deleteSession(dead);
  const nav = await fetch(`${baseUrl}/`, { headers: { cookie: `pixel_stream_sid=${dead}`, accept: 'text/html' } });
  assert.equal(sessionSetCookie(nav), undefined, 'a revoked sid is never handed back');
  assert.notEqual(await nav.text(), '<p>world</p>', 'the login page instead');
});
