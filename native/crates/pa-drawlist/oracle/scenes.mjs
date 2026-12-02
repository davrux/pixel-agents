// The scenes of render.md 8.3, as data. Each scene names a zone of the isolated server (the bundled maps
// uponu, monza and raceway), an optional SCRIPT (the objects the renderer reads as its characters, pets, karts
// and slicks) and a list of shots: scene clock, camera, and whether the cull is forced off.
//
// The script is written into the capture next to the geometry, so the Rust side builds its SceneView from the
// same numbers and nothing is read back out of the pictures.
//
// Letters follow render.md 8.3: (a) empty zone, (b) every furniture animation group, (c) rotated / mirrored /
// resized furniture, (d) decals in all 8 orientations, (e) every wall class, (f) character x pose x direction
// grid, (g) pets, (h) scuffles, (i) warps, (j) markers, (k) karts, skid marks, slicks, (l) television,
// (m) text labels, (n) placed image, (o) cull off. What a bundled map does not contain (c, the parts of d and e
// it does not paint, a four-family / angled label) is listed in native/docs/OPEN.md rather than invented.

const ZOOMS = [1, 1.5, 2];
const WARP_STYLES = [
  ['matrix', 0.7],
  ['beam', 0.8],
  ['phoenix', 1.0],
  ['implode', 0.65],
  ['smoke', 0.55],
  ['fold', 0.45],
];

/** A camera whose view is centred on (cx, cy) with WHOLE scroll values: on a 1400x812 viewport that puts every
 *  vertex of an unsnapped quad on a pixel boundary at zoom 1 and 2, so a pixel comparison has no ties to decide. */
const camAt = (zoom, cx, cy) => ({ zoom, scrollX: Math.round(cx - 700), scrollY: Math.round(cy - 406) });

/** A centre on the map: where the follow camera would stand with nobody to follow. */
const mid = (l) => ({ cx: (l.cols * l.tile) / 2, cy: (l.rows * l.tile) / 2 });

/** A character record as the renderer reads it. */
const ch = (id, x, y, o = {}) => ({
  id, x, y,
  dir: 0, state: 'idle', pose: 'idle', frame: 0, skin: 'char_0',
  matrixEffect: null, matrixEffectTimer: 0, warpStyle: '',
  afk: false, helmet: '', bubbleType: null, bubbleTimer: 0,
  ...o,
});

const pet = (id, x, y, o = {}) => ({
  id, x, y,
  kind: 'dog', variant: 0, state: 'idle', dir: 0, frame: 0,
  effect: null, effectTimer: 0, restLift: 0, scufflePartnerId: 0,
  ...o,
});

const shots = (zooms, centre, nows = [1000]) => zooms.flatMap((z) => nows.map((now) => ({ name: `z${z}-t${now}`, now, png: true, cam: { zoom: z, ...centre } })));

// ---- (f) the pose grid ----------------------------------------------------------------------------------------
function poseGrid() {
  const chars = [];
  let id = 1;
  const poses = [
    ['idle', 'idle'],
    ['walk', 'walk'],
    ['typing', 'type'],
    ['reading', 'type'],
    ['coffee', 'idle'],
    ['drink', 'idle'],
    ['sit', 'sit'],
  ];
  let row = 0;
  for (const skin of ['char_0', 'char_3', 'char_6']) {
    for (const [pose, state] of poses) {
      for (let dir = 0; dir < 4; dir++) {
        for (const frame of [0, 1, 2]) {
          chars.push(ch(id++, 60 + (dir * 3 + frame) * 26, 120 + row * 38, { skin, pose, state, dir, frame }));
        }
      }
      row++;
    }
  }
  return { chars, pets: [], karts: [], slicks: [] };
}

// ---- (j) markers, bubbles ---------------------------------------------------------------------------------------
function markers() {
  const chars = [];
  let id = 1;
  let x = 80;
  for (const skin of ['char_0', 'char_6']) {
    for (const [pose, afk] of [['idle', false], ['coffee', false], ['drink', false], ['idle', true], ['coffee', true], ['drink', true]]) {
      chars.push(ch(id++, x, 300, { skin, pose, afk, frame: 1 }));
      x += 70;
    }
  }
  // Bubbles: permission, waiting at full alpha and mid fade, standing and sitting.
  x = 80;
  for (const [bubbleType, bubbleTimer, state, pose] of [
    ['permission', 0, 'idle', 'idle'],
    ['waiting', 5, 'idle', 'idle'],
    ['waiting', 0.25, 'idle', 'idle'],
    ['permission', 0, 'type', 'typing'],
    ['waiting', 0.1, 'type', 'typing'],
  ]) {
    chars.push(ch(id++, x, 420, { skin: 'char_0', bubbleType, bubbleTimer, state, pose }));
    chars.push(ch(id++, x + 30, 420, { skin: 'char_6', bubbleType, bubbleTimer, state, pose }));
    x += 80;
  }
  return { chars, pets: [], karts: [], slicks: [] };
}

