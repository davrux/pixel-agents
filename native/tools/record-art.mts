/**
 * Reference art for the render oracle (native/docs/spec/render.md section 7 and 8):
 *
 *   fixtures/art/served/<route>.png     every art file as the server serves it (/art/*, the tileset sheets, the atlas)
 *   fixtures/art/assets/<dir>/<file>    the bundled source images the render spec names (effects, vehicles,
 *                                       characters, pets) copied byte for byte
 *   fixtures/art/manifest.json          sha256, size, IHDR (colour type, bit depth, interlace) and the ANCILLARY CHUNKS
 *                                       of each (gAMA / iCCP / sRGB / pHYs ...): render.md 7 requires that list, because
 *                                       createImageBitmap applies a PNG's colour chunks and a native decoder must not
 *   fixtures/art/scenes/*.png           what the existing web client draws (headless Chromium, real client build,
 *                                       isolated server, CSS pixels, deviceScaleFactor 1), DOM chrome hidden
 *   fixtures/art/scenes.json            how each scene was produced and how stable it is (two captures diffed)
 *
 * Scenes need Chromium and playwright-core 1.63.0 (native/tools/browser, installed under native/target/tools).
 * If either is missing the scenes are SKIPPED LOUDLY and the manifest says so; nothing is faked.
 */
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { ADMIN_TOKEN, FIXTURES, NATIVE, ORIGIN, REPO, importFromServer, importShared, log, sha256, writeBytes, writeJson } from './lib/env.mts';
import { bearer, getBytes } from './lib/inputs.mts';

const OUT = join(FIXTURES, 'art');
const { PNG } = await importFromServer<any>('pngjs');
const effects = await importShared('office/effects.ts');
const kartArt = await importShared('office/race/kartArt.ts');
const token = await bearer();

type Entry = { file: string; route?: string; source?: string; sha256: string; bytes: number; width: number; height: number; bitDepth: number; colorType: number; interlace: number; ancillaryChunks: string[]; allChunks: string[]; servedEqualsDisk?: boolean };

function pngInfo(b: Uint8Array): Omit<Entry, 'file' | 'sha256' | 'bytes'> {
  const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
  const sig = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  if (!sig.every((v, i) => b[i] === v)) throw new Error('not a PNG');
  const chunks: string[] = [];
  let o = 8;
  while (o + 8 <= b.length) {
    const len = dv.getUint32(o);
    chunks.push(Buffer.from(b.subarray(o + 4, o + 8)).toString('latin1'));
    o += 12 + len;
  }
  // chunk names whose first letter is lower case are ancillary (PNG spec 5.4)
  const ancillary = chunks.filter((c) => c[0] >= 'a' && c[0] <= 'z');
  return { width: dv.getUint32(16), height: dv.getUint32(20), bitDepth: b[24], colorType: b[25], interlace: b[28], ancillaryChunks: ancillary, allChunks: chunks };
}

const manifest: Entry[] = [];
async function served(route: string, rel: string, diskPath?: string): Promise<void> {
  const bytes = await getBytes(route, token);
  const file = join('served', rel);
  writeBytes(join(OUT, file), bytes);
  const e: Entry = { file, route, sha256: sha256(bytes), bytes: bytes.length, ...pngInfo(bytes) };
  if (diskPath && existsSync(diskPath)) {
    e.source = diskPath.replace(`${REPO}/`, '');
    e.servedEqualsDisk = sha256(readFileSync(diskPath)) === e.sha256;
  }
  manifest.push(e);
}

/* ---- /art/* ---- */
for (let i = 0; i <= 6; i++) await served(`/art/character/char_${i}`, `art/character/char_${i}.png`, join(REPO, 'assets/characters', `char_${i}.png`));
for (const k of ['dog', 'cat', 'bird']) for (const i of [0, 1]) await served(`/art/pet/${k}_${i}`, `art/pet/${k}_${i}.png`, join(REPO, 'assets/pets', `${k}_${i}.png`));
for (const e of effects.EFFECT_SHEETS) await served(`/art/effect/${e.id}`, `art/effect/${e.id}.png`, join(REPO, 'assets/effects', `${basename(e.file ?? `${e.id}.png`)}`));
for (const v of kartArt.VEHICLE_ART) await served(`/art/vehicle/${v.id}`, `art/vehicle/${v.id}.png`, join(REPO, 'assets/vehicles', `${v.id}.png`));

