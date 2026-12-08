/** The top bar in the states the rust client is compared against: hovered, a popover open, collapsed. */
import { barButton, click, type Shot } from '../lib.mts';

export const shots: Shot[] = [
  {
    name: 'bar-hover',
    run: async (page) => {
      await page.locator(barButton('Mumble')).first().hover();
      await page.waitForTimeout(250);
      return '#pa-menubar';
    },
  },
  {
    name: 'bar-active',
    run: async (page) => {
      await click(page, barButton('Space'));
      await page.mouse.move(800, 600);
      await page.waitForTimeout(250);
      return '#pa-menubar';
    },
  },
  {
    name: 'bar-collapsed',
    run: async (page) => {
      await click(page, '#pa-menu-more');
      await click(page, '.pa-menurow:has-text("Collapse toolbar")');
      await page.mouse.move(800, 600);
      await page.waitForTimeout(250);
      return '#pa-menubar';
    },
  },
];
