/**
 * Operations the production server's tree never emits today but the encoder can, recorded from the
 * real @colyseus/schema 5.0.19 encoder and decoded by the real JS Decoder (wire.md 8.3: "an untested
 * op code, e.g. array REVERSE, map CLEAR, TYPE_ID, is reported as not done"):
 *
 *   - array REVERSE, an insert at an occupied index (ADD shifts), splice inserts and removals,
 *     sort, shift, unshift (DELETE_AND_MOVE / MOVE_AND_ADD) on `furnitureOn` and `slicks`;
 *   - TYPE_ID: a subclass instance of CharacterSync in `characters`, whose type id travels with the
 *     entry and whose extra field is decoded and dropped;
 *   - map CLEAR followed by new entries, DELETE_AND_ADD (replace under a key);
 *   - a COLLECTION FIELD replaced by a new collection (`state.pets = new MapSchema()`) and a REF field
 *     replaced by a new instance (`state.race = new RaceSync()`), i.e. refcount release and re-use.
 *
 * The state is the real RoomState plus one subclass registered before the encoder is built.
 *
 *   native/oracle/pa-wire/gen.sh
 */
import { join } from 'node:path';

import { NATIVE, importFromServer, importShared, tagged, writeJson, log } from '../../tools/lib/env.mts';

const S = await importFromServer<any>('@colyseus/schema');
S.Encoder.BUFFER_SIZE = 256 * 1024;
const { Encoder, Decoder, Reflection, schema, t, MapSchema, ArraySchema, getDecoderStateCallbacks } = S;
const sync = await importShared('schema/officeSync.ts');
const b64 = (u: Uint8Array) => Buffer.from(u).toString('base64');
const copy = (u: Uint8Array) => new Uint8Array(u);

const Boss = schema({ title: t.string() }, 'Boss', sync.CharacterSync);
const { RoomState, CharacterSync, PetSync, RaceSync } = sync;

const state = new RoomState();
const encoder = new Encoder(state);
const handshake = copy(Reflection.encode(encoder));
const dec = Reflection.decode(handshake);
const $ = getDecoderStateCallbacks(dec);
let events: unknown[] = [];
const hook = (mapName: string) => {
  $(dec.state)[mapName].onAdd((entry: any, key: string) => {
    events.push({ map: mapName, event: 'onAdd', key });
    $(entry).onChange(() => events.push({ map: mapName, event: 'onChange', key }));
  });
  $(dec.state)[mapName].onRemove((_e: any, key: string) => events.push({ map: mapName, event: 'onRemove', key }));
};
for (const m of ['characters', 'pets', 'karts', 'tvScreens']) hook(m);

const full0 = copy(encoder.encodeAll());
dec.decode(full0);
events = [];

const ch = (id: number, o: Record<string, unknown> = {}) => Object.assign(new CharacterSync(), { id, x: id * 8, y: 4, skin: 'char_2', ...o });
const steps: Array<[string, () => void]> = [];
const step = (name: string, run: () => void) => steps.push([name, run]);

step('furnitureOn: push a..e', () => state.furnitureOn.push('a', 'b', 'c', 'd', 'e'));
step('furnitureOn: reverse', () => state.furnitureOn.reverse());
step('furnitureOn: unshift x', () => state.furnitureOn.unshift('x'));
step('furnitureOn: splice insert at 2', () => state.furnitureOn.splice(2, 0, 'ins1', 'ins2'));
step('furnitureOn: splice remove 1 at 1', () => state.furnitureOn.splice(1, 1));
step('furnitureOn: splice replace 2 with 3', () => state.furnitureOn.splice(3, 2, 'r1', 'r2', 'r3'));
step('furnitureOn: sort', () => state.furnitureOn.sort());
step('furnitureOn: shift and pop in one patch', () => { state.furnitureOn.shift(); state.furnitureOn.pop(); });
step('furnitureOn: index writes beyond the end', () => { state.furnitureOn[state.furnitureOn.length] = 'tail1'; state.furnitureOn[state.furnitureOn.length] = 'tail2'; });
step('furnitureOn: clear via splice then push', () => { state.furnitureOn.splice(0, state.furnitureOn.length); state.furnitureOn.push('only'); });
step('furnitureOn: ArraySchema.clear()', () => state.furnitureOn.clear());
step('slicks: push, reverse, unshift', () => { state.slicks.push(1, 2, 3, 70000); state.slicks.reverse(); state.slicks.unshift(9); });
step('slicks: splice middle', () => state.slicks.splice(1, 2, 7));
step('slicks: clear', () => state.slicks.clear());

