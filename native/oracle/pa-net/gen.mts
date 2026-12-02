/**
 * pa-net's golden fixtures, from the TypeScript original (see gen.sh).
 */
import { X509Certificate } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { NATIVE, REPO, importFromServer, log, requireVia, writeJson } from '../../tools/lib/env.mts';
import { extractConst, extractFn, sliceFunction } from '../../tools/lib/extract.mts';

const OUT = join(NATIVE, 'crates', 'pa-net', 'tests', 'fixtures');
const esbuild = requireVia('tsx', 'esbuild');
const js = (ts: string): string => esbuild.transformSync(ts, { loader: 'ts', target: 'es2022' }).code as string;

const CONNECTION = join(REPO, 'client/src/screens/connection.ts');
const SIGNIN = join(REPO, 'client/src/screens/signin.ts');
const USERSTORE = join(REPO, 'server/src/userStore.ts');
const ROOM = join(REPO, 'client/src/net/room.ts');
const CERTTRUST = join(REPO, 'desktop/src/certTrust.ts');

/* ---- login ids ------------------------------------------------------------------------------------ */
{
  const maxLen = extractConst(SIGNIN, 'MAX_LOGIN_ID_LEN') as number;
  const client = extractFn<(s: string) => string>(SIGNIN, 'normalizeLoginId', { MAX_LOGIN_ID_LEN: maxLen }).fn;
  const server = extractFn<(s: unknown) => string>(USERSTORE, 'normalizeLoginId').fn;
  const inputs: string[] = [
    '', ' ', '   ', 'Alice', '  ALICE  ', 'a'.repeat(40), 'a'.repeat(33), 'a'.repeat(32), 'a'.repeat(31),
    'a b', 'a\tb', 'a\u0000b', 'a\u007fb', 'é', 'Ünal', 'İ', 'ß', '日本語', '😀', 'Kate', 'Kate',
    'ABC DEF', 'ABC DEF', 'ABC DEF', ' eric ', 'a'.repeat(30) + ' b' + 'c'.repeat(5),
    'a'.repeat(31) + 'é' + 'b', 'a'.repeat(31) + ' b', 'MiXeD-Case_123.x', '!"#$%&\'()*+,-./', '~`',
    'ΑΣ', 'Σ', 'ǅ', 'İstanbul', 'user@example.com',
  ];
  const rows = inputs.map((input) => {
    const c = client(input);
    const s = server(input);
    if (c !== s) throw new Error(`client and server normalizeLoginId disagree on ${JSON.stringify(input)}`);
    return { input, output: c };
  });
  writeJson(join(OUT, 'login_id.json'), { source: ['client/src/screens/signin.ts', 'server/src/userStore.ts'], maxLen, rows });
  log('login_id', rows.length);
}

/* ---- server origins ---------------------------------------------------------------------------------- */
{
  const allowed = extractConst(CONNECTION, 'ALLOWED_SCHEMES') as string[];
  const fn = extractFn<(s: string) => string | null>(CONNECTION, 'normalizeServerOrigin', { ALLOWED_SCHEMES: allowed }).fn;
  const inputs = [
    'https://x', 'HTTPS://X.COM:443/a?b#c', 'http://u:p@h:80', 'http://h:2567/', 'server.example.com', 'ftp://h',
    'javascript:alert(1)', 'file:///x', 'http://', ' ', '', '  https://pixel.example.com  ', 'http://[::1]:2567',
    'http://[::1]:2567/path', 'https://bücher.example', 'https://BÜCHER.example:8443/x', 'https://h:443', 'http://h:80', 'https://h:80',
    'http://127.0.0.1:2720', 'http://localhost', 'https://a.b.c.d.example.com:65535', 'https://h:65536', 'https://h:0',
    'HTTP://H', 'https:/h', 'https:h', 'https://', 'https:///x', 'http://h:abc', 'data:text/plain,hi', 'ws://h', 'wss://h',
    'https://h/é?q=1', 'https://user@h', 'https://h#frag', 'https://h?q', 'https://256.1.1.1', 'https://1.2.3', 'https://0x7f.1',
    'https://exa mple.com', 'https://h\\path', 'https:\\\\h\\x', ' https://h ',
  ];
  const rows = inputs.map((input) => ({ input, output: fn(input) }));
  writeJson(join(OUT, 'server_origin.json'), { source: 'client/src/screens/connection.ts', rows });
  log('server_origin', rows.length);
}