// ---- (g) pets -------------------------------------------------------------------------------------------------
function pets() {
  const out = [];
  let id = 1;
  let row = 0;
  for (const kind of ['dog', 'cat', 'bird']) {
    for (const variant of [0, 1]) {
      for (const state of ['idle', 'wander', 'sit', 'drink', 'feed', 'talk', 'win', 'lose']) {
        for (const dir of [0, 1, 2, 3]) {
          out.push(pet(id++, 60 + dir * 24 + (['idle', 'wander', 'sit', 'drink', 'feed', 'talk', 'win', 'lose'].indexOf(state)) * 100, 120 + row * 22, { kind, variant, state, dir, frame: dir % 3, restLift: state === 'sit' && dir === 1 ? 6 : 0 }));
        }
      }
      row++;
    }
  }
  // Spawn and despawn at four alphas, by effect and by state.
  let x = 60;
  for (const [effect, t] of [['spawn', 0], ['spawn', 0.2], ['spawn', 0.4], ['spawn', 5], ['despawn', 0], ['despawn', 0.2], ['despawn', 0.4], ['despawn', 5]]) {
    out.push(pet(id++, x, 120 + row * 22, { kind: 'cat', effect, effectTimer: t }));
    x += 24;
  }
  row++;
  x = 60;
  for (const t of [0, 0.2, 0.4, 5]) {
    out.push(pet(id++, x, 120 + row * 22, { kind: 'bird', state: 'despawn', effectTimer: t }));
    x += 24;
  }
  return { chars: [], pets: out, karts: [], slicks: [] };
}

// ---- (h) scuffles ------------------------------------------------------------------------------------------------
function scuffles() {
  const p = [];
  // Three clouds, one per pairing of the ring, at the four frames of the cloud.
  p.push(pet(1, 200, 300, { kind: 'dog', state: 'scuffle', scufflePartnerId: 2 }));
  p.push(pet(2, 214, 306, { kind: 'cat', state: 'scuffle', scufflePartnerId: 1 }));
  p.push(pet(3, 400, 300, { kind: 'cat', state: 'scuffle', scufflePartnerId: 4 }));
  p.push(pet(4, 412, 296, { kind: 'bird', state: 'scuffle', scufflePartnerId: 3 }));
  p.push(pet(5, 600, 300, { kind: 'bird', state: 'scuffle', scufflePartnerId: 6, variant: 1 }));
  p.push(pet(6, 612, 312, { kind: 'dog', state: 'scuffle', scufflePartnerId: 5, variant: 1 }));
  // A half-arrived pair: only one end names the other, so nothing is hidden and no cloud is drawn.
  p.push(pet(7, 200, 400, { kind: 'dog', state: 'scuffle', scufflePartnerId: 8 }));
  p.push(pet(8, 214, 400, { kind: 'cat', state: 'scuffle', scufflePartnerId: 0 }));
  // A third animal in the cloud's way: it is not hidden.
  p.push(pet(9, 208, 304, { kind: 'bird', state: 'idle' }));
  // The beat: winner and loser, with a lifted one.
  p.push(pet(10, 200, 500, { kind: 'dog', state: 'win' }));
  p.push(pet(11, 230, 500, { kind: 'cat', state: 'lose' }));
  p.push(pet(12, 260, 500, { kind: 'bird', state: 'win', restLift: 4 }));
  p.push(pet(13, 290, 500, { kind: 'dog', state: 'lose', variant: 1 }));
  return { chars: [], pets: p, karts: [], slicks: [] };
}

