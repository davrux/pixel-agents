/**
 * A 60 second join of `uponu` recorded with the real JS SDK against an isolated MOCK=8 server
 * (wire.md 8.2 item 1): every frame in both directions as raw bytes, and for each state frame the
 * SDK's `state.toJSON()` after applying it. `pa-wire`'s `sixty_second_transcript` test replays it.
 *
 * The file is large (every patch carries the whole state as JSON) and holds nothing a repo should
 * keep, so it goes to native/target/test-data/wire-live/ and is not committed.
 *
 *   native/oracle/pa-wire/record.sh        (starts and stops its own server on port 2719)
 */
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { ADMIN_TOKEN, NATIVE, ORIGIN, importFromServer, log, writeJsonl } from '../../tools/lib/env.mts';
import { Tap } from '../../tools/lib/tap.mts';

const tap = new Tap();
tap.installFetch();
tap.installWebSocket();
const { Client } = await importFromServer<any>('@colyseus/sdk');
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const SECONDS = Number(process.env.RECORD_SECONDS ?? 60);

const res = await fetch(`${ORIGIN}/desktop/token`, {
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ username: 'wirelive', password: 'wirelive-pw12345', token: ADMIN_TOKEN }),
});
const token = ((await res.json()) as { token?: string }).token;
if (!token) throw new Error('no bearer');

tap.reset();
const client = new Client(ORIGIN.replace('http', 'ws'));
client.auth.token = token;
let pending: number | null = null;
let patches = 0;
tap.onFrame = (f) => {
  if (f.dir === 's2c' && (f.code === 14 || f.code === 15)) {
    pending = f.i;
    if (f.code === 15) patches++;
  }
};
const room = await client.joinOrCreate('world', { zone: 'uponu' });
const stamp = () => {
  if (pending !== null) { tap.frames[pending].decoded = room.state.toJSON(); pending = null; }
};
room.onStateChange(stamp);
stamp();
log('joined uponu', room.sessionId);

const t0 = Date.now();
const stops = [{ col: 28, row: 40 }, { col: 40, row: 47 }, { col: 20, row: 30 }, { col: 33, row: 25 }];
let k = 0;
while (Date.now() - t0 < SECONDS * 1000) {
  if (k % 30 === 0) room.send('playerMove', stops[(k / 30) % stops.length | 0]);
  if (k === 60) room.send('chat', { text: 'recording' });
  if (k === 100) room.send('command', { name: 'afk', args: '' }); // flips the synced afk flag
  if (k === 140) room.send('command', { name: 'afk', args: '' });
  if (k === 180) room.send('playerSit', { sit: true });
  if (k === 220) room.send('playerSit', { sit: false });
  k++;
  await sleep(100);
}
const out = join(NATIVE, 'target/test-data/wire-live');
mkdirSync(out, { recursive: true });
writeJsonl(join(out, 'frames.jsonl'), tap.frames);
log(`recorded ${tap.frames.length} frames, ${patches} patches in ${SECONDS}s -> ${out}`);
await room.leave(true);
await sleep(300);
process.exit(0);
