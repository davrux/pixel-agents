/**
 * pa-matrix-session's golden fixtures, from the TypeScript original (see gen.sh).
 */
import { createServer } from 'node:http';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { NATIVE, REPO, log, writeJson } from '../../tools/lib/env.mts';
import { extractFn, extractMethod } from '../../tools/lib/extract.mts';

const OUT = join(NATIVE, 'crates', 'pa-matrix-session', 'tests', 'fixtures');
const MX = join(REPO, 'client/src/matrix');
const load = async (f: string): Promise<any> => import(pathToFileURL(join(MX, f)).href);

// A localStorage for storage.ts (it reads nsgen from it).
const store = new Map<string, string>();
(globalThis as any).localStorage = {
  getItem: (k: string) => (store.has(k) ? store.get(k)! : null),
  setItem: (k: string, v: string) => void store.set(k, String(v)),
  removeItem: (k: string) => void store.delete(k),
  key: (i: number) => [...store.keys()][i] ?? null,
  get length() { return store.size; },
};

const session = await load('session.ts');
const types = await load('types.ts');
const storage = await load('storage.ts');

/* ---- homeserver url ----------------------------------------------------------------------------- */
{
  const inputs = [
    '', '   ', 'matrix.org', 'https://matrix.org', ' https://matrix.org/ ', 'HTTPS://Matrix.ORG:443/', 'https://example.org:8448',
    'https://example.org:8448/', 'https://example.org/sub/path/', 'https://example.org/sub//', 'https://example.org/a/../b',
    'https://example.org/?q=1#f', 'https://example.org?x', 'https://example.org#x', 'http://example.org', 'http://localhost',
    'http://localhost:8008', 'HTTP://LOCALHOST:8008/', 'http://127.0.0.1:8008', 'http://127.0.0.1', 'http://[::1]:8008',
    'http://[::1]', 'http://[::2]', 'http://127.0.0.2', 'http://localhost.evil.example', 'ftp://example.org', 'ws://example.org',
    'javascript:alert(1)', 'matrix.org:8448', 'localhost:8008', '127.0.0.1:8008', '[::1]:8008', 'https://', '://x', 'https:///x',
    'https://exa mple.org', 'https://bücher.example', 'https://BÜCHER.example:8443/x', 'https://user:pw@example.org',
    'https://example.org:80', 'http://example.org:80', 'http://localhost:80', 'https://example.org:443/x/', 'https://1.2.3.4',
    'https://[2001:db8::1]:8448', 'https://example.org/%7Euser/', 'https://example.org/é/', 'https://example.org/a b',
    'example.org/path', 'Example.Org', '\thttps://example.org\n', 'https://example.org\\x', 'http://localhost\\x', 'https:example.org',
    'file:///etc/passwd', 'data:text/plain,x', 'https://a.b.c.d.e.f.example.org', 'https://example.org.', 'https://EXAMPLE.org./',
    'localhost', 'http://LocalHost:1', 'http://[::1]:1/x/',
  ];
  const rows = inputs.map((input) => ({ input, output: session.normaliseHomeserverUrl(input) }));
  writeJson(join(OUT, 'homeserver_url.json'), { source: 'client/src/matrix/session.ts normaliseHomeserverUrl', rows });
  log('homeserver_url', rows.length);
}

