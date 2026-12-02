/**
 * Golden tables for pa-ui-menus, generated from the unchanged TypeScript original into
 * crates/pa-ui-menus/tests/fixtures/ui-menus.json:
 *
 *   help   the sections and rows `OfficeScene.renderHelpPanel` writes (ui.md 3.9: "the complete text
 *          is the literal table and MUST be ported verbatim"), recovered from the HTML it produced.
 *
 * Nothing is re-implemented: the bytes that run are the original's (tools/lib/extract.mts).
 */
import { join } from 'node:path';

import { extractMethod, extractFn } from '../../tools/lib/extract.mts';
import { NATIVE, REPO, log, writeJson } from '../../tools/lib/env.mts';

const OUT = join(NATIVE, 'crates', 'pa-ui-menus', 'tests', 'fixtures');
const SCENE = join(REPO, 'client', 'src', 'scenes', 'OfficeScene.ts');

const esc = extractFn<(s: string) => string>(SCENE, 'esc').fn;
const render = extractMethod<() => void>(SCENE, 'renderHelpPanel', { esc }).fn;

let html = '';
const body = {
  set innerHTML(v: string) {
    html = v;
  },
  get innerHTML() {
    return html;
  },
};
render.call({ helpPanel: { querySelector: () => body } });

const unesc = (s: string): string =>
  s.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#0?39;/g, "'").replace(/&amp;/g, '&');

const sections: Array<{ title: string; rows: Array<[string, string]> }> = [];
const re = /<div class="grouplbl">(.*?)<\/div>|<div class="row"><kbd>(.*?)<\/kbd><span>(.*?)<\/span><\/div>/gs;
for (const m of html.matchAll(re)) {
  if (m[1] !== undefined) sections.push({ title: unesc(m[1]), rows: [] });
  else sections[sections.length - 1]!.rows.push([unesc(m[2]!), unesc(m[3]!)]);
}
if (!sections.length) throw new Error('no help sections recovered');

writeJson(join(OUT, 'ui-menus.json'), { help: sections });
log(`ui-menus.json: ${sections.length} help sections, ${sections.reduce((n, s) => n + s.rows.length, 0)} rows`);
