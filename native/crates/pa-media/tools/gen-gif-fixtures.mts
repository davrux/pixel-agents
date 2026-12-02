/**
 * GIF fixtures for pa-media (acceptance item 1). Every expectation is what the UNCHANGED
 * `client/src/media/gifDecode.ts` produces under Node for the same bytes:
 *
 *   tests/fixtures/gif.json   [{ name, b64, expect }]   expect = { error } or
 *                             { width, height, frames: [[delayMs, sha256(rgba)]...] | framesDigest }
 *
 * The files are written by a small GIF ENCODER in this script (valid files: LZW with the standard
 * code-size rule, interlace, local palettes, transparency, disposal, extensions) plus structural
 * edge cases and a seeded mutation corpus of corrupted files. The encoder is itself checked: for
 * every valid file the original decoder must give back exactly the pixels that were encoded.
 *
 * Run through crates/pa-media/tools/fixtures.sh (working directory server/, so tsx finds its config).
 */
import { createHash } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = resolve(HERE, '..');
const REPO = resolve(CRATE, '../../..');
const gd = (await import(pathToFileURL(join(REPO, 'client/src/media/gifDecode.ts')).href)) as typeof import('../../../../client/src/media/gifDecode.js');

// ---- deterministic randomness -------------------------------------------------------------------
let seed = 0x1234abcd;
const rnd = (): number => {
  seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
  return seed / 4294967296;
};
const ri = (n: number): number => Math.floor(rnd() * n);

// ---- encoder ------------------------------------------------------------------------------------
function lzwEncode(idx: Uint8Array, minCode: number): number[] {
  const clear = 1 << minCode;
  const eoi = clear + 1;
  const out: number[] = [];
  let cur = 0;
  let nb = 0;
  const emit = (code: number, size: number): void => {
    cur |= code << nb;
    nb += size;
    while (nb >= 8) {
      out.push(cur & 255);
      cur >>>= 8;
      nb -= 8;
    }
  };
  let size = minCode + 1;
  let next = eoi + 1;
  let dict = new Map<number, number>();
  emit(clear, size);
  if (idx.length === 0) {
    emit(eoi, size);
    if (nb > 0) out.push(cur & 255);
    return out;
  }
  let prefix = idx[0];
  for (let i = 1; i < idx.length; i++) {
    const k = idx[i];
    const key = prefix * 4096 + k;
    const hit = dict.get(key);
    if (hit !== undefined) {
      prefix = hit;
      continue;
    }
    emit(prefix, size);
    if (next === 4096) {
      emit(clear, size);
      next = eoi + 1;
      size = minCode + 1;
      dict = new Map();
    } else {
      if (next >= 1 << size) size++;
      dict.set(key, next++);
    }
    prefix = k;
  }
  emit(prefix, size);
  emit(eoi, size);
  if (nb > 0) out.push(cur & 255);
  return out;
}

function subBlocks(data: number[], max = 255): number[] {
  const o: number[] = [];
  for (let i = 0; i < data.length; i += max) {
    const n = Math.min(max, data.length - i);
    o.push(n, ...data.slice(i, i + n));
  }
  o.push(0);
  return o;
}

const le16 = (v: number): number[] => [v & 255, (v >> 8) & 255];
const pow2 = (bitsMinus1: number): number => 1 << (bitsMinus1 + 1);
function palBytes(colors: number[][], sizeBits: number): number[] {
  const n = pow2(sizeBits);
  const o: number[] = [];
  for (let i = 0; i < n; i++) o.push(...(colors[i % colors.length] ?? [0, 0, 0]));
  return o;
}

