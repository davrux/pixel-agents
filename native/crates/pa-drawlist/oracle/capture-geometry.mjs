// Geometry oracle for pa-drawlist: what the TypeScript client (Phaser 4.2.1, the real client build served
// by an isolated server) submits to its WebGL batch, per scene, camera and clock.
//
//   native/crates/pa-drawlist/oracle/capture.sh            (starts the isolated server, runs this)
//   PA_PORT=2732 node capture-geometry.mjs [scene-name ...]
//
// How it pins what the client cannot pin by itself (render.md 8.3 wants a clock and a camera hook, the
// client has neither):
//   * The built main bundle is patched in flight (Playwright route) in ONE place: `callbacks:{postBoot:X}`
//     becomes a postBoot that also stores the game on `window.__game`. Nothing else of the client is touched,
//     and no file in client/ is edited.
//   * Frames are stepped by hand: `game.loop.stop()`, then `game.step(T, dt)` with the scene's own clock `T`
//     (Phaser's `scene.time.now`, the one furniture, the sip loop, scuffle clouds, skid marks and
//     televisions read). The camera is set through the scene's own `cameras.main` (follow off).
//   * `PhaserRenderer`'s RenderSource (`scene.view.state`) is replaced by a SCRIPTED one for the scenes that
//     need a pose grid, a pet, a warp or a kart. Those are the very objects the renderer reads, and they are
//     written into the capture so the Rust side feeds the same values to its SceneView.
//   * The geometry is read where Phaser hands the quad to the GPU: `BatchHandlerQuad.batch` and
//     `BatchHandlerTileSprite.batch`, wrapped to append (texture identity, texture rect, the four screen
//     corners AFTER the camera matrix and roundPixels, tint bytes). The display-list child being rendered is
//     known through a proxy on the list ListCompositor iterates, which gives each quad its game object's
//     depth, type and texture key (for diagnostics and for grouping equal-depth runs).
//   * A texture is identified by what is IN the rectangle, not by where: `sig()` hashes the alpha class of
//     every pixel (0 / partial / 255) and the RGB of the opaque ones. Runtime atlas pages and the Rust atlas
//     pack in different places; this is what both sides can agree on.
import { createRequire } from 'node:module';
import { readdirSync, existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

import { SCENES } from './scenes.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const crate = resolve(here, '..');
const require = createRequire(join(crate, '../../target/tools/playwright/package.json'));
const { chromium } = require('playwright-core');

const PORT = Number(process.env.PA_PORT ?? 2732);
const ORIGIN = `http://127.0.0.1:${PORT}`;
const ADMIN = process.env.PIXEL_ADMIN_TOKEN ?? 'nativetest12';
if (!/^\d+$/.test(String(PORT)) || ORIGIN.includes('uponu.com')) throw new Error('refusing: not an isolated origin');
const OUT = join(crate, 'tests/fixtures/geometry');
mkdirSync(OUT, { recursive: true });

function findChromium() {
  if (process.env.PA_CHROMIUM) return process.env.PA_CHROMIUM;
  const root = join(homedir(), '.cache/ms-playwright');
  const dirs = existsSync(root) ? readdirSync(root).filter((d) => d.startsWith('chromium_headless_shell-')).sort() : [];
  for (const d of dirs.reverse()) {
    const p = join(root, d, 'chrome-headless-shell-linux64/chrome-headless-shell');
    if (existsSync(p)) return p;
  }
  return undefined;
}

const user = { username: 'geomuser', password: 'geomuser-pw12345' };
const r = await fetch(`${ORIGIN}/desktop/token`, {
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ ...user, token: ADMIN }),
});
if (!r.ok) throw new Error(`account: ${r.status} ${await r.text()}`);

const browser = await chromium.launch({
  executablePath: findChromium(),
  headless: true,
  args: ['--disable-gpu', '--use-gl=swiftshader', '--enable-unsafe-swiftshader', '--force-device-scale-factor=1', '--hide-scrollbars', '--mute-audio', '--font-render-hinting=none'],
});
const ctx = await browser.newContext({ viewport: { width: 1400, height: 812 }, deviceScaleFactor: 1 });
await ctx.request.post(`${ORIGIN}/login`, { form: user, maxRedirects: 0 });

