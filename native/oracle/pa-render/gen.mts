/**
 * Golden tables for pa-render, generated from the unchanged TypeScript original and Phaser 4.2.1:
 *
 *   crates/pa-render/tests/fixtures/project.json   camera view matrix + sprite quad chain + vertex rounding
 *   crates/pa-render/tests/fixtures/cull.json      `PhaserRenderer.cullStatics`, run from its own source
 *   crates/pa-render/tests/fixtures/sort.json      `DisplayList.depthSort` replayed over a scripted move sequence
 *
 * Nothing is re-implemented where it can be run: the matrix maths is Phaser's own TransformMatrix
 * (`TransformerImage.run` is quoted for the few lines of glue around it), the cull is the method's
 * own text (tools/lib/extract.mts), the sort is `Array.prototype.sort` with `sortByDepth`'s comparator,
 * which is what Phaser calls (`Device.features.stableSort` is true in every browser the client runs in).
 *
 * Run through native/oracle/pa-render/gen.sh (the working directory must be server/ so tsx resolves).
 */
import { createRequire } from 'node:module';
import { join } from 'node:path';

import { extractConst, extractMethod } from '../../tools/lib/extract.mts';
import { NATIVE, REPO, lcg, log, writeJson } from '../../tools/lib/env.mts';

const OUT = join(NATIVE, 'crates', 'pa-render', 'tests', 'fixtures');
const req = createRequire(join(REPO, 'package.json'));
const PHASER = join(REPO, 'node_modules/.pnpm/phaser@4.2.1/node_modules/phaser/src');
const TM = req(join(PHASER, 'gameobjects/components/TransformMatrix.js'));

const f32 = (v: number): number => Math.fround(v);
const rnd = lcg(0x5eed1234);
const pick = <T,>(xs: T[]): T => xs[Math.floor(rnd() * xs.length)];
const range = (a: number, b: number): number => a + (b - a) * rnd();

/* ------------------------------------------------------------------ project.json ---------- */

type Cam = { width: number; height: number; zoom: number; scrollX: number; scrollY: number };

/** `Camera.preRender`'s matrix for a camera with origin 0.5 and no rotation, using Phaser's own class. */
function cameraMatrix(c: Cam) {
  const ox = c.width * 0.5, oy = c.height * 0.5;
  const matrix = new TM();
  matrix.applyITRS(ox, oy, 0, c.zoom, c.zoom);
  matrix.translate(-c.scrollX - ox, -c.scrollY - oy);
  const external = new TM();
  external.applyITRS(0, 0, 0, 1, 1);
  const combined = new TM();
  external.multiply(matrix, combined);
  return combined;
}

type Spr = { x: number; y: number; rotation: number; scaleX: number; scaleY: number; flipX: boolean; flipY: boolean; originX: number; originY: number; w: number; h: number };

/** `TransformerImage.run` (Phaser 4.2.1, transformer/TransformerImage.js:107-195) with the real matrices. */
function phaserQuad(cam: Cam, s: Spr) {
  const view = cameraMatrix(cam);
  const displayOriginX = s.originX, displayOriginY = s.originY;
  let x = -displayOriginX, y = -displayOriginY;
  let flipX = 1, flipY = 1;
  if (s.flipX) { x += -s.w + displayOriginX * 2; flipX = -1; }
  if (s.flipY) { y += -s.h + displayOriginY * 2; flipY = -1; }
  const calc = new TM();
  calc.copyWithScrollFactorFrom(view, cam.scrollX, cam.scrollY, 1, 1);
  const sm = new TM();
  sm.applyITRS(s.x, s.y, s.rotation, s.scaleX * flipX, s.scaleY * flipY);
  calc.multiply(sm);
  const quad = new Float32Array(8);
  calc.setQuad(x, y, x + s.w, y + s.h, quad);
  const m = calc.matrix;
  const onlyTranslate = m[0] === 1 && m[1] === 0 && m[2] === 0 && m[3] === 1;
  const preRound = Array.from(quad);
  const rounded = onlyTranslate; // camera.roundPixels is true (main.ts: roundPixels: true), vertexRoundMode 'safeAuto'
  if (rounded) for (let i = 0; i < 8; i++) quad[i] = Math.round(quad[i]);
  return { view: Array.from(view.matrix).slice(0, 6), preRound, quad: Array.from(quad), onlyTranslate, rounded };
}