/* ---- describeError -------------------------------------------------------------------------------- */
{
  const SdkMatrixError = (await import(pathToFileURL(join(MX, 'sdk.ts')).href)).SdkMatrixError;
  const ConnectionError = (await import(pathToFileURL(join(MX, 'sdk.ts')).href)).ConnectionError;
  type Row = { make: Record<string, unknown>; host: string; output?: string };
  const rows: Row[] = [];
  const add = (make: Record<string, unknown>, mk: () => unknown, host = 'hs.example') => {
    rows.push({ make, host, output: session.describeError(mk(), host) });
  };
  for (const [status, errcode, message, softLogout] of [
    [0, 'M_NETWORK', 'Failed to fetch', false], [0, '', 'That message is no longer loaded.', false], [0, '', 'Cancelled.', false],
    [0, 'M_ABORTED', 'Aborted.', false], [0, 'M_BAD_INPUT', 'bad', false], [0, '', '', false], [0, 'M_FORBIDDEN', 'x', false],
    [403, 'M_FORBIDDEN', 'You are not allowed', false], [403, 'M_FORBIDDEN', '', false], [401, 'M_FORBIDDEN', 'Invalid password', false],
    [429, 'M_LIMIT_EXCEEDED', 'Too many requests', false], [429, 'M_LIMIT_EXCEEDED', '', false],
    [401, 'M_UNKNOWN_TOKEN', 'Unknown token', false], [401, 'M_UNKNOWN_TOKEN', 'Soft', true], [401, '', 'Anything', true],
    [500, '', 'Internal Server Error', false], [500, '', '', false], [404, 'M_NOT_FOUND', 'Room not found', false],
    [400, 'M_BAD_JSON', 'Bad JSON', false], [502, '', 'Bad Gateway', false], [400, 'M_USER_IN_USE', 'User ID already taken', false],
    [403, 'M_FORBIDDEN', 'Wrong', true],
  ] as const) {
    add({ kind: 'matrix', status, errcode, message, softLogout }, () => new types.MatrixError(status, errcode, message, { softLogout }));
  }
  add({ kind: 'plainError', message: 'boom' }, () => new Error('boom'));
  add({ kind: 'plainError', message: '' }, () => new Error(''));
  add({ kind: 'notAnError' }, () => 'a string');
  add({ kind: 'abort' }, () => new DOMException('x', 'AbortError'));
  add({ kind: 'connection', message: 'ECONNREFUSED' }, () => new ConnectionError('ECONNREFUSED'));
  add(
    { kind: 'sdk', httpStatus: 403, errcode: 'M_FORBIDDEN', data: { error: 'No way' } },
    () => new SdkMatrixError({ errcode: 'M_FORBIDDEN', error: 'No way' }, 403),
  );
  add(
    { kind: 'sdk', httpStatus: 401, errcode: 'M_UNKNOWN_TOKEN', data: { soft_logout: true, error: 'x' } },
    () => new SdkMatrixError({ errcode: 'M_UNKNOWN_TOKEN', error: 'x', soft_logout: true }, 401),
  );
  add(
    { kind: 'sdk', httpStatus: 429, errcode: 'M_LIMIT_EXCEEDED', data: { retry_after_ms: 1000, error: 'slow' } },
    () => new SdkMatrixError({ errcode: 'M_LIMIT_EXCEEDED', error: 'slow', retry_after_ms: 1000 }, 429),
  );
  add({ kind: 'sdk', httpStatus: 500, errcode: 'M_UNKNOWN', data: { error: 'oops' } }, () => new SdkMatrixError({ errcode: 'M_UNKNOWN', error: 'oops' }, 500));
  add({ kind: 'sdk', httpStatus: 500, errcode: 'M_UNKNOWN', data: {} }, () => new SdkMatrixError({ errcode: 'M_UNKNOWN' }, 500));
  add({ kind: 'sdk', httpStatus: null, errcode: 'M_UNKNOWN', data: { error: 'no status' } }, () => new SdkMatrixError({ errcode: 'M_UNKNOWN', error: 'no status' }, undefined));
  add({ kind: 'matrix', status: 0, errcode: 'M_NETWORK', message: 'x', softLogout: false }, () => new types.MatrixError(0, 'M_NETWORK', 'x'), 'matrix.example.org:8448');
  writeJson(join(OUT, 'describe_error.json'), { source: 'client/src/matrix/session.ts describeError, types.ts MatrixError.from', rows });
  log('describe_error', rows.length);
}

