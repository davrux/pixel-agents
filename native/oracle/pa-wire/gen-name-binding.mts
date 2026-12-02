/**
 * WIRE-49 fixture (wire.md 8.2 item 13): a variant of the real RoomState in which the server
 *   - inserted a field in the MIDDLE of CharacterSync (`mood`, shifting every later index),
 *   - removed one (`helmet`),
 *   - sends `inputTokens` as `number` where the client expects a uint32,
 *   - inserted an unknown root field (`motd`) before `pets`.
 * It is encoded with @colyseus/schema 5.0.19 (handshake, full state, patches) and decoded by the
 * real JS Decoder; the JS `toJSON()` after every frame is what the native decoder must agree with
 * for every field it knows.
 *
 *   native/oracle/pa-wire/gen.sh        (run from anywhere; reads the repo, writes under native/)
 */
import { join } from 'node:path';

import { NATIVE, importFromServer, importShared, tagged, writeJson, log } from '../../tools/lib/env.mts';

const S = await importFromServer<any>('@colyseus/schema');
S.Encoder.BUFFER_SIZE = 256 * 1024;
const { Encoder, Reflection, schema, t } = S;
const sync = await importShared('schema/officeSync.ts');
const b64 = (u: Uint8Array) => Buffer.from(u).toString('base64');
const copy = (u: Uint8Array) => new Uint8Array(u);

const VPawn = schema({ id: t.int32(), x: t.number(), y: t.number(), dir: t.uint8(), state: t.string(), controller: t.uint8() }, 'VPawn');
const VCharacter = schema(
  {
    pose: t.string(), skin: t.string(),
    mood: t.string(), // inserted in the middle: unknown to the client
    isActive: t.boolean(), reading: t.boolean(), bubble: t.string(), bubbleTimer: t.number(),
    matrixEffect: t.string(), matrixEffectTimer: t.number(), warpStyle: t.string(),
    // `helmet` removed
    isSubagent: t.boolean(), folderName: t.string(), teamName: t.string(), agentName: t.string(),
    isTeamLead: t.boolean(), activity: t.string(),
    inputTokens: t.number(), // `number` on the wire where the client expects a uint32
    outputTokens: t.uint32(), afk: t.boolean(), workStatus: t.string(), voiceChannel: t.string(),
  },
  'VCharacter',
  VPawn,
);
const VRoot = schema(
  {
    characters: t.map(VCharacter),
    motd: t.string(), // an unknown root field, inserted before `pets`
    pets: t.map(sync.PetSync),
    karts: t.map(sync.KartSync),
    race: t.ref(sync.RaceSync),
    furnitureOn: t.array('string'),
    slicks: t.array('uint32'),
    tvScreens: t.map(sync.TvScreenSync),
    tags: t.set('string'), // collection kinds this build never reads but must step over
    bag: t.collection('uint32'),
  },
  'VRoot',
);

const state = new VRoot();
const encoder = new Encoder(state);
const handshake = copy(Reflection.encode(encoder));
const dec = Reflection.decode(handshake);

// Every field is assigned (the encoder sends only fields that were set).
const zeros = {
  dir: 0, controller: 0, pose: 'idle', isActive: false, reading: false, bubble: '', bubbleTimer: 0,
  matrixEffect: '', matrixEffectTimer: 0, warpStyle: '', isSubagent: false, folderName: '', teamName: '',
  agentName: '', isTeamLead: false, activity: '', inputTokens: 0, outputTokens: 0, afk: false, workStatus: '', voiceChannel: '',
};
const ch = (id: number, o: Record<string, unknown> = {}) => Object.assign(new VCharacter(), { ...zeros, id, x: id * 16, y: 32, skin: 'char_1', state: 'idle', mood: 'calm', ...o });
state.motd = 'welcome';
state.characters.set('1', ch(1, { folderName: 'alice', inputTokens: 123456, dir: 2 }));
state.characters.set('2', ch(2, { folderName: 'bob', mood: 'happy', isActive: true }));
state.characters.set('3', ch(3, { agentName: 'zed', dir: 9 }));
state.pets.set('1000001', Object.assign(new sync.PetSync(), { id: 1000001, kind: 2, variant: 1, x: 40.5, y: 60.25 }));
state.karts.set('7', Object.assign(new sync.KartSync(), { id: 7, heading: 314, vx: -120, vy: 33 }));
state.tags.add('x');
state.tags.add('y');
state.bag.add(5);
state.race.phase = 1;
state.race.timerMs = 5000;
state.furnitureOn.push('a', 'b');
state.slicks.push(5, 90000);
state.tvScreens.set('5,14', Object.assign(new sync.TvScreenSync(), { src: '/tv/uponu/5,14/abc', frameW: 64, frameH: 48, delays: new S.ArraySchema(100, 200) }));

const full = copy(encoder.encodeAll());
encoder.discardChanges();
dec.decode(full);
const afterFull = tagged(dec.state.toJSON());

const patches: unknown[] = [];
const patch = (name: string, run: () => void, expectEvent?: string) => {
  run();
  const p = copy(encoder.encode());
  encoder.discardChanges();
  dec.decode(p);
  patches.push({ name, patchB64: b64(p), patchBytes: p.length, decodedAfterPatch: tagged(dec.state.toJSON()), expectEvent });
};
patch('move character 1, more tokens', () => { const c = state.characters.get('1'); c.x = 101.5; c.y = 77; c.dir = 1; c.inputTokens = 200000; c.pose = 'walk'; }, 'changed');
patch('add character 4, remove character 2', () => { state.characters.set('4', ch(4, { folderName: 'dora' })); state.characters.delete('2'); }, 'added');
patch('pet and kart move', () => { const p = state.pets.get('1000001'); p.x = 50; p.dir = 3; const k = state.karts.get('7'); k.heading = 400; k.vx = 5; }, 'changed');
patch('race and furniture', () => { state.race.phase = 2; state.race.timerMs = 123; state.furnitureOn.push('c'); state.slicks.splice(0, 2, 11); }, 'race');
patch('motd only (unknown root field)', () => { state.motd = 'bye'; });
patch('set and collection: add, delete, add', () => { state.tags.delete('x'); state.tags.add('z'); state.bag.add(7); state.characters.get('1').x = 3; }, 'changed');

// A patch that touches only a field the client does not know.
const sole = (() => { state.characters.get('1').mood = 'sleepy'; const p = copy(encoder.encode()); encoder.discardChanges(); dec.decode(p); return p; })();

const cf = Object.keys(new sync.CharacterSync().toJSON());
writeJson(join(NATIVE, 'crates/pa-wire/tests/fixtures/name-binding-variant.json'), {
  meta: {
    schema: '5.0.19',
    note: 'variant RoomState: `mood` inserted mid-CharacterSync, `helmet` removed, inputTokens as number, root `motd` inserted; JS toJSON after each frame',
  },
  handshakeB64: b64(handshake), handshakeBytes: handshake.length,
  fullB64: b64(full), afterFull, patches,
  onlyUnknownFieldPatchB64: b64(sole),
  knownCharacterFields: cf,
  zero: { helmet: '' },
});
log(`name-binding variant: handshake ${handshake.length} bytes, full ${full.length}, ${patches.length} patches`);
