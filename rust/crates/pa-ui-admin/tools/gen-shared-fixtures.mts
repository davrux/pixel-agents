/**
 * Golden fixtures for the pure parts pa-ui-admin ports, computed by the UNCHANGED TypeScript:
 * resolveCharacterSpec, resolvePetConfig, specFrameCount (characterSpec.ts), previewFrameMs
 * (poseCadence.ts), tvFrameDelay / tvGrid / tvFrameRect (tvScreen.ts), thinFrames (tvPicture.ts),
 * fleesFrom (types.ts), and the editor's sanitizeName / deriveSpecTracks, sliced out of
 * CharacterEditor.ts as written (the module itself needs a DOM).
 *
 * Run from server/: `node --import tsx ../rust/crates/pa-ui-admin/tools/gen-shared-fixtures.mts`.
 */
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = resolve(HERE, '..');
const REPO = resolve(CRATE, '../../..');
const imp = (p: string) => import(pathToFileURL(join(REPO, p)).href);
const spec = await imp('shared/src/office/sprites/characterSpec.ts');
const cadence = await imp('shared/src/office/poseCadence.ts');
const tv = await imp('shared/src/office/tvScreen.ts');
const types = await imp('shared/src/office/types.ts');
const pic = await imp('client/src/media/tvPicture.ts');
const editorSrc = readFileSync(join(REPO, 'client/src/editor/CharacterEditor.ts'), 'utf8');
const slice = (name: string): string => {
  const start = editorSrc.indexOf(`function ${name}(`);
  let depth = 0;
  for (let i = editorSrc.indexOf('{', start); i < editorSrc.length; i++) {
    if (editorSrc[i] === '{') depth++;
    if (editorSrc[i] === '}' && --depth === 0) return editorSrc.slice(start, i + 1);
  }
  throw new Error(name);
};
const strip = (s: string) => s.replace(/: [A-Za-z\[\]]+(\[\])?/g, '').replace(/\): [A-Za-z\[\]]+ \{/, ') {');
// eslint-disable-next-line no-new-func
const sanitizeName = new Function(`${strip(slice('sanitizeName'))}; return sanitizeName;`)() as (s: string) => string;
// eslint-disable-next-line no-new-func
const deriveSpecTracks = new Function(`${slice('deriveSpecTracks').replace(/: (number|TrackDef\[\]|CharacterTrack\[\])/g, '')}; return deriveSpecTracks;`)() as (n: number, d: unknown[]) => unknown;
const AGENT = [
  { name: 'walk', min: 1, play: 'pingpong', def: 3 }, { name: 'typing', min: 1, play: 'loop', def: 2 },
  { name: 'reading', min: 1, play: 'loop', def: 2 }, { name: 'coffee', min: 0, play: 'loop', def: 2 },
  { name: 'idle', min: 0, play: 'loop', def: 1 }, { name: 'sit', min: 0, play: 'loop', def: 2 },
];
const PET = [
  { name: 'walk', min: 1, play: 'pingpong', def: 3 }, { name: 'sit', min: 1, play: 'loop', def: 2 },
  { name: 'idle', min: 1, play: 'loop', def: 1 }, { name: 'talk', min: 0, play: 'loop', def: 2 },
  { name: 'drink', min: 0, play: 'loop', def: 2 },
];

