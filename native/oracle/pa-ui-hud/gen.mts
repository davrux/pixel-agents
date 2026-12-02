/**
 * Golden tables for pa-ui-hud, generated from the unchanged TypeScript original into
 * crates/pa-ui-hud/tests/fixtures/ui.json:
 *
 *   linkify      `chatUI.ts` `linkify` (with `esc`) over a table of chat lines: the HTML it makes
 *   fmtTime      `fmtTime(at)` for explicit epoch times (the process runs with TZ=UTC)
 *   history      `pushHistory` / `navHistory` driven through scripted key sequences: the input value
 *                and the cursor after every step
 *   autocomplete `autocomplete()` over every prefix of the registry (and some that are not), admin and
 *                not: the new input value and the system lines it printed
 *   race         the real `RaceHud.update(model)` over a grid of models against a fake DOM: for every
 *                block, whether it is shown and the TEXT of what it says, in document order, with
 *                buttons as `btn|<data-act>|<class>|<disabled>|<title>|<label>` tokens
 *
 * Nothing is re-implemented: the bytes that run are the original's (tools/lib/extract.mts), and the
 * `RaceHud` class is imported as it is. Needs no server; run through gen.sh (cwd must be server/).
 */
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import { extractFn, extractMethod } from '../../tools/lib/extract.mts';
import { NATIVE, REPO, lcg, log, writeJson } from '../../tools/lib/env.mts';

const OUT = join(NATIVE, 'crates', 'pa-ui-hud', 'tests', 'fixtures');
const CHAT = join(REPO, 'client', 'src', 'ui', 'chatUI.ts');
const RACE = join(REPO, 'client', 'src', 'ui', 'raceHud.ts');
const g = globalThis as any;

/* ------------------------------------------------------------------------------- chatUI pieces */
const commands = await import(pathToFileURL(join(REPO, 'shared', 'src', 'commands.ts')).href);
const scope = { findCommand: commands.findCommand, mayRunCommand: commands.mayRunCommand, commandsForGroup: commands.commandsForGroup };

const esc = extractFn<(s: string) => string>(CHAT, 'esc').fn;
const linkify = extractFn<(t: string) => string>(CHAT, 'linkify', { esc }).fn;
const fmtTime = extractFn<(at?: number) => string>(CHAT, 'fmtTime').fn;

const linkTexts = [
  'plain text',
  'see https://a.example/x?y=1, ok',
  'a http://b.c. and https://d.e/f!',
  'wow (https://a.b/c) done',
  'https://a.b/c?x=1&y=2',
  'text <b>bold</b> & "quoted" http://x.y/<z>',
  'javascript:alert(1) data:text/html,x ftp://x',
  'HTTP://UPPER.CASE http://lower.case',
  'http://a.b http://c.d  https://e.f',
  'trailing https://a.b/c..., more',
  'https://a.b/c;:',
  'https://a.b/path/to/page.html?query=string#frag.',
  'https://ä.example/ü and http://😀.example',
  'a http://nbsp.example b',
  'http://a.b<c',
  '<http://a.b>',
  'https://a.b/ next',
  'xhttp://a.b yhttps://c.d',
  'http://http://nested',
  'https://a.b/c, https://d.e/f; https://g.h/i:',
  '',
  ' ',
  'https',
  'http:/ /x',
  '&amp; http://a.b/&amp;',
  'https://a.b/"quoted"',
  'line\nbreak http://a.b/c\nhttp://d.e',
];
// Not compared one to one (DEV-HUD-1): a match that is only a scheme and punctuation.
const linkDev = ['http://.', 'https://,', 'see http://. here', 'http://!!!', 'http://..http://a.b'];
const linkify_cases = linkTexts.map((t) => ({ text: t, html: linkify(t) }));
const linkify_dev = linkDev.map((t) => ({ text: t, html: linkify(t) }));

const fmt_cases = [1, 59999, 60000, 3_600_000, 86_399_999, 86_400_000, 1_700_000_000_000, 1_700_000_123_456, 1_699_999_199_999, 1_717_243_200_000, 4_102_444_800_000].map((at) => ({ at, text: fmtTime(at) }));

/* history */
const pushHistory = extractMethod<(this: any, t: string) => void>(CHAT, 'pushHistory');
const navHistory = extractMethod<(this: any, d: -1 | 1) => void>(CHAT, 'navHistory');
const scripts: string[][] = [
  ['push:a', 'push:b', 'push:c', 'up', 'up', 'up', 'up', 'down', 'down', 'down', 'down'],
  ['type:half', 'push:a', 'push:b', 'type:draft', 'up', 'up', 'down', 'down', 'down'],
  ['down', 'up', 'push:x', 'push:x', 'push:x', 'up', 'up'],
  ['push:a', 'type:typed', 'up', 'down', 'type:more', 'up', 'down'],
  ['up', 'down'],
];
const long: string[] = [];
for (let i = 0; i < 104; i++) long.push(`push:m${i}`);
long.push('up', 'up', 'up');
for (let i = 0; i < 101; i++) long.push('up');
long.push('down');
scripts.push(long);
const history_cases = scripts.map((steps) => {
  const self: any = { history: [], histIdx: -1, draft: '', input: { value: '' } };
  const trace: Array<{ step: string; value: string; idx: number; len: number }> = [];
  for (const s of steps) {
    if (s.startsWith('push:')) pushHistory.fn.call(self, s.slice(5));
    else if (s.startsWith('type:')) self.input.value = s.slice(5);
    else navHistory.fn.call(self, s === 'up' ? -1 : 1);
    trace.push({ step: s, value: self.input.value, idx: self.histIdx, len: self.history.length });
  }
  return { steps, trace };
});

