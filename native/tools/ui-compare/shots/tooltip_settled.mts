/**
 * The hover tooltip with the pointer put straight on the test avatar (907,432 in the 1600x900 window
 * of world-uponu) and the scene left to settle, instead of `hud.mts`' tooltip, which scans the canvas
 * from the top left and photographs whatever the first hit finds mid-scan. Which of the two the
 * Rust client should match is decided by comparing both against it.
 */
import { type Page, type Shot } from '../lib.mts';

export const shots: Shot[] = [
  {
    name: 'tooltip-settled',
    run: async (page: Page) => {
      await page.waitForTimeout(2500);
      await page.mouse.move(900, 440);
      await page.waitForTimeout(100);
      await page.mouse.move(907, 432);
      await page.waitForTimeout(1500);
      return '.pa-tip';
    },
  },
];
