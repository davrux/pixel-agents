/**
 * Golden fixtures for pa-tiled: runs the TypeScript importer, sanitizer, migration and size check
 * over every bundled zone map plus hand-made cases, and writes what they produce. The Rust tests
 * (`crates/pa-tiled/tests/golden.rs`) replay the same inputs and must produce equal JSON.
 *
 * Read-only on the world: no store is opened (the pipeline of importZoneTmj is replayed here
 * without its two stores), the atlas is never baked, and the data dir is a throwaway.
 *
 * Usage (from server/):
 *   node --import ./test-data-dir.mjs --import tsx ../rust/crates/pa-tiled/tools/golden.mts
 */
import * as crypto from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import * as zlib from 'node:zlib';

import { buildDynamicCatalog, getCatalogEntry } from '../../../../shared/src/office/layout/furnitureCatalog.js';
import { deserializeLayout, migrateLayout, serializeLayout } from '../../../../shared/src/office/layout/layoutSerializer.js';
import type { OfficeLayout } from '../../../../shared/src/office/types.js';
import { loadFurnitureTilesets } from '../../../../server/src/assetLoader.js';
import { sanitizeLayoutActions, sanitizeLayoutImages, sanitizeLayoutTexts } from '../../../../server/src/layoutSanitize.js';
import { importTmjToLayout } from '../../../../server/src/tiled/mapBridge.js';
import { loadTiledRegistry } from '../../../../server/src/tiled/tiledRegistry.js';
import { mapSizeRefusal } from '../../../../server/src/tiled/zonePushApi.js';

const ROOT = path.resolve(import.meta.dirname, '..', '..', '..', '..');
const TILED = path.join(ROOT, 'assets', 'tiled');
const OUT = path.join(import.meta.dirname, '..', 'tests', 'golden');

const loaded = await loadFurnitureTilesets(ROOT);
if (!loaded) throw new Error('no furniture tilesets');
buildDynamicCatalog({ catalog: loaded.catalog, sprites: Object.fromEntries(loaded.sprites) } as never);
const registry = loadTiledRegistry(ROOT);

const readImage = (rel: string): Buffer | null => {
  const p = path.join(TILED, rel);
  return fs.existsSync(p) ? fs.readFileSync(p) : null;
};

/** The import plus the rest of importZoneTmj's pipeline, minus the stores. */
function runImport(tmj: Record<string, unknown>) {
  const r = importTmjToLayout(tmj, registry, readImage);
  const normalized = deserializeLayout(serializeLayout(r.layout));
  const sanitized = sanitizeLayoutImages(sanitizeLayoutActions(sanitizeLayoutTexts(normalized as unknown as Record<string, unknown>)));
  return {
    layout: JSON.parse(serializeLayout(r.layout)),
    images: r.images.map((i) => ({
      imageId: i.imageId,
      label: i.label,
      src: i.src,
      bytes: i.buffer.length,
      sha256: crypto.createHash('sha256').update(i.buffer).digest('hex'),
    })),
    mapName: r.mapName,
    notices: r.notices,
    sanitized: JSON.parse(JSON.stringify(sanitized)),
  };
}

// ── Bundled zone maps ──
const zones: Record<string, unknown> = {};
for (const file of fs.readdirSync(path.join(TILED, 'zones')).filter((f) => f.endsWith('.tmj')).sort()) {
  const tmj = JSON.parse(fs.readFileSync(path.join(TILED, 'zones', file), 'utf-8'));
  zones[file] = runImport(tmj);
}

// ── Hand-made maps: the int tests' shapes, plus every refusal and notice ──
const tsFiles = ['floor-endesga.tsj', 'wall-metro-endesga.tsj', 'furniture-chairs.tsj', 'furniture-kitchens.tsj', 'decal.tsj', 'images.tsj', 'decal-race.tsj'];
const tilesets: Array<{ firstgid: number; source: string }> = [];
{
  let gid = 1;
  for (const f of tsFiles) {
    tilesets.push({ firstgid: gid, source: `../${f}` });
    gid += registry.bySource(f)!.tileCount;
  }
}
const gidOf = (file: string, local: number): number => tilesets.find((t) => t.source === `../${file}`)!.firstgid + local;
const gidById = (id: string): number => {
  for (const f of tsFiles) {
    const ts = registry.bySource(f)!;
    const i = ts.tiles.findIndex((t) => t?.props?.id === id);
    if (i >= 0) return gidOf(f, i);
  }
  throw new Error(`no tile ${id}`);
};
const H = 0x80000000;
const V = 0x40000000;
const D = 0x20000000;
const C = 12;
const R = 10;
const blank = (): number[] => new Array(C * R).fill(0);
const furn = (id: string, col: number, bottomRow: number, extra: Record<string, unknown> = {}) => {
  const e = getCatalogEntry(id)!;
  return { id: 1, gid: gidById(id), x: col * 16, y: (bottomRow + 1) * 16, width: e.width, height: e.height, rotation: 0, name: '', visible: true, ...extra };
};

