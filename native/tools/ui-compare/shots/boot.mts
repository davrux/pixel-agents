/**
 * The screens before the world (`screens/connection.ts`, `screens/signin.ts`): choosing a server,
 * signing in, registering and the two-factor step. Each is a full-window overlay, so every shot
 * photographs the whole window. The connection screen is reached with no stored server, the
 * sign-in with a server and no token.
 */
import { click, type Page, type Shot } from '../lib.mts';

const NO_SERVER = { origin: null, bearer: null } as const;
const NO_TOKEN = { bearer: null } as const;

/** Source of a `fetch` wrapper: `routes` maps a path to a response (`{status, body}`) or to
 *  `'hang'`, a request that never answers (the in-flight state). Everything else is real. */
const stubFetch = (routes: Record<string, { status: number; body: unknown } | 'hang'>): string => `{
  const real = window.fetch.bind(window);
  const routes = ${JSON.stringify(routes)};
  window.fetch = (input, init) => {
    const url = typeof input === 'string' ? input : input.url;
    const path = new URL(url, location.href).pathname;
    const hit = routes[path] ?? routes[Object.keys(routes).find((k) => k.endsWith('/') && path.startsWith(k)) ?? ''];
    if (hit === 'hang') return new Promise(() => {});
    if (hit) return Promise.resolve(new Response(JSON.stringify(hit.body), { status: hit.status, headers: { 'Content-Type': 'application/json' } }));
    return real(input, init);
  };
}`;

/** The server hands its bundle only to a caller with a session (the shell loads it from `app://`
 *  and has no such gate). A cookie session gets the page; the stubbed bridge, which holds no
 *  server or no token, is what then makes the client raise the screen under test. */
const GATE_USER = process.env.PA_SHOT_LOGIN ?? 'shots';
const GATE_PASSWORD = 'nativepass-12345';
const boot = async (page: Page, waitFor: string): Promise<void> => {
  // The ungated navigation was answered with the login page.
  await page.fill('input[name=username]', GATE_USER);
  await page.fill('input[name=password]', GATE_PASSWORD);
  await Promise.all([page.waitForNavigation({ waitUntil: 'load' }), page.press('input[name=password]', 'Enter')]);
  await page.waitForSelector(waitFor, { timeout: 20_000 });
  await page.waitForTimeout(500);
};

const BOX = '#pa-connect .box';
const SIGNIN = '#pa-signin .box';

const fillCredentials = async (page: Page): Promise<void> => {
  await page.fill('#pa-signin-login', 'shots');
  await page.fill('#pa-signin-password', 'hunter22');
};

const connectShots: Shot[] = [
  {
    name: 'boot-connect',
    signIn: false,
    bridge: NO_SERVER,
    run: async (page) => {
      await boot(page, '#pa-connect');
      return BOX;
    },
  },
  {
    name: 'boot-connect-invalid',
    signIn: false,
    bridge: NO_SERVER,
    run: async (page) => {
      await boot(page, '#pa-connect');
      await click(page, `${BOX} button`);
      return BOX;
    },
  },
  {
    name: 'boot-connect-unreachable',
    signIn: false,
    bridge: NO_SERVER,
    run: async (page) => {
      await boot(page, '#pa-connect');
      await page.fill('#pa-connect-url', 'http://127.0.0.1:1');
      await click(page, `${BOX} button`);
      await page.waitForTimeout(600);
      return BOX;
    },
  },
  {
    name: 'boot-connect-busy',
    signIn: false,
    bridge: NO_SERVER,
    initScript: stubFetch({ '/health': 'hang' }),
    run: async (page) => {
      await boot(page, '#pa-connect');
      await page.fill('#pa-connect-url', 'https://pixels.example.com');
      await click(page, `${BOX} button`);
      return BOX;
    },
  },
];

