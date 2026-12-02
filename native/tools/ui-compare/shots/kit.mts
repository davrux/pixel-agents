/**
 * The shared dialogs of the original (`ui/dialog.ts`, `ui/paDialog.ts`), each opened through the real
 * path that raises it, and the shared widget classes (`.pa-b`, `.pa-chip`, `.pa-seg`, `.pa-list-row`,
 * `.pa-select`, `.pa-input`) as the places that use them show them.
 */
import { POPOVER, barButton, click, type Page, type Shot } from '../lib.mts';

/** The box of a dialog opened by `ui/dialog.ts`. */
const BOX = '#pa-modal .box';

const openSettings = async (page: Page): Promise<void> => {
  await click(page, '#pa-menu-more');
  await click(page, '.pa-menurow:has-text("Settings")');
};

/** Stubs the two-factor status so the Settings block shows "on", and the server's answer to a
 *  wrong code, which is what puts the error line into the form. */
const TOTP_ON = `{
  const real = window.fetch.bind(window);
  window.fetch = (input, init) => {
    const url = typeof input === 'string' ? input : input.url;
    const path = new URL(url, location.href).pathname;
    const json = (status, body) => Promise.resolve(new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } }));
    if (path === '/account/totp') return json(200, { enabled: true, pending: false, recoveryCodesLeft: 8, hasPassword: true });
    if (path === '/account/totp/disable') return json(400, { error: 'That code did not match. Check your authenticator app and try again.' });
    return real(input, init);
  };
}`;

const openForm = async (page: Page): Promise<void> => {
  await openSettings(page);
  await click(page, '#pa-2fa-off');
};

const dialogShots: Shot[] = [
  {
    name: 'dialog-prompt',
    run: async (page) => {
      await click(page, barButton('Space'));
      await click(page, '[data-edit]');
      return BOX;
    },
  },
  {
    name: 'dialog-confirm-danger',
    run: async (page) => {
      await click(page, barButton('Space'));
      await click(page, '[data-del]');
      return BOX;
    },
  },
  {
    name: 'dialog-confirm',
    run: async (page) => {
      await openSettings(page);
      await click(page, '#pa-change-server');
      return BOX;
    },
  },
  {
    name: 'dialog-alert',
    run: async (page) => {
      await openSettings(page);
      await page.fill('#pa-pw', 'abc');
      await click(page, '#pa-pw-set');
      return BOX;
    },
  },
  {
    name: 'dialog-form',
    initScript: TOTP_ON,
    run: async (page) => {
      await openForm(page);
      return BOX;
    },
  },
  {
    name: 'dialog-form-error',
    initScript: TOTP_ON,
    run: async (page) => {
      await openForm(page);
      await page.fill('#pa-form-code', '123456');
      await page.fill('#pa-form-password', 'secret');
      await page.locator('#pa-modal button.danger').click();
      await page.waitForTimeout(500);
      return BOX;
    },
  },
  {
    name: 'dialog-window',
    run: async (page) => {
      await click(page, barButton('Space'));
      await click(page, '[data-del]');
      return null;
    },
  },
  {
    name: 'dialog-pa',
    run: async (page) => {
      await click(page, barButton('Space'));
      await click(page, '[data-admins]');
      return '#pa-dialog-back .pa-panel';
    },
  },
];

const widgetShots: Shot[] = [
  {
    // .pa-select and .pa-input inside a settings panel, and the plain/primary .pa-b beside them.
    name: 'kit-settings-fields',
    run: async (page) => {
      await openSettings(page);
      return POPOVER;
    },
  },
];

export const shots: Shot[] = [...dialogShots, ...widgetShots];
