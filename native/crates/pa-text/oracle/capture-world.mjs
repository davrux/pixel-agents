// Chromium oracle for pa-text's WORLD text: head markers and map labels drawn the way the
// TypeScript client draws them, on a 2D canvas in headless Chromium.
//
//   native/crates/pa-text/oracle/capture.sh      (runs this after capture.mjs)
//
// `marker` is `client/src/render/markerIcons.ts` `markerTexture` line for line (box size from
// measureText, `pad = ceil(px * 0.16)`, centred, `shadowBlur = max(1, px * 0.2)`, filled twice), with
// the font stack's families replaced by the same test fonts pa-text's tests load. `label` is what
// Phaser's `Text` does to its canvas for `fontSize`, `fill`, `stroke: '#000'`,
// `strokeThickness: 1`: `strokeText` then `fillText`, alphabetic baseline, round line joins.
// Output: tests/fixtures/chromium-world.json (the cases and the box sizes) and one PNG per case
// under tests/refs/chromium/. Nothing in them is edited by hand.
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

const MARKERS = [
  { id: 'coffee-r3', text: '☕', size: 7.5, res: 3, color: '#efeeea' },
  { id: 'coffee-r1', text: '☕', size: 7.5, res: 1, color: '#efeeea' },
  { id: 'drink-r3', text: '💧', size: 7.5, res: 3, color: '#efeeea' },
  { id: 'afk-r4', text: '💤 afk', size: 6, res: 4, color: '#ffd98a' },
  { id: 'afk-r2', text: '💤 afk', size: 6, res: 2, color: '#ffd98a' },
  { id: 'win-r3', text: '🏆', size: 6.5, res: 3, color: '#efeeea' },
  { id: 'lose-r3', text: '💫', size: 6.5, res: 3, color: '#efeeea' },
];
const LABELS = [
  { id: 'label-meeting-16', text: 'Meeting room', size: 16, color: '#f1efec' },
  { id: 'label-meeting-12', text: 'Meeting room', size: 12, color: '#e7da00' },
  { id: 'label-mixed-24', text: 'Hello שלום ☕', size: 24, color: '#ffffff' },
  { id: 'label-digits-14', text: 'Room 12: 09:30', size: 14, color: '#f1efec' },
];

const out = await page.evaluate(({ markers, labels }) => {
  const STACK = "'PA Pixel','PA Emoji','PA Mono'";
  const results = [];
  for (const m of markers) {
    const px = m.size * m.res;
    const font = `${px}px ${STACK}`;
    const measure = document.createElement('canvas').getContext('2d');
    measure.font = font;
    const textW = Math.max(1, measure.measureText(m.text).width);
    const pad = Math.ceil(px * 0.16);
    const w = Math.ceil(textW) + pad * 2;
    const h = Math.ceil(px) + pad * 2;
    const c = document.createElement('canvas');
    c.width = w; c.height = h;
    const ctx = c.getContext('2d');
    ctx.clearRect(0, 0, w, h);
    ctx.font = font;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.shadowColor = '#000';
    ctx.shadowBlur = Math.max(1, px * 0.2);
    ctx.fillStyle = m.color;
    ctx.fillText(m.text, w / 2, h / 2);
    ctx.fillText(m.text, w / 2, h / 2);
    results.push({ kind: 'marker', ...m, w, h, textW, png: c.toDataURL('image/png') });
  }
  for (const l of labels) {
    const font = `${l.size}px 'PA Pixel','PA Emoji','PA Mono'`;
    const measure = document.createElement('canvas').getContext('2d');
    measure.font = font;
    const mt = measure.measureText(l.text);
    const asc = mt.fontBoundingBoxAscent, desc = mt.fontBoundingBoxDescent;
    const pad = 1; // the stroke
    const w = Math.ceil(mt.width) + 2 * pad;
    const h = Math.ceil(asc + desc) + 2 * pad;
    const c = document.createElement('canvas');
    c.width = w; c.height = h;
    const ctx = c.getContext('2d');
    ctx.font = font;
    ctx.textBaseline = 'alphabetic';
    ctx.lineWidth = 1;
    ctx.lineJoin = 'round';
    ctx.strokeStyle = '#000000';
    ctx.fillStyle = l.color;
    ctx.strokeText(l.text, pad, pad + asc);
    ctx.fillText(l.text, pad, pad + asc);
    results.push({ kind: 'label', ...l, w, h, textW: mt.width, asc, desc, png: c.toDataURL('image/png') });
  }
  return results;
}, { markers: MARKERS, labels: LABELS });
await browser.close();

mkdirSync(join(crate, 'tests/refs/chromium'), { recursive: true });
const cases = out.map(({ png, ...rest }) => {
  writeFileSync(join(crate, `tests/refs/chromium/${rest.id}.png`), Buffer.from(png.split(',')[1], 'base64'));
  return rest;
});
writeFileSync(join(crate, 'tests/fixtures/chromium-world.json'), JSON.stringify({ cases }, null, 1));
console.log(`world cases: ${cases.length}`);