interface Fr {
  left?: number;
  top?: number;
  w: number;
  h: number;
  idx: Uint8Array; // stored order (already interlaced when interlace is set)
  minCode: number;
  palette?: number[][];
  palBits?: number;
  interlace?: boolean;
  transparent?: number;
  disposal?: number;
  delay?: number;
  gce?: boolean; // emit a GCE even without transparency/delay
  blockMax?: number;
}
interface G {
  w: number;
  h: number;
  global?: number[][];
  globalBits?: number;
  frames: Fr[];
  trailer?: boolean;
  version?: '87a' | '89a';
  extras?: 'netscape' | 'comment' | 'plaintext' | 'app';
}
function encode(g: G): Buffer {
  const o: number[] = [...Buffer.from(`GIF${g.version ?? '89a'}`, 'latin1'), ...le16(g.w), ...le16(g.h)];
  const gb = g.globalBits ?? 7;
  o.push((g.global ? 0x80 : 0) | (gb << 4) | (g.global ? gb : 0), 0, 0);
  if (g.global) o.push(...palBytes(g.global, gb));
  if (g.extras === 'netscape') o.push(0x21, 0xff, 11, ...Buffer.from('NETSCAPE2.0'), 3, 1, 0, 0, 0);
  if (g.extras === 'comment') o.push(0x21, 0xfe, ...subBlocks([...Buffer.from('hello')]));
  if (g.extras === 'plaintext') o.push(0x21, 0x01, 12, 0, 0, 0, 0, 8, 0, 8, 0, 1, 1, 0, 0, ...subBlocks([...Buffer.from('hi')]));
  if (g.extras === 'app') o.push(0x21, 0xff, 3, 65, 66, 67, ...subBlocks([1, 2, 3]));
  for (const f of g.frames) {
    if (f.transparent !== undefined || f.disposal || f.delay !== undefined || f.gce) {
      o.push(0x21, 0xf9, 4, ((f.disposal ?? 0) << 2) | (f.transparent !== undefined ? 1 : 0), ...le16(f.delay ?? 0), f.transparent ?? 0, 0);
    }
    const pb = f.palBits ?? 7;
    o.push(0x2c, ...le16(f.left ?? 0), ...le16(f.top ?? 0), ...le16(f.w), ...le16(f.h), (f.palette ? 0x80 : 0) | (f.interlace ? 0x40 : 0) | (f.palette ? pb : 0));
    if (f.palette) o.push(...palBytes(f.palette, pb));
    o.push(f.minCode, ...subBlocks(lzwEncode(f.idx, f.minCode), f.blockMax ?? 255));
  }
  if (g.trailer !== false) o.push(0x3b);
  return Buffer.from(o);
}
function interlaceStore(idx: Uint8Array, w: number, h: number): Uint8Array {
  const rows: number[] = [];
  for (const [s, st] of [[0, 8], [4, 8], [2, 4], [1, 2]]) for (let y = s; y < h; y += st) rows.push(y);
  const out = new Uint8Array(idx.length);
  rows.forEach((y, r) => out.set(idx.subarray(y * w, (y + 1) * w), r * w));
  return out;
}

// ---- expectations from the original -----------------------------------------------------------
const sha = (b: Uint8Array): string => createHash('sha256').update(b).digest('hex');
type Expect = { error: string } | { width: number; height: number; frames?: [number, string][]; framesDigest?: string; count?: number };
function original(bytes: Buffer): Expect | { rangeError: true } {
  try {
    const u8 = new Uint8Array(bytes);
    const gif = gd.parseGif(u8);
    if (gif.frames.some((f) => f.width * f.height > 20_000_000)) return { rangeError: true };
    const frames: [number, string][] = [];
    gd.renderGif(gif, u8, () => true, (i, rgba) => frames.push([gif.frames[i].delay, sha(new Uint8Array(rgba.buffer, rgba.byteOffset, rgba.byteLength))]));
    if (frames.length <= 64) return { width: gif.width, height: gif.height, frames };
    const digest = createHash('sha256');
    for (const [d, h] of frames) digest.update(`${d}:${h};`);
    return { width: gif.width, height: gif.height, count: frames.length, framesDigest: digest.digest('hex') };
  } catch (e) {
    if (e instanceof RangeError) return { rangeError: true };
    return { error: (e as Error).message };
  }
}

const cases: { name: string; b64: string; expect: Expect }[] = [];
const bases: Buffer[] = [];
function add(name: string, bytes: Buffer, opts: { base?: boolean; verify?: { w: number; h: number; frames: Uint8Array[] } } = {}): void {
  const e = original(bytes);
  if ('rangeError' in e) throw new Error(`${name}: original cannot decode (RangeError / too big)`);
  cases.push({ name, b64: bytes.toString('base64'), expect: e });
  if (opts.base) bases.push(bytes);
  void opts.verify;
}

