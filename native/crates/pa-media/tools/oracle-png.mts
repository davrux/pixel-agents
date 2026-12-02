/**
 * Chromium oracle for PNG colour handling and the 2D-canvas premultiply round trip
 * (render.md 8.4 item 1, acceptance item 4). Every PNG below is decoded by the browser exactly the
 * way the web client does (`createImageBitmap(blob)` then `drawImage` on a 2D canvas, then
 * `getImageData`), and the RGBA the page sees is recorded:
 *
 *   tests/fixtures/png_oracle.json
 *     cases[]     { name, png, canvas }            both base64; canvas is RGBA straight, w*h*4 bytes
 *     premulTable base64, 256x256, [alpha][gray] -> the canvas R value of gray c at alpha a
 *     browser     the Chromium version
 *
 * The bundled smoke.png and scuffle.png (the effect sheets with semi-transparent edges) are cases.
 */
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { chunk, iccProfile, png, u32 } from './lib-png.mts';
import { CRATE, NATIVE, launch } from './lib-browser.mts';
import zlib from 'node:zlib';

const be16 = (v: number): number[] => [v >> 8, v & 255];
const cases: Record<string, Buffer> = {};
const B = (a: number[]): Buffer => Buffer.from(a);

// semi-transparent rgba8, all alphas
{
  const w = 16, h = 16, raw = Buffer.alloc(w * h * 4);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const i = (y * w + x) * 4;
    raw[i] = x * 17; raw[i + 1] = 255 - x * 17; raw[i + 2] = (x * 37 + y * 11) & 255; raw[i + 3] = y * 17;
  }
  cases.rgba8_semi = png({ w, h, depth: 8, ctype: 6, raw, rowBytes: w * 4 });
  cases.rgba8_semi_adam7 = png({ w, h, depth: 8, ctype: 6, raw, rowBytes: w * 4, interlace: true, bpp: 4 });
}
{
  const w = 11, h = 9, raw = Buffer.alloc(w * h * 3);
  for (let i = 0; i < raw.length; i++) raw[i] = (i * 29) & 255;
  cases.rgb8_adam7 = png({ w, h, depth: 8, ctype: 2, raw, rowBytes: w * 3, interlace: true, bpp: 3 });
}
const vals = [0x0000, 0x00ff, 0x0100, 0x017f, 0x0180, 0x1234, 0x7fff, 0x8000, 0x80ff, 0xfeff, 0xff00, 0xffff];
cases.rgb16 = png({ w: 4, h: 2, depth: 16, ctype: 2, raw: B(Array.from({ length: 24 }, (_, i) => be16(vals[i % 12])).flat()), rowBytes: 24 });
cases.rgba16 = png({ w: 4, h: 2, depth: 16, ctype: 6, raw: B(Array.from({ length: 32 }, (_, i) => be16(vals[(i * 5 + 1) % 12])).flat()), rowBytes: 32 });
cases.gray16 = png({ w: 4, h: 1, depth: 16, ctype: 0, raw: B([0x0100, 0x80ff, 0xfeff, 0x1234].flatMap(be16)), rowBytes: 8 });
cases.graya16 = png({ w: 3, h: 1, depth: 16, ctype: 4, raw: B([0x0100, 0x8000, 0x80ff, 0xff00, 0xfeff, 0x00ff].flatMap(be16)), rowBytes: 12 });
cases.gray1 = png({ w: 8, h: 1, depth: 1, ctype: 0, raw: B([0b10110010]), rowBytes: 1 });
cases.gray2 = png({ w: 4, h: 1, depth: 2, ctype: 0, raw: B([0b00011011]), rowBytes: 1 });
cases.gray4 = png({ w: 4, h: 1, depth: 4, ctype: 0, raw: B([0x01, 0x8f]), rowBytes: 2 });
cases.gray8 = png({ w: 4, h: 1, depth: 8, ctype: 0, raw: B([0, 85, 170, 255]), rowBytes: 4 });
cases.graya8 = png({ w: 4, h: 1, depth: 8, ctype: 4, raw: B([0, 255, 85, 170, 170, 85, 255, 1]), rowBytes: 8 });
cases.gray1_trns = png({ w: 8, h: 1, depth: 1, ctype: 0, raw: B([0b10110010]), rowBytes: 1, trns: B([0, 1]) });
cases.gray8_trns = png({ w: 4, h: 1, depth: 8, ctype: 0, raw: B([0, 85, 170, 255]), rowBytes: 4, trns: B([0, 85]) });
cases.gray16_trns = png({ w: 4, h: 1, depth: 16, ctype: 0, raw: B([0x01, 0x00, 0x80, 0xff, 0xfe, 0xff, 0x12, 0x34]), rowBytes: 8, trns: B([0x80, 0xff]) });
cases.rgb8_trns = png({ w: 2, h: 1, depth: 8, ctype: 2, raw: B([1, 2, 3, 4, 5, 6]), rowBytes: 6, trns: B([0, 4, 0, 5, 0, 6]) });
cases.rgb16_trns = png({ w: 2, h: 1, depth: 16, ctype: 2, raw: B([1, 2, 3, 4, 5, 6, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66]), rowBytes: 12, trns: B([0x11, 0x22, 0x33, 0x44, 0x55, 0x66]) });
const plte = B([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);
cases.pal2_trns = png({ w: 4, h: 1, depth: 2, ctype: 3, raw: B([0b00011011]), rowBytes: 1, plte, trns: B([0, 128, 255]) });
cases.pal8 = png({ w: 4, h: 1, depth: 8, ctype: 3, raw: B([0, 1, 2, 3]), rowBytes: 4, plte });
cases.pal1 = png({ w: 8, h: 1, depth: 1, ctype: 3, raw: B([0b10110010]), rowBytes: 1, plte });

// colour chunks on an opaque rgb ramp (and a gray one)
const ramp = Buffer.alloc(32 * 3);
for (let x = 0; x < 32; x++) { ramp[x * 3] = x * 8; ramp[x * 3 + 1] = 255 - x * 8; ramp[x * 3 + 2] = (x * 61) & 255; }
const mk = (extra: Buffer[]): Buffer => png({ w: 32, h: 1, depth: 8, ctype: 2, raw: ramp, rowBytes: 96, extra });
const gray = Buffer.from(Array.from({ length: 64 }, (_, i) => i * 4 + (i & 3)));
const mkGray = (extra: Buffer[]): Buffer => png({ w: 64, h: 1, depth: 8, ctype: 0, raw: gray, rowBytes: 64, extra });
const gAMA = (v: number): Buffer => chunk('gAMA', u32(v));
const cHRM = (a: number[]): Buffer => chunk('cHRM', Buffer.concat(a.map(u32)));
const srgbChrm = [31270, 32900, 64000, 33000, 30000, 60000, 15000, 6000];
const p3Chrm = [31270, 32900, 68000, 32000, 26500, 69000, 15000, 6000];
const rec2020 = [31270, 32900, 70800, 29200, 17000, 79700, 13100, 4600];
cases.plain = mk([]);
for (const g of [10000, 22000, 31250, 40000, 43181, 43182, 45455, 47727, 47728, 50000, 71429, 100000, 220000]) cases[`gama_${g}`] = mk([gAMA(g)]);
cases.gama_gray_100000 = mkGray([gAMA(100000)]);
cases.gama_chrm_srgb = mk([gAMA(45455), cHRM(srgbChrm)]);
cases.gama_chrm_p3 = mk([gAMA(45455), cHRM(p3Chrm)]);
cases.gama1_chrm_p3 = mk([gAMA(100000), cHRM(p3Chrm)]);
cases.gama_chrm_rec2020 = mk([gAMA(45455), cHRM(rec2020)]);
cases.chrm_only_p3 = mk([cHRM(p3Chrm)]);
cases.srgb_gama100000 = mk([chunk('sRGB', B([0])), gAMA(100000)]);
cases.srgb_only = mk([chunk('sRGB', B([0]))]);
const iccChunk = (p: Buffer): Buffer => chunk('iCCP', Buffer.concat([Buffer.from('p\0\0', 'latin1'), zlib.deflateSync(p)]));
const P3 = [[0.5151, 0.2412, -0.0011], [0.292, 0.6922, 0.0419], [0.1571, 0.0666, 0.7841]];
const SRGB_D50 = [[0.4361, 0.2225, 0.0139], [0.3851, 0.7169, 0.0971], [0.1431, 0.0606, 0.7141]];
cases.icc_p3_g22 = mk([iccChunk(iccProfile(P3, 2.2, 'p3-2.2'))]);
cases.icc_srgbprim_g18 = mk([iccChunk(iccProfile(SRGB_D50, 1.8, 'srgb-1.8'))]);
cases.icc_srgbprim_g22 = mk([iccChunk(iccProfile(SRGB_D50, 2.2, 'srgb-2.2'))]);
cases.icc_p3_with_srgb_and_gama = mk([iccChunk(iccProfile(P3, 2.2)), chunk('sRGB', B([0])), gAMA(100000)]);
cases.icc_p3_semi_alpha = png({ w: 16, h: 1, depth: 8, ctype: 6, raw: Buffer.from(Array.from({ length: 16 }, (_, x) => [x * 16, 255 - x * 16, 100, 40 + x * 12]).flat()), rowBytes: 64, extra: [iccChunk(iccProfile(P3, 2.2))] });
for (const f of ['smoke', 'scuffle']) cases[`art_${f}`] = readFileSync(join(NATIVE, `fixtures/art/assets/effects/${f}.png`));

// the 65536 (gray, alpha) pairs
const table = Buffer.alloc(256 * 256 * 2);
for (let a = 0; a < 256; a++) for (let c = 0; c < 256; c++) { table[(a * 256 + c) * 2] = c; table[(a * 256 + c) * 2 + 1] = a; }
const allPairs = png({ w: 256, h: 256, depth: 8, ctype: 4, raw: table, rowBytes: 512 });

const { browser, version } = await launch();
const page = await browser.newPage();
await page.goto('about:blank');
const named = Object.fromEntries(Object.entries({ ...cases, __pairs: allPairs }).map(([k, v]) => [k, v.toString('base64')]));
const res: Record<string, { w: number; h: number; canvas: string } | { error: string }> = await page.evaluate(async (cs: Record<string, string>) => {
  const out: Record<string, any> = {};
  for (const [name, b64] of Object.entries(cs)) {
    try {
      const bin = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const bmp = await createImageBitmap(new Blob([bin], { type: 'image/png' }));
      const c = document.createElement('canvas');
      c.width = bmp.width; c.height = bmp.height;
      const g = c.getContext('2d', { willReadFrequently: true })!;
      g.drawImage(bmp, 0, 0);
      const px = g.getImageData(0, 0, c.width, c.height).data;
      let s = '';
      for (let i = 0; i < px.length; i += 8192) s += String.fromCharCode(...px.subarray(i, i + 8192));
      out[name] = { w: bmp.width, h: bmp.height, canvas: btoa(s) };
    } catch (e) { out[name] = { error: String(e) }; }
  }
  return out;
}, named);
await browser.close();

const pairs = res.__pairs as { canvas: string };
const rgba = Buffer.from(pairs.canvas, 'base64');
const premulTable = Buffer.alloc(65536);
for (let a = 0; a < 256; a++) for (let c = 0; c < 256; c++) {
  const i = (a * 256 + c) * 4;
  if (rgba[i] !== rgba[i + 1] || rgba[i] !== rgba[i + 2]) throw new Error('gray expected');
  premulTable[a * 256 + c] = rgba[i];
}
const out = Object.entries(cases).map(([name, p]) => {
  const r = res[name];
  if ('error' in r) throw new Error(`${name}: ${r.error}`);
  return { name, png: p.toString('base64'), w: r.w, h: r.h, canvas: r.canvas };
});
writeFileSync(join(CRATE, 'tests/fixtures/png_oracle.json'), JSON.stringify({ browser: version, note: 'canvas = createImageBitmap + drawImage + getImageData (premultiplied 8-bit round trip included)', premulTable: premulTable.toString('base64'), cases: out }));
console.log(`png oracle: ${out.length} cases from ${version}`);
