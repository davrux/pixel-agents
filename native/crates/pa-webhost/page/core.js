/*
 * The cabinet's logic, with no DOM and no globals of its own: everything it touches comes in
 * through `env`, so the same file runs in the webview (page/boot.js supplies a real env) and under
 * Node against a fake js-dos and a fake HumbleNet broker (page/test/run.mjs).
 *
 * It is a port of client/src/arcade/{ArcadeUI,zip,jsdos,emulatorjs}.ts: `open` keeps the TS step
 * order, `close` the TS ordering (persist needs the worker alive, so it runs before stop), and
 * `registerHostAlias` / `teardownNet` the TS timings. Where it differs on purpose the difference is
 * in native/docs/OPEN.md (DEV-WH1, DEV-WH2).
 *
 * env:
 *   ui.setTitle(t) ui.setSub(t) ui.setStatus(text, err) ui.setMessage(text) ui.showMessage(b)
 *   ui.showOverlay(b)
 *   ui.clearStage() ui.stage                              the cabinet overlay, as setters
 *   fetchContent(path) -> Promise<{status, body: Uint8Array|null}>   host-served bytes
 *   loadSave(gameId)   -> Promise<Uint8Array|null>        host-served save row
 *   loadJsDos()        -> Promise<DosFn>                  window.Dos once the script is in
 *   loadEmulatorJs(stage, opts) -> Promise<{stop}>
 *   getNet() / setNet(v)                                   window.net (HumbleNet), read and cleared
 *   setTimeout(fn, ms)
 *   guardTimer(fn, ms)                                     optional: the save-load guard's own timer
 *   blobUrl(bytes) / revokeUrl(url)
 *   probeRom(path) -> Promise<{status}>   (optional: status of an EmulatorJS ROM without its bytes)
 *   post(msg)                                              page -> Rust
 *   log(level, ...args)
 */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else root.PaCabinet = factory();
})(typeof self !== 'undefined' ? self : this, function () {
  'use strict';

  var JSDOS_PATH_PREFIX = '/jsdos/emulators/';
  /** ARCADE-54: the server drops a save over this and a larger one costs the player the session. */
  var MAX_SAVE_BYTES = 4 * 1024 * 1024;
  /** The save broker on the host waits 8 s; the page never waits longer than this for the reply. */
  var SAVE_LOAD_GUARD_MS = 12000;

  // ---- stored ZIP (zip.ts, byte for byte) -----------------------------------------------------
  var CRC_TABLE = (function () {
    var t = new Uint32Array(256);
    for (var n = 0; n < 256; n++) {
      var c = n;
      for (var k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      t[n] = c >>> 0;
    }
    return t;
  })();

  function crc32(data) {
    var c = 0xffffffff;
    for (var i = 0; i < data.length; i++) c = CRC_TABLE[(c ^ data[i]) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
  }

  function utf8(s) {
    return new TextEncoder().encode(s);
  }

  /** A ZIP with the given files stored uncompressed: what js-dos' `initFs` accepts. */
  function storeZip(entries) {
    var locals = [];
    var centrals = [];
    var offset = 0;
    entries.forEach(function (e) {
      var nameBytes = utf8(e.name);
      var data = e.data;
      var crc = crc32(data);
      var local = new Uint8Array(30 + nameBytes.length + data.length);
      var lv = new DataView(local.buffer);
      lv.setUint32(0, 0x04034b50, true);
      lv.setUint16(4, 20, true);
      lv.setUint16(6, 0, true);
      lv.setUint16(8, 0, true);
      lv.setUint16(10, 0, true);
      lv.setUint16(12, 0x21, true);
      lv.setUint32(14, crc, true);
      lv.setUint32(18, data.length, true);
      lv.setUint32(22, data.length, true);
      lv.setUint16(26, nameBytes.length, true);
      lv.setUint16(28, 0, true);
      local.set(nameBytes, 30);
      local.set(data, 30 + nameBytes.length);
      locals.push(local);

      var central = new Uint8Array(46 + nameBytes.length);
      var cv = new DataView(central.buffer);
      cv.setUint32(0, 0x02014b50, true);
      cv.setUint16(4, 20, true);
      cv.setUint16(6, 20, true);
      cv.setUint16(8, 0, true);
      cv.setUint16(10, 0, true);
      cv.setUint16(12, 0, true);
      cv.setUint16(14, 0x21, true);
      cv.setUint32(16, crc, true);
      cv.setUint32(20, data.length, true);
      cv.setUint32(24, data.length, true);
      cv.setUint16(28, nameBytes.length, true);
      cv.setUint16(30, 0, true);
      cv.setUint16(32, 0, true);
      cv.setUint16(34, 0, true);
      cv.setUint16(36, 0, true);
      cv.setUint32(38, 0, true);
      cv.setUint32(42, offset, true);
      central.set(nameBytes, 46);
      centrals.push(central);
      offset += local.length;
    });
    var centralSize = centrals.reduce(function (n, c) {
      return n + c.length;
    }, 0);
    var eocd = new Uint8Array(22);
    var ev = new DataView(eocd.buffer);
    ev.setUint32(0, 0x06054b50, true);
    ev.setUint16(8, entries.length, true);
    ev.setUint16(10, entries.length, true);
    ev.setUint32(12, centralSize, true);
    ev.setUint32(16, offset, true);
    ev.setUint16(20, 0, true);
    var out = new Uint8Array(offset + centralSize + eocd.length);
    var p = 0;
    locals.forEach(function (l) {
      out.set(l, p);
      p += l.length;
    });
    centrals.forEach(function (c) {
      out.set(c, p);
      p += c.length;
    });
    out.set(eocd, p);
    return out;
  }

  // ---- NET.BAT (ARCADE-23) ----------------------------------------------------------------------
  /** Single player, for a multiplayer-capable game. The literal DOOM.EXE is the oracle's too. */
  var NET_BAT_SINGLE = '@echo off\r\nDOOM.EXE\r\n';

  /** `arcadeLaunch` -> the IPXSETUP command; `nodes = Number(m.nodes) || 2`, `-deathmatch` iff dm. */
  function netBatForLaunch(m) {
    var nodes = Number(m.nodes) || 2;
    return '@echo off\r\nIPXSETUP -nodes ' + nodes + (m.mode === 'dm' ? ' -deathmatch' : '') + '\r\n';
  }

  // ---- set-1 scancodes (ARCADE-58) --------------------------------------------------------------
  /**
   * KeyboardEvent.code -> [scancode, extended]. js-dos delivers physical keys itself
   * (`usescancodes=true` in the bundles); this table is the contract the shipped DOOM-family
   * DEFAULT.CFG depends on, kept so the conformance check (W is 0x11 on QWERTZ, AZERTY and QWERTY
   * because `code` names the position, not the letter) has something to run against, and so the
   * key guard below knows which keys are DOS controls.
   */
  var SCANCODES = {
    Escape: [0x01, 0],
    Digit1: [0x02, 0], Digit2: [0x03, 0], Digit3: [0x04, 0], Digit4: [0x05, 0], Digit5: [0x06, 0],
    Digit6: [0x07, 0], Digit7: [0x08, 0], Digit8: [0x09, 0], Digit9: [0x0a, 0], Digit0: [0x0b, 0],
    Minus: [0x0c, 0], Equal: [0x0d, 0], Backspace: [0x0e, 0], Tab: [0x0f, 0],
    KeyQ: [0x10, 0], KeyW: [0x11, 0], KeyE: [0x12, 0], KeyR: [0x13, 0], KeyT: [0x14, 0],
    KeyY: [0x15, 0], KeyU: [0x16, 0], KeyI: [0x17, 0], KeyO: [0x18, 0], KeyP: [0x19, 0],
    BracketLeft: [0x1a, 0], BracketRight: [0x1b, 0], Enter: [0x1c, 0], ControlLeft: [0x1d, 0],
    KeyA: [0x1e, 0], KeyS: [0x1f, 0], KeyD: [0x20, 0], KeyF: [0x21, 0], KeyG: [0x22, 0],
    KeyH: [0x23, 0], KeyJ: [0x24, 0], KeyK: [0x25, 0], KeyL: [0x26, 0],
    Semicolon: [0x27, 0], Quote: [0x28, 0], Backquote: [0x29, 0], ShiftLeft: [0x2a, 0],
    Backslash: [0x2b, 0],
    KeyZ: [0x2c, 0], KeyX: [0x2d, 0], KeyC: [0x2e, 0], KeyV: [0x2f, 0], KeyB: [0x30, 0],
    KeyN: [0x31, 0], KeyM: [0x32, 0], Comma: [0x33, 0], Period: [0x34, 0], Slash: [0x35, 0],
    ShiftRight: [0x36, 0], NumpadMultiply: [0x37, 0], AltLeft: [0x38, 0], Space: [0x39, 0],
    CapsLock: [0x3a, 0],
    F1: [0x3b, 0], F2: [0x3c, 0], F3: [0x3d, 0], F4: [0x3e, 0], F5: [0x3f, 0],
    F6: [0x40, 0], F7: [0x41, 0], F8: [0x42, 0], F9: [0x43, 0], F10: [0x44, 0],
    NumLock: [0x45, 0], ScrollLock: [0x46, 0],
    Numpad7: [0x47, 0], Numpad8: [0x48, 0], Numpad9: [0x49, 0], NumpadSubtract: [0x4a, 0],
    Numpad4: [0x4b, 0], Numpad5: [0x4c, 0], Numpad6: [0x4d, 0], NumpadAdd: [0x4e, 0],
    Numpad1: [0x4f, 0], Numpad2: [0x50, 0], Numpad3: [0x51, 0], Numpad0: [0x52, 0],
    NumpadDecimal: [0x53, 0], IntlBackslash: [0x56, 0], F11: [0x57, 0], F12: [0x58, 0],
    // E0-prefixed
    NumpadEnter: [0x1c, 1], ControlRight: [0x1d, 1], NumpadDivide: [0x35, 1], AltRight: [0x38, 1],
    Home: [0x47, 1], ArrowUp: [0x48, 1], PageUp: [0x49, 1], ArrowLeft: [0x4b, 1],
    ArrowRight: [0x4d, 1], End: [0x4f, 1], ArrowDown: [0x50, 1], PageDown: [0x51, 1],
    Insert: [0x52, 1], Delete: [0x53, 1], MetaLeft: [0x5b, 1], MetaRight: [0x5c, 1],
    ContextMenu: [0x5d, 1],
  };

  /** `[scancode, extended]` of a physical key, or null. */
  function scancodeFor(code) {
    return Object.prototype.hasOwnProperty.call(SCANCODES, code) ? SCANCODES[code] : null;
  }

  /**
   * What the window does with a key while a game has focus (ARCADE-58): Ctrl, Alt, Shift and
   * Space belong to DOS, so nothing may act on them first (no Alt menu, no Ctrl+W); the Cmd key
   * never reaches DOS and Cmd+Q / Cmd+Tab stay with the OS. Returns 'dos' (let it through and
   * stop the page's own handling), 'swallow' (drop it: it is the OS's, not DOS's) or 'pass'.
   */
  function keyPolicy(e) {
    if (e.code === 'MetaLeft' || e.code === 'MetaRight' || e.metaKey) return 'swallow';
    if (scancodeFor(e.code)) return 'dos';
    return 'pass';
  }

  // ---- the game, from the Open target -----------------------------------------------------------
  /**
   * `target` is either a bare game id (a jsdos bundle named `<id>.jsdos`, not multiplayer), or the
   * catalog entry itself as JSON (what the host passes for everything else: it knows the catalog).
   */
  function parseTarget(target, title) {
    var g = null;
    if (typeof target === 'string' && target.charAt(0) === '{') {
      try {
        g = JSON.parse(target);
      } catch (e) {
        g = null;
      }
    }
    if (!g || typeof g !== 'object' || Array.isArray(g)) {
      var id = String(target);
      g = { id: id, file: id + '.jsdos', emulator: 'jsdos' };
    }
    var emulator = g.emulator === 'emulatorjs' ? 'emulatorjs' : 'jsdos';
    var id2 = typeof g.id === 'string' ? g.id : '';
    return {
      id: id2,
      title: typeof g.title === 'string' && g.title ? g.title : title || id2,
      blurb: typeof g.blurb === 'string' ? g.blurb : '',
      emulator: emulator,
      file: typeof g.file === 'string' && g.file ? g.file : id2 + (emulator === 'jsdos' ? '.jsdos' : ''),
      version: typeof g.version === 'string' && g.version ? g.version : undefined,
      multiplayer: g.multiplayer === true,
      core: typeof g.core === 'string' ? g.core : undefined,
    };
  }

  function isZip(buf) {
    return !!buf && buf.length >= 2 && buf[0] === 0x50 && buf[1] === 0x4b;
  }

  // ---- the cabinet --------------------------------------------------------------------------------
  function createCabinet(env) {
    var ui = env.ui;
    var s = {
      dos: null,
      ci: null,
      game: null,
      opening: false,
      isOpen: false,
      mpAlias: null,
      mpHost: false,
      bundleUrl: null,
      launch: null,
    };

    function setStatus(text, err) {
      ui.setStatus(text, err);
      env.post({ t: 'status', text: text });
    }

    function onDosEvent(event, ci) {
      if (event === 'ci-ready') {
        if (ci) s.ci = ci;
        setStatus('● running', false);
        ui.showMessage(false);
      } else if (event === 'emu-ready') {
        setStatus('… starting', false);
      }
    }

    /** Host side: once HumbleNet is up with a real peer id, publish the alias (ARCADE-40). */
    function registerHostAlias(alias) {
      var instance = s.dos;
      var staleNet = env.getNet();
      var tries = 0;
      function tick() {
        if (s.dos !== instance) return;
        var net = env.getNet();
        if (net && net !== staleNet && net.peerId && net.registerAlias) {
          env.log('log', '[arcade] host registering IPX alias', alias, 'peerId', net.peerId);
          Promise.resolve(net.registerAlias(alias)).then(
            function () {
              env.log('log', '[arcade] IPX alias registered', alias);
            },
            function (e) {
              env.log('warn', '[arcade] IPX alias register failed', alias, e);
            },
          );
          return;
        }
        if (tries++ < 600) env.setTimeout(tick, 100);
        else env.log('warn', '[arcade] IPX net never came up — alias not registered', alias);
      }
      env.setTimeout(tick, 200);
    }

    /** ARCADE-41: unregister (host), shut the net down, drop the handle. */
    function teardownNet() {
      var net = env.getNet();
      if (net) {
        try {
          if (s.mpHost && s.mpAlias && net.unregisterAlias) net.unregisterAlias(s.mpAlias);
          if (net.shutdown) net.shutdown();
          env.log('log', '[arcade] IPX net torn down', s.mpAlias || '');
        } catch (e) {
          env.log('warn', '[arcade] IPX net teardown failed', e);
        }
        env.setNet(undefined);
      }
      s.mpAlias = null;
      s.mpHost = false;
    }

    function loadSaveGuarded(gameId) {
      return new Promise(function (resolve) {
        var done = false;
        (env.guardTimer || env.setTimeout)(function () {
          if (!done) {
            done = true;
            resolve(null);
          }
        }, SAVE_LOAD_GUARD_MS);
        Promise.resolve()
          .then(function () {
            return env.loadSave(gameId);
          })
          .then(
            function (v) {
              if (!done) {
                done = true;
                resolve(v || null);
              }
            },
            function () {
              if (!done) {
                done = true;
                resolve(null);
              }
            },
          );
      });
    }

    function contentPath(game) {
      var v = game.version ? '?v=' + encodeURIComponent(game.version) : '';
      return 'games/' + encodeURIComponent(game.file) + v;
    }

    /** ARCADE-39: the host's `launch` payload, stored until `open` consumes it. */
    function onLaunch(m) {
      if (s.opening || s.isOpen) {
        env.log('warn', '[arcade] launch after the cabinet opened is ignored');
        return;
      }
      s.launch = m && typeof m === 'object' ? m : null;
    }

    /** Open the cabinet and boot the game (ArcadeUI.open, steps 1-12 of arcade.md 4.2). */
    async function open(game, opts) {
      opts = opts || {};
      if (s.opening) return;
      s.opening = true;
      s.game = game;
      s.ci = null;
      ui.setTitle('🕹 ' + game.title);
      ui.setSub('· ' + game.blurb);
      setStatus('… loading', false);
      ui.setMessage('Loading emulator…');
      ui.showMessage(true);
      s.isOpen = true;
      ui.showOverlay(true);
      try {
        if (!s.isOpen) return;
        var expectZip = game.emulator === 'jsdos';
        var res = null;
        // The TS awaits the desktop token here; the point that matters is kept: a Leave pressed
        // before the first await still finds the cabinet closed when the download starts.
        await null;
        try {
          // DEV-WH3: an EmulatorJS ROM is downloaded ONCE, by EmulatorJS itself through /rom/<file>;
          // the page only probes it for the status (the TS fetched it, made a blob URL nobody used
          // and let EmulatorJS fetch it again).
          res = await (game.emulator === 'emulatorjs' && env.probeRom
            ? env.probeRom(contentPath(game))
            : env.fetchContent(contentPath(game)));
        } catch (e) {
          res = null;
        }
        if (!s.isOpen) return;
        var ejsProbe = game.emulator === 'emulatorjs' && !!env.probeRom;
        var buf = res && res.status >= 200 && res.status < 300 && (res.body || ejsProbe) ? res.body || true : null;
        if (!buf) {
          // 401 only is "sign in required"; every other failure is "not installed".
          var unauth = !!res && res.status === 401;
          setStatus(unauth ? 'sign in required' : 'not installed', true);
          ui.setMessage(
            unauth
              ? '“' + game.title + '” needs you to be signed in on this server.'
              : '“' + game.title + '” isn\'t installed on the server.',
          );
          return;
        }
        if (expectZip && !isZip(buf)) {
          // DEV-WH1: a 2xx that is not a ZIP (a login page, a proxy error) is "server outdated",
          // as the browser path says; the Electron desktop path calls it "not installed".
          setStatus('server outdated', true);
          ui.setMessage(
            '“' + game.title + '” can\'t start: the server returned something that isn\'t a game bundle.',
          );
          return;
        }
        if (game.emulator === 'emulatorjs') {
          ui.clearStage();
          var inst = await env.loadEmulatorJs(ui.stage, {
            core: game.core || 'nes',
            gameName: game.title,
            fileName: game.file,
            onStart: function () {
              setStatus('● running', false);
              ui.showMessage(false);
            },
          });
          s.dos = inst;
          return;
        }

        s.bundleUrl = env.blobUrl(buf);
        var bundleUrl = s.bundleUrl;
        // The bundle cache is the page's own and ephemeral (incognito webview): nothing to prune.
        var initFs = (opts.initFs || []).slice();
        var saved = await loadSaveGuarded(game.id);
        if (!s.isOpen) return;
        if (saved && saved.length) initFs.push(saved);
        // NET.BAT is re-asserted LAST, over the bundle and over the restored save (ARCADE-22/23).
        var netBat = opts.netBat != null ? opts.netBat : game.multiplayer ? NET_BAT_SINGLE : null;
        if (netBat) initFs.push(storeZip([{ name: 'NET.BAT', data: utf8(netBat) }]));
        var Dos = await env.loadJsDos();
        if (!s.isOpen) return;
        ui.clearStage();
        s.dos = Dos(ui.stage, {
          url: bundleUrl,
          pathPrefix: JSDOS_PATH_PREFIX,
          backend: 'dosbox',
          initFs: initFs.length ? initFs : undefined,
          autoStart: true,
          kiosk: true,
          mouseCapture: true,
          startIpxServer: opts.startIpxServer,
          connectIpxAddress: opts.connectIpxAddress,
          net: opts.net,
          onEvent: function (event, ci) {
            onDosEvent(String(event), ci);
          },
        });
        if (opts.registerAlias) registerHostAlias(opts.registerAlias);
      } catch (err) {
        setStatus('failed to load', true);
        ui.setMessage('Could not start the game.\n' + (err instanceof Error ? err.message : String(err)));
      } finally {
        s.opening = false;
      }
    }

    /** `Open` from the host: the game from the target, the pending launch (if any) applied. */
    function openFromHost(target, title) {
      var game = parseTarget(target, title);
      var l = s.launch;
      s.launch = null;
      var opts = {};
      if (l) {
        var isHost = !!l.host;
        var alias = typeof l.alias === 'string' ? l.alias : undefined;
        var ice = Array.isArray(l.iceServers) ? l.iceServers : undefined;
        s.mpAlias = alias || null;
        s.mpHost = isHost;
        opts = {
          startIpxServer: isHost,
          connectIpxAddress: isHost ? undefined : alias,
          registerAlias: isHost ? alias : undefined,
          net:
            ice && ice.length
              ? {
                  iceServers: function () {
                    return ice;
                  },
                }
              : undefined,
          netBat: netBatForLaunch(l),
        };
      }
      return open(game, opts);
    }

    /**
     * Hide at once, tear the net down, persist, THEN stop (arcade.md 4.3). The synchronous part
     * runs before the first await so the user sees the cabinet go; the returned promise is the
     * async tail. `onTail(changes)` receives the changes snapshot (or null) before `stop`.
     */
    function close(onTail) {
      var inst = s.dos;
      var ci = s.ci;
      var game = s.game;
      s.dos = null;
      s.ci = null;
      s.game = null;
      s.isOpen = false;
      teardownNet();
      if (s.bundleUrl) {
        env.revokeUrl(s.bundleUrl);
        s.bundleUrl = null;
      }
      ui.showMessage(false);
      ui.showOverlay(false);
      return (async function persistThenStop() {
        try {
          if (ci && game) {
            var changes = await ci.persist(true);
            if (changes && changes.length) {
              if (changes.length > MAX_SAVE_BYTES) {
                env.log('warn', '[arcade] save over 4 MiB is not sent', changes.length);
              } else if (onTail) {
                onTail(changes);
              }
            }
          }
        } catch (e) {
          /* a failed save never blocks teardown */
        } finally {
          if (inst && inst.stop) {
            try {
              await inst.stop();
            } catch (e) {
              /* swallowed, as in the TS */
            }
          }
        }
      })();
    }

    /** `SaveSnapshotRequest`: the changes ZIP while running, or an empty answer when there is none. */
    async function snapshot() {
      var ci = s.ci;
      if (!ci) return null;
      try {
        var changes = await ci.persist(true);
        if (changes && changes.length && changes.length <= MAX_SAVE_BYTES) return changes;
      } catch (e) {
        /* none */
      }
      return null;
    }

    return {
      open: open,
      openFromHost: openFromHost,
      onLaunch: onLaunch,
      close: close,
      snapshot: snapshot,
      get isOpen() {
        return s.isOpen;
      },
      get opening() {
        return s.opening;
      },
    };
  }

  return {
    JSDOS_PATH_PREFIX: JSDOS_PATH_PREFIX,
    MAX_SAVE_BYTES: MAX_SAVE_BYTES,
    NET_BAT_SINGLE: NET_BAT_SINGLE,
    SCANCODES: SCANCODES,
    scancodeFor: scancodeFor,
    keyPolicy: keyPolicy,
    storeZip: storeZip,
    crc32: crc32,
    netBatForLaunch: netBatForLaunch,
    parseTarget: parseTarget,
    createCabinet: createCabinet,
  };
});