/* ---- the join rule and the websocket endpoint ----------------------------------------------------------------- */
{
  const room = readFileSync(ROOM, 'utf8');
  const joinExpr = "/^https?:\\/\\//.test(path) ? path : `${serverHttpOrigin()}${path.startsWith('/') ? '' : '/'}${path}`";
  if (!room.includes(joinExpr)) throw new Error('serverFetch no longer builds its URL the way fixtures/gen.mts transcribes');
  const endpointExpr = "getServerHttpOrigin().replace(/^http/, 'ws')";
  if (!room.includes(endpointExpr)) throw new Error('endpoint() changed');
  const joinUrl = new Function('path', 'serverHttpOrigin', `return ${joinExpr};`) as (p: string, o: () => string) => string;
  const origins = ['https://h', 'http://h:2567', 'https://h.example:8443', 'http://[::1]:2567'];
  const paths = ['/a', 'a', '/', '', 'https://other/x', 'http://o/x', 'HTTP://x', 'https://', '/assets/tiled/png/src/a b.png', '/tv/uponu/3,4/abcdef', '/x?y=1#z', '//double', 'ftp://x'];
  const rows: unknown[] = [];
  for (const o of origins) for (const p of paths) rows.push({ origin: o, path: p, url: joinUrl(p, () => o), ws: o.replace(/^http/, 'ws') });
  writeJson(join(OUT, 'join_url.json'), { source: 'client/src/net/room.ts', rows });
  log('join_url', rows.length);
}

/* ---- join error classes ------------------------------------------------------------------------------------------ */
{
  const sdk = await importFromServer<any>('@colyseus/sdk');
  const ErrorCode = sdk.ErrorCode;
  const errMsg = extractFn<(e: unknown) => string>(ROOM, 'errMsg').fn;
  const isZoneLockedError = extractFn<(e: unknown) => boolean>(ROOM, 'isZoneLockedError', { errMsg }).fn;
  const isForbiddenError = extractFn<(e: unknown) => boolean>(ROOM, 'isForbiddenError', { errMsg }).fn;
  const isAuthError = extractFn<(e: unknown) => boolean>(ROOM, 'isAuthError', { errMsg, isZoneLockedError, isForbiddenError, ErrorCode }).fn;
  const cases: { code?: number; message?: string }[] = [
    { code: 525, message: '' }, { code: 401, message: '' }, { code: 526, message: 'unauthorized' }, { code: 526, message: 'Unauthorized' },
    { code: 526, message: 'forbidden' }, { code: 526, message: 'zone-locked' }, { code: 526, message: 'onAuth failed' },
    { code: 4002, message: '' }, {}, { code: 526, message: 'unauthorized forbidden' }, { code: 525, message: 'Forbidden' },
    { code: 525, message: 'zone-locked' }, { code: 500, message: 'boom' }, { code: 522, message: 'room "world" has been disposed.' },
    { code: 401, message: 'forbidden' }, { message: 'ZONE-LOCKED' }, { code: 4215, message: 'x' }, { code: 526, message: 'Error: onauth rejected' },
    { code: 1006, message: '' }, { code: 4003, message: 'No more retries. Reconnection failed.' }, { code: 0, message: 'unauthorized' },
  ];
  const rows = cases.map((c) => ({ code: c.code ?? null, message: c.message ?? null, auth: isAuthError(c), forbidden: isForbiddenError(c), zoneLocked: isZoneLockedError(c) }));
  writeJson(join(OUT, 'auth_error_class.json'), { source: 'client/src/net/room.ts', authFailedCode: ErrorCode.AUTH_FAILED, rows });
  log('auth_error_class', rows.length);
}

