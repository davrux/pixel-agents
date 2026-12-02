// The page script against fixtures recorded from the real ArcadeUI.ts (native/tools/gen-webhost.sh).
// Run: node --test native/crates/pa-webhost/page/test/   (cargo test runs it too, see tests/page_script.rs)
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

import { makeWorld, SCENARIOS } from './world.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const core = require(join(here, '..', 'core.js'));
const fixture = JSON.parse(readFileSync(join(here, '..', '..', 'fixtures', 'page.json'), 'utf8'));
const hex = (u8) => Buffer.from(u8).toString('hex');
const unhex = (h) => new Uint8Array(Buffer.from(h, 'hex'));

/** The one place the page knowingly differs from ArcadeUI.ts on the Electron desktop path (DEV-WH1). */
const DEVIATES = new Set(['non_zip_200_deviation', 'one_byte_body_is_not_a_zip']);
/** DEV-WH3: an EmulatorJS ROM is downloaded once (by EmulatorJS), so the TS's unused blob URL is gone. */
const EJS_ONCE = new Set(['emulatorjs_boots_without_save_or_net', 'emulatorjs_core_defaults_to_nes_and_checks_no_magic']);
function applyDeviation(trace, game) {
  return trace.map((e) => {
    if (e.ev === 'status' && e.text === 'not installed') return { ...e, text: 'server outdated' };
    if (e.ev === 'msg-text' && /isn't installed on the server/.test(e.v)) {
      return { ...e, v: `“${game}” can't start: the server returned something that isn't a game bundle.` };
    }
    return e;
  });
}

function coreAdapter(w) {
  const ui = {
    stage: {},
    setTitle: (v) => w.rec('title', { v }),
    setSub: (v) => w.rec('sub', { v }),
    setStatus: (text, err) => w.rec('status', { text, err: !!err }),
    setMessage: (v) => w.rec('msg-text', { v }),
    showMessage: (b) => w.rec('msg-display', { v: b ? 'flex' : 'none' }),
    showOverlay: (b) => w.rec('overlay', { v: b ? 'flex' : 'none' }),
    clearStage: () => w.rec('stage-clear'),
  };
  const posts = [];
  const env = {
    ui,
    fetchContent: async (path) => {
      assert.ok(path.startsWith('games/'), path);
      return w.fetchFile(path.slice('games/'.length));
    },
    probeRom: async (path) => {
      assert.ok(path.startsWith('games/'), path);
      const r = w.fetchFile(path.slice('games/'.length));
      return { status: r.status, body: null };
    },
    loadSave: (id) => w.loadSave(id),
    loadJsDos: () => w.loadJsDos(),
    loadEmulatorJs: (el, o) => w.loadEmulatorJs(el, o),
    getNet: () => w.net,
    setNet: (v) => { w.net = v; },
    setTimeout: (fn, ms) => w.setTimeout(fn, ms),
    guardTimer: (fn, ms) => setTimeout(fn, ms).unref(),
    blobUrl: () => w.blobUrl(),
    revokeUrl: (u) => w.revokeUrl(u),
    post: (m) => posts.push(m),
    log: () => {},
  };
  const cab = core.createCabinet(env);
  let opened = false;
  return {
    posts,
    env,
    cab,
    open: (game) => { opened = true; return cab.openFromHost(JSON.stringify(game), game.title); },
    launch: async (game, msg) => {
      opened = true;
      cab.onLaunch(msg);
      return cab.openFromHost(JSON.stringify(game), game.title);
    },
    close: async () => {
      const tail = cab.close((changes) => w.rec('save', { game: 'doom', data: hex(changes) }));
      if (opened) w.rec('onClose');
      await tail;
      await w.flush();
    },
  };
}

for (const [name, run] of SCENARIOS) {
  test(`arcade_scenario_${name}`, async () => {
    const w = makeWorld();
    const a = coreAdapter(w);
    await run(a, w);
    let expected = fixture.scenarios[name];
    assert.ok(expected, `fixture has ${name}`);
    if (DEVIATES.has(name)) expected = applyDeviation(expected, 'DOOM');
    if (EJS_ONCE.has(name)) expected = expected.filter((e) => e.ev !== 'blob-url' && e.ev !== 'blob-revoke');
    // The save event names the game it belongs to; the page's save goes out as the closing
    // snapshot of the one game it booted, so compare it by bytes.
    const norm = (t) => t.map((e) => (e.ev === 'save' ? { ev: 'save', data: e.data } : e));
    assert.deepEqual(norm(w.trace), norm(expected));
  });
}

test('arcade_22_23_zip_bytes_equal_zip_ts', () => {
  for (const [name, c] of Object.entries(fixture.zip)) {
    const got = core.storeZip(c.entries.map((e) => ({ name: e.name, data: unhex(e.data) })));
    assert.equal(hex(got), c.bytes, name);
  }
});

