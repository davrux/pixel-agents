/**
 * Bakes the colour emoji the original's chrome shows (Chromium draws them with a colour font;
 * egui cannot) into PNGs the Rust client draws as images: rust/crates/pa-client/assets/emoji/<hex>.png
 * plus rust/crates/pa-client-core/src/emoji_table.rs. Each picture is the glyph's inline box
 * (1.25 em wide, 1 em high, as the original lays it out) plus a quarter em of margin on every side,
 * rendered at 64 px so it scales down 2x for the chrome's ~21 px type.
 *
 *   scripts/rust-emoji.sh [extra-emoji ...]     (the wrapper; reads the emoji used in rust/crates/**)
 */
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');
const OUT = join(ROOT, 'rust/crates/pa-client/assets/emoji');
const TABLE = join(ROOT, 'rust/crates/pa-client-core/src/emoji_table.rs');
mkdirSync(OUT, { recursive: true });

const inRange = (cp: number) => (cp >= 0x1f300 && cp <= 0x1faff) || cp === 0x1f004 || cp === 0x1f0cf;
const found = new Set<number>();
function walk(dir: string) {
  for (const n of readdirSync(dir)) {
    if (n === 'target' || n === 'assets') continue;
    const p = join(dir, n);
    if (statSync(p).isDirectory()) walk(p);
    else if (n.endsWith('.rs') && !n.endsWith('emoji_table.rs')) {
      const s = readFileSync(p, 'utf8');
      for (const m of s.matchAll(/\\u\{([0-9a-fA-F]{4,5})\}/g)) {
        const cp = parseInt(m[1], 16);
        if (inRange(cp)) found.add(cp);
      }
      for (const ch of s) {
        const cp = ch.codePointAt(0)!;
        if (inRange(cp)) found.add(cp);
      }
    }
  }
}
walk(join(ROOT, 'rust/crates'));
for (const a of process.argv.slice(2)) for (const ch of a) if (inRange(ch.codePointAt(0)!)) found.add(ch.codePointAt(0)!);
const cps = [...found].sort((a, b) => a - b);
/** Text-presentation symbols whose look is whatever the browser's font fallback picks (DejaVu Sans for
 * the envelope and the caret), which egui's fallback chain does not match: baked white, tinted at draw. */
const SYMBOLS = [0x232b, 0x29bf, 0x2b1a, 0x2398, 0x21ea, 0x21e9, 0x2605, 0x2630, 0x25be, 0x2709, 0x2715, 0x2699, 0x25a4, 0x270e, 0x270f, 0x25b6, 0x23f8, 0x23f9, 0x1f6e0, 0x1f6e1, 0x1f6e2, 0x25cf, 0x22ee, 0x22ef, 0x229e, 0x238b, 0x2205, 0x2328, 0x1f5bc, 0x2713, 0x26f6, 0x25a6, 0x1f399];
/** BMP characters the browser draws as colour emoji (the range test above only knows the astral plane). */
const BMP_COLOUR = [0x2753, 0x2728, 0x23e9, 0x26d4, 0x2615, 0x2139];
/** Colour presentations of characters that are also text symbols (`✉️` and `ℹ️` carry U+FE0F in the
 * original): a key that is either the character itself (when no text use exists) or a private-use
 * alias drawn from the character with the variation selector. */
const COLOUR_FORM: Record<number, string> = { 0x2139: '\u2139\ufe0f', 0x2764: '\u2764\ufe0f', 0xf2709: '\u2709\ufe0f', 0xf2699: '\u2699\ufe0f', 0xff5bc: '\u{1f5bc}\ufe0f', 0xff399: '\u{1f399}\ufe0f', 0xff5a5: '\u{1f5a5}\ufe0f', 0xff32b: '\u{1f32b}\ufe0f' };
/** Text a SERVER sends (a Mumble channel, a display name, a chat line) holds whatever emoji its author
 * typed, not only the ones this client's own chrome names. So every emoji is baked, three ways:
 *  - EVERY: the characters that are colour pictures by default (Emoji_Presentation), as they are;
 *  - the colour form `X + U+FE0F` of every character that is a text symbol by default, under the alias
 *    `0xf0000 | (cp & 0xffff)` (the convention of COLOUR_FORM above; the Rust side derives the same key);
 *  - NO_GLYPH: text-default characters that none of the Rust client's fonts carry (FS Pixel Sans, egui's
 *    three, the two symbol fonts: measured with fc-query), bare, as the browser draws them. Without a
 *    picture they are egui's replacement square. */
