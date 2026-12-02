/**
 * pa-shell's golden fixtures, from the TypeScript original (see gen.sh and worker.mts).
 */
import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { NATIVE, REPO, log, writeJson } from '../../tools/lib/env.mts';
import { sliceFunction } from '../../tools/lib/extract.mts';
import { requireVia } from '../../tools/lib/env.mts';

const OUT = join(NATIVE, 'crates', 'pa-shell', 'tests', 'fixtures');
const HERE = fileURLToPath(new URL('.', import.meta.url));
const esbuild = requireVia('tsx', 'esbuild');
const TT = join(REPO, 'desktop/src/timetracking');

/** Runs worker.mts under TZ=zone and returns its document. */
function worker(kind: string, zone: string): any {
  const text = execFileSync(
    process.execPath,
    ['--import', 'tsx', '--import', join(HERE, 'preload.mjs'), join(HERE, 'worker.mts'), kind, zone],
    { env: { ...process.env, TZ: zone }, maxBuffer: 256 * 1024 * 1024, cwd: join(REPO, 'server') },
  ).toString();
  return JSON.parse(text);
}

/* ---- F-01, F-02: the two protocol rules ---------------------------------------------------------------- */
{
  const proto: any = await import(pathToFileURL(join(TT, 'protocol.ts')).href);
  const types = ['COMING', 'LEAVING', 'BREAK', 'HOMEOFFICE', 'BUSINESS_TRIP', 'BUSINESS_DRIVE', 'ON_COMPANY_GROUND', 'CUSTOM_TYPE_1', 'CUSTOM_TYPE_2', 'CUSTOM_TYPE_3'];
  const values: (string | null)[] = [...types, null, 'SOMETHING_ELSE', 'coming'];
  const status: unknown[] = [];
  for (const first of values) for (const last of values) for (const running of [true, false]) status.push({ first, last, running, status: proto.statusFromEntry(first, last, running) });
  const b = (bookingType: string, bookingDirection: string) => ({ bookingType, bookingDirection });
  const lists: unknown[][] = [
    [], ...types.flatMap((t) => [[b(t, 'BEGINNING')], [b(t, 'ENDING')]]),
    [b('COMING', 'BEGINNING'), b('HOMEOFFICE', 'BEGINNING')], [b('HOMEOFFICE', 'BEGINNING'), b('COMING', 'BEGINNING')],
    [b('BREAK', 'ENDING'), b('LEAVING', 'ENDING')], [b('LEAVING', 'ENDING'), b('BREAK', 'ENDING')], [b('BREAK', 'ENDING')],
    [b('BUSINESS_TRIP', 'ENDING')], [b('BUSINESS_TRIP', 'ENDING'), b('BREAK', 'ENDING')], [b('BREAK', 'ENDING'), b('BUSINESS_TRIP', 'ENDING')],
    [b('COMING', 'BEGINNING'), b('COMING', 'BEGINNING')], [b('X', 'BEGINNING'), b('COMING', 'BEGINNING')],
    [b('COMING', 'ENDING'), b('LEAVING', 'BEGINNING')], [b('BREAK', 'BEGINNING'), b('BREAK', 'ENDING')],
    [b('COMING', 'BEGINNING'), b('BREAK', 'ENDING'), b('LEAVING', 'ENDING')], [b('CUSTOM_TYPE_1', 'ENDING'), b('CUSTOM_TYPE_2', 'ENDING')],
    [b('BREAK', 'ENDING'), b('CUSTOM_TYPE_1', 'ENDING'), b('LEAVING', 'ENDING')],
  ];
  const booking: unknown[] = [];
  for (const action of ['start', 'pause', 'end']) for (const allowed of lists) booking.push({ action, allowed, result: proto.bookingForAction(action, allowed) });
  writeJson(join(OUT, 'statuses.json'), { source: 'desktop/src/timetracking/protocol.ts', status, booking });
  log('statuses', status.length, booking.length);
}