// ---- the page side ---------------------------------------------------------------------------------------
// Everything below runs inside the page. It is one function so the harness can inject it as a string.
function pageSide() {
  const W = window;
  const game = W.__game;
  const scene = game.scene.getScenes(false).find((s) => s.view) ?? game.scene.scenes[0];
  const view = scene.view;
  const gl = game.renderer;
  const rn = gl.renderNodes;

  // ---- the quad log ---------------------------------------------------------------------------------------
  let cur = null;
  const log = [];
  let logging = false;
  const scratch = document.createElement('canvas');
  const sctx = scratch.getContext('2d', { willReadFrequently: true });
  const sigCache = new Map();
  const texIds = new WeakMap();
  let texNext = 1;
  function sig(glTex, x, y, w, h) {
    let id = texIds.get(glTex);
    if (!id) texIds.set(glTex, (id = texNext++));
    const key = `${id}:${x},${y},${w},${h}`;
    const hit = sigCache.get(key);
    if (hit) return hit;
    let out = 'n/a';
    try {
      const src = glTex.pixels ?? glTex.source;
      scratch.width = Math.max(1, w);
      scratch.height = Math.max(1, h);
      sctx.clearRect(0, 0, w, h);
      sctx.drawImage(src, x, y, w, h, 0, 0, w, h);
      const d = sctx.getImageData(0, 0, w, h).data;
      let hash = 0x811c9dc5;
      const mix = (b) => {
        hash ^= b;
        hash = Math.imul(hash, 0x01000193) >>> 0;
      };
      mix(w & 255); mix(w >> 8); mix(h & 255); mix(h >> 8);
      let opaque = 0, white = 0;
      for (let i = 0; i < d.length; i += 4) {
        if (d[i] === 255 && d[i + 1] === 255 && d[i + 2] === 255 && d[i + 3] === 255) white++;
        const a = d[i + 3];
        if (a === 0) mix(0);
        else if (a === 255) { mix(255); mix(d[i]); mix(d[i + 1]); mix(d[i + 2]); opaque++; }
        else mix(1);
      }
      // A uniform opaque white picture is "the solid" whatever its size: Phaser's `__WHITE` is 4x4.
      out = white === w * h ? 'solid' : `${hash.toString(16)}:${w}x${h}:${opaque}`;
    } catch (e) {
      out = `err:${String(e).slice(0, 40)}`;
    }
    sigCache.set(key, out);
    return out;
  }
  // Phaser packs a tint as a << 24 | r << 16 | g << 8 | b: red is the THIRD byte from the low end.
  const bytes = (c) => [(c >>> 16) & 255, (c >>> 8) & 255, c & 255, c >>> 24];
  function record(kind, glTex, x0, y0, x1, y1, x2, y2, x3, y3, tx, ty, tw, th, tintTL, extra) {
    if (!logging) return;
    const w = glTex.width, h = glTex.height;
    // Phaser's frame uvs are bottom-up (v0 = 1 - y/h): the vertex the batch calls "top-left" samples image
    // row (1 - v) * h. `r` is the rectangle of the image the quad shows, `fx`/`fy` say whether the picture is
    // mirrored in the quad relative to the unflipped sprite (u runs backwards / v runs forwards).
    const ux0 = tx * w, ux1 = (tx + tw) * w;
    const iy0 = (1 - ty) * h, iy1 = (1 - ty - th) * h;
    const rx = Math.round(Math.min(ux0, ux1)), ry = Math.round(Math.min(iy0, iy1));
    const rw = Math.round(Math.abs(ux1 - ux0)), rh = Math.round(Math.abs(iy1 - iy0));
    const t = bytes(tintTL);
    const quad = {
      k: kind,
      o: cur?.type ?? '?',
      key: cur?.texture?.key ?? '?',
      fr: cur?.frame?.name ?? '?',
      d: cur ? Math.round((cur.depth ?? 0) * 1e6) / 1e6 : null,
      // Screen corners in the order TL, TR, BR, BL (Phaser hands TL, BL, TR, BR).
      q: [x0, y0, x2, y2, x3, y3, x1, y1].map((v) => Math.round(v * 1000) / 1000),
      r: [rx, ry, rw, rh],
      fx: tw < 0, fy: th > 0,
      tint: [t[0], t[1], t[2]], a: t[3],
      sig: kind === 'quad' ? sig(glTex, rx, ry, rw, rh) : `tile:${w}x${h}`,
    };
    if (extra) quad.uv = extra;
    log.push(quad);
  }
  const Q = rn.getNode('BatchHandlerQuad');
  const T = rn.getNode('BatchHandlerTileSprite');
  const origQ = Q.batch, origT = T.batch;
  Q.batch = function (ctx, glTex, x0, y0, x1, y1, x2, y2, x3, y3, tx, ty, tw, th, tm, tTL, ...rest) {
    record('quad', glTex, x0, y0, x1, y1, x2, y2, x3, y3, tx, ty, tw, th, tTL);
    return origQ.call(this, ctx, glTex, x0, y0, x1, y1, x2, y2, x3, y3, tx, ty, tw, th, tm, tTL, ...rest);
  };
  T.batch = function (ctx, glTex, x0, y0, x1, y1, x2, y2, x3, y3, tx, ty, tw, th, tm, tTL, tBL, tTR, tBR, ro, u0, v0, u1, v1, u2, v2, u3, v3, ...rest) {
    record('tile', glTex, x0, y0, x1, y1, x2, y2, x3, y3, tx, ty, tw, th, tTL, [u0, v0, u1, v1, u2, v2, u3, v3].map((v) => Math.round(v * 1e4) / 1e4));
    return origT.call(this, ctx, glTex, x0, y0, x1, y1, x2, y2, x3, y3, tx, ty, tw, th, tm, tTL, tBL, tTR, tBR, ro, u0, v0, u1, v1, u2, v2, u3, v3, ...rest);
  };
  // Which game object is being rendered: the list ListCompositor walks is wrapped in a proxy.
  const LC = rn.getNode('ListCompositor');
  const origRun = LC.run;
  LC.run = function (dc, children, ...rest) {
    const p = new Proxy(children, {
      get(t, k) {
        if (typeof k === 'string' && k.length && k.charCodeAt(0) >= 48 && k.charCodeAt(0) <= 57) cur = t[k];
        return t[k];
      },
    });
    return origRun.call(this, dc, p, ...rest);
  };

  // ---- stepping ---------------------------------------------------------------------------------------------
  game.loop.stop();
  scene.cameraFollowEnabled = false;
  scene.sceneBusy = () => true; // every step runs the full update: the idle gate would skip the draw
  const realState = view.state;
  const api = {
    scripted: null,
    realSource: realState,
    baseLayout() { return JSON.parse(JSON.stringify(realState.getLayout())); },
    /** Replaces the map the way the \`layoutLoaded\` handler does: the engine rebuilds, then the scene redraws. */
    setLayout(json) {
      scene.os.rebuildFromLayout(JSON.parse(JSON.stringify(json)));
      scene.onLayout(scene.os.getLayout());
    },
    setScript(s) {
      if (!s) {
        view.state = realState;
        return;
      }
      view.state = {
        getLayout: () => realState.getLayout(),
        get tileMap() { return realState.tileMap; },
        get furniture() { return realState.furniture; },
        getCharacters: () => s.chars ?? [],
        getPets: () => s.pets ?? [],
        getKarts: () => s.karts ?? [],
        getSlicks: () => s.slicks ?? [],
      };
    },
    /** One full frame at scene time `now`, camera centred on (cx, cy) at `zoom`. */
    frame(now, cam, capture) {
      const c = scene.cameras.main;
      scene.baseZoom = cam.zoom;
      scene.driveZoom = 1;
      scene.applyZoom();
      if (cam.scrollX !== undefined) { c.scrollX = cam.scrollX; c.scrollY = cam.scrollY; }
      else c.centerOn(cam.cx, cam.cy);
      logging = !!capture;
      log.length = 0;
      game.step(now, 1000 / 60);
      logging = false;
      return log.slice();
    },
    camera() {
      const c = scene.cameras.main;
      const v = c.worldView;
      return { scrollX: c.scrollX, scrollY: c.scrollY, zoom: c.zoom, width: c.width, height: c.height, worldView: [v.x, v.y, v.width, v.height], midX: c.midPoint?.x, midY: c.midPoint?.y };
    },
    layoutSize() {
      const l = realState.getLayout();
      return { cols: l.cols, rows: l.rows, tile: 16 };
    },
    // Off: every static is submitted (render.md 8.3 scene o). On again: the box table is restored and the quantised
    // key forgotten, so the next update recomputes the visible set exactly as after a buildStatic.
    cull(on) {
      if (on) {
        if (view.__box) view.staticBox = view.__box;
        view.__box = null;
        view.culledView = '';
      } else {
        if (view.staticBox) view.__box = view.staticBox;
        view.staticBox = null;
        for (const o of view.statics) o.setVisible(true);
      }
    },
    drawn() { return view.drawnStatics(); },
    // The pieces switched on, as indices into the layout's furniture list: placement uids are minted per import,
    // so the Rust side (which loads another import of the same map) maps indices to its own uids.
    on() {
      const on = new Set(scene.room?.state?.furnitureOn ?? []);
      const idx = [];
      realState.getLayout().furniture.forEach((f, i) => { if (on.has(f.uid)) idx.push(i); });
      return idx;
    },
    time() { return scene.time.now; },
    player() {
      const me = scene.myPlayerId !== null ? scene.characters.get(scene.myPlayerId) : null;
      return me ? { x: me.x, y: me.y } : null;
    },
    /** Gives the first television on the map a picture of ours: `fetchPicture` is the layer's injected seam. */
    async setTv(spec) {
      const targets = scene.tvTargets();
      if (!targets.length) throw new Error('this map has no television');
      const cols = spec.frames;
      const c = document.createElement('canvas');
      c.width = spec.frameW * cols;
      c.height = spec.frameH;
      const cx = c.getContext('2d');
      const img = cx.createImageData(c.width, c.height);
      for (let f = 0; f < cols; f++) {
        for (let y = 0; y < spec.frameH; y++) {
          for (let x = 0; x < spec.frameW; x++) {
            const i = (y * c.width + f * spec.frameW + x) * 4;
            img.data[i] = 40 + 80 * f;
            img.data[i + 1] = Math.floor((x * 255) / Math.max(1, spec.frameW - 1));
            img.data[i + 2] = Math.floor((y * 255) / Math.max(1, spec.frameH - 1));
            img.data[i + 3] = 255;
          }
        }
      }
      cx.putImageData(img, 0, 0);
      const blob = await new Promise((r) => c.toBlob(r, 'image/png'));
      const bytes = new Uint8Array(await blob.arrayBuffer());
      let bin = '';
      for (const b of bytes) bin += String.fromCharCode(b);
      scene.tvLayer.fetchPicture = async () => blob;
      scene.tvShowing = new Map([[targets[0].key, { src: spec.src, frameW: spec.frameW, frameH: spec.frameH, delays: spec.delays }]]);
      scene.tvDirty = true;
      return { target: targets[0], png: btoa(bin) };
    },
    tvShown() { return scene.tvLayer.shown.size; },
    clearTv() { scene.tvShowing = new Map(); scene.tvDirty = true; },
    tvLayer: () => scene.tvLayer,
    scene() { return scene; },
    game() { return game; },
  };
  W.__geom = api;
  return true;
}

