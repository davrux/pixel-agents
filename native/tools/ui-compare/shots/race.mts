/**
 * The race setup panel on its own (`.pa-race-setup`), so its boxes are written out: rectangle, type
 * size and colours of every element. The same state as `world-raceway` / `world-monza` (the avatar
 * stands at the grid), photographed as an element.
 */
import { type Page, type Shot } from '../lib.mts';

const setup = (zone: string): Shot => ({
  name: `race-setup-${zone}`,
  initScript: `try { localStorage.setItem('pa-last-zone', ${JSON.stringify(zone)}); } catch {}`,
  run: async (page: Page) => {
    await page.locator('.pa-loading:not(.gone)').waitFor({ state: 'detached', timeout: 60_000 }).catch(() => {});
    await page.waitForTimeout(2500);
    return '.pa-race-setup';
  },
});

export const shots: Shot[] = [setup('raceway'), setup('monza')];
