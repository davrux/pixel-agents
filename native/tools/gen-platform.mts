/**
 * Golden fixtures for pa-platform, produced by the unchanged TypeScript original:
 *
 *   fixtures/platform/accelerator.json   desktop/src/mumble/accelerator.ts sanitizeHotkey over a curated and a generated set
 *   fixtures/platform/tray-menu.json     desktop/src/tray.ts buildMenu() / countLabel() / setTrayUnread() (F-11), executed from source
 *   fixtures/platform/notify.json        desktop/src/main.ts showNotification() truncation (F-10), executed from source
 *   fixtures/platform/base-url.json      desktop/src/timetracking/settings.ts normalizeBaseUrl()
 *   fixtures/platform/os-crypt.json      Chromium os_crypt (documented algorithm, node:crypto): v10 'peanuts', v11, macOS 1003
 *   fixtures/platform/profile-NAME/     Electron-shaped userData directories written the way desktop/src writes them
 *
 * No server is needed. Run through native/scripts/gen-platform-fixtures.sh (cwd = server/ so tsx finds its tsconfig).
 */
import { createCipheriv, pbkdf2Sync } from 'node:crypto';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { requireVia, FIXTURES, REPO, writeJson } from './lib/env.mts';

const esbuild = requireVia('tsx', 'esbuild');
const OUT = join(FIXTURES, 'platform');
mkdirSync(OUT, { recursive: true });

const D = join(REPO, 'desktop', 'src');

/* ------------------------------------------------------------------ accelerator */
const { sanitizeHotkey } = (await import(pathToFileURL(join(D, 'mumble', 'accelerator.ts')).href)) as {
  sanitizeHotkey: (v: unknown) => string;
};
const accInputs: string[] = [
  '', ' ', 'Ctrl+Shift+M', 'Shift+Ctrl+M', 'Super+Alt+Shift+Ctrl+Z', 'Ctrl+Ctrl+M', 'Ctrl+m', 'ctrl+M', 'Ctrl+Shift', 'Shift+M', 'M',
  'F1', 'F24', 'F25', 'F0', 'Shift+F5', 'Ctrl+F13', 'Space', 'Ctrl+Space', 'Alt+PageUp', 'Ctrl+Insert', 'Ctrl+Delete', 'Shift+Up',
  'Ctrl+Up', 'Ctrl+Left', 'Ctrl+Home', 'Ctrl+End', 'Ctrl+PageDown', 'Ctrl+Down', 'Ctrl+Right', 'Ctrl+Enter', 'Ctrl+Tab',
  'Ctrl+1', 'Ctrl+0', 'Ctrl+9', 'Ctrl+Shift+5', 'Alt+A', 'Super+A', 'Ctrl++', 'Ctrl+', '+M', 'Ctrl+Alt+', 'Ctrl+Shift+Alt+Super+M',
  '  Ctrl+M  ', '\tCtrl+M\n', 'Ctrl +M', 'Ctrl+ M', 'CommandOrControl+M', 'Cmd+M', 'Control+M', 'Option+M', 'Meta+M', 'Win+M',
  'Ctrl+Shift+Alt+Super+Ctrl+M', 'Ctrl+MM', 'Ctrl+F1', 'Ctrl+F10', 'Ctrl+F19', 'Ctrl+F20', 'Ctrl+F24', 'Ctrl+F29',
  'A'.repeat(41), 'Ctrl+' + 'A'.repeat(40), 'Ctrl+Alt+Shift+Super+PageDown', 'Ctrl+Alt+Shift+Super+PageDown+',
];
const modNames = ['Ctrl', 'Alt', 'Shift', 'Super'];
const keyNames = ['A', 'Z', '0', '9', 'F1', 'F12', 'F24', 'Space', 'Up', 'Down', 'Left', 'Right', 'Home', 'End', 'PageUp', 'PageDown', 'Insert', 'Delete'];
for (let mask = 0; mask < 16; mask++) {
  const mods = modNames.filter((_, i) => mask & (1 << i));
  for (const k of keyNames) {
    accInputs.push([...mods, k].join('+'));
    accInputs.push([...mods].reverse().concat(k).join('+'));
  }
}
const accUnique = [...new Set(accInputs)];
const accCases: { input: unknown; output: string }[] = accUnique.map((input) => ({ input, output: sanitizeHotkey(input) }));
// Non-strings are handled by the TS (typeof check); the native API takes &str, so these are recorded for the record only.
const accNonString = [null, 5, {}, [], true].map((v) => ({ kind: typeof v, output: sanitizeHotkey(v) }));
writeJson(join(OUT, 'accelerator.json'), { source: 'desktop/src/mumble/accelerator.ts', cases: accCases, nonString: accNonString });