/* ---- small helpers -------------------------------------------------------------------------------- */
{
  const ENC = join(MX, 'EncryptionUI.ts');
  const hostFromInput = extractMethod<(s: string) => string>(join(MX, 'MatrixUI.ts'), 'hostFromInput').fn;
  const hostFromMxid = extractFn<(s: string) => string>(ENC, 'hostFromMxid').fn;
  const formatKb = extractFn<(n: number) => string>(ENC, 'formatKb').fn;
  const fmtFingerprint = extractFn<(s: string) => string>(ENC, 'fmtFingerprint').fn;
  const localpartOf = extractFn<(s: string) => string>(ENC, 'localpartOf').fn;
  const FakeDate = class { toISOString() { return '2026-11-27T12:00:00.000Z'; } };
  const buildExportFilename = extractFn<(s: string) => string>(ENC, 'buildExportFilename', { localpartOf, Date: FakeDate }).fn;
  const describeImportResult = extractFn<(r: unknown) => string>(ENC, 'describeImportResult').fn;

  const inputs = ['matrix.org', ' matrix.org ', 'https://matrix.org', 'HTTPS://Matrix.Org/x', 'http://localhost:8008', 'localhost:8008', '', '   ', 'example.org:8448/path?x#y',
    'ftp://h', '[::1]:8008', 'https://exa mple', 'a b', '://', 'https://', 'matrix.org:abc', 'bücher.example'];
  const mxids = ['@alice:example.org', '@a:b:c', 'alice', '', '@alice', ':x', '@:'];
  const names = ['@alice:example.org', '@Alice.B-C_d:x', '@a/b:x', '@ünal:x', '@:x', '', 'bob', '@!!!:x', '@A+B=C:x'];
  writeJson(join(OUT, 'helpers.json'), {
    hostFromInput: inputs.map((input) => ({ input, output: hostFromInput(input) })),
    hostFromMxid: mxids.map((input) => ({ input, output: hostFromMxid(input) })),
    formatKb: [0, 1, 1023, 1024, 1025, 1536, 1048576, 33554432, 123456, 0.5, 100].map((input) => ({ input, output: formatKb(input) })),
    fmtFingerprint: ['', 'abcd', 'abcde', 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefghijklmnopqrstuvw', 'abc'].map((input) => ({ input, output: fmtFingerprint(input) })),
    buildExportFilename: names.map((input) => ({ input, output: buildExportFilename(input), date: '2026-11-27' })),
    describeImportResult: [
      { imported: 0, total: 0, failures: 0, counted: false }, { imported: 3, total: 3, failures: 0, counted: true },
      { imported: 2, total: 5, failures: 3, counted: true }, { imported: 0, total: 0, failures: 0, counted: true },
      { imported: 1, total: 2, failures: 1, counted: true },
    ].map((input) => ({ input, output: describeImportResult(input) })),
  });
  log('helpers');
}

/* ---- namespace ---------------------------------------------------------------------------------------- */
{
  const cases: Array<{ pa: string; origin: string; mx: string; nsgen: string | null }> = [];
  for (const pa of ['', 'alice', 'a|b', 'Ünal', '100%', '_', 'a b/c']) {
    for (const nsgen of [null, '0', '3', '3x', '-1', 'abc', '12', '']) {
      cases.push({ pa, origin: 'https://example.org', mx: '@alice:example.org', nsgen });
    }
  }
  cases.push({ pa: 'p', origin: 'http://localhost:8008', mx: '@a|b:localhost:8008', nsgen: '1' });
  cases.push({ pa: 'p', origin: 'https://bücher.example', mx: '@ü:bücher.example', nsgen: null });
  const rows = cases.map((c) => {
    store.clear();
    if (c.nsgen !== null) store.set(`pa-mx-nsgen:${c.pa || '_'}`, c.nsgen);
    const ns = storage.cryptoNamespace(c.pa, c.origin, c.mx);
    return { ...c, ns, prefix: storage.cryptoDbPrefix(ns), names: storage.cryptoDbNames(ns) };
  });
  store.clear();
  writeJson(join(OUT, 'namespace.json'), { source: 'client/src/matrix/storage.ts', rows });
  log('namespace', rows.length);
}

/* ---- notifier ------------------------------------------------------------------------------------------ */
{
  const { MatrixNotifier } = await load('notify.ts');
  type Cand = Record<string, unknown>;
  const cand = (o: Cand): Cand => ({ eventId: 'e', roomId: '!r:x', roomName: 'Room', isDm: false, senderName: 'Alice', pushNotify: true, isHighlight: false, preview: 'hello', kind: 'message', ...o });
  const scenarios: Array<{ name: string; ops: Array<Record<string, unknown>> }> = [];
  const sc = (name: string, ops: Array<Record<string, unknown>>) => scenarios.push({ name, ops });
  const prefsOn = { op: 'prefs', enabled: true, showBody: false };
  const attIdle = { op: 'attention', panelOpen: false, appFocused: false, openRoomId: null };
  const base = [prefsOn, attIdle];
  sc('single message, no body', [...base, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'tick' }]);
  sc('single message, body on, room', [{ op: 'prefs', enabled: true, showBody: true }, attIdle, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'tick' }]);
  sc('single message, body on, dm', [{ op: 'prefs', enabled: true, showBody: true }, attIdle, { op: 'consider', c: cand({ eventId: '1', isDm: true }) }, { op: 'tick' }]);
  sc('blank preview falls back', [{ op: 'prefs', enabled: true, showBody: true }, attIdle, { op: 'consider', c: cand({ eventId: '1', preview: '   ' }) }, { op: 'tick' }]);
  sc('highlight', [...base, { op: 'consider', c: cand({ eventId: '1', isHighlight: true }) }, { op: 'tick' }]);
  sc('highlight dm', [...base, { op: 'consider', c: cand({ eventId: '1', isHighlight: true, isDm: true }) }, { op: 'tick' }]);
  sc('picture', [...base, { op: 'consider', c: cand({ eventId: '1', kind: 'picture' }) }, { op: 'tick' }]);
  sc('picture dm', [...base, { op: 'consider', c: cand({ eventId: '1', kind: 'picture', isDm: true }) }, { op: 'tick' }]);
  sc('file', [...base, { op: 'consider', c: cand({ eventId: '1', kind: 'file' }) }, { op: 'tick' }]);
  sc('file dm', [...base, { op: 'consider', c: cand({ eventId: '1', kind: 'file', isDm: true }) }, { op: 'tick' }]);
  sc('dm plain', [...base, { op: 'consider', c: cand({ eventId: '1', isDm: true }) }, { op: 'tick' }]);
  sc('several one sender', [...base, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'consider', c: cand({ eventId: '2' }) }, { op: 'consider', c: cand({ eventId: '3' }) }, { op: 'tick' }]);
  sc('several two senders', [...base, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'consider', c: cand({ eventId: '2', senderName: 'Bob' }) }, { op: 'tick' }]);
  sc('several in dm', [...base, { op: 'consider', c: cand({ eventId: '1', isDm: true }) }, { op: 'consider', c: cand({ eventId: '2', isDm: true }) }, { op: 'tick' }]);
  sc('several with mention', [...base, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'consider', c: cand({ eventId: '2', isHighlight: true }) }, { op: 'tick' }]);
  sc('dm taken from first message', [...base, { op: 'consider', c: cand({ eventId: '1', isDm: true }) }, { op: 'consider', c: cand({ eventId: '2', isDm: false, roomName: 'Renamed', senderName: 'Zed' }) }, { op: 'tick' }]);
  sc('two rooms insertion order', [...base, { op: 'consider', c: cand({ eventId: '1', roomId: '!a:x', roomName: 'A' }) }, { op: 'consider', c: cand({ eventId: '2', roomId: '!b:x', roomName: 'B' }) }, { op: 'consider', c: cand({ eventId: '3', roomId: '!a:x', roomName: 'A' }) }, { op: 'tick' }]);
  sc('dedupe', [...base, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'tick' }, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'tick' }]);
  sc('seen before enabled check', [{ op: 'prefs', enabled: false, showBody: false }, attIdle, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'prefs', enabled: true, showBody: false }, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'tick' }]);
  sc('push rules say no', [...base, { op: 'consider', c: cand({ eventId: '1', pushNotify: false }) }, { op: 'tick' }]);
  sc('engaged same room', [prefsOn, { op: 'attention', panelOpen: true, appFocused: true, openRoomId: '!r:x' }, { op: 'consider', c: cand({ eventId: '1', isHighlight: true }) }, { op: 'tick' }]);
  sc('engaged other room plain', [prefsOn, { op: 'attention', panelOpen: true, appFocused: true, openRoomId: '!other:x' }, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'tick' }]);
  sc('engaged other room highlight', [prefsOn, { op: 'attention', panelOpen: true, appFocused: true, openRoomId: '!other:x' }, { op: 'consider', c: cand({ eventId: '1', isHighlight: true }) }, { op: 'tick' }]);
  sc('engaged other room dm', [prefsOn, { op: 'attention', panelOpen: true, appFocused: true, openRoomId: null }, { op: 'consider', c: cand({ eventId: '1', isDm: true }) }, { op: 'tick' }]);
  sc('open but unfocused', [prefsOn, { op: 'attention', panelOpen: true, appFocused: false, openRoomId: '!r:x' }, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'tick' }]);
  sc('showBody read at flush time', [{ op: 'prefs', enabled: true, showBody: false }, attIdle, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'prefs', enabled: true, showBody: true }, { op: 'tick' }]);
  sc('sanitising', [{ op: 'prefs', enabled: true, showBody: true }, attIdle, { op: 'consider', c: cand({ eventId: '1', roomName: '<b>Room</b>‮​X', senderName: 'A\u0000l\u007fice <i>', preview: 'x\n\n\ty⁦z   '.padEnd(400, 'é') }) }, { op: 'tick' }]);
  sc('title cap 64', [...base, { op: 'consider', c: cand({ eventId: '1', roomName: 'R'.repeat(100) }) }, { op: 'tick' }]);
  sc('body cap 140 surrogate', [{ op: 'prefs', enabled: true, showBody: true }, attIdle, { op: 'consider', c: cand({ eventId: '1', isDm: true, preview: '😀'.repeat(100) }) }, { op: 'tick' }]);
  sc('room body cap', [{ op: 'prefs', enabled: true, showBody: true }, attIdle, { op: 'consider', c: cand({ eventId: '1', preview: 'w'.repeat(300), senderName: 'Alice' }) }, { op: 'tick' }]);
  sc('empty names', [...base, { op: 'consider', c: cand({ eventId: '1', roomName: '', senderName: '' }) }, { op: 'tick' }]);
  sc('flush now and reset', [...base, { op: 'consider', c: cand({ eventId: '1' }) }, { op: 'flush' }, { op: 'consider', c: cand({ eventId: '2' }) }, { op: 'reset' }, { op: 'tick' }]);
  sc('seen cap 500 fifo', [...base,
    ...Array.from({ length: 501 }, (_, i) => ({ op: 'consider', c: cand({ eventId: `x${i}`, pushNotify: false }) })),
    { op: 'consider', c: cand({ eventId: 'x0' }) }, { op: 'consider', c: cand({ eventId: 'x1' }) }, { op: 'tick' }]);
  sc('invite dm', [...base, { op: 'invite', c: { roomName: 'Alice', inviterName: 'Bob', isDm: true } }]);
  sc('invite dm same name', [...base, { op: 'invite', c: { roomName: 'Alice', inviterName: 'Alice', isDm: true } }]);
  sc('invite dm no inviter', [...base, { op: 'invite', c: { roomName: 'Alice', inviterName: '', isDm: true } }]);
  sc('invite room', [...base, { op: 'invite', c: { roomName: 'Club', inviterName: 'Bob', isDm: false } }]);
  sc('invite room no inviter', [...base, { op: 'invite', c: { roomName: 'Club', inviterName: '', isDm: false } }]);
  sc('invite no names', [...base, { op: 'invite', c: { roomName: '', inviterName: '', isDm: false } }]);
  sc('invite no room', [...base, { op: 'invite', c: { roomName: '', inviterName: 'Bob', isDm: false } }]);
  sc('invite disabled', [{ op: 'prefs', enabled: false, showBody: false }, attIdle, { op: 'invite', c: { roomName: 'Club', inviterName: 'Bob', isDm: false } }]);
  sc('invite engaged', [prefsOn, { op: 'attention', panelOpen: true, appFocused: true, openRoomId: null }, { op: 'invite', c: { roomName: 'Club', inviterName: 'Bob', isDm: false } }]);
  sc('invite sanitised', [...base, { op: 'invite', c: { roomName: '<x>Club‮', inviterName: 'B\nob', isDm: false } }]);

  const results = scenarios.map((s) => {
    let prefs = { enabled: true, showBody: false };
    let att = { panelOpen: false, appFocused: false, openRoomId: null as string | null };
    const sent: Array<[string, string]> = [];
    let scheduled: null | { fn: () => void; ms: number } = null;
    const n = new MatrixNotifier(
      { prefs: () => prefs, attention: () => att, send: (t: string, b: string) => void sent.push([t, b]) },
      { schedule: (fn: () => void, ms: number) => { scheduled = { fn, ms }; return () => { scheduled = null; }; } },
    );
    const steps: unknown[] = [];
    for (const op of s.ops) {
      const before = sent.length;
      switch (op.op) {
        case 'prefs': prefs = { enabled: op.enabled as boolean, showBody: op.showBody as boolean }; break;
        case 'attention': att = { panelOpen: op.panelOpen as boolean, appFocused: op.appFocused as boolean, openRoomId: op.openRoomId as string | null }; break;
        case 'consider': n.consider(op.c); break;
        case 'invite': n.invite(op.c); break;
        case 'flush': n.flush(); break;
        case 'reset': n.reset(); break;
        case 'tick': { const f = scheduled; scheduled = null; if (f) f.fn(); break; }
        default: throw new Error(String(op.op));
      }
      // A cut inside a surrogate pair leaves a lone surrogate, which cannot cross into UTF-8: Electron's
      // main process turns it into U+FFFD on the way to the OS, and so does pa-platform. Record that form.
      const wf = (x: string): string => (x as any).toWellFormed();
      steps.push({ armed: scheduled !== null, ms: scheduled === null ? null : (scheduled as { ms: number }).ms, sent: sent.slice(before).map(([t, b]) => [wf(t), wf(b)]) });
    }
    return { name: s.name, ops: s.ops, steps };
  });
  writeJson(join(OUT, 'notify.json'), { source: 'client/src/matrix/notify.ts MatrixNotifier', scenarios: results }, false);
  log('notify', results.length);
}

