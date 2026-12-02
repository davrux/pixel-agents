/**
 * Golden tables for pa-scene, generated from the unchanged TypeScript original:
 *
 *   crates/pa-scene/tests/fixtures/input.json     scripted pointer / wheel / key sequences against a recorded map:
 *                                                 the room messages sent (type and payload, in order) and the state after
 *                                                 every event (selection, hover, camera, detach, arrival pick) -- scene.md 8.2 fixtures 3, 4, 10
 *   crates/pa-scene/tests/fixtures/hit.json       character and kart hit tests over grids of points (fixture 5)
 *   crates/pa-scene/tests/fixtures/mirror.json    applyChar / applyPet / applyKart conversions and the chime edges (fixtures 1, 6, 11)
 *   crates/pa-scene/tests/fixtures/overlay.json   tooltip, bubbles, kart prompt, race model (fixtures 6, 7)
 *   crates/pa-scene/tests/fixtures/calls.json     the conference and meeting-area state machines (3.25)
 *
 * Nothing is re-implemented where it can be run. `setupInput`, `setupKeyboardMovement`, `hitTest`, `kartHitTest`,
 * `isSeatTile`, `actionAt`, `applianceAt`, `rebuildFurniture`, `applyChar`, `applyKart`, `applyPet`, `checkSounds`, `raceModel`,
 * `updateTooltip`, `showBubble`, `updateChatBubbles`, `updateKartPrompt`, `toggleConference` and the meeting-area handlers are SLICED
 * OUT of OfficeScene's own source (tools/lib/extract.mts: the bytes that run are the original's bytes, types stripped) and run
 * against a fake `this`, the REAL Phaser 4.2.1 Camera, the real shared modules and the recorded maps and catalog of
 * native/fixtures/inputs. The `window` / `document` / `performance` the closures read are fakes that the harness drives.
 * Needs no server. Run through native/oracle/pa-scene/gen.sh (the working directory must be server/ so tsx resolves).
 */
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { extractConst, extractFn, extractMethod, sliceFunction } from '../../tools/lib/extract.mts';
import { FIXTURES, NATIVE, REPO, lcg, log, writeJson } from '../../tools/lib/env.mts';

const OUT = join(NATIVE, 'crates', 'pa-scene', 'tests', 'fixtures');
const CLIENT = join(REPO, 'client', 'src');
const SCENE = join(CLIENT, 'scenes', 'OfficeScene.ts');
const PHASER = join(REPO, 'node_modules/.pnpm/phaser@4.2.1/node_modules/phaser/src');
const req = createRequire(join(REPO, 'package.json'));

/* ---------------------------------------------------------------- browser globals Phaser's modules touch at load time ---- */
const noop = () => {};
let CLOCK = 0; // what `performance.now()` answers: the harness owns the clock
const g = globalThis as any;
const canvasCtx = () => ({ fillRect: noop, getImageData: () => ({ data: [0, 0, 0, 0] }), drawImage: noop, clearRect: noop, putImageData: noop, createImageData: () => ({ data: [0, 0, 0, 0] }) });
const el = () => ({ getContext: canvasCtx, style: {}, addEventListener: noop, appendChild: noop, setAttribute: noop, canvas: {} });
const win: any = { performance: { now: () => CLOCK }, addEventListener: noop, devicePixelRatio: 1, matchMedia: () => ({ matches: false }), location: { search: '' } };
g.window = win;
g.document = { createElement: el, documentElement: { style: {} }, body: { appendChild: noop }, addEventListener: noop, getElementById: () => null };
Object.defineProperty(g, 'navigator', { value: { userAgent: 'node', platform: 'x', maxTouchPoints: 0, vendor: '' }, configurable: true });
for (const n of ['Image', 'HTMLElement', 'HTMLCanvasElement', 'WebGLRenderingContext', 'AudioContext']) g[n] = class {};

const Camera = req(join(PHASER, 'cameras/2d/Camera.js'));
const PhaserClamp = req(join(PHASER, 'math/Clamp.js'));

const imp = async (p: string): Promise<any> => import(pathToFileURL(p).href);
const driveCamera = await imp(join(CLIENT, 'render/driveCamera.ts'));
const kartMotion = await imp(join(CLIENT, 'render/kartMotion.ts'));
const cadence = await imp(join(REPO, 'shared/src/office/poseCadence.ts'));
const poseFrames = await imp(join(REPO, 'shared/src/office/sprites/poseFrames.ts'));
const constants = await imp(join(REPO, 'shared/src/office/constants.ts'));
const types = await imp(join(REPO, 'shared/src/office/types.ts'));
const furn = await imp(join(REPO, 'shared/src/office/layout/furnitureCatalog.ts'));
const serializer = await imp(join(REPO, 'shared/src/office/layout/layoutSerializer.ts'));
const kartArt = await imp(join(REPO, 'shared/src/office/race/kartArt.ts'));
const raceState = await imp(join(REPO, 'shared/src/office/race/raceState.ts'));
const racerNames = await imp(join(REPO, 'shared/src/office/race/racerNames.ts'));
const timetracking = await imp(join(REPO, 'shared/src/timetracking.ts'));
const protocol = await imp(join(REPO, 'shared/src/protocol.ts'));
const tvScreen = await imp(join(REPO, 'shared/src/office/tvScreen.ts'));
const raceHud = await imp(join(CLIENT, 'ui/raceHud.ts'));

const realLog = console.log;
console.log = () => {};
console.warn = () => {};

const rnd = lcg(0x5ce4e);
const pick = <T,>(xs: T[]): T => xs[Math.floor(rnd() * xs.length)];

const readFixture = (rel: string): any => JSON.parse(readFileSync(join(FIXTURES, rel), 'utf8'));
const assets = readFixture('inputs/furnitureAssets.json');
if (!furn.buildDynamicCatalog({ catalog: assets.catalog, spriteRefs: assets.spriteRefs })) throw new Error('catalog');
const LAYOUTS: Record<string, any> = {
  uponu: readFixture('inputs/layout-uponu.json'),
  raceway: readFixture('inputs/layout-raceway.json'),
};

/* ---------------------------------------------------------------- the scene's own helpers, sliced ----------------------- */
const REPORTED: string[] = [];
const SYNCED_DIRS = new Set<number>(Object.values(types.Direction) as number[]);
const syncedDir = extractFn(SCENE, 'syncedDir', { SYNCED_DIRS, Direction: types.Direction, reportStateMismatch: (s: string) => REPORTED.push(s) }).fn;

type Skin = { w: number; h: number };
let CURRENT: { skins: Record<string, Skin>; viewer: string; sounds: string[]; statuses: string[] } = { skins: {}, viewer: '', sounds: [], statuses: [] };
const SENT: Array<{ type: string; payload: unknown }> = [];

/** Document / window fakes: the keyboard closures register on `window` and read `document.activeElement`. */
const HANDLERS: Record<string, Array<(e: any) => void>> = {};
const fakeWindow = { addEventListener: (t: string, f: (e: any) => void) => ((HANDLERS[t] ??= []).push(f)) };
const fakeEl = () => { const e: any = { style: {}, textContent: '', innerHTML: '', className: '', remove() { e.removed = true; }, appendChild: noop }; return e; };
const fakeDocument: any = { activeElement: { tagName: 'BODY' }, body: { appendChild: noop }, getElementById: () => null, createElement: () => fakeEl() };

const SCOPE: Record<string, unknown> = {
  ...constants,
  ...driveCamera,
  ...kartMotion,
  Phaser: { Math: { Clamp: PhaserClamp } },
  Direction: types.Direction,
  CharacterState: types.CharacterState,
  ControllerKind: types.ControllerKind,
  TILE_SIZE: types.TILE_SIZE,
  entryFor: furn.entryFor,
  effectiveAction: furn.effectiveAction,
  isClickAction: furn.isClickAction,
  resolveBackgroundTiles: furn.resolveBackgroundTiles,
  resolveCanSitOn: furn.resolveCanSitOn,
  resolveOnState: furn.resolveOnState,
  catalogSize: furn.catalogSize,
  getCatalogEntry: furn.getCatalogEntry,
  layoutToFurnitureInstances: serializer.layoutToFurnitureInstances,
  tvScreenKey: tvScreen.tvScreenKey,
  tvScreenWorldRect: tvScreen.tvScreenWorldRect,
  vehicleArt: kartArt.vehicleArt,
  RACE_GREEN_MS: raceState.RACE_GREEN_MS,
  RACE_DIFFICULTIES: racerNames.RACE_DIFFICULTIES,
  racePhaseOf: raceHud.racePhaseOf,
  WORK_STATUS_ICON: timetracking.WORK_STATUS_ICON,
  WORK_STATUS_LABEL: timetracking.WORK_STATUS_LABEL,
  conferenceLabel: protocol.conferenceLabel,
  poseFrameMs: cadence.poseFrameMs,
  posePlaybackLength: poseFrames.posePlaybackLength,
  syncedDir,
  window: fakeWindow,
  document: fakeDocument,
  performance: { now: () => CLOCK },
  unlockAudio: noop,
  setStatus: (t: string) => CURRENT.statuses.push(t),
  currentZone: () => 'uponu',
  getCharacterSize: (skin: string) => CURRENT.skins[skin] ?? CURRENT.skins[Object.keys(CURRENT.skins)[0]] ?? { w: 16, h: 32 },
  getSkinSpec: () => undefined,
  sheetColumns: () => 7,
  playDoneSound: () => CURRENT.sounds.push('done'),
  playPermissionSound: () => CURRENT.sounds.push('permission'),
  confirmDialog: async () => true,
  esc: (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!),
  fuelColor: (ratio: number) => (ratio >= constants.TOKEN_CRITICAL_THRESHOLD ? constants.FUEL_COLOR_CRITICAL : ratio >= constants.TOKEN_DANGER_THRESHOLD ? constants.FUEL_COLOR_DANGER : ratio >= constants.TOKEN_WARN_THRESHOLD ? constants.FUEL_COLOR_WARN : constants.FUEL_COLOR_OK),
  CLICK_DRIFT_PX: 10,
  ...Object.fromEntries(['DEFAULT_ZOOM', 'OVERLAY_INTERVAL_MS'].map((k) => [k, extractConst(SCENE, k)])),
};

