/**
 * The call window of the original (`conference/ConferenceUI.ts`), with a REAL call behind it: the
 * ad-hoc meeting page (`/meet/<slug>`, `meet/main.ts`) opens the very same `ConferenceUI` the
 * in-world monitors open, against a LiveKit server. A second page joins as a guest so the window
 * holds two or three tiles and a people list with a remote row.
 *
 * Needs a server started WITH `LIVEKIT_URL/API_KEY/API_SECRET` on the port ui-compare is given
 * (the stock isolated server has no SFU; `ui-compare.sh` reuses a server that is already up) and
 * `livekit-server --dev` for it. Every shot below says "not-staged" in its note when that is
 * missing: the join answers `not-configured` and the shot fails loudly instead of photographing a
 * gate page.
 */
import { DatabaseSync } from 'node:sqlite';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { type Page, type Shot } from '../lib.mts';

const NATIVE = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');
const ROOT = '#pa-conf';

/** A meeting room row for the signed-in account, written straight into the isolated server's
 *  database (the room is created by a room message in the app; the table is all that matters). */
function makeRoom(page: Page, label: string): string {
  const port = new URL(page.url()).port;
  const db = new DatabaseSync(join(NATIVE, `target/test-data/${port}/pixel.db`));
  db.exec('PRAGMA busy_timeout = 5000');
  const slug = `callshot${label}${Date.now().toString(36)}`;
  const now = Date.now();
  db.prepare('INSERT INTO meeting_rooms(slug, owner_id, label, created_at, expires_at, pw_hash) VALUES(?,?,?,?,?,NULL)')
    .run(slug, 'shots', label, now, now + 3_600_000);
  db.close();
  return slug;
}

/** A guest in the same room, in a page of its own. */
async function guest(page: Page, slug: string, name: string, cam: boolean): Promise<Page> {
  // A context of its own, so the guest has no session and is asked for a name.
  const ctx = await page.context().browser().newContext({ viewport: { width: 1600, height: 900 } });
  await ctx.grantPermissions(['microphone']);
  // The guest has no camera to offer: its tile is the placeholder one, as for a viewer without
  // a camera (a muted remote camera keeps its black video element and no placeholder).
  await ctx.addInitScript(`{
    const gum = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    navigator.mediaDevices.getUserMedia = (c) => (c && c.video ? Promise.reject(new DOMException('no camera', 'NotFoundError')) : gum(c));
  }`);
  const other = await ctx.newPage();
  await other.goto(`${new URL(page.url()).origin}/meet/${slug}`, { waitUntil: 'load' });
  await other.waitForSelector('#gate input', { timeout: 15_000 });
  await other.fill('#gate input', name);
  await other.click('#gate button');
  await other.waitForSelector('#pa-conf .pa-conf-tile', { timeout: 20_000 });
  return other;
}

/** Presses a bar button when it is lit (its state is the icon: off buttons carry `.off`). */
async function switchOff(page: Page, sel: string): Promise<void> {
  await page.waitForFunction(() => document.querySelector('#pa-conf .status')?.textContent?.includes('live'), null, { timeout: 20_000 });
  await page.waitForTimeout(1500);
  const off = await page.locator(`#pa-conf .pa-conf-bar ${sel}`).evaluate((b: Element) => b.classList.contains('off'));
  if (!off) await page.locator(`#pa-conf .pa-conf-bar ${sel}`).click();
}