const ground = blank();
ground[0] = gidOf('floor-endesga.tsj', 3);
ground[1] = gidOf('floor-endesga.tsj', 70) + H;
ground[2] = gidOf('floor-endesga.tsj', 5) + V + D;
ground[3] = gidOf('wall-metro-endesga.tsj', 0); // 16×32: refused as ground
ground[4] = gidOf('furniture-chairs.tsj', 0); // a collection: refused as ground
ground[5] = 99999; // past every tileset: VOID
const lattice = blank();
lattice[C + 1] = gidOf('wall-metro-endesga.tsj', 65 * 6 + 2); // piece 6 = E+S, swatch 1
lattice[C + 2] = gidOf('wall-metro-endesga.tsj', 65 * 10) + H; // piece 10 = E+W, mirrored
lattice[2 * C + 3] = gidOf('wall-metro-endesga.tsj', 65 * 17); // a face piece on the lattice
const faces = blank();
faces[3 * C + 4] = gidOf('wall-metro-endesga.tsj', 65 * 16 + 3);
const collision = blank();
collision[7] = 1;
const decalA = blank();
decalA[5 * C + 2] = gidById('METRO_OUT_11'); // 32×32
decalA[5 * C + 3] = gidById('METRO_OUT_11') + D + H; // square: turns
decalA[6 * C + 4] = gidById('METRO_OUT_18') + D; // 32×16: the turn is dropped
decalA[7 * C + 5] = gidById('CUSHIONED_BENCH'); // furniture art with behaviour
decalA[8 * C + 6] = gidOf('floor-endesga.tsj', 1); // no id: skipped
const decalB = blank();
decalB[9 * C + 1] = gidById('RACE_TREE') + V;
const surfRough = blank();
surfRough[0] = 1;
surfRough[1] = 5;
const surfIce = blank();
surfIce[1] = 1;
surfIce[2] = 1;

