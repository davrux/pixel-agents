/**
 * Shared plumbing for the fixture generators. Everything here is READ-ONLY with respect to the repo:
 * it resolves modules out of server/ (where tsx, @colyseus/sdk, pngjs and msgpackr live) and writes
 * only below native/.
 *
 * Run generators through native/tools/fixtures.sh, which sets the working directory to server/ so
 * that tsx finds the server's tsconfig (decorators, `@pixel/shared` paths).
 */
import { createHash } from 'node:crypto';
import { mkdirSync, writeFileSync, readFileSync, realpathSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const TOOLS_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '..');
export const NATIVE = resolve(TOOLS_DIR, '..');
export const REPO = resolve(NATIVE, '..');
export const FIXTURES = join(NATIVE, 'fixtures');
export const SERVER = join(REPO, 'server');
export const SHARED = join(REPO, 'shared', 'src');

export const PORT = Number(process.env.FIXTURE_PORT ?? 2700);
export const ORIGIN = `http://127.0.0.1:${PORT}`;
export const ADMIN_TOKEN = process.env.PIXEL_ADMIN_TOKEN ?? 'nativetest12';

if (!/^\d+$/.test(String(PORT)) || ORIGIN.includes('uponu.com')) throw new Error('refusing: not an isolated origin');

const serverRequire = createRequire(join(SERVER, 'package.json'));

/**
 * Import a package the way the server's own ESM code resolves it: the "import" condition of its exports map
 * when it has one. This matters for @colyseus/schema, whose decorators run in shared/src/schema through the
 * ESM build; loading the CJS build here would be a second copy of the library (a second `Schema` base class,
 * an extra empty type in every reflection handshake). Falls back to the CJS resolution for CJS-only packages.
 */
export async function importFromServer<T = any>(spec: string): Promise<T> {
  try {
    const dir = realpathSync(join(SERVER, 'node_modules', spec));
    const pj = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
    const dot = pj.exports?.['.'];
    const rel = (typeof dot === 'object' && (dot.import ?? dot.default)) || pj.module;
    if (typeof rel === 'string') return (await import(pathToFileURL(join(dir, rel)).href)) as T;
  } catch { /* fall through to CJS resolution */ }
  return (await import(pathToFileURL(serverRequire.resolve(spec)).href)) as T;
}

/** A package that is only a transitive dependency (msgpackr via the colyseus SDK). */
export function requireVia(parent: string, spec: string): any {
  const p = createRequire(serverRequire.resolve(parent));
  return p(spec);
}

/** Import a repo TypeScript module by path relative to shared/src or server/src. */
export async function importShared<T = any>(rel: string): Promise<T> {
  return (await import(pathToFileURL(join(SHARED, rel)).href)) as T;
}
export async function importServer<T = any>(rel: string): Promise<T> {
  return (await import(pathToFileURL(join(SERVER, 'src', rel)).href)) as T;
}

/** JSON that survives what plain JSON cannot: undefined, NaN, +-Infinity, bigint, bytes, -0. */
export function tagged(value: unknown): unknown {
  const walk = (v: unknown): unknown => {
    if (v === undefined) return { $undefined: true };
    if (typeof v === 'number') {
      if (Number.isNaN(v)) return { $num: 'NaN' };
      if (v === Infinity) return { $num: 'Infinity' };
      if (v === -Infinity) return { $num: '-Infinity' };
      if (Object.is(v, -0)) return { $num: '-0' };
      return v;
    }
    if (typeof v === 'bigint') return { $bigint: v.toString() };
    if (v instanceof Uint8Array) return { $bin: Buffer.from(v).toString('base64') };
    if (v instanceof ArrayBuffer) return { $bin: Buffer.from(v).toString('base64') };
    if (v instanceof Map) return { $map: [...v].map(([k, x]) => [walk(k), walk(x)]) };
    if (v instanceof Set) return { $set: [...v].map(walk) };
    if (Array.isArray(v)) return v.map(walk);
    if (v && typeof v === 'object') {
      const out: Record<string, unknown> = {};
      for (const [k, x] of Object.entries(v as Record<string, unknown>)) out[k] = walk(x);
      return out;
    }
    return v;
  };
  return walk(value);
}

/** Stable JSON: keys in insertion order, one value per line for arrays of records so diffs are readable. */
export function writeJson(path: string, value: unknown, pretty = true): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, JSON.stringify(tagged(value), null, pretty ? 1 : undefined) + '\n');
}
export function writeJsonl(path: string, rows: unknown[]): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, rows.map((r) => JSON.stringify(tagged(r))).join('\n') + '\n');
}
export function writeBytes(path: string, bytes: Uint8Array | string): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, bytes);
}
export const readText = (p: string): string => readFileSync(p, 'utf8');
export const sha256 = (b: Uint8Array | string): string => createHash('sha256').update(b).digest('hex');

export const REDACTED = '<REDACTED>';

/** Strip bearer tokens, passwords and the admin token from anything that is about to be written. */
export function redactUrl(u: string): string {
  return u.replace(/([?&]_authToken=)[^&]*/g, `$1${REDACTED}`);
}
export function redactHeaders(h: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(h)) {
    const lk = k.toLowerCase();
    out[lk] = lk === 'authorization' || lk === 'cookie' || lk === 'set-cookie' ? redactAuthValue(v) : v;
  }
  return out;
}
function redactAuthValue(v: string): string {
  const m = /^(Bearer|Basic)\s+/i.exec(v);
  return m ? `${m[1]} ${REDACTED}` : REDACTED;
}
/** Walk a decoded JSON body and blank every field that can carry a secret. */
const SECRET_KEYS = new Set(['token', 'password', 'newpassword', 'oldpassword', 'secret', 'ticket', 'code', 'recoverycodes', 'recoverycode', 'sessionid_secret']);
export function redactBody(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(redactBody);
  if (v && typeof v === 'object') {
    const out: Record<string, unknown> = {};
    for (const [k, x] of Object.entries(v as Record<string, unknown>)) {
      // `code` is a TOTP/recovery code (a string) in auth bodies but a numeric error code in Colyseus replies.
      const secretKey = SECRET_KEYS.has(k.toLowerCase()) && !(typeof x === 'number' && k.toLowerCase() === 'code');
      out[k] = secretKey && x !== undefined && x !== null && x !== '' ? REDACTED : redactBody(x);
    }
    return out;
  }
  return v;
}

export function log(...a: unknown[]): void {
  console.log('[fixtures]', ...a);
}

/** A small deterministic generator so sweeps are reproducible and not "hand-invented per run". */
export function lcg(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

/** Version of a transitive package: walk up from its resolved entry point to the package.json that names it. */
export function packageVersion(parent: string, name: string): string {
  const p = createRequire(serverRequire.resolve(parent));
  let dir = dirname(p.resolve(name));
  for (let i = 0; i < 8; i++) {
    try {
      const j = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
      if (j.name === name) return j.version;
    } catch { /* keep walking */ }
    dir = dirname(dir);
  }
  return 'unknown';
}