/* autocomplete */
const autocomplete = extractMethod<(this: any) => void>(CHAT, 'autocomplete', scope);
const allCommands = extractMethod<(this: any) => any[]>(CHAT, 'allCommands', scope);
const inputs = ['/', '/r', '/re', '/s', '/se', '/a', '/ad', '/admin', '/admin-', '/d', '/de', '/h', '/he', '/zzz', '/race ', '/race x', '/RE', '/Se', '/m', '/ma', '/u', '/k', '/rem', '/rel', '/ra', 'x', '', ' /r', '/ r', '/set-', '/set-a', '/remove-admin', '/remove-admin ', '/R', '/ race'];
const autocomplete_cases = [false, true].flatMap((isAdmin) =>
  inputs.map((input) => {
    const lines: string[] = [];
    const self: any = { input: { value: input }, hooks: { isAdmin: () => isAdmin }, addSystemLine: (t: string) => lines.push(t) };
    self.allCommands = () => allCommands.fn.call(self);
    autocomplete.fn.call(self);
    return { isAdmin, input, value: self.input.value, system: lines };
  }),
);

/* ---------------------------------------------------------------------------------- race HUD */
const mk = (): any => ({
  style: {} as any,
  dataset: {} as any,
  className: '',
  innerHTML: '',
  textContent: '',
  children: [] as any[],
  appendChild(c: any) {
    this.children.push(c);
  },
  querySelector: () => null,
  querySelectorAll: () => [],
  remove() {},
});
g.document = { getElementById: () => ({}), createElement: () => mk(), head: { appendChild() {} } };
const raceMod = await import(pathToFileURL(RACE).href);

const decode = (s: string): string => s.replace(/&#(\d+);/g, (_m, n) => String.fromCharCode(Number(n)));
function tokens(html: string): string[] {
  const out: string[] = [];
  const re = /<button([^>]*)>([^<]*)<\/button>|<[^>]*>|([^<]+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(html)) !== null) {
    if (m[1] !== undefined) {
      const a = m[1];
      const act = /data-act="([^"]*)"/.exec(a)?.[1] ?? '';
      const cls = (/class="([^"]*)"/.exec(a)?.[1] ?? '').trim();
      const dis = /\sdisabled(\s|$)/.test(a) ? 1 : 0;
      const title = /title="([^"]*)"/.exec(a)?.[1] ?? '';
      out.push(`btn|${act}|${cls}|${dis}|${title}|${decode(m[2])}`);
    } else if (m[3] !== undefined) {
      const t = decode(m[3]).trim();
      if (t) out.push(t);
    }
  }
  return out;
}

const rnd = lcg(0xc0ffee);
const pick = <T,>(a: T[]): T => a[Math.floor(rnd() * a.length)];
const int = (lo: number, hi: number): number => lo + Math.floor(rnd() * (hi - lo + 1));
const names = ['Ada', 'Bob', 'Cy', "O'Hara", 'a&b', 'Zoe <z>', 'driver', 'Über'];
function model(i: number): any {
  const phase = pick(['idle', 'countdown', 'racing', 'done']);
  const sprint = rnd() < 0.3;
  const laps = int(1, 12);
  const n = int(0, 6);
  const drivers = Array.from({ length: n }, (_, k) => {
    const place = rnd() < 0.15 ? 0 : k + 1;
    return {
      name: pick(names),
      place,
      lap: int(0, laps),
      finishedMs: rnd() < 0.4 ? int(30_000, 400_000) : 0,
      bestLapMs: rnd() < 0.8 ? int(15_000, 120_000) : 0,
      progress: Math.round(rnd() * laps * 100) / 100 + (rnd() < 0.2 ? 1 : 0),
      me: false,
      bot: rnd() < 0.5,
    };
  });
  if (n > 0 && rnd() < 0.8) drivers[int(0, n - 1)].me = true;
  const hasOwn = rnd() < 0.7;
  const humans = int(0, 3);
  return {
    phase,
    timerMs: int(0, 400_000),
    laps,
    sprint,
    setup: { laps: int(1, 30), bots: int(0, 5), countdownSec: pick([3, 5, 10]), difficulty: pick(['easy', 'medium', 'hard']) },
    gridSlots: pick([0, 4, 6, 8]),
    humansInKarts: humans,
    here: rnd() < 0.8,
    sound: rnd() < 0.5,
    entries: int(0, 8),
    lit: int(0, 3),
    go: rnd() < 0.3,
    finalLap: rnd() < 0.4,
    recordLapMs: rnd() < 0.7 ? int(15_000, 120_000) : 0,
    recordLapBy: rnd() < 0.7 ? pick(names) : '',
    recordRaceMs: rnd() < 0.5 ? int(60_000, 600_000) : 0,
    recordRaceBy: rnd() < 0.7 ? pick(names) : '',
    kartSpec: pick(['balanced', 'sprinter', 'gripper']),
    gadgets: int(0, 7),
    own: hasOwn
      ? {
          lap: int(0, laps),
          progress: Math.round(rnd() * 150) / 100,
          place: rnd() < 0.2 ? 0 : int(1, 8),
          lastLapMs: rnd() < 0.8 ? int(15_000, 120_000) : 0,
          bestLapMs: rnd() < 0.8 ? int(15_000, 120_000) : 0,
          wrongWay: rnd() < 0.25,
          item: pick([0, 0, 1, 2, 3]),
          shieldSec: rnd() < 0.3 ? Math.round(rnd() * 50) / 10 : 0,
          rescued: rnd() < 0.15,
        }
      : null,
    drivers,
  };
}

