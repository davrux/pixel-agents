/**
 * Golden tables for pa-motion, generated from the unchanged TypeScript original and Phaser 4.2.1:
 *
 *   crates/pa-motion/tests/fixtures/clamp.json     `BaseCamera.clampX/clampY`, `centerOn`, `setBounds`, `Camera.preRender`
 *   crates/pa-motion/tests/fixtures/smoother.json  Phaser's `TimeStep` (smoothDelta, resetDelta, focus, blur, resume, sleep/wake)
 *   crates/pa-motion/tests/fixtures/interp.json    the interpolation factor and the kart/pawn smoothing, from `OfficeScene.update`
 *   crates/pa-motion/tests/fixtures/loop.json      whole frame traces of `OfficeScene.update` (render.md 8.2 traces 1, 2, 5, 7 and the
 *                                                  camera, follow, wheel, idle and wake rules), driven by the REAL Phaser TimeStep
 *
 * Nothing is re-implemented where it can be run. Phaser's own BaseCamera, Camera and TimeStep classes are loaded from
 * node_modules (with a few browser globals stubbed so their modules can be required under Node); `OfficeScene.update`,
 * `sceneBusy`, `interpolateKarts`, `updateDriveCamera`, `drivePose`, `myKart`, `playerPosition`, `minZoom`, `applyZoom`,
 * `applyCameraBounds`, `fitCamera`, `wake`, `sleepLoop`, `applyChar` and `applyKart` are SLICED OUT of the class's own source
 * (tools/lib/extract.mts: the bytes that run are the original's bytes, types stripped) and called with a fake `this` that carries
 * the fields they read; the wheel handler is sliced the same way out of `setupInput`. The two things that are inline closures
 * and cannot be sliced are restated here, each with its source line: the drag-pan arithmetic (`OfficeScene.ts:2316-2328`) and
 * the resize handler's glue (`Scale RESIZE` -> `cameras.resize` -> `applyCameraBounds`, `OfficeScene.ts:2810-2813`); the Phaser half of a
 * resize (`Camera.setSize`) is the real class, and resize.json records it on its own. The drag is the one line `scrollX -= dx / zoom`.
 *
 * Run through native/oracle/pa-motion/gen.sh (the working directory must be server/ so tsx resolves).
 */
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { extractConst, extractMethod } from '../../tools/lib/extract.mts';
import { NATIVE, REPO, lcg, log, requireVia, writeJson } from '../../tools/lib/env.mts';

const OUT = join(NATIVE, 'crates', 'pa-motion', 'tests', 'fixtures');
const CLIENT = join(REPO, 'client', 'src');
const SCENE = join(CLIENT, 'scenes', 'OfficeScene.ts');
const PHASER = join(REPO, 'node_modules/.pnpm/phaser@4.2.1/node_modules/phaser/src');
const req = createRequire(join(REPO, 'package.json'));
const esbuild = requireVia('tsx', 'esbuild');

/* ---------------------------------------------------------------- browser globals Phaser's modules touch at load time ---- */
const noop = () => {};
let CLOCK_NOW = 0; // what `window.performance.now()` answers: the harness owns the clock
const g = globalThis as any;
const canvasCtx = () => ({ fillRect: noop, getImageData: () => ({ data: [0, 0, 0, 0] }), drawImage: noop, clearRect: noop, putImageData: noop, createImageData: () => ({ data: [0, 0, 0, 0] }) });
const el = () => ({ getContext: canvasCtx, style: {}, addEventListener: noop, appendChild: noop, setAttribute: noop, canvas: {} });
const win: any = { performance: { now: () => CLOCK_NOW }, addEventListener: noop, devicePixelRatio: 1, matchMedia: () => ({ matches: false }), location: { search: '' } };
g.window = win;
g.document = { createElement: el, documentElement: { style: {} }, body: { appendChild: noop }, addEventListener: noop, getElementById: () => null };
Object.defineProperty(g, 'navigator', { value: { userAgent: 'node', platform: 'x', maxTouchPoints: 0, vendor: '' }, configurable: true });
for (const n of ['Image', 'HTMLElement', 'HTMLCanvasElement', 'WebGLRenderingContext', 'AudioContext']) g[n] = class {};

const Camera = req(join(PHASER, 'cameras/2d/Camera.js'));
const TimeStep = req(join(PHASER, 'core/TimeStep.js'));
const PhaserClamp = req(join(PHASER, 'math/Clamp.js'));

/* ---------------------------------------------------------------- the client's own pure modules ------------------------- */
const imp = async (p: string): Promise<any> => import(pathToFileURL(p).href);
const driveCamera = await imp(join(CLIENT, 'render/driveCamera.ts'));
const kartMotion = await imp(join(CLIENT, 'render/kartMotion.ts'));
const cadence = await imp(join(REPO, 'shared/src/office/poseCadence.ts'));
const poseFrames = await imp(join(REPO, 'shared/src/office/sprites/poseFrames.ts'));
const characterSpec = await imp(join(REPO, 'shared/src/office/sprites/characterSpec.ts'));
const constants = await imp(join(REPO, 'shared/src/office/constants.ts'));

const realLog = console.log;
console.log = () => {};
console.warn = () => {};

const rnd = lcg(0x6d0710);
const pick = <T,>(xs: T[]): T => xs[Math.floor(rnd() * xs.length)];
const range = (a: number, b: number): number => a + (b - a) * rnd();
const STEP = 1000 / 60;