const METHOD_NAMES = [
  'setupInput', 'setupKeyboardMovement', 'setupWorldClickFocusRelease', 'hitTest', 'kartHitTest', 'isSeatTile', 'actionAt', 'applianceAt',
  'playerPosition', 'myKart', 'drivePose', 'minZoom', 'applyZoom', 'applyCameraBounds', 'fitCamera', 'rebuildFurniture', 'tvTargets',
  'applyChar', 'applyKart', 'applyPet', 'checkSounds', 'raceModel', 'characterLabel', 'updateTooltip', 'showBubble', 'bubbleAnchorPoint',
  'updateChatBubbles', 'onFurnitureSay', 'onChat', 'updateKartPrompt', 'viewCam', 'toggleConference', 'leaveConferenceLocal',
  'onConferenceMembers', 'onMeetingAreaMembers', 'meetingRoomNameAt', 'joinMeetingAreaVideo', 'leaveMeetingAreaLocal', 'onConferenceToken',
  'onMeetingAreaToken', 'refreshCallBar', 'racePhaseIndex', 'toggleSound', 'updateNameLabels',
];
const esbuild = createRequire(createRequire(join(REPO, 'server', 'package.json')).resolve('tsx'))('esbuild');
/** `extractMethod` drops the `async` modifier; an async method keeps it here (the bytes that run are still the original's). */
function extractAsyncMethod(name: string): (...a: any[]) => any {
  const src = readFileSync(SCENE, 'utf8');
  const m = new RegExp(`\\n  (?:(?:private|public|protected|static)\\s+)*async\\s+${name}\\s*\\(`).exec(src);
  if (!m) throw new Error(`async method ${name} not found`);
  const rewritten = `async function ${name}(${src.slice(m.index + m[0].length)}`;
  const text = 'async ' + sliceFunction(`data:${name}`, name, rewritten);
  const js = esbuild.transformSync(text, { loader: 'ts', target: 'es2022' }).code as string;
  const keys = Object.keys(SCOPE);
  return new Function(...keys, `${js}\nreturn ${name};`)(...keys.map((k) => SCOPE[k]));
}
const ASYNC_METHODS = new Set(['toggleConference']);
const METHODS: Record<string, (...a: any[]) => any> = {};
for (const m of METHOD_NAMES) METHODS[m] = ASYNC_METHODS.has(m) ? extractAsyncMethod(m) : extractMethod(SCENE, m, SCOPE).fn;

/** A DOM element double: style bag, text and html. */
const domEl = () => {
  const e: any = { style: {}, textContent: '', innerHTML: '', className: '', removed: false, remove() { e.removed = true; }, appendChild: noop };
  return e;
};

/** One fake OfficeScene: the fields the sliced methods read, the real Phaser camera. */
function makeScene(sc: any) {
  const layout = LAYOUTS[sc.map];
  const cam = new Camera(0, 0, sc.view.w, sc.view.h);
  CURRENT = { skins: sc.skins ?? {}, viewer: sc.viewer ?? '', sounds: [], statuses: [] };
  for (const k of Object.keys(HANDLERS)) delete HANDLERS[k];
  fakeDocument.activeElement = { tagName: 'BODY' };
  const S: any = {
    room: { send: (type: string, payload?: unknown) => SENT.push({ type, payload: payload === undefined ? null : JSON.parse(JSON.stringify(payload)) }), state: { race: sc.race ?? {}, furnitureOn: sc.on ?? [] } },
    os: { getLayout: () => layout },
    cameras: { main: cam },
    scale: { width: sc.view.w, height: sc.view.h },
    game: { canvas: { addEventListener: noop } },
    input: { mouse: { disableContextMenu: noop }, on: (name: string, fn: any) => ((S.handlers ??= {})[name] = fn), manager: { canvas: { style: {} } } },
    arcadeUI: { isOpen: !!sc.arcadeOpen },
    matrix: null,
    handlers: {} as Record<string, any>,
    myPlayerId: sc.me ?? null,
    characters: new Map(),
    pets: new Map(),
    karts: new Map(),
    furniturePlacements: [],
    furnitureArr: [],
    baseZoom: SCOPE.DEFAULT_ZOOM,
    driveZoom: 1,
    driveSpeed: 0,
    officeW: 0,
    officeH: 0,
    cameraInitialized: false,
    selectedId: null,
    hoveredId: null,
    arrivePickActive: false,
    pendingConference: null,
    myConference: null,
    myMeetingArea: null,
    myMeetingAreaKey: null,
    conferenceMembers: new Map(),
    meetingAreaExpanded: false,
    cameraFollowDetached: false,
    cameraDetachAt: null,
    prevState: new Map(),
    viewerUsername: sc.viewer ?? '',
    chatBubbles: new Map(),
    nameLabels: new Map(),
    kartPrompt: null,
    tip: domEl(),
    soundOn: true,
    myKartSpec: 'balanced',
    alwaysShowLabels: false,
    conf: undefined,
    confUI: { open: noop, setState: noop, close: noop },
    meetingArea: { setElsewhere: (n: string[]) => (S.elsewhere = n), setTitle: noop, setVisible: noop, setHandlers: noop, setState: noop },
    mumble: null,
    meetingConf: undefined,
    elsewhere: null,
    flags: { call: false },
    activeCall: () => (S.flags.call ? { toggleMic: () => (S.micToggles = (S.micToggles ?? 0) + 1) } : undefined),
    conferenceHandlers: () => ({}),
    meetingAreaMiniHandlers: () => ({}),
    meetingAreaFullHandlers: () => ({}),
    expandMeetingArea: noop,
    silenceRace: noop,
    syncSettingsInputs: noop,
    chat: { addChatLine: (from: string, text: string, at: unknown, ambient?: boolean) => (S.chatLines ??= []).push({ from, text, ambient: !!ambient }) },
    chatLines: [] as any[],
    tvShowing: new Map(),
  };
  for (const m of METHOD_NAMES) S[m] = (...a: any[]) => METHODS[m].apply(S, a);
  // the loading phase is over; the first layout frames the camera exactly as `onLayout` does
  S.fitCamera(layout.cols * 16, layout.rows * 16);
  S.rebuildFurniture();
  cam.preRender();
  for (const c of sc.chars ?? []) {
    S.characters.set(c.id, { id: c.id, tx: c.x, ty: c.y, x: c.x, y: c.y, state: c.state ?? 'idle', skin: c.skin ?? 'char_0', controller: c.controller ?? 1, folderName: c.folderName ?? '', agentName: c.agentName ?? '', activity: c.activity ?? '', isActive: !!c.isActive, isSubagent: !!c.isSubagent, bubbleType: c.bubbleType ?? null, voiceChannel: c.voiceChannel ?? '', workStatus: c.workStatus ?? '', inputTokens: c.inputTokens ?? 0, outputTokens: c.outputTokens ?? 0 });
  }
  for (const k of sc.karts ?? []) {
    const heading = k.heading100 / 100;
    S.karts.set(k.id, { id: k.id, tx: k.x, ty: k.y, x: k.x, y: k.y, vx: 0, vy: 0, snapAt: 0, heading, drawHeading: heading, driverId: k.driver ?? 0, ownerId: k.owner ?? 0, art: k.art ?? 0, lap: 0, gate: 0, finished: false, sliding: false, place: 0, lastLapMs: 0, bestLapMs: 0, totalMs: 0, wrongWay: false, progress: 0, item: 0, shieldTenths: 0, rescued: false });
  }
  S.setupInput();
  return S;
}