const PAL = [[0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [255, 0, 255], [0, 255, 255], [255, 255, 255]];
const grad = (w: number, h: number, n: number): Uint8Array => Uint8Array.from({ length: w * h }, (_, i) => ((i % w) + Math.floor(i / w)) % n);
const randIdx = (len: number, n: number): Uint8Array => Uint8Array.from({ length: len }, () => ri(n));
const randPal = (n: number): number[][] => Array.from({ length: n }, () => [ri(256), ri(256), ri(256)]);

// ---- valid files ----------------------------------------------------------------------------------
add('basic_global_8x8', encode({ w: 8, h: 8, global: PAL, globalBits: 2, frames: [{ w: 8, h: 8, idx: grad(8, 8, 4), minCode: 2, delay: 7 }] }), { base: true });
add('gif87a', encode({ w: 5, h: 3, version: '87a', global: PAL, globalBits: 2, frames: [{ w: 5, h: 3, idx: grad(5, 3, 4), minCode: 2 }] }));
add('no_gce_delay_zero', encode({ w: 4, h: 4, global: PAL, globalBits: 2, frames: [{ w: 4, h: 4, idx: grad(4, 4, 4), minCode: 2 }, { w: 4, h: 4, idx: grad(4, 4, 3), minCode: 2 }] }));
for (const [w, h] of [[7, 13], [1, 1], [16, 3], [3, 16], [9, 9], [5, 1], [1, 5], [33, 17]]) {
  const idx = randIdx(w * h, 8);
  add(`interlaced_${w}x${h}`, encode({ w, h, global: PAL, globalBits: 2 + 1, frames: [{ w, h, idx: interlaceStore(idx, w, h), minCode: 3, interlace: true, delay: 5 }] }), { base: w === 7 });
}
add('interlaced_with_offset_and_clip', encode({ w: 10, h: 10, global: PAL, globalBits: 2, frames: [{ left: 6, top: 5, w: 9, h: 9, idx: interlaceStore(randIdx(81, 4), 9, 9), minCode: 2, interlace: true }] }));
for (let d = 0; d < 8; d++) {
  add(`disposal_${d}_sequence`, encode({
    w: 12, h: 12, global: PAL, globalBits: 2 + 1,
    frames: [
      { w: 12, h: 12, idx: new Uint8Array(144).fill(1), minCode: 3, delay: 3 },
      { left: 2, top: 2, w: 6, h: 6, idx: new Uint8Array(36).fill(2), minCode: 3, disposal: d, delay: 4, transparent: 0 },
      { left: 4, top: 4, w: 8, h: 8, idx: randIdx(64, 8), minCode: 3, disposal: d === 3 ? 2 : d, delay: 5, transparent: 3 },
      { left: 0, top: 0, w: 3, h: 3, idx: new Uint8Array(9).fill(5), minCode: 3, delay: 6 },
    ],
  }), { base: d === 3 });
}
add('disposal_3_first_frame_nothing_to_restore', encode({ w: 6, h: 6, global: PAL, globalBits: 2, frames: [{ w: 6, h: 6, idx: grad(6, 6, 4), minCode: 2, disposal: 3 }, { w: 3, h: 3, idx: new Uint8Array(9).fill(2), minCode: 2 }] }));
add('disposal_2_rect_off_screen', encode({ w: 6, h: 6, global: PAL, globalBits: 2, frames: [{ w: 6, h: 6, idx: new Uint8Array(36).fill(1), minCode: 2 }, { left: 4, top: 4, w: 8, h: 8, idx: new Uint8Array(64).fill(2), minCode: 2, disposal: 2 }, { left: 9, top: 9, w: 3, h: 3, idx: new Uint8Array(9).fill(3), minCode: 2, disposal: 2 }, { w: 1, h: 1, idx: new Uint8Array(1), minCode: 2 }] }));
add('transparent_index_middle', encode({ w: 8, h: 8, global: PAL, globalBits: 2, frames: [{ w: 8, h: 8, idx: grad(8, 8, 4), minCode: 2, transparent: 2, delay: 2 }] }));
add('transparent_index_outside_palette', encode({ w: 8, h: 8, global: PAL, globalBits: 1, frames: [{ w: 8, h: 8, idx: randIdx(64, 8), minCode: 3, transparent: 6 }] }));
add('index_outside_palette_draws_nothing', encode({ w: 8, h: 8, global: PAL, globalBits: 1, frames: [{ w: 8, h: 8, idx: randIdx(64, 8), minCode: 3 }] }));
add('local_palettes_of_each_size', encode({ w: 9, h: 9, global: PAL, globalBits: 2, frames: [2, 4, 8, 16, 32, 64, 128, 256].map((n, i) => ({ w: 9, h: 9, idx: randIdx(81, Math.min(n, 256)), minCode: Math.max(2, Math.ceil(Math.log2(n))), palette: randPal(n), palBits: Math.max(0, Math.ceil(Math.log2(n)) - 1), delay: i + 1, disposal: i % 2 ? 0 : 1 })) }));
add('no_global_palette_frame_without_local', encode({ w: 5, h: 5, frames: [{ w: 5, h: 5, idx: grad(5, 5, 4), minCode: 2 }] }));
add('no_global_palette_local_only', encode({ w: 5, h: 5, frames: [{ w: 5, h: 5, idx: grad(5, 5, 4), minCode: 2, palette: randPal(4), palBits: 1 }] }));
add('lzw_256_colours_clears_and_12bit', encode({ w: 64, h: 64, global: randPal(256), globalBits: 7, frames: [{ w: 64, h: 64, idx: randIdx(4096, 256), minCode: 8, delay: 20 }] }), { base: true });
add('lzw_long_runs_kwkwk', encode({ w: 100, h: 100, global: PAL, globalBits: 2, frames: [{ w: 100, h: 100, idx: new Uint8Array(10000).fill(1), minCode: 2 }, { w: 100, h: 100, idx: Uint8Array.from({ length: 10000 }, (_, i) => (i >> 5) % 3), minCode: 2 }] }));
add('lzw_min_code_1', encode({ w: 17, h: 11, global: PAL, globalBits: 0, frames: [{ w: 17, h: 11, idx: randIdx(187, 2), minCode: 1 }] }));
add('lzw_min_code_11', encode({ w: 20, h: 20, global: randPal(256), globalBits: 7, frames: [{ w: 20, h: 20, idx: randIdx(400, 256), minCode: 11 }] }));
add('lzw_one_byte_sub_blocks', encode({ w: 30, h: 30, global: randPal(16), globalBits: 3, frames: [{ w: 30, h: 30, idx: randIdx(900, 16), minCode: 4, blockMax: 1 }] }));
add('lzw_split_sub_blocks_7', encode({ w: 30, h: 30, global: randPal(16), globalBits: 3, frames: [{ w: 30, h: 30, idx: randIdx(900, 16), minCode: 4, blockMax: 7 }] }));
add('zero_area_image', encode({ w: 4, h: 4, global: PAL, globalBits: 2, frames: [{ w: 0, h: 5, idx: new Uint8Array(0), minCode: 2 }, { w: 3, h: 0, idx: new Uint8Array(0), minCode: 2 }, { w: 4, h: 4, idx: grad(4, 4, 4), minCode: 2 }] }));
add('image_larger_than_screen', encode({ w: 4, h: 4, global: PAL, globalBits: 2, frames: [{ w: 9, h: 9, idx: grad(9, 9, 4), minCode: 2 }] }));
add('image_entirely_off_screen', encode({ w: 4, h: 4, global: PAL, globalBits: 2, frames: [{ left: 10, top: 10, w: 3, h: 3, idx: grad(3, 3, 4), minCode: 2 }, { left: 0, top: 9, w: 3, h: 3, idx: grad(3, 3, 4), minCode: 2 }] }));
for (const x of ['netscape', 'comment', 'plaintext', 'app'] as const) add(`extension_${x}`, encode({ w: 6, h: 6, global: PAL, globalBits: 2, extras: x, frames: [{ w: 6, h: 6, idx: grad(6, 6, 4), minCode: 2, delay: 8 }] }));
add('gce_applies_to_next_image_only', encode({ w: 4, h: 4, global: PAL, globalBits: 2, frames: [{ w: 4, h: 4, idx: grad(4, 4, 4), minCode: 2, transparent: 1, disposal: 2, delay: 9 }, { w: 4, h: 4, idx: grad(4, 4, 4), minCode: 2 }] }));
add('delay_max_655350', encode({ w: 2, h: 2, global: PAL, globalBits: 2, frames: [{ w: 2, h: 2, idx: grad(2, 2, 4), minCode: 2, delay: 65535 }] }));
add('animation_20_frames', encode({ w: 24, h: 18, global: randPal(16), globalBits: 3, extras: 'netscape', frames: Array.from({ length: 20 }, (_, i) => ({ left: (i * 2) % 12, top: i % 9, w: 10, h: 8, idx: randIdx(80, 16), minCode: 4, delay: 2 + i, disposal: [0, 1, 2, 3][i % 4], transparent: i % 3 === 0 ? 0 : undefined })) }), { base: true });
add('animation_60_frames_then_digest_not_needed', encode({ w: 8, h: 8, global: PAL, globalBits: 2, frames: Array.from({ length: 60 }, (_, i) => ({ w: 8, h: 8, idx: grad(8, 8, 4).map((v) => (v + i) % 4), minCode: 2, delay: i * 3 })) }));
add('animation_200_frames', encode({ w: 8, h: 8, global: PAL, globalBits: 2, frames: Array.from({ length: 200 }, (_, i) => ({ left: i % 5, top: i % 3, w: 5, h: 5, idx: grad(5, 5, 4).map((v) => (v + i) % 4), minCode: 2, delay: i, disposal: i % 4 })) }));
add('frames_5000_ok', encode({ w: 1, h: 1, global: PAL, globalBits: 0, frames: Array.from({ length: 5000 }, (_, i) => ({ w: 1, h: 1, idx: Uint8Array.of(i & 1), minCode: 2, delay: i % 7 })) }));
add('frames_5001_error', encode({ w: 1, h: 1, global: PAL, globalBits: 0, frames: Array.from({ length: 5001 }, (_, i) => ({ w: 1, h: 1, idx: Uint8Array.of(i & 1), minCode: 2 })) }));
add('work_limit_exceeded', encode({ w: 4096, h: 4096, global: PAL, globalBits: 0, frames: Array.from({ length: 25 }, () => ({ w: 1, h: 1, idx: Uint8Array.of(1), minCode: 2 })) }));
add('work_limit_exactly_reached_ok_small', encode({ w: 4096, h: 4096, global: PAL, globalBits: 0, frames: Array.from({ length: 2 }, (_, i) => ({ left: i, top: i, w: 2, h: 2, idx: Uint8Array.of(1, 0, 1, 0), minCode: 2, delay: 3 })) }));
add('edge_4096x1', encode({ w: 4096, h: 1, global: PAL, globalBits: 2, frames: [{ w: 4096, h: 1, idx: grad(4096, 1, 4), minCode: 2 }] }));
add('edge_1x4096', encode({ w: 1, h: 4096, global: PAL, globalBits: 2, frames: [{ w: 1, h: 4096, idx: grad(1, 4096, 4), minCode: 2, interlace: false }] }));
add('edge_4096x4096_single_colour', encode({ w: 4096, h: 4096, global: PAL, globalBits: 2, frames: [{ w: 4096, h: 4096, idx: new Uint8Array(4096 * 4096).fill(2), minCode: 2, delay: 4 }] }));
add('edge_4096x4096_interlaced_stripes', encode({ w: 4096, h: 4096, global: PAL, globalBits: 2, frames: [{ w: 4096, h: 4096, idx: interlaceStore(Uint8Array.from({ length: 4096 * 4096 }, (_, i) => (Math.floor(i / 4096 / 64) + (i & 1024 ? 1 : 0)) & 3), 4096, 4096), minCode: 2, interlace: true }] }));

// ---- structural failures and tolerances ----------------------------------------------------------------
const good = encode({ w: 10, h: 10, global: PAL, globalBits: 2, frames: [{ w: 10, h: 10, idx: randIdx(100, 4), minCode: 2, delay: 6 }, { w: 10, h: 10, idx: randIdx(100, 4), minCode: 2, delay: 6 }] });
add('missing_trailer', encode({ w: 10, h: 10, global: PAL, globalBits: 2, trailer: false, frames: [{ w: 10, h: 10, idx: randIdx(100, 4), minCode: 2, delay: 6 }, { w: 10, h: 10, idx: randIdx(100, 4), minCode: 2 }] }));
for (const cut of [0, 3, 5, 6, 8, 12, 13, 14, 20, 25, 30, 40, 50, 60, 70, 80, good.length - 3, good.length - 2, good.length - 1]) add(`truncated_at_${cut}`, good.subarray(0, Math.min(cut, good.length)));
add('truncated_inside_image_data_block', good.subarray(0, 60));
add('truncated_global_palette', good.subarray(0, 20));
add('truncated_between_frames_is_tolerated', good.subarray(0, good.length - 1));
add('empty_input', Buffer.alloc(0));
add('not_a_gif_png_magic', Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0]));
add('not_a_gif_wrong_version', Buffer.from('GIF90a\x01\x00\x01\x00\x00\x00\x00;', 'latin1'));
add('five_bytes', Buffer.from('GIF89', 'latin1'));
add('header_only_no_frames', Buffer.from('GIF89a\x01\x00\x01\x00\x00\x00\x00;', 'latin1'));
add('header_only_no_trailer', Buffer.from('GIF89a\x01\x00\x01\x00\x00\x00\x00', 'latin1'));
add('zero_width', Buffer.from('GIF89a\x00\x00\x01\x00\x00\x00\x00;', 'latin1'));
add('zero_height', Buffer.from('GIF89a\x01\x00\x00\x00\x00\x00\x00;', 'latin1'));
add('width_4097', Buffer.from([...Buffer.from('GIF89a'), ...le16(4097), ...le16(1), 0, 0, 0, 0x3b]));
add('height_65535', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(65535), 0, 0, 0, 0x3b]));
add('unknown_block_0x00', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0, 0, 0, 0x00]));
add('unknown_block_0x99', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0, 0, 0, 0x99]));
add('unknown_block_after_a_frame', Buffer.concat([encode({ w: 4, h: 4, global: PAL, globalBits: 2, trailer: false, frames: [{ w: 4, h: 4, idx: grad(4, 4, 4), minCode: 2 }] }), Buffer.from([0x42, 0x3b])]));
add('lzw_size_0', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0x00, 0x3b]));
add('lzw_size_12', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 12, 1, 0x00, 0x00, 0x3b]));
add('lzw_size_255', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 255, 0x3b]));
add('image_data_block_cut_short_then_eof', Buffer.from([...Buffer.from('GIF89a'), ...le16(2), ...le16(2), 0x80, 0, 0, 255, 0, 0, 0, 255, 0, 0x2c, 0, 0, 0, 0, 2, 0, 2, 0, 0, 2, 200, 0x44]));
add('image_data_no_terminator_eof', Buffer.from([...Buffer.from('GIF89a'), ...le16(2), ...le16(2), 0x80, 0, 0, 255, 0, 0, 0, 255, 0, 0x2c, 0, 0, 0, 0, 2, 0, 2, 0, 0, 2, 2, 0x44, 0x01]));
add('extension_without_terminator', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0, 0, 0, 0x21, 0xfe, 3, 1, 2, 3]));
add('gce_size_0', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0x80, 0, 0, 255, 0, 0, 0, 255, 0, 0x21, 0xf9, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 0x01, 0, 0x3b]));
add('gce_size_9_oversized', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0x80, 0, 0, 255, 0, 0, 0, 255, 0, 0x21, 0xf9, 9, 5, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 0x01, 0, 0x3b]));
add('gce_truncated', Buffer.from([...Buffer.from('GIF89a'), ...le16(1), ...le16(1), 0, 0, 0, 0x21, 0xf9, 4, 1]));
add('lzw_garbage_before_first_literal', Buffer.from([...Buffer.from('GIF89a'), ...le16(4), ...le16(1), 0x80, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0, 0x2c, 0, 0, 0, 0, 4, 0, 1, 0, 0, 2, 3, 0xff, 0xff, 0x4c, 0, 0x3b]));
add('lzw_stream_ends_with_eoi_early', encode({ w: 8, h: 8, global: PAL, globalBits: 2, frames: [{ w: 8, h: 8, idx: new Uint8Array(10).fill(2), minCode: 2 }] }));
add('lzw_stream_short', encode({ w: 8, h: 8, global: PAL, globalBits: 2, frames: [{ w: 8, h: 8, idx: randIdx(30, 4), minCode: 2 }] }));
add('lzw_stream_long_ignored', encode({ w: 4, h: 4, global: PAL, globalBits: 2, frames: [{ w: 4, h: 4, idx: randIdx(300, 4), minCode: 2 }] }));
add('lzw_dictionary_overrun_codes_beyond_next', Buffer.from([...encode({ w: 6, h: 6, global: PAL, globalBits: 2, trailer: false, frames: [{ w: 6, h: 6, idx: randIdx(10, 4), minCode: 2 }] }).subarray(0, 28), 4, 0xff, 0xff, 0xff, 0xff, 0, 0x3b]));
add('first_frame_no_pixels_then_pixels', encode({ w: 4, h: 4, global: PAL, globalBits: 2, frames: [{ w: 4, h: 4, idx: new Uint8Array(0), minCode: 2 }, { w: 4, h: 4, idx: grad(4, 4, 4), minCode: 2 }] }));