/* ---- F-12: writeConfig ------------------------------------------------------------------------------------ */
{
  const main = join(REPO, 'desktop/src/main.ts');
  const fs = await import('node:fs');
  const text = fs.readFileSync(main, 'utf8');
  const take = (name: string): string => {
    const at = text.search(new RegExp(`(?:async\\s+)?function\\s+${name}\\b`));
    if (at < 0) throw new Error(`${name} not found`);
    const sliced = sliceFunction(main, name);
    const start = text.indexOf(sliced, at);
    const prefix = text.slice(Math.max(0, start - 6), start);
    return (/async\s$/.test(prefix) ? 'async ' : '') + sliced;
  };
  const body = ['readConfig', 'writeConfig', 'mergeConfig'].map(take).join('\n');
  const js = esbuild.transformSync(body, { loader: 'ts', target: 'es2022' }).code as string;
  const make = () => {
    const files = new Map<string, string>();
    const env = {
      readFile: async (p: string) => {
        if (!files.has(p)) throw new Error('ENOENT');
        return files.get(p);
      },
      writeFile: async (p: string, data: string) => {
        files.set(p, data);
      },
      configPath: () => '/state/pixel-config.json',
    };
    const factory = new Function('readFile', 'writeFile', 'configPath', `let configWrites = Promise.resolve();\n${js}\nreturn { readConfig, writeConfig };`);
    return { files, api: factory(env.readFile, env.writeFile, env.configPath) as { readConfig(): Promise<unknown>; writeConfig(p: unknown): Promise<void> } };
  };
  const unmark = (p: Record<string, unknown>) => Object.fromEntries(Object.entries(p).map(([k, v]) => [k, v === null ? undefined : v]));
  type Case = { name: string; initial: string | null; patches: Record<string, unknown>[]; concurrent?: boolean };
  // In a patch, JSON null stands for the TypeScript's `undefined` (a key's removal).
  const cases: Case[] = [
    { name: 'empty file, set the server', initial: null, patches: [{ serverUrl: 'https://x.example.com' }] },
    { name: 'server then close-to-tray', initial: null, patches: [{ serverUrl: 'https://x' }, { closeToTray: true }] },
    { name: 'close-to-tray then server (order of first write kept)', initial: null, patches: [{ closeToTray: false }, { serverUrl: 'https://y' }] },
    { name: 'overwrite keeps position', initial: '{"serverUrl":"https://a","closeToTray":true}', patches: [{ serverUrl: 'https://b' }] },
    { name: 'remove the server', initial: '{"serverUrl":"https://a","closeToTray":true}', patches: [{ serverUrl: null }] },
    { name: 'remove a key that is not there', initial: '{"closeToTray":true}', patches: [{ serverUrl: null }] },
    { name: 'remove both', initial: '{"serverUrl":"https://a","closeToTray":true}', patches: [{ serverUrl: null, closeToTray: null }] },
    { name: 'initial order differs from the code order', initial: '{"closeToTray":true,"serverUrl":"https://a"}', patches: [{ closeToTray: false }] },
    { name: 'unknown key in the file is dropped on the next write', initial: '{"serverUrl":"https://a","theme":"dark","closeToTray":true}', patches: [{ closeToTray: false }] },
    { name: 'unknown key in a patch is written', initial: '{"serverUrl":"https://a"}', patches: [{ theme: 'dark' }] },
    { name: 'unknown key in a patch is dropped by the next write', initial: '{"serverUrl":"https://a"}', patches: [{ theme: 'dark' }, { closeToTray: true }] },
    { name: 'corrupt prior content', initial: '{"serverUrl":', patches: [{ closeToTray: true }] },
    { name: 'prior content is an array', initial: '[1,2]', patches: [{ serverUrl: 'https://a' }] },
    { name: 'prior content is null', initial: 'null', patches: [{ serverUrl: 'https://a' }] },
    { name: 'prior content is a string', initial: '"hi"', patches: [{ serverUrl: 'https://a' }] },
    { name: 'bad field types are dropped independently', initial: '{"serverUrl":5,"closeToTray":true}', patches: [{ serverUrl: 'https://a' }] },
    { name: 'bad boolean dropped, string kept', initial: '{"serverUrl":"https://a","closeToTray":"yes"}', patches: [{ serverUrl: 'https://b' }] },
    { name: 'special characters', initial: null, patches: [{ serverUrl: 'https://é.example/ü?q="x"&y=\\\n\t' }] },
    { name: 'unicode separators and emoji', initial: null, patches: [{ serverUrl: 'a b c😀\u0001' }] },
    { name: 'empty string is kept', initial: null, patches: [{ serverUrl: '' }] },
    { name: 'two concurrent writes lose nothing', initial: null, patches: [{ serverUrl: 'https://a' }, { closeToTray: true }], concurrent: true },
    { name: 'two concurrent writes of one key, the second wins', initial: '{"closeToTray":false}', patches: [{ closeToTray: true }, { closeToTray: false }], concurrent: true },
    { name: 'three writes in a row', initial: '{"serverUrl":"https://a"}', patches: [{ closeToTray: true }, { serverUrl: null }, { serverUrl: 'https://c' }] },
  ];
  const rows: unknown[] = [];
  for (const c of cases) {
    const { files, api } = make();
    if (c.initial !== null) files.set('/state/pixel-config.json', c.initial);
    if (c.concurrent) await Promise.all(c.patches.map((p) => api.writeConfig(unmark(p))));
    else for (const p of c.patches) await api.writeConfig(unmark(p));
    const read = await api.readConfig();
    rows.push({ ...c, bytes: files.get('/state/pixel-config.json') ?? null, read });
  }
  // readConfig alone
  const reads: unknown[] = [];
  for (const initial of [null, '', '{}', '{"serverUrl":"s"}', '{"closeToTray":false}', '{"closeToTray":"true"}', '[]', '{"serverUrl":null}', 'not json', '{"serverUrl":"a","closeToTray":true,"x":1}', '﻿{"serverUrl":"a"}']) {
    const { files, api } = make();
    if (initial !== null) files.set('/state/pixel-config.json', initial);
    reads.push({ initial, read: await api.readConfig() });
  }
  writeJson(join(OUT, 'config_merge.json'), { source: 'desktop/src/main.ts readConfig/writeConfig/mergeConfig', cases: rows, reads });
  log('config_merge', rows.length, reads.length);
}

/* ---- the zone-dependent documents ----------------------------------------------------------------------------- */
const zones = ['Europe/Berlin', 'America/St_Johns', 'Asia/Kolkata', 'UTC', 'Pacific/Auckland', 'America/Los_Angeles'];
{
  const docs = zones.map((z) => worker('dates', z));
  writeJson(join(OUT, 'dates.json'), { source: 'desktop/src/timetracking/client.ts', zones: docs });
  log('dates', docs.length);
}
{
  const doc = worker('requests', 'Europe/Berlin');
  writeJson(join(OUT, 'requests.json'), doc);
  log('requests', (doc.requests ?? []).length);
}
{
  const docs = ['Europe/Berlin', 'America/St_Johns', 'Asia/Kolkata', 'UTC', 'Pacific/Auckland'].map((z) => worker('snapshots', z));
  writeJson(join(OUT, 'snapshots.json'), { source: 'desktop/src/timetracking/service.ts refreshStatus', zones: docs });
  log('snapshots', docs.length);
}
{
  const doc = worker('scenarios', 'Europe/Berlin');
  writeJson(join(OUT, 'scenarios.json'), doc);
  log('scenarios', doc.scenarios.length);
}
