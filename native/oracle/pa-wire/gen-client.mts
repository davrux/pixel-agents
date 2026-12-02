/**
 * Client -> server message fixtures (wire.md 3.10, ui.md 3.22): for every one of the 59 registered
 * types one or more representative payloads, with the bytes msgpackr (`new Packr({useRecords:false})`)
 * writes for them and the whole ROOM_DATA frame exactly as the SDK builds it
 * (`[13][encode.string(type)][payload]`, no payload bytes when the payload is `undefined`).
 *
 * The Rust test builds the same messages from `name` and compares byte for byte, so the JS object here
 * is the specification of the Rust variant (key order included).
 *
 *   native/oracle/pa-wire/gen.sh
 */
import { join } from 'node:path';

import { NATIVE, importFromServer, requireVia, tagged, writeJson, log } from '../../tools/lib/env.mts';

const S = await importFromServer<any>('@colyseus/schema');
const { Packr, unpack } = requireVia('@colyseus/sdk', 'msgpackr');
const plain = new Packr({ useRecords: false });
const sdk = new Packr(); // what the JS client really sends (record extension on)
const b64 = (u: Uint8Array) => Buffer.from(u).toString('base64');

const NO = undefined; // `room.send(type)` with no payload argument
type Sample = [name: string, type: string, payload: unknown];
const samples: Sample[] = [
  ['chat', 'chat', { text: 'hi' }],
  ['chat unicode', 'chat', { text: 'ä日😀' }],
  ['command', 'command', { name: 'afk', args: '' }],
  ['command args', 'command', { name: 'kick', args: 'bob now' }],
  ['playerMove', 'playerMove', { col: 3, row: 4 }],
  ['playerMove wide', 'playerMove', { col: -1, row: 70000 }],
  ['playerWarp', 'playerWarp', { col: 55, row: 56 }],
  ['playerDir 2', 'playerDir', { dir: 2 }],
  ['playerDir null', 'playerDir', { dir: null }],
  ['playerSit', 'playerSit', { sit: true }],
  ['playerSitAt', 'playerSitAt', { col: 128, row: 255 }],
  ['setPlayerName', 'setPlayerName', { name: 'Guest' }],
  ['actionApproach', 'actionApproach', { col: 9, row: 10 }],
  ['applianceApproach', 'applianceApproach', { col: 11, row: 12 }],
  ['meetingRoomLeave', 'meetingRoomLeave', { col: 13, row: 14 }],
  ['meetingRoomCreate full', 'meetingRoomCreate', { col: 5, row: 6, ttlDays: 7, password: 'secret-pw' }],
  ['meetingRoomCreate minimal', 'meetingRoomCreate', { col: 5, row: 6 }],
  ['meetingRoomList', 'meetingRoomList', NO],
  ['meetingRoomDelete', 'meetingRoomDelete', { slug: 'abc-def' }],
  ['meetingRoomToken tile', 'meetingRoomToken', { source: 'tile', col: 5, row: 6 }],
  ['meetingRoomToken furniture', 'meetingRoomToken', { source: 'furniture', col: 20, row: 30 }],
  ['requestUserList', 'requestUserList', NO],
  ['requestZones', 'requestZones', NO],
  ['zoneSetPrivate', 'zoneSetPrivate', { id: 'uponu', private: true }],
  ['zoneSetOwner id', 'zoneSetOwner', { id: 'uponu', ownerId: 'alice' }],
  ['zoneSetOwner null', 'zoneSetOwner', { id: 'uponu', ownerId: null }],
  ['zoneMembers', 'zoneMembers', { id: 'raceway' }],
  ['zoneAclAdd', 'zoneAclAdd', { id: 'uponu', userId: 'bob' }],
  ['zoneAclRemove', 'zoneAclRemove', { id: 'uponu', userId: 'bob' }],
  ['zoneInvite', 'zoneInvite', { id: 'uponu', userId: 'carol' }],
  ['zoneInviteRespond', 'zoneInviteRespond', { zoneId: 'uponu', accept: false }],
  ['editZone label', 'editZone', { id: 'uponu', label: 'Uponu HQ' }],
  ['editZone arrive', 'editZone', { id: 'uponu', arrive: { col: 4, row: 5 } }],
  ['editZone both', 'editZone', { id: 'uponu', label: 'x', arrive: { col: 1, row: 2 } }],
  ['deleteZone', 'deleteZone', { id: 'old' }],
  ['setZonePets list', 'setZonePets', { id: 'uponu', pets: ['dog_0', 'cat_1'] }],
  ['setZonePets all', 'setZonePets', { id: 'uponu', pets: null }],
  ['workStatus', 'workStatus', { status: 'homeoffice' }],
  ['workStatus empty', 'workStatus', { status: '' }],
  ['voiceChannel', 'voiceChannel', { name: 'Lobby' }],
  ['setSoundEnabled', 'setSoundEnabled', { enabled: false }],
  ['setAlwaysShowLabels', 'setAlwaysShowLabels', { enabled: true }],
  ['setCameraFollow', 'setCameraFollow', { enabled: true }],
  ['setIframeOverlay', 'setIframeOverlay', { enabled: false }],
  ['setAlertVolume 0.5', 'setAlertVolume', { volume: 0.5 }],
  ['setAlertVolume 1', 'setAlertVolume', { volume: 1 }],
  ['setAlertVolume 0.3', 'setAlertVolume', { volume: 0.3 }],
  ['setCharacter named', 'setCharacter', { skin: 'char_3', name: 'bob' }],
  ['setCharacter unpin', 'setCharacter', { skin: '' }],
  ['setWarpStyle', 'setWarpStyle', { style: 'phoenix' }],
  ['setHelmet', 'setHelmet', { helmet: 'red-stripes' }],
  ['setKartSpec', 'setKartSpec', { spec: 'sprinter' }],
  ['avatarFromTemplate', 'avatarFromTemplate', { templateId: 'char_2' }],
  ['avatarToTemplate', 'avatarToTemplate', { name: 'Ranger' }],
  ['deleteAsset', 'deleteAsset', { assetType: 'pet', name: 'dog_0' }],
  ['setPassword', 'setPassword', { password: 'correct horse battery' }],
  ['setUsername', 'setUsername', { username: 'Alice A.' }],
  ['regenerateAgentToken', 'regenerateAgentToken', {}],
  ['portalGo', 'portalGo', { zone: 'raceway' }],
  ['kartBoard', 'kartBoard', {}],
  ['kartApproach', 'kartApproach', { kartId: 12 }],
  ['kartInput', 'kartInput', { throttle: 1, steer: -1 }],
  ['kartInput idle', 'kartInput', { throttle: 0, steer: 0 }],
  ['useKartItem', 'useKartItem', {}],
  ['raceSetup laps', 'raceSetup', { laps: 5 }],
  ['raceSetup full', 'raceSetup', { laps: 3, bots: 4, countdownSec: 10, difficulty: 'hard', gadgets: [1, 3] }],
  ['raceSetup no gadgets', 'raceSetup', { gadgets: [] }],
  ['raceStart', 'raceStart', NO],
  ['raceStop', 'raceStop', NO],
  ['arcadeSaveGet', 'arcadeSaveGet', { game: 'doom' }],
  ['arcadeSavePut', 'arcadeSavePut', { game: 'doom', data: new Uint8Array([0, 1, 2, 255]) }],
  ['arcadeSavePut 300', 'arcadeSavePut', { game: 'doom', data: new Uint8Array(300).fill(7) }],
  ['arcadeSavePut empty', 'arcadeSavePut', { game: 'doom', data: new Uint8Array(0) }],
  ['arcadeSaveReset', 'arcadeSaveReset', { game: 'doom' }],
  ['arcadeLobbyJoin', 'arcadeLobbyJoin', { game: 'ipx', cabinet: '12,34' }],
  ['arcadeLobbyLeave', 'arcadeLobbyLeave', { cabinet: '12,34' }],
  ['arcadeLobbyMode', 'arcadeLobbyMode', { cabinet: '12,34', mode: 'coop' }],
  ['arcadeLobbyStart', 'arcadeLobbyStart', { cabinet: '12,34' }],
];

