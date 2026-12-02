/**
 * The Mumble window beyond its three main states (`base.mts`): the activity log with entries of every
 * kind, the channel row menu, ears, a talking and a locally muted user, the note line, the error
 * state, the settings form scrolled to its end, a hotkey field while recording, and the compact
 * column.
 *
 * What the stub bridge cannot do on its own is staged from here: `HOOK` keeps a copy of every
 * listener the panel registers (`window.__emit` feeds them events in the shape of
 * `client/src/desktop/bridge.ts`'s `MumbleEvent`), and fixes the one thing a wall clock would
 * otherwise vary, the time of day an activity line shows.
 */
import { click, type Page, type Shot } from '../lib.mts';

const WINDOW = '.pa-panel.pa-window.right';

/** Runs after the bridge stub. `__emit` reaches the panel's listeners; every line of the log reads
 *  13:45 (the log shows a time of day, which a screenshot cannot otherwise hold still). */
const HOOK = `{
  const m = window.pixelDesktop.mumble;
  const real = m.onEvent;
  const cbs = [];
  m.onEvent = (cb) => {
    cbs.push(cb);
    const off = real(cb);
    return () => { const i = cbs.indexOf(cb); if (i >= 0) cbs.splice(i, 1); off(); };
  };
  window.__emit = (e) => cbs.slice().forEach((cb) => cb(e));
  Date.prototype.toLocaleTimeString = function () { return '13:45'; };
  window.__user = (session, name, channel, extra) => ({
    session, name, channel, selfMute: false, selfDeaf: false, mute: false, deaf: false,
    suppress: false, listening: [], ...(extra || {}),
  });
}`;

/** The roster the stub syncs (`electron.mts`): who is where, for events that change one person. */
const ROSTER: Record<string, [number, number, object]> = {
  tester: [1, 1, {}],
  Ada: [2, 1, { selfMute: true }],
  Grace: [3, 1, { selfMute: true, selfDeaf: true }],
  Linus: [4, 2, {}],
};

const emit = (page: Page, event: object): Promise<void> => page.evaluate((e: object) => (window as any).__emit(e), event);

/** One person of the stub's roster with `extra` changed. */
const change = (page: Page, name: string, extra: object, channel?: number): Promise<void> => {
  const [session, home] = ROSTER[name]!;
  const base = ROSTER[name]![2];
  return page.evaluate(
    ([s, n, c, b, x]: [number, string, number, object, object]) =>
      (window as any).__emit({ t: 'user', user: (window as any).__user(s, n, c, { ...b, ...x }) }),
    [session, name, channel ?? home, base, extra],
  );
};

const waitTree = (page: Page): Promise<void> => page.waitForSelector('#pa-mb-tree .us', { timeout: 10_000 });

/** What the server answers when asked what may be done in a channel: enter and listen. */
const grantListen = async (page: Page): Promise<void> => {
  for (const channel of [2, 3]) await emit(page, { t: 'permissions', channel, permissions: 0x4 | 0x800, flush: false });
  await page.waitForTimeout(150);
};

/** Ada hears the Meeting room from the Office, and so do we, in the Side room as well. */
const stageEars = async (page: Page): Promise<void> => {
  await grantListen(page);
  await change(page, 'Ada', { listening: [2, 3] });
  await emit(page, { t: 'user', user: { session: 1, name: 'tester', channel: 1, selfMute: false, selfDeaf: false, mute: false, deaf: false, suppress: false, listening: [2] } });
  await page.waitForTimeout(150);
};

/** A log with a line of every kind, oldest first as the server told it. */
const stageActivity = async (page: Page): Promise<void> => {
  await emit(page, { t: 'user', user: (await page.evaluate(() => (window as any).__user(5, 'Hopper', 2))) });
  await emit(page, { t: 'user', user: (await page.evaluate(() => (window as any).__user(5, 'Hopper', 1))) });
  const hopper = (extra: object) => emit(page, { t: 'user', user: { session: 5, name: 'Hopper', channel: 1, selfMute: false, selfDeaf: false, mute: false, deaf: false, suppress: false, listening: [], ...extra } });
  await hopper({ selfMute: true });
  await hopper({ selfMute: true, selfDeaf: true });
  await hopper({ selfMute: true });
  await hopper({});
  await change(page, 'Ada', { mute: true });
  await change(page, 'Grace', { deaf: true });
  await change(page, 'Grace', { deaf: true, mute: true }, 2);
  await emit(page, { t: 'userRemove', session: 4 });
  await page.waitForTimeout(150);
};

/** A shot of the connected window with `stage` run first. */
const connected = (name: string, stage: (page: Page) => Promise<void>, extra: Partial<Shot> = {}): Shot => ({
  name,
  mumble: 'connected',
  initScript: HOOK,
  ...extra,
  run: async (page) => {
    await waitTree(page);
    await stage(page);
    return WINDOW;
  },
});


/** The settings form with no server typed (so the account's suggestion shows) and no system
 *  keychain (so its warning does), scrolled to its end or left at its top. */
