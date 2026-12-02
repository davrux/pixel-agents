/**
 * MediaPipe oracle for the person segmenter (gate S7). The vendored tasks-vision 1.0.1 WASM and
 * the bundled selfie_segmenter.tflite (exactly what `client/public/mediapipe` serves) are run in
 * headless Chromium on 20 frames of 256x256, and the confidence mask of each is recorded:
 *
 *   tests/fixtures/segment/frame_NN.png   the input, 8-bit RGB, 256x256, lossless
 *   tests/fixtures/segment/mask_NN.png    the foreground confidence, 8-bit gray (value = round(p*255))
 *   tests/fixtures/segment/cat_NN.png     the category mask MediaPipe returns (what LiveKit uses)
 *   tests/fixtures/segment/index.json     per frame: kind, source, how it was made; the runtime used
 *
 * The frames come from MediaPipe's own public test assets (Apache-2.0, storage.googleapis.com/
 * mediapipe-assets), downloaded once into native/target/tools/segment-inputs with their sha256
 * pinned below, cropped to squares or recomposed in a 2D canvas. Kinds: person, two-people,
 * backlit, low-light, no-person (a burger, animals, objects: the model's idea of a person there is part of
 * what is compared), empty (a drawn room: there is no photo of an empty room to download). A 256x256 input makes MediaPipe's own resize an identity, so the mask
 * is the model's native 256x256 output.
 */
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, extname } from 'node:path';

import { CRATE, NATIVE, REPO, launch } from './lib-browser.mts';

const BASE = 'https://storage.googleapis.com/mediapipe-assets/';
const ASSETS: Record<string, string> = {
  'portrait.jpg': 'a6f11efaa834706db23f275b6115058fa87fc7f14362681e6abe14e82749de3e',
  'portrait_rotated.jpg': 'f91ca0e4f827b06e9ac037cf58d95f1f3ffbe34238119b7d47eda35456007f33',
  'pose.jpg': 'c8a830ed683c0276d713dd5aeda28f415f10cd6291972084a40d0d8b934ed62b',
  'male_full_height_hands.jpg': '8a7fe5be8b90d6078b09913ca28f7e5d342f8d3cde856ab4e3327d2970b887f8',
  'woman_hands.jpg': '70cbeb38e198c9862202e0979c21a99b40ca980d3e7b250176c85b1636a40f12',
  'thumb_up.jpg': '5d673c081ab13b8a1812269ff57047066f9c33c07db5f4178089e8cb3fdc0291',
  'victory.jpg': '84cb8853e3df614e0cb5c93a25e3e2f38ea5e4f92fd428ee7d867ed3479d5764',
  'fist.jpg': '43fa1cabf3f90d574accc9a56986e2ee48638ce59fc65af1846487f73bb2ef24',
  'pointing_up.jpg': 'ecf8ca2611d08fa25948a4fc10710af9120e88243a54da6356bacea17ff3e36e',
  'segmentation_input_rotation0.jpg': '5bf58d8af1f1c33224f3f3bc0ce451c8daf0739cc15a86d59d8c3bf2879afb97',
  'burger.jpg': '97c15bbbf3cf3615063b1031c85d669de55839f59262bbe145d15ca75b36ecbf',
  'cats_and_dogs.jpg': 'a2eaa7ad3a1aae4e623dd362a5f737e8a88d122597ecd1a02b3e1444db56df9c',
  'multi_objects.jpg': 'ada6e36b40519cf0a4fbdf1b535de7fa7d0c472f2c0a08ada8ee5728e16c0c68',
};
const sha = (b: Uint8Array): string => createHash('sha256').update(b).digest('hex');
const inputsDir = join(NATIVE, 'target/tools/segment-inputs');
mkdirSync(inputsDir, { recursive: true });
const imgs: Record<string, Buffer> = {};
for (const [name, want] of Object.entries(ASSETS)) {
  const file = join(inputsDir, name);
  if (!existsSync(file)) {
    const r = await fetch(BASE + name);
    if (!r.ok) throw new Error(`${name}: HTTP ${r.status}`);
    writeFileSync(file, Buffer.from(await r.arrayBuffer()));
  }
  const bytes = readFileSync(file);
  if (sha(bytes) !== want) throw new Error(`${name}: sha256 ${sha(bytes)} is not the pinned ${want}`);
  imgs[name] = bytes;
}

