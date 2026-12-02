/** The top bar, its popovers, the Mumble window and the whole window. */
import { POPOVER, barButton, click, type Shot } from '../lib.mts';

export const shots: Shot[] = [
  { name: 'bar', run: async () => '#pa-menubar' },
  {
    name: 'mumble-off',
    mumble: 'off',
    run: async (page) => {
      await click(page, barButton('Mumble'));
      return '.pa-panel.pa-window.right';
    },
  },
  {
    name: 'mumble-connected',
    mumble: 'connected',
    run: async (page) => {
      await page.waitForSelector('#pa-mb-tree .us', { timeout: 10_000 });
      return '.pa-panel.pa-window.right';
    },
  },
  {
    name: 'mumble-activity',
    mumble: 'connected',
    run: async (page) => {
      await page.waitForSelector('#pa-mb-tree .us', { timeout: 10_000 });
      await click(page, '#pa-mb-tab-activity');
      return '.pa-panel.pa-window.right';
    },
  },
  {
    name: 'mumble-settings',
    mumble: 'connected',
    run: async (page) => {
      await page.waitForSelector('#pa-mb-tree .us', { timeout: 10_000 });
      await click(page, '#pa-mb-cfgbtn');
      return '.pa-panel.pa-window.right';
    },
  },
  {
    name: 'audio',
    run: async (page) => {
      await click(page, barButton('Audio'));
      return POPOVER;
    },
  },
  {
    name: 'zones',
    run: async (page) => {
      await click(page, '#pa-menubar .pa-btn:has(.caret)');
      return POPOVER;
    },
  },
  {
    name: 'space',
    run: async (page) => {
      await click(page, barButton('Space'));
      return POPOVER;
    },
  },
  {
    name: 'assets',
    run: async (page) => {
      await click(page, barButton('Assets'));
      return POPOVER;
    },
  },
  {
    name: 'menu',
    run: async (page) => {
      await click(page, '#pa-menu-more');
      return POPOVER;
    },
  },
  {
    name: 'settings',
    run: async (page) => {
      await click(page, '#pa-menu-more');
      await click(page, '.pa-menurow:has-text("Settings")');
      return POPOVER;
    },
  },
  {
    name: 'help',
    run: async (page) => {
      await click(page, '#pa-menu-more');
      await click(page, '.pa-menurow:has-text("Help")');
      return POPOVER;
    },
  },
  { name: 'window', run: async () => null },
];