/** The SDK's `Room.send` byte layout, for either packer. */
function frame(type: string, payload: unknown, packer: any): Uint8Array {
  const buf = new Uint8Array(8192);
  const it = { offset: 1 };
  buf[0] = 13;
  S.encode.string(buf, type, it);
  const head = buf.slice(0, it.offset);
  if (payload === undefined) return head;
  const body: Uint8Array = packer.pack(payload);
  const out = new Uint8Array(head.length + body.length);
  out.set(head, 0);
  out.set(body, head.length);
  return out;
}

const rows = samples.map(([name, type, payload]) => {
  const body = payload === undefined ? new Uint8Array(0) : new Uint8Array(plain.pack(payload));
  const f = frame(type, payload, plain);
  return {
    name, type, hasPayload: payload !== undefined,
    payload: tagged(payload),
    payloadB64: b64(body), frameB64: b64(f),
    // The JS client's own bytes (record extension); the server unpacks them to the same object.
    sdkFrameB64: b64(frame(type, payload, sdk)),
    unpacked: payload === undefined ? null : tagged(unpack(Buffer.from(body))),
  };
});
writeJson(join(NATIVE, 'crates/pa-wire/tests/fixtures/client-messages.json'), { meta: { msgpackr: '2.0.6', note: 'plain = Packr({useRecords:false}); sdk = default Packr()' }, rows }, false);
log(`client messages: ${rows.length} samples, ${new Set(rows.map((r) => r.type)).size} types`);
