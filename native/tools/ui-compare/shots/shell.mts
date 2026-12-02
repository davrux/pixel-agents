/**
 * The Time Clock panel (`TimeTrackingUI.ts`, `mkPanel('Time Clock', 'right')`) in each of its states.
 *
 * The panel is opened in the original by walking up to a clock, which is a server message; here it
 * is shown the way `setMenu('time')` shows it (display:block) and the bridge's `timeTracking` is
 * answered with the shapes of `desktop/bridge.ts`, so the face is the one the state produces.
 */
import { click, type Page, type Shot } from '../lib.mts';

const PANEL = '.pa-panel.right:has(#pa-tt)';

/** An initScript answering `pixelDesktop.timeTracking` with these settings and snapshot. */
const tt = (settings: object, snapshot: object | 'pending' | null): string => `{
  const settings = Object.assign({ baseUrl: '', username: '', hasPassword: false, keychainAvailable: true, configured: false }, ${JSON.stringify(settings)});
  const snap = ${JSON.stringify(snapshot)};
  const api = window.pixelDesktop.timeTracking;
  api.getSettings = async () => settings;
  api.disconnect = async () => settings;
  if (snap === 'pending') api.getStatus = () => new Promise(() => {});
  else if (snap) api.getStatus = async () => Object.assign({ configured: true, runningSince: null, completedMs: 0, asOf: Date.now(), error: null }, snap);
}`;

const CONNECTED = { baseUrl: 'https://tt.example.com', username: 'tester', hasPassword: true, keychainAvailable: true, configured: true };
const ALL = { start: true, pause: true, end: true };

/** Shows the panel as `setMenu('time')` does and waits for the face to have rendered. */
const open = async (page: Page): Promise<void> => {
  await page.evaluate(() => {
    const p = [...document.querySelectorAll('.pa-panel')].find((e) => e.querySelector('#pa-tt')) as HTMLElement;
    p.style.display = 'block';
  });
  await page.waitForTimeout(400);
};

const face = (name: string, initScript: string): Shot => ({
  name,
  initScript,
  run: async (page) => {
    await open(page);
    return PANEL;
  },
});

const settingsShot = (name: string, initScript: string, then?: (page: Page) => Promise<void>): Shot => ({
  name,
  initScript,
  run: async (page) => {
    await open(page);
    await click(page, '#pa-tt .cfg');
    await then?.(page);
    return PANEL;
  },
});

export const shots: Shot[] = [
  face('clock-unconfigured', tt({}, null)),
  face('clock-no-keychain', tt({ keychainAvailable: false }, null)),
  // The status call never answers: the face then reads "Reading your card…". The panel's own
  // load() waits on it, so the face is drawn by the way back from the settings view, which renders.
  {
    name: 'clock-loading',
    initScript: tt(CONNECTED, 'pending'),
    run: async (page) => {
      await open(page);
      await page.evaluate(() => {
        (document.querySelector('#pa-tt .cfg') as HTMLElement).click();
        (document.querySelector('#pa-tt .back') as HTMLElement).click();
      });
      await page.waitForTimeout(200);
      return PANEL;
    },
  },
  // A status the glyph table has no word for: no glyph, label "Unknown", every button off.
  face('clock-unknown', tt(CONNECTED, null)),
  face('clock-working', tt(CONNECTED, { status: 'working', completedMs: (3 * 60 + 7) * 60000, runningSince: Date.now(), can: { start: false, pause: true, end: true } })),
  face('clock-break', tt(CONNECTED, { status: 'break', completedMs: (4 * 60 + 30) * 60000, can: { start: true, pause: false, end: true } })),
  face('clock-off', tt(CONNECTED, { status: 'away', completedMs: (8 * 60) * 60000, can: { start: true, pause: false, end: false } })),
  face('clock-error', tt(CONNECTED, { status: 'working', completedMs: 60 * 60000, can: ALL, error: 'TimeTracking did not answer. Check the server address and try again later.' })),
  settingsShot('clock-settings-new', tt({}, null)),
  settingsShot('clock-settings-connected', tt(CONNECTED, { status: 'working', completedMs: 0, can: ALL })),
  settingsShot('clock-settings-error', tt(CONNECTED, { status: 'working', completedMs: 0, can: ALL }), async (page) => {
    await page.evaluate(() => {
      window.pixelDesktop.timeTracking.setSettings = async () => ({ ok: false, error: 'Login failed: wrong username or password.' });
    });
    await click(page, '#pa-tt .save');
    await page.waitForTimeout(300);
  }),
  // The server's suggestion for the address (`GET /timetracking/config`), stubbed in the page.
  settingsShot('clock-settings-suggest', tt({}, null) + `;{
    const real = window.fetch.bind(window);
    window.fetch = (input, init) => {
      const url = typeof input === 'string' ? input : input.url;
      if (new URL(url, location.href).pathname === '/timetracking/config') {
        return Promise.resolve(new Response(JSON.stringify({ baseUrl: 'https://timetracking.acme.example' }), { status: 200, headers: { 'Content-Type': 'application/json' } }));
      }
      return real(input, init);
    };
  }`),
  // Not staged: the settings view of a system without a keychain. The original hides the gear button
  // there (`cfg.hidden = keychainAvailable === false`), so the view cannot be reached.
];
