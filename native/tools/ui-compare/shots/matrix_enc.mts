/**
 * The Matrix window's Encryption view (`EncryptionUI.ts`), over the same fake homeserver as the other
 * Matrix shots (reused from matrix.mts: its fixture is not duplicated here). The body scrolls inside
 * the view, so the page is covered by a shot at the top and one scrolled to the end, in the normal
 * and the compact (20 rem) dock width.
 */
import { click, type Page, type Shot } from '../lib.mts';
import { shots as matrixShots } from './matrix.mts';

const WIN = '.pa-panel.pa-window.left';
const NARROW = `localStorage.setItem('pa-mx-win-w', '400');`;
const base = matrixShots.find((s) => s.name === 'matrix-notifications')!.initScript!;

const open = async (page: Page): Promise<void> => {
  await page.waitForSelector('#pa-matrix-btn:not([disabled])', { timeout: 10_000 });
  await click(page, '#pa-matrix-btn');
  await page.waitForTimeout(500);
  await page.waitForSelector('.mx-room', { timeout: 20_000 });
  await click(page, '.mx-encbtn');
  await page.waitForSelector('[data-view="encryption"] .mx-encbody', { timeout: 10_000 });
  // The device lists and the recovery state arrive from the crypto layer.
  await page.waitForTimeout(2500);
};

const scrollTo = (end: boolean) => async (page: Page): Promise<void> => {
  await page.evaluate((e: boolean) => {
    const b = document.querySelector('.mx-encbody') as HTMLElement;
    b.scrollTop = e ? b.scrollHeight : 0;
  }, end);
  await page.mouse.move(1000, 450);
  await page.waitForTimeout(300);
};

const shot = (name: string, compact: boolean, end: boolean): Shot => ({
  name,
  initScript: (compact ? NARROW : '') + base,
  run: async (page) => {
    await open(page);
    await scrollTo(end)(page);
    return WIN;
  },
});

/**
 * The stub homeserver gives a signed-in account with no recovery (state `never-set-up`), one device
 * and no fingerprint. The states it cannot reach are brought up by driving the view's OWN markup:
 * the same elements EncryptionUI.ts builds, switched the way its render functions switch them (the
 * `hidden` flags, the chip class, the text each render writes), so every box is the stylesheet's.
 * The rows of other devices are built exactly as `renderOtherDevices` builds them.
 */
const inject = (what: 'locked' | 'ready' | 'devices') => async (page: Page): Promise<void> => {
  // As a string: the transpiler's `__name` helper does not exist in the page.
  const fn = (w: string): void => {
    const body = document.querySelector('.mx-encbody') as HTMLElement;
    const byText = (sel: string, t: string): HTMLElement =>
      [...body.querySelectorAll(sel)].find((e) => e.textContent === t) as HTMLElement;
    const never = byText('button', 'Set up recovery').parentElement as HTMLElement;
    if (w === 'locked') {
      never.hidden = true;
      const locked = byText('label', 'Recovery key or phrase').parentElement as HTMLElement;
      locked.hidden = false;
      const err = locked.querySelector('.mx-err') as HTMLElement;
      err.hidden = false;
      err.textContent = "That recovery key or phrase didn't work.";
    } else if (w === 'ready') {
      never.hidden = true;
      byText('.muted', 'Recovery is set up and this device is unlocked.').hidden = false;
      const grp = byText('.grouplbl', 'KEY BACKUP').parentElement as HTMLElement;
      grp.hidden = false;
      const chip = grp.querySelector('.mx-chip') as HTMLElement;
      chip.className = 'mx-chip ok';
      chip.textContent = 'Backup v3 \u2014 active';
      for (const b of grp.querySelectorAll('button')) (b as HTMLButtonElement).disabled = false;
      const res = grp.querySelector('.muted') as HTMLElement;
      res.hidden = false;
      res.textContent = 'Restored 12 of 12 keys.';
    } else {
      const fp = body.querySelector('textarea') as HTMLTextAreaElement;
      fp.value = 'k3Jd 0nQ7 vT1x YpL9 wE5a Gm2R bHs8 UcZf NiO4 eKtX 6hA';
      const lbl = [...body.querySelectorAll('.grouplbl')].find((e) => e.textContent?.startsWith('OTHER DEVICES')) as HTMLElement;
      const list = lbl.nextElementSibling as HTMLElement;
      const empty = list.nextElementSibling as HTMLElement;
      const devs = [
        { nm: 'Phone', id: 'PHONE1ABCD', ok: true },
        { nm: '', id: 'LAPTOP7XYZ', ok: false },
        { nm: 'Work laptop with a very long device name', id: 'WORK9QRSTU', ok: false },
      ];
      lbl.textContent = `OTHER DEVICES (${devs.length})`;
      empty.hidden = true;
      for (const d of devs) {
        const row = document.createElement('div');
        row.className = 'pa-list-row';
        const nm = document.createElement('span');
        nm.className = 'nm';
        nm.textContent = d.nm || d.id;
        const small = document.createElement('small');
        small.textContent = d.id;
        const chip = document.createElement('span');
        chip.className = d.ok ? 'mx-chip ok' : 'mx-chip warn';
        chip.textContent = d.ok ? 'Verified \u2713' : 'Not verified';
        row.append(nm, small, chip);
        list.appendChild(row);
      }
    }
  };
  await page.evaluate(`{ const __name = (f) => f; (${fn.toString()})(${JSON.stringify(what)}); }`);
};

const injected = (name: string, what: 'locked' | 'ready' | 'devices', compact: boolean, end: boolean): Shot => ({
  name,
  initScript: (compact ? NARROW : '') + base,
  run: async (page) => {
    await open(page);
    await inject(what)(page);
    await scrollTo(end)(page);
    return WIN;
  },
});

/**
 * The fingerprint field is a `<textarea rows=2>` in a column that overflows, so it is shrunk to its
 * padding (20 px, no visible line) in every window shorter than the page. This shot holds it at its
 * natural height (`flex-shrink: 0`) to measure what a tall enough window shows.
 */
const fpNatural: Shot = {
  name: 'matrix-enc-fp-natural',
  initScript: base,
  run: async (page) => {
    await open(page);
    await page.evaluate(`{
      const fp = document.querySelector('.mx-encbody textarea');
      fp.value = 'k3Jd 0nQ7 vT1x YpL9 wE5a Gm2R bHs8 UcZf NiO4 eKtX 6hA';
      fp.style.flexShrink = '0';
    }`);
    await scrollTo(true)(page);
    return WIN;
  },
};

export const shots: Shot[] = [
  fpNatural,
  injected('matrix-enc-locked', 'locked', false, false),
  injected('matrix-enc-ready', 'ready', false, false),
  injected('matrix-enc-devices', 'devices', false, true),
  injected('matrix-enc-devices-compact', 'devices', true, true),
  shot('matrix-enc', false, false),
  shot('matrix-enc-end', false, true),
  shot('matrix-enc-compact', true, false),
  shot('matrix-enc-compact-end', true, true),
];