const isPres = (cp: number) => /\p{Emoji_Presentation}/u.test(String.fromCodePoint(cp));
const isEmoji = (cp: number) => /\p{Emoji}/u.test(String.fromCodePoint(cp));
const EVERY: number[] = [];
const TEXT_DEFAULT: number[] = [];
for (let cp = 0x80; cp < 0x20000; cp++) {
  if (isPres(cp)) EVERY.push(cp);
  else if (isEmoji(cp)) TEXT_DEFAULT.push(cp);
}
const NO_GLYPH = [0x23ef, 0x23f2, 0x2697, 0x26b1, 0x26c8, 0x26d1, 0x26f0, 0x26f4, 0x26f9, 0x270d, 0x2763, 0x1f321, 0x1f324, 0x1f325, 0x1f326, 0x1f328, 0x1f329, 0x1f32a, 0x1f32b, 0x1f32c, 0x1f336, 0x1f397, 0x1f39a, 0x1f39b, 0x1f3cc, 0x1f3d7, 0x1f3d8, 0x1f3d9, 0x1f3da, 0x1f3db, 0x1f3dc, 0x1f3de, 0x1f3df, 0x1f3f5, 0x1f43f, 0x1f570, 0x1f574, 0x1f587, 0x1f58b, 0x1f58c, 0x1f58d, 0x1f590, 0x1f5b2, 0x1f5c2, 0x1f5c3, 0x1f5d2, 0x1f5d3, 0x1f5dc, 0x1f5de, 0x1f5ef, 0x1f5f3, 0x1f6cb, 0x1f6cd, 0x1f6ce, 0x1f6cf, 0x1f6e3, 0x1f6e4, 0x1f6e5, 0x1f6e9, 0x1f6f0, 0x1f6f3];
const aliasOf = (cp: number) => 0xf0000 | (cp & 0xffff);
for (const cp of TEXT_DEFAULT) COLOUR_FORM[aliasOf(cp)] ??= String.fromCodePoint(cp) + '\ufe0f';
/** What the chrome itself names keeps its own treatment; these only ever ADD keys. */
const chrome = new Set<number>([...cps, ...SYMBOLS, ...BMP_COLOUR]);
const fromText = new Set<number>([...EVERY, ...NO_GLYPH, ...TEXT_DEFAULT.map(aliasOf)].filter((cp) => !chrome.has(cp)));
const all = [...new Set([...chrome, ...Object.keys(COLOUR_FORM).map(Number), ...fromText])].sort((a, b) => a - b);

function chromium(): string {
  if (process.env.PA_CHROMIUM) return process.env.PA_CHROMIUM;
  const root = join(homedir(), '.cache/ms-playwright');
  for (const d of readdirSync(root).filter((n) => n.startsWith('chromium-'))) {
    for (const sub of readdirSync(join(root, d))) {
      const p = join(root, d, sub, 'chrome');
      if (existsSync(p)) return p;
    }
  }
  throw new Error('no chromium');
}
const pw = join(ROOT, 'native/target/tools/playwright/node_modules/playwright-core/index.mjs');
const { chromium: launcher } = await import(pathToFileURL(pw).href);
const browser = await launcher.launch({ headless: true, executablePath: chromium(), args: ['--force-device-scale-factor=1'] });
const page = await browser.newPage({ viewport: { width: 400, height: 300 } });
const FS = 64;
const M = FS / 4;
const FONT = join(ROOT, 'rust/crates/pa-client/assets/fonts/FSPixelSansUnicode-Regular.ttf');
const html = `<html><head><style>@font-face{font-family:'FS Pixel Sans';src:url('${pathToFileURL(FONT).href}')}</style></head><body style="margin:0;background:transparent"><div id=c style="position:absolute;left:${M}px;top:${M}px;font:${FS}px 'FS Pixel Sans',monospace;line-height:1"><span id=e class=ico style="display:inline-block;line-height:1"></span></div></body></html>`;
const htmlPath = join((await import('node:os')).tmpdir(), `pa-emoji-${process.pid}.html`);
writeFileSync(htmlPath, html);
await page.goto(pathToFileURL(htmlPath).href);
await page.evaluate(() => document.fonts.load("64px 'FS Pixel Sans'"));
const lines: string[] = [];
const set = (c: string, color: string) => page.evaluate(([c, color]) => { const e = document.getElementById('e')!; e.textContent = c; e.style.color = color; }, [c, color] as const);
const measure = async () => {
  const box = await page.evaluate(() => { const r = document.getElementById('e')!.getBoundingClientRect(); return { w: r.width, h: r.height }; });
  return { box, clip: { x: 0, y: 0, width: Math.ceil(box.w + 2 * M), height: Math.ceil(FS + 2 * M) } };
};
const shot = async (c: string, color: string) => { await set(c, color); return page.screenshot({ omitBackground: true, clip: (await measure()).clip }); };
/** What the browser draws for a character no font has (an unassigned one stands in for all of them):
 * an emoji newer than the machine's colour font is left out instead of baked as that box. */
const tofu = await shot('\u{1fffd}', '#fff');
let skipped = 0;
for (const cp of all) {
  let sym = SYMBOLS.includes(cp);
  const ch = COLOUR_FORM[cp] ?? String.fromCodePoint(cp);
  if (fromText.has(cp)) {
    const white = await shot(ch, '#fff');
    if (white.equals(tofu)) { skipped++; continue; }
    // A picture ignores the text colour; a glyph of a symbol font follows it, and is tinted at draw.
    sym = !white.equals(await shot(ch, '#f00'));
  }
  await set(ch, sym ? '#fff' : '');
  const { box, clip } = await measure();
  const hex = cp.toString(16);
  await page.screenshot({ path: join(OUT, `${hex}.png`), omitBackground: true, clip });
  lines.push(`    (0x${hex}, ${Math.round((box.w / FS) * 1000)}, ${sym}, include_bytes!("../../pa-client/assets/emoji/${hex}.png")),`);
}
writeFileSync(TABLE, `//! GENERATED by scripts/rust-emoji.sh (rust/tools/ui-compare/emoji.mts): the colour emoji of the\n//! original's chrome as PNG (see kit::emoji). Do not edit.\n\n/// (code point, advance in thousandths of an em, a symbol tinted like text rather than a colour picture, PNG)\npub static EMOJI: &[(u32, u32, bool, &[u8])] = &[\n${lines.join('\n')}\n];\n`);
await browser.close();
(await import('node:fs')).rmSync(htmlPath, { force: true });
console.log(`${lines.length} emoji (${skipped} the colour font here does not carry)`);
