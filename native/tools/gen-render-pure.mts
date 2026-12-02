/**
 * Golden tables for the renderer's pure functions that live in client modules which cannot be imported
 * under Node (they import Phaser, which needs a window). Each function's own source text is sliced out of
 * the TypeScript original and executed (see lib/extract.mts); nothing is re-implemented.
 *
 *   fixtures/render/render_pure.json
 *
 * Covered: warpFx (warpBandScrollY/X, warpBodyAlpha, warpBodyTransform, warpOverlayAlpha),
 * markerIcons.markerResolution, helmetArt (derivedHelmet, paint) over all 60 helmets and over the colours
 * read off every served character sheet, and the cull/follow arithmetic that is in plain functions.
 * NOT covered (they need a Phaser scene or a browser): sheetFrame, spriteTexture/atlas packing, the
 * Phaser TimeStep smoother, BaseCamera clamp, TileSprite quad snapping. See fixtures/README.md.
 */
import { join } from 'node:path';

import { extractConst, extractFn } from './lib/extract.mts';
import { FIXTURES, REPO, importFromServer, importShared, log, writeJson } from './lib/env.mts';
import { bearer, getBytes } from './lib/inputs.mts';

const CLIENT = join(REPO, 'client', 'src');
const warpFile = join(CLIENT, 'render/warpFx.ts');
const helmetFile = join(CLIENT, 'render/helmetArt.ts');
const markerFile = join(CLIENT, 'render/markerIcons.ts');
const { PNG } = await importFromServer<any>('pngjs');
const matrix = await importShared('office/engine/matrixEffect.ts');
const helmets = await importShared('office/race/helmets.ts');
const sheets: any[] = JSON.parse((await import('node:fs')).readFileSync(join(FIXTURES, 'inputs', 'sheets.json'), 'utf8'));

const run = (f: () => unknown) => { try { return { expect: f() }; } catch (e) { return { throws: `${(e as Error).name}: ${(e as Error).message}` }; } };

/* ---------- warpFx ---------- */
const NO_TRANSFORM = extractConst(warpFile, 'NO_TRANSFORM');
const FLICKER_FPS = extractConst(warpFile, 'FLICKER_FPS');
const FLICKER_VISIBILITY_THRESHOLD = extractConst(warpFile, 'FLICKER_VISIBILITY_THRESHOLD');
const FLICKER_DIM = extractConst(warpFile, 'FLICKER_DIM');
const warpProgress = matrix.warpProgress;
const scope = { warpProgress, NO_TRANSFORM, FLICKER_FPS, FLICKER_VISIBILITY_THRESHOLD, FLICKER_DIM };
const bandY = extractFn(warpFile, 'warpBandScrollY', scope).fn;
const bandX = extractFn(warpFile, 'warpBandScrollX', scope).fn;
const bodyAlpha = extractFn(warpFile, 'warpBodyAlpha', scope).fn;
const bodyTransform = extractFn(warpFile, 'warpBodyTransform', scope).fn;
const overlayAlpha = extractFn(warpFile, 'warpOverlayAlpha', scope).fn;

const styles = ['matrix', 'beam', 'phoenix', 'implode', 'smoke', 'fold', '', 'zzz', null, undefined];
const phases = ['spawn', 'despawn'];
// Timers: every millisecond for the first 20 ms, then every 5 ms to 1.2 s (past every style's duration).
const timers: number[] = [];
for (let ms = 0; ms <= 1200; ms++) if (ms <= 20 || ms % 5 === 0) timers.push(ms / 1000);
const overlayIds = [0, 1, 7, 255, 300];
const curves = styles.flatMap((warpStyle) => phases.map((matrixEffect) => {
  const at = (t: number, id = 0) => ({ id, warpStyle, matrixEffect, matrixEffectTimer: t });
  return {
    warpStyle, matrixEffect, timers,
    bodyAlpha: timers.map((t) => run(() => bodyAlpha(at(t))).expect),
    bodyTransform: timers.map((t) => run(() => bodyTransform(at(t))).expect),
    overlayAlpha: Object.fromEntries(overlayIds.map((id) => [id, timers.map((t) => run(() => overlayAlpha(at(t, id))).expect)])),
  };
}));
const progresses = Array.from({ length: 41 }, (_, i) => i / 40).concat([-0.5, 1.5]);
const frameHs = [16, 32, 48, 64];
const bandPxs = [28, 40];

