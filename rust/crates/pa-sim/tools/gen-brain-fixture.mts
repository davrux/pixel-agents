/**
 * The pet brain's decision for every one of the 256 blackboards, from the mistreevous original.
 *
 *   cd server && node --import tsx ../rust/crates/pa-sim/tools/gen-brain-fixture.mts
 */
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const ROOT = join(import.meta.dirname, '..', '..', '..', '..');
const { PetBrain } = await import(new URL(`file://${join(ROOT, 'server', 'src', 'pet', 'petBrain.ts')}`).href);
const KEYS = ['wantsToRest', 'wantsCoffee', 'wantsTalk', 'canRest', 'canChase', 'threatened', 'canDrink', 'canTalk'];
const brain = new PetBrain();
const rows: Array<[number, string]> = [];
for (let mask = 0; mask < 256; mask++) {
  const bb = Object.fromEntries(KEYS.map((k, i) => [k, (mask & (1 << i)) !== 0]));
  rows.push([mask, brain.decide(bb)]);
}
writeFileSync(join(import.meta.dirname, '..', 'tests', 'fixtures', 'brain.json'), JSON.stringify({ keys: KEYS, rows }) + '\n');
console.log('[brain-fixture] brain.json');
