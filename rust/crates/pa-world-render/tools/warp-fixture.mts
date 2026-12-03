// Golden fixture for the warp curves and the derived helmet colours of the Phaser client.
// Run from server/:
//   node --import tsx --import ../rust/crates/pa-world-render/tools/phaser-stub.mjs \
//     ../rust/crates/pa-world-render/tools/warp-fixture.mts > ../rust/crates/pa-world-render/tools/fixtures/warp.json
import { warpBandScrollX, warpBandScrollY, warpBodyAlpha, warpBodyTransform, warpOverlayAlpha } from '../../../../client/src/render/warpFx.ts';
import { derivedHelmet } from '../../../../client/src/render/helmetArt.ts';

const styles = ['matrix', 'beam', 'phoenix', 'implode', 'smoke', 'fold', '', 'bogus'];
const warp: unknown[] = [];
for (const style of styles) {
  for (const effect of ['spawn', 'despawn']) {
    for (let ms = 0; ms <= 1200; ms += 23) {
      for (const id of [3, 255, -4]) {
        const ch = { id, warpStyle: style || null, matrixEffect: effect, matrixEffectTimer: ms / 1000 } as never;
        const t = warpBodyTransform(ch);
        warp.push([style, effect, ms / 1000, id, warpBodyAlpha(ch), warpOverlayAlpha(ch), t.scaleX, t.scaleY, t.angle, t.darken]);
      }
    }
  }
}
const bands: unknown[] = [];
for (let p = 0; p <= 1; p += 0.125) for (const h of [32, 64]) bands.push([p, h, warpBandScrollY(p, h, 28), warpBandScrollY(p, h, 40)]);
const scrollX: unknown[] = [];
for (const id of [0, 1, 3, -5, 1000001, -77]) for (const w of [16, 32]) scrollX.push([id, w, warpBandScrollX(id, w)]);
const rnd = (seed: number) => () => ((seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff);
const helmets: unknown[] = [];
const palette = ['#c51a1b', '#112233', '#f1efec', '#5aa348', ''];
for (let n = 0; n < 40; n++) {
  const r = rnd(n + 1);
  const h = 4 + Math.floor(r() * 30);
  const w = 4 + Math.floor(r() * 12);
  const grid = Array.from({ length: h }, (_, y) => Array.from({ length: w }, () => (y < 2 ? '' : palette[Math.floor(r() * palette.length)])));
  const d = derivedHelmet(`skin${n}`, grid);
  helmets.push([grid, d.shell, d.trim]);
}
console.log(JSON.stringify({ warp, bands, scrollX, helmets }));
