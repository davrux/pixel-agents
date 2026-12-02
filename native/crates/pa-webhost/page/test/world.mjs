// A fake world for the cabinet: js-dos, the HumbleNet broker handle, timers, content, saves.
// The SAME file drives both sides of the comparison: the real ArcadeUI.ts (through the oracle,
// native/tools/gen-webhost.mts) and page/core.js (run.mjs). Each side is wrapped in an adapter that
// writes to `world.trace`; the scenarios in scenarios.mjs only talk to the adapter and the world.

const hex = (u8) => Buffer.from(u8).toString('hex');

export function makeWorld() {
  const w = {
    trace: [],
    now: 0,
    queue: [], // {at, seq, fn}
    seq: 0,
    net: undefined,
    dosInstances: [],
    content: {}, // file -> {status, body: number[]} | {throw: true}
    saves: {}, // gameId -> number[] | {throw: true}
    blobSeq: 0,
    dosThrows: null,
  };
  const rec = (ev, data = {}) => w.trace.push({ ev, ...data });
  w.rec = rec;

  w.setTimeout = (fn, ms) => {
    rec('timer', { ms });
    const t = { at: w.now + ms, seq: w.seq++, fn };
    w.queue.push(t);
    return t.seq;
  };
  w.clearTimeout = (id) => {
    w.queue = w.queue.filter((t) => t.seq !== id);
  };
  /** Advance virtual time, running due timers in order (each may add more). */
  w.advance = async (ms) => {
    const end = w.now + ms;
    for (;;) {
      await w.flush();
      w.queue.sort((a, b) => a.at - b.at || a.seq - b.seq);
      const next = w.queue[0];
      if (!next || next.at > end) break;
      w.queue.shift();
      w.now = Math.max(w.now, next.at);
      next.fn();
    }
    w.now = end;
    await w.flush();
  };
  w.flush = async () => {
    for (let i = 0; i < 8; i++) await new Promise((r) => setImmediate(r));
  };

  /** What the page asked the host for, as `file` (after games/ or /arcade/content/). */
  w.fetchFile = (file) => {
    rec('fetch', { file });
    const c = w.content[file.split('?')[0]];
    if (!c) return { status: 404, body: null };
    if (c.throw) throw new Error('network error');
    return { status: c.status ?? 200, body: c.body ? new Uint8Array(c.body) : null };
  };
  w.loadSave = async (id) => {
    rec('load-save', { game: id });
    const s = w.saves[id];
    if (s && s.throw) throw new Error('save failed');
    return s ? new Uint8Array(s) : null;
  };
  w.blobUrl = () => {
    const u = `blob:${++w.blobSeq}`;
    rec('blob-url', { url: u });
    return u;
  };
  w.revokeUrl = (u) => rec('blob-revoke', { url: u });

  /** The fake js-dos entry point. */
  w.Dos = (el, o) => {
    rec('dos', {
      url: o.url,
      pathPrefix: o.pathPrefix,
      backend: o.backend,
      initFs: o.initFs ? o.initFs.map(hex) : null,
      autoStart: o.autoStart,
      kiosk: o.kiosk,
      mouseCapture: o.mouseCapture,
      startIpxServer: o.startIpxServer ?? null,
      connectIpxAddress: o.connectIpxAddress ?? null,
      net: o.net ? o.net.iceServers() : null,
    });
    if (w.dosThrows) throw new Error(w.dosThrows);
    const inst = {
      opts: o,
      stop: async () => rec('dos-stop'),
    };
    w.dosInstances.push(inst);
    return inst;
  };
  w.loadJsDos = async () => {
    rec('load-dos');
    return w.Dos;
  };
  w.ejsStarts = [];
  w.loadEmulatorJs = async (_el, o) => {
    rec('ejs', { core: o.core, gameName: o.gameName });
    w.ejsStarts.push(o.onStart);
    return { stop: async () => rec('ejs-stop') };
  };

  /** Fire a js-dos event on the latest instance; `ci` persists `changes`. */
  w.fire = (event, changes) => {
    const inst = w.dosInstances[w.dosInstances.length - 1];
    const ci = event === 'ci-ready' ? { persist: async (only) => { rec('persist', { only }); return changes ?? null; } } : undefined;
    inst.opts.onEvent(event, ci);
  };

  /** A HumbleNet handle: window.net once the net layer is up. */
  w.makeNet = (peerId) => ({
    peerId,
    registerAlias: async (a) => rec('net-register', { alias: a }),
    unregisterAlias: (a) => rec('net-unregister', { alias: a }),
    shutdown: () => rec('net-shutdown'),
  });
  return w;
}

