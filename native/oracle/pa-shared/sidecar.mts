/**
 * A long-lived Node sidecar for pa-shared's differential tests (`cargo test -p pa-shared --features
 * oracle --test oracle_diff`). It answers one JSON request per line on stdin with one JSON reply per
 * line on stdout, by calling the REAL TypeScript original (shared/src) or the JavaScript builtin the
 * Rust port claims to reproduce.
 *
 *   request  {"fn": "cleanName", "args": [ ... ]}
 *   reply    {"ok": <value>}  or  {"throws": "<message>"}
 *
 * Values JSON cannot hold travel as {"$num": "NaN" | "Infinity" | "-Infinity" | "-0"} and
 * {"$undefined": true}, the same forms the golden fixtures use.
 *
 * Run through native/oracle/pa-shared/sidecar.sh (working directory server/, so tsx finds the
 * server's tsconfig). Reads the repo, writes nothing.
 */
import { createInterface } from 'node:readline';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const SHARED = resolve(HERE, '..', '..', '..', 'shared', 'src');

const realLog = console.log;
console.log = () => {};
console.warn = () => {};

async function imp(rel: string): Promise<any> {
  return import(new URL(`file://${join(SHARED, rel)}`).href);
}

const protocol = await imp('protocol.ts');
const tracking = await imp('timetracking.ts');
const orient = await imp('office/tileOrientation.ts');
const characterSpec = await imp('office/sprites/characterSpec.ts');
const poseFrames = await imp('office/sprites/poseFrames.ts');
const championship = await imp('office/race/championship.ts');
const raceState = await imp('office/race/raceState.ts');
const effects = await imp('office/effects.ts');
const matrixEffect = await imp('office/engine/matrixEffect.ts');
const games = await imp('arcade/games.ts');

/** Decode the transport forms of an argument. */
function dec(v: any): any {
  if (Array.isArray(v)) return v.map(dec);
  if (v && typeof v === 'object') {
    if ('$undefined' in v) return undefined;
    if ('$num' in v) {
      const s = v.$num;
      return s === 'NaN' ? NaN : s === 'Infinity' ? Infinity : s === '-Infinity' ? -Infinity : -0;
    }
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, dec(x)]));
  }
  return v;
}

/** Encode a result for the wire. */
function enc(v: any): any {
  if (v === undefined) return { $undefined: true };
  if (typeof v === 'number') {
    if (Number.isNaN(v)) return { $num: 'NaN' };
    if (v === Infinity) return { $num: 'Infinity' };
    if (v === -Infinity) return { $num: '-Infinity' };
    if (Object.is(v, -0)) return { $num: '-0' };
    return v;
  }
  if (Array.isArray(v)) return v.map(enc);
  if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, enc(x)]));
  return v;
}

const FNS: Record<string, (...a: any[]) => any> = {
  // JavaScript builtins the port reproduces (sharedlogic.md 3.0)
  toFixed: (x: number, d: number) => x.toFixed(d),
  mathRound: (x: number) => Math.round(x),
  toInt32: (x: number) => x | 0,
  number: (s: string) => Number(s),
  numberToString: (x: number) => String(x),
  trim: (s: string) => s.trim(),
  // protocol.ts
  cleanName: (s: string, max: number) => protocol.cleanName(s, max),
  meetingSlug: (s: string | undefined) => protocol.meetingSlug(s),
  conferenceKey: (s: string | undefined, c: number, r: number) => protocol.conferenceKey(s, c, r),
  conferenceLabel: (s: string | undefined, c: number, r: number) => protocol.conferenceLabel(s, c, r),
  // timetracking / race
  formatWorkedTime: (ms: number) => tracking.formatWorkedTime(ms),
  raceClock: (ms: number) => raceState.raceClock(ms),
  pointsFor: (p: number) => championship.pointsFor(p),
  // orientation
  cellOrientation: (b: number) => orient.cellOrientation(b),
  quarterTurnsOf: (a: number | undefined) => orient.quarterTurnsOf(a),
  turnedExtent: (w: number, h: number, a: number | undefined) => orient.turnedExtent(w, h, a),
  turnFacing: (d: number, a: number | undefined) => orient.turnFacing(d, a),
  // specs and poses
  resolveCharacterSpec: (x: unknown) => characterSpec.resolveCharacterSpec(x),
  resolvePetConfig: (x: unknown) => characterSpec.resolvePetConfig(x),
  poseFrame: (spec: any, pose: string, frame: number, avail: number) => poseFrames.poseFrame(spec, pose, frame, avail),
  posePlaybackLength: (spec: any, pose: string, avail: number) => poseFrames.posePlaybackLength(spec, pose, avail),
  poseChain: (pose: string) => poseFrames.poseChain(pose),
  standColumn: (spec: any) => poseFrames.standColumn(spec),
  // warp
  warpStyle: (id: unknown) => effects.warpStyle(id),
  isWarpStyleId: (id: unknown) => effects.isWarpStyleId(id),
  matrixRainDim: (id: number, timer: number) => matrixEffect.matrixRainDim({ id, matrixEffectTimer: timer }),
  // arcade
  parseArcadeCatalog: (raw: unknown) => games.parseArcadeCatalog(raw),
};

const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
for await (const line of rl) {
  if (!line.trim()) continue;
  let reply: unknown;
  try {
    const req = JSON.parse(line);
    const f = FNS[req.fn];
    if (!f) throw new Error(`unknown function ${req.fn}`);
    reply = { ok: enc(f(...dec(req.args ?? []))) };
  } catch (e) {
    reply = { throws: String((e as Error)?.message ?? e) };
  }
  realLog(JSON.stringify(reply));
}