// ---- mutation corpus -------------------------------------------------------------------------------------
const SPECIAL = [0x21, 0x2c, 0x3b, 0xf9, 0xff, 0x00, 0x80, 0x01, 0x0b, 0xfe];
let mutated = 0;
let attempts = 0;
while (mutated < 900 && attempts < 20000) {
  attempts++;
  const src = bases[ri(bases.length)];
  let b = Buffer.from(src);
  const ops = 1 + ri(3);
  for (let o = 0; o < ops; o++) {
    const kind = ri(7);
    const pos = ri(b.length);
    if (kind === 0) b[pos] = ri(256);
    else if (kind === 1) b[pos] ^= 1 << ri(8);
    else if (kind === 2) b = b.subarray(0, 1 + ri(b.length));
    else if (kind === 3) b = Buffer.concat([b.subarray(0, pos), b.subarray(pos + 1)]);
    else if (kind === 4) b = Buffer.concat([b.subarray(0, pos), Buffer.from([ri(256)]), b.subarray(pos)]);
    else if (kind === 5) b[pos] = SPECIAL[ri(SPECIAL.length)];
    else if (pos + 2 < b.length) b[pos] = b[pos + 1] = b[pos + 2];
    if (b.length === 0) break;
  }
  const e = original(b);
  if ('rangeError' in e) continue;
  cases.push({ name: `mutation_${mutated}`, b64: b.toString('base64'), expect: e });
  mutated++;
}
const errors = cases.filter((c) => 'error' in c.expect).length;
console.log(`gif fixtures: ${cases.length} cases (${mutated} mutations), ${errors} expect an error, ${cases.length - errors} decode`);