/* ============================================================================================ clamp.json ================ */
{
  const cases: any[] = [];
  const zooms = [0.2, 0.3, 0.5, 1, 1.5, 2, 2.5, 3.7, 8, 14];
  for (let i = 0; i < 1500; i++) {
    const W = Math.round(range(200, 2600));
    const H = Math.round(range(150, 1500));
    const z = i % 3 === 0 ? pick(zooms) : range(0.2, 14);
    const b = { x: Math.round(range(-600, 300)), y: Math.round(range(-600, 300)), w: Math.round(range(1, 4500)), h: Math.round(range(1, 3500)) };
    const cam = new Camera(0, 0, W, H);
    cam.setZoom(z);
    cam.setBounds(b.x, b.y, b.w, b.h);
    const sx = range(-3000, 5000);
    const sy = range(-3000, 5000);
    cases.push({ W, H, zoom: z, bounds: b, sx, sy, clampX: cam.clampX(sx), clampY: cam.clampY(sy) });
  }
  // setBounds re-clamps the scroll, centerOn clamps, preRender clamps again (Camera.js:585-589 via the real class).
  const seq: any[] = [];
  for (let i = 0; i < 300; i++) {
    const W = Math.round(range(300, 2000));
    const H = Math.round(range(200, 1200));
    const cam = new Camera(0, 0, W, H);
    const z0 = pick(zooms);
    cam.setZoom(z0);
    const b = { x: Math.round(range(-500, 200)), y: Math.round(range(-500, 200)), w: Math.round(range(50, 3500)), h: Math.round(range(50, 3000)) };
    const ops: any[] = [];
    const snap = () => ({ scrollX: cam.scrollX, scrollY: cam.scrollY, zoom: cam.zoom });
    cam.setScroll(range(-2000, 4000), range(-2000, 4000));
    ops.push({ op: 'scroll', x: cam.scrollX, y: cam.scrollY });
    cam.setBounds(b.x, b.y, b.w, b.h);
    ops.push({ op: 'setBounds', ...b, after: snap() });
    for (let k = 0; k < 6; k++) {
      const x = range(-1500, 4500), y = range(-1500, 4500);
      cam.centerOn(x, y);
      ops.push({ op: 'centerOn', x, y, after: snap() });
      const nz = pick(zooms);
      cam.setZoom(nz);
      ops.push({ op: 'zoom', z: nz, after: snap() });
      cam.preRender();
      ops.push({ op: 'preRender', after: snap(), worldView: [cam.worldView.x, cam.worldView.y, cam.worldView.width, cam.worldView.height], mid: [cam.midPoint.x, cam.midPoint.y] });
      const dx = range(-900, 900), dy = range(-900, 900);
      cam.scrollX -= dx / cam.zoom;
      cam.scrollY -= dy / cam.zoom;
      ops.push({ op: 'drag', dx, dy, after: snap() });
      cam.preRender();
      ops.push({ op: 'preRender', after: snap(), worldView: [cam.worldView.x, cam.worldView.y, cam.worldView.width, cam.worldView.height], mid: [cam.midPoint.x, cam.midPoint.y] });
    }
    seq.push({ W, H, zoom0: z0, ops });
  }
  writeJson(join(OUT, 'clamp.json'), {
    meta: { source: 'Phaser 4.2.1 BaseCamera.clampX/clampY, centerOn, setBounds; Camera.preRender (the real classes, browser globals stubbed)' },
    clamp: cases,
    sequences: seq,
  }, false);
  realLog('[pa-motion] clamp.json', cases.length, seq.length);
}

/* ============================================================================================ resize.json =============== */
{
  // The window resize path, run through the real Phaser camera: `Scale RESIZE` -> `CameraManager.resize` -> `Camera.setSize`
  // (scroll untouched?) -> `applyCameraBounds` (`setBounds`, which re-clamps), OfficeScene.ts:2810-2813 and 2110-2128.
  // its own stream: drawing from the shared one would shift every fixture generated after it
  const rr = lcg(0x5e51ce);
  const rrange = (lo: number, hi: number): number => lo + (hi - lo) * rr();
  const rpick = <T,>(xs: T[]): T => xs[Math.floor(rr() * xs.length)];
  const cases: any[] = [];
  const zooms = [0.2, 0.5, 1, 1.5, 2, 2.5, 3.7, 8];
  for (let i = 0; i < 600; i++) {
    const W = Math.round(rrange(300, 2600)), H = Math.round(rrange(200, 1500));
    const W2 = Math.round(rrange(300, 2600)), H2 = Math.round(rrange(200, 1500));
    const officeW = Math.round(rrange(64, 2800)), officeH = Math.round(rrange(64, 2400));
    const zoom = rpick(zooms);
    const driving = rr() < 0.2;
    const cam = new Camera(0, 0, W, H);
    cam.setZoom(zoom);
    const b0 = driveCamera.cameraBounds({ officeW, officeH, viewW: W / zoom, viewH: H / zoom, driving });
    cam.setBounds(b0.x, b0.y, b0.width, b0.height);
    cam.setScroll(rrange(-1500, 3500), rrange(-1500, 3500));
    const before = { scrollX: cam.scrollX, scrollY: cam.scrollY, mid: [cam.midPoint.x, cam.midPoint.y] };
    cam.setSize(W2, H2);
    const afterSetSize = { scrollX: cam.scrollX, scrollY: cam.scrollY, zoom: cam.zoom, width: cam.width, height: cam.height };
    const b1 = driveCamera.cameraBounds({ officeW, officeH, viewW: W2 / cam.zoom, viewH: H2 / cam.zoom, driving });
    cam.setBounds(b1.x, b1.y, b1.width, b1.height);
    cam.preRender();
    cases.push({ W, H, W2, H2, officeW, officeH, zoom, driving, bounds0: b0, before, afterSetSize,
      after: { scrollX: cam.scrollX, scrollY: cam.scrollY, zoom: cam.zoom, mid: [cam.midPoint.x, cam.midPoint.y] } });
  }
  writeJson(join(OUT, 'resize.json'), {
    meta: { source: 'Phaser 4.2.1 Camera.setSize + BaseCamera.setBounds/preRender (the real classes), bounds from client/src/render/driveCamera.ts cameraBounds' },
    cases,
  }, false);
  realLog('[pa-motion] resize.json', cases.length);
}