/* ---------- markerResolution ---------- */
const markerRes = extractFn(markerFile, 'markerResolution', { MAX_RES: extractConst(markerFile, 'MAX_RES') }).fn;
const zooms: number[] = [];
for (let z = 0.2; z <= 20.001; z += 0.05) zooms.push(Math.round(z * 100) / 100);
zooms.push(1, 1.5, 2, 3, 4, 14, 0, -1, NaN);

/* ---------- helmetArt ---------- */
const paint = extractFn<(style: any, pattern: string, size: number) => string[][]>(helmetFile, 'paint', { hex: extractConst(helmetFile, 'hex') }).fn;

const helmetRows = helmets.HELMETS.flatMap((h: any) => [14, 16, 28].map((size) => ({ input: { id: h.id, size, style: h }, expect: paint(h, h.pattern, size) })));
// The colours of every served character sheet's top-left (down, column 0) frame, as '#rrggbb[aa]' / ''.
async function framePixels(png: Uint8Array, w: number, h: number): Promise<string[][]> {
  const img = PNG.sync.read(Buffer.from(png));
  const out: string[][] = [];
  for (let y = 0; y < h; y++) {
    const row: string[] = [];
    for (let x = 0; x < w; x++) {
      const i = (y * img.width + x) * 4;
      const a = img.data[i + 3];
      if (a === 0) row.push('');
      else {
        const hx = [img.data[i], img.data[i + 1], img.data[i + 2]].map((v: number) => v.toString(16).padStart(2, '0')).join('');
        row.push(`#${hx}${a < 255 ? a.toString(16).padStart(2, '0') : ''}`);
      }
    }
    out.push(row);
  }
  return out;
}
const token = await bearer();
const derived: unknown[] = [];
for (const s of sheets.filter((x) => x.kind === 'character')) {
  const bytes = await getBytes(s.url.replace(/\?.*/, ''), token);
  const px = await framePixels(bytes, s.artFrame.w, s.artFrame.h);
  // a fresh cache per call: derivedHelmet memoises per skin id, which is a property of the client's session, not of the function
  const fn = extractFn<(skin: string, pixels: string[][] | null) => any>(helmetFile, 'derivedHelmet', { derivedCache: new Map() }).fn;
  derived.push({ input: { skin: s.id, pixels: px }, expect: fn(s.id, px) });
}
const synthetic: Array<[string, string[][] | null]> = [
  ['null', null], ['empty', []], ['blank', [['', ''], ['', '']]], ['one-row', [['#112233', '#112233', '#445566']]],
  ['same-shell-trim', [['', ''], ['#aa0000', '#aa0000'], ['#aa0000', '#aa0000'], ['#aa0000', '#aa0000'], ['#aa0000', '#aa0000']]],
  ['tie', [['#010101', '#020202'], ['#010101', '#020202'], ['#030303', '#040404']]],
];
for (const [name, px] of synthetic) {
  const fn = extractFn<(skin: string, pixels: string[][] | null) => any>(helmetFile, 'derivedHelmet', { derivedCache: new Map() }).fn;
  derived.push({ input: { skin: `synthetic:${name}`, pixels: px }, expect: fn(`synthetic:${name}`, px) });
}
const derivedPaint = (derived as any[]).map((d) => ({ input: { colours: d.expect, pattern: 'plain', size: 14 }, expect: paint(d.expect, 'plain', 14) }));

writeJson(join(FIXTURES, 'render', 'render_pure.json'), {
  meta: {
    sources: ['client/src/render/warpFx.ts', 'client/src/render/markerIcons.ts', 'client/src/render/helmetArt.ts'],
    method: 'function source sliced from the original and executed (lib/extract.mts); constants likewise',
    note: 'bit-exact f64 expected from the same V8 arithmetic; the Rust port should compare with a 1e-12 relative tolerance where powf/cos/sin are involved',
  },
  warpBandScrollY: progresses.flatMap((p) => frameHs.flatMap((h) => bandPxs.map((b) => ({ input: { progress: p, frameH: h, bandPx: b }, ...run(() => bandY(p, h, b)) })))),
  warpBandScrollX: [0, 1, 2, 7, 255, 300, 1000, -3, 4294967295].flatMap((id) => [16, 32, 48, 64].map((w) => ({ input: { id, frameW: w }, ...run(() => bandX(id, w)) }))),
  warpCurves: curves,
  markerResolution: zooms.map((z) => ({ input: z, ...run(() => markerRes(z)) })),
  helmetPaint: helmetRows,
  derivedHelmet: derived,
  helmetPaintDerived: derivedPaint,
  constants: { FLICKER_FPS, FLICKER_VISIBILITY_THRESHOLD, FLICKER_DIM, NO_TRANSFORM },
});
void matrix;
log('render_pure.json written');