const synthetic: Record<string, Record<string, unknown>> = {
  everything: {
    width: C,
    height: R,
    tilesets,
    properties: [
      { name: 'mapName', type: 'string', value: 'Synth' },
      { name: 'laps', type: 'string', value: '3.7' },
    ],
    layers: [
      { name: 'G', class: 'GroundLayer', type: 'tilelayer', data: ground },
      { name: 'Flat', class: 'DecalLayer', type: 'tilelayer', data: decalA },
      { name: 'Standing', class: 'DecalLayer', type: 'tilelayer', data: decalB, properties: [{ name: 'occludes', type: 'bool', value: true }] },
      { name: 'L', class: 'WallLatticeLayer', type: 'tilelayer', data: lattice },
      { name: 'F', class: 'WallFaceLayer', type: 'tilelayer', data: faces },
      { name: 'Col', class: 'CollisionLayer', type: 'tilelayer', data: collision },
      { name: 'Rough', class: 'SurfaceLayer', type: 'tilelayer', data: surfRough, properties: [{ name: 'surface', type: 'string', value: 'rough' }] },
      { name: 'Ice', class: 'SurfaceLayer', type: 'tilelayer', data: surfIce, properties: [{ name: 'surface', type: 'string', value: 'ice' }] },
      { name: 'Lava', class: 'SurfaceLayer', type: 'tilelayer', data: surfIce, properties: [{ name: 'surface', type: 'string', value: 'lava' }] },
      {
        name: 'Furniture',
        type: 'objectgroup',
        objects: [
          furn('SOFA_BACK', 1, 1),
          furn('SOFA_BACK', 4, 1, { rotation: 90 }),
          furn('SOFA_BACK', 7, 2, { rotation: 180, gid: gidById('SOFA_BACK') + H }),
          furn('SOFA_BACK', 9, 4, { rotation: -90 }),
          furn('SOFA_BACK', 2, 5, { rotation: 37 }),
          furn('ESPRESSO_MACHINE', 5, 5),
          furn('ESPRESSO_MACHINE', 8, 7, { rotation: 90 }),
          furn('ESPRESSO_MACHINE', 3, 8, { width: 16, height: 16, name: 'Small one', opacity: 0.5 }),
          furn('ESPRESSO_MACHINE', 6, 8, { rotation: 22.25 }),
          furn('CUSHIONED_BENCH', 0, 9, {
            gid: gidById('CUSHIONED_BENCH') + V,
            properties: [
              { name: 'id', type: 'string', value: 'STALE' },
              { name: 'canSitOn', type: 'bool', value: false },
              { name: 'sitFacing', type: 'string', value: 'N' },
              { name: 'approachSides', type: 'string', value: 'N,X,E' },
              { name: 'approachThrough', type: 'bool', value: true },
              { name: 'actionKind', type: 'string', value: 'spawnPoint' },
              { name: 'onState', type: 'string', value: 'ON_ID' },
              { name: 'backgroundTiles', type: 'int', value: 2 },
            ],
          }),
          { id: 9, type: 'FurnitureObject', x: 160, y: 16, width: 16, height: 16, properties: [{ name: 'id', type: 'string', value: 'NO_GID_PIECE' }] },
          furn('WOODEN_CHAIR_FRONT', 10, 9, {
            properties: [
              { name: 'actionKind', type: 'string', value: 'iframe' },
              { name: 'actionUrl', type: 'string', value: 'http://not-https.example' },
            ],
          }),
        ],
      },
      {
        name: 'Actions',
        type: 'objectgroup',
        objects: [
          { id: 20, type: 'ActionArea', x: 0, y: 0, width: 48, height: 32, properties: [{ name: 'actionKind', type: 'string', value: 'meetingRoom' }, { name: 'actionVideo', type: 'bool', value: true }, { name: 'meetingRoomName', type: 'string', value: '  Big   room  ' }] },
          { id: 21, type: 'ActionArea', x: 24, y: 8, point: true, properties: [{ name: 'actionKind', type: 'string', value: 'raceGate' }, { name: 'actionGate', type: 'int', value: 300 }] },
          { id: 22, type: 'ActionArea', x: 168, y: 140, width: 64, height: 64, properties: [{ name: 'actionKind', type: 'string', value: 'raceStart' }, { name: 'actionSlot', type: 'int', value: 2 }, { name: 'actionDir', type: 'int', value: 450 }] },
          { id: 23, type: 'ActionArea', x: 64, y: 64, width: 16, height: 16, properties: [{ name: 'actionKind', type: 'string', value: 'tvScreen' }, { name: 'actionScreen', type: 'string', value: '1,2,30,20' }] },
          { id: 24, type: 'ActionArea', x: 80, y: 64, properties: [{ name: 'actionKind', type: 'string', value: 'portal' }] },
          { id: 25, type: 'ActionArea', x: 96, y: 64, width: 16, height: 16, properties: [{ name: 'actionKind', type: 'string', value: 'appliance' }, { name: 'actionPose', type: 'string', value: 'drink' }] },
          { id: 26, type: 'ActionArea', x: 112, y: 64, width: 16, height: 16, properties: [{ name: 'actionKind', type: 'string', value: 'spawnPoint' }] },
          { id: 27, type: 'ActionArea', x: 128, y: 64, width: 16, height: 16, properties: [{ name: 'actionKind', type: 'string', value: 'iframe' }, { name: 'actionUrl', type: 'string', value: 'https://ok.example/x' }] },
        ],
      },
      {
        name: 'Text',
        type: 'objectgroup',
        objects: [
          { id: 30, x: 10, y: 20, width: 64, height: 16, rotation: -30, text: { text: 'Hello   world', fontfamily: 'serif', pixelsize: 40, color: '#80ff0000' } },
          { id: 31, x: 10, y: 40, text: { text: 'Default box', fontfamily: "'FS Pixel Sans', monospace", color: 'nope' }, type: 'Image', properties: [{ name: 'imageId', type: 'string', value: 'ghost' }] },
          { id: 32, x: 10, y: 60, text: { text: '   ' } },
        ],
      },
      {
        name: 'Images',
        type: 'objectgroup',
        objects: [
          { id: 40, gid: gidOf('images.tsj', 1) + H, x: 5, y: 100, width: 200, height: 37, rotation: 400, opacity: 0.25 },
          { id: 41, gid: gidOf('images.tsj', 0), x: 0, y: 50, width: 144, height: 90 },
          { id: 42, type: 'Image', x: 3, y: 30, width: 10, height: 10, properties: [{ name: 'imageId', type: 'string', value: 'not_on_disk' }] },
          { id: 43, type: 'Image', x: 3, y: 30, width: 10, height: 10 },
        ],
      },
    ],
  },
  // The appended-tileset case: the map's table ends floor-endesga at 10, so gid 11 is the next set.
  appended: {
    width: 2,
    height: 1,
    tilesets: [
      { firstgid: 1, source: '../floor-endesga.tsj' },
      { firstgid: 11, source: '../wall-metro-endesga.tsj' },
    ],
    layers: [
      { class: 'GroundLayer', type: 'tilelayer', data: [3, 11] },
      { class: 'WallLatticeLayer', type: 'tilelayer', data: [11 + 65 * 4, 0] },
    ],
  },
  empty: { width: 3, height: 2 },
};
const syntheticOut: Record<string, unknown> = {};
for (const [name, tmj] of Object.entries(synthetic)) syntheticOut[name] = { tmj, result: runImport(tmj) };