/* ---- trusted-certs.json, through the loader's own text -------------------------------------------------------------- */
{
  const text = sliceFunction(CERTTRUST, 'loadTrustedCerts');
  const run = async (raw: string | null): Promise<Record<string, string[]>> => {
    const trustedCerts = new Map<string, Set<string>>();
    const readFile = async (): Promise<string> => {
      if (raw === null) throw new Error('ENOENT');
      return raw;
    };
    const fn = new Function('readFile', 'trustedCertsPath', 'trustedCerts', `${js(`async ${text}`)}\nreturn loadTrustedCerts;`)(readFile, () => 'trusted-certs.json', trustedCerts) as () => Promise<void>;
    await fn();
    const out: Record<string, string[]> = {};
    for (const [h, set] of trustedCerts) out[h] = [...set];
    return out;
  };
  const inputs: { name: string; raw: string | null }[] = [
    { name: 'missing file', raw: null },
    { name: 'empty file', raw: '' },
    { name: 'invalid json', raw: '{not json' },
    { name: 'null', raw: 'null' },
    { name: 'number', raw: '7' },
    { name: 'string', raw: '"sha256/x"' },
    { name: 'true', raw: 'true' },
    { name: 'empty object', raw: '{}' },
    { name: 'valid', raw: '{"a.example":["sha256/x","sha256/y"],"b.example":["sha256/z"]}' },
    { name: 'duplicates collapse', raw: '{"a":["sha256/x","sha256/x","sha256/y","sha256/x"]}' },
    { name: 'non-array host value', raw: '{"a":"sha256/x","b":["sha256/y"],"c":{"0":"sha256/z"},"d":null,"e":7}' },
    { name: 'non-string members dropped', raw: '{"a":["sha256/x",3,null,{"k":1},["sha256/y"],true,"sha256/z"]}' },
    { name: 'array of strings loads nothing', raw: '["a","b"]' },
    { name: 'array of arrays loads host "0"', raw: '[["sha256/x"],["sha256/y","sha256/z"]]' },
    { name: 'mixed array', raw: '["a",["sha256/x"],7,["sha256/y"]]' },
    { name: 'empty array', raw: '[]' },
    { name: 'duplicate keys: the last wins', raw: '{"a":["sha256/old"],"a":["sha256/new"]}' },
    { name: 'ipv6 host key', raw: '{"::1":["sha256/x"]}' },
    { name: 'trailing newline', raw: '{"a":["sha256/x"]}\n' },
    { name: 'BOM', raw: '﻿{"a":["sha256/x"]}' },
  ];
  const rows = [];
  for (const i of inputs) rows.push({ name: i.name, raw: i.raw, loaded: await run(i.raw) });
  writeJson(join(OUT, 'trusted_certs_load.json'), { source: 'desktop/src/certTrust.ts', rows });
  log('trusted_certs_load', rows.length);
}

/* ---- the fingerprint Chromium reports ---------------------------------------------------------------------------------- */
{
  const pemPath = join(NATIVE, 'crates', 'pa-net', 'tests', 'fixtures', 'cert.pem');
  if (!existsSync(pemPath)) {
    const dir = mkdtempSync(join(tmpdir(), 'pa-net-cert-'));
    try {
      execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-keyout', join(dir, 'k.pem'), '-out', pemPath, '-days', '36500', '-subj', '/CN=fixture.example/O=pa-net fixtures', '-addext', 'subjectAltName=DNS:fixture.example'], { stdio: 'ignore' });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
  mkdirSync(OUT, { recursive: true });
  const pem = readFileSync(pemPath, 'utf8');
  const cert = new X509Certificate(pem);
  // Electron's Certificate.fingerprint is "sha256/" + base64 of the SHA-256 of the DER certificate; Node
  // reports the same digest as upper-case hex with colons.
  const hex = cert.fingerprint256.replace(/:/g, '');
  const b64 = Buffer.from(hex, 'hex').toString('base64');
  writeJson(join(OUT, 'cert_fingerprint.json'), {
    note: 'Chromium fingerprint = sha256/ + base64(SHA-256(DER)); Node: X509Certificate.fingerprint256',
    pemFile: 'cert.pem',
    subject: cert.subject,
    issuer: cert.issuer,
    fingerprint: `sha256/${b64}`,
    sha256Hex: hex.toLowerCase(),
  });
  log('cert_fingerprint', `sha256/${b64}`);
}
