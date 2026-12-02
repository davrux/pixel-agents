/**
 * Records what Chromium's DynamicsCompressorNode does with `micGraph.ts`'s safety-limiter settings
 * (threshold -6 dBFS, knee 0, ratio 20, attack 3 ms, release 250 ms), in headless Chromium's
 * OfflineAudioContext, on a few deterministic inputs. The Rust limiter (`chain::Limiter`, DEV-AUDIO-2)
 * is measured against these in `crates/pa-audio/tests/limiter_oracle.rs`.
 *
 * Run through native/oracle/pa-audio/gen.sh limiter (cwd must be server/).
 */
import { existsSync, mkdirSync, readdirSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const NATIVE = resolve(HERE, '../..');
const OUT = join(NATIVE, 'crates/pa-audio/fixtures/limiter');
const RATE = 48000;

/** Deterministic noise in [-1, 1): the same LCG the Rust tests use. */
let lcg = 7n;
const noise = (): number => {
  lcg = (lcg * 6364136223846793005n + 1442695040888963407n) & 0xffffffffffffffffn;
  return Number((lcg >> 33n)) / 2 ** 31 * 2 - 1;
};

type Scenario = { name: string; input: Float32Array; note: string };
const scenarios: Scenario[] = [];

// Sine bursts at steps of level, silence between them: the static curve, the attack and the release.
{
  const levels = [0.1, 0.4, 0.5, 0.7, 1.0, 2.0, 4.0, 0.3];
  const burst = Math.round(0.35 * RATE);
  const gap = Math.round(0.35 * RATE);
  const x = new Float32Array(levels.length * (burst + gap));
  levels.forEach((a, k) => {
    for (let i = 0; i < burst; i++) x[k * (burst + gap) + i] = a * Math.sin((2 * Math.PI * 400 * i) / RATE);
  });
  scenarios.push({ name: 'steps', input: x, note: `sine 400 Hz bursts of ${levels.join(', ')}, ${burst} samples each, ${gap} of silence between` });
}
// The release: a loud burst straight into a quiet continuous tone, so the gain coming back up can
// be read off the quiet part's level. Without silence in between there is nothing to hide it.
for (const [name, loud] of [['release4', 4.0], ['release1', 1.0], ['release2', 2.0]] as const) {
  const burst = Math.round(0.35 * RATE);
  const quiet = Math.round(1.5 * RATE);
  const lead = Math.round(0.3 * RATE);
  const x = new Float32Array(lead + burst + quiet);
  for (let i = 0; i < x.length; i++) {
    const a = i < lead ? 0.3 : i < lead + burst ? loud : 0.3;
    x[i] = a * Math.sin((2 * Math.PI * 400 * i) / RATE);
  }
  scenarios.push({ name, input: x, note: `0.3 s of a 0.3 tone, 0.35 s at ${loud}, then 1.5 s of 0.3 again` });
}
// A boosted speech-like signal: low-passed noise with a syllable envelope and pauses.
{
  const n = 3 * RATE;
  const x = new Float32Array(n);
  let lp1 = 0;
  let lp2 = 0;
  for (let i = 0; i < n; i++) {
    const t = i / RATE;
    lp1 += 0.25 * (noise() - lp1);
    lp2 += 0.05 * (lp1 - lp2);
    const syl = 0.5 + 0.5 * Math.sin(2 * Math.PI * 3.7 * t);
    const gate = t % 1.6 < 1.25 ? 1 : 0.05;
    x[i] = Math.fround(2.5 * (lp1 * 0.4 + lp2 * 1.6) * syl * gate);
  }
  scenarios.push({ name: 'speech', input: x, note: 'speech-like noise at about +10 dB over full scale before the limiter (a boosted microphone)' });
}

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
const browser = await chromium.launch({ headless: true, executablePath: candidates[0], args: ['--mute-audio'] });
const version: string = await browser.version();

/** Runs inside the page (a string, as in gen-synth.mts). The settings are micGraph.ts's. */
const PAGE_FN = `async ({ b64, rate }) => {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  const input = new Float32Array(bytes.buffer);
  const off = new OfflineAudioContext(1, input.length, rate);
  const buf = off.createBuffer(1, input.length, rate);
  buf.copyToChannel(input, 0);
  const src = off.createBufferSource();
  src.buffer = buf;
  const limiter = off.createDynamicsCompressor();
  limiter.threshold.value = -6;
  limiter.knee.value = 0;
  limiter.ratio.value = 20;
  limiter.attack.value = 0.003;
  limiter.release.value = 0.25;
  src.connect(limiter);
  limiter.connect(off.destination);
  src.start();
  const out = (await off.startRendering()).getChannelData(0);
  const ob = new Uint8Array(out.buffer, out.byteOffset, out.byteLength);
  let s = '';
  for (let i = 0; i < ob.length; i += 0x8000) s += String.fromCharCode(...ob.subarray(i, i + 0x8000));
  return btoa(s);
}`;

mkdirSync(OUT, { recursive: true });
const index: Record<string, unknown>[] = [];
for (const sc of scenarios) {
  const page = await browser.newPage();
  await page.goto('about:blank');
  const inBytes = Buffer.from(sc.input.buffer, sc.input.byteOffset, sc.input.byteLength);
  const b64: string = await page.evaluate(`(${PAGE_FN})(${JSON.stringify({ b64: inBytes.toString('base64'), rate: RATE })})`);
  const out = Buffer.from(b64, 'base64');
  writeFileSync(join(OUT, `${sc.name}_in.f32`), inBytes);
  writeFileSync(join(OUT, `${sc.name}_out.f32`), out);
  index.push({ name: sc.name, note: sc.note, samples: sc.input.length });
  await page.close();
}
await browser.close();
writeFileSync(
  join(OUT, 'index.json'),
  JSON.stringify({ rate: RATE, browser: version, generator: 'native/oracle/pa-audio/gen-limiter.mts', scenarios: index }, null, 1) + '\n',
);
console.log(`[pa-audio oracle] limiter: ${scenarios.length} scenarios, ${version}`);
