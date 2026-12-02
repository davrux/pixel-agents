/**
 * Recorded fixtures for pa-conference, from the unchanged TypeScript original (conference.md 8.1).
 *
 * Nothing here re-implements the client: the REAL `LiveKitConference` class is imported and driven
 * with a stub room, so its own `onData`, `sendChat`, `sendReaction`, `requestMute`, `applyVolume`
 * and `ensureTile` produce the numbers; `videoFilters.ts` answers `savedFilter` and the preset
 * table; livekit-client's own `computeVideoEncodings` (its source, imported from node_modules)
 * answers what goes on the wire. Browser globals are stubbed just enough for the imports to load.
 *
 *   native/crates/pa-conference/tools/fixtures.sh          # -> tests/fixtures/oracle.json
 *
 * Time is stubbed (`Date.now`) so `at` and the reaction gap are reproducible.
 */
import { mkdirSync, writeFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = resolve(HERE, '..');
const REPO = resolve(CRATE, '../../..');

// ---- stubs -----------------------------------------------------------------------------------
const store = new Map<string, string>();
const g = globalThis as any;
g.window = g;
g.localStorage = {
  getItem: (k: string) => (store.has(k) ? store.get(k)! : null),
  setItem: (k: string, v: string) => void store.set(k, String(v)),
  removeItem: (k: string) => void store.delete(k),
};
class FakeEl {
  className = '';
  dataset: Record<string, string> = {};
  style: Record<string, string> = {};
  classList = { add() {}, remove() {}, toggle() {} };
  textContent = '';
  title = '';
  children: FakeEl[] = [];
  append(...n: FakeEl[]) { this.children.push(...n); }
  appendChild(n: FakeEl) { this.children.push(n); return n; }
  querySelector() { return null; }
  addEventListener() {}
  remove() {}
}
g.document = { createElement: () => new FakeEl() };
let NOW = 1_700_000_000_000;
Date.now = () => NOW;

const { LiveKitConference } = await import(join(REPO, 'client/src/conference/LiveKitConference.ts'));
const { savedFilter, VIDEO_FILTERS } = await import(join(REPO, 'client/src/conference/videoFilters.ts'));
const { setAudioSettings } = await import(join(REPO, 'client/src/voice/audioSettings.ts'));
const lkRoot = join(REPO, 'node_modules/.pnpm', readdirSync(join(REPO, 'node_modules/.pnpm')).find((d) => d.startsWith('livekit-client@2.22.0'))!, 'node_modules/livekit-client/src');
const { computeVideoEncodings } = await import(join(lkRoot, 'room/participant/publishUtils.ts'));
const { ScreenSharePresets } = await import(join(lkRoot, 'room/track/options.ts'));

const hex = (b: Uint8Array): string => Buffer.from(b).toString('hex');
const unhex = (s: string): Uint8Array => new Uint8Array(Buffer.from(s, 'hex'));
const enc = new TextEncoder();
const tick = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

type Published = { bytes: string; text: string; opts: any };
function make(own = 'me', micOn = true, remotes: Record<string, string> = {}) {
  const events: any[] = [];
  const published: Published[] = [];
  const cb = {
    onState: (s: any) => events.push(['state', { connected: s.connected, camOn: s.camOn, micOn: s.micOn, screenOn: s.screenOn }]),
    onChat: (m: any) => events.push(['chat', m]),
    onReaction: (r: any, who: string) => events.push(['reaction', r.id, who]),
    onNotice: (t: string) => events.push(['notice', t]),
    onParticipants: () => {},
  };
  const conf: any = new LiveKitConference(new FakeEl() as any, new FakeEl() as any, cb);
  const remoteMap = new Map(Object.entries(remotes).map(([id, name]) => [id, { identity: id, name, isMicrophoneEnabled: true, isCameraEnabled: true }]));
  conf.room = {
    state: 'connected',
    remoteParticipants: remoteMap,
    localParticipant: {
      identity: own,
      name: 'Me',
      isMicrophoneEnabled: true,
      isCameraEnabled: true,
      setMicrophoneEnabled: async () => {},
      publishData: (bytes: Uint8Array, opts: any) => published.push({ bytes: hex(bytes), text: Buffer.from(bytes).toString('utf8'), opts }),
    },
  };
  conf.micOn = micOn;
  return { conf, events, published };
}

// ---- 1. decode: onData over a table of payloads --------------------------------------------------
const J = (v: unknown): Uint8Array => enc.encode(JSON.stringify(v));
const raw = (s: string): Uint8Array => enc.encode(s);
const decodeInputs: [string, Uint8Array, { identity: string; name: string } | undefined][] = [
  ['chat', J({ t: 'chat', text: 'hi', at: 1234 }), { identity: 'p1', name: 'Ada' }],
  ['chat without name', J({ t: 'chat', text: 'hi', at: 1234 }), { identity: 'p1', name: '' }],
  ['chat without sender', J({ t: 'chat', text: 'hi', at: 1234 }), undefined],
  ['chat float at', J({ t: 'chat', text: 'hi', at: 1.5 }), { identity: 'p1', name: 'Ada' }],
  ['chat negative at', J({ t: 'chat', text: 'hi', at: -5 }), { identity: 'p1', name: 'Ada' }],
  ['chat at string', J({ t: 'chat', text: 'hi', at: '1234' }), { identity: 'p1', name: 'Ada' }],
  ['chat at null', raw('{"t":"chat","text":"hi","at":null}'), { identity: 'p1', name: 'Ada' }],
  ['chat at missing', J({ t: 'chat', text: 'hi' }), { identity: 'p1', name: 'Ada' }],
  ['chat at bool', J({ t: 'chat', text: 'hi', at: true }), { identity: 'p1', name: 'Ada' }],
  ['chat text number', J({ t: 'chat', text: 5, at: 1 }), { identity: 'p1', name: 'Ada' }],
  ['chat text missing', J({ t: 'chat', at: 1 }), { identity: 'p1', name: 'Ada' }],
  ['chat empty text', J({ t: 'chat', text: '', at: 1 }), { identity: 'p1', name: 'Ada' }],
  ['chat unicode', J({ t: 'chat', text: 'héllo \u{1f600} ‮ rtl', at: 1 }), { identity: 'p1', name: 'Ada' }],
  ['chat html', J({ t: 'chat', text: '<b>x</b> & "q"', at: 1 }), { identity: 'p1', name: 'Ada' }],
  ['chat 100k text', J({ t: 'chat', text: 'x'.repeat(100_000), at: 1 }), { identity: 'p1', name: 'Ada' }],
  ['chat extra keys', J({ t: 'chat', text: 'hi', at: 1, from: 'evil', r: 'up', target: 'me' }), { identity: 'p1', name: 'Ada' }],
  ['chat duplicate key', raw('{"t":"chat","text":"a","text":"b","at":1}'), { identity: 'p1', name: 'Ada' }],
  ['chat with BOM', Uint8Array.from([0xef, 0xbb, 0xbf, ...raw('{"t":"chat","text":"bom","at":1}')]), { identity: 'p1', name: 'Ada' }],
  ['chat lone surrogate escape', raw('{"t":"chat","text":"a\\ud800b","at":1}'), { identity: 'p1', name: 'Ada' }],
  ['chat surrogate pair escape', raw('{"t":"chat","text":"\\ud83d\\ude00","at":1}'), { identity: 'p1', name: 'Ada' }],
  ['chat invalid utf8 in text', Uint8Array.from([...raw('{"t":"chat","text":"a'), 0xff, ...raw('b","at":1}')]), { identity: 'p1', name: 'Ada' }],
  ['chat whitespace around', raw('  \n {"t":"chat","text":"ws","at":1}\n '), { identity: 'p1', name: 'Ada' }],
  ['chat t has wrong case', J({ t: 'Chat', text: 'hi', at: 1 }), { identity: 'p1', name: 'Ada' }],
  ['chat t is array', J({ t: ['chat'], text: 'hi', at: 1 }), { identity: 'p1', name: 'Ada' }],
  ['react up', J({ t: 'react', r: 'up' }), { identity: 'p1', name: 'Ada' }],
  ['react party no name', J({ t: 'react', r: 'party' }), { identity: 'p1', name: '' }],
  ['react without sender', J({ t: 'react', r: 'heart' }), undefined],
  ['react unknown', J({ t: 'react', r: 'boo' }), { identity: 'p1', name: 'Ada' }],
  ['react number', J({ t: 'react', r: 1 }), { identity: 'p1', name: 'Ada' }],
  ['react missing r', J({ t: 'react' }), { identity: 'p1', name: 'Ada' }],
  ['react emoji as id', J({ t: 'react', r: '\u{1f44d}' }), { identity: 'p1', name: 'Ada' }],
  ['react upper', J({ t: 'react', r: 'UP' }), { identity: 'p1', name: 'Ada' }],
  ['mute me', J({ t: 'mute', target: 'me' }), { identity: 'p2', name: 'Bob' }],
  ['mute me no name', J({ t: 'mute', target: 'me' }), { identity: 'p2', name: '' }],
  ['mute me no sender', J({ t: 'mute', target: 'me' }), undefined],
  ['mute other', J({ t: 'mute', target: 'someone' }), { identity: 'p2', name: 'Bob' }],
  ['mute target number', J({ t: 'mute', target: 7 }), { identity: 'p2', name: 'Bob' }],
  ['mute target missing', J({ t: 'mute' }), { identity: 'p2', name: 'Bob' }],
  ['unknown t', J({ t: 'wave' }), { identity: 'p1', name: 'Ada' }],
  ['no t', J({ text: 'hi' }), { identity: 'p1', name: 'Ada' }],
  ['not json', raw('hello'), { identity: 'p1', name: 'Ada' }],
  ['empty', raw(''), { identity: 'p1', name: 'Ada' }],
  ['json null', raw('null'), { identity: 'p1', name: 'Ada' }],
  ['json number', raw('5'), { identity: 'p1', name: 'Ada' }],
  ['json string', raw('"chat"'), { identity: 'p1', name: 'Ada' }],
  ['json array', raw('[{"t":"chat","text":"x"}]'), { identity: 'p1', name: 'Ada' }],
  ['truncated', raw('{"t":"chat","text":"x'), { identity: 'p1', name: 'Ada' }],
  ['trailing garbage', raw('{"t":"chat","text":"x","at":1} x'), { identity: 'p1', name: 'Ada' }],
  ['binary', Uint8Array.from([0, 1, 2, 255, 254]), { identity: 'p1', name: 'Ada' }],
];
const decode: any[] = [];
for (const [label, bytes, sender] of decodeInputs) {
  NOW = 1_700_000_000_000;
  const { conf, events } = make('me', true, {});
  conf.onData(bytes, sender);
  await tick();
  await tick();
  decode.push({ label, bytes: hex(bytes), sender: sender ?? null, events });
}

// ---- 2. encode: the bytes the sender writes ---------------------------------------------------------
const encode: any[] = [];
for (const text of ['hello', '', 'quote " and \\ backslash', 'line\nbreak\ttab', 'ctrl \u0001\u001f', '  ', 'emoji \u{1f600}', 'é', '</script>', 'a'.repeat(500), '\u007f del']) {
  NOW = 1_700_000_000_123;
  const { conf, published, events } = make();
  conf.sendChat(text);
  encode.push({ kind: 'chat', text, at: NOW, published: published.map((p) => ({ bytes: p.bytes, opts: p.opts })), events: events.filter((e) => e[0] === 'chat') });
}
for (const id of ['up', 'heart', 'laugh', 'clap', 'party', 'boo', '', 'UP']) {
  NOW = 1_700_000_000_000;
  const { conf, published, events } = make();
  conf.sendReaction(id);
  encode.push({ kind: 'react', id, published: published.map((p) => ({ bytes: p.bytes, opts: p.opts })), events: events.filter((e) => e[0] === 'reaction') });
}
for (const [target, remotes] of [['p2', { p2: 'Bob' }], ['p2', { p2: '' }], ['ghost', {}], ['me', {}]] as [string, Record<string, string>][]) {
  const { conf, published, events } = make('me', true, remotes);
  conf.requestMute(target);
  encode.push({ kind: 'mute', target, remotes, published: published.map((p) => ({ bytes: p.bytes, opts: p.opts })), events: events.filter((e) => e[0] === 'notice') });
}

// ---- 3. the reaction gap, send and receive share one table -------------------------------------------
const gapSeqs: [string, [string, number][]][] = [
  ['same sender', [['p1', 10_000], ['p1', 10_100], ['p1', 10_899], ['p1', 10_900], ['p1', 11_799], ['p1', 11_800]]],
  ['two senders', [['p1', 10_000], ['p2', 10_001], ['p1', 10_500], ['p2', 10_900], ['p2', 10_901]]],
  ['clock steps back', [['p1', 20_000], ['p1', 19_000], ['p1', 20_900]]],
  ['early clock', [['p1', 500], ['p1', 900], ['p1', 1_799], ['p1', 1_800]]],
];
const gap: any[] = [];
for (const [label, seq] of gapSeqs) {
  const { conf, events } = make();
  const accepted: boolean[] = [];
  for (const [id, t] of seq) {
    NOW = t;
    const before = events.filter((e) => e[0] === 'reaction').length;
    conf.onData(J({ t: 'react', r: 'up' }), { identity: id, name: id });
    accepted.push(events.filter((e) => e[0] === 'reaction').length > before);
  }
  gap.push({ label, seq, accepted });
}
// the gate is shared with sends (own identity included)
{
  const { conf, published } = make();
  const seq: [string, number][] = [['send', 30_000], ['send', 30_500], ['recv-own', 30_600], ['send', 30_900], ['send', 31_500]];
  const out: boolean[] = [];
  for (const [what, t] of seq) {
    NOW = t;
    if (what === 'send') { const n = published.length; conf.sendReaction('up'); out.push(published.length > n); }
    else { const n = (conf as any).lastReaction.size; out.push((conf as any).allowReaction('me')); void n; }
  }
  gap.push({ label: 'send and own receive share the table', seq, accepted: out });
}

// ---- 4. effective volume --------------------------------------------------------------------------------
const volume: any[] = [];
for (const master of [0, 0.5, 1, 1.5, 2]) {
  for (const vol of [undefined, 0, 0.25, 0.5, 1]) {
    for (const muted of [false, true]) {
      store.clear();
      setAudioSettings({ master });
      const { conf } = make();
      const el = { volume: -1 };
      conf.audios.set('sid', { el, identity: 'p1' });
      if (vol !== undefined) conf.peerVolumes.set('p1', vol);
      if (muted) conf.peerMuted.add('p1');
      conf.applyVolume('p1');
      volume.push({ master, vol: vol ?? null, muted, out: el.volume });
    }
  }
}
// setParticipantVolume clamps (non-finite -> 1)
const clamp: any[] = [];
for (const v of [-1, 0, 0.3, 1, 7, Number.NaN, Infinity, -Infinity]) {
  store.clear();
  const { conf } = make();
  conf.setParticipantVolume('p1', v);
  clamp.push({ in: Number.isNaN(v) ? 'NaN' : String(v), out: conf.peerVolumes.get('p1') });
}

// ---- 5. initials, from the tile the real class builds ------------------------------------------------------
const initials: any[] = [];
for (const name of ['ada', 'a', 'Ada Lovelace', 'Ada Byron Lovelace', '  ', '', '  padded   name  ', 'x y', 'élan vital', '\u{1f600}smile', 'ß', '\tA\nB\t', 'a b']) {
  const { conf } = make();
  const t = conf.ensureTile({ identity: 'idX', name, isMicrophoneEnabled: true }, false);
  initials.push({ name, out: t.placeholder.textContent });
}
{
  const { conf } = make();
  const t = conf.ensureTile({ identity: 'me', name: 'ignored', isMicrophoneEnabled: true }, true);
  initials.push({ name: '<local>', out: t.placeholder.textContent });
}

// ---- 6. filter store and presets --------------------------------------------------------------------------------
const filterCases: [string | null, string | null][] = [
  [null, null], ['none', null], ['blur', null], ['blur-strong', null], ['bg-blue', null], ['bg-office', null], ['bg-space', null],
  ['bg-custom', null], ['sepia', null], ['', null], ['BLUR', null], [' blur', null], ['bg-custom', 'data:image/jpeg;base64,AAAA'], ['blur', 'data:image/jpeg;base64,AAAA'],
];
const filters: any[] = [];
for (const [id, img] of filterCases) {
  store.clear();
  if (id !== null) store.set('pa-conf-filter', id);
  if (img !== null) store.set('pa-conf-filter-image', img);
  filters.push({ stored: id, image: img !== null, out: savedFilter() });
}
const presets = VIDEO_FILTERS.map((f: any) => ({ id: f.id, label: f.label, icon: f.icon, kind: f.kind, blurRadius: f.blurRadius ?? null }));

// ---- 7. what goes on the wire: livekit-client's own encodings ---------------------------------------------------------
const enc2 = (e: any[]) => e.map((x) => ({ rid: x.rid ?? '', scaleDown: x.scaleResolutionDownBy ?? 1, maxBitrate: x.maxBitrate ?? 0, maxFramerate: x.maxFramerate ?? 0 }));
const encodings: any[] = [];
for (const [w, h] of [[1280, 720], [1920, 1080], [640, 360], [640, 480], [960, 720], [320, 180], [1920, 1200], [1280, 960], [2560, 1440], [3840, 2160], [480, 270], [176, 144], [720, 1280]] as [number, number][]) {
  encodings.push({ source: 'camera', w, h, out: enc2(computeVideoEncodings(false, w, h, { simulcast: true, videoCodec: 'vp8' })) });
}
for (const [w, h] of [[1920, 1080], [1280, 720], [2560, 1440], [3840, 2160], [800, 600], [1366, 768], [480, 270], [320, 200]] as [number, number][]) {
  encodings.push({ source: 'screen', w, h, out: enc2(computeVideoEncodings(true, w, h, { simulcast: true, videoCodec: 'vp8', screenShareEncoding: ScreenSharePresets.h1080fps15.encoding })) });
}

mkdirSync(join(CRATE, 'tests/fixtures'), { recursive: true });
writeFileSync(join(CRATE, 'tests/fixtures/oracle.json'), JSON.stringify({ source: 'client/src/conference/LiveKitConference.ts, videoFilters.ts, livekit-client 2.22.0 publishUtils.ts, run under tsx with stubbed browser globals', decode, encode, gap, volume, clamp, initials, filters, presets, encodings }, (_k, v) => (typeof v === 'string' ? v.toWellFormed() : v), 1));
console.log(`oracle: ${decode.length} decode, ${encode.length} encode, ${gap.length} gap, ${volume.length} volume, ${initials.length} initials, ${filters.length} filters, ${encodings.length} encodings`);