export const GAMES = {
  doom: { id: 'doom', title: 'DOOM', blurb: 'Shareware DOOM', emulator: 'jsdos', file: 'doom.jsdos', version: 'f887b717d2', multiplayer: true, maxPlayers: 4 },
  keen: { id: 'keen', title: 'Commander Keen', blurb: 'Episode 1', emulator: 'jsdos', file: 'keen.jsdos', version: '9a6f7507ed', multiplayer: false, maxPlayers: 1 },
  nova: { id: 'nova', title: 'Nova', blurb: 'NES homebrew', emulator: 'emulatorjs', file: 'nova.nes', multiplayer: false, maxPlayers: 1, core: 'nes' },
  ark: { id: 'ark', title: 'Arkanoid', blurb: 'Arcade', emulator: 'emulatorjs', file: 'arkgcbla.zip', version: 'abc', multiplayer: false, maxPlayers: 1, core: '' },
  odd: { id: 'odd', title: 'Odd name', blurb: 'x', emulator: 'jsdos', file: 'a b/c#d.jsdos', multiplayer: false, maxPlayers: 1 },
};

const PK = [0x50, 0x4b, 3, 4, 9, 9];
const CHANGES = [0x50, 0x4b, 5, 6, 0, 0, 1];

const settle = async (w) => w.flush();

/**
 * Every scenario: [name, async (adapter, world) => void]. `adapter` has open(game, opts),
 * launch(game, msg), close(), and `world` the fakes above.
 */
