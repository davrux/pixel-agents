/**
 * pa-assets' golden tables, from the unchanged TypeScript original (see gen.sh).
 */
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { FIXTURES, NATIVE, REPO, importShared, log, writeJson } from '../../tools/lib/env.mts';
import { extractFn, sliceFunction } from '../../tools/lib/extract.mts';

const OUT = join(NATIVE, 'crates', 'pa-assets', 'tests', 'fixtures');
const SHEET_STORE = join(REPO, 'client/src/art/sheetStore.ts');
const SPRITES = join(REPO, 'client/src/render/sprites.ts');

/* ---- cells.json: sheetStore.ts -------------------------------------------------------------------- */
{
  const { sheetRowForDir } = await importShared('office/sprites/poseFrames.ts');
  const sheets = new Map<string, any>();
  const calls: Array<{ src: any; opts: any }> = [];
  const atlasFromImage = (_scene: unknown, _bitmap: unknown, src: any, opts: any) => {
    calls.push({ src: { ...src }, opts: { mirror: opts.mirror, shiftY: opts.shiftY } });
    return { key: 'atlas', frame: `f${calls.length}` };
  };
  const scope = { sheets, sheetRowForDir, atlasFromImage };
  const registerSheet = extractFn<(id: string, bitmap: any, fw: number, fh: number) => void>(SHEET_STORE, 'registerSheet', scope).fn;
  const sheetCellFrame = extractFn<(scene: any, id: string, dir: number, col: number, seated?: boolean) => any>(SHEET_STORE, 'sheetCellFrame', scope).fn;
  const sheetRowFrame = extractFn<(scene: any, id: string, row: number, col: number) => any>(SHEET_STORE, 'sheetRowFrame', scope).fn;
  const scene = { textures: { exists: () => true } };

  const geoms = [
    { name: 'character', w: 112, h: 128, fw: 16, fh: 32 },
    { name: 'character-3-rows', w: 112, h: 96, fw: 16, fh: 32 },
    { name: 'character-1-row', w: 112, h: 32, fw: 16, fh: 32 },
    { name: 'character-2-rows', w: 112, h: 64, fw: 16, fh: 32 },
    { name: 'pet', w: 128, h: 64, fw: 16, fh: 16 },
    { name: 'pet-3-rows', w: 128, h: 48, fw: 16, fh: 16 },
    { name: 'odd-size', w: 100, h: 100, fw: 16, fh: 32 },
    { name: 'smaller-than-a-frame', w: 10, h: 10, fw: 16, fh: 32 },
    { name: 'big-frames', w: 448, h: 256, fw: 64, fh: 64 },
    { name: 'wide', w: 1024, h: 128, fw: 16, fh: 32 },
    { name: 'tiny-frame', w: 16, h: 16, fw: 16, fh: 4 },
    { name: 'vehicle', w: 40, h: 64, fw: 40, fh: 32 },
    { name: 'effect', w: 128, h: 32, fw: 32, fh: 32 },
    { name: 'phoenix', w: 144, h: 32, fw: 24, fh: 32 },
  ];
  const dirs = [-1, 0, 1, 2, 3, 4, 7, 255, 1.5];
  const cell: any[] = [];
  const layer: any[] = [];
  let n = 0;
  for (const g of geoms) {
    const probe = `probe-${n++}`;
    registerSheet(probe, { width: g.w, height: g.h }, g.fw, g.fh);
    const { cols, rows } = sheets.get(probe);
    for (const dir of dirs) {
      for (let col = -3; col <= Math.min(cols + 3, 70); col++) {
        for (const seated of [false, true]) {
          const id = `c-${n++}`;
          registerSheet(id, { width: g.w, height: g.h }, g.fw, g.fh);
          calls.length = 0;
          sheetCellFrame(scene, id, dir, col, seated);
          if (calls.length !== 1) throw new Error('expected exactly one atlasFromImage call');
          const c = calls[0];
          cell.push({ g: g.name, dir, col, seated, x: c.src.x, y: c.src.y, w: c.src.w, h: c.src.h, mirror: c.opts.mirror, shiftY: c.opts.shiftY });
        }
      }
    }
    for (let row = -2; row <= rows + 2; row++) {
      for (let col = -2; col <= Math.min(cols + 2, 70); col++) {
        const id = `r-${n++}`;
        registerSheet(id, { width: g.w, height: g.h }, g.fw, g.fh);
        calls.length = 0;
        sheetRowFrame(scene, id, row, col);
        const c = calls[0];
        layer.push({ g: g.name, row, col, x: c.src.x, y: c.src.y, w: c.src.w, h: c.src.h, mirror: c.opts.mirror ?? false, shiftY: c.opts.shiftY ?? 0 });
      }
    }
    // The cache key of sheetCellFrame is `${seated?'s':''}${wantRow}:${c}` (the DIRECTION row): the same sheet asked
    // twice for the same key is ONE atlasFromImage call.
  }
  const geometry = geoms.map((g) => {
    const id = `geom-${g.name}`;
    registerSheet(id, { width: g.w, height: g.h }, g.fw, g.fh);
    const s = sheets.get(id);
    return { ...g, cols: s.cols, rows: s.rows };
  });
  // Caching: ask for the same cell twice, and for left and right of a three-row sheet.
  const cache: any[] = [];
  {
    const id = 'cache-3row';
    registerSheet(id, { width: 112, height: 96 }, 16, 32);
    calls.length = 0;
    sheetCellFrame(scene, id, 1, 2, false); // left
    sheetCellFrame(scene, id, 1, 2, false); // left again: a hit
    sheetCellFrame(scene, id, 2, 2, false); // right: another key although the same source row
    sheetCellFrame(scene, id, 1, 2, true); // seated left: another key
    cache.push({ sheet: { w: 112, h: 96, fw: 16, fh: 32 }, asks: [[1, 2, false], [1, 2, false], [2, 2, false], [1, 2, true]], atlasCalls: calls.length });
  }
  writeJson(join(OUT, 'cells.json'), { source: 'client/src/art/sheetStore.ts', geometry, cell, layer, cache });
  log(`cells.json: ${cell.length} cell rows, ${layer.length} layer rows`);
}

