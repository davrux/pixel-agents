/**
 * Prints the name of every shot the reference half knows (native/tools/ui-compare/shots/*.mts),
 * one per line: rust/tools/ui-compare/ui_compare.py asks for it instead of grepping the files,
 * because a shot file may build its shots in a loop.
 *
 *   cd server && node --import tsx ../rust/tools/ui-compare/list-shots.mts
 */
import { readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const dir = resolve(dirname(fileURLToPath(import.meta.url)), '../../../native/tools/ui-compare/shots');
for (const f of readdirSync(dir).filter((n) => n.endsWith('.mts')).sort()) {
  const m = await import(pathToFileURL(join(dir, f)).href);
  for (const s of m.shots as { name: string }[]) console.log(s.name);
}