/* ------------------------------------------------------------------ tray menu + unread (F-11) */
const trayTs = readFileSync(join(D, 'tray.ts'), 'utf8');
function slice(src: string, name: string): string {
  const m = new RegExp(`(?:export\\s+)?(?:async\\s+)?function\\s+${name}\\b`).exec(src);
  if (!m) throw new Error(`function ${name} not found`);
  let i = src.indexOf('(', m.index);
  let d = 0;
  for (; i < src.length; i++) {
    if (src[i] === '(') d++;
    else if (src[i] === ')' && --d === 0) { i++; break; }
  }
  let open = src.indexOf('{', i);
  let depth = 0;
  let j = open;
  for (; j < src.length; j++) {
    if (src[j] === '{') depth++;
    else if (src[j] === '}' && --depth === 0) break;
  }
  return src.slice(m.index, j + 1);
}
const js = (ts: string): string => (esbuild.transformSync(ts.replace(/^export\s+/, ''), { loader: 'ts', target: 'es2022' }).code as string);

type St = { unread: number; voice: { connected: boolean; micOn: boolean; deafened: boolean }; closeToTray: boolean };
function menuFor(st: St) {
  const hooks = { closeToTray: () => st.closeToTray, toggleMic() {}, toggleDeafen() {}, reveal() {}, hide() {}, checkForUpdates() {}, setCloseToTray() {} };
  const Menu = { buildFromTemplate: (t: any[]) => t };
  const src = `${js(slice(trayTs, 'countLabel'))}\n${js(slice(trayTs, 'buildMenu'))}\nreturn buildMenu();`;
  const tpl = new Function('Menu', 'hooks', 'voice', 'unread', 'render', 'app', src)(Menu, hooks, st.voice, st.unread, () => {}, { quit() {} }) as any[];
  return tpl.map((it) => {
    if (it.type === 'separator') return { type: 'separator' };
    const o: Record<string, unknown> = { label: it.label, enabled: it.enabled !== false };
    if (it.type === 'checkbox') { o.type = 'checkbox'; o.checked = it.checked; }
    return o;
  });
}
const menuCases: unknown[] = [];
for (const unread of [0, 1, 2, 100]) for (const connected of [false, true]) for (const micOn of [false, true]) for (const deafened of [false, true]) for (const closeToTray of [false, true]) {
  const st = { unread, voice: { connected, micOn, deafened }, closeToTray };
  menuCases.push({ ...st, items: menuFor(st) });
}
const countLabel = new Function(`${js(slice(trayTs, 'countLabel'))}\nreturn countLabel;`)() as (n: number) => string;
const tooltipOf = (unread: number) => (unread > 0 ? `Pixel Agents — ${countLabel(unread)}` : 'Pixel Agents');
// setTrayUnread, executed from source with stubs; records the normalised count and the badge it would set.
const unreadInputs: [string, number][] = [['0', 0], ['1', 1], ['2.9', 2.9], ['-1', -1], ['-0.5', -0.5], ['NaN', NaN], ['Infinity', Infinity], ['-Infinity', -Infinity], ['100', 100], ['99.999', 99.999], ['4294967295', 4294967295], ['0.1', 0.1], ['7', 7]];
const unreadCases = unreadInputs.map(([tag, n]) => {
  const app = { badgeCount: 0 };
  let rendered = false;
  const state = { unread: -1 };
  const src = `${js(slice(trayTs, 'setTrayUnread'))}\nreturn { call: setTrayUnread, get: () => unread };`;
  const r = new Function('unread', 'render', 'app', src.replace('return { call', 'return { call'))(state.unread, () => { rendered = true; }, app) as any;
  r.call(n);
  return { input: tag, unread: r.get(), badge: app.badgeCount, tooltip: tooltipOf(r.get()), label: countLabel(r.get()), rendered };
});
writeJson(join(OUT, 'tray-menu.json'), { source: 'desktop/src/tray.ts', cases: menuCases, unread: unreadCases });