/** The real pointer fields the handlers read, from the real camera. */
function pointer(S: any, x: number, y: number, button: number, detail: number) {
  const cam = S.cameras.main;
  cam.preRender();
  const hw = cam.width / 2;
  const hh = cam.height / 2;
  return {
    x, y,
    worldX: cam.scrollX + hw + (x - hw) / cam.zoom,
    worldY: cam.scrollY + hh + (y - hh) / cam.zoom,
    event: { detail },
    leftButtonReleased: () => button === 0,
    rightButtonReleased: () => button === 2,
  };
}

function snapshot(S: any) {
  const cam = S.cameras.main;
  return {
    selectedId: S.selectedId,
    hoveredId: S.hoveredId,
    zoom: cam.zoom,
    scrollX: cam.scrollX,
    scrollY: cam.scrollY,
    detached: S.cameraFollowDetached,
    detachAt: S.cameraDetachAt,
    arrive: S.arrivePickActive,
    pending: S.pendingConference,
    cursor: S.input.manager.canvas.style.cursor ?? null,
  };
}

const flushAsync = async () => { await new Promise((r) => setImmediate(r)); };

/** Fire one scripted event at the sliced handlers. */
async function fire(S: any, ev: any): Promise<void> {
  CLOCK = ev.t;
  const key = (type: string) => ({ code: ev.code, repeat: !!ev.repeat, ctrlKey: !!ev.ctrl, metaKey: !!ev.meta, altKey: !!ev.alt, key: ev.code === 'F8' ? 'F8' : ev.code, preventDefault: noop, type });
  switch (ev.kind) {
    case 'down': S.handlers.pointerdown(pointer(S, ev.x, ev.y, ev.button ?? 0, 0)); break;
    case 'move': S.handlers.pointermove(pointer(S, ev.x, ev.y, 0, 0)); break;
    case 'up': S.handlers.pointerup(pointer(S, ev.x, ev.y, ev.button ?? 0, ev.detail ?? 0)); break;
    case 'wheel': S.handlers.wheel(pointer(S, ev.x, ev.y, 0, 0), undefined, 0, ev.dy); break;
    case 'keydown': for (const f of HANDLERS.keydown ?? []) f(key('keydown')); break;
    case 'keyup': for (const f of HANDLERS.keyup ?? []) f(key('keyup')); break;
    case 'blur': for (const f of HANDLERS.blur ?? []) f({}); break;
    case 'focus': fakeDocument.activeElement = { tagName: ev.tag ?? 'BODY', isContentEditable: !!ev.editable }; break;
    case 'arm': S.arrivePickActive = true; break;
    case 'drive': {
      // the viewer gets in (driver = me) or out of a kart
      const k = S.karts.get(ev.kart);
      k.driverId = ev.driver;
      break;
    }
    case 'call': S.flags.call = !!ev.on; break;
    default: throw new Error(`unknown event ${ev.kind}`);
  }
  await flushAsync();
}

async function runScenario(sc: any) {
  SENT.length = 0;
  const S = makeScene(sc);
  const steps: any[] = [];
  for (const ev of sc.events) {
    const before = SENT.length;
    await fire(S, ev);
    steps.push({ sent: SENT.slice(before), state: snapshot(S) });
  }
  return { ...sc, steps, statuses: CURRENT.statuses.slice() };
}

/* ============================================================================================ input.json ================ */
// Tiles of each kind, found by the scene's own queries over the recorded map.
function findTiles(map: string) {
  const S = makeScene({ map, view: { w: 1400, h: 813 }, me: 2000001 });
  const L = LAYOUTS[map];
  const seat: Array<[number, number]> = [];
  const action: Array<[number, number, string]> = [];
  const appliance: Array<[number, number]> = [];
  const floor: Array<[number, number]> = [];
  for (let r = 0; r < L.rows; r++) {
    for (let c = 0; c < L.cols; c++) {
      const a = S.actionAt(c, r);
      const ap = S.applianceAt(c, r);
      const s = S.isSeatTile(c, r);
      if (a) action.push([c, r, a.action.kind]);
      else if (ap) appliance.push([c, r]);
      else if (s) seat.push([c, r]);
      else if (L.tiles[r * L.cols + c] >= 0 && !L.tileBlocked?.[r * L.cols + c]) floor.push([c, r]);
    }
  }
  return { seat, action, appliance, floor };
}

const T = findTiles('uponu');
const px = (tile: [number, number, ...unknown[]]) => ({ x: 0, y: 0, tile });
void px;
const kinds = new Map<string, [number, number]>();
for (const [c, r, k] of T.action) if (!kinds.has(k)) kinds.set(k, [c, r]);

// screen position of a tile centre for a scene whose camera is at its initial framing
function screenOf(map: string, view: { w: number; h: number }, c: number, r: number): { x: number; y: number } {
  const S = makeScene({ map, view, me: 2000001 });
  const cam = S.cameras.main;
  const wx = c * 16 + 8;
  const wy = r * 16 + 8;
  const hw = cam.width / 2;
  const hh = cam.height / 2;
  return { x: hw + (wx - (cam.scrollX + hw)) * cam.zoom, y: hh + (wy - (cam.scrollY + hh)) * cam.zoom };
}

const VIEW = { w: 1400, h: 813 };
const scenarios: any[] = [];

{
  const me = 2000001;
  const ctile = (c: number, r: number) => screenOf('uponu', VIEW, c, r);
  const seat = T.seat[0];
  const seat2 = T.seat[Math.floor(T.seat.length / 2)];
  const floor = T.floor[0];
  const floor2 = T.floor[Math.floor(T.floor.length / 2)];
  const appliance = T.appliance[0];
  const meeting = T.action.find((a) => a[2] === 'meetingRoom');
  const other = T.action.find((a) => a[2] !== 'meetingRoom');
  const click = (t: number, p: { x: number; y: number }, extra: any = {}) => [{ kind: 'down', t, ...p, ...extra }, { kind: 'up', t: t + 40, ...p, ...extra }];
  const dbl = (t: number, p: { x: number; y: number }) => [{ kind: 'down', t, ...p }, { kind: 'up', t: t + 30, ...p, detail: 1 }, { kind: 'down', t: t + 120, ...p }, { kind: 'up', t: t + 150, ...p, detail: 2 }];
  const timed = (t: number, p: { x: number; y: number }, dx = 0) => [...click(t, p), ...click(t + 200, { x: p.x + dx, y: p.y })];
  const chars = [{ id: me, x: 6 * 16, y: 6 * 16, skin: 'char_0' }];
  const skins = { char_0: { w: 16, h: 32 } };
  const base = { map: 'uponu', view: VIEW, me, chars, skins, viewer: '' };
  const ev1: any[] = [];
  let t = 1000;
  const push = (...e: any[]) => { for (const x of e.flat()) ev1.push(x); t += 700; };
  push(click(t, ctile(floor[0], floor[1])));             // a single click on floor does nothing
  push(dbl(t, ctile(floor[0], floor[1])));               // a double click walks (detail 2)
  push(timed(t, ctile(floor2[0], floor2[1])));           // two clicks inside 350 ms and 20 px walk (timing)
  push(timed(t, ctile(floor2[0], floor2[1]), 25));       // 25 px apart: not a double click
  push(timed(t, ctile(floor2[0], floor2[1]), 20));       // exactly 20 px: a double click
  push(click(t, ctile(seat[0], seat[1])));               // a seat sits at once (the clicked tile)
  push(dbl(t, ctile(seat2[0], seat2[1])));               // the second click of a double click on a seat is swallowed
  push(click(t, ctile(appliance[0], appliance[1])));     // an appliance
  if (other) push(click(t, ctile(other[0], other[1])));  // a click action
  if (meeting) push(click(t, ctile(meeting[0], meeting[1])));
  push(click(t, ctile(floor[0], floor[1]), { button: 2 })); // right click warps
  push(click(t, ctile(floor[0], floor[1]), { button: 1 })); // middle does nothing
  push(click(t, ctile(floor[0], floor[1]), { button: 1 }));
  // a pan: drag past 10 px, release: no click, camera moved and detached
  const a = ctile(floor2[0], floor2[1]);
  push({ kind: 'down', t, ...a }, { kind: 'move', t: t + 20, x: a.x + 6, y: a.y }, { kind: 'move', t: t + 30, x: a.x + 12, y: a.y + 2 }, { kind: 'move', t: t + 40, x: a.x + 40, y: a.y + 10 }, { kind: 'up', t: t + 50, x: a.x + 40, y: a.y + 10 });
  push(dbl(t, ctile(floor[0], floor[1])));               // a double click after a pan still works
  // the drag that returns to its origin is still a pan
  push({ kind: 'down', t, ...a }, { kind: 'move', t: t + 20, x: a.x + 30, y: a.y }, { kind: 'move', t: t + 30, x: a.x, y: a.y }, { kind: 'up', t: t + 40, ...a });
  // a drag below the threshold is a click
  push({ kind: 'down', t, ...a }, { kind: 'move', t: t + 20, x: a.x + 3, y: a.y + 3 }, { kind: 'up', t: t + 40, x: a.x + 3, y: a.y + 3 });
  // wheel
  push({ kind: 'wheel', t, x: 300, y: 200, dy: 100 }, { kind: 'wheel', t: t + 10, x: 700, y: 400, dy: -3 }, { kind: 'wheel', t: t + 20, x: 1000, y: 100, dy: 1 });  // a dy of 0 zooms IN in the TypeScript; native does not (DEV-24), so it is not part of the transcript
  for (let i = 0; i < 40; i++) push({ kind: 'wheel', t, x: 400 + i, y: 300, dy: i % 5 === 0 ? -1 : 1 }); // far in and out: the clamps
  // select a character, then click it again, right click it (selects, no warp)
  const cp = ctile(6, 6);
  push(click(t, { x: cp.x, y: cp.y - 6 }));
  push(click(t, { x: cp.x, y: cp.y - 6 }));
  push(click(t, { x: cp.x, y: cp.y - 6 }, { button: 2 }));
  push(click(t, ctile(floor[0], floor[1])));
  // hover
  push({ kind: 'move', t, x: cp.x, y: cp.y - 6 }, { kind: 'move', t: t + 10, x: cp.x + 300, y: cp.y });
  scenarios.push({ name: 'uponu-clicks-and-pan', ...base, events: ev1 });
  // the same with an arrival pick armed, then spectating
  const ev2: any[] = [];
  t = 1000;
  const push2 = (...e: any[]) => { for (const x of e.flat()) ev2.push(x); t += 700; };
  push2({ kind: 'arm', t });
  push2(click(t, ctile(floor[0], floor[1]), { button: 2 })); // armed: a right click is processed normally (warp), pick stays
  push2(click(t, ctile(floor[0], floor[1])));                // the left click picks
  push2(click(t, ctile(floor[0], floor[1])));
  scenarios.push({ name: 'uponu-arrival-pick', ...base, events: ev2 });
  const ev3: any[] = [];
  t = 1000;
  const push3 = (...e: any[]) => { for (const x of e.flat()) ev3.push(x); t += 700; };
  push3(dbl(t, ctile(floor[0], floor[1])), click(t + 900, ctile(seat[0], seat[1])), click(t + 1900, ctile(floor[0], floor[1]), { button: 2 }));
  push3({ kind: 'arm', t: t + 3000 }, click(t + 3100, ctile(floor[0], floor[1])));
  push3({ kind: 'keydown', t, code: 'KeyW' }, { kind: 'keyup', t: t + 10, code: 'KeyW' }, { kind: 'keydown', t: t + 20, code: 'KeyC' });
  scenarios.push({ name: 'uponu-spectator', ...base, me: null, chars: [], events: ev3 });
  // ON variants applied before the click queries
  const onUids: string[] = LAYOUTS.uponu.furniture.filter((f: any) => furn.getCatalogEntry(f.id)?.onState).slice(0, 6).map((f: any) => f.uid);
  const onFurn = LAYOUTS.uponu.furniture.filter((f: any) => onUids.includes(f.uid));
  const ev4: any[] = [];
  t = 1000;
  for (const f of onFurn) {
    const e = furn.entryFor(f);
    ev4.push(...click(t, ctile(f.col + Math.floor(e.footprintW / 2), f.row + e.footprintH - 1)));
    t += 700;
  }
  scenarios.push({ name: 'uponu-on-variants', ...base, on: onUids, events: ev4 });
}

