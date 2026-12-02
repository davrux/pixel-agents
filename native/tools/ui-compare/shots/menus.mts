/**
 * The popovers and dialogs of the top bar that hang off ☰ and Space: Settings in every section and
 * state it has, Help (Controls), the collapsed toolbar, and what the Space popover opens (zone
 * settings, zone admins, the pets card). `shots/base.mts` already owns `settings`, `help`, `space`
 * and `menu` (the top of each); these are the states past the first screen of a scrolling panel
 * and the ones behind a click.
 */
import { POPOVER, barButton, click, type Page, type Shot } from '../lib.mts';

const PANEL = '.pa-panel:not(.pa-window):visible';

const openSettings = async (page: Page): Promise<void> => {
  await click(page, '#pa-menu-more');
  await click(page, '.pa-menurow:has-text("Settings")');
};

/** Scrolls the open popover (the panel itself is the scroll container, its head sticks). */
const scrollTo = async (page: Page, y: number | 'end'): Promise<void> => {
  await page.locator(PANEL).first().evaluate((el: HTMLElement, to: number | 'end') => {
    el.scrollTop = to === 'end' ? el.scrollHeight : to;
  }, y);
  await page.waitForTimeout(150);
};

/** Stubs the account routes of Settings: two-factor on, and a provider for single sign-on. */
const ACCOUNT_STUBS = `{
  const real = window.fetch.bind(window);
  window.fetch = (input, init) => {
    const url = typeof input === 'string' ? input : input.url;
    const path = new URL(url, location.href).pathname;
    const json = (status, body) => Promise.resolve(new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } }));
    if (path === '/account/totp') return json(200, { enabled: true, pending: false, recoveryCodesLeft: 8, hasPassword: true });
    if (path === '/account/totp/disable') return json(400, { error: 'That code did not match. Check your authenticator app and try again.' });
    if (path === '/auth/oauth/link/status') return json(200, { enabled: true, label: 'Zitadel', linked: false, canDisconnect: true });
    return real(input, init);
  };
}`;

/** Takes ownership of the first ownerless zone so its ⚙ (privacy and access) button exists. */
const ownAZone = async (page: Page): Promise<void> => {
  await click(page, barButton('Space'));
  await click(page, '[data-take]');
  await page.waitForTimeout(500);
};

/** A fixed answer to `POST /account/totp/setup`: a made-up key and a drawn QR (a grid of modules). */
const TOTP_SETUP = `{
  const real = window.fetch.bind(window);
  const modules = [];
  let seed = 7;
  for (let y = 0; y < 29; y++) for (let x = 0; x < 29; x++) {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff;
    if ((seed >> 16) & 1) modules.push('M' + x + ' ' + y + 'h1v1h-1z');
  }
  const qrSvg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 37 37" shape-rendering="crispEdges"><rect width="37" height="37" fill="#fff"/><path transform="translate(4 4)" d="' + modules.join('') + '"/></svg>';
  window.fetch = (input, init) => {
    const url = typeof input === 'string' ? input : input.url;
    const path = new URL(url, location.href).pathname;
    const json = (status, body) => Promise.resolve(new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } }));
    if (path === '/account/totp') return json(200, { enabled: false, pending: false, recoveryCodesLeft: 0, hasPassword: true });
    if (path === '/account/totp/setup') return json(200, { secret: 'JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP', qrSvg, uri: 'otpauth://totp/Pixel:shots?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP' });
    return real(input, init);
  };
}`;

/** Narrows the room between the docked windows without opening them: the bar's bounds follow
 *  the two custom properties the windows set (`ui/dockWindow.ts`). */
const squeeze = async (page: Page, left: number, right: number): Promise<void> => {
  await page.evaluate(([l, r]: number[]) => {
    const root = document.documentElement.style;
    root.setProperty('--pa-dock-l', `${l}px`);
    root.setProperty('--pa-dock-r', `${r}px`);
  }, [left, right]);
  await page.waitForTimeout(400);
};