/* ------------------------------------------------------------------ notify truncation (F-10) */
const mainTs = readFileSync(join(D, 'main.ts'), 'utf8');
const shown: any[] = [];
class FakeNotification {
  opts: any;
  static isSupported() { return true; }
  constructor(o: any) { this.opts = o; }
  on() {}
  show() { shown.push(this.opts); }
}
const showNotification = new Function('Notification', `${js(slice(mainTs, 'showNotification'))}\nreturn showNotification;`)(FakeNotification) as (w: unknown, o: unknown) => void;
const pair = '\u{1F600}'; // 2 UTF-16 units
const nIn: { title?: unknown; body?: unknown; silent?: unknown }[] = [
  { title: 'Hello', body: 'World' },
  { title: '', body: '' },
  { title: '', body: 'only body' },
  { title: 'only title', body: '' },
  { title: undefined, body: undefined },
  { title: null, body: null },
  { title: 'x'.repeat(120), body: 'y'.repeat(500) },
  { title: 'x'.repeat(121), body: 'y'.repeat(501) },
  { title: 'x'.repeat(119) + pair, body: 'y'.repeat(499) + pair },
  { title: 'x'.repeat(120) + pair, body: 'y'.repeat(500) + pair },
  { title: pair.repeat(61), body: pair.repeat(251) },
  { title: 'a\nb', body: 'line one\nline two\n' },
  { title: 'Mumble · Lobby', body: 'Ann joined\nBob left' },
  { title: 'é'.repeat(130), body: 'ü'.repeat(600) },
  { title: 'x', body: 'y', silent: true },
  { title: 'x', body: 'y', silent: 'true' },
  { title: 'x', body: 'y', silent: 1 },
  { title: 42, body: 7 },
  { title: 'a\u0000b', body: 'tab\there' },
];
const notifyCases = nIn.map((n) => {
  shown.length = 0;
  showNotification(null, n);
  const o = shown[0];
  // Lone surrogates cannot cross into UTF-8: the platform sees U+FFFD, so that is the expectation.
  return { title: n.title === undefined ? { $undefined: true } : n.title, body: n.body === undefined ? { $undefined: true } : n.body, silent: n.silent === undefined ? { $undefined: true } : n.silent, shown: !!o, outTitle: o ? String(o.title).toWellFormed() : null, outBody: o ? String(o.body).toWellFormed() : null, outSilent: o ? o.silent : null };
});
writeJson(join(OUT, 'notify.json'), { source: 'desktop/src/main.ts showNotification', cases: notifyCases });

/* ------------------------------------------------------------------ TimeTracking base URL */
const ttTs = readFileSync(join(D, 'timetracking', 'settings.ts'), 'utf8');
const normalizeBaseUrl = new Function(`${js(slice(ttTs, 'normalizeBaseUrl'))}\nreturn normalizeBaseUrl;`)() as (v: unknown) => string;
const urlInputs: string[] = [
  'https://h', 'https://h/', 'https://h/api', 'https://h/api/', 'https://h/x/api', 'https://h/foo//api/', 'https://H.Example.COM:443/Api', 'http://h:80/', 'http://h:8080/a/', 'https://h/?q=1#f',
  'ftp://h', 'javascript:alert(1)', 'file:///etc/passwd', 'not a url', '', '   ', '  https://h/api  ', 'https://user:pw@h/api', 'https://münchen.de/api', 'https://h/a%20b/api', 'https://h/API', 'https://h/apix', 'https://h/x/y/', 'HTTPS://h/',
  'https://h' + '/a'.repeat(150), 'https://h/' + 'a'.repeat(300), '//h/api', 'https://[::1]:8443/api', 'https://h:99999/', 'https://h/a/../b/api', 'https://h/a/./b',
];
const baseUrlCases = urlInputs.map((input) => ({ input, output: normalizeBaseUrl(input) }));
writeJson(join(OUT, 'base-url.json'), { source: 'desktop/src/timetracking/settings.ts normalizeBaseUrl', cases: baseUrlCases });