// ---- the 20 frames: [name, kind, recipe] ------------------------------------------------------------------
// recipe: { src, fx, fy } = cover crop centred at (fx, fy) fractions; filter = CSS filter; flip; or a composite
type Recipe = { src: string; fx?: number; fy?: number; filter?: string; flip?: boolean; glare?: boolean } | { composite: [Recipe, Recipe] } | { synthetic: 'room' };
const R = (src: string, fx = 0.5, fy = 0.5, extra: Partial<Recipe> = {}): Recipe => ({ src, fx, fy, ...extra }) as Recipe;
const frames: [string, string, Recipe][] = [
  ['portrait', 'person', R('portrait.jpg', 0.5, 0.35)],
  ['portrait_rotated', 'person', R('portrait_rotated.jpg', 0.5, 0.5)],
  ['pose_full_body', 'person', R('pose.jpg', 0.5, 0.5)],
  ['standing_man', 'person', R('male_full_height_hands.jpg', 0.5, 0.4)],
  ['woman_hands', 'person', R('woman_hands.jpg', 0.5, 0.35)],
  ['thumb_up', 'person', R('thumb_up.jpg')],
  ['victory', 'person', R('victory.jpg')],
  ['fist', 'person', R('fist.jpg')],
  ['pointing_up', 'person', R('pointing_up.jpg')],
  ['portrait_flipped', 'person', R('portrait.jpg', 0.5, 0.35, { flip: true })],
  ['children_and_horse', 'two-people', R('segmentation_input_rotation0.jpg')],
  ['portrait_and_pose', 'two-people', { composite: [R('portrait.jpg', 0.5, 0.3), R('pose.jpg', 0.5, 0.5)] }],
  ['thumb_and_victory', 'two-people', { composite: [R('thumb_up.jpg'), R('victory.jpg')] }],
  ['portrait_backlit', 'backlit', R('portrait.jpg', 0.5, 0.35, { filter: 'brightness(0.4) contrast(1.5)', glare: true })],
  ['standing_man_backlit', 'backlit', R('male_full_height_hands.jpg', 0.5, 0.4, { filter: 'brightness(0.45) contrast(1.4)', glare: true })],
  ['pose_low_light', 'low-light', R('pose.jpg', 0.5, 0.5, { filter: 'brightness(0.3)' })],
  ['burger', 'no-person', R('burger.jpg')],
  ['cats_and_dogs', 'no-person', R('cats_and_dogs.jpg', 0.5, 0.5)],
  ['multi_objects', 'no-person', R('multi_objects.jpg', 0.4, 0.5)],
  ['room_synthetic', 'empty', { synthetic: 'room' }],
];

// ---- a localhost-only server for the page, the bundle, the WASM and the model --------------------------------------
const pub = join(REPO, 'client/public/mediapipe');
const bundlePath = join(REPO, 'client/node_modules/@mediapipe/tasks-vision/vision_bundle.mjs');
const MIME: Record<string, string> = { '.js': 'text/javascript', '.mjs': 'text/javascript', '.wasm': 'application/wasm', '.tflite': 'application/octet-stream', '.html': 'text/html', '.jpg': 'image/jpeg' };
const page$ = `<!doctype html><meta charset="utf-8"><body></body>`;
const server = createServer((req, res) => {
  const u = decodeURIComponent((req.url ?? '/').split('?')[0]);
  let file: string | null = null;
  if (u === '/') { res.setHeader('content-type', 'text/html'); res.end(page$); return; }
  if (u === '/vision_bundle.mjs') file = bundlePath;
  else if (u === '/selfie_segmenter.tflite') file = join(pub, 'selfie_segmenter.tflite');
  else if (/^\/wasm\/[\w.]+$/.test(u)) file = join(pub, u);
  else if (/^\/img\/[\w.]+$/.test(u) && imgs[u.slice(5)]) { res.setHeader('content-type', 'image/jpeg'); res.end(imgs[u.slice(5)]); return; }
  if (!file || !existsSync(file)) { res.statusCode = 404; res.end(); return; }
  res.setHeader('content-type', MIME[extname(file)] ?? 'application/octet-stream');
  res.end(readFileSync(file));
});
await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
const port = (server.address() as { port: number }).port;