const specInputs: unknown[] = [
  null, 42, 'x', [], {}, { frame: { w: 32, h: 32 } }, { frame: { w: '24', h: 2.5 } }, { frame: { w: 0, h: -3 } },
  { frame: { w: 999, h: 65 } }, { frame: 'nope' }, { frame: { w: true, h: null } }, { frame: { w: [12], h: '0x10' } },
  { tracks: [] }, { tracks: [{ name: ' walk ', frames: 4, play: 'pingpong' }, { name: '', frames: 2 }, { name: 'x', frames: 0 }] },
  { tracks: [{ name: 'a', frames: 64.4 }, { name: 'b', frames: 64.5 }, { name: 'c', frames: '3', play: 'PINGPONG' }, null, 7] },
  { frame: { w: 16, h: 16 }, tracks: [{ name: 'walk', frames: 3, play: 'pingpong' }, { name: 'sit', frames: 2, play: 'loop' }] },
  { tracks: [{ name: ' idle﻿', frames: 1.49 }, { name: 5, frames: 1 }] },
];
const petInputs: unknown[] = [
  null, 'x', {}, { active: false }, { active: 0 }, { minSec: 1, maxSec: 99999 }, { minSec: 300, maxSec: 30 },
  { minSec: '45', maxSec: 'abc', maxConcurrent: 12 }, { maxConcurrent: 0 }, { maxConcurrent: 2.5 }, { minSec: 59.5 },
  { behaviors: { chaseCats: false, fleeDogs: false, drink: false } },
  { behaviors: { chase: true, chaseCats: false, flee: 'no', rest: false, talk: 1, feedDrink: false } },
  { behaviors: 'x', active: true, minSec: null, maxSec: true },
];
const poses = ['walk', 'typing', 'reading', 'coffee', 'drink', 'sit', 'idle', 'talk', 'feed', 'scuffle', 'sleep', ''];
const delays: unknown[] = [0, 10, 10.4, 10.5, 11, 20, 99.5, 100, 9999.5, 10000, 10001, 65535, -5, 'x', NaN, Infinity, '250'];
const thinCases: number[][] = [[], [0], [50, 0, 10, 20], Array.from({ length: 48 }, (_, i) => i * 10),
  Array.from({ length: 49 }, (_, i) => (i % 7) * 30), Array.from({ length: 200 }, (_, i) => (i % 5) * 20),
  Array.from({ length: 5000 }, () => 10000), Array.from({ length: 97 }, (_, i) => i)];
const names = ['', '  Ann  ', 'a\tb   c', 'héllo wörld', 'x'.repeat(40), '  two  spaces  ', 'emoji 😀 ok', ' nbsp '];

const out = {
  note: 'computed by the TypeScript sources named in tools/gen-shared-fixtures.mts',
  spec: specInputs.map((i) => ({ input: i ?? null, out: spec.resolveCharacterSpec(i), count: spec.specFrameCount(spec.resolveCharacterSpec(i)) })),
  pet: petInputs.map((i) => ({ input: i ?? null, out: spec.resolvePetConfig(i) })),
  preview: poses.flatMap((p) => (['character', 'pet'] as const).map((k) => ({ pose: p, kind: k, ms: cadence.previewFrameMs(p, k) }))),
  delay: delays.map((d) => ({ input: typeof d === 'number' && !Number.isFinite(d) ? String(d) : d, out: tv.tvFrameDelay(d) })),
  grid: [[1, 1, 1], [128, 96, 48], [128, 96, 1], [16, 16, 48], [100, 50, 30], [3, 7, 0], [2048, 1, 5], [37, 5, 48]].map(([w, h, n]) => ({ w, h, n, out: tv.tvGrid(w, h, n), rect: tv.tvFrameRect(Math.max(0, n - 1), w, h, tv.tvGrid(w, h, n).cols) })),
  thin: thinCases.map((d) => ({ input: d, out: pic.thinFrames(d) })),
  flees: ['dog', 'cat', 'bird'].map((k) => ({ kind: k, hunts: types.CHASES[k], flees: types.fleesFrom(k) })),
  sanitize: names.map((n) => ({ input: n, out: sanitizeName(n) })),
  derive: [0, 1, 3, 7, 9, 12, 20].flatMap((n) => [{ n, cat: 'agent', out: deriveSpecTracks(n, AGENT) }, { n, cat: 'pet', out: deriveSpecTracks(n, PET) }]),
};
writeFileSync(join(CRATE, 'tests/fixtures/shared.json'), JSON.stringify(out, null, 1));
console.log('wrote tests/fixtures/shared.json');
