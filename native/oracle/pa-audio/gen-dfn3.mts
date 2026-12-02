/**
 * Records what the REAL DeepFilterNet3 runtime that the Electron client ships (df_bg.wasm, built from
 * upstream libDF at a pinned commit by scripts/build-deepfilter-wasm.sh) does to a fixture, under Node.
 *
 * Nothing is re-implemented: the glue (df.js), the wasm and the model archive are the files in
 * client/public/deepfilter, driven exactly as `voice/deepFilter.ts`'s worklet drives them: 480-sample
 * hops through `df_process_frame`, attenuation limit 100 dB.
 *
 * The input is synthetic and deterministic (no recorded speech is committed): a voiced-speech-like
 * harmonic source with formant-ish emphasis and syllable envelope, broadband noise under it at a
 * moderate signal-to-noise ratio, a few clicks, a stretch of noise alone and a stretch of silence, so
 * every branch of the model's stage logic (noise only, noisy speech, near-silence) is exercised.
 *
 * Run through native/oracle/pa-audio/gen.sh dfn3 (cwd = server/).
 */
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const NATIVE = resolve(HERE, '../..');
const REPO = resolve(NATIVE, '..');
const OUT = join(NATIVE, 'crates/pa-audio/fixtures/dfn3');
const PUB = join(REPO, 'client/public/deepfilter');

const wasmBytes = readFileSync(join(PUB, 'df_bg.wasm'));
const glue = readFileSync(join(PUB, 'df.js'), 'utf8');
const model = readFileSync(join(PUB, 'DeepFilterNet3_onnx.tar.gz'));

// deepFilter.ts's prelude: a Latin-1 TextDecoder for panic messages.
if (typeof (globalThis as any).TextDecoder === 'undefined') throw new Error('Node has TextDecoder');
const wasm_bindgen = new Function(`${glue}; return wasm_bindgen;`)();
wasm_bindgen.initSync(new WebAssembly.Module(wasmBytes));
const st = wasm_bindgen.df_create(new Uint8Array(model), 100);
const hop: number = wasm_bindgen.df_get_frame_length(st);
if (hop !== 480) throw new Error(`unexpected hop ${hop}`);

// ---- the fixture signal -------------------------------------------------------------
const RATE = 48000;
const SECONDS = 6;
const N = RATE * SECONDS;
let seed = 0x12345678;
const rnd = (): number => {
  seed = (Math.imul(seed, 1664525) + 1013904223) | 0;
  return ((seed >>> 8) / 8388608) - 1;
};
const x = new Float32Array(N);
let lp = 0;
for (let i = 0; i < N; i++) {
  const t = i / RATE;
  // 0-2 s noisy "speech", 2-3.5 s noise only, 3.5-4.5 s silence, 4.5-6 s louder noisy speech.
  const speechOn = t < 2 || t >= 4.5;
  const f0 = 120 + 25 * Math.sin(2 * Math.PI * 0.7 * t);
  let voiced = 0;
  if (speechOn) {
    for (let h = 1; h <= 24; h++) {
      const f = f0 * h;
      if (f > 7000) break;
      // two broad formants near 700 Hz and 1800 Hz
      const env = Math.exp(-(((f - 700) / 500) ** 2)) + 0.6 * Math.exp(-(((f - 1800) / 700) ** 2)) + 0.05;
      voiced += (env / h ** 0.5) * Math.sin(2 * Math.PI * f * t + h);
    }
    const syl = Math.max(0, Math.sin(2 * Math.PI * 3.2 * t)) ** 0.7;
    voiced *= 0.09 * syl * (t >= 4.5 ? 1.8 : 1);
  }
  lp += 0.35 * (rnd() - lp);
  let noise = 0;
  if (t < 3.5 || t >= 4.5) noise = 0.012 * (rnd() * 0.5 + lp * 1.5);
  x[i] = voiced + noise;
}
// A few clicks (keyboard-like).
for (const at of [0.8, 1.3, 2.6, 5.1]) {
  for (let k = 0; k < 60; k++) x[Math.floor(at * RATE) + k] += 0.25 * Math.exp(-k / 12) * rnd();
}

// ---- run it, hop by hop, as the worklet does -------------------------------------------
const y = new Float32Array(N);
for (let off = 0; off + hop <= N; off += hop) {
  const out: Float32Array = wasm_bindgen.df_process_frame(st, x.subarray(off, off + hop));
  y.set(out, off);
}

mkdirSync(OUT, { recursive: true });
const bytes = (a: Float32Array): Buffer => Buffer.from(a.buffer, a.byteOffset, a.byteLength);
writeFileSync(join(OUT, 'input.f32'), bytes(x));
writeFileSync(join(OUT, 'output_wasm.f32'), bytes(y));
const energy = (a: Float32Array, from: number, to: number): number => {
  let e = 0;
  for (let i = Math.round(from); i < Math.round(to); i++) e += a[i] * a[i];
  return e / (Math.round(to) - Math.round(from));
};
const seg = (s: number, e: number) => ({ in: energy(x, s * RATE, e * RATE), out: energy(y, s * RATE, e * RATE) });
writeFileSync(
  join(OUT, 'index.json'),
  JSON.stringify(
    {
      generator: 'native/oracle/pa-audio/gen-dfn3.mts',
      rate: RATE,
      hop,
      attenLimDb: 100,
      samples: N,
      model: 'client/public/deepfilter/DeepFilterNet3_onnx.tar.gz',
      node: process.version,
      segments: { noisySpeech1: seg(0.5, 2), noiseOnly: seg(2.2, 3.5), silence: seg(3.7, 4.5), noisySpeech2: seg(4.7, 6) },
    },
    null,
    1,
  ) + '\n',
);
console.log('[pa-audio oracle] dfn3', JSON.stringify(seg(0.5, 2)), JSON.stringify(seg(2.2, 3.5)));