// ---- (i) warps -------------------------------------------------------------------------------------------------
function warps() {
  const chars = [];
  let id = 1;
  let row = 0;
  for (const [style, dur] of WARP_STYLES) {
    for (const effect of ['spawn', 'despawn']) {
      let col = 0;
      for (const p of [0, 0.25, 0.5, 0.75, 1]) {
        for (const [i, skin] of ['char_0', 'char_6'].entries()) {
          chars.push(ch(id++, 70 + col * 64 + i * 28, 100 + row * 46, {
            skin, matrixEffect: effect, matrixEffectTimer: p * dur, warpStyle: style, bubbleType: 'permission', afk: true, pose: 'coffee',
          }));
        }
        col++;
      }
      row++;
    }
  }
  // Unknown and empty styles fall back to the default; a timer past the end clamps.
  for (const [i, ws] of ['', 'nonsense', 'matrix'].entries()) {
    chars.push(ch(id++, 70 + i * 40, 100 + row * 46, { matrixEffect: 'spawn', matrixEffectTimer: 0.3, warpStyle: ws }));
  }
  chars.push(ch(id++, 250, 100 + row * 46, { matrixEffect: 'despawn', matrixEffectTimer: 9, warpStyle: 'beam' }));
  return { chars, pets: [], karts: [], slicks: [] };
}

// ---- (k) karts -------------------------------------------------------------------------------------------------
function karts(cx, cy) {
  const k = [];
  const c = [];
  for (let i = 0; i < 8; i++) {
    const x = cx - 150 + (i % 4) * 90;
    const y = cy - 60 + Math.floor(i / 4) * 80;
    const heading = (i * Math.PI) / 4;
    k.push({ id: 100 + i, x, y, tx: x, ty: y, heading, drawHeading: heading, driverId: i < 6 ? 200 + i : 0, sliding: i % 2 === 1, art: i });
    if (i < 6) c.push(ch(200 + i, x, y, { skin: i % 2 ? 'char_6' : 'char_1', helmet: ['', 'cherry-plain', 'midnight-stripe', 'moss-spots', 'sun-halves', 'amber-twin'][i], dir: i % 4 }));
  }
  // A walker standing beside the field.
  c.push(ch(300, cx - 200, cy, { skin: 'char_2' }));
  return { chars: c, pets: [], karts: k, slicks: [] };
}

