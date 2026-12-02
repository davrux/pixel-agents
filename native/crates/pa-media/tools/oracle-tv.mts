/**
 * The REAL television packer, run in headless Chromium (acceptance item 2). `client/src/media/
 * tvPicture.ts` is bundled unchanged with esbuild (from the client's own node_modules) and
 * `packTvPicture(file)` is called on each input. Recorded per input:
 *
 *   tests/fixtures/tv_pack.json   cases[]  { name, input: {gif: <name in gif.json>} | {b64}, mime,
 *                                            exact, frameW, frameH, delays, header, png }
 *                                          or { name, input, mime, error }
 *
 * `png` is the sheet Chromium produced (8-bit RGBA). `exact` says every frame was drawn 1:1 with
 * no semi-transparent pixel, i.e. nothing in the browser's resampler or canvas premultiply is
 * involved, so the decoded sheet must equal the native one byte for byte; the other cases are
 * compared with a tolerance by the Rust test. The header is `JSON.stringify({ticket:"T",...})`
 * in the key order of `ui/tvDialog.ts`.
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { CRATE, NATIVE, REPO, launch } from './lib-browser.mts';
import { chunk, png, u32 } from './lib-png.mts';

const tmp = join(NATIVE, 'target/tmp-pa-media');
mkdirSync(tmp, { recursive: true });
writeFileSync(join(tmp, 'entry.ts'), `export { packTvPicture } from '${join(REPO, 'client/src/media/tvPicture.ts')}';\n`);
execFileSync(join(REPO, 'client/node_modules/.bin/esbuild'), [join(tmp, 'entry.ts'), '--bundle', '--format=iife', '--global-name=TVP', '--platform=browser', `--outfile=${join(tmp, 'tvp.js')}`], { stdio: 'inherit', cwd: join(REPO, 'client') });
const bundle = readFileSync(join(tmp, 'tvp.js'), 'utf8');

const gifFixtures = JSON.parse(readFileSync(join(CRATE, 'tests/fixtures/gif.json'), 'utf8')).cases as { name: string; b64: string }[];
const gifByName = (n: string): Buffer => Buffer.from(gifFixtures.find((c) => c.name === n)!.b64, 'base64');

type Input = { name: string; input: { gif: string } | { b64: string }; bytes: Buffer; mime: string };
const inputs: Input[] = [];
const addGif = (n: string): void => void inputs.push({ name: `gif/${n}`, input: { gif: n }, bytes: gifByName(n), mime: 'image/gif' });
for (const n of [
  'basic_global_8x8', 'no_gce_delay_zero', 'interlaced_7x13', 'interlaced_33x17', 'interlaced_with_offset_and_clip',
  'disposal_0_sequence', 'disposal_1_sequence', 'disposal_2_sequence', 'disposal_3_sequence', 'disposal_3_first_frame_nothing_to_restore', 'disposal_2_rect_off_screen',
  'transparent_index_middle', 'transparent_index_outside_palette', 'local_palettes_of_each_size', 'lzw_256_colours_clears_and_12bit', 'lzw_long_runs_kwkwk',
  'animation_20_frames', 'animation_60_frames_then_digest_not_needed', 'animation_200_frames', 'frames_5000_ok', 'delay_max_655350', 'gce_applies_to_next_image_only',
  'edge_4096x1', 'edge_1x4096', 'edge_4096x4096_single_colour', 'edge_4096x4096_interlaced_stripes', 'missing_trailer', 'extension_netscape', 'lzw_stream_short',
  'zero_area_image', 'image_larger_than_screen',
]) addGif(n);
for (const n of ['truncated_inside_image_data_block', 'not_a_gif_wrong_version', 'header_only_no_frames', 'unknown_block_after_a_frame', 'lzw_size_0', 'frames_5001_error', 'work_limit_exceeded', 'width_4097', 'truncated_at_30'])
  inputs.push({ name: `gif-error/${n}`, input: { gif: n }, bytes: gifByName(n), mime: 'image/gif' });

// stills: PNG files of the repo, plus synthetic ones
const art = (rel: string): Buffer => readFileSync(join(NATIVE, 'fixtures/art', rel));
const b = (name: string, bytes: Buffer, mime: string): void => void inputs.push({ name, input: { b64: bytes.toString('base64') }, bytes, mime });
b('png/smoke_120x24_semi_alpha', art('assets/effects/smoke.png'), 'image/png');
b('png/scuffle_128x32', art('assets/effects/scuffle.png'), 'image/png');
b('png/char_0_112x128_scaled', art('assets/characters/char_0.png'), 'image/png');
b('png/dog_1_128x64', art('assets/pets/dog_1.png'), 'image/png');
b('png/car_blue', art('assets/vehicles/car-blue.png'), 'image/png');
b('png/uponu_office_1400x813_scaled', art('scenes/uponu-office.png'), 'image/png');
b('png/mime_octet_stream', art('assets/effects/beam.png'), 'application/octet-stream');
b('png/mime_empty', art('assets/pets/cat_0.png'), '');
{
  const grad = (w: number, h: number, alpha: (x: number, y: number) => number): Buffer => {
    const raw = Buffer.alloc(w * h * 4);
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
      const i = (y * w + x) * 4;
      raw[i] = Math.round((x / (w - 1 || 1)) * 255); raw[i + 1] = Math.round((y / (h - 1 || 1)) * 255); raw[i + 2] = ((x >> 3) + (y >> 3)) & 1 ? 200 : 40; raw[i + 3] = alpha(x, y);
    }
    return png({ w, h, depth: 8, ctype: 6, raw, rowBytes: w * 4 });
  };
  b('png/opaque_100x80_exact', grad(100, 80, () => 255), 'image/png');
  b('png/opaque_128x96_exact', grad(128, 96, () => 255), 'image/png');
  b('png/transparent_cutout_64x64_exact', grad(64, 64, (x, y) => ((x - 32) ** 2 + (y - 32) ** 2 < 600 ? 255 : 0)), 'image/png');
  b('png/opaque_300x200_scaled', grad(300, 200, () => 255), 'image/png');
  b('png/opaque_129x97_scaled', grad(129, 97, () => 255), 'image/png');
  b('png/opaque_1000x10_scaled', grad(1000, 10, () => 255), 'image/png');
  b('png/opaque_10x1000_scaled', grad(10, 1000, () => 255), 'image/png');
  b('png/opaque_1x1', grad(1, 1, () => 255), 'image/png');
  b('png/semi_alpha_200x150_scaled', grad(200, 150, (x) => Math.min(255, x + 20)), 'image/png');
  const gray = Buffer.alloc(40 * 30);
  for (let i = 0; i < gray.length; i++) gray[i] = (i * 7) & 255;
  b('png/gray8_40x30_exact', png({ w: 40, h: 30, depth: 8, ctype: 0, raw: gray, rowBytes: 40 }), 'image/png');
  const pl = Buffer.from([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);
  b('png/palette_trns_exact', png({ w: 4, h: 4, depth: 8, ctype: 3, raw: Buffer.from([0, 1, 2, 3, 3, 2, 1, 0, 0, 0, 3, 3, 1, 1, 2, 2]), rowBytes: 4, plte: pl, trns: Buffer.from([0, 255, 255, 255]) }), 'image/png');
  b('png/gama_100000_exact', png({ w: 16, h: 1, depth: 8, ctype: 2, raw: Buffer.from(Array.from({ length: 48 }, (_, i) => (i * 5) & 255)), rowBytes: 48, extra: [chunk('gAMA', u32(100000))] }), 'image/png');
}
// BMP, 24-bit bottom-up
{
  const w = 20, h = 12, rowSize = Math.ceil((w * 3) / 4) * 4;
  const px = Buffer.alloc(rowSize * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const o = (h - 1 - y) * rowSize + x * 3; px[o] = x * 12; px[o + 1] = y * 20; px[o + 2] = 128; }
  const hd = Buffer.alloc(54);
  hd.write('BM', 0, 'latin1'); hd.writeUInt32LE(54 + px.length, 2); hd.writeUInt32LE(54, 10); hd.writeUInt32LE(40, 14);
  hd.writeInt32LE(w, 18); hd.writeInt32LE(h, 22); hd.writeUInt16LE(1, 26); hd.writeUInt16LE(24, 28); hd.writeUInt32LE(px.length, 34);
  b('bmp/24bit_20x12_exact', Buffer.concat([hd, px]), 'image/bmp');
}
// not pictures
b('invalid/random_bytes', Buffer.from(Array.from({ length: 300 }, (_, i) => (i * 131 + 17) & 255)), 'image/png');
b('invalid/empty', Buffer.alloc(0), '');
b('invalid/truncated_png', art('assets/effects/smoke.png').subarray(0, 100), 'image/png');
b('invalid/text', Buffer.from('hello, television'), 'text/plain');

const { browser, version } = await launch();
const page = await browser.newPage();
await page.goto('about:blank');
await page.addScriptTag({ content: 'window.__name = (f) => f;' }); // tsx keepNames helper used inside evaluate()
await page.addScriptTag({ content: bundle });

// JPEG, WebP and the EXIF variants are made by the browser itself
const made: Record<string, string> = await page.evaluate(async () => {
  const c = document.createElement('canvas');
  c.width = 200; c.height = 120;
  const g = c.getContext('2d')!;
  const grd = g.createLinearGradient(0, 0, 200, 120);
  grd.addColorStop(0, '#e03030'); grd.addColorStop(0.5, '#30c040'); grd.addColorStop(1, '#3040e0');
  g.fillStyle = grd; g.fillRect(0, 0, 200, 120);
  g.fillStyle = '#fff'; g.fillRect(20, 20, 60, 30); g.fillStyle = '#000'; g.fillRect(120, 70, 50, 40);
  g.fillStyle = '#ff0'; g.beginPath(); g.arc(150, 40, 25, 0, 7); g.fill();
  const blob = (type: string, q: number): Promise<Blob> => new Promise((r) => c.toBlob((b) => r(b!), type, q));
  const toB64 = async (bl: Blob): Promise<string> => { const u = new Uint8Array(await bl.arrayBuffer()); let s = ''; for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode(...u.subarray(i, i + 8192)); return btoa(s); };
  return { jpeg: await toB64(await blob('image/jpeg', 0.95)), webp: await toB64(await blob('image/webp', 1)) };
});
const jpeg = Buffer.from(made.jpeg, 'base64');
function withOrientation(j: Buffer, o: number): Buffer {
  const tiff = Buffer.concat([Buffer.from('MM\0*\0\0\0\b', 'latin1'), Buffer.from([0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, 0, o, 0, 0, 0, 0, 0, 0])]);
  const payload = Buffer.concat([Buffer.from('Exif\0\0', 'latin1'), tiff]);
  const seg = Buffer.concat([Buffer.from([0xff, 0xe1, (payload.length + 2) >> 8, (payload.length + 2) & 255]), payload]);
  // after SOI, drop an existing APP1 if any (none from toBlob)
  return Buffer.concat([j.subarray(0, 2), seg, j.subarray(2)]);
}
b('jpeg/200x120_no_exif', jpeg, 'image/jpeg');
for (const o of [1, 2, 3, 4, 5, 6, 7, 8]) b(`jpeg/200x120_exif_orientation_${o}`, withOrientation(jpeg, o), 'image/jpeg');
b('webp/200x120_lossy', Buffer.from(made.webp, 'base64'), 'image/webp');

const out: Record<string, unknown>[] = [];
for (const inp of inputs) {
  const r = await page.evaluate(async ({ b64, mime }: { b64: string; mime: string }) => {
    const bin = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    try {
      const p = await (globalThis as any).TVP.packTvPicture(new File([bin], 'x', { type: mime }));
      const u = new Uint8Array(await p.png.arrayBuffer());
      let s = '';
      for (let i = 0; i < u.length; i += 8192) s += String.fromCharCode(...u.subarray(i, i + 8192));
      return { frameW: p.frameW, frameH: p.frameH, delays: p.delays, png: btoa(s), header: JSON.stringify({ ticket: 'T', frameW: p.frameW, frameH: p.frameH, delays: p.delays }) };
    } catch (e) { return { error: (e as Error).message }; }
  }, { b64: inp.bytes.toString('base64'), mime: inp.mime });
  const rec: Record<string, unknown> = { name: inp.name, input: inp.input, mime: inp.mime, ...r };
  out.push(rec);
}
// the size gate: one byte over 50 MiB, never read
{
  const r = await page.evaluate(async () => {
    try { await (globalThis as any).TVP.packTvPicture(new File([new Uint8Array(50 * 1024 * 1024 + 1)], 'x', { type: 'image/gif' })); return { error: 'none' }; } catch (e) { return { error: (e as Error).message }; }
  });
  out.push({ name: 'limit/over_50MiB', input: { zeros: 50 * 1024 * 1024 + 1 }, mime: 'image/gif', ...r });
}
await browser.close();

// exactness: 1:1 frames and no semi-transparent pixel (decided by the Rust test from the sheet itself)
writeFileSync(join(CRATE, 'tests/fixtures/tv_pack.json'), JSON.stringify({ browser: version, cases: out }));
const errs = out.filter((c) => 'error' in c).length;
console.log(`tv pack oracle: ${out.length} cases (${errs} errors) from ${version}`);