/** Corners (TL, TR, BR, BL) of the UNFLIPPED drawn region in world space: what the native Sprite carries. */
function worldQuad(s: Spr): number[][] {
  const cos = Math.cos(s.rotation), sin = Math.sin(s.rotation);
  const xs = [-s.originX, -s.originX + s.w], ys = [-s.originY, -s.originY + s.h];
  const at = (lx: number, ly: number) => [
    f32(s.x + lx * s.scaleX * cos - ly * s.scaleY * sin),
    f32(s.y + lx * s.scaleX * sin + ly * s.scaleY * cos),
  ];
  return [at(xs[0], ys[0]), at(xs[1], ys[0]), at(xs[1], ys[1]), at(xs[0], ys[1])];
}

const frac = () => pick([0, 0, 0.25, 0.5, 0.5, 0.75, rnd()]);
const projectCases: unknown[] = [];
for (let i = 0; i < 700; i++) {
  const width = pick([800, 1400, 1401, 2560, 1707]);
  const height = pick([600, 813, 814, 1440, 960]);
  const zoom = pick([1, 1, 1, 1, 1.5, 2, 0.5, 1.0001, 3.25, 0.37, 14, 1.1, 0.9]);
  const cam: Cam = { width, height, zoom, scrollX: Math.floor(range(-300, 3000)) + frac(), scrollY: Math.floor(range(-300, 2000)) + frac() };
  const w = pick([16, 16, 32, 8, 24, 64]);
  const h = pick([16, 32, 16, 8, 48, 64]);
  const translate = rnd() < 0.55;
  const spr: Spr = {
    x: Math.floor(range(0, 3000)) + frac(),
    y: Math.floor(range(0, 2000)) + frac(),
    rotation: translate ? 0 : pick([0, 0, Math.PI / 2, Math.PI, 0.6435, -0.3, 4.1]),
    scaleX: translate ? 1 : pick([1, 1, 2, 0.5, 1.25, w === 16 ? 1 : 16 / w]),
    scaleY: translate ? 1 : pick([1, 1, 2, 0.5, 1.25]),
    flipX: translate ? false : rnd() < 0.25,
    flipY: translate ? false : rnd() < 0.2,
    originX: pick([0, 0, 0, w / 2, 0.5 * w]),
    originY: pick([0, 0, 0, h, h / 2]),
    w, h,
  };
  const p = phaserQuad(cam, spr);
  projectCases.push({ cam, sprite: spr, world: worldQuad(spr), src: [0, 0, w, h], ...p });
}
// Boundary cases at zoom 1: screen coordinate exactly .5 (JS Math.round goes UP, also for negatives).
for (const sx of [-0.5, 0.5, 100.5, 1000.5]) {
  for (const px of [-3, 0, 7, 100]) {
    const cam: Cam = { width: 1400, height: 813, zoom: 1, scrollX: sx, scrollY: sx };
    const spr: Spr = { x: px + 0.5, y: px, rotation: 0, scaleX: 1, scaleY: 1, flipX: false, flipY: false, originX: 0, originY: 0, w: 16, h: 16 };
    projectCases.push({ cam, sprite: spr, world: worldQuad(spr), src: [0, 0, 16, 16], ...phaserQuad(cam, spr) });
  }
}
writeJson(join(OUT, 'project.json'), { meta: { source: 'Phaser 4.2.1 TransformMatrix + TransformerImage.run glue', count: projectCases.length }, cases: projectCases }, false);
log('project.json', projectCases.length);

/* ------------------------------------------------------------------ cull.json ------------- */

const rendererFile = join(REPO, 'client', 'src', 'render', 'PhaserRenderer.ts');
const TILE_SIZE = extractConst(join(REPO, 'shared', 'src', 'office', 'constants.ts'), 'TILE_SIZE') as number;
const { fn: cullStatics, source: cullSource } = extractMethod<(this: any) => void>(rendererFile, 'cullStatics', { TILE_SIZE });

