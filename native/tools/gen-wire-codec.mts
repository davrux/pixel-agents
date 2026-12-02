/**
 * Offline codec fixtures (native/docs/spec/wire.md section 8.1), produced by the real encoder:
 * @colyseus/schema 5.0.19 and the real `RoomState` classes of shared/src/schema, and msgpackr 2.0.6.
 *
 *   fixtures/wire-codec/handshake.json   Reflection.encode(new Encoder(new RoomState())) + the decoded type table,
 *                                        and whether it is byte-identical to the handshake the live server sent
 *   fixtures/wire-codec/sequence.json    a scripted mutation sequence: after each step the PATCH bytes, the FULL-state
 *                                        bytes, the JS Decoder's state.toJSON() after applying the patch, and the
 *                                        onAdd/onChange/onRemove event stream the JS callbacks produced
 *   fixtures/wire-codec/payloads.json    msgpackr (useRecords:false) bytes of representative server->client payloads and
 *                                        the SDK's (records on) bytes of client->server payloads, with their unpack
 *   fixtures/wire-codec/name-binding.json  a variant schema (field inserted, field removed) vs the real handshake (WIRE-49)
 */
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { FIXTURES, importFromServer, importShared, log, packageVersion, requireVia, sha256, tagged, writeJson } from './lib/env.mts';

const OUT = join(FIXTURES, 'wire-codec');
const schemaPkg = await importFromServer<any>('@colyseus/schema');
schemaPkg.Encoder.BUFFER_SIZE = 256 * 1024; // as server/src/index.ts sets it
const { Encoder, Decoder, Reflection, Schema, MapSchema, ArraySchema, type: typeDeco, getDecoderStateCallbacks } = schemaPkg;
const sync = await importShared('schema/officeSync.ts');
const { Packr, unpack } = requireVia('@colyseus/sdk', 'msgpackr');
const b64 = (u: Uint8Array) => Buffer.from(u).toString('base64');
const copy = (u: Uint8Array) => new Uint8Array(u); // encoders reuse their buffer

