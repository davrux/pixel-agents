/** Headless Chromium for the oracle stages (playwright-core 1.63.0 under native/target/tools). */
import { existsSync, readdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
export const CRATE = resolve(HERE, '..');
export const NATIVE = resolve(CRATE, '../..');
export const REPO = resolve(NATIVE, '..');

export async function launch(extraArgs: string[] = []): Promise<{ browser: any; version: string }> {
  const pw = join(NATIVE, 'target/tools/playwright/node_modules/playwright-core/index.mjs');
  if (!existsSync(pw)) throw new Error(`playwright-core is missing at ${pw} (run native/tools/fixtures.sh once with network access)`);
  const root = join(homedir(), '.cache/ms-playwright');
  const candidates: string[] = [];
  if (process.env.PA_CHROMIUM) candidates.push(process.env.PA_CHROMIUM);
  if (existsSync(root)) {
    for (const d of readdirSync(root).filter((n) => n.startsWith('chromium_headless_shell') || n.startsWith('chromium-'))) {
      for (const sub of readdirSync(join(root, d))) {
        for (const exe of ['chrome-headless-shell', 'chrome']) {
          const p = join(root, d, sub, exe);
          if (existsSync(p)) candidates.push(p);
        }
      }
    }
  }
  if (candidates.length === 0) throw new Error('no Chromium under ~/.cache/ms-playwright (set PA_CHROMIUM)');
  const { chromium } = await import(pathToFileURL(pw).href);
  const browser = await chromium.launch({ headless: true, executablePath: candidates[0], args: ['--disable-gpu', '--use-gl=swiftshader', '--enable-unsafe-swiftshader', '--force-device-scale-factor=1', '--mute-audio', ...extraArgs] });
  return { browser, version: browser.version() };
}