/* ============================================================================================ smoother.json ============= */
type TsOp = { op: 'step'; t: number } | { op: 'focus'; t: number } | { op: 'blur'; t: number } | { op: 'resume'; t: number } | { op: 'pause'; t: number } | { op: 'sleep'; t: number } | { op: 'wake'; t: number };
function runSmoother(start: number, ops: TsOp[]): { start: number; ops: any[] } {
  CLOCK_NOW = start;
  const ts = new TimeStep({}, {});
  ts.raf = { start: noop, stop: noop, destroy: noop };
  let last: number | null = null;
  ts.start((time: number, delta: number) => { last = delta; });
  const out: any[] = [];
  for (const o of ops) {
    CLOCK_NOW = o.t;
    last = null;
    if (o.op === 'step') ts.step(o.t);
    else if (o.op === 'focus') ts.focus();
    else if (o.op === 'blur') ts.blur();
    else if (o.op === 'pause') ts.pause();
    else if (o.op === 'resume') ts.resume();
    else if (o.op === 'sleep') ts.sleep();
    else if (o.op === 'wake') ts.wake();
    out.push({ ...o, delta: last, running: ts.running });
  }
  return { start, ops: out };
}
{
  const scenarios: any[] = [];
  const grid = (hz: number, n: number, t0 = 1000, jitter = 0): TsOp[] => {
    const ops: TsOp[] = [];
    let t = t0;
    for (let i = 0; i < n; i++) { t += 1000 / hz + (jitter ? (rnd() - 0.5) * jitter : 0); ops.push({ op: 'step', t }); }
    return ops;
  };
  const after = (ops: TsOp[]): number => (ops[ops.length - 1] as any).t;
  const cat = (...parts: TsOp[][]): TsOp[] => parts.flat();
  scenarios.push({ name: 'steady-60', ...runSmoother(1000, grid(60, 400)) });
  scenarios.push({ name: 'steady-144-jitter', ...runSmoother(1000, grid(144, 600, 1000, 1.5)) });
  scenarios.push({ name: 'steady-30', ...runSmoother(1000, grid(30, 200)) });
  {
    const a = grid(60, 60);
    const gap = (ms: number): TsOp[] => [{ op: 'step', t: after(a) + ms }];
    for (const [label, ms] of [['gap-0.2s', 200], ['gap-0.21s', 210], ['gap-3s', 3000], ['gap-60s', 60000]] as const) {
      const g1 = gap(ms);
      const b = grid(60, 40, after(g1));
      scenarios.push({ name: label, ...runSmoother(1000, cat(a, g1, b)) });
    }
  }
  {
    const a = grid(60, 50);
    const spike: TsOp[] = [{ op: 'step', t: after(a) + 300 }];
    scenarios.push({ name: 'spike-300ms', ...runSmoother(1000, cat(a, spike, grid(60, 30, after(spike)))) });
    const spike2: TsOp[] = [{ op: 'step', t: after(a) + 150 }];
    scenarios.push({ name: 'spike-150ms', ...runSmoother(1000, cat(a, spike2, grid(60, 30, after(spike2)))) });
  }
  {
    const a = grid(60, 40);
    const blur: TsOp[] = [{ op: 'blur', t: after(a) }];
    const un = grid(30, 60, after(a));
    const focus: TsOp[] = [{ op: 'focus', t: after(un) + 5 }];
    scenarios.push({ name: 'unfocused-30hz-then-focus', ...runSmoother(1000, cat(a, blur, un, focus, grid(30, 40, after(focus)), grid(60, 60, after(un) + 5 + 40 * 33.4))) });
  }
  {
    const a = grid(60, 30);
    const focus: TsOp[] = [{ op: 'focus', t: after(a) + 2 }];
    scenarios.push({ name: 'focus-event-mid-run', ...runSmoother(1000, cat(a, focus, grid(60, 200, after(focus)))) });
  }
  {
    // the page sleeps (hidden), a long time passes, it wakes: first frame has a huge raw delta
    const a = grid(60, 40);
    const sleep: TsOp[] = [{ op: 'pause', t: after(a) + 1 }, { op: 'sleep', t: after(a) + 1 }];
    const wake: TsOp[] = [{ op: 'resume', t: after(a) + 4000 }, { op: 'wake', t: after(a) + 4000 }];
    scenarios.push({ name: 'sleep-pause-resume-wake', ...runSmoother(1000, cat(a, sleep, wake, grid(60, 60, after(a) + 4000))) });
    // wake WITHOUT resume (the scene's own sleepLoop/wake): lastTime is not reset, the raw delta is huge
    const sleep2: TsOp[] = [{ op: 'sleep', t: after(a) + 1 }];
    const wake2: TsOp[] = [{ op: 'wake', t: after(a) + 7000 }];
    scenarios.push({ name: 'scene-sleep-wake-no-reset', ...runSmoother(1000, cat(a, sleep2, wake2, grid(60, 60, after(a) + 7000))) });
  }
  {
    // time running backwards (Chrome sometimes), identical timestamps, a start that is late
    const ops: TsOp[] = [{ op: 'step', t: 1500 }, { op: 'step', t: 1490 }, { op: 'step', t: 1490 }, { op: 'step', t: 1517 }];
    scenarios.push({ name: 'negative-and-zero-raw', ...runSmoother(1000, cat(ops, grid(60, 30, 1517))) });
  }
  writeJson(join(OUT, 'smoother.json'), { meta: { source: 'Phaser 4.2.1 core/TimeStep.js (start, step, smoothDelta, resetDelta, focus, blur, pause, resume, sleep, wake)', note: 'delta is what the frame callback received, null when the op calls no callback' }, scenarios });
  realLog('[pa-motion] smoother.json', scenarios.length);
}

/* ============================================================================================ the scene harness ========= */
const consts = {
  DEFAULT_ZOOM: extractConst(SCENE, 'DEFAULT_ZOOM'),
  IDLE_GRACE_FRAMES: extractConst(SCENE, 'IDLE_GRACE_FRAMES'),
  SLEEP_AFTER_IDLE_FRAMES: extractConst(SCENE, 'SLEEP_AFTER_IDLE_FRAMES'),
  OVERLAY_INTERVAL_MS: extractConst(SCENE, 'OVERLAY_INTERVAL_MS'),
};
const sceneSrc = readFileSync(SCENE, 'utf8');
const SCOPE: Record<string, unknown> = {
  ...consts,
  Phaser: { Math: { Clamp: PhaserClamp } },
  easeTowards: driveCamera.easeTowards,
  speedZoom: driveCamera.speedZoom,
  lookAheadPoint: driveCamera.lookAheadPoint,
  cameraBounds: driveCamera.cameraBounds,
  SPEED_ZOOM_EASE_PER_SEC: driveCamera.SPEED_ZOOM_EASE_PER_SEC,
  carriedPoint: kartMotion.carriedPoint,
  KART_CATCH_UP_PER_SEC: kartMotion.KART_CATCH_UP_PER_SEC,
  KART_MAX_SPEED_PX_PER_SEC: constants.KART_MAX_SPEED_PX_PER_SEC,
  TILE_SIZE: constants.TILE_SIZE,
  poseFrameMs: cadence.poseFrameMs,
  posePlaybackLength: poseFrames.posePlaybackLength,
  syncedDir: (v: unknown) => v,
  // The scene's own helpers that read the client's sprite store; the harness supplies them from the scenario.
  getSkinSpec: (skin: string) => CURRENT.skins[skin],
  sheetColumns: () => CURRENT.sheetColumns,
};
let CURRENT: { skins: Record<string, any>; sheetColumns: number } = { skins: {}, sheetColumns: 7 };

const METHODS = ['update', 'sceneBusy', 'interpolateKarts', 'updateDriveCamera', 'drivePose', 'myKart', 'playerPosition', 'minZoom', 'applyZoom', 'applyCameraBounds', 'fitCamera', 'wake', 'sleepLoop', 'applyChar', 'applyKart'];
const methodFns: Record<string, (...a: any[]) => any> = {};
for (const m of METHODS) methodFns[m] = extractMethod(SCENE, m, SCOPE).fn;