/** Where every child of the bar ended up, printed to the run's output: the picture alone does
 *  not say which box shrank. */
const logBar = async (page: Page, shot: string): Promise<void> => {
  const rows = await page.evaluate(() =>
    [...document.querySelectorAll('#pa-menubar > *')]
      .filter((e) => getComputedStyle(e).display !== 'none')
      .map((e) => {
        const r = e.getBoundingClientRect();
        const what = (e.id || e.className || e.tagName) + ' "' + (e.textContent || '').trim().slice(0, 18) + '"';
        return `${what.padEnd(44)} x=${r.left.toFixed(1).padStart(7)} w=${r.width.toFixed(1).padStart(6)}`;
      }),
  );
  const bar = await page.evaluate(() => {
    const r = document.getElementById('pa-menubar')!.getBoundingClientRect();
    return `bar x=${r.left.toFixed(1)} w=${r.width.toFixed(1)}`;
  });
  console.log(`--- ${shot}: ${bar}\n${rows.join('\n')}`);
};

export const shots: Shot[] = [
  // The bar with less room than it needs, in two degrees: first only the status line gives way,
  // then nothing can and the row runs on over the right-hand window.
  {
    name: 'bar-tight',
    run: async (page) => {
      await squeeze(page, 400, 330);
      await logBar(page, 'bar-tight');
      return null;
    },
  },
  {
    name: 'bar-squeezed',
    run: async (page) => {
      await squeeze(page, 520, 480);
      await logBar(page, 'bar-squeezed');
      return null;
    },
  },
  {
    name: 'menus-totp-off',
    initScript: ACCOUNT_STUBS,
    run: async (page) => {
      await openSettings(page);
      await page.waitForTimeout(500);
      await click(page, '#pa-2fa-off');
      await page.fill('#pa-form-code', '123456');
      await page.fill('#pa-form-password', 'secret');
      await page.locator('#pa-modal button.danger').click();
      await page.waitForTimeout(500);
      return '#pa-modal .box';
    },
  },
  {
    name: 'menus-totp-setup',
    initScript: TOTP_SETUP,
    run: async (page) => {
      await openSettings(page);
      await page.waitForTimeout(300);
      await click(page, '#pa-2fa-on');
      await page.waitForTimeout(500);
      return '#pa-modal .box';
    },
  },
  {
    name: 'menus-settings-mid',
    run: async (page) => {
      await openSettings(page);
      await scrollTo(page, 760);
      return POPOVER;
    },
  },
  {
    name: 'menus-settings-end',
    run: async (page) => {
      await openSettings(page);
      await scrollTo(page, 'end');
      return POPOVER;
    },
  },
  {
    name: 'menus-settings-account',
    initScript: ACCOUNT_STUBS,
    run: async (page) => {
      await openSettings(page);
      await page.waitForTimeout(500);
      return POPOVER;
    },
  },
  {
    name: 'menus-help-end',
    run: async (page) => {
      await click(page, '#pa-menu-more');
      await click(page, '.pa-menurow:has-text("Help")');
      await scrollTo(page, 'end');
      return POPOVER;
    },
  },
  {
    name: 'menus-menu-collapsed',
    run: async (page) => {
      await click(page, '#pa-menu-more');
      await click(page, '.pa-menurow:has-text("Collapse toolbar")');
      return POPOVER;
    },
  },
  {
    name: 'menus-zone-settings',
    run: async (page) => {
      await ownAZone(page);
      await click(page, '[data-settings]');
      await page.waitForTimeout(500);
      return '#pa-dialog-back .pa-panel';
    },
  },
  {
    name: 'menus-zone-admins',
    run: async (page) => {
      await click(page, barButton('Space'));
      await click(page, '[data-admins]');
      await page.waitForTimeout(500);
      return '#pa-dialog-back .pa-panel';
    },
  },
  {
    name: 'menus-pets',
    run: async (page) => {
      await click(page, barButton('Space'));
      await click(page, '[data-pets]');
      await page.waitForTimeout(500);
      return '#pa-zpets';
    },
  },
];