/* ---- key file ------------------------------------------------------------------------------------------ */
{
  const kf = await load('keyfile.ts');
  const plain = JSON.stringify([
    { algorithm: 'm.megolm.v1.aes-sha2', room_id: '!r:example.org', sender_key: 'c'.repeat(43), session_id: 's'.repeat(43),
      session_key: 'k'.repeat(300), sender_claimed_keys: { ed25519: 'e'.repeat(43) }, forwarding_curve25519_key_chain: [] },
  ]);
  const files: Array<Record<string, unknown>> = [];
  for (const [rounds, passphrase, text] of [[1000, 'correct horse', plain], [500000, 'fixture passphrase', '[]'], [1, 'ü€ pass', plain], [2000000, 'p', '[]']] as const) {
    const file = await kf.encryptKeyFile(text, passphrase, rounds);
    files.push({ rounds, passphrase, plaintext: text, file });
  }
  const good = files[0].file as string;
  const flipLast = (s: string): string => {
    const lines = s.split('\n');
    const i = lines.length - 2;
    lines[i] = lines[i].slice(0, -5) + (lines[i].slice(-5, -4) === 'A' ? 'B' : 'A') + lines[i].slice(-4);
    return lines.join('\n');
  };
  const header = '-----BEGIN MEGOLM SESSION DATA-----';
  const footer = '-----END MEGOLM SESSION DATA-----';
  const body = (b: Buffer): string => `${header}\n${b.toString('base64').replace(/(.{64})/g, '$1\n')}\n${footer}`;
  const raw = Buffer.from((good.split('\n').slice(1, -1)).join(''), 'base64');
  const patched = (f: (b: Buffer) => void): string => { const b = Buffer.from(raw); f(b); return body(b); };
  const decryptCases: Array<{ name: string; text: string; passphrase: string }> = [
    { name: 'good', text: good, passphrase: 'correct horse' },
    { name: 'wrong passphrase', text: good, passphrase: 'nope' },
    { name: 'empty text', text: '', passphrase: 'x' },
    { name: 'no header', text: good.replace(header, 'x'), passphrase: 'correct horse' },
    { name: 'no footer', text: good.replace(footer, 'x'), passphrase: 'correct horse' },
    { name: 'footer before header', text: `${footer}\n${header}`, passphrase: 'x' },
    { name: 'bad base64', text: `${header}\n!!!!\n${footer}`, passphrase: 'x' },
    { name: 'too short', text: body(Buffer.alloc(68)), passphrase: 'x' },
    { name: 'exactly min length', text: body(Buffer.concat([Buffer.from([1]), Buffer.alloc(16), Buffer.alloc(16), Buffer.from([0, 0, 0, 1]), Buffer.alloc(32)])), passphrase: 'x' },
    { name: 'version 2', text: patched((b) => { b[0] = 2; }), passphrase: 'correct horse' },
    { name: 'version 0', text: patched((b) => { b[0] = 0; }), passphrase: 'correct horse' },
    { name: 'rounds 0', text: patched((b) => b.writeUInt32BE(0, 33)), passphrase: 'correct horse' },
    { name: 'rounds 2000001', text: patched((b) => b.writeUInt32BE(2000001, 33)), passphrase: 'correct horse' },
    { name: 'rounds 4294967295', text: patched((b) => b.writeUInt32BE(4294967295, 33)), passphrase: 'correct horse' },
    { name: 'tampered ciphertext', text: flipLast(good), passphrase: 'correct horse' },
    { name: 'leading and trailing junk', text: `junk\n${good}\nmore junk`, passphrase: 'correct horse' },
    { name: 'crlf and spaces', text: good.replace(/\n/g, '\r\n  '), passphrase: 'correct horse' },
    { name: 'unicode passphrase', text: files[2].file as string, passphrase: 'ü€ pass' },
    { name: 'unicode passphrase wrong normalisation', text: files[2].file as string, passphrase: 'ü€ pass' },
  ];
  const decrypts = [];
  for (const c of decryptCases) {
    try { decrypts.push({ ...c, ok: true, plaintext: await kf.decryptKeyFile(c.text, c.passphrase) }); }
    catch (e: any) { decrypts.push({ ...c, ok: false, kind: e.kind ?? null, message: e.message }); }
  }
  writeJson(join(OUT, 'keyfile.json'), { source: 'client/src/matrix/keyfile.ts', plain, files, decrypts });
  log('keyfile', files.length, decrypts.length);
}

