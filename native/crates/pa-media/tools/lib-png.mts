/** A minimal PNG and ICC writer for the oracle fixtures (valid files with arbitrary chunks). */
import { createHash } from 'node:crypto';
import zlib from 'node:zlib';

export function chunk(type: string, data: Buffer): Buffer {
  const t = Buffer.from(type, 'latin1');
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(zlib.crc32(Buffer.concat([t, data])) >>> 0);
  return Buffer.concat([len, t, data, crc]);
}

export interface PngSpec {
  w: number;
  h: number;
  depth: number;
  ctype: number;
  /** scanlines WITHOUT filter bytes; `rowBytes` per row. For interlaced: the full image rows (8-bit only). */
  raw: Buffer;
  rowBytes: number;
  extra?: Buffer[];
  plte?: Buffer;
  trns?: Buffer;
  interlace?: boolean;
  /** bytes per pixel, only needed for interlace */
  bpp?: number;
}

export function png(s: PngSpec): Buffer {
  const sig = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(s.w, 0);
  ihdr.writeUInt32BE(s.h, 4);
  ihdr[8] = s.depth;
  ihdr[9] = s.ctype;
  ihdr[12] = s.interlace ? 1 : 0;
  const rows: Buffer[] = [];
  if (!s.interlace) {
    for (let y = 0; y < s.h; y++) rows.push(Buffer.from([0]), s.raw.subarray(y * s.rowBytes, (y + 1) * s.rowBytes));
  } else {
    const bpp = s.bpp!;
    const passes = [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]];
    for (const [x0, y0, dx, dy] of passes) {
      for (let y = y0; y < s.h; y += dy) {
        const line: number[] = [0];
        let any = false;
        for (let x = x0; x < s.w; x += dx) {
          any = true;
          for (let b = 0; b < bpp; b++) line.push(s.raw[y * s.rowBytes + x * bpp + b]);
        }
        if (any) rows.push(Buffer.from(line));
      }
    }
  }
  const parts = [sig, chunk('IHDR', ihdr), ...(s.extra ?? [])];
  if (s.plte) parts.push(chunk('PLTE', s.plte));
  if (s.trns) parts.push(chunk('tRNS', s.trns));
  parts.push(chunk('IDAT', zlib.deflateSync(Buffer.concat(rows))), chunk('IEND', Buffer.alloc(0)));
  return Buffer.concat(parts);
}

export const u32 = (v: number): Buffer => {
  const b = Buffer.alloc(4);
  b.writeUInt32BE(v >>> 0);
  return b;
};

/** ICC v2 matrix/TRC display profile with a pure-gamma curve; `xyz` are the D50-relative columns. */
export function iccProfile(xyz: number[][], gamma: number, desc = 'test'): Buffer {
  const s15 = (v: number): Buffer => {
    const b = Buffer.alloc(4);
    b.writeInt32BE(Math.round(v * 65536));
    return b;
  };
  const xyzTag = (v: number[]): Buffer => Buffer.concat([Buffer.from('XYZ \0\0\0\0', 'latin1'), s15(v[0]), s15(v[1]), s15(v[2])]);
  const curv = (): Buffer => {
    const b = Buffer.alloc(14);
    b.write('curv', 0, 'latin1');
    b.writeUInt32BE(1, 8);
    b.writeUInt16BE(Math.round(gamma * 256), 12);
    return b;
  };
  const text = (t: string): Buffer => Buffer.concat([Buffer.from('text\0\0\0\0', 'latin1'), Buffer.from(t + '\0', 'latin1')]);
  const descTag = (t: string): Buffer => {
    const s = Buffer.from(t + '\0', 'latin1');
    const b = Buffer.alloc(12 + 4 + s.length + 4 + 4 + 2 + 1 + 67);
    b.write('desc', 0, 'latin1');
    b.writeUInt32BE(s.length, 8);
    s.copy(b, 12);
    return b;
  };
  const tags: [string, Buffer][] = [
    ['desc', descTag(desc)],
    ['cprt', text('none')],
    ['wtpt', xyzTag([0.9642, 1.0, 0.8249])],
    ['rXYZ', xyzTag(xyz[0])],
    ['gXYZ', xyzTag(xyz[1])],
    ['bXYZ', xyzTag(xyz[2])],
    ['rTRC', curv()],
    ['gTRC', curv()],
    ['bTRC', curv()],
  ];
  const tableLen = 4 + tags.length * 12;
  let off = 128 + tableLen;
  const table: Buffer[] = [u32(tags.length)];
  const bodies: Buffer[] = [];
  for (const [sig, data] of tags) {
    const padded = Buffer.concat([data, Buffer.alloc((4 - (data.length % 4)) % 4)]);
    table.push(Buffer.from(sig, 'latin1'), u32(off), u32(data.length));
    bodies.push(padded);
    off += padded.length;
  }
  const header = Buffer.alloc(128);
  header.writeUInt32BE(off, 0);
  header.writeUInt32BE(0x02400000, 8);
  header.write('mntr', 12, 'latin1');
  header.write('RGB ', 16, 'latin1');
  header.write('XYZ ', 20, 'latin1');
  header.write('acsp', 36, 'latin1');
  s15(0.9642).copy(header, 68);
  s15(1.0).copy(header, 72);
  s15(0.8249).copy(header, 76);
  return Buffer.concat([header, ...table, ...bodies]);
}

export const sha256 = (b: Uint8Array): string => createHash('sha256').update(b).digest('hex');
