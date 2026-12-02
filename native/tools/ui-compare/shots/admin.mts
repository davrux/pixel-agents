/**
 * The admin overlay (`client/src/admin/main.ts`): every tab, the zone detail panel, the actions
 * menu and the dialogs it raises. It is opened the way a player opens it, from the Settings menu's
 * "Admin site" row, and photographed as the `<dialog>` it is.
 *
 * The admin routes are answered by a stub in the page (`ADMIN_STUB`), so the same rows are on the
 * screen every time and the native shots (`crates/pa-admin/examples/ui_shots.rs`) can stage the
 * same data. Nothing here touches the isolated server's own accounts.
 */
import { click, type Page, type Shot } from '../lib.mts';

/** Fixed clock for the meeting rows: the overlay prints them in the host's locale and zone, so the
 *  page is pinned to UTC and en-US by the launcher flags below where it can be, and the dates are
 *  chosen far from midnight so a zone shift cannot move the day. */
const ADMIN_STUB = `{
  const real = window.fetch.bind(window);
  const NOW = 1_700_000_000_000;
  const users = [
    { userId: 'shots', username: 'shots', role: 'admin', hasPassword: true, disabled: false, totp: false },
    { userId: 'kate', username: 'Kate', role: 'user', hasPassword: true, disabled: false, totp: true },
    { userId: 'bob', username: 'Bob', role: 'user', hasPassword: true, disabled: true, totp: false },
    { userId: 'ida', username: 'Ida', role: 'user', hasPassword: false, disabled: false, totp: false },
  ];
  const zones = [
    { id: 'uponu', label: 'uponu', locked: false, ownerId: 'shots', ownerName: 'shots', private: false },
    { id: 'vault', label: 'Vault', locked: true, ownerId: null, ownerName: null, private: true },
    { id: 'lobby', label: 'Lobby', locked: true, ownerId: 'kate', ownerName: 'Kate', private: false },
  ];
  const games = [
    { id: 'doom', title: 'Doom' }, { id: 'keen', title: 'Commander Keen' }, { id: 'wolf', title: 'Wolfenstein 3D' },
  ];
  const oidc = (configured) => ({
    configured,
    presentation: { label: null, showButton: true, autoRedirect: false },
    maxLabelLength: 32,
    callbackPath: '/auth/oauth/callback',
    connection: {
      issuer: { value: configured ? 'https://id.example.com' : '', override: configured ? 'https://id.example.com' : '', env: configured ? 'https://login.example.org' : '', source: configured ? 'admin' : 'unset' },
      clientId: { value: configured ? '123@pixels' : '', override: configured ? '123@pixels' : '', env: '', source: configured ? 'admin' : 'unset' },
      redirectUri: { value: '', override: '', env: '', source: 'unset' },
      scopes: { value: 'openid profile email', override: '', env: 'openid profile', source: 'env' },
      adminRole: { value: '', override: '', env: '', source: 'unset' },
    },
    secret: { configured: true, active: !configured },
    environment: { envLabel: 'Zitadel', rolesClaim: 'urn:zitadel:iam:org:project:roles', claimExisting: true, endSession: false },
  });
  window.fetch = (input, init) => {
    const url = typeof input === 'string' ? input : input.url;
    const path = new URL(url, location.href).pathname;
    const method = (init && init.method) || 'GET';
    const json = (status, body) => Promise.resolve(new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } }));
    if (method === 'GET') {
      if (path === '/admin/whoami') return json(200, { userId: 'shots', name: 'shots' });
      if (path === '/admin/users') return json(200, { users });
      if (path === '/admin/zones') return json(200, { zones });
      if (path.endsWith('/members')) return json(200, { owner: { userId: 'kate', name: 'Kate', isAdmin: false }, admins: [], acl: [{ userId: 'shots', name: 'shots', isAdmin: true }, { userId: 'ida', name: 'Ida', isAdmin: false }] });
      if (path.endsWith('/admins')) return json(200, { admins: [{ userId: 'kate', name: 'Kate', isAdmin: false }] });
      if (path.endsWith('/arcade-cabinets')) return json(200, { cabinets: [
        { key: '12,8', name: 'Retro corner', override: null, effective: ['doom', 'keen', 'wolf'] },
        { key: '20,3', name: '', override: ['doom'], effective: ['doom'] },
      ] });
      if (path === '/admin/meeting-rooms') return json(200, { rooms: [
        { slug: 'standup-1', ownerId: 'kate', ownerName: 'Kate', label: 'Standup', createdAt: NOW, expiresAt: NOW + 86_400_000, hasPassword: true, expired: false, ownerDisabled: false },
        { slug: 'old-one', ownerId: 'bob', ownerName: 'Bob', label: '', createdAt: NOW - 172_800_000, expiresAt: NOW - 86_400_000, hasPassword: false, expired: true, ownerDisabled: true },
      ] });
      if (path === '/arcade/catalog') return json(200, { games });
      if (path === '/admin/arcade/default-games') return json(200, { gameIds: ['doom', 'keen'] });
      if (path === '/admin/talking-quotes') return json(200, { text: '# Morning\\nGood morning, everyone.\\nHas anybody seen my stapler?\\n\\n# Later\\nThe coffee machine is plotting something.\\nHas anybody seen my stapler?\\n', count: 3, maxQuoteLength: 120, maxTextLength: 65536 });
      if (path === '/admin/oidc') return json(200, oidc(window.__oidcConfigured !== false));
    }
    return real(input, init);
  };
}`;