/* ---- decrypt errors ------------------------------------------------------------------------------------- */
{
  const crypto = await load('crypto.ts');
  const c = crypto.createMatrixCrypto();
  const codes = ['MEGOLM_UNKNOWN_INBOUND_SESSION_ID', 'OLM_UNKNOWN_MESSAGE_INDEX', 'HISTORICAL_MESSAGE_BACKUP_UNCONFIGURED',
    'HISTORICAL_MESSAGE_NO_KEY_BACKUP', 'HISTORICAL_MESSAGE_WORKING_BACKUP', 'HISTORICAL_MESSAGE_USER_NOT_JOINED', 'MEGOLM_KEY_WITHHELD',
    'MEGOLM_KEY_WITHHELD_FOR_UNVERIFIED_DEVICE', 'SENDER_IDENTITY_PREVIOUSLY_VERIFIED', 'UNSIGNED_SENDER_DEVICE', 'UNKNOWN_SENDER_DEVICE',
    'UNKNOWN_ERROR', 'MEGOLM_BAD_ROOM', 'SOMETHING_ELSE', ''];
  const rows = [...codes, null].map((code) => ({ code, out: c.decryptErrorFor({ decryptionFailureReason: code }) }));
  writeJson(join(OUT, 'decrypt_errors.json'), { source: 'client/src/matrix/crypto.ts decryptErrorFor', rows });
  log('decrypt_errors', rows.length);
}

