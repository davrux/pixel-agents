// Chromium oracle for pa-text: per-character boxes and the dir=auto resolution of a string corpus.
//
//   native/crates/pa-text/oracle/capture.sh
//
// Loads the same font files pa-text's tests use (tests/fonts) into headless Chromium, lays every
// case out in a `<div>` with `white-space: pre-wrap` and records, per code point, the client rects
// of a Range over it (`Range.getClientRects`), relative to the div. The corpus lives in cases.json
// (hand-written strings) and is extended by a seeded generator for the dir=auto comparison.
// Output: tests/fixtures/chromium.json. Nothing in it is edited by hand.
import { createRequire } from 'node:module';
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const crate = resolve(here, '..');
const require = createRequire(join(crate, '../../target/tools/playwright/package.json'));
const { chromium } = require('playwright-core');

const fontDir = join(crate, 'tests/fonts');
const FONTS = [
  ['PA Pixel', 'FSPixelSansUnicode-Regular.ttf'],
  ['PA Hebrew', 'NotoSansHebrew-Regular.ttf'],
  ['PA Arabic', 'NotoSansArabic-Regular.ttf'],
  ['PA Mono', 'NotoSansMono-Regular.ttf'],
  ['PA Emoji', 'NotoColorEmoji.ttf'],
];
const cases = JSON.parse(readFileSync(join(here, 'cases.json'), 'utf8'));

// ---- seeded corpus for the dir=auto comparison ------------------------------------------------
let seed = 0x5eed1234;
const rnd = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 2 ** 32);
const pick = (a) => a[Math.floor(rnd() * a.length)];
const FRAG = {
  latin: ['hello', 'world', 'Matrix', 'room', 'abc', 'x', 'OK', 'café'],
  hebrew: ['שלום', 'עולם', 'בית', 'א', 'תודה'],
  arabic: ['مرحبا', 'بالعالم', 'شكرا', 'ب', 'غرفة'],
  other: ['привет', 'こんにちは', '你好', 'नमस्ते', 'สวัสดี', 'ελληνικά', 'Ω', '한국어'],
  weak: ['123', '4.5', '12:30', '-', '(', ')', '!', '?', '"', "'", '@', '#', '_', '/', '…', '—'],
  space: [' ', '  ', '\t', ' '],
  emoji: ['☕', '💧', '👨‍👩‍👧', '🇩🇪', '😀', '🏆'],
  controls: ['‎', '‏', '؜', '⁦', '⁧', '⁨', '⁩', '‪', '‫', '‬', '‭', '‮', '‍', '​', '﻿'],
  marks: ['́', 'ְ', 'ً'],
};
const KEYS = Object.keys(FRAG);
const dirCorpus = [];
for (let i = 0; i < 260; i++) {
  const n = 1 + Math.floor(rnd() * 5);
  let s = '';
  for (let j = 0; j < n; j++) {
    const k = rnd() < 0.5 ? pick(['latin', 'hebrew', 'arabic', 'weak', 'space']) : pick(KEYS);
    s += pick(FRAG[k]);
  }
  dirCorpus.push(s);
}
for (const s of ['', ' ', '123', '(', 'a', 'א', 'ا', '⁧א⁩a', '⁧', '⁩א', '⁦א⁧a⁩b⁩', '1א', 'א1', '‫א', '‏a', '‎a ב'])
  dirCorpus.push(s);