const settingsShot = (name: string, toEnd: boolean): Shot => ({
  name,
  mumble: 'connected',
  initScript: `${HOOK}
      {
        const m = window.pixelDesktop.mumble;
        const real = m.getSettings;
        m.getSettings = async () => {
          const s = { ...(await real()) };
          s.keychainAvailable = false;
          if (window.__blankHost) s.host = '';
          return s;
        };
        const fetchReal = window.fetch.bind(window);
        window.fetch = (input, init) => {
          const url = typeof input === 'string' ? input : input.url;
          if (new URL(url, location.href).pathname === '/mumble/config') {
            return Promise.resolve(new Response(JSON.stringify({ host: 'voice.example.org', port: 64739, channel: 'Lobby' }), { status: 200, headers: { 'Content-Type': 'application/json' } }));
          }
          return fetchReal(input, init);
        };
      }`,
  run: async (page) => {
    await waitTree(page);
    await page.evaluate(`window.__blankHost = true`);
    await click(page, '#pa-mb-cfgbtn');
    await page.waitForTimeout(400);
    if (toEnd) {
      await page.evaluate(`{ const f = document.querySelector('#pa-mb-settings .fields'); f.scrollTop = f.scrollHeight; }`);
    }
    return WINDOW;
  },
});

const COMPACT = `localStorage.setItem('pa-mb-win-w', '380');`;

export const shots: Shot[] = [
  connected('mumble-activity-full', async (page) => {
    await stageActivity(page);
    await click(page, '#pa-mb-tab-activity');
  }),
  connected('mumble-activity-empty', async (page) => {
    await click(page, '#pa-mb-tab-activity');
  }),
  connected('mumble-activity-badge', async (page) => {
    await stageActivity(page);
  }),
  connected('mumble-channel-menu', async (page) => {
    await grantListen(page);
    await page.locator('#pa-mb-tree .ch', { hasText: 'Meeting room' }).hover();
    await click(page, '#pa-mb-tree .ch:has-text("Meeting room") .mn');
  }),
  connected('mumble-channel-menu-ear', async (page) => {
    await stageEars(page);
    await page.locator('#pa-mb-tree .ch', { hasText: 'Meeting room' }).hover();
    await click(page, '#pa-mb-tree .ch:has-text("Meeting room") .mn');
  }),
  connected('mumble-ears', async (page) => {
    await stageEars(page);
  }),
  connected('mumble-user-muted', async (page) => {
    await click(page, '#pa-mb-tree .us:has-text("Ada") .mu');
  }),
  connected('mumble-talking', async (page) => {
    // A one-byte Opus packet (TOC only) is a frame of silence; the panel counts a user as talking
    // for 300 ms after their last packet, so the packets keep coming while the picture is taken.
    await page.evaluate(`{
      const send = () => window.pixelDesktop.__audio({ session: 2, sequence: 0, terminator: false, opus: new Uint8Array([0xf8]) });
      send();
      setInterval(send, 60);
    }`);
    await page.waitForTimeout(200);
  }, {
    initScript: `${HOOK}
      {
        const m = window.pixelDesktop.mumble;
        const cbs = [];
        m.onAudio = (cb) => { cbs.push(cb); return () => {}; };
        window.pixelDesktop.__audio = (a) => cbs.forEach((cb) => cb(a));
      }`,
  }),
  connected('mumble-note', async (page) => {
    await emit(page, { t: 'permission', reason: 'Permission denied: you may not move users into Meeting room' });
    await page.waitForTimeout(150);
  }),
  {
    name: 'mumble-error',
    mumble: 'connected',
    initScript: `${HOOK}
      window.pixelDesktop.mumble.connect = async () => ({ ok: false, error: 'getaddrinfo ENOTFOUND mumble.example.org' });`,
    run: async (page) => {
      await page.waitForSelector('#pa-mb-master .hint.bad', { timeout: 10_000 });
      return WINDOW;
    },
  },
  settingsShot('mumble-settings-end', true),
  settingsShot('mumble-settings-suggest', false),
  connected('mumble-hotkey-recording', async (page) => {
    await click(page, '#pa-mb-cfgbtn');
    await page.waitForTimeout(300);
    await page.locator('#pa-mb-hk-mic').scrollIntoViewIfNeeded();
    await click(page, '#pa-mb-hk-mic');
  }),
  connected('mumble-hotkey-set', async (page) => {
    await click(page, '#pa-mb-cfgbtn');
    await page.waitForTimeout(300);
    await page.locator('#pa-mb-hk-mic').scrollIntoViewIfNeeded();
    await click(page, '#pa-mb-hk-mic');
    await page.keyboard.press('Control+Shift+M');
    await page.waitForTimeout(150);
  }),
  connected('mumble-compact', async (page) => {
    await stageEars(page);
    await click(page, '#pa-mb-tree .us:has-text("Ada") .mu');
  }, { initScript: `${HOOK}\n${COMPACT}` }),
  connected('mumble-compact-activity', async (page) => {
    await stageActivity(page);
    await click(page, '#pa-mb-tab-activity');
  }, { initScript: `${HOOK}\n${COMPACT}` }),
  connected('mumble-compact-settings', async (page) => {
    await click(page, '#pa-mb-cfgbtn');
    await page.waitForTimeout(300);
  }, { initScript: `${HOOK}\n${COMPACT}` }),
];