/* ---- tileset sheets and the furniture atlas, by the paths sets.json names ---- */
{
  const sets = await (await fetch(`${ORIGIN}/assets/tiled/sets.json`, { headers: { authorization: `Bearer ${token}` } })).json();
  for (const s of sets.sheets ?? []) {
    const img = s.img || `png/baked/${s.name}.png`;
    await served(`/assets/tiled/${img}`, `tiled/${img}`, join(REPO, 'assets/tiled', img));
  }
  const man = await (await fetch(`${ORIGIN}/assets/tiled/${sets.atlas}`, { headers: { authorization: `Bearer ${token}` } })).json();
  writeJson(join(OUT, 'served/tiled', sets.atlas), man, false);
  await served(`/assets/tiled/${man.image}`, `tiled/${man.image}`, join(REPO, 'assets/tiled', man.image));
}

/* ---- the bundled source images named by render.md section 7 (byte copies) ---- */
const copied: Array<{ file: string; sha256: string; bytes: number }> = [];
for (const dir of ['effects', 'vehicles', 'characters', 'pets']) {
  for (const f of readdirSync(join(REPO, 'assets', dir)).filter((x) => x.endsWith('.png')).sort()) {
    mkdirSync(join(OUT, 'assets', dir), { recursive: true });
    copyFileSync(join(REPO, 'assets', dir, f), join(OUT, 'assets', dir, f));
    const b = readFileSync(join(REPO, 'assets', dir, f));
    copied.push({ file: `assets/${dir}/${f}`, sha256: sha256(b), bytes: b.length });
    manifest.push({ file: `assets/${dir}/${f}`, source: `assets/${dir}/${f}`, sha256: sha256(b), bytes: b.length, ...pngInfo(b) });
  }
}
const withColourChunks = manifest.filter((m) => m.ancillaryChunks.some((c) => ['gAMA', 'iCCP', 'sRGB', 'cHRM'].includes(c))).map((m) => ({ file: m.file, chunks: m.ancillaryChunks }));
const nonRgba8 = manifest.filter((m) => !(m.bitDepth === 8 && m.colorType === 6)).map((m) => ({ file: m.file, bitDepth: m.bitDepth, colorType: m.colorType }));
writeJson(join(OUT, 'manifest.json'), {
  meta: {
    note: 'colorType 6 = RGBA, 2 = RGB, 3 = palette. `servedEqualsDisk` false means the server re-encoded the file (its bytes, not the repo file, are what a client receives).',
    withColourChunks, nonRgba8,
    count: manifest.length,
  },
  files: manifest,
});
log(`art: ${manifest.length} images; colour-chunk carriers: ${withColourChunks.length}; not RGBA8: ${nonRgba8.length}`);

/* ==================================================================== scenes (headless Chromium, the real web client) */
const scenesMeta: Record<string, unknown>[] = [];
const PW = join(NATIVE, 'target/tools/playwright/node_modules/playwright-core/index.mjs');
const chromeCandidates = [
  process.env.PA_CHROMIUM,
  ...['chromium_headless_shell', 'chromium'].flatMap((d) => {
    const root = join(homedir(), '.cache/ms-playwright');
    return existsSync(root) ? readdirSync(root).filter((x) => x.startsWith(d)).sort().reverse().flatMap((x) => [
      join(root, x, 'chrome-headless-shell-linux64/chrome-headless-shell'), join(root, x, 'chrome-linux64/chrome'), join(root, x, 'chrome-linux/chrome'),
    ]) : [];
  }),
].filter((x): x is string => !!x && existsSync(x));

