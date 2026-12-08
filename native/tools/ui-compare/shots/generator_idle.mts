/**
 * The avatar generator on its Idle pose. The shot `generator` opens on Walk, whose preview cycles
 * (presentation timing, the two clients show different frames of it); Idle is one still frame on
 * both sides, so this one compares the preview exactly.
 */
import { type Page, type Shot } from '../lib.mts';
import { click } from '../lib.mts';

export const shots: Shot[] = [
  {
    name: 'generator-idle',
    run: async (page: Page) => {
      await click(page, '#pa-menu-more');
      await click(page, '.pa-menurow:has-text("Settings")');
      await click(page, '#pa-av-create');
      await page.waitForTimeout(800);
      await click(page, '.cc-tracks button:has-text("Idle")');
      await page.waitForTimeout(500);
      return '#pa-cc';
    },
  },
];