/* ------------------------------------------------------------------ os_crypt */
function osCrypt(prefix: 'v10' | 'v11', password: string, iterations: number, plain: Buffer): Buffer {
  const key = pbkdf2Sync(password, 'saltysalt', iterations, 16, 'sha1');
  const c = createCipheriv('aes-128-cbc', key, Buffer.alloc(16, 0x20));
  return Buffer.concat([Buffer.from(prefix), c.update(plain), c.final()]);
}
const plains = ['', 'a', 'sixteen-byte-key', 'a bearer token with unicode é 😀 and a fairly long tail '.repeat(3), '{"password":"hunter2"}'];
const vectors: unknown[] = [];
for (const p of plains) {
  vectors.push({ flavor: 'linux', prefix: 'v10', password: 'peanuts', iterations: 1, plain: p, blob: osCrypt('v10', 'peanuts', 1, Buffer.from(p)).toString('base64') });
  vectors.push({ flavor: 'linux', prefix: 'v11', password: 'kR8s1vTq3Zp0yWc9Nn4b2g==', iterations: 1, plain: p, blob: osCrypt('v11', 'kR8s1vTq3Zp0yWc9Nn4b2g==', 1, Buffer.from(p)).toString('base64') });
  vectors.push({ flavor: 'mac', prefix: 'v10', password: 'Zm9vYmFyYmF6cXV4MTIzNA==', iterations: 1003, plain: p, blob: osCrypt('v10', 'Zm9vYmFyYmF6cXV4MTIzNA==', 1003, Buffer.from(p)).toString('base64') });
}
const good = osCrypt('v11', 'kR8s1vTq3Zp0yWc9Nn4b2g==', 1, Buffer.from('a bearer token'));
const bad: { name: string; blob: string; password: string; flavor: string }[] = [
  { name: 'wrong password', blob: good.toString('base64'), password: 'not the password', flavor: 'linux' },
  { name: 'unknown prefix v12', blob: Buffer.concat([Buffer.from('v12'), good.subarray(3)]).toString('base64'), password: 'kR8s1vTq3Zp0yWc9Nn4b2g==', flavor: 'linux' },
  { name: 'no prefix', blob: good.subarray(3).toString('base64'), password: 'kR8s1vTq3Zp0yWc9Nn4b2g==', flavor: 'linux' },
  { name: 'truncated block', blob: good.subarray(0, good.length - 3).toString('base64'), password: 'kR8s1vTq3Zp0yWc9Nn4b2g==', flavor: 'linux' },
  { name: 'empty', blob: '', password: 'x', flavor: 'linux' },
  { name: 'prefix only', blob: Buffer.from('v11').toString('base64'), password: 'x', flavor: 'linux' },
  { name: 'v10 on mac with the linux key', blob: osCrypt('v10', 'peanuts', 1, Buffer.from('t')).toString('base64'), password: 'Zm9vYmFyYmF6cXV4MTIzNA==', flavor: 'mac' },
];
writeJson(join(OUT, 'os-crypt.json'), {
  source: "Chromium os_crypt, documented algorithm (shell.md 5.3) run with node:crypto: PBKDF2-HMAC-SHA1(password, 'saltysalt', iterations, 16), AES-128-CBC, IV 16 x 0x20, PKCS#7, 3-byte prefix",
  vectors,
  failures: bad,
});