// ---- one scene ---------------------------------------------------------------------------------------------
async function open(zone) {
  const page = await ctx.newPage();
  page.on('pageerror', (e) => console.error(`[page ${zone}] ${e.message}`));
  await page.route('**/assets/main-*.js', async (route) => {
    const res = await route.fetch();
    let body = await res.text();
    const before = body;
    body = body.replace(/callbacks:\{postBoot:(\w+)\}/, 'callbacks:{postBoot:(g)=>{window.__game=g;return $1(g)}}');
    if (body === before) console.error('!!! the postBoot hook did not apply: the bundle changed shape');
    await route.fulfill({ response: res, body, headers: { ...res.headers(), 'content-length': undefined } });
  });
  await page.goto(`${ORIGIN}/?zone=${zone}`);
  await page.waitForFunction(() => window.__game?.scene?.scenes?.[0]?.view && window.__game.scene.scenes[0].loading === null, null, { timeout: 60000 });
  await page.waitForTimeout(6000); // the arrival warp, the first patches
  await page.evaluate(pageSide);
  // Only the world canvas: the DOM chrome (name labels, bubbles, HUD) is not what this oracle is about.
  await page.addStyleTag({ content: '*:not(canvas):not(:has(canvas)):not(html):not(body):not(head):not(head *){visibility:hidden !important}' });
  return page;
}

