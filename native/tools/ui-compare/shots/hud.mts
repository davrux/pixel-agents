/** The in-world chrome: the HUD strip, the chat box, the online list, the hover tooltip, the perf line. */
import { click, type Page, type Shot } from '../lib.mts';

/** Types a line into the open chat and sends it; the room answers with the line, stamped. */
const say = async (page: Page, text: string): Promise<void> => {
  await page.fill('#pa-chatinput', text);
  await page.press('#pa-chatinput', 'Enter');
  await page.waitForTimeout(300);
};

const openChat = async (page: Page): Promise<void> => {
  await click(page, '#pa-chatopen');
};

/** Moves the pointer over the canvas until the hover tooltip shows. */
const hoverACharacter = async (page: Page): Promise<void> => {
  for (let y = 120; y < 800; y += 20) {
    for (let x = 80; x < 1520; x += 20) {
      await page.mouse.move(x, y);
      await page.waitForTimeout(8);
      if (await page.locator('.pa-tip').evaluate((e: HTMLElement) => e.style.display !== 'none')) {
        await page.waitForTimeout(300);
        return;
      }
    }
  }
  throw new Error('no character under any pointer position');
};

export const shots: Shot[] = [
  { name: 'hud-strip', run: async () => '#pa-hudbar' },
  {
    name: 'hud-strip-on',
    run: async (page) => {
      await openChat(page);
      return '#pa-hudbar';
    },
  },
  {
    name: 'chat-empty',
    run: async (page) => {
      await openChat(page);
      await page.waitForTimeout(200);
      return '#pa-chat';
    },
  },
  {
    name: 'chat-lines',
    run: async (page) => {
      await openChat(page);
      await say(page, 'hello there');
      await say(page, 'see https://example.com/some/path?x=1 for details');
      await say(page, 'a much longer line that has to wrap around the edge of the log because it keeps going and going');
      await say(page, '/help');
      await page.focus('#pa-chatinput');
      await page.fill('#pa-chatinput', 'half typed');
      return '#pa-chat';
    },
  },
  {
    name: 'online',
    run: async (page) => {
      await click(page, '#pa-onlineopen');
      await page.waitForTimeout(300);
      return '#pa-online';
    },
  },
  {
    name: 'online-strip',
    run: async (page) => {
      await click(page, '#pa-onlineopen');
      return '#pa-hudbar';
    },
  },
  {
    name: 'tooltip',
    run: async (page) => {
      await hoverACharacter(page);
      return '.pa-tip';
    },
  },
  {
    name: 'perf',
    run: async (page) => {
      await page.keyboard.press('F8');
      await page.waitForTimeout(500);
      return 'div[style*="z-index: 300"]';
    },
  },
  { name: 'hud-window', run: async () => null },
];