// ---- (c, d, e): the same map with pieces the bundled ones do not use ---------------------------------------------------
// Every number here is written into the capture with the mutated layout, which the Rust side parses as it would a
// `layoutLoaded`. Only catalog ids, decals and sets the map already uses are named, so no extra art is needed.
function mutateUponu(l) {
  const out = JSON.parse(JSON.stringify(l));
  const cols = out.cols;
  let n = 0;
  const place = (id, col, row, o = {}) => out.furniture.push({ uid: `synth_${n++}`, id, col, row, zOffset: 0, ...o });
  // (c) quarter turns, a free angle, mirrors, resized pieces, opacity, stacking.
  [0, 90, 180, 270, 37].forEach((angle, i) => place('METRO_RUG_03', 2 + i * 6, 2, angle ? { angle } : {}));
  [[0, {}], [90, { angle: 90 }], [180, { angle: 180 }], [270, { angle: 270 }], [37, { angle: 37 }], [0, { flippedHorizontally: true }], [0, { flippedVertically: true }], [90, { angle: 90, flippedHorizontally: true }], [270, { angle: 270, flippedVertically: true, flippedHorizontally: true }]]
    .forEach(([, o], i) => place('WOODEN_CHAIR_SIDE', 2 + i * 3, 9, o));
  [{ width: 16, height: 16 }, { width: 48, height: 48 }, { width: 32, height: 16 }, { width: 16, height: 32 }, { opacity: 0.5 }, { opacity: 0.2, flippedHorizontally: true }, { zOffset: 1 }, { zOffset: -1 }, { width: 40, height: 24, angle: 90 }]
    .forEach((o, i) => place('MONITOR', 2 + i * 4, 13, o));
  [{ angle: 90 }, { angle: 180 }, { angle: 270, flippedHorizontally: true }, {}].forEach((o, i) => place('TALKING_WHALE', 2 + i * 5, 17, o));
  [{ angle: 90 }, { flippedHorizontally: true }, { angle: 180, flippedVertically: true }].forEach((o, i) => place('FLAG_1', 30 + i * 3, 17, o));
  [{ angle: 90 }, { angle: 270 }, { angle: 37 }, {}].forEach((o, i) => place('GOLDFISH_BOWL_1', 30 + i * 3, 21, o));
  // (d) decals in all eight orientations, flat and standing, and ground cells in all sixteen masks.
  out.decals = out.decals ?? [];
  for (let m = 0; m < 8; m++) {
    const f = { flippedHorizontally: !!(m & 1), flippedVertically: !!(m & 2), flippedDiagonally: !!(m & 4) };
    out.decals.push({ id: 'OW_9_11', col: 2 + m * 2, row: 22, ...f });
    out.decals.push({ id: 'OW_10_12', col: 2 + m * 2, row: 24, occludes: true, ...f });
  }
  if (!out.tileFlip) out.tileFlip = new Array(out.tiles.length).fill(0);
  for (let m = 0; m < 16; m++) out.tileFlip[28 * cols + 2 + m] = m;
  // (e) walls: a room with a T inside it (derived junction pieces), forced pieces and faces.
  const w = out.walls;
  const v = (r, c) => { w.vertical[r * (cols + 1) + c] = true; };
  const h = (r, c) => { w.horizontal[r * cols + c] = true; };
  for (let c = 30; c < 41; c++) { h(32, c); h(38, c); }
  for (let r = 32; r < 38; r++) { v(r, 30); v(r, 41); }
  for (let r = 32; r < 36; r++) v(r, 35);
  for (let c = 35; c < 41; c++) h(35, c);
  const lp = (r, c) => r * (cols + 1) + c;
  for (let k = 0; k < 15; k++) {
    w.latticeSet[lp(41, 30 + k)] = 0;
    w.latticePiece[lp(41, 30 + k)] = k + 1;
    w.latticeColor[lp(41, 30 + k)] = k % 3 === 0 ? 1 : null;
  }
  for (let c = 30; c < 41; c++) {
    w.faces.piece[31 * cols + c] = [16, 17, 24, 25][c % 4];
    w.faces.set[31 * cols + c] = 0;
    w.faces.color[31 * cols + c] = c % 2 ? 1 : null;
  }
  // (n) placed images: turned, mirrored, translucent. (m) labels of the default family, sized, coloured and turned.
  out.images = out.images ?? [];
  [{}, { angle: 30 }, { angle: 90 }, { flippedHorizontally: true }, { flippedVertically: true }, { opacity: 0.5 }, { angle: 200, flippedHorizontally: true, opacity: 0.7 }]
    .forEach((o, i) => out.images.push({ uid: `synth_img_${i}`, x: 40 + (i % 4) * 230, y: 300 + Math.floor(i / 4) * 120, width: 200, height: 37, imageId: 'uponu', src: 'png/src/images/uponu.png', ...o }));
  out.texts = out.texts ?? [];
  [{ text: 'Hello', fontSize: 8 }, { text: 'Big Sign', fontSize: 24, color: '#ffcc00' }, { text: 'Turned', fontSize: 16, color: '#88ccff', angle: 30 }, { text: 'Sideways', fontSize: 12, angle: 90 }, { text: 'Upside', fontSize: 12, angle: 180, color: '#ff8888' }, { text: 'Tiny', fontSize: 6 }, { text: 'AaBbÄöÜß 123', fontSize: 14, color: '#aaffaa' }]
    .forEach((o, i) => out.texts.push({ uid: `synth_text_${i}`, x: 60 + i * 120, y: 520, ...o }));
  return out;
}

/** The three families with no bundled font: Chromium resolves them to whatever the machine has. */
function mutateFamilies(l) {
  const out = JSON.parse(JSON.stringify(l));
  out.texts = out.texts ?? [];
  ['monospace', 'sans-serif', 'serif'].forEach((fontFamily, i) => {
    out.texts.push({ uid: `fam_${i}`, x: 100 + i * 200, y: 520, text: 'Meeting room', fontSize: 16, color: '#ffffff', fontFamily });
    out.texts.push({ uid: `fam_a${i}`, x: 100 + i * 200, y: 580, text: 'Angled 42', fontSize: 14, color: '#ffffff', fontFamily, angle: 45 });
  });
  return out;
}