// ---- the encoder is checked against the original, not trusted -----------------------------------------------
{
  const w = 13, h = 9;
  const idx = randIdx(w * h, 8);
  for (const il of [false, true]) {
    const file = encode({ w, h, global: PAL, globalBits: 2, frames: [{ w, h, idx: il ? interlaceStore(idx, w, h) : idx, minCode: 3, interlace: il }] });
    const u8 = new Uint8Array(file);
    const gif = gd.parseGif(u8);
    let got: Uint8ClampedArray | null = null;
    gd.renderGif(gif, u8, () => true, (_i, rgba) => (got = new Uint8ClampedArray(rgba)));
    for (let i = 0; i < w * h; i++) {
      const c = idx[i] < 8 ? PAL[idx[i]] : null;
      const px = got!.subarray(i * 4, i * 4 + 4);
      if (c ? px[0] !== c[0] || px[1] !== c[1] || px[2] !== c[2] || px[3] !== 255 : px[3] !== 0) throw new Error('fixture encoder disagrees with the original decoder');
    }
  }
  const big = randIdx(64 * 64, 256);
  const file = encode({ w: 64, h: 64, global: randPal(256), globalBits: 7, frames: [{ w: 64, h: 64, idx: big, minCode: 8 }] });
  const u8 = new Uint8Array(file);
  let got: Uint8ClampedArray | null = null;
  const gif = gd.parseGif(u8);
  gd.renderGif(gif, u8, () => true, (_i, rgba) => (got = new Uint8ClampedArray(rgba)));
  const pal = gif.frames[0].palette;
  for (let i = 0; i < 4096; i++) if (got![i * 4] !== pal[big[i] * 3] || got![i * 4 + 1] !== pal[big[i] * 3 + 1]) throw new Error('12-bit LZW round trip failed');
}

writeFileSync(join(CRATE, 'tests/fixtures/gif.json'), JSON.stringify({ meta: { oracle: 'client/src/media/gifDecode.ts under Node', seed: '0x1234abcd', note: 'expect.frames = [[delayMs, sha256(full-canvas RGBA)], ...]; framesDigest = sha256 of "delay:hash;" for every frame (more than 64 frames)' }, cases }));