/** Every tile of a map, a double click on each: the full decision table of the click queries. */
{
  const me = 2000001;
  const L = LAYOUTS.uponu;
  const chars = [{ id: me, x: 4 * 16, y: 4 * 16, skin: 'char_0' }];
  const S0 = makeScene({ map: 'uponu', view: VIEW, me });
  void S0;
  const events: any[] = [];
  let t = 1000;
  // a view small enough that the whole map is on screen at the framing zoom: use a big view and zoom 1.5 centre
  const view = { w: 1800, h: 1100 };
  for (let r = 0; r < L.rows; r += 1) {
    for (let c = 0; c < L.cols; c += 1) {
      const p = screenOf('uponu', view, c, r);
      if (p.x < 5 || p.y < 5 || p.x > view.w - 5 || p.y > view.h - 5) continue;
      for (const detail of [0, 2]) {
        events.push({ kind: 'down', t, ...p }, { kind: 'up', t: t + 20, ...p, detail });
        t += 600; // far apart: never a timed double click
      }
    }
  }
  scenarios.push({ name: 'uponu-every-tile', map: 'uponu', view, me, chars, skins: { char_0: { w: 16, h: 32 } }, events });
}

/** Karts: a double click boards only MY free kart, and a single click on it is spent. */
{
  const me = 2000001;
  const view = { w: 1400, h: 813 };
  const L = LAYOUTS.raceway;
  const cx = 60 * 16;
  const cy = 60 * 16;
  const karts = [
    { id: 3000001, x: cx, y: cy, heading100: 0, owner: me, driver: 0, art: 0 },
    { id: 3000002, x: cx + 100, y: cy, heading100: 157, owner: me, driver: 0, art: 1 },
    { id: 3000003, x: cx + 200, y: cy, heading100: 78, owner: 2000009, driver: 0, art: 2 },
    { id: 3000004, x: cx + 300, y: cy, heading100: 314, owner: me, driver: 2000005, art: 3 },
  ];
  const chars = [{ id: me, x: cx - 40, y: cy, skin: 'char_0' }];
  const S = makeScene({ map: 'raceway', view, me, chars, karts, skins: { char_0: { w: 16, h: 32 } } });
  void L;
  const cam = S.cameras.main;
  const toScreen = (wx: number, wy: number) => ({ x: cam.width / 2 + (wx - (cam.scrollX + cam.width / 2)) * cam.zoom, y: cam.height / 2 + (wy - (cam.scrollY + cam.height / 2)) * cam.zoom });
  const events: any[] = [];
  let t = 1000;
  for (const k of karts) {
    for (const off of [[0, 0], [14, 0], [0, 10], [19, 0], [21, 0], [0, 17]]) {
      const p = toScreen(k.x + off[0], k.y + off[1]);
      for (const detail of [0, 2]) {
        events.push({ kind: 'down', t, ...p }, { kind: 'up', t: t + 20, ...p, detail });
        t += 600;
      }
    }
  }
  scenarios.push({ name: 'raceway-kart-clicks', map: 'raceway', view, me, chars, karts, skins: { char_0: { w: 16, h: 32 } }, events });
}