/** The wheel handler of `setupInput`, sliced as text and compiled with `this` and `cam` in reach. */
function wheelHandler(): (S: any, cam: any) => (p: any, o: unknown, dx: number, dy: number) => void {
  const at = sceneSrc.indexOf("this.input.on('wheel', ");
  if (at < 0) throw new Error('wheel handler not found');
  const open = sceneSrc.indexOf('(', at + "this.input.on('wheel', ".length - 1 + 1);
  let d = 0;
  let k = open;
  let bodyOpen = -1;
  for (; k < sceneSrc.length; k++) {
    const c = sceneSrc[k];
    if (c === '(' ) d++;
    else if (c === ')') { d--; if (d === 0) { k++; break; } }
  }
  // k is just after the parameter list; the body is the next `{ ... }`
  bodyOpen = sceneSrc.indexOf('{', k);
  let bd = 0;
  let end = bodyOpen;
  for (; end < sceneSrc.length; end++) {
    if (sceneSrc[end] === '{') bd++;
    else if (sceneSrc[end] === '}') { bd--; if (bd === 0) break; }
  }
  const params = sceneSrc.slice(open, k);
  const body = sceneSrc.slice(bodyOpen, end + 1);
  const text = `(${params} => ${body})`;
  const js = esbuild.transformSync(`const __h = ${text};`, { loader: 'ts', target: 'es2022' }).code as string;
  const keys = Object.keys(SCOPE);
  const mk = new Function(...keys, `return function mk(cam){ const self = this; return (function(){ ${js}\nreturn __h; }).call(self); };`)(...keys.map((x) => SCOPE[x]));
  return (S: any, cam: any) => mk.call(S, cam);
}
const makeWheel = wheelHandler();

/** One fake OfficeScene: the fields the sliced methods read, the real Phaser camera and the real Phaser TimeStep. */
function makeScene(sc: any) {
  CURRENT = { skins: Object.fromEntries(Object.entries(sc.skins ?? {}).map(([k, v]) => [k, v === null ? undefined : characterSpec.resolveCharacterSpec(v)])), sheetColumns: sc.sheetColumns ?? 7 };
  const cam = new Camera(0, 0, sc.view.w, sc.view.h);
  const S: any = {
    room: {},
    loading: null,
    perfEnabled: false,
    cameras: { main: cam },
    scale: { width: sc.view.w, height: sc.view.h },
    time: { now: 0 },
    baseZoom: consts.DEFAULT_ZOOM,
    driveZoom: 1,
    driveSpeed: 0,
    idleFrames: 0,
    wasBusy: true,
    loopAsleep: false,
    lastOverlayAt: 0,
    cameraInitialized: false,
    wasDriving: false,
    cameraFollowEnabled: sc.follow !== false,
    cameraFollowDetached: false,
    cameraDetachAt: null,
    officeW: 0,
    officeH: 0,
    myPlayerId: sc.me ?? null,
    characters: new Map(),
    pets: new Map(),
    karts: new Map(),
    chatBubbles: new Map(),
    portalPickerTile: null,
    furnitureDirty: false,
    tvDirty: false,
    tvShowing: null,
    tip: null,
    flags: { furn: false, tv: false, racePhase: 0 },
    counters: { sync: 0, overlay: 0 },
    rebuildFurniture: () => true,
    tvTargets: () => [],
    tvLayer: { set: noop, update: noop, animating: () => S.flags.tv },
    view: { update: () => { S.counters.sync++; }, hasAnimatedFurniture: () => S.flags.furn },
    updateKartPrompt: noop,
    updateRaceOverlay: noop,
    racePhaseIndex: () => S.flags.racePhase,
    updateTooltip: () => { S.counters.overlay++; },
    updateNameLabels: noop,
    updateChatBubbles: noop,
  };
  for (const m of METHODS) S[m] = (...a: any[]) => methodFns[m].apply(S, a);
  const ts = new TimeStep({}, {});
  ts.raf = { start: noop, stop: noop, destroy: noop };
  S.game = { loop: ts };
  S.ts = ts;
  S.wheel = makeWheel(S, cam);
  return S;
}

/* ============================================================================================ interp.json =============== */
{
  const kTable: any[] = [];
  const frameNow = 5000;
  for (let ms = 0; ms <= 500; ms++) {
    const S = makeScene({ view: { w: 1400, h: 813 }, skins: {} });
    S.characters.set(1, { tx: 1, ty: 1, pose: 'idle', animPose: 'idle' });
    S.pets.set(1, { tx: 1, ty: 1 });
    S.karts.set(1, { tx: 1, ty: 1, vx: 0, vy: 0, heading: 0, snapAt: frameNow, driverId: 0 });
    S.characters.get(1).x = 0; S.characters.get(1).y = 0;
    S.pets.get(1).x = 0; S.pets.get(1).y = 0;
    S.karts.get(1).x = 0; S.karts.get(1).y = 0;
    S.idleFrames = 0;
    S.flags.racePhase = 1; // keep busy so the sync path runs
    S.update(frameNow, ms);
    kTable.push({ dtMs: ms, charK: S.characters.get(1).x, petK: S.pets.get(1).x, kartK: S.karts.get(1).x });
  }
  // Scripted traces over the real update: (delta, targets, kart snapshot, now) -> drawn x, y, drawHeading.
  const trace: any[] = [];
  const S = makeScene({ view: { w: 1400, h: 813 }, skins: {} });
  S.flags.racePhase = 1;
  S.characters.set(1, { tx: 100, ty: 100, pose: 'idle', animPose: 'idle' });
  S.pets.set(1, { tx: 50, ty: 20 });
  S.karts.set(1, { tx: 200, ty: 200, vx: 0, vy: 0, heading: 3.0, snapAt: 0, driverId: 0 });
  let now = 1000;
  const deltas = [16.7, 16.7, 16.7, 33.4, 120, 16.7, 250, 16.7, 8, 8, 16.7, 400, 16.7, 16.7];
  for (let i = 0; i < 90; i++) {
    const delta = i < deltas.length ? deltas[i] : pick([16.7, 16.7, 16.7, 8, 33.4, 150]);
    now += delta;
    if (i === 2) { Object.assign(S.characters.get(1), { tx: 160, ty: 40 }); Object.assign(S.pets.get(1), { tx: 90, ty: 64 }); }
    if (i === 5) { Object.assign(S.karts.get(1), { tx: 230, ty: 210, vx: 320, vy: 20, heading: -3.0, snapAt: now }); } // crosses +-pi
    if (i === 12) { Object.assign(S.karts.get(1), { snapAt: now }); } // a repeated position is still a fresh statement
    if (i === 14) { Object.assign(S.karts.get(1), { tx: 250, ty: 240, vx: -260, vy: 260, heading: 3.1, snapAt: now - 10 }); }
    if (i === 40) { Object.assign(S.karts.get(1), { tx: 250, ty: 240, vx: 0, vy: 0, heading: 0.1, snapAt: now - 500 }); } // an old snapshot, carry capped
    S.update(now, delta);
    const c = S.characters.get(1), p = S.pets.get(1), k = S.karts.get(1);
    trace.push({ i, now, delta, patch: { char: [c.tx, c.ty], pet: [p.tx, p.ty], kart: { tx: k.tx, ty: k.ty, vx: k.vx, vy: k.vy, heading: k.heading, snapAt: k.snapAt } }, char: [c.x, c.y], pet: [p.x, p.y], kart: [k.x, k.y, k.drawHeading] });
  }
  // The pure carried point and ease helpers again, through the scene's own call.
  writeJson(join(OUT, 'interp.json'), {
    meta: { source: 'OfficeScene.update / interpolateKarts run from their own source; k = the drawn x of a pawn that stood at 0 with target 1' },
    k: kTable,
    trace,
  });
  realLog('[pa-motion] interp.json', kTable.length, trace.length);
}