const signInShots: Shot[] = [
  {
    name: 'boot-signin',
    signIn: false,
    bridge: NO_TOKEN,
    run: async (page) => {
      await boot(page, '#pa-signin');
      return SIGNIN;
    },
  },
  {
    name: 'boot-signin-filled',
    signIn: false,
    bridge: NO_TOKEN,
    run: async (page) => {
      await boot(page, '#pa-signin');
      await fillCredentials(page);
      return SIGNIN;
    },
  },
  {
    name: 'boot-signin-error',
    signIn: false,
    bridge: NO_TOKEN,
    initScript: stubFetch({ '/desktop/token': { status: 401, body: { error: 'Wrong login id or password.' } } }),
    run: async (page) => {
      await boot(page, '#pa-signin');
      await fillCredentials(page);
      await click(page, `${SIGNIN} form > button[type=submit]`);
      await page.waitForTimeout(300);
      return SIGNIN;
    },
  },
  {
    name: 'boot-signin-busy',
    signIn: false,
    bridge: NO_TOKEN,
    initScript: stubFetch({ '/desktop/token': 'hang' }),
    run: async (page) => {
      await boot(page, '#pa-signin');
      await fillCredentials(page);
      await click(page, `${SIGNIN} form > button[type=submit]`);
      return SIGNIN;
    },
  },
  {
    name: 'boot-register',
    signIn: false,
    bridge: NO_TOKEN,
    run: async (page) => {
      await boot(page, '#pa-signin');
      await click(page, '#pa-signin .alt button:has-text("Create an account")');
      return SIGNIN;
    },
  },
  {
    name: 'boot-register-error',
    signIn: false,
    bridge: NO_TOKEN,
    run: async (page) => {
      await boot(page, '#pa-signin');
      await click(page, '#pa-signin .alt button:has-text("Create an account")');
      await page.fill('#pa-signin-login', 'newuser');
      await click(page, `${SIGNIN} form > button[type=submit]`);
      return SIGNIN;
    },
  },
  {
    name: 'boot-totp',
    signIn: false,
    bridge: NO_TOKEN,
    initScript: stubFetch({ '/desktop/token': { status: 401, body: { totpRequired: true, ticket: 't-1', error: 'x' } } }),
    run: async (page) => {
      await boot(page, '#pa-signin');
      await fillCredentials(page);
      await click(page, `${SIGNIN} form > button[type=submit]`);
      await page.waitForTimeout(300);
      return SIGNIN;
    },
  },
  {
    name: 'boot-totp-error',
    signIn: false,
    bridge: NO_TOKEN,
    initScript: stubFetch({
      '/desktop/token': { status: 401, body: { totpRequired: true, ticket: 't-1', error: 'x' } },
      '/desktop/token/totp': { status: 401, body: { error: 'That code did not match.', ticketAlive: true } },
    }),
    run: async (page) => {
      await boot(page, '#pa-signin');
      await fillCredentials(page);
      await click(page, `${SIGNIN} form > button[type=submit]`);
      await page.waitForTimeout(300);
      await page.fill('#pa-signin-code', '123456');
      await click(page, `${SIGNIN} form > button[type=submit]`);
      await page.waitForTimeout(300);
      return SIGNIN;
    },
  },
  {
    name: 'boot-signin-provider',
    signIn: false,
    bridge: NO_TOKEN,
    initScript: stubFetch({ '/auth/oauth/config': { status: 200, body: { enabled: true, label: 'Zitadel' } } }),
    run: async (page) => {
      await boot(page, '#pa-signin');
      await page.waitForSelector('#pa-signin .oauth:visible', { timeout: 5000 });
      return SIGNIN;
    },
  },
  {
    name: 'boot-signin-provider-waiting',
    signIn: false,
    bridge: NO_TOKEN,
    initScript: stubFetch({
      '/auth/oauth/config': { status: 200, body: { enabled: true, label: 'Zitadel' } },
      '/desktop/oauth/start': { status: 200, body: { authUrl: 'about:blank', deviceCode: 'd', intervalSeconds: 600, expiresInSeconds: 600 } },
    }),
    run: async (page) => {
      await boot(page, '#pa-signin');
      await page.waitForSelector('#pa-signin .oauth:visible', { timeout: 5000 });
      await click(page, '#pa-signin .oauth');
      return SIGNIN;
    },
  },
];

/** The room's sockets, so a shot can end the session the way the server does. */
const KEEP_SOCKETS = `{
  const Real = window.WebSocket;
  window.__sockets = [];
  window.WebSocket = new Proxy(Real, { construct(target, args) { const s = new target(...args); window.__sockets.push(s); return s; } });
}`;

const BAR = '#pa-menubar .pa-btn';
const COLUMN = '#pa-reconnect';

const sessionShots: Shot[] = [
  {
    // The art fetch that never answers keeps the loading panel up at four of five steps.
    name: 'boot-loading',
    signIn: false,
    initScript: stubFetch({ '/art/effect/': 'hang' }),
    run: async (page) => {
      await boot(page, '.pa-loading-box');
      await page.waitForTimeout(1500);
      return '.pa-loading-box';
    },
  },
  {
    // The server closes the session with its kick code: the card over the world.
    name: 'boot-kicked',
    signIn: false,
    initScript: KEEP_SOCKETS,
    run: async (page) => {
      await boot(page, BAR);
      await page.waitForTimeout(1500);
      await page.evaluate(() => (window as any).__sockets.forEach((s: WebSocket) => s.close(4100)));
      await page.waitForSelector(`${COLUMN} .pa-panel`, { timeout: 5000 });
      return `${COLUMN} .pa-panel`;
    },
  },
  {
    // Any other close that is not deliberate: the reconnect curtain (it reloads the page once the
    // server answers, which is a second and a half later).
    name: 'boot-lost',
    signIn: false,
    initScript: KEEP_SOCKETS,
    run: async (page) => {
      await boot(page, BAR);
      await page.waitForTimeout(1500);
      await page.evaluate(() => (window as any).__sockets.forEach((s: WebSocket) => s.close(3999)));
      await page.waitForSelector(COLUMN, { timeout: 5000 });
      return COLUMN;
    },
  },
];

export const shots: Shot[] = [...connectShots, ...signInShots, ...sessionShots];