// ---- browser ---------------------------------------------------------------------------------------
// The headless shell Playwright 1.63 asks for may not be the one on this machine; take whichever
// chromium_headless_shell is installed (override with PA_CHROMIUM).
import { readdirSync, existsSync } from 'node:fs';
import { homedir } from 'node:os';
function findChromium() {
  if (process.env.PA_CHROMIUM) return process.env.PA_CHROMIUM;
  const root = join(homedir(), '.cache/ms-playwright');
  const dirs = existsSync(root) ? readdirSync(root).filter((d) => d.startsWith('chromium_headless_shell-')).sort() : [];
  for (const d of dirs.reverse()) {
    for (const sub of ['chrome-headless-shell-linux64/chrome-headless-shell', 'chrome-linux/headless_shell']) {
      const p = join(root, d, sub);
      if (existsSync(p)) return p;
    }
  }
  return undefined;
}
const browser = await chromium.launch({ executablePath: findChromium(), args: ['--font-render-hinting=none', '--disable-lcd-text'] });
async function openPage(deviceScaleFactor) {
  const page = await browser.newPage({ viewport: { width: 1000, height: 800 }, deviceScaleFactor });
  await page.route('http://pa.test/**', async (route) => {
    const url = new URL(route.request().url());
    if (url.pathname === '/') return route.fulfill({ contentType: 'text/html', body: '<!doctype html><meta charset=utf-8><body></body>' });
    const name = decodeURIComponent(url.pathname.slice('/fonts/'.length));
    return route.fulfill({ contentType: 'font/ttf', body: readFileSync(join(fontDir, name)) });
  });
  await page.goto('http://pa.test/');
  await page.evaluate(async (fonts) => {
    const st = document.createElement('style');
    st.textContent = fonts.map(([f, file]) => `@font-face{font-family:'${f}';src:url(/fonts/${file})}`).join('\n');
    document.head.append(st);
    await Promise.all(fonts.map(([f]) => document.fonts.load(`16px '${f}'`, 'a')));
    await document.fonts.load("16px 'PA Hebrew'", 'א');
    await document.fonts.load("16px 'PA Arabic'", 'ا');
    await document.fonts.load("16px 'PA Mono'", 'a');
    await document.fonts.load("16px 'PA Emoji'", '☕');
    await document.fonts.ready;
  }, FONTS);
  return page;
}
const page = await openPage(1);
// The same cases again on a 2x display: Chromium positions glyphs on the device grid, so the boxes
// may differ from the 1x ones by up to half a CSS pixel, and pa-text's `layout_scaled(.., 2.0)` has
// to land where Chromium does.
const page2 = await openPage(2);

const collect = (pg) => pg.evaluate(
  ({ cases, dirCorpus }) => {
    const stack = (code) => (code ? "'PA Mono'," : '') + "'PA Pixel','PA Hebrew','PA Arabic','PA Emoji'";
    const out = { layout: [], dirAuto: [] };
    for (const c of cases) {
      const d = document.createElement('div');
      d.setAttribute('dir', 'auto');
      d.style.cssText = `position:absolute;left:0;top:0;font:${c.size ?? 16}px/${c.lineHeight ?? 'normal'} ${stack(false)};white-space:pre-wrap;` +
        (c.width ? `width:${c.width}px;` : 'width:max-content;');
      d.textContent = c.text;
      document.body.append(d);
      const box = d.getBoundingClientRect();
      const node = d.firstChild;
      const chars = [];
      let u16 = 0;
      let byte = 0;
      for (const ch of c.text) {
        const r = document.createRange();
        r.setStart(node, u16);
        r.setEnd(node, u16 + ch.length);
        const rects = [...r.getClientRects()].map((q) => [q.left - box.left, q.top - box.top, q.right - box.left, q.bottom - box.top]);
        chars.push({ cp: ch.codePointAt(0), byte, rects });
        u16 += ch.length;
        byte += new TextEncoder().encode(ch).length;
      }
      out.layout.push({
        id: c.id, text: c.text, size: c.size ?? 16, width: c.width ?? null,
        direction: getComputedStyle(d).direction,
        box: [box.width, box.height], chars,
      });
      d.remove();
    }
    for (const s of dirCorpus) {
      const d = document.createElement('div');
      d.setAttribute('dir', 'auto');
      d.textContent = s;
      document.body.append(d);
      out.dirAuto.push({ text: s, direction: getComputedStyle(d).direction });
      d.remove();
    }
    return out;
  },
  { cases, dirCorpus },
);
const result = await collect(page);
const result2 = await collect(page2);
await browser.close();

const dest = join(crate, 'tests/fixtures');
mkdirSync(dest, { recursive: true });
writeFileSync(join(dest, 'chromium.json'), JSON.stringify({ chromium: browser.version?.() ?? 'headless-shell-1248', ...result, layout2: result2.layout }));
console.log(`layout cases: ${result.layout.length}, dir=auto strings: ${result.dirAuto.length}`);
const rtl = result.dirAuto.filter((x) => x.direction === 'rtl').length;
console.log(`dir=auto: ${rtl} rtl / ${result.dirAuto.length - rtl} ltr`);
