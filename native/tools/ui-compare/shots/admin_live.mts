/**
 * Variants of the admin shots whose stub answers what a REAL server can answer, so the Rust
 * client (which reads a real pa-server) can be compared on the same rows. The original client is
 * untouched; only the page's fake `fetch` differs, and only where the stub of `admin.mts` states
 * something no server produces:
 *
 *  - `admin-meetings-live`: the stub's "active" room expires in 2023, which a real server reports
 *    as expired (it reads its own clock). Here the active room expires on 1 Jan 2100.
 *  - `admin-signin-live`: the stub has a deployment with NO client id and NO redirect URI in its
 *    environment and still calls the connection configured; the server only accepts an
 *    environment that names all three. Here the environment names all three and the panel
 *    overrides the issuer and the client id, which is the state the stub means to show.
 *  - `admin-signin-live-end`: the same, scrolled to the end (the two cards below the fold).
 */
import { type Shot } from '../lib.mts';
import { shots as adminShots } from './admin.mts';

const get = (name: string): Shot => adminShots.find((s) => s.name === name)!;
const base = (n: string): string => get(n).initScript!;

const MEETINGS = `{
  const prev = window.fetch;
  window.fetch = async (i, n) => {
    const path = new URL(typeof i === 'string' ? i : i.url, location.href).pathname;
    if (path === '/admin/meeting-rooms' && ((n && n.method) || 'GET') === 'GET') {
      const r = await prev(i, n);
      const j = await r.json();
      j.rooms[0].expiresAt = 4102444800000;
      return new Response(JSON.stringify(j), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }
    return prev(i, n);
  };
}`;

const OIDC = `{
  const prev = window.fetch;
  window.fetch = async (i, n) => {
    const path = new URL(typeof i === 'string' ? i : i.url, location.href).pathname;
    if (path === '/admin/oidc' && ((n && n.method) || 'GET') === 'GET') {
      const f = (value, override, env) => ({ value, override, env, source: override ? 'admin' : env ? 'env' : 'unset' });
      const cb = 'https://pixels.example.org/auth/oauth/callback';
      return new Response(JSON.stringify({
        configured: true,
        presentation: { label: null, showButton: true, autoRedirect: false },
        maxLabelLength: 32,
        callbackPath: '/auth/oauth/callback',
        connection: {
          issuer: f('https://id.example.com', 'https://id.example.com', 'https://login.example.org'),
          clientId: f('123@pixels', '123@pixels', 'env-client'),
          redirectUri: f(cb, '', cb),
          scopes: f('openid profile', '', 'openid profile'),
          adminRole: f('', '', ''),
        },
        secret: { configured: true, active: false },
        environment: { envLabel: 'Zitadel', rolesClaim: 'urn:zitadel:iam:org:project:roles', claimExisting: true, endSession: false },
      }), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }
    return prev(i, n);
  };
}`;


export const shots: Shot[] = [
  { ...get('admin-meetings'), name: 'admin-meetings-live', initScript: `${base('admin-meetings')}\n${MEETINGS}` },
  { ...get('admin-signin'), name: 'admin-signin-live', initScript: `${base('admin-signin')}\n${OIDC}` },
  {
    name: 'admin-signin-live-end',
    initScript: `${base('admin-signin')}\n${OIDC}`,
    run: async (page) => {
      const r = await get('admin-signin').run(page);
      await page.evaluate(() => {
        const v = document.getElementById('pa-adm-view')!;
        let e: HTMLElement | null = v;
        while (e && e.scrollHeight <= e.clientHeight + 1) e = e.parentElement;
        (e ?? document.scrollingElement)!.scrollTop = 1e6;
      });
      await page.waitForTimeout(300);
      return r;
    },
  },
  {
    // The lower half of a private zone's detail (access list, cabinets): below the fold in the plain shot.
    ...get('admin-zone-private'),
    name: 'admin-zone-private-end',
    run: async (page) => {
      const r = await get('admin-zone-private').run(page);
      await page.evaluate(() => {
        let e: HTMLElement | null = document.getElementById('pa-adm-view');
        while (e && e.scrollHeight <= e.clientHeight + 1) e = e.parentElement;
        (e ?? document.scrollingElement)!.scrollTop = 1e6;
      });
      await page.waitForTimeout(300);
      return r;
    },
  },
];