/* ============================================================================================ loop.json ================= */
type Ev = { at: number; ev: any };
const camSnap = (S: any) => {
  const cam = S.cameras.main;
  return { zoom: cam.zoom, scrollX: cam.scrollX, scrollY: cam.scrollY, baseZoom: S.baseZoom, driveZoom: S.driveZoom, driveSpeed: S.driveSpeed, detached: S.cameraFollowDetached, detachAt: S.cameraDetachAt, wasDriving: S.wasDriving,
    bounds: cam.useBounds ? { x: cam._bounds.x, y: cam._bounds.y, width: cam._bounds.width, height: cam._bounds.height } : null };
};
const entSnap = (S: any) => {
  const chars: any = {};
  for (const [id, c] of S.characters) chars[id] = { x: c.x ?? null, y: c.y ?? null, tx: c.tx, ty: c.ty, frame: c.frame ?? null, animTimer: c.animTimer ?? null, animPose: c.animPose ?? null, matrixEffect: c.matrixEffect ?? null, matrixEffectTimer: c.matrixEffectTimer ?? null };
  const pets: any = {};
  for (const [id, p] of S.pets) pets[id] = { x: p.x ?? null, y: p.y ?? null };
  const karts: any = {};
  for (const [id, k] of S.karts) karts[id] = { x: k.x ?? null, y: k.y ?? null, drawHeading: k.drawHeading ?? null };
  return { chars, pets, karts };
};

function applyEvent(S: any, at: number, ev: any): () => void {
  let after: () => void = noop;
  switch (ev.kind) {
    case 'layout': S.fitCamera(ev.cols * 16, ev.rows * 16); break;
    case 'patch': {
      for (const c of ev.chars ?? []) {
        let rc = S.characters.get(c.id);
        if (!rc) { rc = {}; S.characters.set(c.id, rc); }
        S.applyChar(rc, { x: c.x, y: c.y, dir: 0, state: c.state ?? 'idle', pose: c.pose ?? 'idle', skin: c.skin ?? 'char_0', matrixEffect: c.matrixEffect ?? '', matrixEffectTimer: c.matrixEffectTimer ?? 0, bubble: c.bubble ?? '' });
      }
      for (const p of ev.pets ?? []) {
        let rp = S.pets.get(p.id);
        if (!rp) { rp = {}; S.pets.set(p.id, rp); }
        rp.tx = p.x; rp.ty = p.y;
      }
      for (const k of ev.karts ?? []) {
        let rk = S.karts.get(k.id);
        if (!rk) { rk = {}; S.karts.set(k.id, rk); }
        CLOCK_NOW = at;
        // applyKart stamps `snapAt = performance.now()`; the sliced method reads the global `performance`, which the
        // harness points at the harness clock for the duration of the call.
        withPerformance(() => S.applyKart(rk, { x: k.x, y: k.y, vx: k.vx, vy: k.vy, heading: k.heading, driverId: k.driverId }));
      }
      for (const id of ev.removeChars ?? []) S.characters.delete(id);
      for (const id of ev.removeKarts ?? []) S.karts.delete(id);
      after = () => S.wake(); // every room.onStateChange
      break;
    }
    case 'me': S.myPlayerId = ev.id; break;
    case 'setFollow': S.cameraFollowEnabled = ev.enabled; S.cameraFollowDetached = false; S.cameraDetachAt = null; break; // OfficeScene.ts:4889-4893
    case 'input': after = () => S.wake(true); break;
    case 'wake': after = () => S.wake(); break;
    // Phaser's own focus/visibility handlers (TimeStep.focus/pause/resume) are deliberately NOT replayed here: after a wake they
    // make `resetDelta` move lastTime to the instant of the wake tick, so that tick's raw delta is 0 and the smoothed delta dips by
    // a tenth for ten frames (DEV-MOTION-1). smoother.json covers those calls on their own; this trace covers the scene's wake rules.
    case 'hidden': S.sleepLoop(); break; // visibilitychange -> sleepLoop
    case 'visible': after = () => S.wake(); break; // visibilitychange -> wake
    case 'focus': after = () => S.wake(); break; // window focus -> wake
    case 'blur': S.ts.blur(); break;
    case 'flags': Object.assign(S.flags, ev.flags); if ('tooltip' in ev) S.tip = ev.tooltip ? { style: { display: 'block' } } : null; if ('bubbleUntil' in ev) { S.chatBubbles = new Map(ev.bubbleUntil === null ? [] : [[1, { until: ev.bubbleUntil }]]); } break;
    case 'wheel': S.wheel({ x: ev.x, y: ev.y }, undefined, 0, ev.dy); after = () => S.wake(true); break;
    case 'drag': {
      // OfficeScene.ts:2316-2328 (pointermove while dragging): the detach once the drag is a real pan, then the scroll write.
      const cam = S.cameras.main;
      if (ev.detach && !S.cameraFollowDetached) { S.cameraFollowDetached = true; S.cameraDetachAt = S.playerPosition(S.myPlayerId); }
      cam.scrollX -= ev.dx / cam.zoom;
      cam.scrollY -= ev.dy / cam.zoom;
      after = () => S.wake(true); // window pointerdown woke the loop; the drag itself is canvas pointer moves
      break;
    }
    case 'resize': {
      S.scale.width = ev.w; S.scale.height = ev.h;
      S.cameras.main.setSize(ev.w, ev.h); // CameraManager.resize
      S.applyCameraBounds(); // the Scale RESIZE listener, OfficeScene.ts:2810-2813
      after = () => S.wake(true);
      break;
    }
    default: throw new Error(`unknown event ${ev.kind}`);
  }
  return after;
}

const realPerf = Object.getOwnPropertyDescriptor(globalThis, 'performance');
function withPerformance<T>(f: () => T): T {
  Object.defineProperty(globalThis, 'performance', { value: { now: () => CLOCK_NOW }, configurable: true, writable: true });
  try { return f(); } finally { if (realPerf) Object.defineProperty(globalThis, 'performance', realPerf); }
}