test('arcade_23_net_bat_texts', () => {
  assert.equal(core.NET_BAT_SINGLE, '@echo off\r\nDOOM.EXE\r\n');
  assert.equal(core.netBatForLaunch({ nodes: 3, mode: 'dm' }), '@echo off\r\nIPXSETUP -nodes 3 -deathmatch\r\n');
  assert.equal(core.netBatForLaunch({ nodes: 4, mode: 'coop' }), '@echo off\r\nIPXSETUP -nodes 4\r\n');
  assert.equal(core.netBatForLaunch({ nodes: 'x', mode: 'whatever' }), '@echo off\r\nIPXSETUP -nodes 2\r\n');
  assert.equal(core.netBatForLaunch({ nodes: 0 }), '@echo off\r\nIPXSETUP -nodes 2\r\n');
});

test('arcade_58_scancode_table_matches_the_shipped_doom_cfg', () => {
  assert.ok(fixture.scancodes.length >= 10);
  for (const b of fixture.scancodes) {
    const got = core.scancodeFor(b.code);
    assert.ok(got, b.code);
    assert.equal(got[0], b.scancode, `${b.binding} (${b.code})`);
    assert.equal(!!got[1], b.extended, `${b.binding} extended`);
  }
  // Position, not letter: the same `code` on QWERTZ, AZERTY and QWERTY, W is 0x11.
  assert.equal(core.scancodeFor('KeyW')[0], 0x11);
  assert.equal(core.scancodeFor('Nope'), null);
  assert.equal(core.scancodeFor('__proto__'), null);
  assert.equal(core.scancodeFor('hasOwnProperty'), null);
});

test('arcade_58_scancode_table_is_a_set_1_table', () => {
  const seen = new Map();
  for (const [code, [sc, ext]] of Object.entries(core.SCANCODES)) {
    assert.ok(sc >= 1 && sc <= 0x5d, code);
    const k = `${ext}:${sc}`;
    assert.ok(!seen.has(k), `${code} duplicates ${seen.get(k)}`);
    seen.set(k, code);
  }
  assert.equal(Object.keys(core.SCANCODES).length, seen.size);
});

test('arcade_58_key_policy_gives_dos_its_keys_and_keeps_cmd_away', () => {
  for (const code of ['ControlLeft', 'AltLeft', 'ShiftRight', 'Space', 'KeyW', 'ArrowLeft']) {
    assert.equal(core.keyPolicy({ code, metaKey: false }), 'dos', code);
  }
  assert.equal(core.keyPolicy({ code: 'MetaLeft', metaKey: true }), 'swallow');
  assert.equal(core.keyPolicy({ code: 'KeyQ', metaKey: true }), 'swallow'); // Cmd+Q stays with the OS
  assert.equal(core.keyPolicy({ code: 'MediaPlayPause', metaKey: false }), 'pass');
});

test('arcade_target_is_a_bare_id_or_a_catalog_entry', () => {
  assert.deepEqual(core.parseTarget('doom', 'DOOM'), {
    id: 'doom', title: 'DOOM', blurb: '', emulator: 'jsdos', file: 'doom.jsdos', version: undefined, multiplayer: false, core: undefined,
  });
  const g = core.parseTarget(JSON.stringify({ id: 'n', title: 'Nova', blurb: 'b', emulator: 'emulatorjs', file: 'nova.nes', core: 'nes', multiplayer: true }), 'x');
  assert.equal(g.emulator, 'emulatorjs');
  assert.equal(g.file, 'nova.nes');
  assert.equal(g.multiplayer, true);
  // Anything that is not an object, or has the wrong types, degrades to the bare-id reading.
  assert.equal(core.parseTarget('{not json', 't').file, '{not json.jsdos');
  assert.equal(core.parseTarget('[1]', 't').emulator, 'jsdos');
  const weird = core.parseTarget(JSON.stringify({ id: 5, emulator: 'dosboxX', file: 7, multiplayer: 'yes' }), 'T');
  assert.equal(weird.emulator, 'jsdos');
  assert.equal(weird.multiplayer, false);
  assert.equal(weird.title, 'T');
});

test('arcade_21_boot_options_are_the_documented_set', async () => {
  const w = makeWorld();
  const a = coreAdapter(w);
  w.content['keen.jsdos'] = { body: [0x50, 0x4b] };
  await a.open({ id: 'keen', title: 'K', blurb: 'b', emulator: 'jsdos', file: 'keen.jsdos' });
  await w.flush();
  const d = w.trace.find((e) => e.ev === 'dos');
  assert.equal(d.backend, 'dosbox');
  assert.equal(d.pathPrefix, '/jsdos/emulators/');
  assert.equal(d.autoStart, true);
  assert.equal(d.kiosk, true);
  assert.equal(d.mouseCapture, true);
  assert.equal(d.initFs, null);
});