const want = process.argv.slice(2);
const pages = new Map();
const summary = [];
for (const sc of SCENES) {
  if (want.length && !want.includes(sc.name)) continue;
  // A scene that swaps the map gets a page of its own: Phaser's display list keeps the history of every depth sort,
  // so equal-depth pieces come out in another order after a swap and back (DEV-23), and the scenes after it
  // would no longer be a first load.
  const pageKey = sc.mutate ? `${sc.zone}#${sc.name}` : sc.zone;
  let page = pages.get(pageKey);
  if (!page) {
    page = await open(sc.zone);
    pages.set(pageKey, page);
  }
  const captures = [];
  const base = sc.mutate ? await page.evaluate(() => window.__geom.baseLayout()) : null;
  const layout = base ? sc.mutate(base) : null;
  if (layout) await page.evaluate((l) => window.__geom.setLayout(l), layout);
  let tvDoc = null;
  if (sc.tv) {
    tvDoc = await page.evaluate((spec) => window.__geom.setTv(spec), sc.tv);
    tvDoc.spec = sc.tv;
    tvDoc.start = sc.tvStart;
    // One un-captured frame at the picture's own start: the layer takes `scene.time.now` as the moment it
    // first draws, and the picture arrives asynchronously after this step.
    await page.evaluate((t) => window.__geom.frame(t, { zoom: 1.5, cx: 0, cy: 0 }, false), sc.tvStart);
    await page.waitForFunction(() => window.__geom.tvShown() > 0, null, { timeout: 10000 });
  }
  for (const shot of sc.shots(await page.evaluate(() => window.__geom.layoutSize()))) {
    const res = await page.evaluate(
      async ({ script, shot }) => {
        const g = window.__geom;
        g.setScript(script);
        if (shot.cullOff) g.cull(false);
        // Settle: the cull and the camera's worldView lag one frame (see PhaserRenderer.cullStatics).
        if (shot.settle !== false) {
          g.frame(shot.now - 32, shot.cam, false);
          g.frame(shot.now - 16, shot.cam, false);
        } else {
          // A scene whose clock matters (the television's first draw): settle on the SAME instant instead.
          g.frame(shot.now, shot.cam, false);
        }
        const quads = g.frame(shot.now, shot.cam, true);
        const out = { camera: g.camera(), quads, drawn: g.drawn(), player: g.player(), on: g.on() };
        if (shot.cullOff) g.cull(true);
        return out;
      },
      { script: sc.script ?? null, shot },
    );
    if (shot.png) {
      // The canvas still holds the frame the capture step just drew: nothing has stepped since.
      const bytes = await page.screenshot({ type: 'png' });
      writeFileSync(join(OUT, `${sc.name}.${shot.name}.png`), bytes);
      res.png = `${sc.name}.${shot.name}.png`;
    }
    captures.push({ name: shot.name, now: shot.now, settle: shot.settle !== false, cullOff: !!shot.cullOff, requested: shot.cam, ...res });
    // Plain-text feedback so a long run is not silent.
    console.log(`${sc.name}/${shot.name}: ${res.quads.length} quads, cull ${res.drawn.drawn}/${res.drawn.total}`);
  }
  if (layout) await page.evaluate((l) => window.__geom.setLayout(l), base); // leave the page as it was found
  if (sc.tv) await page.evaluate(() => { window.__geom.clearTv(); window.__geom.frame(1, { zoom: 1.5, cx: 0, cy: 0 }, false); });
  const doc = { scene: sc.name, zone: sc.zone, note: sc.note ?? '', layout, tv: tvDoc, script: sc.script ?? null, viewport: { width: 1400, height: 812 }, captures };
  writeFileSync(join(OUT, `${sc.name}.json.gz`), gzipSync(JSON.stringify(doc)));
  summary.push(`${sc.name}: ${captures.map((c) => c.quads.length).join(', ')}`);
  // Leave the world as the page found it for the next scene.
  await page.evaluate(() => window.__geom.setScript(null));
  if (sc.mutate) {
    await page.close();
    pages.delete(pageKey);
  }
}
await browser.close();
console.log(summary.join('\n'));