function runScenario(sc: any): any {
  const S = makeScene(sc);
  const log: any[] = [];
  const t0 = sc.t0 ?? 1000;
  CLOCK_NOW = t0;
  S.ts.start((time: number, delta: number) => {
    S.time.now = time;
    const syncBefore = S.counters.sync, ovBefore = S.counters.overlay;
    S.update(time, delta);
    const cam = S.cameras.main;
    const afterUpdate = camSnap(S);
    cam.preRender(); // Phaser renders after every update, idle-returned or not
    log.push({ k: 'frame', t: time, delta, idleFrames: S.idleFrames, wasBusy: S.wasBusy, asleep: S.loopAsleep, synced: S.counters.sync > syncBefore, overlay: S.counters.overlay > ovBefore,
      cam: afterUpdate, rendered: { scrollX: cam.scrollX, scrollY: cam.scrollY, zoom: cam.zoom }, ...entSnap(S) });
  });
  // The first rAF is one step after start; frame j is due at anchor + j*STEP (the same expression the Rust
  // GameClock evaluates, so the wall times of the two sides are bit-identical).
  let j = 0;
  let anchor = t0 + STEP;
  let evI = 0;
  const events: Ev[] = [...sc.events].sort((a, b) => a.at - b.at);
  const end = sc.end;
  for (;;) {
    const nextEv = evI < events.length ? events[evI].at : Infinity;
    const nextFrame = S.ts.running ? anchor + j * STEP : Infinity;
    if (nextFrame <= end && nextFrame < nextEv) {
      CLOCK_NOW = nextFrame;
      S.ts.step(nextFrame);
      j++;
    } else if (nextEv <= end) {
      const e = events[evI++];
      CLOCK_NOW = e.at;
      const wasRunning = S.ts.running;
      const after = applyEvent(S, e.at, e.ev);
      // The event line carries the camera as the event left it, BEFORE the wake it causes ticks a frame.
      log.push({ k: 'event', at: e.at, ev: e.ev, cam: camSnap(S) });
      after();
      if (!wasRunning && S.ts.running) {
        // loop.wake() ticked at once (that frame is already logged, after its event line).
        anchor = e.at;
        j = 1;
      }
    } else break;
  }
  return { name: sc.name, setup: { view: sc.view, skins: sc.skins ?? {}, sheetColumns: sc.sheetColumns ?? 7, me: sc.me ?? null, follow: sc.follow !== false, t0 }, log };
}

/* ---- scenario builders ---- */
const ev = (at: number, e: any): Ev => ({ at, ev: e });
const frameTimes = (t0: number, n: number) => Array.from({ length: n }, (_, i) => t0 + (i + 1) * STEP);

function scWalkTypeSit(): any {
  // trace 1: the character clock for walk / typing / coffee / sit, with a custom spec that gives typing 4 frames
  const spec = { frame: { w: 16, h: 32 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }, { name: 'typing', frames: 4, play: 'loop' }, { name: 'reading', frames: 2, play: 'loop' }, { name: 'coffee', frames: 5, play: 'loop' }, { name: 'sit', frames: 2, play: 'loop' }] };
  const events: Ev[] = [ev(1000, { kind: 'layout', cols: 56, rows: 57 }), ev(1000, { kind: 'me', id: 1 })];
  events.push(ev(1001, { kind: 'patch', chars: [{ id: 1, x: 100, y: 100, pose: 'idle', skin: 'custom' }, { id: 2, x: 300, y: 200, pose: 'typing', skin: 'char_0' }, { id: 3, x: 420, y: 220, pose: 'coffee', skin: 'custom' }] }));
  let t = 1100;
  const poses = ['walk', 'walk', 'typing', 'reading', 'coffee', 'sit', 'walk', 'typing', 'idle', 'drink'];
  for (let i = 0; i < 30; i++) {
    t += pick([180, 300, 420, 640]);
    events.push(ev(t, { kind: 'patch', chars: [{ id: 1, x: 100 + i * 12, y: 100 + (i % 5) * 7, pose: poses[i % poses.length], skin: 'custom' }, { id: 2, x: 300, y: 200, pose: i % 7 === 3 ? 'reading' : 'typing', skin: 'char_0' }] }));
  }
  return { name: 'trace1-char-clock', view: { w: 1400, h: 813 }, skins: { custom: spec, char_0: null }, me: 1, events, end: t + 2500 };
}

function scWarp(): any {
  const events: Ev[] = [ev(1000, { kind: 'layout', cols: 40, rows: 30 }), ev(1000, { kind: 'me', id: 1 })];
  events.push(ev(1001, { kind: 'patch', chars: [{ id: 1, x: 100, y: 100, pose: 'idle' }, { id: 2, x: 200, y: 100, pose: 'idle' }] }));
  // trace 2: despawn -> spawn without an empty phase, a spawn that continues, a plain spawn from null, an effect ended early
  events.push(ev(1200, { kind: 'patch', chars: [{ id: 1, x: 100, y: 100, pose: 'idle', matrixEffect: 'despawn', matrixEffectTimer: 0.0 }] }));
  events.push(ev(1450, { kind: 'patch', chars: [{ id: 1, x: 100, y: 100, pose: 'idle', matrixEffect: 'despawn', matrixEffectTimer: 0.25 }] }));
  events.push(ev(1700, { kind: 'patch', chars: [{ id: 1, x: 240, y: 140, pose: 'idle', matrixEffect: 'spawn', matrixEffectTimer: 0.0 }] }));
  events.push(ev(1850, { kind: 'patch', chars: [{ id: 1, x: 240, y: 140, pose: 'idle', matrixEffect: 'spawn', matrixEffectTimer: 0.15 }] }));
  events.push(ev(2300, { kind: 'patch', chars: [{ id: 1, x: 240, y: 140, pose: 'idle', matrixEffect: '', matrixEffectTimer: 0.7 }] }));
  events.push(ev(2600, { kind: 'patch', chars: [{ id: 2, x: 200, y: 100, pose: 'idle', matrixEffect: 'spawn', matrixEffectTimer: 0.3 }] }));
  events.push(ev(2700, { kind: 'patch', chars: [{ id: 2, x: 200, y: 100, pose: 'idle', matrixEffect: 'despawn', matrixEffectTimer: 0.1 }, { id: 1, x: 240, y: 140, pose: 'walk' }] }));
  events.push(ev(3300, { kind: 'patch', chars: [{ id: 2, x: 200, y: 100, pose: 'idle', matrixEffect: '', matrixEffectTimer: 0 }] }));
  return { name: 'trace2-warp-reseed', view: { w: 1400, h: 813 }, skins: { char_0: null }, me: 1, events, end: 5200 };
}

