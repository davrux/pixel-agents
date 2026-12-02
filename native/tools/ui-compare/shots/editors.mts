/** The Assets pets list, the character and pet editors, the frame importer and the generator. */
import { POPOVER, barButton, click, type Page, type Shot } from '../lib.mts';

/** A bundled sheet the importer is handed, as a player would pick it from a file dialog. */
const SHEET = new URL('../../../../assets/characters/char_6.png', import.meta.url).pathname;

const openAssets = async (page: Page): Promise<void> => {
  await click(page, barButton('Assets'));
};
const openEdit = async (page: Page, tab?: string): Promise<void> => {
  await openAssets(page);
  if (tab) await click(page, `.pa-chip:has-text("${tab}")`);
  await click(page, '.pa-list-row button:has-text("Edit")');
};

export const shots: Shot[] = [
  {
    name: 'assets-pets',
    run: async (page) => {
      await openAssets(page);
      await click(page, '.pa-chip:has-text("Pets")');
      return POPOVER;
    },
  },
  {
    name: 'editor-character',
    run: async (page) => {
      await openEdit(page);
      return '#pa-chars';
    },
  },
  {
    name: 'editor-pet',
    run: async (page) => {
      await openEdit(page, 'Pets');
      return '#pa-chars';
    },
  },
  {
    // The lower half of the editor: the tracks, the import buttons, the status line and Save.
    name: 'editor-character-end',
    run: async (page) => {
      await openEdit(page);
      await page.evaluate(() => {
        document.querySelector('#pa-chars')!.scrollTop = 1e6;
      });
      await page.waitForTimeout(200);
      return '#pa-chars';
    },
  },
  {
    name: 'editor-pet-end',
    run: async (page) => {
      await openEdit(page, 'Pets');
      await page.evaluate(() => {
        document.querySelector('#pa-chars')!.scrollTop = 1e6;
      });
      await page.waitForTimeout(200);
      return '#pa-chars';
    },
  },
  {
    // Settings → Your avatar → ✨ Create: the avatar generator overlay.
    name: 'generator',
    run: async (page) => {
      await click(page, '#pa-menu-more');
      await click(page, '.pa-menurow:has-text("Settings")');
      await click(page, '#pa-av-create');
      await page.waitForTimeout(800);
      return '#pa-cc';
    },
  },
  {
    name: 'editor-import',
    run: async (page) => {
      await openEdit(page);
      await click(page, '#pa-c-import-btn');
      await page.setInputFiles('#pa-imp-file', SHEET);
      await page.waitForTimeout(500);
      return '#pa-c-import';
    },
  },
];