export const SCENARIOS = [
  ['single_player_multiplayer_game', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.open(GAMES.doom);
    await settle(w);
    w.fire('emu-ready');
    w.fire('ci-ready', CHANGES);
    await a.close();
    await settle(w);
  }],
  ['save_restored_and_net_bat_last', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    w.saves.doom = [0x50, 0x4b, 1, 1, 1];
    await a.open(GAMES.doom);
    await settle(w);
    w.fire('ci-ready', null);
    await a.close();
    await settle(w);
  }],
  ['save_load_failure_boots_without_a_save', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    w.saves.doom = { throw: true };
    await a.open(GAMES.doom);
    await settle(w);
    w.fire('emu-ready');
  }],
  ['non_multiplayer_game_has_no_net_bat', async (a, w) => {
    w.content['keen.jsdos'] = { body: PK };
    await a.open(GAMES.keen);
    await settle(w);
    w.fire('emu-ready');
    w.fire('ci-ready', CHANGES);
    await a.close();
    await settle(w);
  }],
  ['filename_is_one_percent_encoded_segment', async (a, w) => {
    w.content['a%20b%2Fc%23d.jsdos'] = { body: PK };
    await a.open(GAMES.odd);
    await settle(w);
  }],
  ['match_host_registers_alias_once_net_is_up', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.launch(GAMES.doom, { cabinet: '4,5', game: 'doom', alias: 'ar-0123456789ab', nodes: 3, mode: 'dm', host: true, iceServers: [{ urls: ['stun:stun.example:3478'] }, { urls: ['turn:t.example'], username: 'u', credential: 'c' }] });
    await settle(w);
    await w.advance(1450); // 200 ms, then every 100 ms: not up yet
    w.net = w.makeNet(77);
    await w.advance(300);
    w.fire('ci-ready', CHANGES);
    await w.advance(1000); // no second registration
    await a.close();
    await settle(w);
  }],
  ['match_joiner_connects_to_the_alias', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.launch(GAMES.doom, { cabinet: '4,5', game: 'doom', alias: 'ar-0123456789ab', nodes: 2, mode: 'coop', host: false, iceServers: [] });
    await settle(w);
    w.net = w.makeNet(5);
    await w.advance(500);
    await a.close();
    await settle(w);
  }],
  ['match_nodes_default_to_two', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.launch(GAMES.doom, { cabinet: '1,1', game: 'doom', alias: 'x', nodes: 'junk', mode: 'dm', host: false });
    await settle(w);
  }],
  ['host_alias_poll_gives_up_after_600_tries', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.launch(GAMES.doom, { cabinet: '4,5', game: 'doom', alias: 'ar-aaaaaaaaaaaa', nodes: 2, mode: 'dm', host: true, iceServers: [] });
    await settle(w);
    await w.advance(65000);
  }],
  ['stale_net_from_the_last_match_is_not_registered_on', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    w.net = w.makeNet(9);
    await a.launch(GAMES.doom, { cabinet: '4,5', game: 'doom', alias: 'ar-bbbbbbbbbbbb', nodes: 2, mode: 'dm', host: true, iceServers: [] });
    await settle(w);
    await w.advance(1000);
    w.net = w.makeNet(10); // the fresh one for this match
    await w.advance(300);
  }],
  ['closing_stops_the_alias_poll', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.launch(GAMES.doom, { cabinet: '4,5', game: 'doom', alias: 'ar-cccccccccccc', nodes: 2, mode: 'dm', host: true, iceServers: [] });
    await settle(w);
    await w.advance(350);
    await a.close();
    await w.advance(5000);
  }],
  ['single_player_after_a_match_resets_net_bat', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.launch(GAMES.doom, { cabinet: '4,5', game: 'doom', alias: 'ar-dddddddddddd', nodes: 2, mode: 'dm', host: false });
    await settle(w);
    await a.close();
    await settle(w);
    w.saves.doom = [0x50, 0x4b, 7]; // the save holds the old IPXSETUP NET.BAT
    await a.open(GAMES.doom);
    await settle(w);
  }],
  ['not_installed_404', async (a, w) => {
    await a.open(GAMES.doom);
    await settle(w);
  }],
  ['sign_in_required_401', async (a, w) => {
    w.content['doom.jsdos'] = { status: 401 };
    await a.open(GAMES.doom);
    await settle(w);
  }],
  ['server_error_500_is_not_installed', async (a, w) => {
    w.content['doom.jsdos'] = { status: 500 };
    await a.open(GAMES.doom);
    await settle(w);
  }],
  ['network_error_is_not_installed', async (a, w) => {
    w.content['doom.jsdos'] = { throw: true };
    await a.open(GAMES.doom);
    await settle(w);
  }],
  ['non_zip_200_deviation', async (a, w) => {
    w.content['doom.jsdos'] = { body: [0x3c, 0x68, 0x74, 0x6d, 0x6c] };
    await a.open(GAMES.doom);
    await settle(w);
  }],
  ['one_byte_body_is_not_a_zip', async (a, w) => {
    w.content['doom.jsdos'] = { body: [0x50] };
    await a.open(GAMES.doom);
    await settle(w);
  }],
  ['emulator_throwing_is_failed_to_load', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    w.dosThrows = 'wasm refused';
    await a.open(GAMES.doom);
    await settle(w);
  }],
  ['emulatorjs_boots_without_save_or_net', async (a, w) => {
    w.content['nova.nes'] = { body: [1, 2, 3] };
    await a.open(GAMES.nova);
    await settle(w);
    w.ejsStarts[0]();
    await a.close();
    await settle(w);
  }],
  ['emulatorjs_core_defaults_to_nes_and_checks_no_magic', async (a, w) => {
    w.content['arkgcbla.zip'] = { body: [0, 0, 0] };
    await a.open(GAMES.ark);
    await settle(w);
  }],
  ['close_while_loading_aborts_the_boot', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    const p = a.open(GAMES.doom);
    await a.close();
    await p;
    await settle(w);
  }],
  ['second_open_while_opening_is_swallowed', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    const p = a.open(GAMES.doom);
    const q = a.open(GAMES.keen);
    await Promise.all([p, q]);
    await settle(w);
  }],
  ['close_before_ci_ready_saves_nothing', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.open(GAMES.doom);
    await settle(w);
    w.fire('emu-ready');
    await a.close();
    await settle(w);
  }],
  ['empty_changes_are_not_saved', async (a, w) => {
    w.content['doom.jsdos'] = { body: PK };
    await a.open(GAMES.doom);
    await settle(w);
    w.fire('ci-ready', []);
    await a.close();
    await settle(w);
  }],
];
