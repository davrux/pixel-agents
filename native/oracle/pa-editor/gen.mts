/**
 * pa-editor's golden tables, from the unchanged TypeScript original (see gen.sh).
 *
 * Nothing is re-implemented: every function that runs here is the text of the original, sliced out of its
 * file and compiled (native/tools/lib/extract.mts). The DOM it touches is replaced by small fakes whose only
 * job is to record what the original did to them.
 */
import { readFileSync, mkdirSync, writeFileSync, existsSync, readdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, dirname } from 'node:path';
import { pathToFileURL } from 'node:url';

import { NATIVE, REPO, importFromServer, importShared, lcg, log, requireVia, sha256, writeJson } from '../../tools/lib/env.mts';
import { extractConst, extractFn, sliceFunction } from '../../tools/lib/extract.mts';

const OUT = join(NATIVE, 'crates', 'pa-editor', 'tests', 'fixtures');
const ED = join(REPO, 'client/src/editor/CharacterEditor.ts');
const CREATOR_PARTS = join(REPO, 'client/src/editor/characterParts.ts');
const SHEET_ENCODE = join(REPO, 'client/src/art/sheetEncode.ts');
const SHEET = join(REPO, 'client/src/art/sheet.ts');
const SHEET_STORE = join(REPO, 'client/src/art/sheetStore.ts');
const OFFICE = join(REPO, 'client/src/scenes/OfficeScene.ts');
const esbuild = requireVia('tsx', 'esbuild');
const { PNG } = await importFromServer<any>('pngjs');

const sd = await importShared('office/sprites/spriteData.ts');
const types = await importShared('office/types.ts');
const cadence = await importShared('office/poseCadence.ts');
const poseFramesMod = await importShared('office/sprites/poseFrames.ts');
const sel = await import(pathToFileURL(join(REPO, 'client/src/editor/pixelSelection.ts')).href);

/* ------------------------------------------------------------------------------------------ helpers */
const flush = async (): Promise<void> => {
  for (let i = 0; i < 30; i++) await new Promise((r) => setImmediate(r));
};

/** A class method of an original file as a function taking an explicit `this` (async kept). */
function methodFn(file: string, name: string, scope: Record<string, unknown>, isAsync = false): (...a: any[]) => any {
  const src = readFileSync(file, 'utf8');
  const re = new RegExp(`\\n  (?:(?:private|public|protected|static|async)\\s+)*${name}\\s*\\(`);
  const m = re.exec(src);
  if (!m) throw new Error(`method ${name} not found in ${file}`);
  const header = src.slice(m.index + 1, m.index + m[0].length).trim().replace(/^(?:(?:private|public|protected|static|async)\s+)*/, '');
  const text = `function ${header}${src.slice(m.index + m[0].length)}`;
  const fnText = sliceFunction(`data:${name}`, name, text);
  const js = esbuild.transformSync((isAsync ? 'async ' : '') + fnText, { loader: 'ts', target: 'es2022' }).code as string;
  const keys = Object.keys(scope);
  return new Function(...keys, `${js}\nreturn ${name};`)(...keys.map((k) => scope[k]));
}

/** `const name = (...) => {...};` inside a method body (a closure of `build()`), as a function. */
function arrowFn(file: string, name: string, scope: Record<string, unknown>, thisArg: unknown): (...a: any[]) => any {
  const src = readFileSync(file, 'utf8');
  const m = new RegExp(`const ${name} = \\([^)]*\\)(?::[^=]*)?=> \\{`).exec(src);
  if (!m) throw new Error(`arrow ${name} not found`);
  let d = 0;
  let k = m.index + m[0].length - 1;
  for (; k < src.length; k++) {
    if (src[k] === '{') d++;
    else if (src[k] === '}') {
      d--;
      if (d === 0) break;
    }
  }
  const text = src.slice(m.index, k + 1) + ';';
  const js = esbuild.transformSync(text, { loader: 'ts', target: 'es2022' }).code as string;
  const keys = Object.keys(scope);
  return new Function(...keys, `${js}\nreturn ${name};`).call(thisArg, ...keys.map((k2) => scope[k2]));
}

const rng = lcg(20261127);
const hex2 = (n: number): string => n.toString(16).padStart(2, '0');
function randomPx(density: number, alphaShare = 0.15): string {
  if (rng() >= density) return '';
  const c = `#${hex2((rng() * 256) | 0)}${hex2((rng() * 256) | 0)}${hex2((rng() * 256) | 0)}`;
  if (rng() < alphaShare) {
    const a = 1 + ((rng() * 254) | 0);
    return c + hex2(a);
  }
  return c;
}
const frame = (w: number, h: number, density: number): string[][] => Array.from({ length: h }, () => Array.from({ length: w }, () => randomPx(density)));
const frames = (n: number, w: number, h: number, density: number): string[][][] => Array.from({ length: n }, () => frame(w, h, density));

/* ------------------------------------------------------------------------- the scope of the original */
const S: Record<string, unknown> = {
  DEFAULT_CHARACTER_SPEC: sd.DEFAULT_CHARACTER_SPEC,
  MAX_SHEET_CELLS: sd.MAX_SHEET_CELLS,
  resolveCharacterSpec: sd.resolveCharacterSpec,
  resolvePetConfig: sd.resolvePetConfig,
  specFrameCount: sd.specFrameCount,
  CHASES: types.CHASES,
  fleesFrom: types.fleesFrom,
  previewFrameMs: cadence.previewFrameMs,
  copyRegion: sel.copyRegion,
  hasClipboard: sel.hasClipboard,
  pasteRegion: sel.pasteRegion,
  rectFromCorners: sel.rectFromCorners,
};
for (const c of ['AGENT_TRACKS', 'PET_TRACKS', 'TOLERATED_TRACK_NAMES', 'MAX_DIM', 'MAX_TRACK_FRAMES', 'MAX_FRAMES', 'SHEET_ROWS', 'DIRS', 'DIR_LABEL']) S[c] = extractConst(ED, c, S);
for (const f of ['sanitizeName', 'specSlots', 'frameLabelFor', 'deriveSpecTracks', 'emptyFrame', 'cloneFrame', 'flipH', 'cloneChar']) S[f] = extractFn(ED, f, S).fn;
S.gridFromImageData = extractFn(SHEET, 'gridFromImageData', S).fn;