/** Brings up the viewer's own call window with `others` guests in it. */
async function bringUp(page: Page, others: string[], opts: { cam?: boolean; micOff?: boolean } = {}): Promise<Page[]> {
  const slug = makeRoom(page, 'r');
  const guests: Page[] = [];
  for (const n of others) guests.push(await guest(page, slug, n, false));
  await page.goto(`${new URL(page.url()).origin}/meet/${slug}`, { waitUntil: 'load' });
  await page.waitForSelector('#gate button', { timeout: 15_000 });
  await page.click('#gate button');
  await page.waitForSelector('#pa-conf .pa-conf-tile', { timeout: 20_000 });
  await remTo20(page);
  await page.waitForFunction(
    (n: number) => document.querySelectorAll('#pa-conf-stage .pa-conf-tile, #pa-conf-focus .pa-conf-tile').length >= n,
    others.length + 1,
    { timeout: 20_000 },
  );
  if (!opts.cam) await switchOff(page, '[data-cam]');
  if (opts.micOff) await switchOff(page, '[data-mic]');
  // The guests muted their cameras above; give the room a moment to say so to everyone.
  await page.waitForTimeout(1200);
  // A tile that was first laid out beside a scrollbar keeps that width (the grid only writes a
  // new one when it changes); a resize makes the stage measure itself again, as a window does.
  await page.setViewportSize({ width: 1600, height: 899 });
  await page.waitForTimeout(200);
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.waitForTimeout(300);
  return guests;
}

/** The shell sets 1 rem = 20 px for the whole app (index.html); the meeting page has no such rule. */
const remTo20 = (page: Page): Promise<void> =>
  page.evaluate(async () => {
    document.documentElement.style.fontSize = '20px';
    // index.html declares the app's font; the meeting page does not, and would draw in monospace.
    const st = document.createElement('style');
    st.textContent = "@font-face{font-family:'FS Pixel Sans';src:url('/fonts/FSPixelSansUnicode-Regular.ttf') format('truetype');font-weight:400;font-display:block;}";
    document.head.appendChild(st);
    await document.fonts.load("8px 'FS Pixel Sans'");
  });

const cmd = async (page: Page, sel: string): Promise<void> => {
  await page.locator(`#pa-conf ${sel}`).first().click();
  await page.waitForTimeout(300);
};



export const shots: Shot[] = [
  {

    name: 'call-grid',
    run: async (page) => {
      await bringUp(page, ['Bob'], { micOff: false });
      return ROOT;
    },
  },
  {
    name: 'call-grid3',
    run: async (page) => {
      await bringUp(page, ['Bob', 'Carla']);
      return ROOT;
    },
  },
  {
    name: 'call-chat',
    run: async (page) => {
      const [bob] = await bringUp(page, ['Bob']);
      await bob.locator('[data-chat]').click();
      await bob.fill('.pa-conf-chatin', 'Hello from Bob');
      await bob.press('.pa-conf-chatin', 'Enter');
      await cmd(page, '[data-chat]');
      await page.fill('#pa-conf .pa-conf-chatin', 'Hi Bob, can you hear me?');
      await page.press('#pa-conf .pa-conf-chatin', 'Enter');
      await page.waitForTimeout(600);
      return ROOT;
    },
  },
  {
    name: 'call-people',
    run: async (page) => {
      await bringUp(page, ['Bob', 'Carla']);
      await cmd(page, '[data-people]');
      return ROOT;
    },
  },
  {
    name: 'call-react',
    run: async (page) => {
      await bringUp(page, ['Bob']);
      await cmd(page, '[data-react]');
      return ROOT;
    },
  },
  {
    name: 'call-filter',
    run: async (page) => {
      await bringUp(page, ['Bob']);
      await cmd(page, '[data-filters]');
      return ROOT;
    },
  },
  {
    name: 'call-devices',
    run: async (page) => {
      await bringUp(page, ['Bob']);
      await cmd(page, '[data-dev]');
      return ROOT;
    },
  },
  {
    name: 'call-focus',
    run: async (page) => {
      await bringUp(page, ['Bob', 'Carla']);
      await page.locator('#pa-conf-stage .pa-conf-tile').nth(1).click();
      await page.waitForTimeout(400);
      return ROOT;
    },
  },
  {
    name: 'call-camera',
    run: async (page) => {
      // The local camera on: the fake device's test picture, which is what a tile with video is.
      await bringUp(page, ['Bob'], { cam: true });
      return '#pa-conf .pa-conf-bar';
    },
  },
];