/** Keys: held stack, kart reinterpretation, blocked states, chords, E / Space / C / M, blur, F8. */
{
  const me = 2000001;
  const view = { w: 1400, h: 813 };
  const k = (kind: string, code: string, extra: any = {}) => ({ kind, t: 0, code, ...extra });
  const events: any[] = [
    k('keydown', 'KeyW'), k('keydown', 'KeyW', { repeat: true }), k('keydown', 'KeyD'), k('keyup', 'KeyD'), k('keyup', 'KeyW'), k('keyup', 'KeyW'),
    k('keydown', 'ArrowLeft'), k('keydown', 'KeyA'), k('keyup', 'KeyA'), k('keydown', 'KeyS'), k('keyup', 'ArrowLeft'), k('keyup', 'KeyS'),
    k('keydown', 'KeyW', { ctrl: true }), k('keyup', 'KeyW'),
    k('keydown', 'KeyW', { alt: true }), k('keyup', 'KeyW'),
    k('keydown', 'KeyD', { meta: true }), k('keyup', 'KeyD'),
    k('keydown', 'KeyW'), k('blur', ''), k('keyup', 'KeyW'),
    k('keydown', 'KeyC'), k('keydown', 'KeyC', { repeat: true }), k('keydown', 'KeyC', { ctrl: true }),
    k('keydown', 'KeyE'), k('keydown', 'KeyE', { repeat: true }), k('keydown', 'KeyE', { meta: true }),
    k('keydown', 'Space'),
    k('focus', '', { tag: 'INPUT' }), k('keydown', 'KeyW'), k('keydown', 'KeyE'), k('keydown', 'KeyC'), k('keyup', 'KeyW'),
    k('focus', '', { tag: 'TEXTAREA' }), k('keydown', 'KeyD'), k('focus', '', { tag: 'SELECT' }), k('keydown', 'KeyD'),
    k('focus', '', { tag: 'DIV', editable: true }), k('keydown', 'KeyD'), k('focus', '', { tag: 'BODY' }),
    // a key held while a field had focus was never added; releasing is harmless
    k('keydown', 'KeyW'), k('focus', '', { tag: 'INPUT' }), k('keyup', 'KeyW'), k('focus', '', { tag: 'BODY' }),
    k('keydown', 'KeyW'), k('keydown', 'KeyD'), k('keydown', 'KeyA'), k('keyup', 'KeyD'), k('keyup', 'KeyA'), k('keyup', 'KeyW'),
    k('keydown', 'KeyM'), k('call', '', { on: true }), k('keydown', 'KeyM'), k('keydown', 'KeyM', { repeat: true }), k('call', '', { on: false }),
    k('keydown', 'KeyQ'), k('keydown', 'Enter'),
    // in a kart: the same keys are throttle and steer, sent only on change
    { kind: 'drive', t: 0, kart: 3000001, driver: me },
    k('keydown', 'KeyW'), k('keydown', 'KeyD'), k('keydown', 'ArrowUp'), k('keyup', 'KeyW'), k('keyup', 'ArrowUp'), k('keydown', 'KeyS'), k('keydown', 'KeyW'), k('keyup', 'KeyD'),
    k('keydown', 'KeyA'), k('keydown', 'KeyD'), k('keyup', 'KeyS'), k('keyup', 'KeyW'), k('keyup', 'KeyA'), k('keyup', 'KeyD'),
    k('keydown', 'Space'), k('keydown', 'Space', { repeat: true }), k('keydown', 'KeyC'),
    k('keydown', 'KeyE'), k('keydown', 'KeyW'), k('keyup', 'KeyW'),
    { kind: 'drive', t: 0, kart: 3000001, driver: 0 },
    // out of the kart again: the walk direction is re-sent
    k('keydown', 'KeyW'), k('keyup', 'KeyW'), k('keydown', 'KeyA'),
    { kind: 'drive', t: 0, kart: 3000001, driver: me },
    k('keyup', 'KeyA'),
    { kind: 'drive', t: 0, kart: 3000001, driver: 0 },
    k('keydown', 'KeyA'), k('keyup', 'KeyA'),
  ];
  const chars = [{ id: me, x: 64 * 16, y: 60 * 16, skin: 'char_0', state: 'idle' }];
  const karts = [{ id: 3000001, x: 62 * 16, y: 60 * 16, heading100: 0, owner: me, driver: 0, art: 0 }];
  scenarios.push({ name: 'keys', map: 'raceway', view, me, chars, karts, skins: { char_0: { w: 16, h: 32 } }, events });
  // sitting: C reads the own pawn's state
  const sitting = [k('keydown', 'KeyC'), k('keyup', 'KeyC')];
  scenarios.push({ name: 'keys-sit', map: 'raceway', view, me, chars: [{ id: me, x: 64 * 16, y: 60 * 16, skin: 'char_0', state: 'sit' }], karts, skins: { char_0: { w: 16, h: 32 } }, events: sitting });
  scenarios.push({ name: 'keys-typing', map: 'raceway', view, me, chars: [{ id: me, x: 64 * 16, y: 60 * 16, skin: 'char_0', state: 'type' }], karts, skins: { char_0: { w: 16, h: 32 } }, events: sitting });
  scenarios.push({ name: 'keys-arcade', map: 'raceway', view, me, arcadeOpen: true, chars, karts, skins: { char_0: { w: 16, h: 32 } }, events: [k('keydown', 'KeyW'), k('keydown', 'KeyE'), k('keyup', 'KeyW')] });
  scenarios.push({ name: 'keys-spectator', map: 'raceway', view, me: null, chars: [], karts, skins: { char_0: { w: 16, h: 32 } }, events: [k('keydown', 'KeyW'), k('keydown', 'KeyE'), k('keyup', 'KeyW')] });
}

{
  const out: any[] = [];
  for (const sc of scenarios) out.push(await runScenario(sc));
  writeJson(join(OUT, 'input.json'), { meta: { source: 'OfficeScene.setupInput / setupKeyboardMovement / hitTest / kartHitTest / actionAt / applianceAt / isSeatTile, run from their own source against the real Phaser camera', note: 'pointer events carry screen px; the click count is `detail`; time is the harness clock' }, scenarios: out });
  realLog('[pa-scene] input.json', out.length, 'scenarios', out.reduce((n, s) => n + s.events.length, 0), 'events');
}

/* ============================================================================================ hit.json ================== */
{
  const me = 2000001;
  const view = { w: 1400, h: 813 };
  const skins = { char_0: { w: 16, h: 32 }, char_big: { w: 24, h: 48 }, char_wide: { w: 32, h: 32 }, char_small: { w: 12, h: 16 } };
  const chars = [
    { id: 1, x: 300, y: 300, skin: 'char_0', state: 'idle' },
    { id: 2, x: 310, y: 300, skin: 'char_0', state: 'type' },
    { id: 3, x: 400, y: 400, skin: 'char_big', state: 'walk' },
    { id: 4, x: 420, y: 404, skin: 'char_big', state: 'type' },
    { id: 5, x: 500, y: 300, skin: 'char_wide', state: 'idle' },
    { id: 6, x: 500, y: 300, skin: 'char_small', state: 'idle' },
    { id: 7, x: 520, y: 310, skin: 'char_0', state: 'sit' },
    { id: 8, x: 520, y: 310, skin: 'char_0', state: 'idle' },
    { id: 9, x: 600, y: 300, skin: 'char_unknown', state: 'idle' },
  ];
  const S = makeScene({ map: 'uponu', view, me, chars, skins });
  const hits: any[] = [];
  for (let wy = 250; wy <= 460; wy += 1) for (let wx = 280; wx <= 640; wx += 1) {
    const h = S.hitTest(wx, wy);
    if (h !== null) hits.push([wx, wy, h]);
  }
  // kart hits
  const headings = [0, 79, 157, 236, 314, -50, 628, 700];
  const karts: any[] = [];
  let id = 3000001;
  for (let i = 0; i < 8; i++) karts.push({ id: id++, x: 100 + i * 70, y: 900, heading100: ((headings[i] % 628) + 628) % 628, owner: i % 3 === 2 ? 2000009 : me, driver: i === 5 ? 2000004 : 0, art: i % 8 });
  // two karts on one spot: ties keep the first
  karts.push({ id: id++, x: 100, y: 900, heading100: 0, owner: me, driver: 0, art: 0 });
  const S2 = makeScene({ map: 'raceway', view, me, chars: [], karts, skins });
  const khits: any[] = [];
  for (let wy = 860; wy <= 940; wy += 1) for (let wx = 40; wx <= 660; wx += 1) {
    const h = S2.kartHitTest(wx, wy);
    if (h !== null) khits.push([wx, wy, h]);
  }
  // prompt: nearest free kart within 80, the LAST on a tie
  const promptScenes: any[] = [];
  const mk = (me2: number | null, mx: number, my: number, ks: any[], driving = false) => {
    const kk = ks.map((k) => ({ ...k }));
    if (driving) kk[0].driver = me;
    const S3 = makeScene({ map: 'raceway', view, me: me2, chars: me2 ? [{ id: me2, x: mx, y: my, skin: 'char_0' }] : [], karts: kk, skins });
    S3.updateKartPrompt();
    return S3;
  };
  const pk = (x: number, y: number, o = 0) => ({ id: id++, x, y, heading100: 0, owner: me, driver: o, art: 0 });
  const cases = [
    { me, mx: 1000, my: 1000, karts: [pk(1040, 1000), pk(960, 1000)] },          // equal distance: the last wins
    { me, mx: 1000, my: 1000, karts: [pk(1079, 1000), pk(1000, 1081)] },         // 79 in, 81 out
    { me, mx: 1000, my: 1000, karts: [pk(1080, 1000)] },                          // exactly 80: inclusive
    { me, mx: 1000, my: 1000, karts: [pk(1100, 1000)] },                          // out of reach
    { me, mx: 1000, my: 1000, karts: [pk(1030, 1000, 2000005), pk(1060, 1000)] }, // the nearer one is taken
    { me: null, mx: 0, my: 0, karts: [pk(1000, 1000)] },                          // spectator
    { me, mx: 1000, my: 1000, karts: [pk(1030, 1000), pk(1500, 1500)], driving: true }, // driving: no prompt
  ];
  const prompts: any[] = [];
  for (const c of cases) {
    const S3 = mk(c.me, c.mx, c.my, c.karts, !!(c as any).driving);
    const kp = S3.kartPrompt;
    prompts.push({ ...c, prompt: kp && kp.style.display !== 'none' ? { text: kp.textContent, left: kp.style.left, top: kp.style.top } : null });
  }
  void promptScenes;
  writeJson(join(OUT, 'hit.json'), { meta: { source: 'OfficeScene.hitTest / kartHitTest / updateKartPrompt run from their own source' }, view, skins, chars, hits, karts, khits, prompts });
  realLog('[pa-scene] hit.json', hits.length, khits.length, prompts.length);
}