/* ---- sheet_frame.json: sprites.ts sheetFrame ------------------------------------------------------- */
{
  const sheets = new Map<string, any>();
  const added: any[] = [];
  const scope = { sheets };
  const sheetFrame = extractFn<(ref: { sheet: string; row: number; col: number }) => any>(SPRITES, 'sheetFrame', scope).fn;
  const configs = [
    { name: 'floor', w: 1168, h: 196, spacing: 2, margin: 0, tileW: 16, tileH: 16, cols: 65, rows: 11 },
    { name: 'scenery', w: 216, h: 18, spacing: 2, margin: 1, tileW: 16, tileH: 16, cols: 12, rows: 1 },
    { name: 'track', w: 648, h: 18, spacing: 2, margin: 1, tileW: 16, tileH: 16, cols: 36, rows: 1 },
    { name: 'wall', w: 1424, h: 1362, spacing: 6, margin: 0, tileW: 16, tileH: 32, cols: 65, rows: 36 },
    { name: 'decal-overworld', w: 718, h: 646, spacing: 2, margin: 0, tileW: 16, tileH: 16, cols: 40, rows: 36 },
    { name: 'collision', w: 16, h: 16, spacing: 0, margin: 0, tileW: 16, tileH: 16, cols: 1, rows: 1 },
    { name: 'odd', w: 100, h: 70, spacing: 3, margin: 2, tileW: 10, tileH: 12, cols: 9, rows: 5 },
  ];
  const rows: any[] = [];
  for (const c of configs) {
    sheets.set(c.name, {
      key: `sheet_${c.name}`,
      tex: {
        width: c.w,
        height: c.h,
        has: (f: string) => added.some((a) => a.sheet === c.name && a.frame === f),
        add: (frame: string, _src: number, x: number, y: number, w: number, h: number) => { added.push({ sheet: c.name, frame, x, y, w, h }); },
      },
      spacing: c.spacing, margin: c.margin, tileW: c.tileW, tileH: c.tileH,
    });
    for (let row = 0; row <= c.rows + 1; row++) {
      for (let col = 0; col <= c.cols + 1; col++) {
        added.length = 0;
        const r = sheetFrame({ sheet: c.name, row, col });
        // a second call is the cached one
        const again = sheetFrame({ sheet: c.name, row, col });
        if (JSON.stringify(r) !== JSON.stringify(again)) throw new Error('sheetFrame is not stable');
        const a = added.find((x) => x.sheet === c.name);
        rows.push({ sheet: c.name, row, col, rect: r && a ? { x: a.x, y: a.y, w: a.w, h: a.h } : null, frame: r?.frame ?? null });
      }
    }
  }
  // an unregistered sheet
  const none = sheetFrame({ sheet: 'nope', row: 0, col: 0 });
  writeJson(join(OUT, 'sheet_frame.json'), { source: 'client/src/render/sprites.ts sheetFrame', configs, rows, unregistered: none });
  log(`sheet_frame.json: ${rows.length} rows`);
}

/* ---- prefetch.json: what the loading phase asks for ------------------------------------------------- */
{
  const cat = await importShared('office/layout/furnitureCatalog.ts');
  const assets = JSON.parse(readFileSync(join(FIXTURES, 'inputs', 'furnitureAssets.json'), 'utf8'));
  let refs: Record<string, any> = {};
  cat.onSpriteRefs((r: any) => { refs = Object.fromEntries(Object.entries(r ?? {})); });
  cat.buildDynamicCatalog({ catalog: assets.catalog, spriteRefs: assets.spriteRefs });
  const maps: Record<string, any> = {};
  for (const zone of ['uponu', 'raceway', 'monza']) {
    const layout = JSON.parse(readFileSync(join(FIXTURES, 'inputs', `layout-${zone}.json`), 'utf8'));
    // runLoadingPhase, OfficeScene.ts:790-803, with the shared functions it calls
    const ids = new Set<string>();
    for (const f of layout.furniture ?? []) {
      ids.add(f.id);
      const on = cat.resolveOnState(f, cat.entryFor(f));
      if (on !== f.id) ids.add(on);
    }
    for (const d of layout.decals ?? []) ids.add(d.id);
    // prefetchRefImages, sprites.ts:611-625, with nothing fetched yet
    const wanted = new Set<string>();
    for (const id of ids) {
      const ref = refs[id];
      if (ref) wanted.add(ref.img);
    }
    const named = new Set<string>([...(layout.floorSets ?? []), ...(layout.wallSets ?? [])]);
    maps[zone] = { ids: [...ids], images: [...wanted], namedSets: [...named] };
  }
  writeJson(join(OUT, 'prefetch.json'), { source: 'client/src/scenes/OfficeScene.ts runLoadingPhase + loadSheetsFor, sprites.ts prefetchRefImages', maps });
  log(`prefetch.json: ${Object.entries(maps).map(([z, m]: any) => `${z} ${m.ids.length} ids ${m.images.length} images`).join(', ')}`);
}
void sliceFunction;
