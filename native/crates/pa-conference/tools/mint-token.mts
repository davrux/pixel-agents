/**
 * Mints LiveKit access tokens the way a viewer gets them: from the world server, over its room
 * protocol (conference.md 3.1.3), not from the LiveKit key pair.
 *
 * Joins an isolated world server as each named account, walks the avatar into a tile meeting area,
 * waits for the roster that lists it, sends `meetingRoomToken` and prints one JSON array of
 * `{name, identity, url, token, room, video}` on stdout. Everything else goes to stderr.
 *
 *   node --import tsx mint-token.mts --url http://127.0.0.1:2725 --token <admin> --names s3a,s3b
 *       [--zone uponu] [--col 13 --row 2]
 *
 * It creates accounts (`/desktop/token` with the admin token creates the user it names), so it
 * refuses anything but loopback. The server must run with LIVEKIT_URL, LIVEKIT_API_KEY and
 * LIVEKIT_API_SECRET set; without them the reply is `error: 'not-configured'` and so is the output.
 */
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

// The script lives outside server/, so its dependencies are resolved from there.
const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '../../../..');
const sdkPath = createRequire(join(REPO, 'server/package.json')).resolve('@colyseus/sdk');
const { Client } = (await import(pathToFileURL(sdkPath).href)) as { Client: new (url: string) => { auth: { token: string }; joinOrCreate(name: string, opts: unknown): Promise<unknown> } };

const arg = (name: string, fallback: string): string => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 && process.argv[i + 1] ? process.argv[i + 1] : fallback;
};
const URL_BASE = arg('url', 'http://127.0.0.1:2725');
const ADMIN = arg('token', process.env.PIXEL_ADMIN_TOKEN ?? '');
const NAMES = arg('names', 's3a,s3b').split(',');
const ZONE = arg('zone', 'uponu');
const COL = Number(arg('col', '13'));
const ROW = Number(arg('row', '2'));
if (!/^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(URL_BASE)) {
  console.error(`refusing ${URL_BASE}: this creates accounts; point it at an isolated loopback server`);
  process.exit(1);
}

type Msg = { type?: string; source?: string; col?: number; row?: number; members?: { id: number; name: string; col?: number; row?: number }[]; [k: string]: unknown };
type Room = { send(t: string, m: unknown): void; onMessage(t: string, cb: (m: Msg) => void): void; leave(): Promise<void> };

async function one(name: string, idx: number): Promise<Record<string, unknown>> {
  const res = await fetch(`${URL_BASE}/desktop/token`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: name, password: `${name}-pw12345`, token: ADMIN }),
  });
  const { token } = (await res.json()) as { token?: string };
  if (!token) throw new Error(`no bearer for ${name}`);
  const client = new Client(URL_BASE.replace('http', 'ws'));
  client.auth.token = token;
  const room = (await client.joinOrCreate('world', { zone: ZONE })) as unknown as Room;
  return await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${name}: no token within 20 s`)), 20_000);
    let asked = false;
    room.onMessage('m', (m: Msg) => {
      if (m.type === 'meetingRoomMembers' && m.source === 'tile' && !asked) {
        const me = m.members?.find((x) => x.name === name);
        if (me) {
          asked = true;
          room.send('meetingRoomToken', { source: 'tile', col: me.col ?? m.col, row: me.row ?? m.row });
        }
      } else if (m.type === 'meetingRoomToken') {
        clearTimeout(timer);
        resolve({ name, identity: name, ...m });
      }
    });
    setTimeout(() => room.send('playerMove', { col: COL + idx, row: ROW }), 1500);
  });
}

const out: Record<string, unknown>[] = [];
for (const [i, n] of NAMES.entries()) out.push(await one(n, i));
console.log(JSON.stringify(out));
process.exit(0);