/* ============================================================================================ mirror.json =============== */
{
  const strs = ['', 'idle', 'walk', 'type', 'sit', 'typing', 'reading', 'coffee', 'drink', 'spawn', 'despawn', 'permission', 'waiting', 'warp'];
  const synthChar = (i: number) => {
    const bubble = pick(['', '', 'waiting', 'permission', 'waiting']);
    const matrix = pick(['', '', 'spawn', 'despawn', 'spawn']);
    return {
      x: Math.round(rnd() * 900) / 4, y: Math.round(rnd() * 900) / 4,
      dir: pick([0, 1, 2, 3, 0, 1, 2, 3, 7, 4, -1, 255]),
      state: pick(['idle', 'walk', 'type', 'sit']),
      pose: pick(['idle', 'walk', 'typing', 'reading', 'coffee', 'drink', 'sit']),
      skin: pick(['char_0', 'char_3', 'pa:eric', '']),
      isActive: rnd() < 0.5, reading: rnd() < 0.3, bubble, bubbleTimer: Math.round(rnd() * 100) / 10,
      matrixEffect: matrix, matrixEffectTimer: pick([0, 0, 0.25, 0.8, 1.5]), warpStyle: pick(['', 'matrix', 'beam', 'phoenix']),
      helmet: pick(['', 'cherry-plain', 'sky-stripe']), isSubagent: rnd() < 0.3, controller: pick([0, 1, 2, 2, 4]), afk: rnd() < 0.2,
      workStatus: pick(['', 'working', 'break', 'away']), voiceChannel: pick(['', '', 'Lobby', 'Standup']),
      folderName: pick(['', 'alice', 'bob', 'Zoë']), teamName: pick(['', 'core']), agentName: pick(['', 'Rocket', 'Pip']), isTeamLead: rnd() < 0.2,
      inputTokens: Math.floor(rnd() * 150000), outputTokens: Math.floor(rnd() * 90000), activity: pick(['', 'Reading file', 'Running tests']),
    };
  };
  void strs;
  // a sequence of patches over one record, applied by the real applyChar
  const charTraces: any[] = [];
  for (let n = 0; n < 40; n++) {
    const S = makeScene({ map: 'uponu', view: VIEW, me: 1, skins: {} });
    const seq: any[] = [];
    const rc: any = { id: 1, tx: 0, ty: 0, activity: '' };
    for (let k = 0; k < 6; k++) {
      const cs = synthChar(k);
      // the re-seed rule needs repeated effects: half the patches keep the previous effect
      if (k > 0 && rnd() < 0.5) { cs.matrixEffect = seq[k - 1].cs.matrixEffect; }
      REPORTED.length = 0;
      S.applyChar(rc, cs);
      const snap = JSON.parse(JSON.stringify(rc));
      seq.push({ cs, rc: snap, reported: REPORTED.slice() });
      // a local timer tick between patches, as the frame update does
      if (rc.matrixEffect) rc.matrixEffectTimer = (rc.matrixEffectTimer ?? 0) + 0.05;
    }
    charTraces.push(seq);
  }
  const petTraces: any[] = [];
  for (let n = 0; n < 60; n++) {
    const S = makeScene({ map: 'uponu', view: VIEW, me: 1, skins: {} });
    const rp: any = { id: 1, tx: 0, ty: 0 };
    const ps = { x: rnd() * 500, y: rnd() * 500, kind: pick([0, 1, 2, 3, 7, 255]), variant: pick([0, 1, 2]), dir: pick([0, 1, 2, 3, 9]), state: pick(['wander', 'idle', 'sit', 'scuffle', 'win', 'lose', 'despawn', 'weird']), frame: pick([0, 1, 2, 5, 7]), effect: pick(['', 'sparkle', 'zzz']), effectTimer: pick([0, 0.5, 2]), restLift: pick([0, 3]), scufflePartnerId: pick([0, 0, 1000001, 1000002]) };
    REPORTED.length = 0;
    S.applyPet(rp, ps);
    petTraces.push({ ps, rp: JSON.parse(JSON.stringify(rp)), reported: REPORTED.slice() });
  }
  const kartTraces: any[] = [];
  for (let n = 0; n < 60; n++) {
    const S = makeScene({ map: 'uponu', view: VIEW, me: 1, skins: {} });
    CLOCK = 1000 + n * 37.5;
    const rk: any = { id: 3000001, tx: 0, ty: 0 };
    const ks = { x: rnd() * 900, y: rnd() * 900, vx: Math.round((rnd() - 0.5) * 640), vy: Math.round((rnd() - 0.5) * 640), heading: Math.floor(rnd() * 628), driverId: pick([0, 2000001, 2000002]), lap: pick([0, 1, 2]), gate: pick([0, 3, 9]), finished: rnd() < 0.3, sliding: rnd() < 0.3, place: pick([0, 1, 2, 5]), lastLapMs: pick([0, 41234, 65010]), bestLapMs: pick([0, 40111]), totalMs: pick([0, 130999]), art: pick([0, 1, 2, 7]), wrongWay: rnd() < 0.2, progress: Math.floor(rnd() * 400), ownerId: pick([0, 2000001]), item: pick([0, 1, 2, 3]), shieldTenths: pick([0, 15, 99]), rescued: rnd() < 0.2 };
    S.applyKart(rk, ks);
    kartTraces.push({ clock: CLOCK, ks, rk: JSON.parse(JSON.stringify(rk)) });
  }
  // chime edges: the previous bubble per character, only for "my" agents
  const chimes: any[] = [];
  for (const viewer of ['', 'alice', 'bob']) {
    const S = makeScene({ map: 'uponu', view: VIEW, me: 1, skins: {}, viewer });
    const seq: any[] = [];
    const folders = ['alice', 'bob', '', 'carol'];
    const bubbles = ['', 'waiting', 'waiting', 'permission', '', 'permission', 'waiting', ''];
    for (const folder of folders) {
      S.prevState.set(7, { active: false, bubble: '' });
      for (const b of bubbles) {
        const cs = { folderName: folder, isActive: false, bubble: b };
        const before = CURRENT.sounds.length;
        S.checkSounds(7, cs);
        seq.push({ folder, bubble: b, sounds: CURRENT.sounds.slice(before) });
      }
    }
    chimes.push({ viewer, seq });
  }
  writeJson(join(OUT, 'mirror.json'), { meta: { source: 'OfficeScene.applyChar / applyPet / applyKart / checkSounds (+ syncedDir) run from their own source' }, charTraces, petTraces, kartTraces, chimes });
  realLog('[pa-scene] mirror.json', charTraces.length, petTraces.length, kartTraces.length);
}