/* ----------------------------------------------------- canvas fakes (the shims record, they decide nothing) */
function parseFill(s: string): [number, number, number, number] {
  const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})?$/i.exec(s);
  if (!m) return [0, 0, 0, 0];
  return [parseInt(m[1], 16), parseInt(m[2], 16), parseInt(m[3], 16), m[4] ? parseInt(m[4], 16) : 255];
}
class FakeCanvas {
  width = 0;
  height = 0;
  data: Buffer | null = null;
  getContext(): any {
    this.data = Buffer.alloc(this.width * this.height * 4);
    const me = this;
    return {
      fillStyle: '',
      fillRect(x: number, y: number, w: number, h: number) {
        const [r, g, b, a] = parseFill(this.fillStyle);
        for (let yy = y; yy < y + h; yy++)
          for (let xx = x; xx < x + w; xx++) {
            const i = (yy * me.width + xx) * 4;
            me.data!.set([r, g, b, a], i);
          }
      },
    };
  }
  toBlob(cb: (b: any) => void): void {
    const png = new PNG({ width: this.width, height: this.height });
    this.data!.copy(png.data);
    const bytes = PNG.sync.write(png);
    cb({ arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) });
  }
}
const downloads: Array<Record<string, unknown>> = [];
class FakeBlob {
  constructor(public parts: unknown[], public opts: { type?: string }) {}
}
const blobs = new Map<string, FakeBlob>();
const fakeDocument = {
  createElement(tag: string): any {
    if (tag === 'canvas') return new FakeCanvas();
    const a: any = { href: '', download: '', click() { downloads.push({ name: a.download, blob: blobs.get(a.href) }); } };
    return a;
  },
};
const fakeURL = {
  createObjectURL(b: FakeBlob): string {
    const u = `blob:${blobs.size}`;
    blobs.set(u, b);
    return u;
  },
  revokeObjectURL(): void {},
};
const summarizePng = (bytes: Uint8Array): { width: number; height: number; rgbaSha256: string } => {
  const p = PNG.sync.read(Buffer.from(bytes));
  return { width: p.width, height: p.height, rgbaSha256: sha256(p.data) };
};

S.mirror = extractConst(SHEET_ENCODE, 'mirror', S);
/** An `async function` of an original file (sliceFunction starts at `function`, so `async` is put back). */
function asyncFn(file: string, name: string, scope: Record<string, unknown>): (...a: any[]) => any {
  const js = esbuild.transformSync('async ' + sliceFunction(file, name).replace(/^export\s+/, ''), { loader: 'ts', target: 'es2022' }).code as string;
  const keys = Object.keys(scope);
  return new Function(...keys, `${js}\nreturn ${name};`)(...keys.map((k) => scope[k]));
}
const encodeSheetPng = asyncFn(SHEET_ENCODE, 'encodeSheetPng', { ...S, document: fakeDocument }) as (rows: any, w: number, h: number) => Promise<Uint8Array>;

/* -------------------------------------------------------------------------------------- the fake editor */
type CatKey = 'agent' | 'pet' | 'me';
interface Tpl { id: string; data: any }
const catCfg = (key: CatKey, templates: () => Tpl[], saveFn: (name: string, sheet: any) => Promise<any>): any => ({
  agent: { key: 'agent', tracks: S.AGENT_TRACKS, blankFrames: 7, canCreate: true, getTemplates: templates, newId: (ex: string[]) => { let n = 0; const t = new Set(ex); while (t.has(`char_${n}`)) n++; return `char_${n}`; }, save: saveFn, reset: () => {}, isBundled: () => false },
  pet: { key: 'pet', tracks: S.PET_TRACKS, blankFrames: 6, canCreate: false, getTemplates: templates, newId: () => 'pet_0', save: saveFn, reset: () => {}, isBundled: () => true, spawnConfig: true, derivedName: true },
  me: { key: 'me', tracks: S.AGENT_TRACKS, blankFrames: 7, canCreate: false, getTemplates: templates, newId: () => 'pa:me', save: saveFn, reset: () => {}, isBundled: () => false },
})[key];

const serverFetchLog: any[] = [];
let nextAnswer: any = { ok: true };
const serverFetch = async (path: string, init: any): Promise<any> => {
  serverFetchLog.push({ path, method: init.method, headers: init.headers, bodyLength: init.body?.length ?? 0 });
  if (nextAnswer.throws !== undefined) throw new Error(nextAnswer.throws);
  const a = nextAnswer;
  return { ok: a.status === undefined || a.status < 300, status: a.status ?? 200, json: async () => { if (a.body === undefined) throw new Error('not json'); return a.body; } };
};
const saveSheetHttp = methodFn(OFFICE, 'saveSheetHttp', { serverFetch }, true);

const timers: Array<{ ms: number }> = [];
const confirmAnswers: boolean[] = [];
const confirmAsked: Array<{ message: string; opts: unknown }> = [];