function scIdle(): any {
  // trace 5: scripted busy/idle booleans -> (idleFrames, asleep) per frame; grace 6, sleep at 120, every wake source
  const events: Ev[] = [ev(1000, { kind: 'layout', cols: 30, rows: 20 }), ev(1000, { kind: 'me', id: 1 })];
  events.push(ev(1001, { kind: 'patch', chars: [{ id: 1, x: 64, y: 64, pose: 'idle' }] }));
  // a busy stretch, then still: grace 6, sleep after 120
  events.push(ev(1050, { kind: 'flags', flags: { racePhase: 1 } }));
  events.push(ev(1450, { kind: 'flags', flags: { racePhase: 0 } }));
  // the world is asleep by ~3.6 s; a state patch wakes it (and does not hold it open)
  events.push(ev(5200, { kind: 'patch', chars: [{ id: 1, x: 64, y: 64, pose: 'idle' }] }));
  // a patch while idle-but-awake (does not reset idleFrames), then real input (does)
  events.push(ev(5270, { kind: 'patch', chars: [{ id: 1, x: 64, y: 64, pose: 'idle' }] }));
  events.push(ev(5330, { kind: 'input' }));
  events.push(ev(5340, { kind: 'wake' }));
  // sleep again, then the individual wake sources: focus, visibility, resize, wheel, pointer
  events.push(ev(9000, { kind: 'focus' }));
  events.push(ev(12000, { kind: 'hidden' }));
  events.push(ev(12500, { kind: 'visible' }));
  events.push(ev(16000, { kind: 'resize', w: 1000, h: 700 }));
  events.push(ev(20000, { kind: 'wheel', x: 300, y: 300, dy: -1 }));
  events.push(ev(24000, { kind: 'input' }));
  // every sceneBusy clause in turn, one at a time, each with the world otherwise still
  let t = 28000;
  const busyClauses: any[] = [
    { flags: { furn: true } }, { flags: { tv: true } }, { tooltip: true }, { bubbleUntil: 1e9 },
  ];
  for (const c of busyClauses) {
    events.push(ev(t, { kind: 'input' }));
    events.push(ev(t + 5, { kind: 'flags', ...(c.flags ? { flags: c.flags } : {}), ...('tooltip' in c ? { tooltip: c.tooltip } : {}), ...('bubbleUntil' in c ? { bubbleUntil: c.bubbleUntil } : {}) }));
    t += 800;
    events.push(ev(t, { kind: 'flags', flags: { furn: false, tv: false }, tooltip: false, bubbleUntil: null }));
    t += 3500;
  }
  // a bubble that expires: the frame time passes `until`
  events.push(ev(t, { kind: 'input' }));
  events.push(ev(t + 5, { kind: 'flags', bubbleUntil: t + 700 }));
  t += 4500;
  // a character with a bubble type, a matrix effect, a typing pose, a displaced pose, then still
  events.push(ev(t, { kind: 'patch', chars: [{ id: 1, x: 64, y: 64, pose: 'idle', bubble: 'permission' }] }));
  events.push(ev(t + 500, { kind: 'patch', chars: [{ id: 1, x: 64, y: 64, pose: 'idle', bubble: '' }] }));
  t += 4200;
  events.push(ev(t, { kind: 'patch', chars: [{ id: 1, x: 64, y: 64, pose: 'typing' }] }));
  events.push(ev(t + 700, { kind: 'patch', chars: [{ id: 1, x: 64, y: 64, pose: 'idle' }] }));
  t += 4200;
  events.push(ev(t, { kind: 'patch', chars: [{ id: 1, x: 300, y: 64, pose: 'idle' }] }));
  t += 6000;
  // a kart that only TURNS keeps the loop busy; so does a pet that is displaced
  events.push(ev(t, { kind: 'patch', karts: [{ id: 1, x: 100, y: 100, vx: 0, vy: 0, heading: 0, driverId: 0 }], pets: [{ id: 1, x: 10, y: 10 }] }));
  t += 4500;
  events.push(ev(t, { kind: 'patch', karts: [{ id: 1, x: 100, y: 100, vx: 0, vy: 0, heading: 150, driverId: 0 }] }));
  t += 6000;
  events.push(ev(t, { kind: 'patch', pets: [{ id: 1, x: 90, y: 60 }] }));
  t += 6000;
  return { name: 'trace5-idle-machine', view: { w: 1400, h: 813 }, skins: { char_0: null }, me: 1, events, end: t };
}

function scFollow(): any {
  const events: Ev[] = [ev(900, { kind: 'layout', cols: 100, rows: 100 }), ev(900, { kind: 'me', id: 1 })];
  events.push(ev(901, { kind: 'patch', chars: [{ id: 1, x: 800, y: 800, pose: 'idle' }] }));
  let t = 1000;
  // walk, zoom at a pointer while following, detach by a drag, move 0.3 px (stays detached), move 2 px (re-attaches)
  for (let i = 0; i < 20; i++) { t += 100; events.push(ev(t, { kind: 'patch', chars: [{ id: 1, x: 800 + i * 9, y: 800 + i * 4, pose: 'walk' }] })); }
  events.push(ev(t + 40, { kind: 'wheel', x: 300, y: 200, dy: -1 }));
  events.push(ev(t + 140, { kind: 'wheel', x: 1100, y: 600, dy: 1 }));
  events.push(ev(t + 240, { kind: 'wheel', x: 700, y: 400, dy: 0 })); // a horizontal-only wheel: TS zooms in (DEV-24: native does not)
  t += 2500;
  events.push(ev(t, { kind: 'drag', dx: 120, dy: 60, detach: true }));
  events.push(ev(t + 40, { kind: 'drag', dx: 60, dy: 30, detach: false }));
  t += 1500;
  events.push(ev(t, { kind: 'patch', chars: [{ id: 1, x: 980.2, y: 884.2, pose: 'idle' }] }));
  t += 1500;
  events.push(ev(t, { kind: 'drag', dx: -300, dy: -300, detach: true }));
  t += 500;
  events.push(ev(t, { kind: 'patch', chars: [{ id: 1, x: 1020, y: 900, pose: 'walk' }] }));
  t += 1500;
  // pan far outside the map: the clamp happens at render time
  events.push(ev(t, { kind: 'drag', dx: 9000, dy: 9000, detach: true }));
  t += 600;
  events.push(ev(t, { kind: 'setFollow', enabled: false }));
  events.push(ev(t + 100, { kind: 'patch', chars: [{ id: 1, x: 1100, y: 1000, pose: 'walk' }] }));
  events.push(ev(t + 1500, { kind: 'wheel', x: 100, y: 100, dy: -1 }));
  events.push(ev(t + 1600, { kind: 'drag', dx: 50, dy: 50, detach: false }));
  t += 2500;
  events.push(ev(t, { kind: 'setFollow', enabled: true }));
  t += 1500;
  // zoom all the way out and in: floor minZoom(), ceiling 14, nothing happens at the limits
  for (let i = 0; i < 40; i++) { t += 30; events.push(ev(t, { kind: 'wheel', x: 600 + i * 3, y: 300, dy: 1 })); }
  t += 800;
  for (let i = 0; i < 70; i++) { t += 30; events.push(ev(t, { kind: 'wheel', x: 600, y: 300 + i, dy: -3 })); }
  t += 800;
  // window resize while zoomed
  events.push(ev(t, { kind: 'resize', w: 1000, h: 600 }));
  events.push(ev(t + 700, { kind: 'resize', w: 2560, h: 1440 }));
  t += 1500;
  // a smaller map re-pushed live: zoom and position are kept, only the bounds follow
  events.push(ev(t, { kind: 'layout', cols: 30, rows: 20 }));
  t += 1500;
  // no known player: the camera stays where it is
  events.push(ev(t, { kind: 'me', id: null }));
  events.push(ev(t + 300, { kind: 'patch', chars: [{ id: 1, x: 100, y: 100, pose: 'walk' }] }));
  return { name: 'camera-follow-wheel-drag', view: { w: 1400, h: 813 }, skins: { char_0: null }, me: 1, events, end: t + 2500 };
}

