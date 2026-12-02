/**
 * Fixtures for pixel-webhost's page script (native/crates/pa-webhost/page/core.js), recorded by RUNNING
 * the real client/src/arcade/ArcadeUI.ts and zip.ts, not by describing them:
 *
 *   ArcadeUI.ts is bundled with esbuild (the same one tsx uses); its five imports that need a browser
 *   (the js-dos loader, the EmulatorJS loader, the dialog, the desktop bridge, the server origin) and
 *   `@pixel/shared` (only the catalog parser, which this does not exercise) are replaced by stubs. What runs
 *   is ArcadeUI's own open(), close(), onLaunchMsg(), registerHostAlias() and teardownNet(), against a fake
 *   DOM, a fake js-dos, a fake HumbleNet handle and a virtual clock (page/test/world.mjs, which the page's
 *   own test uses too, with the same scenarios). The trace each scenario leaves is the fixture.
 *
 *   fixtures/page.json  in native/crates/pa-webhost: { scenarios, zip, netBat, scancodes }
 *
 * Run through native/tools/gen-webhost.sh (cwd server/, so tsx finds the server's tsconfig). No server is
 * needed; nothing is written outside native/.
 */
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { NATIVE, REPO, requireVia } from './lib/env.mts';

const esbuild = requireVia('tsx', 'esbuild');
const crate = join(NATIVE, 'crates', 'pa-webhost');
const { makeWorld, SCENARIOS } = await import(pathToFileURL(join(crate, 'page', 'test', 'world.mjs')).href);

const out = join(NATIVE, 'target', 'oracle', 'pa-webhost');
mkdirSync(out, { recursive: true });

const stubs: Record<string, string> = {
  jsdos: `export const JSDOS_PATH_PREFIX='/jsdos/emulators/';
    export const loadJsDos=()=>globalThis.__w.loadJsDos();
    export const pruneCorruptBundleCache=async()=>{};`,
  emulatorjs: `export const loadEmulatorJs=(el,o)=>globalThis.__w.loadEmulatorJs(el,o);`,
  paDialog: `export const openPaDialog=()=>{};export const paDialogOpen=()=>false;export const closePaDialog=()=>{};`,
  bridge: `export const isDesktop=()=>true;export const desktop=()=>({getToken:async()=>'tok'});`,
  room: `export const serverHttpOrigin=()=>'http://srv';`,
  shared: `export const parseArcadeCatalog=(x)=>x;`,
};
const stubFor = (path: string): string | null => {
  if (/\/jsdos\.js$/.test(path)) return stubs.jsdos;
  if (/\/emulatorjs\.js$/.test(path)) return stubs.emulatorjs;
  if (/paDialog\.js$/.test(path)) return stubs.paDialog;
  if (/desktop\/bridge\.js$/.test(path)) return stubs.bridge;
  if (/net\/room\.js$/.test(path)) return stubs.room;
  if (path === '@pixel/shared') return stubs.shared;
  return null;
};

const bundlePath = join(out, 'ArcadeUI.bundle.mjs');
await esbuild.build({
  entryPoints: [join(REPO, 'client', 'src', 'arcade', 'ArcadeUI.ts')],
  bundle: true,
  format: 'esm',
  platform: 'neutral',
  target: 'es2022',
  outfile: bundlePath,
  logLevel: 'error',
  plugins: [
    {
      name: 'stub-browser-imports',
      setup(b: any) {
        b.onResolve({ filter: /.*/ }, (a: any) => {
          const s = stubFor(a.path);
          return s ? { path: a.path, namespace: 'stub' } : null;
        });
        b.onLoad({ filter: /.*/, namespace: 'stub' }, (a: any) => ({ contents: stubFor(a.path)!, loader: 'js' }));
      },
    },
  ],
});

// ---- fake DOM: only what ArcadeUI touches -----------------------------------------------------------------
function installDom(w: any) {
  const el = (events?: { text?: string; html?: string; display?: string; cls?: boolean }) => {
    const e: any = { _text: '', _display: '', style: {}, classList: { toggle: () => {} } };
    const rec = events;
    Object.defineProperty(e, 'textContent', {
      get: () => e._text,
      set: (v: string) => { e._text = v; if (rec?.text) w.rec(rec.text, { v }); },
    });
    Object.defineProperty(e, 'innerHTML', {
      get: () => '',
      set: (v: string) => { if (rec?.html && v === '') w.rec(rec.html); },
    });
    Object.defineProperty(e.style, 'display', {
      get: () => e._display,
      set: (v: string) => { e._display = v; if (rec?.display) w.rec(rec.display, { v }); },
    });
    if (rec?.cls) e.classList.toggle = (_c: string, on: boolean) => w.rec('status', { text: e._text, err: !!on });
    e.querySelector = () => null;
    e.appendChild = () => {};
    return e;
  };
  const named: Record<string, any> = {
    '.pa-arc-dos': el({ html: 'stage-clear' }),
    '.pa-arc-msg': el({ text: 'msg-text', display: 'msg-display' }),
    '.pa-arc-head .title': el({ text: 'title' }),
    '.pa-arc-head .sub': el({ text: 'sub' }),
    '.pa-arc-head .status': el({ cls: true }),
    '[data-full]': el(),
    '[data-leave]': el(),
  };
  const root = el({ display: 'overlay' });
  root.querySelector = (s: string) => named[s] ?? el();
  const g: any = globalThis;
  g.document = {
    getElementById: () => null,
    createElement: (tag: string) => (tag === 'div' ? root : el()),
    head: { appendChild: () => {} },
    body: { appendChild: () => {} },
    fullscreenElement: null,
  };
  g.window = {
    setTimeout: (fn: () => void, ms: number) => w.setTimeout(fn, ms),
    clearTimeout: (id: number) => w.clearTimeout(id),
    get net() { return w.net; },
    set net(v: unknown) { w.net = v; },
  };
  g.fetch = async (url: string) => {
    const file = String(url).replace('http://srv/arcade/content/', '');
    const r = w.fetchFile(file);
    const ok = r.status >= 200 && r.status < 300;
    return { ok, status: r.status, arrayBuffer: async () => new Uint8Array(r.body ?? []).buffer };
  };
  (URL as any).createObjectURL = () => w.blobUrl();
  (URL as any).revokeObjectURL = (u: string) => w.revokeUrl(u);
  g.__w = w;
}