function makeEditor(catKey: CatKey, templates: Tpl[], pending: { value: Tpl[] }): any {
  const statuses: string[] = [];
  const self: any = {
    work: { down: [], up: [], right: [] },
    W: 16, H: 32, dir: 'down', frame: 0, dirty: false, selection: null, previewPose: 'walk', charId: 'char_0', charIndex: 0,
    view: 'edit', color: '#e0b48c', previewRestarts: 0, nameEl: { value: '', focus() {} }, statuses,
    importImg: null,
  };
  pending.value = templates;
  const cat = catCfg(catKey, () => pending.value, (name, sheet) => saveSheetHttp.call(null, catKey === 'me' ? '/art/avatar' : `/art/asset/${catKey === 'pet' ? 'pet' : 'character'}/${encodeURIComponent(name)}`, sheet));
  self.cat = () => cat;
  self.trackDefs = () => cat.tracks;
  for (const stub of ['render', 'syncSizeInputs', 'renderPaint', 'renderStrip', 'stopPreview', 'renderConfigRow']) self[stub] = () => {};
  self.startPreview = () => { self.previewRestarts++; };
  self.showStatus = (t: string) => { statuses.push(t); };
  const sel2 = { innerHTML: '', value: '' };
  self.poseSelect = sel2;
  self.panel = { querySelector: (q: string) => (q === '#pa-c-pose' ? sel2 : null) };
  const window = { setTimeout: (_fn: () => void, ms: number) => { timers.push({ ms }); return 0; } };
  const scope = { ...S, window, document: fakeDocument, URL: fakeURL, Blob: FakeBlob, encodeSheetPng,
    confirmDialog: async (message: string, opts: unknown) => { confirmAsked.push({ message, opts }); return confirmAnswers.shift() ?? true; },
    imagePixels: (img: any) => ({ width: img.naturalWidth, height: img.naturalHeight, data: img.rgba }),
    loadImage: async (file: any) => { try { const p = PNG.sync.read(Buffer.from(file.bytes)); return { naturalWidth: p.width, naturalHeight: p.height, rgba: p.data }; } catch { throw new Error('decode failed'); } },
  };
  const sync = ['afterLoad', 'petKind', 'ensureSpec', 'resizeWork', 'sheetCells', 'baseLen', 'spec', 'insertFrameAt', 'removeFrameAt', 'addTrackFrame', 'removeTrackFrame', 'toggleTrackPlay', 'setPreviewPose', 'poseFrames', 'poseDurationMs', 'renderPoseOptions', 'dirFrames', 'ensureLeft', 'isDefaultLayout', 'charName', 'displayName', 'createNew', 'loadChar', 'loadCharById', 'doPaste', 'doSave', 'doExport'];
  for (const n of sync) self[n] = methodFn(ED, n, scope).bind(self);
  self.importCharacterFiles = methodFn(ED, 'importCharacterFiles', scope, true).bind(self);
  self.wEl = { value: '' };
  self.hEl = { value: '' };
  return self;
}

/** `onSize` and `onConfig` use `this` (the editor): rebuild them with `this` bound to the fake. */
function bindClosures(self: any): void {
  const wEl = self.wEl, hEl = self.hEl;
  self.onSize = arrowFn(ED, 'onSize', { ...S, wEl, hEl }, self);
  const els: any = { activeEl: { checked: true }, spMin: { value: '' }, spMax: { value: '' }, spConc: { value: '' }, bRest: { checked: true }, bDrink: { checked: true }, bTalk: { checked: true }, bChase: { checked: true }, bFlee: { checked: true } };
  self.els = els;
  self.onConfig = arrowFn(ED, 'onConfig', { ...S, ...els }, self);
}

/* ----------------------------------------------------------------------------------- 1. editor_spec.json */
{
  const specCases: any[] = [];
  for (const [catName, defs] of [['agent', S.AGENT_TRACKS], ['pet', S.PET_TRACKS]] as const) {
    for (let n = 0; n <= 30; n++) {
      const tracks = (S.deriveSpecTracks as any)(n, defs);
      const spec = { frame: { w: 16, h: 32 }, tracks };
      const slots = (S.specSlots as any)(spec, defs);
      const labels = Array.from({ length: n + 2 }, (_, i) => (S.frameLabelFor as any)(spec, i, defs));
      specCases.push({ cat: catName, frames: n, tracks, slots, labels });
    }
  }
  const sanitize = ['', ' ', 'abc', '  a  b  ', 'a\tb', 'a\nb\n', 'héllo wörld', '日本語', 'x'.repeat(40), `${' '.repeat(10)}${'y'.repeat(40)}`, 'a   b', ' trailing ', 'tab\t\tsep', ' nbsp ', 'emoji 😀 ok', 'a'.repeat(31) + ' b', '\x7f\x1f del', 'UPPER lower 123 !@#'].map((i) => ({ input: i, output: (S.sanitizeName as any)(i) }));
  const previewMs: any[] = [];
  for (const kind of ['character', 'pet']) for (const pose of ['walk', 'typing', 'reading', 'coffee', 'drink', 'sit', 'idle', 'talk', 'feed', 'scuffle', 'sleep', 'unknown']) previewMs.push({ kind, pose, ms: cadence.previewFrameMs(pose, kind) });
  writeJson(join(OUT, 'editor_spec.json'), { cases: specCases, sanitize, previewMs, constants: { AGENT_TRACKS: S.AGENT_TRACKS, PET_TRACKS: S.PET_TRACKS } }, false);
  log(`editor_spec: ${specCases.length} cases`);
}

