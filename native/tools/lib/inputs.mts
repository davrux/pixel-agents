/**
 * The inputs the shared-logic tables are computed over. They are RECORDED from the live isolated server,
 * not authored: the catalog, layouts and sheet grids are exactly what a client receives.
 */
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { readFileSync } from 'node:fs';

import { ADMIN_TOKEN, FIXTURES, ORIGIN, REPO, writeJson } from './env.mts';

export async function bearer(user = 'fixtureuser'): Promise<string> {
  const res = await fetch(`${ORIGIN}/desktop/token`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: user, password: `${user}-pw12345`, token: ADMIN_TOKEN }),
  });
  const body = (await res.json()) as { token?: string };
  if (!body.token) throw new Error(`no bearer for ${user}: ${JSON.stringify(body)}`);
  return body.token;
}

export async function getJson(path: string, token: string): Promise<any> {
  const res = await fetch(`${ORIGIN}${path}`, { headers: { authorization: `Bearer ${token}` } });
  if (!res.ok) throw new Error(`${path}: HTTP ${res.status}`);
  return res.json();
}
export async function getBytes(path: string, token: string): Promise<Uint8Array> {
  const res = await fetch(`${ORIGIN}${path}`, { headers: { authorization: `Bearer ${token}` } });
  if (!res.ok) throw new Error(`${path}: HTTP ${res.status}`);
  return new Uint8Array(await res.arrayBuffer());
}

/** PNG pixel size from its IHDR (bytes 16..24), without a decoder. */
export function pngSize(b: Uint8Array): { w: number; h: number } {
  const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
  return { w: dv.getUint32(16), h: dv.getUint32(20) };
}

/** The decoded ROOM_DATA payloads of a recorded join session, by message type (first of each). */
export function wireMessages(session: string): Map<string, any> {
  const rows = readFileSync(join(FIXTURES, 'wire', session, 'frames.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  const out = new Map<string, any>();
  for (const r of rows) {
    if (r.dir === 's2c' && r.code === 13 && r.decoded?.payload?.type && !out.has(r.decoded.payload.type)) out.set(r.decoded.payload.type, r.decoded.payload);
  }
  return out;
}
export { REPO, writeJson };
export const serverRequire = createRequire(join(REPO, 'server', 'package.json'));