const visible = (el: any): boolean => !!el && el.style.display !== 'none';
const race_cases: any[] = [];
for (let i = 0; i < 400; i++) {
  const m = model(i);
  const host = mk();
  const hud = new raceMod.RaceHud(host, () => {});
  (hud as any).update(m);
  const h = hud as any;
  race_cases.push({
    model: m,
    lights: visible(h.lights) ? { go: h.lights.dataset.state.endsWith('g'), lamps: h.lights.children.map((c: any) => c.className) } : null,
    banner: visible(h.banner) ? { text: h.banner.textContent, cls: h.banner.className.replace('pa-race-banner', '').trim() } : null,
    hud: visible(h.hud) ? tokens(h.hud.innerHTML) : null,
    item: visible(h.itemSlot) ? { tokens: tokens(h.itemSlot.innerHTML), armed: h.itemSlot.className.includes('armed'), shield: h.itemSlot.className.includes('shield') } : null,
    board: visible(h.board) ? tokens(h.board.innerHTML) : null,
    setup: visible(h.setup) ? tokens(h.setup.innerHTML) : null,
  });
}
// The model-less call hides everything.
{
  const host = mk();
  const hud = new raceMod.RaceHud(host, () => {});
  (hud as any).update(null);
}

/* ------------------------------------------------------------------------------- perf overlay */
const SCENE = join(REPO, 'client', 'src', 'scenes', 'OfficeScene.ts');
const perf_cases: any[] = [];
{
  for (let i = 0; i < 120; i++) {
    const c = {
      fps: [0, 1, 7.4, 29.5, 59.6, 60, 143.9, 240.2, 1000.5][int(0, 8)] + (rnd() < 0.3 ? rnd() : 0),
      avg0: rnd() < 0.2 ? 0 : rnd() * 3,
      frameMs: rnd() < 0.1 ? 120 : rnd() * 2,
      chars: int(0, 120),
      tex: int(0, 1200),
      pages: int(0, 14),
      frames: int(0, 12000),
      total: rnd() < 0.2 ? 0 : int(1, 25000),
      drawn: 0,
      asleep: rnd() < 0.25,
      idleFrames: int(0, 130),
      errs: rnd() < 0.3 ? int(1, 20) : 0,
    };
    c.drawn = c.total === 0 ? 0 : int(0, c.total);
    const self: any = {
      updateMsAvg: c.avg0,
      perfEl: { textContent: '' },
      game: { loop: { actualFps: c.fps }, textures: { list: Object.fromEntries(Array.from({ length: c.tex }, (_, k) => [`t${k}`, 1])) } },
      characters: { size: c.chars },
      loopAsleep: c.asleep,
      idleFrames: c.idleFrames,
      view: { drawnStatics: () => ({ drawn: c.drawn, total: c.total }) },
    };
    const rec = extractMethod<(this: any, ms: number) => void>(SCENE, 'recordPerf', {
      spriteAtlasPageCount: () => c.pages,
      spriteAtlasFrameCount: () => c.frames,
      frameFailures: () => c.errs,
      IDLE_GRACE_FRAMES: 6,
    });
    rec.fn.call(self, c.frameMs);
    perf_cases.push({ ...c, avg1: self.updateMsAvg, text: self.perfEl.textContent });
  }
}

writeJson(join(OUT, 'ui.json'), {
  meta: { generator: 'native/oracle/pa-ui-hud/gen.mts', tz: process.env.TZ ?? '' },
  linkify: linkify_cases,
  linkifyDev: linkify_dev,
  fmtTime: fmt_cases,
  history: history_cases,
  autocomplete: autocomplete_cases,
  race: race_cases,
  perf: perf_cases,
});
log(`pa-ui-hud: ${linkify_cases.length} linkify, ${fmt_cases.length} fmtTime, ${history_cases.length} history, ${autocomplete_cases.length} autocomplete, ${race_cases.length} race models, ${perf_cases.length} perf lines`);