/* ============================================================================================ overlay.json ============== */
{
  const view = VIEW;
  const skins = { char_0: { w: 16, h: 32 }, char_big: { w: 24, h: 48 } };
  const unesc = (s: string) => s.replace(/&quot;/g, '"').replace(/&gt;/g, '>').replace(/&lt;/g, '<').replace(/&amp;/g, '&');
  const tooltips: any[] = [];
  const base = { id: 5, x: 300.4, y: 280.6, skin: 'char_0', state: 'idle', controller: 2 };
  const variants: any[] = [];
  for (const controller of [1, 2, 4, 3]) variants.push({ controller, folderName: 'alice', agentName: 'Rocket' }, { controller, folderName: '', agentName: 'Rocket' }, { controller, folderName: '', agentName: '' });
  for (const t of [0, 59999, 120000 - 1, 120000, 160000 - 1, 160000, 190000, 200000, 240000]) variants.push({ controller: 2, folderName: 'a', inputTokens: t, outputTokens: 0 }, { controller: 2, folderName: 'a', inputTokens: Math.floor(t / 2), outputTokens: Math.ceil(t / 2) });
  for (const w of ['', 'working', 'break', 'homeoffice', 'trip', 'away', 'nonsense']) variants.push({ controller: 1, folderName: 'p', workStatus: w });
  variants.push({ controller: 2, folderName: 'a', bubbleType: 'permission', isActive: true, activity: 'x' }, { controller: 2, folderName: 'a', isActive: true, activity: 'Running <b>tests</b> & "more"' }, { controller: 2, folderName: 'a', isActive: true }, { controller: 2, folderName: 'a', isSubagent: true }, { controller: 2, folderName: 'a' }, { controller: 1, folderName: 'P"<>&', voiceChannel: 'Room <1>' });
  variants.push({ controller: 2, folderName: 'a', skin: 'char_big', state: 'type' }, { controller: 2, folderName: 'a', skin: 'char_0', state: 'type' }, { controller: 2, folderName: 'a', skin: 'char_unknown' });
  for (const v of variants) {
    const c = { ...base, ...v };
    const S = makeScene({ map: 'uponu', view, me: 1, chars: [c], skins });
    S.hoveredId = c.id;
    S.updateTooltip();
    const tip = S.tip;
    const html: string = tip.innerHTML;
    const m = (re: RegExp) => { const r = re.exec(html); return r ? unesc(r[1]) : null; };
    tooltips.push({
      char: c, left: tip.style.left, top: tip.style.top, display: tip.style.display,
      act: m(/<div class="act">(.*?)<\/div>/), name: m(/<div class="name">(.*?)<\/div>/), dot: m(/<span class="dot" style="background:(.*?)"><\/span>/),
      voice: m(/<div class="voice"[^>]*>(.*?)<\/div>/), workIcon: m(/<span class="work"[^>]*>(.*?)<\/span>/), workTitle: m(/<span class="work" title="(.*?)">/),
      fuelWidth: m(/<div class="fuel"><div style="width:(.*?);/), fuelColor: m(/background:(#[0-9a-f]{6})"><\/div><\/div>$/),
    });
  }
  // selection when nothing is hovered; nothing at all
  {
    const S = makeScene({ map: 'uponu', view, me: 1, chars: [{ ...base, folderName: 'a' }], skins });
    S.selectedId = 5;
    S.updateTooltip();
    const sel = { display: S.tip.style.display, left: S.tip.style.left };
    S.selectedId = null;
    S.updateTooltip();
    tooltips.push({ selectionOnly: sel, cleared: S.tip.style.display });
  }
  // name labels
  const labels: any[] = [];
  {
    const chars = [
      { id: 1, x: 100, y: 100, skin: 'char_0', controller: 1, folderName: 'alice' },
      { id: 2, x: 140, y: 100, skin: 'char_big', controller: 1, folderName: '', agentName: 'Bob', state: 'type' },
      { id: 3, x: 180, y: 100, skin: 'char_0', controller: 2, folderName: 'carol' },
      { id: 4, x: 220, y: 100, skin: 'char_0', controller: 1, folderName: '', agentName: '' },
      { id: 5, x: 260, y: 100, skin: 'char_0', controller: 4, folderName: 'Rocket' },
    ];
    const S = makeScene({ map: 'uponu', view, me: 1, chars, skins });
    S.alwaysShowLabels = true;
    S.updateNameLabels();
    for (const [id, e] of S.nameLabels) labels.push({ id, text: e.textContent, left: e.style.left, top: e.style.top });
    const S2 = makeScene({ map: 'uponu', view, me: 1, chars, skins });
    S2.updateNameLabels();
    labels.push({ off: S2.nameLabels.size });
  }
  // bubbles: lengths, replacement, expiry, furniture anchors
  const bubbles: any[] = [];
  {
    const lens = [0, 10, 50, 120, 121, 500];
    for (const n of lens) {
      const S = makeScene({ map: 'uponu', view, me: 1, chars: [{ id: 1, x: 200, y: 200, skin: 'char_0', state: n === 50 ? 'type' : 'idle' }, { id: 2, x: 220, y: 200, skin: 'char_big' }], skins });
      CLOCK = 5000;
      const text = 'é'.repeat(n);
      S.onChat({ from: 'a', text, id: n === 121 ? 2 : 1, at: 1 });
      const b = [...S.chatBubbles.values()][0];
      CLOCK = 5001;
      S.updateChatBubbles();
      bubbles.push({ len: n, id: n === 121 ? 2 : 1, state: n === 50 ? 'type' : 'idle', life: b.until - 5000, shown: b.el.textContent, left: b.el.style.left, top: b.el.style.top });
    }
    // the surrogate pair counts as two units
    {
      const S = makeScene({ map: 'uponu', view, me: 1, chars: [{ id: 1, x: 200, y: 200, skin: 'char_0' }], skins });
      CLOCK = 100;
      const text = '😀'.repeat(60);
      S.onChat({ from: 'a', text, id: 1 });
      const b = [...S.chatBubbles.values()][0];
      bubbles.push({ pairs: 60, life: b.until - 100, shownUnits: b.el.textContent.length });
    }
    // replacement, expiry, an orphaned bubble
    const S = makeScene({ map: 'uponu', view, me: 1, chars: [{ id: 1, x: 200, y: 200, skin: 'char_0' }], skins });
    CLOCK = 1000;
    S.onChat({ from: 'a', text: 'first', id: 1 });
    CLOCK = 2000;
    S.onChat({ from: 'a', text: 'second', id: 1 });
    const keys = [...S.chatBubbles.keys()];
    const one = [...S.chatBubbles.values()][0];
    const seq: any[] = [{ t: 2000, keys, text: one.el.textContent, until: one.until }];
    for (const t of [4999, 6999, 7000, 7001]) { CLOCK = t; S.updateChatBubbles(); seq.push({ t, n: S.chatBubbles.size }); }
    S.onChat({ from: 'a', text: 'ghost', id: 99 });
    CLOCK = 8000; S.updateChatBubbles(); seq.push({ t: 8000, afterGhost: S.chatBubbles.size });
    // furniture
    const L = LAYOUTS.uponu;
    const f = L.furniture.find((x: any) => furn.entryFor(x) && furn.entryFor(x).footprintW >= 2) ?? L.furniture[0];
    const e = furn.entryFor(f);
    CLOCK = 9000;
    S.chatLines.length = 0;
    S.onFurnitureSay({ col: f.col, row: f.row, text: 'quack', from: '  The Clock  ' });
    S.onFurnitureSay({ col: f.col, row: f.row, text: '', from: 'x' });
    S.onFurnitureSay({ col: 'a', row: 1, text: 'bad', from: 'x' });
    S.onFurnitureSay({ col: 9999, row: 9999, text: 'orphan', from: '' });
    S.onFurnitureSay({ col: f.col, row: f.row, text: 'again', from: 'y'.repeat(50) });
    S.onFurnitureSay({ col: f.col, row: f.row, text: 'again2', from: '   ' });
    CLOCK = 9001; S.updateChatBubbles();
    const fb = [...S.chatBubbles.entries()].map(([k, b]: any) => ({ key: k, text: b.el.textContent, left: b.el.style.left, top: b.el.style.top }));
    bubbles.push({ seq, furniture: { col: f.col, row: f.row, footprintW: e.footprintW, bubbles: fb, lines: S.chatLines } });
  }
  // the race model
  const races: any[] = [];
  {
    const me = 2000001;
    const mkRace = (over: any) => ({ phase: 0, timerMs: 0, laps: 3, sprint: false, setupLaps: 3, setupBots: 2, setupCountdown: 5, setupDifficulty: 1, gridSlots: 8, setupGadgets: 7, entries: 0, finalLap: false, recordLapMs: 0, recordLapBy: '', recordRaceMs: 0, recordRaceBy: '', ...over });
    const kart = (id: number, over: any) => ({ id, x: 100, y: 100, heading100: 0, owner: me, driver: 0, art: 0, ...over });
    const cases = [
      { race: mkRace({ gridSlots: 0 }), karts: [], me },                                  // nothing: null
      { race: mkRace({}), karts: [], me },                                                  // the grid is set up: a model
      { race: mkRace({ gridSlots: 0, phase: 1, timerMs: 3500 }), karts: [], me },
      { race: mkRace({ gridSlots: 0 }), karts: [kart(3000001, { driver: me })], me },     // driving in free roam
      ...[0, 699, 700, 701, 1699, 1700, 1701, 2699, 2700, 2701, 3699, 3700, 3701, 5000, 10700].map((timerMs) => ({ race: mkRace({ phase: 1, timerMs }), karts: [kart(3000001, { driver: me })], me })),
      { race: mkRace({ phase: 2, timerMs: 41000, finalLap: true, sprint: true, entries: 3, recordLapMs: 40111, recordLapBy: 'ann', recordRaceMs: 130999, recordRaceBy: 'bo' }), karts: [kart(3000001, { driver: me }), kart(3000002, { driver: 2000002 }), kart(3000003, { driver: 2000003 }), kart(3000004, { driver: 2000099 })], me },
      { race: mkRace({ phase: 3, setupDifficulty: 0 }), karts: [kart(3000001, { driver: me })], me },
      { race: mkRace({ phase: 7, setupDifficulty: 5 }), karts: [kart(3000001, { driver: me })], me },     // unknown phase reads idle, difficulty medium
      { race: mkRace({ phase: 0, gridSlots: 0 }), karts: [kart(3000001, { driver: 2000002 })], me: null },
    ];
    const chars = [
      { id: me, x: 100, y: 100, skin: 'char_0', controller: 1, folderName: 'eric' },
      { id: 2000002, x: 100, y: 100, skin: 'char_0', controller: 1, folderName: 'ann' },
      { id: 2000003, x: 100, y: 100, skin: 'char_0', controller: 4, folderName: 'Rocket' },
    ];
    for (const c of cases) {
      const S = makeScene({ map: 'raceway', view, me: c.me, chars, karts: c.karts, skins, race: c.race });
      // per-kart race fields the harness does not set at construction
      c.karts.forEach((k: any, i: number) => {
        const rk = S.karts.get(k.id);
        Object.assign(rk, { lap: i + 1, place: i + 1, lastLapMs: 41000 + i, bestLapMs: 40000 + i, totalMs: i === 1 ? 130000 : 0, progress: 1.5 + i, wrongWay: i === 0 && c.race.phase === 2, item: i === 0 ? 2 : 0, shieldTenths: i === 0 ? 25 : 0, rescued: false, finished: false });
      });
      S.soundOn = true;
      S.myKartSpec = 'balanced';
      const m = S.raceModel();
      races.push({ case: c, kartFields: c.karts.map((_: any, i: number) => ({ lap: i + 1, place: i + 1, lastLapMs: 41000 + i, bestLapMs: 40000 + i, totalMs: i === 1 ? 130000 : 0, progress: 1.5 + i, wrongWay: i === 0 && c.race.phase === 2, item: i === 0 ? 2 : 0, shieldTenths: i === 0 ? 25 : 0 })), model: m });
    }
  }
  writeJson(join(OUT, 'overlay.json'), { meta: { source: 'OfficeScene.updateTooltip / updateNameLabels / onChat / onFurnitureSay / showBubble / updateChatBubbles / raceModel run from their own source' }, view, skins, tooltips, labels, bubbles, races });
  realLog('[pa-scene] overlay.json', tooltips.length, bubbles.length, races.length);
}

