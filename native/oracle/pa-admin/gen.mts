/**
 * pa-admin's golden fixtures, from the TypeScript original (see gen.sh).
 */
import { join } from 'node:path';

import { NATIVE, REPO, log, writeJson } from '../../tools/lib/env.mts';
import { extractFn } from '../../tools/lib/extract.mts';

const OUT = join(NATIVE, 'crates', 'pa-admin', 'tests', 'fixtures');
const MAIN = join(REPO, 'client/src/admin/main.ts');

type Rejected = { line: number; text: string; why: string };
const check = extractFn<(text: string, maxLen: number) => { count: number; rejected: Rejected[] }>(MAIN, 'checkQuotes').fn;

const MAX = 120;
const emoji = '\u{1F600}'; // two UTF-16 units
const texts: string[] = [
  '', '\n', 'one', 'one\ntwo\nthree', 'one\r\ntwo\rthree\nfour', '# comment\nquote\n  # indented comment\n#\n',
  '﻿first\nsecond', '﻿﻿x', 'a\n﻿b', 'dup\ndup\ndup', 'dup\n dup \n\tdup\t',
  'a\nb\na\nb\nc', 'ctrl\u0001x\nok', 'del\u007fx', 'c1\u0085x', '\u0085', '\u009f', 'ok ', ' ok ', '　ok　',
  ' ok ', '᠎ok', '​ok', ' ok    ', '\u000bok\u000c', 'a\u0000b\nb',
  'x'.repeat(120), 'x'.repeat(121), 'x'.repeat(119), emoji.repeat(60), emoji.repeat(60) + 'a', emoji.repeat(59) + 'ab',
  emoji.repeat(59) + 'a', 'y'.repeat(121) + '\n' + 'y'.repeat(121), 'z'.repeat(121) + '\u0001\nfine',
  'bad\u0001line\nbad\u0001line', 'long'.repeat(40) + '\n' + 'long'.repeat(40),
  'first\nsecond\nfirst\nsecond\nfirst', 'rejected\u0001\nrejected\u0001\nrejected\u0001',
  'a'.repeat(121) + '\n' + 'a'.repeat(121) + '\nshort', '\n\n\nonly', '  \n \t \nx', '#a\n#a\na\n#a\na',
  'café\ncafé\ncafé', 'Dup\ndup', '😀\n😀', 'line1\n\nline3\n\n\nline6\nline1',
  'x'.repeat(60) + emoji.repeat(30), 'x'.repeat(61) + emoji.repeat(30), emoji + 'x'.repeat(119), emoji + 'x'.repeat(118),
  '\r\r\r', '\r\n\r\n', 'a\r\r\nb', 'a\n\rb', '﻿', '﻿#c\nq', '#﻿\n',
];
// A deterministic fuzz over the characters that matter, so the port is checked on shapes nobody wrote down.
let seed = 0x2545f491;
const rnd = (): number => {
  seed ^= seed << 13; seed >>>= 0; seed ^= seed >>> 17; seed ^= seed << 5; seed >>>= 0;
  return seed / 0x100000000;
};
const pool = ['a', 'b', 'a', ' ', '\t', '#', '\n', '\r\n', '\r', '\u0001', '\u007f', '\u0085', '\u009f', ' ', '　', '﻿',
  ' ', ' ', ' ', '᠎', '​', emoji, 'x'.repeat(30), 'é', '\u0000'];
for (let i = 0; i < 400; i++) {
  const n = 1 + Math.floor(rnd() * 14);
  let s = '';
  for (let k = 0; k < n; k++) s += pool[Math.floor(rnd() * pool.length)];
  if (rnd() < 0.15) s += 'x'.repeat(100 + Math.floor(rnd() * 30));
  texts.push(s);
}
const rows = texts.map((text) => ({ text, ...check(text, MAX) }));
writeJson(join(OUT, 'admin_lint.json'), { source: 'client/src/admin/main.ts checkQuotes', maxLen: MAX, rows });
log('admin_lint', rows.length);
