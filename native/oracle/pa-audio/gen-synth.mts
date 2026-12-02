/**
 * Records what the REAL sound.ts / raceSound.ts render, in headless Chromium's OfflineAudioContext.
 *
 * Nothing is re-implemented here. The two TypeScript modules are bundled with esbuild exactly as
 * they stand in client/src, run in a page whose `AudioContext` constructor hands back an
 * OfflineAudioContext (so the module's own `ctx ??= new AudioContext()` gets it), and every
 * scenario's output is written as raw little-endian f32 plus an index describing what was played.
 * The Rust side (`crates/pa-audio/tests/synth_oracle.rs`) replays the same scenarios and must stay
 * within -60 dB of these buffers.
 *
 * `Math.random` is replaced by a seeded generator (mulberry32) so the tyre noise of the engine is
 * the same noise in both worlds; the Rust port of that generator is `synth::Mulberry32`.
 *
 * Run through native/oracle/pa-audio/gen.sh (cwd must be server/ for tsx and esbuild resolution).
 */
import { existsSync, mkdirSync, readdirSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { requireVia } from '../../tools/lib/env.mts';

const HERE = dirname(fileURLToPath(import.meta.url));
const NATIVE = resolve(HERE, '../..');
const REPO = resolve(NATIVE, '..');
const OUT = join(NATIVE, 'crates/pa-audio/fixtures/synth');
const SEED = 0x5eed1234;
const RATE = 48000;

const esbuild = requireVia('tsx', 'esbuild');
const bundle: string = esbuild.buildSync({
  stdin: {
    contents: `export * as sound from './sound.ts'; export * as race from './raceSound.ts';`,
    resolveDir: join(REPO, 'client/src'),
    loader: 'ts',
  },
  bundle: true,
  format: 'iife',
  globalName: 'PA',
  write: false,
  logLevel: 'silent',
}).outputFiles[0].text;

/* ---------------------------------------------------------------------------------- scenarios */
type NoteSpec = { freq: number; start: number; dur: number; vol: number; type?: string };
type Update = { sample: number; speed: number; top: number; sliding: boolean };
type Scenario =
  | { name: string; kind: 'program'; program: 'playDoneSound' | 'playPermissionSound'; alertVolume: number; frames: number }
  | { name: string; kind: 'notes'; notes: NoteSpec[]; alertVolume: number; frames: number }
  | { name: string; kind: 'race'; program: 'lightsBeep' | 'finishChime' | 'recordChime'; arg?: boolean; alertVolume: number; frames: number }
  | { name: string; kind: 'engine'; alertVolume: number; frames: number; updates: Update[]; stopSample: number | null };

const s = (sec: number): number => Math.round(sec * RATE);
const scenarios: Scenario[] = [];

scenarios.push({ name: 'done', kind: 'program', program: 'playDoneSound', alertVolume: 1, frames: s(0.4) });
scenarios.push({ name: 'done_half', kind: 'program', program: 'playDoneSound', alertVolume: 0.5, frames: s(0.4) });
scenarios.push({ name: 'permission', kind: 'program', program: 'playPermissionSound', alertVolume: 1, frames: s(0.4) });
scenarios.push({ name: 'lights_red', kind: 'race', program: 'lightsBeep', arg: false, alertVolume: 1, frames: s(0.3) });
scenarios.push({ name: 'lights_go', kind: 'race', program: 'lightsBeep', arg: true, alertVolume: 1, frames: s(0.6) });
scenarios.push({ name: 'finish_win', kind: 'race', program: 'finishChime', arg: true, alertVolume: 1, frames: s(0.7) });
scenarios.push({ name: 'finish_lose', kind: 'race', program: 'finishChime', arg: false, alertVolume: 0.8, frames: s(0.4) });
scenarios.push({ name: 'record', kind: 'race', program: 'recordChime', alertVolume: 1, frames: s(0.4) });

// The five conference reaction jingles, copied from client/src/conference/reactions.ts by the
// generator reading the file (below), so a changed jingle is a changed fixture.
const V = 0.1;
const reactionSource = (await import('node:fs')).readFileSync(join(REPO, 'client/src/conference/reactions.ts'), 'utf8');
const reactionsBlock = reactionSource.slice(reactionSource.indexOf('export const REACTIONS'), reactionSource.indexOf('/** Call from the gesture'));
const reactions: { id: string; notes: NoteSpec[] }[] = new Function('V', `${reactionsBlock.replace('export const REACTIONS: readonly Reaction[] =', 'return').replace(/\/\/.*$/gm, '')}`)(V);
for (const r of reactions) {
  const end = Math.max(...r.notes.map((n) => n.start + n.dur));
  scenarios.push({ name: `reaction_${r.id}`, kind: 'notes', notes: r.notes, alertVolume: 1, frames: s(end + 0.05) });
}

// An oscillator grid: every waveform at frequencies spread over the whole wavetable range, with
// the envelope the chimes use. 0.1 s each so the fixture stays small.
for (const type of ['sine', 'square', 'sawtooth', 'triangle']) {
  for (const freq of [55, 110, 220, 440, 880, 1760, 3520, 7040, 12000]) {
    scenarios.push({ name: `osc_${type}_${freq}`, kind: 'notes', notes: [{ freq, start: 0, dur: 0.1, vol: 0.5, type }], alertVolume: 1, frames: s(0.11) });
  }
}

// The engine: updates on a 768-sample (16 ms) grid, which is a multiple of the 128-frame render
// quantum, so `ctx.currentTime` is exactly the scripted time in both worlds.
const GRID = 768;
const ramp = (n: number, f: (i: number) => [number, boolean]): Update[] =>
  Array.from({ length: n }, (_, i) => ({ sample: i * GRID, speed: f(i)[0], top: 320, sliding: f(i)[1] }));
scenarios.push({ name: 'engine_idle', kind: 'engine', alertVolume: 1, frames: s(0.5), updates: ramp(1, () => [0, false]), stopSample: null });
scenarios.push({
  name: 'engine_sweep',
  kind: 'engine',
  alertVolume: 1,
  frames: s(1.6),
  updates: ramp(100, (i) => [i < 50 ? (i / 50) * 320 : 320 - ((i - 50) / 50) * 320, false]),
  stopSample: null,
});
scenarios.push({
  name: 'engine_skid',
  kind: 'engine',
  alertVolume: 0.7,
  frames: s(1.2),
  updates: ramp(75, (i) => [200 + 100 * Math.sin(i / 7), i >= 20 && i < 55]),
  stopSample: s(1.0) - (s(1.0) % 128),
});
// A gap: one update, nothing for 0.4 s, then another (the ramp starts at the PREVIOUS event).
scenarios.push({
  name: 'engine_gap',
  kind: 'engine',
  alertVolume: 1,
  frames: s(1.0),
  updates: [
    { sample: 0, speed: 0, top: 320, sliding: false },
    { sample: GRID * 25, speed: 320, top: 320, sliding: true },
    { sample: GRID * 26, speed: 160, top: 320, sliding: false },
  ],
  stopSample: null,
});

/* -------------------------------------------------------------------------------- browser */
const PW = join(NATIVE, 'target/tools/playwright/node_modules/playwright-core/index.mjs');
const candidates = [
  process.env.PA_CHROMIUM,
  ...['chromium_headless_shell', 'chromium'].flatMap((d) => {
    const root = join(homedir(), '.cache/ms-playwright');
    return existsSync(root)
      ? readdirSync(root).filter((x) => x.startsWith(d)).sort().reverse().flatMap((x) => [
          join(root, x, 'chrome-headless-shell-linux64/chrome-headless-shell'),
          join(root, x, 'chrome-linux64/chrome'),
        ])
      : [];
  }),
].filter((x): x is string => !!x && existsSync(x));
if (!existsSync(PW) || candidates.length === 0) {
  console.error(`playwright-core (${PW}) or a Chromium under ~/.cache/ms-playwright is missing; install them, or set PA_CHROMIUM`);
  process.exit(2);
}
const { chromium } = await import(pathToFileURL(PW).href);
const browser = await chromium.launch({ headless: true, executablePath: candidates[0], args: ['--mute-audio', '--autoplay-policy=no-user-gesture-required'] });
const version: string = await browser.version();


/** Runs inside the page. A string, not a closure: tsx would inject its `__name` helper into a closure. */
const PAGE_FN = `async ({ bundle, sc, seed, rate }) => {
  let st = seed | 0;
  Math.random = () => {
    st = (st + 0x6d2b79f5) | 0;
    let t = Math.imul(st ^ (st >>> 15), 1 | st);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const off = new OfflineAudioContext(1, sc.frames, rate);
  const realResume = off.resume.bind(off);
  off.resume = () => Promise.resolve();
  window.AudioContext = function () { return off; };
  new Function(bundle + ';window.PA=PA;')();
  const PA = window.PA;
  PA.sound.setSoundEnabled(true);
  PA.sound.setAlertVolume(sc.alertVolume);
  if (sc.kind === 'program') await PA.sound[sc.program]();
  else if (sc.kind === 'notes') await PA.sound.playNotes(sc.notes);
  else if (sc.kind === 'race') {
    if (sc.program === 'lightsBeep' || sc.program === 'finishChime') PA.race[sc.program](sc.arg);
    else PA.race[sc.program]();
  } else {
    const eng = new PA.race.EngineSound();
    eng.start();
    const at = (sample, fn) => {
      if (sample === 0) return fn();
      off.suspend(sample / rate).then(() => { fn(); realResume(); });
    };
    for (const u of sc.updates) at(u.sample, () => eng.update(u.speed, u.top, u.sliding));
    if (sc.stopSample !== null) at(sc.stopSample, () => eng.stop());
  }
  const buf = await off.startRendering();
  const data = buf.getChannelData(0);
  const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}`;

mkdirSync(OUT, { recursive: true });
const index: Record<string, unknown>[] = [];

for (const sc of scenarios) {
  const page = await browser.newPage();
  await page.goto('about:blank');
  const b64: string = await page.evaluate(`(${PAGE_FN})(${JSON.stringify({ bundle, sc, seed: SEED, rate: RATE })})`);
  const bytes = Buffer.from(b64, 'base64');
  writeFileSync(join(OUT, `${sc.name}.f32`), bytes);
  index.push({ ...sc, file: `${sc.name}.f32`, samples: bytes.length / 4 });
  await page.close();
}
await browser.close();
writeFileSync(
  join(OUT, 'index.json'),
  JSON.stringify({ rate: RATE, seed: SEED, browser: version, generator: 'native/oracle/pa-audio/gen-synth.mts', scenarios: index }, null, 1) + '\n',
);
console.log(`[pa-audio oracle] ${scenarios.length} scenarios, ${version}`);
