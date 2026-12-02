/**
 * The compositor oracle (CONFERENCE-90..92): `@livekit/track-processors` 0.7.2's own WebGL
 * pipeline (`src/webgl/index.ts`, its shaders, `resizeImageToCover`), bundled with esbuild and run
 * in headless Chromium on frames and masks, and `videoFilters.ts`'s own generated backgrounds.
 *
 *   native/crates/pa-conference/tools/fixtures.sh composite
 *
 * Inputs are pa-media's recorded segmenter frames (256x256 photos, MediaPipe's category masks:
 * 0 on the person, 255 on the background, exactly what LiveKit's `BackgroundProcessor` feeds the
 * shader). Each is stretched to 640x360 to be a camera-shaped frame; the mask texture is the
 * 256x256 category mask as an R8 texture, as MediaPipe's `getAsWebGLTexture()` hands it over.
 * Everything else, `updateMask`, the blur passes, the composite shader, is track-processors'.
 *
 * Writes tests/fixtures/composite/: `in_NN.png`, `out_<variant>_NN.png`, `bg_<id>.png` (the three
 * generated backgrounds as the canvas draws them, 1280x720, before the JPEG the pipeline puts them
 * through) and `index.json`.
 */
import { execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = resolve(HERE, '..');
const NATIVE = resolve(CRATE, '../..');
const REPO = resolve(NATIVE, '..');
const SEG = join(NATIVE, 'crates/pa-media/tests/fixtures/segment');

// ---- the bundle: track-processors' WebGL code and videoFilters, nothing else ---------------------------------
const tp = join(REPO, 'node_modules/.pnpm', readdirSync(join(REPO, 'node_modules/.pnpm')).find((d) => d.startsWith('@livekit+track-processors@0.7.2'))!, 'node_modules/@livekit/track-processors/src');
const work = join(NATIVE, 'target/tools/conference-composite');
mkdirSync(work, { recursive: true });
const entry = join(work, 'entry.ts');
writeFileSync(entry, `export { setupWebGL } from ${JSON.stringify(join(tp, 'webgl/index.ts'))};\nexport { VIDEO_FILTERS, backgroundUrl } from ${JSON.stringify(join(REPO, 'client/src/conference/videoFilters.ts'))};\n`);
// esbuild is a dependency of vite and tsx, not of this repo's packages: take the copy pnpm installed.
const esbuildDir = readdirSync(join(REPO, 'node_modules/.pnpm')).find((d) => d.startsWith('esbuild@'))!;
const esbuild = createRequire(join(REPO, 'node_modules/.pnpm', esbuildDir, 'node_modules/esbuild/'))('./lib/main.js') as any;
await esbuild.build({
  entryPoints: [entry],
  bundle: true,
  format: 'esm',
  platform: 'browser',
  outfile: join(work, 'bundle.mjs'),
  logLevel: 'error',
  plugins: [{
    name: 'logger-stub',
    setup(b: any) {
      // track-processors' logger pulls in all of livekit-client for a log function; a no-op does.
      b.onResolve({ filter: /\/logger$/ }, () => ({ path: 'logger-stub', namespace: 'stub' }));
      b.onLoad({ filter: /.*/, namespace: 'stub' }, () => ({ contents: 'const l={debug(){},info(){},warn(){},error(){},trace(){}};export const getLogger=()=>l;export const LoggerNames={WebGl:"w",ProcessorWrapper:"p",BackgroundProcessor:"b"};export default l;', loader: 'js' }));
    },
  }],
});

// ---- the frames ----------------------------------------------------------------------------------------------
const PICK = [0, 2, 5, 10, 13, 17];
const FRAME = { w: 640, h: 360 };
const VARIANTS: [string, string][] = [['blur', 'blur'], ['blur-strong', 'blur-strong'], ['bg-blue', 'bg-blue'], ['bg-office', 'bg-office'], ['bg-space', 'bg-space']];
const b64 = (p: string): string => readFileSync(p).toString('base64');
const frames = PICK.map((i) => {
  const n = String(i).padStart(2, '0');
  return { n, frame: b64(join(SEG, `frame_${n}.png`)), cat: b64(join(SEG, `cat_${n}.png`)) };
});

const MIME: Record<string, string> = { '.mjs': 'text/javascript', '.html': 'text/html' };
const server = createServer((req, res) => {
  const u = (req.url ?? '/').split('?')[0];
  if (u === '/') { res.setHeader('content-type', 'text/html'); res.end('<!doctype html><meta charset="utf-8"><body></body>'); return; }
  const f = join(work, u.slice(1));
  if (!/^\/[\w.]+$/.test(u) || !existsSync(f)) { res.statusCode = 404; res.end(); return; }
  res.setHeader('content-type', MIME[u.slice(u.lastIndexOf('.'))] ?? 'application/octet-stream');
  res.end(readFileSync(f));
});
await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
const port = (server.address() as { port: number }).port;

// ---- headless Chromium (the same launch as pa-media's oracles) ------------------------------------------------
const pw = join(NATIVE, 'target/tools/playwright/node_modules/playwright-core/index.mjs');
if (!existsSync(pw)) throw new Error(`playwright-core is missing at ${pw}`);
const cache = join(process.env.HOME ?? '', '.cache/ms-playwright');
const exe = readdirSync(cache).filter((d) => d.startsWith('chromium_headless_shell') || d.startsWith('chromium-')).flatMap((d) => readdirSync(join(cache, d)).flatMap((s) => ['chrome-headless-shell', 'chrome'].map((e) => join(cache, d, s, e)))).find(existsSync);
if (!exe) throw new Error('no Chromium under ~/.cache/ms-playwright');
const { chromium } = await import(pathToFileURL(pw).href);
const browser = await chromium.launch({ headless: true, executablePath: process.env.PA_CHROMIUM ?? exe, args: ['--disable-gpu', '--use-gl=swiftshader', '--enable-unsafe-swiftshader', '--force-device-scale-factor=1', '--mute-audio'] });
try {
  const page = await browser.newPage();
  await page.addInitScript('window.__name = (f) => f;');
  await page.goto(`http://127.0.0.1:${port}/`);
  const result: { backgrounds: Record<string, string>; outputs: Record<string, string>; inputs: Record<string, string> } = await page.evaluate(
    async (args: { frames: { n: string; frame: string; cat: string }[]; variants: [string, string][]; size: { w: number; h: number } }) => {
      const mod: any = await import('/bundle.mjs');
      const dec = (s: string): Uint8Array => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
      const png = async (c: HTMLCanvasElement): Promise<string> => {
        const blob: Blob = await new Promise((r) => c.toBlob((b) => r(b!), 'image/png'));
        const u = new Uint8Array(await blob.arrayBuffer());
        let s = '';
        for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode(...u.subarray(i, i + 8192));
        return btoa(s);
      };
      const bitmap = async (b64: string): Promise<ImageBitmap> => createImageBitmap(new Blob([dec(b64)], { type: 'image/png' }));
      const out = { backgrounds: {} as Record<string, string>, outputs: {} as Record<string, string>, inputs: {} as Record<string, string> };

      // The presets' own paint functions, raw canvas (the pipeline JPEG-compresses these).
      const presets: any[] = mod.VIDEO_FILTERS;
      for (const p of presets.filter((p) => p.paint)) {
        const c = document.createElement('canvas');
        c.width = 1280; c.height = 720;
        p.paint(c.getContext('2d')!, 1280, 720);
        out.backgrounds[p.id] = await png(c);
      }
      // ... and as the pipeline feeds them to setBackgroundImage: through the JPEG data URL.
      const bgBitmap = async (id: string): Promise<ImageBitmap> => {
        const url = mod.backgroundUrl(presets.find((p) => p.id === id));
        const img = new Image();
        await new Promise((res, rej) => { img.onload = res; img.onerror = rej; img.src = url; });
        return createImageBitmap(img);
      };

      for (const f of args.frames) {
        const src = await bitmap(f.frame);
        const input = document.createElement('canvas');
        input.width = args.size.w; input.height = args.size.h;
        const ig = input.getContext('2d')!;
        ig.imageSmoothingQuality = 'high';
        ig.drawImage(src, 0, 0, args.size.w, args.size.h);
        out.inputs[f.n] = await png(input);
        // the category mask as an R8 texture of 0 / 255
        const cat = await bitmap(f.cat);
        const cc = document.createElement('canvas');
        cc.width = 256; cc.height = 256;
        const cg = cc.getContext('2d')!;
        cg.drawImage(cat, 0, 0);
        const rgba = cg.getImageData(0, 0, 256, 256).data;
        const r8 = new Uint8Array(256 * 256);
        for (let i = 0; i < r8.length; i++) r8[i] = rgba[i * 4];

        for (const [name, id] of args.variants) {
          const canvas = document.createElement('canvas');
          canvas.width = args.size.w; canvas.height = args.size.h;
          const api = mod.setupWebGL(canvas);
          if (!api) throw new Error('no WebGL2');
          const preset = presets.find((p) => p.id === id);
          if (preset.kind === 'blur') api.setBlurRadius(preset.blurRadius);
          else await api.setBackgroundImage(await bgBitmap(id));
          const gl = canvas.getContext('webgl2') as WebGL2RenderingContext;
          const tex = gl.createTexture()!;
          gl.activeTexture(gl.TEXTURE9);
          gl.bindTexture(gl.TEXTURE_2D, tex);
          gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
          gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, 256, 256, 0, gl.RED, gl.UNSIGNED_BYTE, r8);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
          api.updateMask(tex);
          const frame = new VideoFrame(input, { timestamp: 0 });
          api.renderFrame(frame);
          const dst = document.createElement('canvas');
          dst.width = args.size.w; dst.height = args.size.h;
          dst.getContext('2d')!.drawImage(canvas, 0, 0);
          out.outputs[`${name}_${f.n}`] = await png(dst);
          frame.close();
          api.cleanup();
        }
      }
      return out;
    },
    { frames, variants: VARIANTS, size: FRAME },
  );

  const dir = join(CRATE, 'tests/fixtures/composite');
  mkdirSync(dir, { recursive: true });
  for (const [k, v] of Object.entries(result.backgrounds)) writeFileSync(join(dir, `bg_${k}.png`), Buffer.from(v, 'base64'));
  for (const [k, v] of Object.entries(result.inputs)) writeFileSync(join(dir, `in_${k}.png`), Buffer.from(v, 'base64'));
  for (const [k, v] of Object.entries(result.outputs)) writeFileSync(join(dir, `out_${k}.png`), Buffer.from(v, 'base64'));
  writeFileSync(join(dir, 'index.json'), JSON.stringify({
    browser: browser.version(),
    source: '@livekit/track-processors 0.7.2 src/webgl (updateMask, applyBlur, composite shader), client/src/conference/videoFilters.ts',
    frames: PICK.map((i) => String(i).padStart(2, '0')),
    size: FRAME,
    variants: VARIANTS.map((v) => v[0]),
    maskSource: 'pa-media tests/fixtures/segment cat_NN.png (MediaPipe category mask, 0 = person)',
  }, null, 1));
  console.log(`composite oracle: ${Object.keys(result.outputs).length} outputs, ${Object.keys(result.backgrounds).length} backgrounds, ${browser.version()}`);
} finally {
  await browser.close();
  server.close();
}