export const SCENES = [
  {
    name: 'uponu-static',
    zone: 'uponu',
    note: '(a, b, d, e, l glass, n) ground, decals, walls, furniture (animation groups at three clocks), placed image, no pawns; (m) the four map labels; (o) cull off',
    script: { chars: [], pets: [], karts: [], slicks: [] },
    shots: (l) => {
      const m = mid(l);
      const out = [];
      for (const z of ZOOMS) {
        for (const now of [100, 1234, 4321]) out.push({ name: `z${z}-t${now}`, now, png: now === 1234, cam: now === 1234 ? camAt(z, m.cx, m.cy) : { zoom: z, ...m } });
        out.push({ name: `z${z}-nw`, now: 100, cam: { zoom: z, cx: 0, cy: 0 } });
        out.push({ name: `z${z}-se`, now: 100, cam: { zoom: z, cx: l.cols * l.tile, cy: l.rows * l.tile } });
      }
      out.push({ name: 'z1.5-cull-off', now: 100, cullOff: true, cam: { zoom: 1.5, ...m } });
      out.push({ name: 'z1.5-nw-cull-off', now: 100, cullOff: true, cam: { zoom: 1.5, cx: 0, cy: 0 } });
      out.push({ name: 'z1-cull-off', now: 100, cullOff: true, cam: { zoom: 1, ...m } });
      return out;
    },
  },
  {
    name: 'uponu-synthetic',
    zone: 'uponu',
    note: '(c) quarter and free turns, mirrors, resized, translucent and stacked furniture; (d) eight decal orientations flat and standing, sixteen ground flip masks; (e) a walled room with a T, forced lattice pieces, faces',
    mutate: mutateUponu,
    script: { chars: [], pets: [], karts: [], slicks: [] },
    shots: () => {
      const out = [];
      for (const z of ZOOMS) {
        for (const [name, cx, cy] of [['north', 280, 220], ['mid', 280, 420], ['walls', 600, 560], ['signs', 460, 420]]) out.push({ name: `z${z}-${name}`, now: 100, png: true, cam: camAt(z, cx, cy) });
      }
      out.push({ name: 'z1.5-north-cull-off', now: 100, cullOff: true, cam: { zoom: 1.5, cx: 280, cy: 220 } });
      // The follow camera's own (half-integer) scroll: this is where a piece drawn at half its art size meets zoom 2.
      out.push({ name: 'z2-north-centred', now: 100, cam: { zoom: 2, scrollX: -420, scrollY: -184.25 } });
      return out;
    },
  },
  {
    name: 'uponu-label-families',
    zone: 'uponu',
    note: '(m) monospace, sans-serif and serif labels: Chromium picks a system font, so only where the string sits and roughly how big it is can be compared',
    mutate: mutateFamilies,
    script: { chars: [], pets: [], karts: [], slicks: [] },
    shots: () => shots([1, 1.5, 2], { cx: 280, cy: 540 }, [100]).map((x) => ({ ...x, png: false })),
  },
  {
    name: 'uponu-poses',
    zone: 'uponu',
    note: '(f) three skins x seven poses x four directions x three frames, sitting and typing offsets, no legacy 3-row sheet (none is bundled)',
    script: poseGrid(),
    shots: () => [1, 1.5, 2].map((z) => ({ name: `z${z}-t1000`, now: 1000, png: true, cam: camAt(z, 220, 440) })),
  },
  {
    name: 'uponu-markers',
    zone: 'uponu',
    note: '(j) markers (coffee, drink, afk, combined), bubbles standing and sitting, at several zooms (marker resolution)',
    script: markers(),
    shots: () => [0.5, 1, 1.5, 2, 3, 4].flatMap((z) => [1000, 1300].map((now) => ({ name: `z${z}-t${now}`, now, cam: { zoom: z, cx: 330, cy: 340 } }))),
  },
  {
    name: 'uponu-pets',
    zone: 'uponu',
    note: '(g) three kinds x two variants x eight states x four directions, rest lift, spawn and despawn alpha',
    script: pets(),
    shots: () => [1, 1.5].map((z) => ({ name: `z${z}-t1000`, now: 1000, png: true, cam: camAt(z, 480, 300) })),
  },
  {
    name: 'uponu-scuffles',
    zone: 'uponu',
    note: '(h) the three pairings of the ring, a half-arrived pair, a bystander, the WIN/LOSE beat; four frames of the cloud',
    script: scuffles(),
    shots: () => [0, 100, 200, 300].map((now) => ({ name: `t${now}`, now: 1000 + now, png: now === 100, cam: camAt(1.5, 400, 400) })),
  },
  {
    name: 'uponu-warps',
    zone: 'uponu',
    note: '(i) the six styles, spawn and despawn, at p = 0, .25, .5, .75, 1, two figure sizes; unknown styles, a timer past the end',
    script: warps(),
    shots: () => [1, 2].map((z) => ({ name: `z${z}-t1000`, now: 1000, png: true, cam: camAt(z, 230, 340) })),
  },
  ...[
    ['wide', { src: '/tv/uponu/x/wide', frameW: 48, frameH: 16, frames: 3, delays: [100, 50, 2000] }],
    ['square', { src: '/tv/uponu/x/square', frameW: 16, frameH: 16, frames: 3, delays: [100, 50, 2000] }],
  ].map(([name, tv]) => ({
    name: `uponu-tv-${name}`,
    zone: 'uponu',
    note: `(l) the television shows a three-frame picture, ${name}: contain-fit over the black backing, LINEAR, frame phase from the clock`,
    script: { chars: [], pets: [], karts: [], slicks: [] },
    tv,
    tvStart: 1000,
    shots: () => {
      const out = [];
      // The first draw is at 1000: frames last 100, 50 and 2000 ms, so the phases below pick each of them and the wrap.
      for (const [i, dt] of [0, 60, 120, 160, 1000, 2140, 2160, 2260, 4400].entries()) {
        out.push({ name: `t${i}-${dt}`, now: 1000 + dt, settle: false, png: name === 'wide' && (i === 1 || i === 4), cam: { zoom: i === 3 ? 2 : 1.5, cx: 400, cy: 200 } });
      }
      return out;
    },
  })),
  {
    name: 'monza-static',
    zone: 'monza',
    note: '(a, d, e, m, n) the circuit: decals, labels, the placed image; (o) cull off',
    script: { chars: [], pets: [], karts: [], slicks: [] },
    shots: (l) => {
      const out = [];
      for (const z of ZOOMS) {
        out.push({ name: `z${z}-mid`, now: 100, cam: { zoom: z, ...mid(l) } });
        out.push({ name: `z${z}-paddock`, now: 100, png: true, cam: camAt(z, 1232, 1456) });
        out.push({ name: `z${z}-logo`, now: 100, cam: { zoom: z, cx: 1044, cy: 1100 } });
        out.push({ name: `z${z}-se`, now: 100, cam: { zoom: z, cx: l.cols * l.tile, cy: l.rows * l.tile } });
      }
      out.push({ name: 'z1.5-paddock-cull-off', now: 100, cullOff: true, cam: { zoom: 1.5, cx: 1232, cy: 1456 } });
      return out;
    },
  },
  {
    name: 'monza-karts',
    zone: 'monza',
    note: '(k) eight karts, six with drivers and helmets, sliding ones leave skid marks over a sequence of frames, slicks',
    script: { ...karts(1232, 1380), slicks: [86 * 169 + 77, 86 * 169 + 78, 87 * 169 + 77] },
    shots: () => {
      const out = [];
      let t = 5000;
      for (let i = 0; i < 6; i++) {
        out.push({ name: `skid-${i}`, now: t, cam: { zoom: 1.5, cx: 1232, cy: 1380 } });
        t += 70;
      }
      out.push({ name: 'later', now: t + 1500, png: true, cam: camAt(1.5, 1232, 1380) });
      out.push({ name: 'faded', now: t + 3200, cam: { zoom: 1.5, cx: 1232, cy: 1380 } });
      out.push({ name: 'z1', now: t + 3300, png: true, cam: camAt(1, 1232, 1380) });
      out.push({ name: 'z2', now: t + 3400, png: true, cam: camAt(2, 1232, 1380) });
      return out;
    },
  },
  {
    name: 'raceway-static',
    zone: 'raceway',
    note: '(a, d) the second circuit, three zooms; (o) cull off',
    script: { chars: [], pets: [], karts: [], slicks: [] },
    shots: (l) => {
      const out = [];
      for (const z of ZOOMS) out.push({ name: `z${z}-mid`, now: 100, png: z === 2, cam: z === 2 ? camAt(z, mid(l).cx, mid(l).cy) : { zoom: z, ...mid(l) } });
      out.push({ name: 'z1.5-mid-cull-off', now: 100, cullOff: true, cam: { zoom: 1.5, ...mid(l) } });
      return out;
    },
  },
];