/* ============================================================================================ calls.json ================ */
{
  const FX: any[] = [];
  class FakeConf {
    constructor(..._a: unknown[]) {}
    connect(url: string, token: string, opts: any) { FX.push(['connect', url, token, opts.video]); return Promise.resolve(); }
    disconnect() { FX.push(['disconnect']); return Promise.resolve(); }
    retarget() {}
  }
  (SCOPE as any).LiveKitConference = FakeConf;
  // the methods were compiled with the old scope object: recompile the ones that name LiveKitConference
  for (const m of ['onConferenceToken', 'onMeetingAreaToken']) METHODS[m] = extractMethod(SCENE, m, SCOPE).fn;
  const view = VIEW;
  const me = 2000001;
  const mkCalls = () => {
    FX.length = 0;
    const S = makeScene({ map: 'uponu', view, me, chars: [{ id: me, x: 100, y: 100, skin: 'char_0' }], skins: { char_0: { w: 16, h: 32 } } });
    S.confUI = { stage: {}, open: (title: string) => FX.push(['open', title]), setState: (st: any) => FX.push(['state', st.error ?? null]), close: () => FX.push(['close']) };
    S.meetingArea = { stage: {}, screens: {}, setElsewhere: (n: string[]) => FX.push(['elsewhere', n]), setTitle: (t: unknown) => FX.push(['title', t ?? null]), setVisible: (v: boolean) => FX.push(['visible', v]), setHandlers: noop, setState: (st: any) => FX.push(['areaState', st.error ?? null]) };
    S.mumble = { voice: { suspend: (r: string) => FX.push(['suspend', r]), resume: (r: string) => FX.push(['resume', r]) } };
    S.refreshCallBar = noop;
    return S;
  };
  const snap = (S: any) => ({ conf: S.myConference, pending: S.pendingConference, area: S.myMeetingArea, areaKey: S.myMeetingAreaKey });
  type Step = { op: string; [k: string]: any };
  const scripts: Step[][] = [
    // join a conference: confirm, walk, roster lists me, token
    [
      { op: 'toggle', col: 5, row: 6, name: 'Standup' },
      { op: 'members', source: 'furniture', col: 5, row: 6, ids: [] },
      { op: 'members', source: 'furniture', col: 5, row: 6, ids: [me] },
      { op: 'members', source: 'furniture', col: 5, row: 6, ids: [me, 7] },
      { op: 'token', source: 'furniture', col: 5, row: 6, url: 'wss://x', token: 't', video: true },
      { op: 'token', source: 'furniture', col: 9, row: 9, url: 'wss://x', token: 't' },
      { op: 'toggle', col: 5, row: 6, name: 'Standup' },        // already in: leave
      { op: 'members', source: 'furniture', col: 5, row: 6, ids: [me] },
    ],
    // switching conferences, and a roster that drops me
    [
      { op: 'toggle', col: 1, row: 1 },
      { op: 'members', source: 'furniture', col: 1, row: 1, ids: [me] },
      { op: 'toggle', col: 2, row: 2, name: 'B' },
      { op: 'members', source: 'furniture', col: 2, row: 2, ids: [me] },
      { op: 'token', source: 'furniture', col: 2, row: 2, error: 'not-configured' },
      { op: 'token', source: 'furniture', col: 2, row: 2, url: 'u' },
      { op: 'token', source: 'furniture', col: 2, row: 2, url: 'u', token: 'k', video: false },
      { op: 'members', source: 'furniture', col: 2, row: 2, ids: [7] },
      { op: 'token', source: 'furniture', col: 2, row: 2, url: 'u', token: 'k' },  // stale: the call was left
    ],
    // a pending join is not cancelled by walking away, and arrives anyway
    [
      { op: 'toggle', col: 3, row: 4 },
      { op: 'members', source: 'furniture', col: 8, row: 8, ids: [me] },
      { op: 'members', source: 'furniture', col: 3, row: 4, ids: [me] },
      { op: 'members', source: 'furniture', col: 3, row: 4, ids: [me] },
    ],
    // meeting areas: walk in, token, an elsewhere roster, hang up (nothing sent), walk out and in again
    [
      { op: 'members', source: 'tile', col: 10, row: 10, members: [{ id: me, name: 'me', col: 10, row: 10 }] },
      { op: 'token', source: 'tile', col: 10, row: 10, url: 'wss://a', token: 'ta' },
      { op: 'token', source: 'tile', col: 11, row: 11, url: 'wss://a', token: 'ta' },
      { op: 'members', source: 'tile', col: 10, row: 10, members: [{ id: me, name: 'me', col: 10, row: 10 }, { id: 8, name: 'ann', col: 10, row: 10 }, { id: 9, name: 'bo', col: 30, row: 4 }, { id: 11, name: 'nocol' }] },
      { op: 'hangup' },
      { op: 'members', source: 'tile', col: 10, row: 10, members: [{ id: me, name: 'me', col: 10, row: 10 }] },   // does not rejoin
      { op: 'members', source: 'tile', col: 10, row: 10, members: [] },
      { op: 'members', source: 'tile', col: 10, row: 10, members: [{ id: me, name: 'me', col: 10, row: 10 }] },   // rejoins
      { op: 'token', source: 'tile', col: 10, row: 10, error: 'not-configured' },
      { op: 'members', source: 'tile', col: 10, row: 10, members: [] },
    ],
    // a conference then a meeting area: the area takes over; then back
    [
      { op: 'toggle', col: 5, row: 6 },
      { op: 'members', source: 'furniture', col: 5, row: 6, ids: [me] },
      { op: 'members', source: 'tile', col: 10, row: 10, members: [{ id: me, name: 'me', col: 10, row: 10 }] },
      { op: 'toggle', col: 5, row: 6 },
      { op: 'members', source: 'furniture', col: 5, row: 6, ids: [me] },
      { op: 'token', source: 'furniture', col: 5, row: 6, url: 'a', token: 'b' },
    ],
  ];
  // a meeting-area tile with a name, if the map has one
  const L = LAYOUTS.uponu;
  const areaIdx = (L.tileActions ?? []).findIndex((a: any) => a && a.kind === 'meetingRoom' && a.meetingRoomName);
  const areaAt = areaIdx >= 0 ? { col: areaIdx % L.cols, row: Math.floor(areaIdx / L.cols), name: L.tileActions[areaIdx].meetingRoomName } : null;
  if (areaAt) scripts.push([
    { op: 'members', source: 'tile', col: areaAt.col, row: areaAt.row, members: [{ id: me, name: 'me', col: areaAt.col, row: areaAt.row }] },
    { op: 'token', source: 'tile', col: areaAt.col, row: areaAt.row, url: 'x', token: 'y' },
  ]);
  const out: any[] = [];
  for (const script of scripts) {
    const S = mkCalls();
    const steps: any[] = [];
    for (const st of script) {
      SENT.length = 0;
      FX.length = 0;
      if (st.op === 'toggle') { await S.toggleConference({ col: st.col, row: st.row, name: st.name }); await flushAsync(); }
      else if (st.op === 'members') {
        const m = st.source === 'tile' ? { type: 'meetingRoomMembers', source: 'tile', col: st.col, row: st.row, members: st.members } : { type: 'meetingRoomMembers', source: st.source, col: st.col, row: st.row, members: (st.ids ?? []).map((id: number) => ({ id, name: `p${id}` })) };
        if (st.source === 'tile') S.onMeetingAreaMembers(m); else S.onConferenceMembers(m);
      } else if (st.op === 'token') {
        const m = { type: 'meetingRoomToken', ...st };
        if (st.source === 'tile') S.onMeetingAreaToken(m); else S.onConferenceToken(m);
      } else if (st.op === 'hangup') S.leaveMeetingAreaLocal();
      steps.push({ ...st, sent: SENT.slice(), fx: FX.slice(), state: snap(S) });
    }
    out.push({ steps });
  }
  writeJson(join(OUT, 'calls.json'), { meta: { source: 'OfficeScene.toggleConference / onConferenceMembers / onMeetingAreaMembers / joinMeetingAreaVideo / onConferenceToken / onMeetingAreaToken / leave*Local run from their own source; fx is the media side effect list' }, areaAt, scripts: out });
  realLog('[pa-scene] calls.json', out.length);
}