// ── Sanitize cases (raw, untrusted payloads) ──
const sanitizeInputs: Array<Record<string, unknown>> = [
  {
    version: 3,
    cols: 3,
    rows: 2,
    tiles: [0, 0, 0, 0, 0, 0],
    furniture: [
      { uid: 'a', id: 'X', col: 0, row: 0, action: { kind: 'iframe', url: '  https://a.example/' + 'x'.repeat(600) }, approachSides: ['N', 'N', 'Q', 3, 'W'], approachThrough: 'yes' },
      { uid: 'b', id: 'Y', col: 1, row: 0, action: { kind: 'appliance', pose: 'drink' }, approachSides: ['Q'], approachThrough: true },
      { uid: 'c', id: 'Z', col: 2, row: 0, action: { kind: 'meetingRoom', video: 0, meetingRoomName: 7 } },
      { uid: 'd', id: 'Z', col: 2, row: 1, action: { kind: 'raceStart', slot: 999, dir: 725.5 } },
      { uid: 'e', id: 'Z', col: 2, row: 1, action: { kind: 'raceStart', slot: -4, dir: -3 } },
      'garbage',
    ],
    tileActions: [
      { kind: 'raceGate', gate: '12.9' },
      { kind: 'tvScreen', screen: { x: 1, y: 2, w: 3, h: 4 } },
      { kind: 'tvScreen', screen: 'bad' },
      { kind: 'iframe', url: 'javascript:alert(1)' },
      { kind: 'unknownKind' },
      null,
      { kind: 'portal' },
      { kind: 'portal' },
    ],
    surfaces: { rough: [5, 1, 1, 9, -1, 2.7, 'x'], lava: [1], ice: [] },
    texts: [
      { uid: 't1', x: 1, y: 2, text: '  hi   there  ', fontSize: 100, fontFamily: 'serif', angle: -90, color: '#abcdef' },
      { uid: 't2', x: 1, y: 2, text: 'x'.repeat(60), fontSize: 8, fontFamily: "'FS Pixel Sans', monospace", angle: 720, color: '#abc' },
      { uid: 't3', x: 'a', y: 2, text: 'dropped' },
      { uid: 't4', x: 1, y: 2, text: '   ' },
      { uid: 't5', x: 1, y: 2, text: 'ok', fontSize: 'big' },
      7,
    ],
    images: [
      { uid: 'i1', x: 0, y: 0, width: 16, height: 16, imageId: 'a', src: 'png/src/images/a.png', flippedHorizontally: true, flippedVertically: 'yes', angle: -45, opacity: 0.5 },
      { uid: 'i2', x: 0, y: 0, width: 16, height: 16, imageId: 'b', src: '../etc/passwd.png', angle: 360, opacity: 1 },
      { uid: 'i3', x: 0, y: 0, width: 4000, height: 16, imageId: 'c' },
      { uid: 'i4', x: 0, y: 0, width: '16', height: 16, imageId: 'd', src: 'https://evil/x.png' },
      { uid: 'i5', x: 0, y: 0, width: 16, height: 16, imageId: '' },
      { uid: 'i6', x: 0, y: 0, width: 16, height: 16, imageId: 'e', src: 'png/x.svg', opacity: -1 },
    ],
  },
  { version: 3, cols: 2, rows: 1, tiles: [0, 0], furniture: [], surfaces: { lava: [0] } },
  { version: 3, cols: 2, rows: 1, tiles: [0, 0], furniture: [], surfaces: [1, 2], tileActions: [{ kind: 'portal' }, { kind: 'portal' }, { kind: 'portal' }] },
];
const sanitize = sanitizeInputs.map((input) => {
  const copy = JSON.parse(JSON.stringify(input));
  return { input, output: JSON.parse(JSON.stringify(sanitizeLayoutImages(sanitizeLayoutActions(sanitizeLayoutTexts(copy))))) };
});