/* ------------------------------------------------------------------------------------ 2. editor_ops.json */
const agentSpec = (spec: any) => spec;
const dogTpl = (id: string, cfg: any): Tpl => ({ id, data: { down: frames(8, 6, 6, 0.4), up: frames(8, 6, 6, 0.4), right: frames(8, 6, 6, 0.4), name: id, spec: { frame: { w: 6, h: 6 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }, { name: 'sit', frames: 2, play: 'loop' }, { name: 'idle', frames: 1, play: 'loop' }, { name: 'talk', frames: 2, play: 'loop' }] }, petConfig: cfg } });
const templates: Record<CatKey, Tpl[]> = {
  agent: [
    { id: 'char_0', data: { down: frames(7, 16, 32, 0.05), up: frames(7, 16, 32, 0.05), right: frames(7, 16, 32, 0.05), name: 'Default', spec: { frame: { w: 16, h: 32 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }, { name: 'typing', frames: 2, play: 'loop' }, { name: 'reading', frames: 2, play: 'loop' }] } } },
    { id: 'char_1', data: { down: frames(9, 8, 12, 0.4), up: frames(9, 8, 12, 0.4), right: frames(9, 8, 12, 0.4), left: frames(9, 8, 12, 0.4), name: 'Coffee', spec: { frame: { w: 8, h: 12 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }, { name: 'typing', frames: 2, play: 'loop' }, { name: 'reading', frames: 2, play: 'loop' }, { name: 'coffee', frames: 2, play: 'loop' }] } } },
    { id: 'char_2', data: { down: frames(12, 5, 7, 0.5), up: frames(12, 5, 7, 0.5), right: frames(12, 5, 7, 0.5), name: 'NoSpec' } },
    { id: 'char_3', data: { down: frames(8, 4, 5, 0.5), up: frames(8, 4, 5, 0.5), right: frames(8, 4, 5, 0.5), name: 'BadSpec', spec: { frame: { w: 4, h: 5 }, tracks: [{ name: 'walk', frames: 4, play: 'loop' }, { name: 'foo', frames: 4, play: 'loop' }] } } },
    { id: 'char_4', data: { down: frames(6, 4, 5, 0.5), up: frames(6, 4, 5, 0.5), right: frames(6, 4, 5, 0.5), name: 'Sleepy', spec: { frame: { w: 4, h: 5 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }, { name: 'sleep', frames: 3, play: 'loop' }] } } },
    { id: 'char_5', data: { down: frames(24, 4, 4, 0.5), up: frames(24, 4, 4, 0.5), right: frames(24, 4, 4, 0.5), name: 'Many' } },
    { id: 'char_6', data: { down: [], up: [], right: [], name: 'Empty' } },
    { id: 'char_7', data: { down: frames(1, 3, 3, 0.9), up: frames(1, 3, 3, 0.9), right: frames(1, 3, 3, 0.9) } },
  ],
  pet: [
    dogTpl('dog_0', { active: true, minSec: 20, maxSec: 90, maxConcurrent: 2, behaviors: { rest: true, chase: false, flee: true, feedDrink: true, talk: false } }),
    dogTpl('cat_0', { chaseCats: false, fleeDogs: false, drink: false, minSec: 9000, maxSec: 1, maxConcurrent: 99 }),
    dogTpl('bird_1', undefined as any),
    { id: 'dog_2', data: { down: frames(6, 6, 6, 0.4), up: frames(6, 6, 6, 0.4), right: frames(6, 6, 6, 0.4), name: '' } },
  ],
  me: [{ id: 'pa:alice', data: { down: frames(12, 6, 8, 0.4), up: frames(12, 6, 8, 0.4), right: frames(12, 6, 8, 0.4), name: 'Avatar', spec: { frame: { w: 6, h: 8 }, tracks: [{ name: 'walk', frames: 5, play: 'loop' }, { name: 'idle', frames: 1, play: 'loop' }, { name: 'typing', frames: 2, play: 'loop' }, { name: 'reading', frames: 2, play: 'loop' }, { name: 'coffee', frames: 2, play: 'loop' }] } } }],
};
const PNGS = join(OUT, 'png');
mkdirSync(PNGS, { recursive: true });
function writePng(name: string, w: number, h: number, fill: (x: number, y: number) => [number, number, number, number]): string {
  const p = new PNG({ width: w, height: h });
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) p.data.set(fill(x, y), (y * w + x) * 4);
  writeFileSync(join(PNGS, name), PNG.sync.write(p));
  return name;
}
const noise = (seed: number) => (x: number, y: number): [number, number, number, number] => {
  const v = Math.imul(x * 73856093 ^ y * 19349663 ^ seed, 2654435761) >>> 0;
  return (v & 7) < 3 ? [(v >> 3) & 255, (v >> 11) & 255, (v >> 19) & 255, 255] : [0, 0, 0, 0];
};
const importPngs = {
  default4: writePng('import_16x32_4rows_9cols.png', 16 * 9, 32 * 4, noise(1)),
  default3: writePng('import_16x32_3rows_7cols.png', 16 * 7, 32 * 3, noise(2)),
  wrongRows: writePng('import_16x32_2rows.png', 16 * 7, 32 * 2, noise(3)),
  oddWidth: writePng('import_odd_width.png', 100, 128, noise(4)),
  small: writePng('import_8x10_4rows_6cols.png', 8 * 6, 10 * 4, noise(5)),
  tooSmall: writePng('import_too_small.png', 8 * 3, 10 * 2, noise(6)),
};
writeFileSync(join(PNGS, 'not_a_png.png'), Buffer.from('this is not a png'));

const files = (...a: any[]): any[] => a;
const pngFile = (name: string, file: string): any => ({ name, type: 'image/png', file });
const jsonFile = (name: string, text: string, type = 'application/json'): any => ({ name, type, text });