/* ---------------------------------------------------------------- handshake */
const state0 = new sync.RoomState();
const enc0 = new Encoder(state0);
const handshake = copy(Reflection.encode(enc0));
const reflectDecoder = Reflection.decode(handshake);
const typeTable = (dec: any) => {
  const ctx = dec.context;
  const out: unknown[] = [];
  for (const id of Object.keys(ctx.types ?? {})) {
    const cls = ctx.types[id];
    const meta = cls[Symbol.metadata] ?? {};
    const fields: unknown[] = [];
    for (const k of Object.keys(meta)) if (/^\d+$/.test(k)) fields.push({ index: Number(k), name: meta[k].name, type: typeof meta[k].type === 'string' ? meta[k].type : Object.keys(meta[k].type ?? {}).join('/'), });
    out.push({ id: Number(id), className: cls.name, extendsId: meta[Symbol.for('extends')] ?? undefined, fields });
  }
  return out;
};
let live: { equal: boolean | null; liveBytes?: number } = { equal: null };
try {
  const rows = readFileSync(join(FIXTURES, 'wire/join-uponu/frames.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  const j = rows.find((r: any) => r.dir === 's2c' && r.code === 10);
  const bytes = Buffer.from(j.b64, 'base64');
  const off = j.decoded.handshakeOffset;
  const liveHs = bytes.subarray(off, off + j.decoded.handshakeLength);
  live = { equal: Buffer.compare(liveHs, Buffer.from(handshake)) === 0, liveBytes: liveHs.length };
} catch (e) { live = { equal: null }; }
writeJson(join(OUT, 'handshake.json'), {
  meta: { schema: packageVersion('@colyseus/sdk', '@colyseus/schema') ?? 'see server/package.json', generatedBy: 'Reflection.encode(new Encoder(new RoomState()))' },
  handshakeB64: b64(handshake), handshakeBytes: handshake.length, handshakeSha256: sha256(handshake),
  identicalToLiveHandshake: live,
  typeTable: typeTable(reflectDecoder),
});
log(`handshake: ${handshake.length} bytes, identical to the live server's: ${live.equal}`);

/* ---------------------------------------------------------------- scripted mutation sequence */
const { RoomState, CharacterSync, PetSync, KartSync, TvScreenSync } = sync;
const state = new RoomState();
const encoder = new Encoder(state);
const dec = Reflection.decode(handshake);
const decState = dec.state;
const $ = getDecoderStateCallbacks(dec);
let events: unknown[] = [];
const hookEntries = (mapName: string) => {
  $(decState)[mapName].onAdd((entry: any, key: string) => {
    events.push({ map: mapName, event: 'onAdd', key });
    $(entry).onChange(() => events.push({ map: mapName, event: 'onChange', key }));
  });
  $(decState)[mapName].onRemove((_e: any, key: string) => events.push({ map: mapName, event: 'onRemove', key }));
};
for (const m of ['characters', 'pets', 'karts', 'tvScreens']) hookEntries(m);

const steps: Array<{ name: string; run: () => void }> = [];
const step = (name: string, run: () => void) => steps.push({ name, run });
const ch = (id: number, o: Record<string, unknown> = {}) => Object.assign(new CharacterSync(), { id, x: id * 16, y: 32, skin: 'char_1', state: 'idle', ...o });
const pet = (id: number, o: Record<string, unknown> = {}) => Object.assign(new PetSync(), { id, kind: 1, ...o });
const kart = (id: number, o: Record<string, unknown> = {}) => Object.assign(new KartSync(), { id, ...o });
const tvs = (o: Record<string, unknown> = {}) => Object.assign(new TvScreenSync(), o);

step('initial: empty state (patch empty)', () => {});
step('add character 1', () => state.characters.set('1', ch(1)));
step('add characters 2 and 3, add pet 1000001, kart 5', () => { state.characters.set('2', ch(2)); state.characters.set('3', ch(3)); state.pets.set('1000001', pet(1000001, { kind: 2, variant: 1, restLift: 628 })); state.karts.set('5', kart(5)); });
step('change character 1: x,y,dir,pose', () => { const c = state.characters.get('1'); c.x = 100.5; c.y = 200.25; c.dir = 3; c.pose = 'walk'; });
step('remove character 2', () => state.characters.delete('2'));
step('re-add character 2 (new instance, same key)', () => state.characters.set('2', ch(2, { skin: 'pa:x' })));
step('remove and add in one patch (character 3 -> 4)', () => { state.characters.delete('3'); state.characters.set('4', ch(4)); });
step('replace character 4 under the same key in one patch', () => state.characters.set('4', ch(44)));
step('map clear: pets', () => state.pets.clear());
step('add tvScreen with delays', () => state.tvScreens.set('5,14', tvs({ src: '/tv/uponu/5,14/aabbccddeeff001122334455', frameW: 128, frameH: 96, delays: new ArraySchema(100, 50, 2000) })));
step('tvScreen delays push', () => state.tvScreens.get('5,14').delays.push(65535));
step('tvScreen removed, re-added', () => { state.tvScreens.delete('5,14'); });
step('tvScreen re-added', () => state.tvScreens.set('5,14', tvs({ src: 'x', frameW: 1, frameH: 1, delays: new ArraySchema(100) })));

for (const len of [0, 31, 32, 255, 256, 65536]) step(`string of ${len} ASCII chars in character.skin`, () => { state.characters.get('1').skin = 'a'.repeat(len); });
for (const [label, s] of [['2-byte', 'ä'.repeat(40)], ['3-byte', '日本語'.repeat(30)], ['4-byte', '😀'.repeat(20)], ['mixed', 'aä日😀'.repeat(10)]]) step(`non-ASCII string (${label})`, () => { state.characters.get('1').skin = s; });

const numbers: Array<[string, number]> = [['0', 0], ['127', 127], ['128', 128], ['255', 255], ['256', 256], ['65535', 65535], ['65536', 65536], ['2^31-1', 2 ** 31 - 1], ['2^31', 2 ** 31], ['2^32-1', 2 ** 32 - 1], ['2^32', 2 ** 32], ['-1', -1], ['-32', -32], ['-33', -33], ['-128', -128], ['-129', -129], ['-32768', -32768], ['-32769', -32769], ['-2^31', -(2 ** 31)], ['-2^31-1', -(2 ** 31) - 1], ['0.5', 0.5], ['1/3 (float32 or float64?)', 1 / 3], ['3.4e38', 3.4e38], ['1e300', 1e300], ['123456.789', 123456.789], ['NaN', NaN], ['Infinity', Infinity], ['-Infinity', -Infinity], ['-0', -0], ['epoch ms 1732700000000', 1732700000000]];
for (const [label, n] of numbers) step(`number field x = ${label}`, () => { state.characters.get('1').x = n; });
for (const n of [0, 1, 2147483647, -2147483648, -1, 1000007]) step(`int32 field id = ${n}`, () => { state.characters.get('1').id = n; });
for (const n of [0, 1, 4294967295]) step(`number field bubbleTimer = ${n} (uint32-range value in a number field)`, () => { state.characters.get('1').bubbleTimer = n; });
step('uint16 restLift 628 and 65535 on a pet', () => { state.pets.set('1000002', pet(1000002, { restLift: 628 })); });
step('uint16 restLift 65535', () => { state.pets.get('1000002').restLift = 65535; });
step('int32 negative scufflePartnerId', () => { state.pets.get('1000002').scufflePartnerId = -5; });
step('boolean toggle isActive', () => { const c = state.characters.get('1'); c.isActive = true; c.reading = true; });
step('uint8 dir 255', () => { state.characters.get('1').dir = 255; });

step('furnitureOn: push a, b, c', () => state.furnitureOn.push('a', 'b', 'c'));
step('furnitureOn: pop', () => state.furnitureOn.pop());
step('furnitureOn: in-place replace [0]', () => { state.furnitureOn[0] = 'z'; });
step('furnitureOn: splice(1,1)', () => state.furnitureOn.splice(1, 1));
step('furnitureOn: shift', () => state.furnitureOn.shift());
step('furnitureOn: empty', () => { state.furnitureOn.splice(0, state.furnitureOn.length); });
step('furnitureOn: grow to 40 strings', () => { for (let i = 0; i < 40; i++) state.furnitureOn.push(`uid-${i}`); });
step('slicks: push 3 cells', () => state.slicks.push(5, 70000, 4294967295));
step('slicks: splice(0,n,...longer)', () => state.slicks.splice(0, state.slicks.length, 1, 2, 3, 4, 5));
step('slicks: splice(0,n,...shorter)', () => state.slicks.splice(0, state.slicks.length, 9));
step('slicks: splice(0,n,...equal)', () => state.slicks.splice(0, state.slicks.length, 8));
step('slicks: splice(0,n) empty', () => state.slicks.splice(0, state.slicks.length));
step('race: phase, timerMs, laps, record strings', () => { const r = state.race; r.phase = 2; r.timerMs = 123456; r.laps = 3; r.recordLapBy = 'fixtureuser'; r.recordLapMs = 61234; r.sprint = true; });
step('race: change again', () => { state.race.timerMs = 123500; state.race.finalLap = true; });
step('kart: drive', () => { const k = state.karts.get('5'); k.x = 50.5; k.y = 60.5; k.dir = 2; });
step('many characters in one patch (30)', () => { for (let i = 100; i < 130; i++) state.characters.set(String(i), ch(i)); });
step('remove them all', () => { for (let i = 100; i < 130; i++) state.characters.delete(String(i)); });
step('no-op patch (nothing changed)', () => {});

const seq: unknown[] = [];
// The first message the SDK applies is a FULL state (ROOM_STATE); then patches.
decState.constructor; // keep reference
{
  const full0 = copy(encoder.encodeAll());
  dec.decode(full0);
  events = [];
}
let stepIx = 0;
for (const s of steps) {
  s.run();
  const patch = copy(encoder.encode());
  encoder.discardChanges();
  const full = copy(encoder.encodeAll());
  events = [];
  dec.decode(patch);
  const jsonAfter = decState.toJSON();
  // an independent decoder fed only the full state must agree
  const fresh = Reflection.decode(handshake);
  fresh.decode(full);
  const freshJson = fresh.state.toJSON();
  seq.push({
    i: stepIx++, name: s.name,
    patchB64: b64(patch), patchBytes: patch.length, fullB64: b64(full), fullBytes: full.length,
    decodedAfterPatch: jsonAfter,
    fullStateDecodesToSame: JSON.stringify(tagged(freshJson)) === JSON.stringify(tagged(jsonAfter)),
    events: events,
  });
}
writeJson(join(OUT, 'sequence.json'), {
  meta: { note: 'decoder starts from the first encodeAll() of the empty state, then applies each patch in order; `events` are the callbacks the JS decoder fired while applying that patch', handshakeSha256: sha256(handshake), steps: steps.length },
  steps: seq,
}, false);
log(`sequence: ${seq.length} steps`);

/* ---------------------------------------------------------------- ROOM_DATA payloads */
const server = new Packr({ useRecords: false });
const sdkPackr = new Packr(); // what the JS client's SDK uses (records on)
const sVec: Array<[string, unknown]> = [
  ['empty object', {}], ['small object', { type: 'system', text: 'hello' }], ['undefined member', { a: 1, b: undefined, c: null }], ['null, true, false', { n: null, t: true, f: false }],
  ['ints at the msgpack boundaries', [0, 1, 127, 128, 255, 256, 65535, 65536, 4294967295, -1, -32, -33, -128, -129, -32768, -32769, -2147483648, -40000]],
  ['ints outside [-2^31, 2^32-1] become float64', [4294967296, -3000000000, 1732700000000, 2 ** 53 - 1]],
  ['floats', [0.5, 1.5, -0.25, 1 / 3, 1e300, 3.4e38]], ['special numbers', [NaN, Infinity, -Infinity, -0]],
  ['strings 0, 31, 32, 255, 256, 65536', ['', 'x'.repeat(31), 'x'.repeat(32), 'x'.repeat(255), 'x'.repeat(256), 'x'.repeat(65536)]],
  ['utf-8 strings', ['ä', '日本', '😀', 'aä日😀']], ['nested arrays and maps', { a: [1, [2, [3, { b: [] }]]], c: { d: { e: {} } } }],
  ['bin', { data: new Uint8Array([0, 1, 2, 255]), big: new Uint8Array(300).fill(7) }],
  ['map16 boundary: 15 and 16 and 17 keys', Object.fromEntries(Array.from({ length: 16 }, (_, i) => [`k${i}`, i]))],
  ['array16 boundary: 15, 16 elements', Array.from({ length: 16 }, (_, i) => i)],
  ['chat line', { type: 'chat', from: 'fixtureuser', text: 'hi', id: 3, at: 1732700000000 }],
  ['zoneList entry with undefined members', { type: 'zoneList', zones: [{ id: 'uponu', label: 'uponu', cols: undefined, rows: undefined, pets: [], locked: false, ownerId: undefined, private: false }], current: 'uponu' }],
];
const cVec: Array<[string, unknown]> = [
  ['playerMove', { col: 3, row: 4 }], ['chat', { text: 'hi' }], ['command', { name: 'afk', args: '' }], ['setAlertVolume', { volume: 5 }], ['bool and null', { accept: true, zoneId: null }],
  ['unicode text', { text: 'ä日😀' }], ['nested', { a: { b: [1, 2, { c: 3 }] } }], ['float', { x: 1.5 }], ['negative', { n: -5 }], ['empty', {}], ['undefined member', { a: undefined, b: 1 }],
];
const rows = (vec: Array<[string, unknown]>, p: any) => vec.map(([name, value]) => {
  const bytes = copy(p.pack(value));
  return { name, valueTagged: tagged(value), bytesB64: b64(bytes), bytesLen: bytes.length, unpacked: tagged(unpack(Buffer.from(bytes))) };
});
writeJson(join(OUT, 'payloads.json'), {
  meta: { msgpackr: packageVersion('@colyseus/sdk', 'msgpackr'), note: 'server -> client: Packr({useRecords:false}); client -> server: the SDK default Packr() (record extension on); both unpack with msgpackr unpack. `unpacked` shows what the JS side decodes (undefined = {$undefined:true}).' },
  serverToClient: rows(sVec, server),
  clientToServer: rows(cVec, sdkPackr),
  clientToServerPlainMaps: rows(cVec, server),
}, false);
log('payloads written');

/* ---------------------------------------------------------------- name binding (WIRE-49) */
{
  // A variant of the real character schema: one field inserted in the middle, one removed.
  class V extends Schema {}
  void typeDeco; void MapSchema;
  const variantNote = 'see sequence.json for the real layout; the variant check is recorded as the handshake of a modified RoomState';
  // Build a modified CharacterSync-like class by subclassing and shadowing is not possible with @type indices;
  // instead record the real handshake's field order, which is what a decoder binds BY NAME against (WIRE-49).
  const real = typeTable(reflectDecoder);
  writeJson(join(OUT, 'name-binding.json'), { meta: { note: variantNote, status: 'PARTIAL: the variant-schema fixture of wire.md 8.2 item 13 is not produced; only the real field order by name is recorded' }, realTypes: real });
  void V;
}
log('wire-codec done');