function scDrive(): any {
  const events: Ev[] = [ev(900, { kind: 'layout', cols: 168, rows: 104 }), ev(900, { kind: 'me', id: 7 })];
  events.push(ev(901, { kind: 'patch', chars: [{ id: 7, x: 400, y: 800, pose: 'idle' }], karts: [{ id: 1, x: 420, y: 800, vx: 0, vy: 0, heading: 0, driverId: 0 }] }));
  let t = 1000;
  // board, accelerate with 20 Hz patches, corner, drag while driving (cannot detach), stop, leave
  events.push(ev(t, { kind: 'patch', karts: [{ id: 1, x: 420, y: 800, vx: 0, vy: 0, heading: 0, driverId: 7 }] }));
  let x = 420, y = 800, h = 0, v = 0;
  for (let i = 0; i < 90; i++) {
    t += 50;
    v = Math.min(320, v + 40);
    h += i > 40 && i < 70 ? 0.09 : 0;
    x += Math.cos(h) * v * 0.05; y += Math.sin(h) * v * 0.05;
    events.push(ev(t, { kind: 'patch', karts: [{ id: 1, x, y, vx: Math.cos(h) * v, vy: Math.sin(h) * v, heading: Math.round(h * 100), driverId: 7 }] }));
    if (i === 30) events.push(ev(t + 10, { kind: 'drag', dx: 200, dy: 100, detach: true }));
    if (i === 33) events.push(ev(t + 10, { kind: 'wheel', x: 500, y: 300, dy: 1 }));
  }
  for (let i = 0; i < 30; i++) { t += 50; v = Math.max(0, v - 60); x += Math.cos(h) * v * 0.05; y += Math.sin(h) * v * 0.05; events.push(ev(t, { kind: 'patch', karts: [{ id: 1, x, y, vx: Math.cos(h) * v, vy: Math.sin(h) * v, heading: Math.round(h * 100), driverId: 7 }] })); }
  t += 300;
  events.push(ev(t, { kind: 'patch', karts: [{ id: 1, x, y, vx: 0, vy: 0, heading: Math.round(h * 100), driverId: 0 }], chars: [{ id: 7, x: x + 8, y, pose: 'idle' }] }));
  return { name: 'drive-camera', view: { w: 1400, h: 813 }, skins: { char_0: null }, me: 7, events, end: t + 4000 };
}

function scKarts(): any {
  const events: Ev[] = [ev(900, { kind: 'layout', cols: 128, rows: 88 }), ev(900, { kind: 'me', id: 1 })];
  events.push(ev(901, { kind: 'patch', chars: [{ id: 1, x: 100, y: 100, pose: 'idle' }], pets: [{ id: 1, x: 60, y: 60 }, { id: 2, x: 90, y: 40 }], karts: [{ id: 1, x: 500, y: 500, vx: 0, vy: 0, heading: 300, driverId: 0 }, { id: 2, x: 600, y: 520, vx: 0, vy: 0, heading: -300, driverId: 0 }] }));
  let t = 1000;
  const rr = lcg(0xabc);
  for (let i = 0; i < 80; i++) {
    t += pick([50, 50, 50, 70, 33]);
    const karts = [1, 2].map((id) => ({ id, x: 500 + i * 6 * id + Math.round(rr() * 4), y: 500 + Math.sin(i / 7) * 40 * id, vx: 120 * id, vy: Math.cos(i / 7) * 40 * id, heading: Math.round(Math.sin(i / 11) * 314), driverId: 0 }));
    // the third kart never moves but is restated every patch (a repeated position)
    karts.push({ id: 3, x: 900, y: 900, vx: 0, vy: 0, heading: 0, driverId: 0 });
    events.push(ev(t, { kind: 'patch', karts, pets: i % 9 === 0 ? [{ id: 1, x: 60 + i, y: 60 }, { id: 2, x: 90, y: 40 + i }] : undefined, chars: i % 13 === 0 ? [{ id: 1, x: 100 + i * 3, y: 100, pose: 'walk' }] : undefined }));
  }
  // a late patch: the carry is capped at one patch interval
  t += 900;
  events.push(ev(t, { kind: 'flags', flags: { racePhase: 2 } }));
  t += 1500;
  events.push(ev(t, { kind: 'flags', flags: { racePhase: 0 } }));
  return { name: 'kart-pet-interpolation', view: { w: 1400, h: 813 }, skins: { char_0: null }, me: 1, events, end: t + 3000 };
}

const scenarios = [scWalkTypeSit(), scWarp(), scIdle(), scFollow(), scDrive(), scKarts()].map(runScenario);
writeJson(join(OUT, 'loop.json'), {
  meta: {
    source: 'OfficeScene.update and the methods it calls, sliced from OfficeScene.ts; Phaser 4.2.1 TimeStep/Camera/BaseCamera; rAF frames at wake + j*1000/60',
    step: STEP,
    note: 'log entries are in the order a replay must apply them: an event is applied, then the frames that follow it. A frame logged right after a wake event is the immediate tick of loop.wake().',
  },
  scenarios,
}, false);
for (const s of scenarios) realLog('[pa-motion] loop.json', s.name, s.log.length, 'entries', s.log.filter((e: any) => e.k === 'frame').length, 'frames');