test('arcade_54_a_save_over_4_MiB_is_not_sent', async () => {
  const w = makeWorld();
  const a = coreAdapter(w);
  w.content['doom.jsdos'] = { body: [0x50, 0x4b] };
  await a.open({ id: 'doom', title: 'D', blurb: '', emulator: 'jsdos', file: 'doom.jsdos' });
  await w.flush();
  w.fire('ci-ready', new Uint8Array(core.MAX_SAVE_BYTES + 1));
  await a.close();
  assert.ok(!w.trace.some((e) => e.ev === 'save'));
  assert.ok(w.trace.some((e) => e.ev === 'dos-stop'), 'the emulator is still stopped');
});

test('arcade_snapshot_request_answers_with_changes_or_nothing', async () => {
  const w = makeWorld();
  const a = coreAdapter(w);
  w.content['doom.jsdos'] = { body: [0x50, 0x4b] };
  assert.equal(await a.cab.snapshot(), null, 'nothing booted');
  await a.open({ id: 'doom', title: 'D', blurb: '', emulator: 'jsdos', file: 'doom.jsdos' });
  await w.flush();
  assert.equal(await a.cab.snapshot(), null, 'no ci yet');
  w.fire('ci-ready', new Uint8Array([0x50, 0x4b, 9]));
  assert.deepEqual([...(await a.cab.snapshot())], [0x50, 0x4b, 9]);
});

test('arcade_status_texts_reach_the_host', async () => {
  const w = makeWorld();
  const a = coreAdapter(w);
  w.content['doom.jsdos'] = { body: [0x50, 0x4b] };
  await a.open({ id: 'doom', title: 'D', blurb: '', emulator: 'jsdos', file: 'doom.jsdos' });
  await w.flush();
  w.fire('emu-ready');
  w.fire('ci-ready', null);
  assert.deepEqual(a.posts.map((p) => p.text), ['… loading', '… starting', '● running']);
  assert.ok(a.posts.every((p) => p.t === 'status'));
});

test('arcade_launch_after_the_cabinet_opened_is_ignored', async () => {
  const w = makeWorld();
  const a = coreAdapter(w);
  w.content['doom.jsdos'] = { body: [0x50, 0x4b] };
  await a.open({ id: 'doom', title: 'D', blurb: '', emulator: 'jsdos', file: 'doom.jsdos', multiplayer: true });
  await w.flush();
  a.cab.onLaunch({ host: true, alias: 'late', nodes: 2 });
  await a.close();
  await a.open({ id: 'doom', title: 'D', blurb: '', emulator: 'jsdos', file: 'doom.jsdos', multiplayer: true });
  await w.flush();
  const dos = w.trace.filter((e) => e.ev === 'dos');
  assert.equal(dos[1].startIpxServer, null, 'a late launch must not turn the next boot into a match');
});

test('arcade_26_emulatorjs_rom_is_downloaded_once_and_never_blobbed', async () => {
  const w = makeWorld();
  const calls = { fetchContent: 0, probe: 0, ejs: null };
  const a = coreAdapter(w);
  const env = a.env;
  env.fetchContent = async () => { calls.fetchContent++; return { status: 200, body: new Uint8Array([1]) }; };
  const probe = env.probeRom;
  env.probeRom = async (p) => { calls.probe++; return probe(p); };
  env.loadEmulatorJs = async (_el, o) => { calls.ejs = o; return { stop: async () => {} }; };
  w.content['nova.nes'] = { body: [1, 2, 3] };
  await a.open({ id: 'nova', title: 'Nova', blurb: 'b', emulator: 'emulatorjs', file: 'nova.nes', core: 'nes' });
  await w.flush();
  assert.equal(calls.fetchContent, 0, 'the page must not download the ROM itself');
  assert.equal(calls.probe, 1);
  assert.equal(calls.ejs.gameUrl, undefined, 'no blob URL: EmulatorJS needs /rom/<file> for the romset name');
  assert.equal(calls.ejs.fileName, 'nova.nes');
  assert.ok(!w.trace.some((e) => e.ev === 'blob-url'));
});

test('arcade_26_emulatorjs_probe_reports_sign_in_and_not_installed', async () => {
  for (const [status, text] of [[401, 'sign in required'], [404, 'not installed']]) {
    const w = makeWorld();
    const a = coreAdapter(w);
    let booted = false;
    a.env.loadEmulatorJs = async () => { booted = true; return { stop: async () => {} }; };
    w.content['nova.nes'] = { status, body: null };
    await a.open({ id: 'nova', title: 'Nova', blurb: 'b', emulator: 'emulatorjs', file: 'nova.nes', core: 'nes' });
    await w.flush();
    assert.equal(booted, false, String(status));
    assert.ok(w.trace.some((e) => e.ev === 'status' && e.text === text), String(status));
  }
});
