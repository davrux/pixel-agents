// boot.js (the DOM glue) in a vm with a fake DOM: what it posts to Rust, what it asks the host for,
// and how it leaves. js-dos and EmulatorJS are fakes; nothing opens a window.
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const read = (f) => readFileSync(join(here, '..', f), 'utf8');
const flush = async () => { for (let i = 0; i < 10; i++) await new Promise((r) => setImmediate(r)); };

function fakeEl(name = 'div') {
  const memo = {};
  const e = {
    name, style: {}, textContent: '', innerHTML: '', children: [], attrs: {}, _classes: new Set(),
    classList: { toggle(c, on) { const has = on === undefined ? !e._classes.has(c) : on; has ? e._classes.add(c) : e._classes.delete(c); } },
    appendChild(c) { e.children.push(c); if (c.name === 'script') { e._scripts?.(c); } return c; },
    remove() {},
    setAttribute(k, v) { e.attrs[k] = v; },
    querySelector(sel) { return (memo[sel] ??= fakeEl(sel)); },
  };
  return e;
}

function load(kind, { content = {}, hasDos = true } = {}) {
  const posts = [];
  const listeners = [];
  const fetches = [];
  const root = fakeEl('root');
  const doc = {
    documentElement: { getAttribute: (k) => (k === 'data-kind' ? kind : null) },
    getElementById: (id) => (id === 'pa-arc' || id === 'pa-iframe-panel' ? root : null),
    createElement: (n) => fakeEl(n),
    head: fakeEl('head'),
    body: fakeEl('body'),
  };
  const ctx = {
    document: doc,
    console,
    setTimeout, clearTimeout,
    btoa: (s) => Buffer.from(s, 'latin1').toString('base64'),
    URL: { createObjectURL: () => 'blob:x', revokeObjectURL() {} },
    Blob: class { constructor(p) { this.p = p; } },
    TextEncoder, Uint8Array, Promise, JSON, String, Array, Object, Number, Error, encodeURIComponent, RegExp,
    fetch: async (url) => {
      fetches.push(url);
      const c = content[url];
      if (!c) return { ok: false, status: 404 };
      return { ok: true, status: 200, arrayBuffer: async () => new Uint8Array(c).buffer };
    },
  };
  ctx.window = ctx;
  ctx.self = ctx;
  ctx.ipc = { postMessage: (s) => posts.push(JSON.parse(s)) };
  ctx.addEventListener = (t, fn, cap) => listeners.push({ t, fn, cap });
  ctx.setTimeout = (fn, ms) => setTimeout(fn, ms);
  const dosCalls = [];
  const cis = [];
  if (hasDos) {
    doc.head._scripts = (s) => {
      setImmediate(() => {
        ctx.Dos = (el, o) => {
          dosCalls.push(o);
          return { stop: async () => dosCalls.push('stop') };
        };
        s.onload();
      });
    };
  }
  vm.createContext(ctx);
  vm.runInContext(read('core.js'), ctx);
  vm.runInContext(read('boot.js'), ctx);
  return { ctx, posts, listeners, fetches, root, dosCalls, cis };
}

const PK = [0x50, 0x4b, 3, 4];
const host = (ctx, m) => ctx.window.__pa.onHost(JSON.parse(JSON.stringify(m)));

test('ui_38_boot_announces_ready_for_both_kinds', () => {
  for (const kind of ['cabinet', 'iframe']) {
    const { posts } = load(kind);
    assert.deepEqual(posts, [{ t: 'ready' }], kind);
  }
});

test('arcade_13_open_shows_the_overlay_and_asks_the_host_for_the_file', async () => {
  const { ctx, root, posts, fetches } = load('cabinet', { content: { '/content/games/doom.jsdos': PK, '/content/saves/doom': [] } });
  host(ctx, { type: 'open', kind: 'cabinet', target: 'doom', title: 'DOOM' });
  await flush();
  assert.equal(root.style.display, 'flex');
  assert.equal(root.querySelector('.pa-arc-head .title').textContent, '🕹 DOOM');
  assert.deepEqual(fetches.slice(0, 2), ['/content/games/doom.jsdos', '/content/saves/doom']);
  assert.ok(posts.some((p) => p.t === 'status' && p.text === '… loading'));
});

test('arcade_24_an_unknown_game_ends_in_not_installed_with_the_overlay_left_open', async () => {
  const { ctx, root, posts } = load('cabinet');
  host(ctx, { type: 'open', kind: 'cabinet', target: 'nope', title: 'Nope' });
  await flush();
  assert.equal(root.style.display, 'flex');
  assert.equal(root.querySelector('.pa-arc-head .status').textContent, 'not installed');
  assert.ok(root.querySelector('.pa-arc-head .status')._classes.has('err'));
  assert.equal(root.querySelector('.pa-arc-msg').textContent, '“Nope” isn\'t installed on the server.');
  assert.equal(posts.filter((p) => p.t === 'closed').length, 0, 'nothing closes by itself');
});

test('arcade_14_fullscreen_button_asks_rust_and_the_page_follows_the_answer', () => {
  const { ctx, root, posts } = load('cabinet');
  root.querySelector('[data-full]').onclick();
  assert.deepEqual(posts.at(-1), { t: 'fullscreen' });
  host(ctx, { type: 'fullscreen', on: true });
  assert.ok(root._classes.has('fs'));
  host(ctx, { type: 'fullscreen', on: false });
  assert.ok(!root._classes.has('fs'));
});