const { browser, version } = await launch();
try {
  const page = await browser.newPage();
  await page.addInitScript('window.__name = (f) => f;');
  await page.goto(`http://127.0.0.1:${port}/`);
  const built: { frames: string[] } = await page.evaluate(async (args: { frames: [string, string, any][] }) => {
    const out: string[] = [];
    const load = async (src: string): Promise<ImageBitmap> => createImageBitmap(await (await fetch(`/img/${src}`)).blob());
    const cover = (g: CanvasRenderingContext2D, bmp: ImageBitmap, r: any, dx: number, dy: number, size: number): void => {
      const s = Math.min(bmp.width, bmp.height);
      const sx = Math.max(0, Math.min(bmp.width - s, (r.fx ?? 0.5) * bmp.width - s / 2));
      const sy = Math.max(0, Math.min(bmp.height - s, (r.fy ?? 0.5) * bmp.height - s / 2));
      g.save();
      if (r.filter) g.filter = r.filter;
      if (r.flip) { g.translate(dx + size, dy); g.scale(-1, 1); g.drawImage(bmp, sx, sy, s, s, 0, 0, size, size); } else g.drawImage(bmp, sx, sy, s, s, dx, dy, size, size);
      g.restore();
    };
    for (const [name, , recipe] of args.frames) {
      const c = document.createElement('canvas');
      c.width = 256; c.height = 256;
      const g = c.getContext('2d')!;
      g.imageSmoothingQuality = 'high';
      if ('composite' in recipe) {
        // two square crops, each squeezed into half the width (tall people stay tall)
        for (let k = 0; k < 2; k++) {
          const r = recipe.composite[k];
          const bmp = await load(r.src);
          const w = bmp.width, h = bmp.height;
          const cw = Math.min(w, h * 0.5), ch = h;
          const sx = Math.max(0, Math.min(w - cw, (r.fx ?? 0.5) * w - cw / 2));
          g.drawImage(bmp, sx, 0, cw, ch, k * 128, 0, 128, 256);
        }
      } else if ('synthetic' in recipe) {
        const grd = g.createLinearGradient(0, 0, 256, 256);
        grd.addColorStop(0, '#d8d2c4'); grd.addColorStop(1, '#a9b2b8');
        g.fillStyle = grd; g.fillRect(0, 0, 256, 256);
        g.fillStyle = '#8a7b6a'; g.fillRect(0, 190, 256, 66);
        g.fillStyle = '#e9eef2'; g.fillRect(150, 30, 80, 100);
        g.fillStyle = '#5b7a99'; g.fillRect(24, 90, 70, 100);
      } else {
        const bmp = await load(recipe.src);
        cover(g, bmp, recipe, 0, 0, 256);
        if (recipe.glare) {
          const gl = g.createLinearGradient(0, 0, 256, 0);
          gl.addColorStop(0, 'rgba(255,255,255,0.0)'); gl.addColorStop(0.85, 'rgba(255,250,235,0.0)'); gl.addColorStop(1, 'rgba(255,250,235,0.75)');
          g.fillStyle = gl; g.globalCompositeOperation = 'lighter'; g.fillRect(0, 0, 256, 256); g.globalCompositeOperation = 'source-over';
        }
      }
      const blob: Blob = await new Promise((r) => c.toBlob((b) => r(b!), 'image/png'));
      const u = new Uint8Array(await blob.arrayBuffer());
      let s = '';
      for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode(...u.subarray(i, i + 8192));
      out.push(btoa(s));
    }
    return { frames: out };
  }, { frames });

  const dir = join(CRATE, 'tests/fixtures/segment');
  mkdirSync(dir, { recursive: true });
  built.frames.forEach((b, i) => writeFileSync(join(dir, `frame_${String(i).padStart(2, '0')}.png`), Buffer.from(b, 'base64')));

  // MediaPipe on the exact bytes that were written
  const runs: Record<string, { conf: string[]; cat: string | null; size: number[]; error?: string }> = {};
  for (const delegate of ['CPU', 'GPU']) {
    runs[delegate] = await page.evaluate(async (args: { delegate: string; frames: string[] }) => {
      try {
        const vision: any = await import('/vision_bundle.mjs');
        const fileset = await vision.FilesetResolver.forVisionTasks('/wasm');
        const seg = await vision.ImageSegmenter.createFromOptions(fileset, { baseOptions: { modelAssetPath: '/selfie_segmenter.tflite', delegate: args.delegate }, runningMode: 'IMAGE', outputCategoryMask: true, outputConfidenceMasks: true });
        const conf: string[] = [];
        let cat: string[] = [];
        const size: number[] = [];
        const b64u8 = (u: Uint8Array): string => { let s = ''; for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode(...u.subarray(i, i + 8192)); return btoa(s); };
        for (const b64 of args.frames) {
          const bmp = await createImageBitmap(new Blob([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], { type: 'image/png' }));
          const r = seg.segment(bmp);
          const masks = r.confidenceMasks as any[];
          // all masks, as float32 -> u16, concatenated: [count, w, h] in `size` of the first frame
          const parts: Uint8Array[] = [];
          for (const m of masks) {
            const f = m.getAsFloat32Array();
            const u16 = new Uint16Array(f.length);
            for (let i = 0; i < f.length; i++) u16[i] = Math.round(Math.min(1, Math.max(0, f[i])) * 65535);
            parts.push(new Uint8Array(u16.buffer));
            if (size.length === 0) size.push(masks.length, m.width, m.height);
          }
          const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
          let o = 0; for (const p of parts) { all.set(p, o); o += p.length; }
          conf.push(b64u8(all));
          cat.push(b64u8(r.categoryMask.getAsUint8Array()));
          r.close?.();
        }
        return { conf, cat: JSON.stringify(cat), size };
      } catch (e) { return { conf: [], cat: null, size: [], error: String(e) }; }
    }, { delegate, frames: built.frames });
  }
  for (const d of ['CPU', 'GPU']) console.log(d, runs[d].error ?? `${runs[d].conf.length} frames, masks x w x h = ${runs[d].size}`);
  if (runs.CPU.error) throw new Error(`MediaPipe CPU delegate failed: ${runs.CPU.error}`);
  const cpu = runs.CPU;
  const cats: string[] = JSON.parse(cpu.cat!);
  const [count, mw, mh] = cpu.size;
  const { PNG } = (await import(pathToFileURLish(join(REPO, 'server/node_modules/pngjs/lib/png.js')))) as any;
  const gray = (u8: Uint8Array, w: number, h: number): Buffer => {
    const p = new PNG({ width: w, height: h, colorType: 0, inputColorType: 0, inputHasAlpha: false, bitDepth: 8 });
    for (let i = 0; i < w * h; i++) { p.data[i * 4] = p.data[i * 4 + 1] = p.data[i * 4 + 2] = u8[i]; p.data[i * 4 + 3] = 255; }
    return PNG.sync.write(p, { colorType: 0, inputColorType: 6, inputHasAlpha: true });
  };
  cpu.conf.forEach((b64, i) => {
    const all = Buffer.from(b64, 'base64');
    const n = mw * mh;
    // the foreground mask is the LAST one for a two-class output, the only one otherwise
    const k = count - 1;
    const u16 = new Uint16Array(all.buffer, all.byteOffset + k * n * 2, n);
    const u8 = Uint8Array.from(u16, (v) => Math.round(v / 257));
    writeFileSync(join(dir, `mask_${String(i).padStart(2, '0')}.png`), gray(u8, mw, mh));
    writeFileSync(join(dir, `cat_${String(i).padStart(2, '0')}.png`), gray(Uint8Array.from(Buffer.from(cats[i], 'base64')), mw, mh));
  });
  let gpuNote = runs.GPU.error ? `GPU delegate unavailable: ${runs.GPU.error.slice(0, 120)}` : `GPU delegate ran (${runs.GPU.conf.length} frames, not recorded)`;
  writeFileSync(join(dir, 'index.json'), JSON.stringify({
    browser: version, mediapipe: '@mediapipe/tasks-vision 1.0.1 (client/public/mediapipe/wasm)', delegate: 'CPU (XNNPACK), IMAGE mode', maskCount: count, maskSize: [mw, mh], gpuNote,
    source: `${BASE}<name> (Apache-2.0 MediaPipe test assets), sha256 pinned in tools/oracle-segment.mts`,
    frames: frames.map(([name, kind, recipe], i) => ({ index: i, name, kind, recipe })),
  }, null, 1));
  console.log(`segment oracle: ${frames.length} frames, ${count} mask(s) of ${mw}x${mh}; ${gpuNote}`);
} finally {
  await browser.close();
  server.close();
}

function pathToFileURLish(p: string): string { return new URL(`file://${p}`).href; }
