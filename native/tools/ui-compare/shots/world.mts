/**
 * The world as the whole window shows it: the map with its art, the bar and nothing else, nothing
 * hovered. One shot per zone, for rust/tools/ui-compare (scripts/rust-ui-compare.sh), which also
 * runs the Rust client over the same world and compares the two.
 *
 * Each shot takes six extra pictures of the same window over ~2.6 s, into `PA_SHOT_AUX_DIR`
 * (`<shot>.dyn1.png` ... `<shot>.dyn6.png`). What differs between them and the first is what animates (the fountain,
 * a flag, a TV): the compare tool masks those pixels out instead of calling an animation frame a
 * difference. Pets and agents are not here at all: the world the tool seeds has none.
 */
import { type Page, type Shot } from '../lib.mts';

const world = (zone: string): Shot => ({
  name: `world-${zone}`,
  // `currentZone()` reads this key before anything else.
  initScript: `try { localStorage.setItem('pa-last-zone', ${JSON.stringify(zone)}); } catch {}`,
  run: async (page: Page) => {
    // The loading phase draws once the art is in; a big circuit takes a while.
    await page.locator('.pa-loading:not(.gone)').waitFor({ state: 'detached', timeout: 60_000 }).catch(() => {});
    await page.waitForTimeout(2500);
    const aux = process.env.PA_SHOT_AUX_DIR;
    if (aux) {
      // Six pictures over ~2.6 s at uneven gaps (no animation's period divides all of them).
      let at = 0;
      for (const [i, t] of [0, 310, 770, 1300, 1900, 2600].entries()) {
        await page.waitForTimeout(t - at);
        at = t;
        await page.screenshot({ path: `${aux}/world-${zone}.dyn${i + 1}.png` });
      }
    }
    return null;
  },
});

export const shots: Shot[] = [world('uponu'), world('raceway'), world('monza')];