test('arcade_leave_hides_snapshots_with_id_0_then_closes', async () => {
  const { ctx, root, posts, dosCalls } = load('cabinet', { content: { '/content/games/doom.jsdos': PK } });
  host(ctx, { type: 'open', kind: 'cabinet', target: 'doom', title: 'DOOM' });
  await flush();
  const o = dosCalls[0];
  assert.ok(o, 'js-dos booted');
  assert.equal(o.url, 'blob:x');
  o.onEvent('ci-ready', { persist: async () => new Uint8Array([0x50, 0x4b, 5, 6]) });
  root.querySelector('[data-leave]').onclick();
  assert.equal(root.style.display, 'none', 'hidden at once');
  await flush();
  const tail = posts.map((p) => p.t).filter((t) => ['leaving', 'saveSnapshot', 'closed'].includes(t));
  assert.deepEqual(tail, ['leaving', 'saveSnapshot', 'closed']);
  const snap = posts.find((p) => p.t === 'saveSnapshot');
  assert.equal(snap.id, 0);
  assert.equal(Buffer.from(snap.dataB64, 'base64').toString('hex'), '504b0506');
  assert.equal(dosCalls.at(-1), 'stop');
  // A second Leave (the window's X after the button) does nothing more.
  const n = posts.length;
  root.querySelector('[data-leave]').onclick();
  host(ctx, { type: 'close' });
  await flush();
  assert.equal(posts.length, n);
});

test('arcade_29_snapshot_request_is_answered_with_its_own_id', async () => {
  const { ctx, posts } = load('cabinet');
  host(ctx, { type: 'saveSnapshotRequest', id: 5 });
  await flush();
  assert.deepEqual(posts.at(-1), { t: 'saveSnapshot', id: 5, dataB64: '' });
});

test('arcade_39_launch_before_open_makes_the_boot_a_match', async () => {
  const { ctx, dosCalls } = load('cabinet', { content: { '/content/games/doom.jsdos': PK } });
  host(ctx, { type: 'launch', launch: { alias: 'ar-0123456789ab', cabinet: '4,5', game: 'doom', host: false, iceServers: [], mode: 'dm', nodes: 2 } });
  host(ctx, { type: 'open', kind: 'cabinet', target: 'doom', title: 'DOOM' });
  await flush();
  assert.equal(dosCalls[0].connectIpxAddress, 'ar-0123456789ab');
  assert.equal(dosCalls[0].startIpxServer, false);
  assert.equal(dosCalls[0].net, undefined, 'no ICE servers: js-dos keeps its default STUN');
});

test('arcade_58_meta_key_is_swallowed_and_alt_ctrl_space_are_kept_from_the_page', async () => {
  const { ctx, listeners, root } = load('cabinet', { content: { '/content/games/doom.jsdos': PK } });
  host(ctx, { type: 'open', kind: 'cabinet', target: 'doom', title: 'DOOM' });
  await flush();
  const kd = listeners.find((l) => l.t === 'keydown' && l.cap);
  assert.ok(kd, 'a capturing keydown guard is installed');
  const ev = (o) => { const r = { prevented: false, stopped: false, ...o, preventDefault() { r.prevented = true; }, stopImmediatePropagation() { r.stopped = true; } }; return r; };
  const meta = ev({ code: 'KeyQ', metaKey: true });
  kd.fn(meta);
  assert.ok(meta.prevented && meta.stopped);
  const alt = ev({ code: 'AltLeft', altKey: true, metaKey: false });
  kd.fn(alt);
  assert.ok(alt.prevented && !alt.stopped, 'Alt reaches js-dos but not the window menu');
  const space = ev({ code: 'Space', metaKey: false });
  kd.fn(space);
  assert.ok(space.prevented && !space.stopped);
  const w = ev({ code: 'KeyW', metaKey: false });
  kd.fn(w);
  assert.ok(!w.prevented && !w.stopped, 'a plain key is left alone');
  void root;
});

test('ui_38_iframe_window_refuses_anything_but_https', () => {
  for (const bad of ['http://example.org', 'javascript:alert(1)', 'file:///etc/passwd', '', 'https://', 5]) {
    const { ctx, posts } = load('iframe');
    host(ctx, { type: 'open', kind: 'iframe', target: bad, title: 'x' });
    assert.ok(posts.some((p) => p.t === 'error'), String(bad));
    assert.deepEqual(posts.map((p) => p.t).slice(-2), ['leaving', 'closed'], String(bad));
  }
});

test('ui_38_iframe_window_sandboxes_the_page_and_closes_on_the_button', () => {
  const { ctx, root, posts, listeners } = load('iframe');
  host(ctx, { type: 'open', kind: 'iframe', target: 'https://example.org/page', title: 'Example' });
  const frame = root.children.at(-1);
  assert.equal(frame.name, 'iframe');
  assert.equal(frame.src, 'https://example.org/page');
  assert.equal(frame.attrs.sandbox, 'allow-scripts allow-same-origin allow-forms allow-popups');
  assert.equal(frame.referrerPolicy, 'no-referrer');
  assert.equal(root.querySelector('.pa-iframe-url').textContent, 'https://example.org/page');
  // Esc closes, like the Electron panel.
  const esc = listeners.filter((l) => l.t === 'keydown').at(-1);
  esc.fn({ key: 'a' });
  assert.ok(!posts.some((p) => p.t === 'closed'));
  esc.fn({ key: 'Escape' });
  assert.deepEqual(posts.map((p) => p.t).slice(-2), ['leaving', 'closed']);
});

test('ui_38_iframe_window_ignores_cabinet_messages', () => {
  const { ctx, posts } = load('iframe');
  const n = posts.length;
  host(ctx, { type: 'launch', launch: {} });
  host(ctx, { type: 'fullscreen', on: true });
  host(ctx, { type: 'bogus' });
  host(ctx, null);
  assert.equal(posts.length, n);
});