step('TYPE_ID: a Boss in characters', () => state.characters.set('50', Object.assign(new Boss(), { id: 50, x: 3, y: 4, skin: 'char_3', title: 'chief', folderName: 'boss' })));
step('TYPE_ID: change the Boss', () => { const b = state.characters.get('50'); b.title = 'ceo'; b.x = 9.5; b.dir = 2; });
step('TYPE_ID: a plain character beside it', () => state.characters.set('51', ch(51)));
step('TYPE_ID: replace the plain character by a Boss under the same key', () => state.characters.set('51', Object.assign(new Boss(), { id: 51, title: 'swapped', folderName: 'swap' })));
step('TYPE_ID: replace the Boss by a plain character', () => state.characters.set('50', ch(50, { folderName: 'plain again' })));

step('map: add three pets', () => { for (let i = 1; i <= 3; i++) state.pets.set(String(1000000 + i), Object.assign(new PetSync(), { id: 1000000 + i, kind: i % 3, x: i })); });
step('map: clear pets and add one in the same patch', () => { state.pets.clear(); state.pets.set('1000009', Object.assign(new PetSync(), { id: 1000009, kind: 2 })); });
step('map: delete and re-add the same key in one patch', () => { state.pets.delete('1000009'); state.pets.set('1000009', Object.assign(new PetSync(), { id: 1000009, kind: 1, variant: 4 })); });
step('collection field replaced: state.pets = new MapSchema', () => { state.pets = new MapSchema(); state.pets.set('1000020', Object.assign(new PetSync(), { id: 1000020, kind: 0 })); });
step('ref field replaced: state.race = new RaceSync', () => { const r = new RaceSync(); r.phase = 3; r.laps = 7; r.recordLapBy = 'newcomer'; state.race = r; });
step('ref field replaced again, then changed', () => { state.race = new RaceSync(); state.race.timerMs = 42; });
step('many characters then clear all', () => { for (let i = 200; i < 215; i++) state.characters.set(String(i), ch(i)); });
step('characters.clear()', () => state.characters.clear());
step('characters re-added with the refIds freed by the clear', () => { state.characters.set('1', ch(1)); state.characters.set('2', ch(2)); });
step('tv screen with delays, then replaced wholesale', () => {
  state.tvScreens.set('1,1', Object.assign(new sync.TvScreenSync(), { src: 'a', frameW: 2, frameH: 3, delays: new ArraySchema(10, 20) }));
});
step('tv screen replaced (new delays array)', () => {
  state.tvScreens.set('1,1', Object.assign(new sync.TvScreenSync(), { src: 'b', frameW: 4, frameH: 5, delays: new ArraySchema(30) }));
});

const out: unknown[] = [];
for (const [name, run] of steps) {
  run();
  const patch = copy(encoder.encode());
  encoder.discardChanges();
  const full = copy(encoder.encodeAll());
  events = [];
  dec.decode(patch);
  const json = dec.state.toJSON();
  const fresh = Reflection.decode(handshake);
  fresh.decode(full);
  out.push({
    name, patchB64: b64(patch), fullB64: b64(full), patchBytes: patch.length,
    decodedAfterPatch: tagged(json),
    fullStateDecodesToSame: JSON.stringify(tagged(fresh.state.toJSON())) === JSON.stringify(tagged(json)),
    events,
  });
}
writeJson(join(NATIVE, 'crates/pa-wire/tests/fixtures/ops.json'), {
  meta: { schema: '5.0.19', note: 'decoder starts from the first encodeAll() of the empty state; Boss is a CharacterSync subclass (extra field `title`)' },
  handshakeB64: b64(handshake), firstFullB64: b64(full0),
  knownCharacterFields: Object.keys(new CharacterSync().toJSON()),
  steps: out,
}, false);
log(`ops: ${out.length} steps, handshake ${handshake.length} bytes; fullStateDecodesToSame ${out.every((s: any) => s.fullStateDecodesToSame)}`);
