/*
 * The page's glue: binds page/core.js to the real DOM, js-dos, EmulatorJS and the Rust side.
 * Nothing here decides behaviour that a test needs to pin; that is all in core.js.
 *
 * page -> Rust : window.ipc.postMessage(JSON) with t = status | saveSnapshot | closed | leaving
 *                | fullscreen | error
 * Rust -> page : window.__pa.onHost(HostMsg as the host sent it, minus Content)
 * game bytes   : fetch('/content/<path>'); the custom protocol asks the host and answers with
 *                its reply, so this page never carries a credential
 */
(function () {
  'use strict';
  var core = window.PaCabinet;
  var kind = document.documentElement.getAttribute('data-kind');

  function post(msg) {
    try {
      window.ipc.postMessage(JSON.stringify(msg));
    } catch (e) {
      /* no host: nothing to tell */
    }
  }
  function b64(bytes) {
    var out = '';
    for (var i = 0; i < bytes.length; i += 0x8000) {
      out += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
    }
    return btoa(out);
  }
  window.addEventListener('error', function (e) {
    post({ t: 'status', text: 'script error: ' + (e && e.message ? e.message : 'unknown') });
  });

  var left = false;
  var cab = null;
  var iframeRoot = null;

  // ---- cabinet --------------------------------------------------------------------------------
  function mountCabinet() {
    var root = document.getElementById('pa-arc');
    var dosEl = root.querySelector('.pa-arc-dos');
    var msgEl = root.querySelector('.pa-arc-msg');
    var titleEl = root.querySelector('.pa-arc-head .title');
    var subEl = root.querySelector('.pa-arc-head .sub');
    var statusEl = root.querySelector('.pa-arc-head .status');
    root.querySelector('[data-full]').onclick = function () {
      post({ t: 'fullscreen' });
    };
    root.querySelector('[data-leave]').onclick = function () {
      leave();
    };

    var dosLoading = null;
    function loadJsDos() {
      if (window.Dos) return Promise.resolve(window.Dos);
      if (dosLoading) return dosLoading;
      dosLoading = new Promise(function (resolve, reject) {
        if (!document.getElementById('jsdos-css')) {
          var link = document.createElement('link');
          link.id = 'jsdos-css';
          link.rel = 'stylesheet';
          link.href = '/jsdos/js-dos.css';
          document.head.appendChild(link);
        }
        var s = document.createElement('script');
        s.id = 'jsdos-js';
        s.src = '/jsdos/js-dos.js';
        s.async = true;
        s.onload = function () {
          if (window.Dos) resolve(window.Dos);
          else reject(new Error('js-dos.js loaded but window.Dos is missing'));
        };
        s.onerror = function () {
          dosLoading = null;
          reject(new Error('failed to load js-dos.js'));
        };
        document.head.appendChild(s);
      });
      return dosLoading;
    }

    var loaderEl = null;
    function loadEmulatorJs(mount, opts) {
      return new Promise(function (resolve, reject) {
        var EJS_BASE = '/emulatorjs/data/';
        mount.innerHTML = '<div id="ejs-mount" style="width:100%;height:100%"></div>';
        // FBNeo picks the romset from the file name in the URL (arkgcbla.zip), so the core is given
        // a URL that ends in the catalog file name, never a blob: or a ?v= query (arcade.md 6.5).
        var romUrl = '/rom/' + encodeURIComponent(opts.fileName || 'game');
        window.EJS_player = '#ejs-mount';
        window.EJS_pathtodata = EJS_BASE;
        window.EJS_core = opts.core;
        window.EJS_gameUrl = romUrl;
        window.EJS_gameName = opts.gameName || 'game';
        window.EJS_startOnLoaded = true;
        window.EJS_language = 'en-US';
        window.EJS_disableDatabases = true;
        window.EJS_onGameStart = function () {
          if (opts.onStart) opts.onStart();
        };
        if (loaderEl) loaderEl.remove();
        loaderEl = document.createElement('script');
        loaderEl.src = EJS_BASE + 'loader.js';
        // ARCADE-20: a missing engine fails visibly instead of sitting at "loading" forever.
        loaderEl.onerror = function () {
          reject(new Error('the EmulatorJS engine is not installed with this build'));
        };
        loaderEl.onload = function () {
          resolve({
            stop: function () {
              try {
                if (window.EJS_emulator && window.EJS_emulator.callEvent) window.EJS_emulator.callEvent('exit');
              } catch (e) {
                /* best effort */
              }
              try {
                var p = window.EJS_emulator && window.EJS_emulator.elements && window.EJS_emulator.elements.parent;
                if (p) p.remove();
              } catch (e) {
                /* best effort */
              }
              if (loaderEl) loaderEl.remove();
              loaderEl = null;
              window.EJS_emulator = undefined;
              mount.innerHTML = '';
              return Promise.resolve();
            },
          });
        };
        document.body.appendChild(loaderEl);
      });
    }

    var env = {
      ui: {
        stage: dosEl,
        setTitle: function (t) {
          titleEl.textContent = t;
        },
        setSub: function (t) {
          subEl.textContent = t;
        },
        setStatus: function (t, err) {
          statusEl.textContent = t;
          statusEl.classList.toggle('err', !!err);
        },
        setMessage: function (t) {
          msgEl.textContent = t;
        },
        showMessage: function (b) {
          msgEl.style.display = b ? 'flex' : 'none';
        },
        showOverlay: function (b) {
          root.style.display = b ? 'flex' : 'none';
        },
        clearStage: function () {
          dosEl.innerHTML = '';
        },
      },
      fetchContent: function (path) {
        return fetch('/content/' + path, { cache: 'no-store' }).then(function (r) {
          if (!r.ok) return { status: r.status, body: null };
          return r.arrayBuffer().then(function (b) {
            return { status: r.status, body: new Uint8Array(b) };
          });
        });
      },
      // DEV-WH3: HEAD /rom/<file> makes the helper download the ROM once and keep it for the GET
      // EmulatorJS makes next, so the page learns the status without a second download.
      probeRom: function (path) {
        var file = path.replace(/^games\//, '').split('?')[0];
        return fetch('/rom/' + file, { method: 'HEAD', cache: 'no-store' }).then(function (r) {
          return { status: r.status, body: null };
        });
      },
      loadSave: function (gameId) {
        return env.fetchContent('saves/' + encodeURIComponent(gameId)).then(function (r) {
          return r.body && r.body.length ? r.body : null;
        });
      },
      loadJsDos: loadJsDos,
      loadEmulatorJs: loadEmulatorJs,
      getNet: function () {
        return window.net;
      },
      setNet: function (v) {
        window.net = v;
      },
      setTimeout: function (fn, ms) {
        return window.setTimeout(fn, ms);
      },
      blobUrl: function (bytes) {
        return URL.createObjectURL(new Blob([bytes]));
      },
      revokeUrl: function (u) {
        URL.revokeObjectURL(u);
      },
      post: post,
      log: function (level) {
        var a = Array.prototype.slice.call(arguments, 1);
        if (window.console && console[level]) console[level].apply(console, a);
      },
    };
    cab = core.createCabinet(env);

    // ARCADE-58: Ctrl, Alt, Shift and Space are DOS controls; Cmd never reaches DOS.
    window.addEventListener(
      'keydown',
      function (e) {
        if (!cab.isOpen) return;
        var p = core.keyPolicy(e);
        if (p === 'swallow') {
          e.preventDefault();
          e.stopImmediatePropagation();
        } else if (p === 'dos' && (e.altKey || e.ctrlKey || e.code === 'Space' || /^F\d+$/.test(e.code))) {
          e.preventDefault();
        }
      },
      true,
    );
  }

  // ---- iframe -------------------------------------------------------------------------------------
  function openIframe(url) {
    if (typeof url !== 'string' || url.slice(0, 8).toLowerCase() !== 'https://' || url.length <= 8) {
      post({ t: 'error', message: 'only https pages can be opened' });
      leave();
      return;
    }
    var root = document.getElementById('pa-iframe-panel');
    root.querySelector('.pa-iframe-url').textContent = url;
    root.querySelector('button').onclick = function () {
      leave();
    };
    var frame = document.createElement('iframe');
    frame.src = url;
    frame.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-forms allow-popups');
    frame.referrerPolicy = 'no-referrer';
    root.appendChild(frame);
    iframeRoot = root;
    window.addEventListener('keydown', function (e) {
      if (e.key === 'Escape') leave();
    });
  }

  // ---- leaving --------------------------------------------------------------------------------------
  function leave() {
    if (left) return;
    left = true;
    post({ t: 'leaving' });
    if (kind === 'cabinet' && cab) {
      cab
        .close(function (changes) {
          post({ t: 'saveSnapshot', id: 0, dataB64: b64(changes) });
        })
        .then(
          function () {
            post({ t: 'closed' });
          },
          function () {
            post({ t: 'closed' });
          },
        );
    } else {
      if (iframeRoot) iframeRoot.textContent = '';
      post({ t: 'closed' });
    }
  }

  window.__pa = {
    onHost: function (m) {
      if (!m || typeof m !== 'object') return;
      switch (m.type) {
        case 'open':
          if (kind === 'cabinet') void cab.openFromHost(String(m.target), String(m.title));
          else openIframe(m.target);
          break;
        case 'launch':
          if (cab) cab.onLaunch(m.launch);
          break;
        case 'saveSnapshotRequest':
          if (cab) {
            var id = Number(m.id) || 0;
            cab.snapshot().then(function (changes) {
              post({ t: 'saveSnapshot', id: id, dataB64: changes ? b64(changes) : '' });
            });
          } else {
            post({ t: 'saveSnapshot', id: Number(m.id) || 0, dataB64: '' });
          }
          break;
        case 'close':
          leave();
          break;
        case 'fullscreen':
          document.getElementById('pa-arc').classList.toggle('fs', !!m.on);
          break;
        default:
          break;
      }
    },
  };

  if (kind === 'cabinet') mountCabinet();
  post({ t: 'ready' });
})();