/* ------------------------------------------------------------------ Electron-shaped profiles */
const peanut = (s: string) => osCrypt('v10', 'peanuts', 1, Buffer.from(s));
function profile(dir: string, files: Record<string, string | Buffer>) {
  const p = join(OUT, dir);
  rmSync(p, { recursive: true, force: true });
  mkdirSync(p, { recursive: true });
  for (const [n, c] of Object.entries(files)) writeFileSync(join(p, n), c);
}
// Written with JSON.stringify exactly as desktop/src does (compact, no trailing newline).
profile('profile-full', {
  'pixel-config.json': JSON.stringify({ serverUrl: 'https://pixel.example.org', closeToTray: true }),
  'trusted-certs.json': JSON.stringify({ 'pixel.example.org': ['sha256/AAAA', 'sha256/BBBB'], 'voice.example.org:64738': ['sha256/CCCC'] }),
  'timetracking.json': JSON.stringify({ baseUrl: 'https://tt.example.org/api/', username: 'erika' }),
  'timetracking-secrets.bin': peanut(JSON.stringify({ password: 'tt-secret' })),
  'pixel-token.bin': peanut('tok_0123456789abcdef'),
  'Local State': '{"os_crypt":{"encrypted_key":"RFBBUEkxxxx"}}',
  Cookies: 'chromium internals, must be ignored',
});
profile('profile-quirks', {
  'pixel-config.json': JSON.stringify({ serverUrl: 42, closeToTray: 'yes', extra: 1 }),
  // The array-of-arrays shape: Object.entries([[...]]) yields ['0', [...]], i.e. the host "0".
  'trusted-certs.json': JSON.stringify([['sha256/ZZZZ', 5, 'sha256/YYYY', 'sha256/ZZZZ']]),
  'timetracking.json': JSON.stringify({ baseUrl: 'ftp://nope', username: 7 }),
  'timetracking-secrets.bin': Buffer.from('v11' + 'garbage-not-decryptable-xx'),
  'pixel-token.bin': Buffer.from('v11' + 'garbage-not-decryptable-xx'),
});
profile('profile-mixed', {
  'pixel-config.json': JSON.stringify({ serverUrl: 'http://127.0.0.1:2700', closeToTray: false }),
  'trusted-certs.json': JSON.stringify({ b: ['sha256/1'], a: ['sha256/2', 'sha256/3'], '10': ['sha256/T'], '2': ['sha256/U'], bad: 'nope', worse: [1, 2] }),
});
profile('profile-corrupt', {
  'pixel-config.json': '{"serverUrl": "https://x"',
  'trusted-certs.json': 'not json',
  'timetracking.json': '[]',
});
profile('profile-empty', {});
// What the TypeScript itself reads out of each profile: readConfig (main.ts), loadTrustedCerts (certTrust.ts) and
// loadTimeTrackingSettings (timetracking/settings.ts), executed from source against the directory.
const { readFile } = await import('node:fs/promises');
const certTs = readFileSync(join(D, 'certTrust.ts'), 'utf8');
const compile = (src: string, name: string, keys: string[], vals: unknown[]) => new Function(...keys, `${js(slice(src, name))}\nreturn ${name};`)(...vals);
const expected: Record<string, unknown> = {};
for (const dir of ['profile-full', 'profile-quirks', 'profile-mixed', 'profile-corrupt', 'profile-empty']) {
  const base = join(OUT, dir);
  const readConfig = compile(mainTs, 'readConfig', ['readFile', 'configPath'], [readFile, () => join(base, 'pixel-config.json')]);
  const trustedCerts = new Map<string, Set<string>>();
  const loadTrustedCerts = compile(certTs, 'loadTrustedCerts', ['readFile', 'trustedCertsPath', 'trustedCerts'], [readFile, () => join(base, 'trusted-certs.json'), trustedCerts]);
  const loadTT = compile(ttTs, 'loadTimeTrackingSettings', ['readFile', 'settingsPath', 'normalizeBaseUrl', 'str', 'DEFAULT_TIMETRACKING_SETTINGS'], [readFile, () => join(base, 'timetracking.json'), normalizeBaseUrl, (v: unknown, f: string) => (typeof v === 'string' ? v : f), { baseUrl: '', username: '' }]);
  const cfg = await readConfig();
  await loadTrustedCerts();
  const tt = await loadTT();
  const trusted: [string, string][] = [];
  for (const [host, set] of trustedCerts) for (const fp of set) trusted.push([host, fp]);
  expected[dir] = { serverUrl: cfg.serverUrl ?? null, closeToTray: cfg.closeToTray ?? null, trusted, ttBaseUrl: tt.baseUrl || null, ttUsername: tt.username || null };
}
writeJson(join(OUT, 'profile-expected.json'), { source: 'desktop/src: main.ts readConfig, certTrust.ts loadTrustedCerts, timetracking/settings.ts loadTimeTrackingSettings', cases: expected, secrets: { 'profile-full': { token: 'tok_0123456789abcdef', ttPassword: 'tt-secret' } } });
console.log('[gen-platform] wrote', OUT);