const hex = (u: Uint8Array) => Buffer.from(u).toString('hex');
const scenarios: Record<string, unknown[]> = {};
let n = 0;
for (const [name, run] of SCENARIOS as [string, (a: any, w: any) => Promise<void>][]) {
  const w = makeWorld();
  installDom(w);
  const mod: any = await import(`${pathToFileURL(bundlePath).href}?run=${n++}`);
  const ui = mod.ArcadeUI.get();
  const saved: unknown[] = [];
  ui.setSaveHooks({
    load: (id: string) => w.loadSave(id),
    save: async (id: string, data: Uint8Array) => { w.rec('save', { game: id, data: hex(data) }); saved.push(id); },
    reset: () => {},
  });
  ui.setLobbyHooks({ send: () => {} });
  const quiet = { log: console.log, warn: console.warn };
  console.log = () => {};
  console.warn = () => {};
  try {
    const adapter = {
      open: (game: any) => ui.open(game, { onClose: () => w.rec('onClose') }),
      launch: async (game: any, msg: any) => {
        // The real path: a lobby exists for this cabinet, then the room's arcadeLaunch arrives.
        ui.lobby = { game, cabinet: msg.cabinet, onClose: () => w.rec('onClose') };
        ui.onLaunchMsg(msg);
      },
      close: async () => { ui.close(); await w.flush(); },
    };
    await run(adapter, w);
  } finally {
    console.log = quiet.log;
    console.warn = quiet.warn;
  }
  scenarios[name] = w.trace;
}

// ---- zip.ts, byte for byte ----------------------------------------------------------------------------------
const { storeZip } = await import(pathToFileURL(join(REPO, 'client', 'src', 'arcade', 'zip.ts')).href);
const enc = new TextEncoder();
const zipCases: [string, { name: string; data: Uint8Array }[]][] = [
  ['empty', []],
  ['net_bat_single', [{ name: 'NET.BAT', data: enc.encode('@echo off\r\nDOOM.EXE\r\n') }]],
  ['net_bat_match', [{ name: 'NET.BAT', data: enc.encode('@echo off\r\nIPXSETUP -nodes 3 -deathmatch\r\n') }]],
  ['two_entries', [{ name: 'A.TXT', data: enc.encode('hello') }, { name: 'DIR/B.BIN', data: new Uint8Array([0, 1, 2, 255]) }]],
  ['utf8_name_and_empty_data', [{ name: 'ÄÖÜ.TXT', data: new Uint8Array(0) }]],
];
const zip = Object.fromEntries(zipCases.map(([k, entries]) => [k, { entries: entries.map((e) => ({ name: e.name, data: hex(e.data) })), bytes: hex(storeZip(entries)) }]));

// ---- ARCADE-58: the scancodes the shipped DOOM DEFAULT.CFG binds, read from the file -------------------------------
const cfg = readFileSync(join(REPO, 'assets', 'cfg', 'doom-default.cfg'), 'utf8');
const cfgNum = (k: string) => Number(new RegExp(`^${k}\\s+(\\d+)`, 'm').exec(cfg)![1]);
const binds: [string, string][] = [
  ['key_up', 'KeyW'], ['key_down', 'KeyS'], ['key_strafeleft', 'KeyA'], ['key_straferight', 'KeyD'],
  ['key_fire', 'ControlLeft'], ['key_use', 'Space'], ['key_strafe', 'AltLeft'], ['key_speed', 'ShiftRight'],
  ['key_right', 'ArrowRight'], ['key_left', 'ArrowLeft'],
];
const scancodes = binds.map(([binding, code]) => ({ binding, code, scancode: cfgNum(binding), extended: code.startsWith('Arrow') }));

writeFileSync(
  join(crate, 'fixtures', 'page.json'),
  JSON.stringify({ meta: { source: 'client/src/arcade/ArcadeUI.ts + zip.ts + assets/cfg/doom-default.cfg', scenarios: Object.keys(scenarios).length }, scenarios, zip, scancodes }, null, 1) + '\n',
);
console.log(`pa-webhost page fixtures: ${Object.keys(scenarios).length} scenarios, ${zipCases.length} zips, ${scancodes.length} bindings`);