const scenarios: Array<{ name: string; cat: CatKey; ops: any[] }> = [
  { name: 'agent_default_basics', cat: 'agent', ops: [
    { op: 'load', index: 0 }, { op: 'poseOptions' }, { op: 'dir', dir: 'left' }, { op: 'dir', dir: 'right' },
    { op: 'size', w: '20', h: '40' }, { op: 'size', w: '0', h: '' }, { op: 'size', w: 'abc', h: '99' }, { op: 'size', w: '16', h: '32' },
    { op: 'add', name: 'coffee' }, { op: 'add', name: 'coffee' }, { op: 'add', name: 'walk' }, { op: 'remove', name: 'walk' }, { op: 'remove', name: 'walk' }, { op: 'remove', name: 'walk' },
    { op: 'play', name: 'walk' }, { op: 'pose', name: 'coffee' }, { op: 'remove', name: 'coffee' }, { op: 'remove', name: 'coffee' }, { op: 'poseOptions' }, { op: 'remove', name: 'coffee' },
    { op: 'add', name: 'sleep' }, { op: 'add', name: 'idle' }, { op: 'add', name: 'sit' }, { op: 'poseOptions' }, { op: 'pose', name: 'sit' },
    { op: 'ensureLeft' }, { op: 'add', name: 'typing' }, { op: 'dir', dir: 'left' }, { op: 'frame', i: 3 }, { op: 'clear' },
    { op: 'name', value: '  New   Name ' }, { op: 'name', value: 'bad\tchar' }, { op: 'name', value: '' },
    { op: 'save', answer: { ok: true } }, { op: 'name', value: 'Saved' }, { op: 'save', answer: { ok: true } }, { op: 'reload', index: 0 },
  ] },
  { name: 'agent_coffee_export', cat: 'agent', ops: [
    { op: 'load', index: 1 }, { op: 'export' }, { op: 'ensureLeft' }, { op: 'export' }, { op: 'size', w: '9', h: '12' }, { op: 'export' },
    { op: 'save', answer: { status: 400, body: { error: 'invalid name, spec or pet config' } } },
    { op: 'save', answer: { status: 413 } }, { op: 'save', answer: { throws: 'could not reach the server' } }, { op: 'save', answer: { status: 500, body: {} } },
    { op: 'play', name: 'typing' }, { op: 'pose', name: 'typing' }, { op: 'dir', dir: 'up' }, { op: 'select', x: 1, y: 1, w: 3, h: 4 }, { op: 'copyRegion' }, { op: 'frame', i: 5 }, { op: 'paste' },
    { op: 'dir', dir: 'left' }, { op: 'paste' }, { op: 'select', x: 6, y: 10, w: 5, h: 5 }, { op: 'paste' }, { op: 'copyRegion' }, { op: 'paste' },
  ] },
  { name: 'agent_nospec_and_badspec', cat: 'agent', ops: [
    { op: 'load', index: 2 }, { op: 'poseOptions' }, { op: 'load', index: 3 }, { op: 'poseOptions' }, { op: 'load', index: 4 }, { op: 'poseOptions' },
    { op: 'add', name: 'sleep' }, { op: 'remove', name: 'sleep' }, { op: 'remove', name: 'walk' }, { op: 'remove', name: 'walk' }, { op: 'remove', name: 'walk' },
    { op: 'load', index: 6 }, { op: 'load', index: 7 }, { op: 'poseOptions' }, { op: 'size', w: '1', h: '1' }, { op: 'size', w: '64', h: '64' },
  ] },
  { name: 'agent_budget', cat: 'agent', ops: [
    { op: 'load', index: 5 }, { op: 'size', w: '64', h: '64' }, { op: 'add', name: 'idle' }, { op: 'ensureLeft' }, { op: 'size', w: '63', h: '64' },
    { op: 'size', w: '4', h: '4' }, { op: 'add', name: 'idle' }, { op: 'add', name: 'sit' }, { op: 'add', name: 'sit' }, { op: 'add', name: 'sit' },
  ] },
  { name: 'agent_new_and_copy', cat: 'agent', ops: [
    { op: 'new' }, { op: 'name', value: 'Blank' }, { op: 'poseOptions' }, { op: 'save', answer: { ok: true } }, { op: 'copy', index: 1 }, { op: 'poseOptions' }, { op: 'save', answer: { ok: true } },
    { op: 'copy', index: 0 }, { op: 'name', value: 'Copy of default' }, { op: 'save', answer: { ok: true } },
  ] },
  { name: 'agent_import', cat: 'agent', ops: [
    { op: 'load', index: 1 },
    { op: 'import', files: files(), confirm: true },
    { op: 'import', files: files(jsonFile('x.json', '{}')), confirm: true },
    { op: 'import', files: files(pngFile('bad.png', 'not_a_png.png')), confirm: true },
    { op: 'import', files: files(pngFile('wrong.png', importPngs.wrongRows)), confirm: true },
    { op: 'import', files: files(pngFile('odd.png', importPngs.oddWidth)), confirm: true },
    { op: 'import', files: files(pngFile('c.png', importPngs.default4), jsonFile('c.json', '{not json')), confirm: true },
    { op: 'import', files: files(pngFile('c.png', importPngs.default4)), confirm: false },
    { op: 'import', files: files(pngFile('c.png', importPngs.default4)), confirm: true },
    { op: 'import', files: files(pngFile('three.png', importPngs.default3)), confirm: true },
    { op: 'import', files: files(jsonFile('m.json', JSON.stringify({ frame: { w: 8, h: 10 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }, { name: 'typing', frames: 2, play: 'loop' }, { name: 'reading', frames: 1, play: 'loop' }] })), pngFile('small.png', importPngs.small)), confirm: true },
    { op: 'import', files: files(jsonFile('m.json', JSON.stringify({ frame: { w: 8, h: 10 }, tracks: [{ name: 'walk', frames: 70, play: 'loop' }] })), pngFile('small.png', importPngs.small)), confirm: true },
    { op: 'import', files: files(jsonFile('m.json', JSON.stringify({ frame: { w: 8, h: 10 }, tracks: [{ name: 'walk', frames: 6, play: 'loop' }] })), pngFile('small.png', importPngs.tooSmall)), confirm: true },
    { op: 'import', files: files(jsonFile('M.JSON', JSON.stringify({ frame: { w: 8, h: 10 }, tracks: [{ name: 'foo', frames: 6, play: 'loop' }] }), ''), pngFile('small.png', importPngs.small)), confirm: true },
    { op: 'import', files: files(pngFile('b.png', importPngs.small), jsonFile('m.json', JSON.stringify({ frame: { w: 8, h: 10 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }] }))), confirm: true },
  ] },
  { name: 'pet_dog_config', cat: 'pet', ops: [
    { op: 'load', index: 0 }, { op: 'poseOptions' },
    { op: 'config', active: false, min: '10', max: '5', conc: '3', behaviors: { rest: false, chase: true, flee: false, feedDrink: true, talk: true } },
    { op: 'config', active: true, min: '1', max: '99999', conc: 'x', behaviors: { rest: true, chase: true, flee: true, feedDrink: false, talk: false } },
    { op: 'config', active: true, min: '', max: '7.6', conc: '0', behaviors: { rest: true, chase: true, flee: true, feedDrink: true, talk: true } },
    { op: 'name', value: 'Rex' }, { op: 'save', answer: { ok: true } },
    { op: 'load', index: 1 }, { op: 'load', index: 2 }, { op: 'load', index: 3 },
    { op: 'remove', name: 'idle' }, { op: 'add', name: 'drink' }, { op: 'add', name: 'drink' }, { op: 'poseOptions' }, { op: 'pose', name: 'drink' }, { op: 'remove', name: 'drink' }, { op: 'remove', name: 'drink' }, { op: 'poseOptions' },
    { op: 'save', answer: { ok: true } },
  ] },
  { name: 'me_avatar', cat: 'me', ops: [{ op: 'load', index: 0 }, { op: 'poseOptions' }, { op: 'dir', dir: 'left' }, { op: 'name', value: 'Mine' }, { op: 'save', answer: { ok: true } }, { op: 'export' }] },
];