const openAdmin = async (page: Page): Promise<void> => {
  await click(page, '#pa-menu-more');
  await click(page, '.pa-menurow:has-text("Admin site")');
  await page.waitForSelector('#pa-adm-view .pa-adm-card', { timeout: 10_000 });
  await page.waitForTimeout(300);
};

const OVERLAY = '#pa-admin-overlay';
/** The box of a dialog (`ui/dialog.ts`) raised above the overlay. */
const BOX = '#pa-modal .box';

const tab = async (page: Page, name: string): Promise<void> => {
  await click(page, `#pa-adm-tabs [data-tab=${name}]`);
  await page.waitForTimeout(500);
};

const zoneRow = (label: string): string => `tr.zone-row:has-text("${label}")`;

export const shots: Shot[] = [
  {
    name: 'admin-users',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      return OVERLAY;
    },
  },
  {
    name: 'admin-users-dialog',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await click(page, 'tr:has-text("Ida") button:has-text("Reset password")');
      return BOX;
    },
  },
  {
    name: 'admin-users-confirm',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await click(page, 'tr:has-text("Kate") button:has-text("Delete")');
      return BOX;
    },
  },
  {
    name: 'admin-zones',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'zones');
      return OVERLAY;
    },
  },
  {
    name: 'admin-zone-detail',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'zones');
      await click(page, zoneRow('uponu'));
      await page.waitForTimeout(500);
      return OVERLAY;
    },
  },
  {
    name: 'admin-zone-private',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'zones');
      await click(page, zoneRow('Vault'));
      await page.waitForTimeout(500);
      return OVERLAY;
    },
  },
  {
    name: 'admin-zone-menu',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'zones');
      await click(page, zoneRow('Lobby'));
      await click(page, '.zone-detail-row .menu-wrap button');
      return OVERLAY;
    },
  },
  {
    name: 'admin-zone-transfer',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'zones');
      await click(page, zoneRow('Lobby'));
      await click(page, '.zone-detail-row .menu-wrap button');
      await click(page, '.menu-item:has-text("Transfer owner")');
      return OVERLAY;
    },
  },
  {
    name: 'admin-meetings',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'meetings');
      return OVERLAY;
    },
  },
  {
    name: 'admin-arcade',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'arcade');
      return OVERLAY;
    },
  },
  {
    name: 'admin-quotes',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'quotes');
      return OVERLAY;
    },
  },
  {
    name: 'admin-quotes-dirty',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'quotes');
      const area = page.locator('textarea.quotes');
      await area.click();
      await page.keyboard.press('Control+End');
      await page.keyboard.type('Has anybody seen my stapler?\n' + 'x'.repeat(130) + '\nA fresh line.');
      await page.waitForTimeout(300);
      return OVERLAY;
    },
  },
  {
    name: 'admin-signin',
    initScript: ADMIN_STUB,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'signin');
      return OVERLAY;
    },
  },
  {
    name: 'admin-signin-unset',
    initScript: `window.__oidcConfigured = false;\n${ADMIN_STUB}`,
    run: async (page) => {
      await openAdmin(page);
      await tab(page, 'signin');
      return OVERLAY;
    },
  },
];