const cullCases: unknown[] = [];
for (let c = 0; c < 24; c++) {
  const n = pick([0, 1, 5, 40, 120]);
  const boxes = new Float32Array(n * 4);
  for (let i = 0; i < n; i++) {
    const x = range(-200, 2500), y = range(-200, 1800), w = pick([16, 16, 32, 48, 64, 200]), h = pick([16, 32, 16, 64]);
    boxes[i * 4] = x; boxes[i * 4 + 1] = y; boxes[i * 4 + 2] = x + w; boxes[i * 4 + 3] = y + h;
  }
  const statics = Array.from({ length: n }, () => ({ visible: true, setVisible(v: boolean) { this.visible = v; } }));
  const self: any = { staticBox: boxes, statics, culledView: '', drawn: n, scene: { cameras: { main: { worldView: { x: 0, y: 0, right: 0 } } } } };
  // A scripted camera walk: tiny steps inside a quantum, steps across it, jumps, and a zoomed view.
  const steps: { x: number; y: number; w: number; h: number }[] = [];
  let x = range(-100, 1500), y = range(-100, 900);
  let w = pick([933.33, 700, 1400, 466.66, 100]), h = pick([542, 406.5, 813, 271, 100]);
  for (let s = 0; s < 30; s++) {
    const r = rnd();
    if (r < 0.3) { x += range(-3, 3); y += range(-3, 3); }
    else if (r < 0.7) { x += range(-40, 40); y += range(-40, 40); }
    else if (r < 0.85) { x = range(-300, 2400); y = range(-300, 1700); }
    else { const z = pick([0.5, 1, 1.5, 2, 4]); w = 1400 / z; h = 813 / z; }
    steps.push({ x, y, w, h });
  }
  const expect = steps.map((v) => {
    self.scene.cameras.main.worldView = { x: v.x, y: v.y, right: v.x + v.w };
    // The method also reads `view.right` only; bottom is `y + height` in Phaser, supplied through a getter:
    Object.defineProperty(self.scene.cameras.main.worldView, 'bottom', { value: v.y + v.h, configurable: true });
    const before = self.culledView;
    cullStatics.call(self);
    return { recomputed: self.culledView !== before, key: self.culledView, visible: statics.map((o) => (o.visible ? '1' : '0')).join(''), drawn: self.drawn };
  });
  cullCases.push({ boxes: Array.from(boxes), steps, expect });
}
writeJson(join(OUT, 'cull.json'), { meta: { source: 'client/src/render/PhaserRenderer.ts cullStatics, run from its own text', method: cullSource }, cases: cullCases }, false);
log('cull.json', cullCases.length);

/* ------------------------------------------------------------------ sort.json ------------- */

// DisplayList.depthSort: StableSort(list, (a, b) => a._depth - b._depth) IN PLACE, every frame, so a tie
// resolves to whatever order the previous frame left. Replay it over a scripted move sequence.
const sortByDepth = (a: { depth: number }, b: { depth: number }) => a.depth - b.depth;
const depths = [0, 1, 2, 3, 3.5, 4, 100.5, -100000, 50.5, 50];
const kindNames = ['ground', 'decal', 'image', 'wall', 'label', 'furniture', 'kart', 'character', 'pet', 'effect'];
const list: { id: number; kind: string; depth: number }[] = [];
for (let i = 0; i < 48; i++) list.push({ id: i, kind: kindNames[Math.min(9, Math.floor((i / 48) * 10))], depth: pick(depths) });
const frames: { moves: [number, number][]; order: number[] }[] = [];
const initial = list.map((o) => ({ ...o }));
list.sort(sortByDepth);
frames.push({ moves: [], order: list.map((o) => o.id) });
for (let f = 0; f < 80; f++) {
  const moves: [number, number][] = [];
  const nmove = pick([0, 1, 3, 8]);
  for (let m = 0; m < nmove; m++) {
    const o = pick(list);
    const d = pick(depths);
    o.depth = d;
    moves.push([o.id, d]);
  }
  list.sort(sortByDepth);
  frames.push({ moves, order: list.map((o) => o.id) });
}
// The statics case: creation order is the tie-break, which (kind, id) reproduces when ids are creation indices.
const statics = Array.from({ length: 200 }, (_, i) => ({ id: i, kind: kindNames[Math.min(4, Math.floor((i / 200) * 5))], depth: pick(depths) }));
const staticsExpect = statics.map((o) => ({ ...o })).sort(sortByDepth).map((o) => o.id);
writeJson(join(OUT, 'sort.json'), {
  meta: { source: 'Array.prototype.sort (stable) with DisplayList.sortByDepth, replayed in place per frame', kinds: kindNames },
  history: { initial, frames },
  statics: { items: statics, expect: staticsExpect },
});
log('sort.json', frames.length, 'frames');