function snapshot(self: any): any {
  const w = self.work;
  const json = JSON.stringify([w.down, w.up, w.right, w.left ?? null]);
  return {
    W: self.W, H: self.H, dirty: self.dirty, frame: Math.max(0, self.frame), dir: self.dir,
    selection: JSON.parse(JSON.stringify(self.selection ?? null)), previewPose: self.previewPose, previewRestarts: self.previewRestarts,
    name: w.name ?? null, id: self.charId, spec: JSON.parse(JSON.stringify(w.spec ?? null)), petConfig: JSON.parse(JSON.stringify(w.petConfig ?? null)),
    counts: [w.down.length, w.up.length, w.right.length, w.left ? w.left.length : null], workHash: sha256(json),
    poseSeq: self.poseFrames(self.previewPose), previewMs: self.poseDurationMs(self.previewPose),
  };
}

const opsOut: any[] = [];
for (const sc of scenarios) {
  const pending = { value: [] as Tpl[] };
  const tpls = templates[sc.cat];
  const self = makeEditor(sc.cat, tpls, pending);
  bindClosures(self);
  const steps: any[] = [];
  const initialTemplates = JSON.parse(JSON.stringify(tpls));
  for (const op of sc.ops) {
    const beforeStatus = self.statuses.length;
    downloads.length = 0;
    serverFetchLog.length = 0;
    timers.length = 0;
    confirmAsked.length = 0;
    const extra: any = {};
    switch (op.op) {
      case 'load': self.loadChar(op.index); break;
      case 'new': self.createNew(null); break;
      case 'copy': self.createNew(op.index); break;
      case 'size': { self.wEl.value = op.w; self.hEl.value = op.h; self.onSize(); break; }
      case 'add': self.addTrackFrame(op.name); break;
      case 'remove': self.removeTrackFrame(op.name); break;
      case 'play': self.toggleTrackPlay(op.name); break;
      case 'pose': { self.previewPose = op.name; self.startPreview(); break; }
      case 'poseOptions': { self.renderPoseOptions(); extra.options = [...self.poseSelect.innerHTML.matchAll(/<option value="([^"]*)">([^<]*)<\/option>/g)].map((m) => [m[1], m[2]]); break; }
      case 'dir': { self.dir = op.dir; self.frame = Math.min(self.frame, self.dirFrames(op.dir).length - 1); break; }
      case 'frame': self.frame = op.i; break;
      case 'ensureLeft': self.ensureLeft(); break;
      case 'name': { const clean = (S.sanitizeName as any)(op.value); self.work.name = clean || undefined; self.dirty = true; extra.field = clean; break; }
      case 'clear': { const frames = self.dir === 'left' ? self.ensureLeft() : self.work[self.dir]; frames[self.frame] = (S.emptyFrame as any)(self.W, self.H); self.dirty = true; break; }
      case 'select': self.selection = { x: op.x, y: op.y, w: op.w, h: op.h }; break;
      case 'copyRegion': (S.copyRegion as any)(self.dirFrames(self.dir)[self.frame], self.selection); break;
      case 'paste': self.doPaste(); break;
      case 'config': {
        const e = self.els;
        e.activeEl.checked = op.active; e.spMin.value = op.min; e.spMax.value = op.max; e.spConc.value = op.conc;
        e.bRest.checked = op.behaviors.rest; e.bChase.checked = op.behaviors.chase; e.bFlee.checked = op.behaviors.flee; e.bDrink.checked = op.behaviors.feedDrink; e.bTalk.checked = op.behaviors.talk;
        self.onConfig(); break;
      }
      case 'save': {
        nextAnswer = op.answer;
        // the editor's own save, with the category's `save` doing the HTTP through the original saveSheetHttp
        const saved: any = {};
        const cat = self.cat();
        const realSave = cat.save;
        cat.save = async (name: string, sheet: any) => { saved.name = name; saved.png = summarizePng(sheet.png); saved.sheet = JSON.parse(JSON.stringify({ name: sheet.name, spec: sheet.spec ?? null, petConfig: sheet.petConfig ?? null })); return realSave(name, sheet); };
        self.doSave();
        await flush();
        cat.save = realSave;
        extra.saved = saved; extra.requests = JSON.parse(JSON.stringify(serverFetchLog)); extra.timers = timers.map((t) => t.ms);
        break;
      }
      case 'export': {
        self.doExport();
        await flush();
        extra.downloads = downloads.map((d: any) => {
          const b = d.blob as FakeBlob;
          const isPng = b.opts.type === 'image/png';
          return isPng ? { name: d.name, type: b.opts.type, png: summarizePng(b.parts[0] as Uint8Array) } : { name: d.name, type: b.opts.type, text: (b.parts as string[]).join('') };
        });
        break;
      }
      case 'import': {
        confirmAnswers.length = 0;
        confirmAnswers.push(op.confirm);
        const list = (op.files as any[]).map((f) => ({ name: f.name, type: f.type, bytes: f.file ? readFileSync(join(PNGS, f.file)) : Buffer.from(''), text: async () => f.text ?? '' }));
        await self.importCharacterFiles(list);
        await flush();
        extra.confirm = confirmAsked.map((c) => c);
        break;
      }
      case 'reload': { pending.value = tpls; self.loadCharById(self.charId); break; }
      default: throw new Error(`unknown op ${op.op}`);
    }
    steps.push({ op, statuses: self.statuses.slice(beforeStatus), extra, snap: snapshot(self) });
  }
  opsOut.push({ name: sc.name, cat: sc.cat, templates: initialTemplates, steps });
}
writeJson(join(OUT, 'editor_ops.json'), { importPngs, scenarios: opsOut }, false);
log(`editor_ops: ${opsOut.length} scenarios, ${opsOut.reduce((n, s) => n + s.steps.length, 0)} steps`);

/* -------------------------------------------------------------------------------- 3. pixel_selection.json */
{
  const cases: any[] = [];
  const corners = [[0, 0, 0, 0], [3, 4, 1, 2], [2, 2, 5, 1], [-1, -1, 2, 2], [10, 0, 0, 10]];
  for (const c of corners) cases.push({ kind: 'rect', args: c, out: sel.rectFromCorners(...(c as [number, number, number, number])) });
  const sprite = frame(6, 5, 0.6);
  for (const r of [{ x: 0, y: 0, w: 3, h: 2 }, { x: 4, y: 3, w: 4, h: 4 }, { x: -2, y: -1, w: 3, h: 3 }, { x: 5, y: 4, w: 1, h: 1 }, { x: 0, y: 0, w: 6, h: 5 }]) {
    sel.copyRegion(sprite, r);
    const target = frame(6, 5, 0.3);
    const copies = JSON.parse(JSON.stringify(target));
    const pastes: any[] = [];
    for (const at of [[0, 0], [2, 1], [-1, -1], [5, 4], [4, 3]]) {
      const t = JSON.parse(JSON.stringify(copies));
      const ok = sel.pasteRegion(t, at[0], at[1]);
      pastes.push({ at, ok, out: t });
    }
    // the clipboard content after copyRegion, read back by pasting onto an empty sprite at 0,0 big enough
    const probe = Array.from({ length: Math.max(r.h, 1) + 2 }, () => Array.from({ length: Math.max(r.w, 1) + 2 }, () => 'X'));
    sel.pasteRegion(probe, 0, 0);
    cases.push({ kind: 'copy', sprite, rect: r, target, pastes, probe });
  }
  writeJson(join(OUT, 'pixel_selection.json'), { cases }, false);
  log(`pixel_selection: ${cases.length} cases`);
}

/* ------------------------------------------------------------------------------------ 4. sheet_cells.json */
{
  const sheetRowForDir = poseFramesMod.sheetRowForDir;
  const sheets = new Map<string, any>();
  const scope = { sheets, sheetRowForDir, gridFromImageData: S.gridFromImageData, imagePixels: () => { throw new Error('no'); }, Direction: types.Direction };
  const cellPixels = extractFn<any>(SHEET_STORE, 'sheetCellPixels', scope).fn;
  const scope2 = { ...scope, sheetCellPixels: cellPixels };
  const sheetTemplate = extractFn<any>(SHEET_STORE, 'sheetTemplate', scope2).fn;
  const cases: any[] = [];
  const geoms = [
    { name: 'four_rows', fw: 5, fh: 7, cols: 6, rows: 4 }, { name: 'three_rows', fw: 5, fh: 7, cols: 6, rows: 3 }, { name: 'two_rows', fw: 5, fh: 7, cols: 4, rows: 2 },
    { name: 'one_row', fw: 4, fh: 6, cols: 5, rows: 1 }, { name: 'pet', fw: 16, fh: 16, cols: 8, rows: 4 },
  ];
  for (const g of geoms) {
    const w = g.fw * g.cols, h = g.fh * g.rows;
    const file = writePng(`sheet_${g.name}.png`, w, h, noise(g.cols * 7 + g.rows));
    const png = PNG.sync.read(readFileSync(join(PNGS, file)));
    const id = `s_${g.name}`;
    sheets.set(id, { pixels: { width: w, height: h, data: png.data }, frameW: g.fw, frameH: g.fh, cols: Math.max(1, Math.floor(w / g.fw)), rows: Math.max(1, Math.floor(h / g.fh)) });
    const t = sheetTemplate(id);
    cases.push({ name: g.name, file, frameW: g.fw, frameH: g.fh, counts: [t.down.length, t.up.length, t.right.length, t.left.length], hash: sha256(JSON.stringify([t.down, t.up, t.right, t.left])) });
  }
  writeJson(join(OUT, 'sheet_cells.json'), { cases }, false);
  log(`sheet_cells: ${cases.length} cases`);
}

/* ---------------------------------------------------------------------------------- 5. avatar_compose.json */
{
  const read = (f: string) => PNG.sync.read(readFileSync(join(REPO, 'client/public/charparts', f)));
  const sheets = { body: read('body.png'), hair: read('hair.png'), outfit: read('outfits.png') };
  // a 2d context over a 32x32 buffer; drawImage copies a cell source-over (the parts' alpha is 0 or 255)
  const buf = Buffer.alloc(32 * 32 * 4);
  const ctx2d = {
    imageSmoothingEnabled: false,
    clearRect() { buf.fill(0); },
    drawImage(img: any, sx: number, sy: number, sw: number, sh: number, dx: number, dy: number) {
      for (let y = 0; y < sh; y++) for (let x = 0; x < sw; x++) {
        const si = ((sy + y) * img.width + sx + x) * 4;
        const a = img.data[si + 3];
        if (a === 0) continue;
        if (a !== 255) throw new Error('the parts are expected to be binary alpha');
        buf.set(img.data.subarray(si, si + 4), ((dy + y) * 32 + dx + x) * 4);
      }
    },
    getImageData() { return { data: buf, width: 32, height: 32 }; },
  };
  const cs: Record<string, unknown> = { ctx: () => ctx2d };
  for (const c of ['FRAME', 'SKIN_COUNT', 'HAIR_COUNT', 'OUTFIT_COUNT', 'DIR_COLS', 'BOOK_FRAME', 'PAGE', 'SPINE', 'TEXT', 'PAGE_FLIP', 'CUP', 'CUP_EDGE', 'COFFEE']) cs[c] = extractConst(CREATOR_PARTS, c, cs);
  for (const f of ['drawCell', 'hex2', 'composeFrame', 'clone', 'blankRow', 'lean', 'px', 'fillRect', 'drawBook', 'pageFlip', 'drawCup', 'genTyping', 'genReading', 'genCoffee', 'generatedSpec', 'composeAvatar']) cs[f] = extractFn(CREATOR_PARTS, f, cs).fn;
  const compose = cs.composeAvatar as any;
  const hashes: any[] = [];
  const full: any[] = [];
  const t0 = Date.now();
  for (let skin = 0; skin < 6; skin++) for (let hair = -1; hair < 8; hair++) for (let outfit = -1; outfit < 6; outfit++) {
    const a = compose(sheets, { skin, hair, outfit }, 'Avatar');
    hashes.push({ skin, hair, outfit, hash: sha256(JSON.stringify({ down: a.down, right: a.right, up: a.up })), name: a.name });
    if ((skin === 2 && hair === 3 && outfit === 4) || (skin === 5 && hair === -1 && outfit === -1)) full.push({ skin, hair, outfit, down: a.down, right: a.right, up: a.up });
  }
  const spec = (cs.generatedSpec as any)();
  writeJson(join(OUT, 'avatar_compose.json'), { spec, hashes, full }, false);
  log(`avatar_compose: ${hashes.length} combinations in ${Date.now() - t0} ms`);
}

/* ------------------------------------------------------------------------------------ 6. browser stage */
const PW = join(NATIVE, 'target/tools/playwright/node_modules/playwright-core/index.mjs');
const chromes = [
  process.env.PA_CHROMIUM,
  ...['chromium_headless_shell', 'chromium'].flatMap((d) => {
    const root = join(homedir(), '.cache/ms-playwright');
    return existsSync(root) ? readdirSync(root).filter((x) => x.startsWith(d)).sort().reverse().flatMap((x) => [join(root, x, 'chrome-headless-shell-linux64/chrome-headless-shell'), join(root, x, 'chrome-linux64/chrome'), join(root, x, 'chrome-linux/chrome')]) : [];
  }),
].filter((x): x is string => !!x && existsSync(x));
if (!existsSync(PW) || chromes.length === 0) {
  console.error('[fixtures] !!! BROWSER STAGE SKIPPED (no playwright-core or Chromium): sheet_encode.json and import_cell.json are not regenerated');
} else {
  const { chromium } = await import(pathToFileURL(PW).href);
  const browser = await chromium.launch({ headless: true, executablePath: chromes[0], args: ['--disable-gpu', '--mute-audio'] });
  const page = await browser.newPage();
  await page.setContent('<html><body></body></html>');
  const encJs = esbuild.transformSync('async ' + sliceFunction(SHEET_ENCODE, 'encodeSheetPng').replace(/^export\s+/, '') + `\nconst mirror = (frame) => frame.map((row) => [...row].reverse());\n`, { loader: 'ts', target: 'es2022' }).code as string;
  const gridJs = esbuild.transformSync(sliceFunction(SHEET, 'gridFromImageData').replace(/^export\s+/, ''), { loader: 'ts', target: 'es2022' }).code as string;
  await page.addScriptTag({ content: `${encJs}\n${gridJs}\nwindow.__enc = encodeSheetPng; window.__grid = gridFromImageData;` });
  const version = await browser.version();

  // sheet_encode: rows of sprites in, decoded pixels out
  const encCases: any[] = [];
  for (const [name, n, w, h, withLeft, density] of [['plain', 3, 4, 5, false, 0.6], ['with_left', 3, 4, 5, true, 0.6], ['character', 7, 16, 32, true, 0.05], ['one_frame', 1, 3, 3, false, 0.9], ['semi_alpha', 2, 6, 6, true, 1.0]] as const) {
    const rows: any = { down: frames(n, w, h, density), up: frames(n, w, h, density), right: frames(n, w, h, density) };
    if (withLeft) rows.left = frames(n, w, h, density);
    const res = await page.evaluate(async ({ rows, w, h }: any) => {
      const bytes = await (window as any).__enc(rows, w, h);
      const bmp = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
      const cv = document.createElement('canvas'); cv.width = bmp.width; cv.height = bmp.height;
      const c = cv.getContext('2d')!; c.drawImage(bmp, 0, 0);
      const d = c.getImageData(0, 0, bmp.width, bmp.height);
      return { width: bmp.width, height: bmp.height, rgba: Array.from(d.data) };
    }, { rows, w, h });
    const rgba = Buffer.from(res.rgba);
    // the native encoder's output is compared pixel by pixel: store the decoded RGBA as base64
    encCases.push({ name, w, h, rows, width: res.width, height: res.height, rgbaB64: rgba.toString('base64') });
  }
  writeJson(join(OUT, 'sheet_encode.json'), { chromium: version, cases: encCases }, false);
  log(`sheet_encode: ${encCases.length} cases (Chromium ${version})`);

  // import_cell: drawImage(img, sx, sy, cw, ch, 0, 0, W, H) with smoothing off, read back
  const imgFile = writePng('cell_source.png', 24, 20, noise(9));
  const b64 = readFileSync(join(PNGS, imgFile)).toString('base64');
  const cellCases: any[] = [];
  const grids = [
    { cw: 8, ch: 10, ox: 0, oy: 0, gx: 0, gy: 0, col: 1, row: 1, W: 8, H: 10 },
    { cw: 8, ch: 10, ox: 0, oy: 0, gx: 0, gy: 0, col: 2, row: 0, W: 16, H: 32 },
    { cw: 8, ch: 10, ox: 0, oy: 0, gx: 0, gy: 0, col: 0, row: 1, W: 5, H: 7 },
    { cw: 16, ch: 16, ox: 2, oy: 1, gx: 1, gy: 1, col: 0, row: 0, W: 4, H: 4 },
    { cw: 6, ch: 5, ox: 1, oy: 2, gx: 2, gy: 3, col: 1, row: 1, W: 9, H: 3 },
    { cw: 24, ch: 20, ox: 0, oy: 0, gx: 0, gy: 0, col: 0, row: 0, W: 7, H: 9 },
    { cw: 3, ch: 3, ox: 0, oy: 0, gx: 0, gy: 0, col: 4, row: 3, W: 12, H: 12 },
  ];
  for (const g of grids) {
    const out = await page.evaluate(async ({ b64, g }: any) => {
      const bin = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const img = await createImageBitmap(new Blob([bin], { type: 'image/png' }));
      const sx = g.ox + g.col * (g.cw + g.gx), sy = g.oy + g.row * (g.ch + g.gy);
      const tmp = document.createElement('canvas'); tmp.width = g.W; tmp.height = g.H;
      const t = tmp.getContext('2d')!; t.imageSmoothingEnabled = false; t.clearRect(0, 0, g.W, g.H);
      t.drawImage(img, sx, sy, g.cw, g.ch, 0, 0, g.W, g.H);
      return (window as any).__grid(t.getImageData(0, 0, g.W, g.H), 0, 0, g.W, g.H);
    }, { b64, g });
    cellCases.push({ ...g, out });
  }
  writeJson(join(OUT, 'import_cell.json'), { chromium: version, file: imgFile, cases: cellCases }, false);
  log(`import_cell: ${cellCases.length} cases`);
  await browser.close();
}