/* ---- wire: what the first-party requests look like -------------------------------------------------------- */
{
  type Rec = { method: string; path: string; headers: Record<string, string>; body: string };
  const recorded: Rec[] = [];
  let mode = 'ok';
  const srv = createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      const h = req.headers;
      recorded.push({
        method: req.method ?? '', path: req.url ?? '',
        headers: Object.fromEntries(['content-type', 'authorization', 'cookie', 'referer', 'origin'].filter((k) => h[k] !== undefined).map((k) => [k, String(h[k])])),
        body: Buffer.concat(chunks).toString('utf8'),
      });
      const json = (code: number, o: unknown) => { res.writeHead(code, { 'content-type': 'application/json' }); res.end(JSON.stringify(o)); };
      if (req.url === '/.well-known/matrix/client') {
        if (mode === 'redirect') { res.writeHead(302, { location: '/elsewhere' }); res.end(); return; }
        if (mode === 'wk-other') return json(200, { 'm.homeserver': { base_url: `http://127.0.0.1:${(srv.address() as any).port}/sub/` } });
        if (mode === 'wk-http-remote') return json(200, { 'm.homeserver': { base_url: 'http://evil.example' } });
        if (mode === 'wk-bad') return json(200, { 'm.homeserver': { base_url: 42 } });
        if (mode === 'wk-notjson') { res.writeHead(200); res.end('<html>'); return; }
        return json(404, {});
      }
      if (req.url?.endsWith('/_matrix/client/v3/login') && req.method === 'GET') {
        if (mode === 'sso') return json(200, { flows: [{ type: 'm.login.sso' }] });
        if (mode === 'noflows') return json(200, {});
        return json(200, { flows: [{ type: 'm.login.sso' }, { type: 'm.login.password' }] });
      }
      if (req.url?.endsWith('/_matrix/client/v3/login') && req.method === 'POST') {
        if (mode === 'forbidden') return json(403, { errcode: 'M_FORBIDDEN', error: 'Invalid username or password' });
        if (mode === 'limited') return json(429, { errcode: 'M_LIMIT_EXCEEDED', error: 'Too many requests', retry_after_ms: 2000 });
        if (mode === 'notjson') { res.writeHead(200); res.end('nope'); return; }
        if (mode === 'html500') { res.writeHead(500, 'Internal Server Error'); res.end('<html>'); return; }
        return json(200, { user_id: '@alice:example.org', device_id: 'DEV1', access_token: 'tok' });
      }
      json(404, {});
    });
  });
  await new Promise<void>((r) => srv.listen(0, '127.0.0.1', r));
  const port = (srv.address() as any).port;
  const base = `http://127.0.0.1:${port}`;
  const scenarios: Array<Record<string, unknown>> = [];
  const run = async (name: string, m: string, fn: () => Promise<unknown>) => {
    mode = m; recorded.length = 0;
    let result: unknown; let error: unknown = null;
    try { result = await fn(); } catch (e: any) { error = { name: e?.name, status: e?.status, errcode: e?.errcode, message: e?.message, softLogout: e?.softLogout }; }
    scenarios.push({ name, mode: m, result, error, requests: recorded.map((r) => ({ ...r, path: r.path })) });
  };
  const norm = (s: unknown) => JSON.parse(JSON.stringify(s).replaceAll(String(port), '<PORT>'));
  await run('discover ok (404 well-known)', 'ok', () => session.discoverHomeserver(base));
  await run('discover other base_url', 'wk-other', () => session.discoverHomeserver(base));
  await run('discover http remote base_url is an error', 'wk-http-remote', () => session.discoverHomeserver(base));
  await run('discover non-string base_url', 'wk-bad', () => session.discoverHomeserver(base));
  await run('discover non json', 'wk-notjson', () => session.discoverHomeserver(base));
  await run('discover redirect', 'redirect', () => session.discoverHomeserver(base));
  await run('flows password', 'ok', () => session.probeLoginFlows(base, base));
  await run('flows sso only', 'sso', () => session.probeLoginFlows(base, base));
  await run('flows none', 'noflows', () => session.probeLoginFlows(base, base));
  const realNow = Date.now; Date.now = () => 1700000000000;
  await run('login', 'ok', () => session.loginWithPassword({ baseUrl: base, origin: base, user: ' Alice ', password: ' pw ' }));
  await run('login with device', 'ok', () => session.loginWithPassword({ baseUrl: base, origin: base, user: 'alice', password: 'pw', deviceId: 'OLDDEV' }));
  await run('login forbidden', 'forbidden', () => session.loginWithPassword({ baseUrl: base, origin: base, user: 'alice', password: 'bad' }));
  await run('login limited', 'limited', () => session.loginWithPassword({ baseUrl: base, origin: base, user: 'alice', password: 'bad' }));
  await run('login non-json 200', 'notjson', () => session.loginWithPassword({ baseUrl: base, origin: base, user: 'alice', password: 'pw' }));
  await run('login html 500', 'html500', () => session.loginWithPassword({ baseUrl: base, origin: base, user: 'alice', password: 'pw' }));
  Date.now = realNow;
  await new Promise<void>((r) => srv.close(() => r()));
  writeJson(join(OUT, 'wire_login.json'), norm({ source: 'client/src/matrix/session.ts (run unmodified against a loopback server)', scenarios }));
  log('wire_login', scenarios.length);
}
process.exit(0);