// ── Migration cases (columnsOf / imageSrcFor are fixed tables, written into the fixture) ──
const columns: Record<string, number> = { 'floor-a': 65, 'floor-b': 1 };
const srcs: Record<string, string> = { known: 'png/src/images/known.png' };
const migrateInputs: OfficeLayout[] = [
  { version: 3, cols: 1, rows: 1, tiles: [7], furniture: [] },
  {
    version: 2,
    cols: 2,
    rows: 1,
    tiles: [1, 2],
    furniture: [],
    images: [
      { uid: 'a', x: 0, y: 0, width: 1, height: 1, imageId: 'known' },
      { uid: 'b', x: 0, y: 0, width: 1, height: 1, imageId: 'gone' },
      { uid: 'c', x: 0, y: 0, width: 1, height: 1, imageId: 'kept', src: 'png/src/images/kept.png' },
    ],
  },
  { version: 2, cols: 1, rows: 1, tiles: [1], furniture: [] },
  {
    version: 1,
    cols: 6,
    rows: 1,
    tiles: [1, 3, 255, 0, 2, 4],
    tileColors: [null, 5, null, null, 0, null],
    floorSets: ['floor-a', 'floor-b', 'floor-missing'],
    tileFloorSet: [0, 0, 0, 0, 1, 2],
    furniture: [],
  } as unknown as OfficeLayout,
  { version: 1, cols: 2, rows: 1, tiles: [1, 2], furniture: [], images: [{ uid: 'a', x: 0, y: 0, width: 1, height: 1, imageId: 'known' }] } as unknown as OfficeLayout,
  { version: 1, cols: 2, rows: 1, tiles: [1, 2], floorSets: ['floor-b'], furniture: [] } as unknown as OfficeLayout,
];
const migrate = migrateInputs.map((input) => {
  const r = migrateLayout(JSON.parse(JSON.stringify(input)), (n) => columns[n], (id) => srcs[id]);
  return { input, output: JSON.parse(JSON.stringify(r.layout)), unresolved: r.unresolved };
});

// ── Size refusals ──
const sizeInputs: unknown[] = [
  { width: 200, height: 160 },
  { width: 201, height: 10 },
  { width: 10, height: 161 },
  { width: 0, height: 10 },
  { width: 10.5, height: 10 },
  { width: '20', height: '30' },
  {},
  { width: null, height: true },
];
const sizes = sizeInputs.map((input) => ({ input, refusal: mapSizeRefusal(input as never) }));

fs.mkdirSync(OUT, { recursive: true });
// Raw deflate: the zone layouts are megabytes of repetitive JSON and a few dozen KB packed.
const write = (name: string, value: unknown): void => {
  fs.writeFileSync(path.join(OUT, name), zlib.deflateRawSync(`${JSON.stringify(value)}\n`, { level: 9 }));
  console.log(`wrote ${name} (${fs.statSync(path.join(OUT, name)).size} bytes)`);
};
write('zones.json.deflate', zones);
write('synthetic.json.deflate', { tilesets: tsFiles, maps: syntheticOut });
write('sanitize.json.deflate', sanitize);
write('migrate.json.deflate', { columns, srcs, cases: migrate });
write('sizes.json.deflate', sizes);