let skipped: string | null = null;
if (!existsSync(PW)) skipped = `playwright-core is not installed at ${PW} (run native/tools/fixtures.sh once with network access: it installs the pinned version)`;
else if (chromeCandidates.length === 0) skipped = 'no Chromium found under ~/.cache/ms-playwright (set PA_CHROMIUM or run `playwright-core install chromium-headless-shell`)';

if (skipped) {
  console.error(`[fixtures] !!! SCENES SKIPPED: ${skipped}`);
  writeJson(join(OUT, 'scenes.json'), { skipped, scenes: [] });
} else {
  const { chromium } = await import(pathToFileURL(PW).href);
  const browser = await chromium.launch({ headless: true, executablePath: chromeCandidates[0], args: ['--disable-gpu', '--use-gl=swiftshader', '--enable-unsafe-swiftshader', '--force-device-scale-factor=1', '--hide-scrollbars', '--mute-audio'] });
  const ctx = await browser.newContext({ viewport: { width: 1400, height: 813 }, deviceScaleFactor: 1 });
  await ctx.request.post(`${ORIGIN}/login`, { form: { username: 'fixtureuser', password: 'fixtureuser-pw12345' }, maxRedirects: 0 });
  const version = await browser.version();
  const decode = (b: Buffer) => PNG.sync.read(b);
  const diffCount = (a: Buffer, b: Buffer): { differing: number; total: number } => {
    const x = decode(a), y = decode(b);
    let n = 0;
    for (let i = 0; i < x.data.length; i += 4) if (x.data[i] !== y.data[i] || x.data[i + 1] !== y.data[i + 1] || x.data[i + 2] !== y.data[i + 2] || x.data[i + 3] !== y.data[i + 3]) n++;
    return { differing: n, total: x.width * x.height };
  };
  // Hide everything except the canvas (and the elements that contain it): the world, not the chrome.
  const HIDE = `*:not(canvas):not(:has(canvas)):not(html):not(body):not(head):not(head *){visibility:hidden !important}`;
  for (const scene of [
    { name: 'monza-grid', zone: 'monza', note: 'race zone, no agents or pets in it: the player on the grid, static ground, a kart, text labels' },
    { name: 'raceway-grid', zone: 'raceway', note: 'second race zone' },
    { name: 'uponu-office', zone: 'uponu', note: 'the office with MOCK=8 agents moving: NOT pixel-stable, use for look and for statics only' },
  ]) {
    const page = await ctx.newPage();
    const errors: string[] = [];
    page.on('pageerror', (e: Error) => errors.push(e.message));
    await page.goto(`${ORIGIN}/?zone=${scene.zone}`);
    await page.waitForTimeout(10_000); // loading phase, arrival warp (0.7 s) and the first animation frames
    await page.addStyleTag({ content: HIDE });
    await page.waitForTimeout(400);
    const a = await page.screenshot({ type: 'png' });
    await page.waitForTimeout(1500);
    const b = await page.screenshot({ type: 'png' });
    const file = join('scenes', `${scene.name}.png`);
    writeBytes(join(OUT, file), a);
    writeBytes(join(OUT, 'scenes', `${scene.name}.b.png`), b);
    const d = diffCount(Buffer.from(a), Buffer.from(b));
    scenesMeta.push({ ...scene, file, secondCapture: `scenes/${scene.name}.b.png`, sha256: sha256(a), viewport: { width: 1400, height: 813, deviceScaleFactor: 1 }, zoom: 'client default (1.5; not set by the harness)', stability: { ...d, note: 'pixels differing between two captures 1.5 s apart of the same state; animations and moving entities show up here' }, pageErrors: errors });
    await page.close();
    log(`scene ${scene.name}: ${d.differing} of ${d.total} px differ between two captures`);
  }
  writeJson(join(OUT, 'scenes.json'), { browser: version, playwrightCore: '1.63.0', executable: basename(chromeCandidates[0]), clock: 'NOT pinned (the client has no clock hook)', zoom: 'default only (1.5); zoom 1 and 2 are not reachable exactly through the wheel (x1.1 / x0.9 steps)', scenes: scenesMeta });
  await browser.close();
}
void createHash; void statSync; void ADMIN_TOKEN;
log('art done');
process.exit(0);
