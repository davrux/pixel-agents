/**
 * Reference pictures of the ORIGINAL client's chrome, for comparing the native client against
 * (native/scripts/ui-compare.sh). The unchanged client bundle is opened in headless Chromium against
 * an isolated server, with the Electron preload bridge (`window.pixelDesktop`) replaced by a stub, so
 * the desktop-only surfaces (Mumble, developer tools, close) render exactly as they do in the shell:
 * same bundle, same stylesheet, same engine. Nothing here touches a real Mumble server, a real
 * keychain or the user's session.
 *
 *   node --import tsx native/tools/ui-compare/electron.mts <port> <bearer> <out-dir> [shot ...]
 *
 * Each shot is one PNG at device scale 1, in CSS pixels (1 rem = 20 px, as in the shell), with
 * <shot>.boxes.txt beside it. The shots themselves live in `shots/*.mts` (see `lib.mts`).
 */
import { existsSync, mkdirSync, readdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const NATIVE = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const [port, bearer, outDir, ...only] = process.argv.slice(2);
if (!port || !/^\d+$/.test(port) || !bearer || !outDir) {
  console.error('usage: electron.mts <port> <bearer> <out-dir> [shot ...]');
  process.exit(2);
}
const ORIGIN = `http://127.0.0.1:${port}`;
/** The account native/scripts/test-server.sh's `token` command creates. */
const LOGIN = process.env.PA_SHOT_LOGIN ?? 'shots';
const PASSWORD = 'nativepass-12345';
mkdirSync(outDir, { recursive: true });

function chromium(): string {
  if (process.env.PA_CHROMIUM) return process.env.PA_CHROMIUM;
  const root = join(homedir(), '.cache/ms-playwright');
  if (existsSync(root)) {
    for (const d of readdirSync(root).filter((n) => n.startsWith('chromium-'))) {
      for (const sub of readdirSync(join(root, d))) {
        const p = join(root, d, sub, 'chrome');
        if (existsSync(p)) return p;
      }
    }
  }
  throw new Error('no Chromium under ~/.cache/ms-playwright (set PA_CHROMIUM)');
}

/** The stub bridge. Runs in the page before any of its scripts; must be self-contained. */
function installBridge(cfg: { origin: string | null; bearer: string | null; mumble: 'off' | 'connected' }): void {
  type Cb = (e: unknown) => void;
  const listeners: Cb[] = [];
  const emit = (e: unknown): void => listeners.forEach((cb) => cb(e));
  const settings = {
    host: cfg.mumble === 'connected' ? 'mumble.example.org' : '',
    port: 64738,
    username: cfg.mumble === 'connected' ? 'tester' : '',
    channel: '',
    certPath: null,
    autoConnect: cfg.mumble === 'connected',
    hotkeyMuteMic: '',
    hotkeyDeafen: '',
    hasPassword: false,
    hasPassphrase: false,
    keychainAvailable: true,
  };
  const user = (session: number, name: string, channel: number, extra: object = {}): object => ({
    session,
    name,
    channel,
    selfMute: false,
    selfDeaf: false,
    mute: false,
    deaf: false,
    suppress: false,
    listening: [],
    ...extra,
  });
  const mumble = {
    connect: async () => {
      if (cfg.mumble !== 'connected') return { ok: false, error: 'Not configured' };
      emit({ t: 'status', state: 'connecting' });
      setTimeout(() => {
        emit({ t: 'status', state: 'connected' });
        emit({
          t: 'sync',
          session: 1,
          channels: [
            { id: 0, parent: -1, name: 'Root' },
            { id: 1, parent: 0, name: 'Office', position: 0 },
            { id: 2, parent: 0, name: 'Meeting room', position: 1 },
            { id: 3, parent: 2, name: 'Side room', position: 0 },
          ],
          users: [
            user(1, 'tester', 1),
            user(2, 'Ada', 1, { selfMute: true }),
            user(3, 'Grace', 1, { selfMute: true, selfDeaf: true }),
            user(4, 'Linus', 2),
          ],
        });
      }, 30);
      return { ok: true };
    },
    disconnect: async () => emit({ t: 'status', state: 'closed' }),
    joinChannel: async () => {},
    setListening: async () => {},
    queryPermissions: async () => {},
    selfState: async () => {},
    sendText: async () => {},
    selfRegister: async () => {},
    getSettings: async () => settings,
    setSettings: async (patch: object) => Object.assign(settings, patch),
    pickCertFile: async () => null,
    sendAudio: () => {},
    reportVoiceState: () => {},
    onEvent: (cb: Cb) => {
      listeners.push(cb);
      return () => {};
    },
    onAudio: () => () => {},
    onCommand: () => () => {},
  };
  const snapshot = {
    configured: false,
    status: '',
    runningSince: null,
    completedMs: 0,
    can: { start: false, pause: false, end: false },
    asOf: 0,
    error: null,
  };
  (window as unknown as { pixelDesktop: unknown }).pixelDesktop = {
    isDesktop: true,
    getServerUrl: async () => cfg.origin,
    setServerUrl: async () => {},
    clearServerUrl: async () => {},
    probeServer: async () => true,
    getToken: async () => cfg.bearer,
    setToken: async () => {},
    clearToken: async () => {},
    keychainAvailable: async () => true,
    pickScreenSource: async () => null,
    closeWindow: async () => {},
    toggleDevTools: async () => {},
    reload: async () => {},
    notify: async () => {},
    setUnreadCount: async () => {},
    mumble,
    timeTracking: {
      getSettings: async () => ({ baseUrl: '', username: '', hasPassword: false, keychainAvailable: true, configured: false }),
      setSettings: async () => ({ ok: false, error: 'stub' }),
      disconnect: async () => ({ baseUrl: '', username: '', hasPassword: false, keychainAvailable: true, configured: false }),
      getStatus: async () => snapshot,
      book: async () => ({ ok: false, error: 'stub' }),
      onStatus: () => () => {},
    },
    updates: {
      check: async () => ({ status: 'unsupported', reason: 'stub' }),
      download: async () => ({ ok: false }),
      install: async () => {},
      onEvent: () => () => {},
    },
  };
  if (cfg.mumble === 'connected') {
    localStorage.setItem('pa-mb-enabled', '1');
    localStorage.setItem('pa-mb-win-open', '1');
  }
}

/** Runs in the page: every visible element under `root` with its box. */
const dumpBoxes = (root: Element) => {
  const o = root.getBoundingClientRect();
  const out: object[] = [];
  const walk = (el: Element, depth: number): void => {
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    if (cs.display !== 'none' && r.width > 0 && r.height > 0) {
      const own = [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent ?? '').join('').trim();
      out.push({
        depth,
        el: el.tagName.toLowerCase() + (el.id ? `#${el.id}` : '') + (typeof el.className === 'string' && el.className ? `.${el.className.trim().split(/\s+/).join('.')}` : ''),
        text: own.slice(0, 40) || undefined,
        x: +(r.left - o.left).toFixed(1),
        y: +(r.top - o.top).toFixed(1),
        w: +r.width.toFixed(1),
        h: +r.height.toFixed(1),
        font: cs.fontSize,
        color: cs.color,
        bg: cs.backgroundColor === 'rgba(0, 0, 0, 0)' ? undefined : cs.backgroundColor,
      });
    }
    if (cs.display !== 'none') for (const c of el.children) walk(c, depth + 1);
  };
  walk(root, 0);
  return out;
};

import { type Shot } from './lib.mts';

/** Every `shots/*.mts`, in name order. */
async function loadShots(): Promise<Shot[]> {
  const dir = join(dirname(fileURLToPath(import.meta.url)), 'shots');
  const all: Shot[] = [];
  for (const f of readdirSync(dir).filter((n) => n.endsWith('.mts')).sort()) {
    const m = await import(pathToFileURL(join(dir, f)).href);
    all.push(...(m.shots as Shot[]));
  }
  return all;
}
const SHOTS = await loadShots();

const pw = join(NATIVE, 'target/tools/playwright/node_modules/playwright-core/index.mjs');
const { chromium: launcher } = await import(pathToFileURL(pw).href);
const browser = await launcher.launch({
  headless: true,
  executablePath: chromium(),
  // Headless Chromium hides scrollbars; the shell shows the skin's own, and they take width.
  ignoreDefaultArgs: ['--hide-scrollbars'],
  args: [
    '--force-device-scale-factor=1',
    '--mute-audio',
    '--use-fake-device-for-media-stream',
    '--use-fake-ui-for-media-stream',
    '--enable-unsafe-swiftshader',
  ],
});
let failed = 0;
for (const n of only) {
  if (!SHOTS.some((x) => x.name === n)) {
    console.log(`FAIL ${n}: no such shot in shots/*.mts`);
    failed++;
  }
}
for (const shot of SHOTS.filter((s) => only.length === 0 || only.includes(s.name))) {
  // A context per shot: its own localStorage, so one shot's open windows are not the next one's.
  const ctx = await browser.newContext({ viewport: { width: 1600, height: 900 }, deviceScaleFactor: 1 });
  await ctx.grantPermissions(['microphone']);
  // As source text with a `__name` shim: tsx (esbuild, keepNames) wraps every function in a helper
  // that exists in this process and not in the page, where the stub would die on its first line.
  const cfg = { origin: ORIGIN, bearer, mumble: shot.mumble ?? 'off', ...(shot.bridge ?? {}) };
  await ctx.addInitScript(`{ const __name = (f) => f; (${installBridge.toString()})(${JSON.stringify(cfg)}); }`);
  if (shot.initScript) await ctx.addInitScript(shot.initScript);
  const page = await ctx.newPage();
  try {
    // The shell loads the bundle from app://; here the server serves it, and its GET gate wants a
    // session before it hands the page out. Room and HTTP calls still use the stub's bearer.
    if (shot.signIn === false) {
      await page.goto(ORIGIN, { waitUntil: 'load' });
    } else {
      await page.goto(`${ORIGIN}/login`, { waitUntil: 'load' });
      await page.fill('input[name=username]', LOGIN);
      await page.fill('input[name=password]', PASSWORD);
      await Promise.all([page.waitForNavigation({ waitUntil: 'load' }), page.press('input[name=password]', 'Enter')]);
      await page.waitForSelector('#pa-menubar .pa-btn', { timeout: 20_000 });
    }
    // The loading phase draws once the art is in; the chrome is up before it, the world after.
    await page.waitForTimeout(shot.name === 'window' ? 4000 : 800);
    const selector = await shot.run(page);
    await page.waitForTimeout(300);
    const file = join(outDir, `${shot.name}.png`);
    // rust/tools/ui-compare (scripts/rust-ui-compare.sh) also wants the whole window at the same
    // moment and where the element sits in it. Extra files only: with the variable unset nothing
    // here differs from before, and no picture of any shot changes either way.
    if (process.env.PA_SHOT_EXTRA === '1') {
      const { writeFileSync } = await import('node:fs');
      await page.screenshot({ path: join(outDir, `${shot.name}.window.png`) });
      const rect = selector
        ? await page.locator(selector).first().evaluate((el: Element) => {
            const r = el.getBoundingClientRect();
            return { x: r.left, y: r.top, w: r.width, h: r.height };
          })
        : { x: 0, y: 0, w: 1600, h: 900 };
      writeFileSync(join(outDir, `${shot.name}.rect.json`), JSON.stringify({ selector, ...rect }) + '\n');
    }
    if (selector) await page.locator(selector).first().screenshot({ path: file });
    else await page.screenshot({ path: file });
    // The boxes behind the picture: every element of the surface with its rectangle (relative to
    // the picture's top-left corner), type size and colours. Matching the native layout against
    // numbers is exact where reading them off a picture is a guess.
    if (selector) {
      // Built at run time so tsx's `__name` helper (see the bridge above) is defined inside it.
      const inPage = new Function('root', `const __name = (f) => f; return (${dumpBoxes.toString()})(root);`);
      const boxes = await page.locator(selector).first().evaluate(inPage);
      const { writeFileSync } = await import('node:fs');
      writeFileSync(join(outDir, `${shot.name}.boxes.txt`), boxes.map((b: any) =>
        `${'  '.repeat(b.depth)}${b.el}  [${b.x},${b.y} ${b.w}x${b.h}] ${b.font} ${b.color}${b.bg ? ` bg=${b.bg}` : ''}${b.text ? `  "${b.text}"` : ''}`).join('\n') + '\n');
    }
    console.log(`ok   ${shot.name}`);
  } catch (e) {
    failed++;
    await page.screenshot({ path: join(outDir, `${shot.name}.FAILED.png`) }).catch(() => {});
    console.log(`FAIL ${shot.name}: ${String(e).split('\n')[0]}`);
  }
  await ctx.close();
}
await browser.close();
process.exit(failed ? 1 : 0);
