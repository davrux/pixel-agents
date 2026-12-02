/**
 * pa-mumble's golden fixtures, from the TypeScript original (see gen.sh). Written to
 * native/crates/pa-mumble/tests/fixtures.
 *
 *   varint.json          encodeVarint / readVarint
 *   protocol.json        every encoder and decoder of protocol.ts, the frame reader, voice packets,
 *                        applyListening
 *   session.json         the REAL MumbleSession (session.ts) against a TLS server that replays a script:
 *                        what the client sent, in order, and every event it emitted
 *   ring.json            PaVoicePlayout (the jitter ring), the worklet string evaluated as written
 *   gate.json            MicGraph's level loop (meter + voice-activity gate), the method as written
 *   talking.json         MumbleVoice.onAudio + emitTree (talking indicator, loss counter), as written
 *   opus_duration.json   opusDurationUs for every TOC byte
 *   settings.json        loadMumbleSettings / saveMumbleSettings (mumble.json bytes)
 *   micgain.json         readMicGain (the one-time lift) over localStorage states
 *
 * Every function is sliced out of its TypeScript file and executed as written
 * (native/tools/lib/extract.mts) or imported; nothing is re-implemented here.
 */
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import tls from 'node:tls';

import { NATIVE, REPO, lcg, log, requireVia, writeJson } from '../../tools/lib/env.mts';
import { extractConst, extractFn, extractMethod, sliceFunction } from '../../tools/lib/extract.mts';

const OUT = join(NATIVE, 'crates', 'pa-mumble', 'tests', 'fixtures');
const MUMBLE = join(REPO, 'desktop/src/mumble');
const MV = join(REPO, 'client/src/voice/MumbleVoice.ts');
const MIC = join(REPO, 'client/src/voice/micGraph.ts');
const SETTINGS = join(MUMBLE, 'settings.ts');
const esbuild = requireVia('tsx', 'esbuild');

const hex = (b: Uint8Array | Buffer | number[]): string => Buffer.from(b as Uint8Array).toString('hex');
const unhex = (h: string): Uint8Array => Uint8Array.from(Buffer.from(h, 'hex'));

const imp = async (f: string): Promise<any> => import(pathToFileURL(join(MUMBLE, f)).href);
const varint = await imp('varint.ts');
const pbmod = await imp('protobuf.ts');
const proto = await imp('protocol.ts');
const { MumbleSession, applyListening } = await imp('session.ts');
const { sanitizeHotkey } = await imp('accelerator.ts');

/* ---- varint ------------------------------------------------------------------------------------- */
{
  const values = [0, 1, 126, 127, 128, 129, 255, 256, 16382, 16383, 16384, 16385, 2097150, 2097151, 2097152, 2097153,
    268435454, 268435455, 268435456, 268435457, 4294967294, 4294967295];
  const rand = lcg(11);
  for (let i = 0; i < 200; i++) values.push(Math.floor(rand() * 2 ** (1 + Math.floor(rand() * 32))));
  const encode = values.map((v) => ({ value: v, hex: hex(varint.encodeVarint(v)) }));
  const decodeInputs = [
    '00', '7f', '8080', 'bfff', 'c04000', 'dfffff', 'e0200000', 'efffffff', 'f010000000', 'f0ffffffff',
    'f400000000ffffffff', 'f40000000000000001', 'f80f', 'f8', 'f8f010000000', 'fc', 'fd', 'fe', 'ff', 'fb', 'f4', 'f43',
    '80', 'c0', 'c04', 'e0', 'e02000', 'f0', 'f0010203', '', '7f00ff', '8080ff', 'f8fc', 'f8f8f8ff', 'f8f8f8f800', 'f4ffffffffffffffff',
  ];
  const decode = decodeInputs.map((h) => {
    try {
      const r = varint.readVarint(unhex(h), 0);
      return { hex: h, value: r.value, next: r.next };
    } catch {
      return { hex: h, throws: true };
    }
  });
  writeJson(join(OUT, 'varint.json'), { source: 'desktop/src/mumble/varint.ts', encode, decode });
  log('varint', encode.length, decode.length);
}

/* ---- protocol ----------------------------------------------------------------------------------- */
const MSG = proto.MSG as Record<string, number>;
{
  const encoders = [
    { fn: 'encodeVersion', args: ['pixel-agents', 'linux', '44.0.0'] },
    { fn: 'encodeVersion', args: ['pixel-agents', 'darwin', 'électron ✓ 1.0'] },
    { fn: 'encodeVersion', args: ['', '', ''] },
    { fn: 'encodeAuthenticate', args: ['player', '', []] },
    { fn: 'encodeAuthenticate', args: ['Zoë 😀', 'sécret', []] },
    { fn: 'encodeAuthenticate', args: ['u', 'p', ['t1', 'tok2']] },
    { fn: 'encodeAuthenticate', args: ['x'.repeat(200), '', []] },
    { fn: 'encodePing', args: [1700000000000] },
    { fn: 'encodePing', args: [0] },
    { fn: 'encodePing', args: [5] },
    { fn: 'encodePing', args: [9007199254740991] },
    { fn: 'encodePermissionQuery', args: [12] },
    { fn: 'encodePermissionQuery', args: [0] },
    { fn: 'encodePermissionQuery', args: [4294967295] },
    { fn: 'encodeTextMessage', args: [3, 'hi'] },
    { fn: 'encodeTextMessage', args: [0, ''] },
    { fn: 'encodeTextMessage', args: [70000, 'grüße 😀'] },
    { fn: 'encodeUserState', args: [{ session: 42, channelId: 7 }] },
    { fn: 'encodeUserState', args: [{ session: 42, selfMute: true, selfDeaf: false }] },
    { fn: 'encodeUserState', args: [{ session: 42, selfMute: false, selfDeaf: true }] },
    { fn: 'encodeUserState', args: [{ session: 42, userId: 0 }] },
    { fn: 'encodeUserState', args: [{ session: 42, listenAdd: [3] }] },
    { fn: 'encodeUserState', args: [{ session: 42, listenRemove: [3] }] },
    { fn: 'encodeUserState', args: [{ session: 300, channelId: 70000, selfMute: true, selfDeaf: true, userId: 5, listenAdd: [1, 2], listenRemove: [9] }] },
    { fn: 'encodeUserState', args: [{}] },
    { fn: 'encodeUserState', args: [{ session: 0 }] },
  ].map((c) => ({ ...c, hex: hex((proto[c.fn] as (...a: unknown[]) => Uint8Array)(...c.args)) }));

  const frames = [
    { type: 3, payload: '0805' }, { type: 1, payload: '' }, { type: 9, payload: '082a2807' }, { type: 65535, payload: 'ff' },
  ].map((f) => ({ ...f, hex: hex(proto.frame(f.type, unhex(f.payload))) }));

  const payloads: Record<string, string[]> = {
    decodeReject: ['', '0804', '08041203616263', '0800', '08ff01', '12026f6b', '0809', '080a', '0804ff', 'ff', '0a7f'],
    decodeServerSync: ['', '082a', '082a1a026869', '082a2005', '082a2000', '08a0021a0548656c6c6f2003', 'ffffff', '082a1a7f', '0a0268'],
    decodeChannelState: ['', '0801', '08011000', '08011a05526f6f74', '08011002 1a054c6f627279 2802'.replace(/ /g, ''), '08051a024142 2a0443 6869'.replace(/ /g, ''),
      '080a1203616263', '0801 4803'.replace(/ /g, ''), '1a026869', 'ffff', '0a7f', '08011a'],
    decodeChannelRemove: ['', '0803', '08ffffffff0f', 'ff'],
    decodeUserState: ['', '082a', '082a1a03626f62', '082a2004', '082a2800', '082a30 01 38 00 40 01 48 01 50 00'.replace(/ /g, ''), '082aa80103a80104',
      '082ab00105', '082aaa0102 0304'.replace(/ /g, ''), '082a1a', 'ffffff', '0a7f', '082a1a0300 8000'.replace(/ /g, ''), '082a2880808080 08'.replace(/ /g, ''),
      '082a1a05 efbbbf41 42'.replace(/ /g, ''), '082a1a02 41ff'.replace(/ /g, ''), '082a1a026263 2a00'.replace(/ /g, '')],
    decodePermissionQuery: ['', '080c', '080c1000', '080c10ffff03', '1801', '0801 1801'.replace(/ /g, ''), '1800', '0800', '0a026869', 'ff'],
    decodeUserRemove: ['', '082a', '082a1a0662616e6e6564', '1a00'],
    decodeTextMessage: ['', '0803 2a026869'.replace(/ /g, ''), '082a', '2a0c68c3a96c6c6f20f09f9880', '0a'],
    decodePermissionDenied: ['', '2801', '2a0309 0a'.replace(/ /g, ''), '22044e6f7065', '2204', '220012 00'.replace(/ /g, ''), '2205 28 01'.replace(/ /g, ''), '28ff01', '22044e6f70652802'],
    decodeCodecVersion: ['', '2000', '2001', '2002', '0801', '22'],
  };
  const decoders: { fn: string; hex: string; out: unknown }[] = [];
  const norm = (v: unknown): unknown => JSON.parse(JSON.stringify(v, (_k, x) => (typeof x === 'bigint' ? Number(x) : x instanceof Uint8Array ? hex(x) : x)));
  for (const [fn, list] of Object.entries(payloads)) {
    for (const h of list) {
      decoders.push({ fn, hex: h, out: norm((proto[fn] as (b: Uint8Array) => unknown)(unhex(h))) ?? null });
    }
  }

  const packAudioCases = [
    [0, '', false], [0, 'aabb', false], [2, 'aa', false], [4, '', true], [1000, '00'.repeat(120), false], [16384, 'aa', false],
    [2097152, 'aa', false], [268435456, 'aa', false], [123456, '', true], [6, '78'.repeat(1024), false], [0, '78'.repeat(8191), false],
  ].map(([seq, op, term]) => ({ seq, opus: op, terminator: term, hex: hex(proto.packAudio(seq as number, unhex(op as string), term as boolean)) }));
  const unpackInputs = [
    '800504a000', '8005040211 22 0102'.replace(/ /g, ''), '', '00050400', '80', '8005', '800504', '80050402', '80050402aa', '800504 05 aabbccddee'.replace(/ /g, ''),
    'a0050400', '60050400', 'e00504a000', '80bfff04a000', '8080 8004 8002 aabb'.replace(/ /g, ''), '80f8 0f04a000'.replace(/ /g, ''), '80fc04a000',
    '80050401aa', '8005040002', '8005 04 c0 4000'.replace(/ /g, ''), '80050440' + 'aa'.repeat(64), '80ff04a000',
  ].map((h) => {
    const r = proto.unpackAudio(unhex(h));
    return { hex: h, out: r ? { session: r.session, sequence: r.sequence, opus: hex(r.opus), terminator: r.terminator } : null };
  });

  const stream = Buffer.concat([
    proto.frame(MSG.PING, unhex('0805')), proto.frame(MSG.UDP_TUNNEL, new Uint8Array(0)), proto.frame(MSG.USER_STATE, unhex('082a2807')),
    proto.frame(MSG.UDP_TUNNEL, unhex('80050402aabb')),
  ]);
  const readerCases: { stream: string; chunks: number[][]; frames: unknown; throws: boolean }[] = [];
  for (const sizes of [[stream.length], ...[1, 2, 3, 5, 6, 7, 11].map((n) => Array(Math.ceil(stream.length / n)).fill(n))]) {
    const r = new proto.FrameReader(1024);
    const out: { type: number; hex: string }[] = [];
    let off = 0;
    for (const s of sizes) {
      for (const f of r.push(stream.subarray(off, off + s))) out.push({ type: f.type, hex: hex(f.payload) });
      off += s;
    }
    readerCases.push({ stream: hex(stream), chunks: [sizes], frames: out, throws: false });
  }
  for (let split = 0; split <= stream.length; split++) {
    const r = new proto.FrameReader(1024);
    const out: { type: number; hex: string }[] = [];
    for (const f of r.push(stream.subarray(0, split))) out.push({ type: f.type, hex: hex(f.payload) });
    for (const f of r.push(stream.subarray(split))) out.push({ type: f.type, hex: hex(f.payload) });
    readerCases.push({ stream: hex(stream), chunks: [[split, stream.length - split]], frames: out, throws: false });
  }
  const oversize: { stream: string; max: number; throws: boolean }[] = [];
  for (const [h, max] of [['0001 00000009', 8], ['0001 00000008 aabbccddeeff0011', 8], ['0001 ffffffff', 8388608], ['0001 00800001', 8388608], ['0001 008000 00', 8388608]] as [string, number][]) {
    const r = new proto.FrameReader(max);
    let threw = false;
    try { r.push(Buffer.from(h.replace(/ /g, ''), 'hex')); } catch { threw = true; }
    oversize.push({ stream: h.replace(/ /g, ''), max, throws: threw });
  }

  const listening = [
    [undefined, [], []], [[], [], []], [[1, 2], [], []], [undefined, [1], []], [[1], [1], []], [[1, 2], [3], [1]], [[1], [], [1]], [[1], [2], [2]],
    [[1, 2, 3], [], [4]], [[5, 6], [6, 5, 7], []], [[1], [3], [3, 1]], [undefined, [], [1]],
  ].map(([cur, add, rem]) => ({ current: cur ?? null, add, remove: rem, out: applyListening(cur as number[] | undefined, add as number[], rem as number[]) }));

  const hotkeys = ['', 'Ctrl+Shift+M', 'Shift+Ctrl+M', 'M', 'F5', 'ctrl+m', 'Ctrl+Alt+Shift+Super+Delete', ' Ctrl+M ', ' Ctrl+M', '﻿Ctrl+M', 'Ctrl+M\u0085', 'Ctrl+F24', 'Ctrl+F25', 'Ctrl+F01', 'Ctrl+Ctrl+M']
    .map((i) => ({ input: i, out: sanitizeHotkey(i) }));
  const rejectTypes = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 99].map((t) => ({ type: t, text: proto.decodeReject(unhex('08' + (t < 128 ? t.toString(16).padStart(2, '0') : '6300'))).reason }));

  writeJson(join(OUT, 'protocol.json'), { source: 'desktop/src/mumble/protocol.ts, session.ts (applyListening), accelerator.ts', encoders, frames, decoders, packAudio: packAudioCases, unpackAudio: unpackInputs, readerCases, oversize, listening, hotkeys, rejectTypes });
  log('protocol', encoders.length, decoders.length, packAudioCases.length, unpackInputs.length);
}

/* ---- session: the real MumbleSession against a scripted TLS server -------------------------------- */
type Step =
  | { server: { type: number; hex: string }[] }
  | { client: string; args: unknown[] }
  | { settle: number };

interface Scenario { name: string; channel?: string; verify?: boolean; steps: Step[]; note: string }

const f = (type: number, h: string): { type: number; hex: string } => ({ type, hex: h });
const pb = (fields: Array<[number, 'v' | 's' | 'b', number | string | boolean]>): string => {
  const w = new pbmod.ProtoWriter();
  for (const [n, t, v] of fields) {
    if (t === 'v') w.varint(n, v as number);
    else if (t === 'b') w.bool(n, v as boolean);
    else w.string(n, v as string);
  }
  return hex(w.finish());
};
const chan = (id: number, parent: number | null, name: string | null, position?: number, desc?: string): { type: number; hex: string } => {
  const l: Array<[number, 'v' | 's' | 'b', number | string | boolean]> = [[1, 'v', id]];
  if (parent !== null) l.push([2, 'v', parent]);
  if (name !== null) l.push([3, 's', name]);
  if (desc !== undefined) l.push([5, 's', desc]);
  if (position !== undefined) l.push([9, 'v', position]);
  return f(MSG.CHANNEL_STATE, pb(l));
};
const usr = (session: number, o: { name?: string; channel?: number; userId?: number; mute?: boolean; deaf?: boolean; suppress?: boolean; selfMute?: boolean; selfDeaf?: boolean; add?: number[]; remove?: number[] }): { type: number; hex: string } => {
  const l: Array<[number, 'v' | 's' | 'b', number | string | boolean]> = [[1, 'v', session]];
  if (o.name !== undefined) l.push([3, 's', o.name]);
  if (o.userId !== undefined) l.push([4, 'v', o.userId]);
  if (o.channel !== undefined) l.push([5, 'v', o.channel]);
  if (o.mute !== undefined) l.push([6, 'b', o.mute]);
  if (o.deaf !== undefined) l.push([7, 'b', o.deaf]);
  if (o.suppress !== undefined) l.push([8, 'b', o.suppress]);
  if (o.selfMute !== undefined) l.push([9, 'b', o.selfMute]);
  if (o.selfDeaf !== undefined) l.push([10, 'b', o.selfDeaf]);
  for (const a of o.add ?? []) l.push([21, 'v', a]);
  for (const r of o.remove ?? []) l.push([22, 'v', r]);
  return f(MSG.USER_STATE, pb(l));
};
const sync = (session: number, welcome: string | null, perms?: number): { type: number; hex: string } => {
  const l: Array<[number, 'v' | 's' | 'b', number | string | boolean]> = [[1, 'v', session]];
  if (welcome !== null) l.push([3, 's', welcome]);
  if (perms !== undefined) l.push([4, 'v', perms]);
  return f(MSG.SERVER_SYNC, pb(l));
};

const scenarios: Scenario[] = [
  {
    name: 'full',
    channel: 'GAMES',
    note: 'handshake, tree, auto-join, every outgoing message, every incoming kind, a malformed frame and an oversized one',
    steps: [
      { server: [
        f(MSG.VERSION, pb([[1, 'v', 0x00010500]])),
        chan(0, 0, 'Root'), chan(1, 0, 'Lobby', 0), chan(2, 0, 'Games', 3, 'play here'), chan(3, 2, 'Chess', 1), chan(4, 2, 'games', 2),
        usr(1, { name: 'alice', channel: 1, userId: 7 }), usr(2, { name: 'me', channel: 0 }),
        usr(3, { name: 'bob', channel: 3, add: [1], selfMute: true }),
        f(MSG.PERMISSION_QUERY, pb([[1, 'v', 1], [2, 'v', 0x800]])),
        sync(2, 'Hello', 0x804),
      ] },
      { settle: 80 },
      { client: 'setSelfState', args: [true, false] },
      { client: 'queryPermissions', args: [1] },
      { client: 'queryPermissions', args: [99] },
      { client: 'setListening', args: [3, true] },
      { client: 'setListening', args: [99, true] },
      { client: 'setListening', args: [3, false] },
      { client: 'joinChannel', args: [1] },
      { client: 'selfRegister', args: [] },
      { client: 'sendAudio', args: ['78010203', false] },
      { client: 'sendAudio', args: ['78010204', false] },
      { client: 'sendAudio', args: ['78010205', false] },
      { client: 'sendAudio', args: ['', true] },
      { client: 'sendAudio', args: ['78ff', false] },
      { client: 'sendAudio', args: ['', true] },
      { client: 'sendText', args: ['hello there'] },
      { settle: 80 },
      { server: [
        usr(2, { channel: 2 }),
        usr(1, { mute: true }),
        usr(1, { deaf: true, suppress: true }),
        usr(3, { remove: [1], selfDeaf: true, add: [2, 3] }),
        usr(3, { name: 'bobby' }),
        usr(9, {}),
        usr(2, { userId: 12 }),
        f(MSG.USER_REMOVE, pb([[1, 'v', 1], [3, 's', 'bye']])),
        f(MSG.USER_REMOVE, pb([[1, 'v', 77]])),
        chan(5, 0, 'Late'), chan(5, null, null, 9), chan(0, null, 'Root2'), chan(6, 99, null),
        f(MSG.CHANNEL_REMOVE, pb([[1, 'v', 5]])),
        f(MSG.PERMISSION_QUERY, pb([[1, 'v', 1], [2, 'v', 0x800]])),
        f(MSG.PERMISSION_QUERY, pb([[3, 'b', true]])),
        f(MSG.PERMISSION_QUERY, pb([[1, 'v', 2], [2, 'v', 8], [3, 'b', true]])),
        f(MSG.PERMISSION_QUERY, pb([[1, 'v', 4]])),
        f(MSG.PERMISSION_DENIED, pb([[4, 's', 'Nope']])),
        f(MSG.PERMISSION_DENIED, pb([[5, 'v', 3]])),
        f(MSG.TEXT_MESSAGE, pb([[1, 'v', 3], [5, 's', 'hi all']])),
        f(MSG.UDP_TUNNEL, '80050402 1122 0102'.replace(/ /g, '')),
        f(MSG.UDP_TUNNEL, '00050402 1122'.replace(/ /g, '')),
        f(MSG.UDP_TUNNEL, '8005 06 a000'.replace(/ /g, '')),
        f(MSG.UDP_TUNNEL, '80'),
        f(MSG.CODEC_VERSION, pb([[4, 'b', false]])),
        f(MSG.PING, pb([[1, 'v', 1]])),
        f(MSG.SERVER_CONFIG, pb([[1, 'v', 5000]])),
        f(99, 'ffff'),
        f(MSG.USER_STATE, 'ffffff'),
        f(MSG.CHANNEL_STATE, ''),
        f(MSG.SERVER_SYNC, pb([[1, 'v', 2], [3, 's', 'again']])),
      ] },
      { settle: 80 },
      { server: [f(MSG.TEXT_MESSAGE, pb([[5, 's', 'last']]))] },
      { settle: 80 },
      { client: 'sendText', args: ['to the current channel'] },
      { settle: 80 },
      { server: [{ type: 1, hex: '' }] },
      { settle: 30 },
    ],
  },
  {
    name: 'reject',
    note: 'a Reject before the sync; nothing after it matters',
    steps: [
      { server: [chan(0, 0, 'Root'), f(MSG.REJECT, pb([[1, 'v', 4]])), chan(1, 0, 'ignored')] },
      { settle: 60 },
    ],
  },
  {
    name: 'reject_reason',
    note: 'a Reject that carries its own reason',
    steps: [{ server: [f(MSG.REJECT, pb([[1, 'v', 2], [2, 's', 'Custom reason']]))] }, { settle: 60 }],
  },
  {
    name: 'oversized',
    note: 'a declared length beyond 8 MiB fails the session',
    steps: [{ server: [{ type: 7, hex: '' }] }, { settle: 20 }, { server: [{ type: 1234, hex: '__oversize__' }] }, { settle: 60 }],
  },
  {
    name: 'nopermission_nochannel',
    channel: 'nowhere',
    note: 'ServerSync without permissions and with a configured channel nobody has; commands before the sync are no-ops',
    steps: [
      { client: 'joinChannel', args: [1] },
      { client: 'sendAudio', args: ['aa', false] },
      { client: 'setSelfState', args: [false, false] },
      { server: [chan(0, 0, 'Root'), chan(1, 0, 'Lobby'), usr(5, { name: 'solo', channel: 1 }), sync(5, null)] },
      { settle: 80 },
      { client: 'sendAudio', args: ['aa', false] },
      { client: 'sendAudio', args: ['bb', false] },
      { client: 'setSelfState', args: [false, true] },
      { settle: 60 },
    ],
  },
  {
    name: 'untrusted',
    verify: false,
    note: 'the pin is refused: certificate-rejected and not one byte sent',
    steps: [{ settle: 120 }],
  },
];

const dir = mkdtempSync(join(tmpdir(), 'pa-mumble-tls-'));
try {
  execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', join(dir, 'key.pem'), '-out', join(dir, 'cert.pem'), '-days', '2', '-subj', '/CN=localhost/O=Fixture'], { stdio: 'ignore' });
  const key = readFileSync(join(dir, 'key.pem'));
  const cert = readFileSync(join(dir, 'cert.pem'));
  const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));

  const recorded: unknown[] = [];
  for (const sc of scenarios) {
    const clientFrames: { type: number; hex: string }[] = [];
    let sockRef: tls.TLSSocket | null = null;
    let acc = Buffer.alloc(0);
    const server = tls.createServer({ key, cert }, (sock) => {
      sockRef = sock;
      sock.on('data', (chunk) => {
        acc = Buffer.concat([acc, chunk]);
        for (;;) {
          if (acc.length < 6) break;
          const len = acc.readUInt32BE(2);
          if (acc.length < 6 + len) break;
          clientFrames.push({ type: acc.readUInt16BE(0), hex: hex(acc.subarray(6, 6 + len)) });
          acc = acc.subarray(6 + len);
        }
      });
      sock.on('error', () => undefined);
    });
    await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
    const port = (server.address() as { port: number }).port;

    const events: { t: string; data: unknown }[] = [];
    const session = new MumbleSession({
      host: '127.0.0.1', port, username: 'player', password: '', tokens: [], channel: sc.channel,
      verifyPeer: async () => sc.verify !== false,
      release: 'pixel-agents', os: 'linux', osVersion: '44.0.0',
    });
    const norm = (v: unknown): unknown => (v === undefined ? null : JSON.parse(JSON.stringify(v, (_k, x) => (x instanceof Uint8Array ? hex(x) : x))));
    for (const name of ['sync', 'channel', 'channelRemove', 'user', 'userRemove', 'audio', 'text', 'permission', 'permissions', 'error', 'close']) {
      session.on(name, (data: unknown) => events.push({ t: name, data: norm(data) }));
    }
    session.connect();
    // The server speaks only once the client has authenticated (version + authenticate arrived).
    const waitFor = async (cond: () => boolean, ms = 3000): Promise<void> => {
      const t0 = Date.now();
      while (!cond() && Date.now() - t0 < ms) await sleep(5);
    };
    if (sc.verify !== false) await waitFor(() => clientFrames.length >= 2);
    for (const step of sc.steps) {
      if ('settle' in step) await sleep(step.settle);
      else if ('client' in step) {
        const args = step.args.map((a, i) => (step.client === 'sendAudio' && i === 0 ? unhex(a as string) : a));
        (session as any)[step.client](...args);
        await sleep(10);
      } else {
        for (const fr of step.server) {
          if (fr.hex === '__oversize__') {
            const h = Buffer.alloc(6);
            h.writeUInt16BE(fr.type, 0);
            h.writeUInt32BE(8 * 1024 * 1024 + 1, 2);
            sockRef?.write(h);
          } else {
            sockRef?.write(proto.frame(fr.type, unhex(fr.hex)));
          }
          await sleep(2);
        }
      }
    }
    await sleep(40);
    session.close();
    await sleep(30);
    server.close();
    recorded.push({ name: sc.name, note: sc.note, channel: sc.channel ?? null, verify: sc.verify !== false, steps: sc.steps, clientFrames, events });
    log('session', sc.name, 'client frames', clientFrames.length, 'events', events.length);
  }
  writeJson(join(OUT, 'session.json'), { source: 'desktop/src/mumble/session.ts', note: 'Ping frames are not recorded: the 15 s interval never fires in a scenario', scenarios: recorded });
} finally {
  rmSync(dir, { recursive: true, force: true });
}

/* ---- the jitter ring ---------------------------------------------------------------------------- */
{
  // A template literal with semicolons of its own: cut it by its backticks and evaluate it as written.
  const wm = /const VOICE_WORKLET = `([\s\S]*?)`;\n/.exec(readFileSync(MV, 'utf8'));
  if (!wm) throw new Error('VOICE_WORKLET not found');
  const worklet = new Function(`return \`${wm[1]}\`;`)() as string;
  const registry: Record<string, new (o: unknown) => any> = {};
  class Base { port = { postMessage(): void {}, onmessage: null as unknown }; }
  new Function('AudioWorkletProcessor', 'registerProcessor', worklet)(Base, (n: string, c: new (o: unknown) => any) => (registry[n] = c));
  const Playout = registry['pa-voice-playout'];
  const configs = [
    { capacity: 24000, target: 3840, max: 12000 },
    { capacity: 1000, target: 200, max: 600 },
    { capacity: 480, target: 128, max: 300 },
  ];
  const scripts: unknown[] = [];
  let seed = 100;
  for (const cfg of configs) {
    for (const mix of [{ push: 0.5, sizes: [960, 480, 120] }, { push: 0.25, sizes: [960, 1920, 100] }, { push: 0.8, sizes: [960, 2400, 50, 7] }, { push: 0.4, sizes: [1, 960, 3000, 30000] }]) {
      const rand = lcg(seed++);
      const ring = new Playout({ processorOptions: cfg });
      let counter = 1;
      const ops: unknown[] = [];
      for (let i = 0; i < 400; i++) {
        if (rand() < mix.push) {
          const n = mix.sizes[Math.floor(rand() * mix.sizes.length)];
          const s = new Float32Array(n);
          for (let k = 0; k < n; k++) s[k] = counter++;
          ring.push(s);
          ops.push({ op: 'push', n, start: counter - n, depth: ring.depth, underruns: ring.underruns, dropped: ring.dropped });
        } else {
          const n = [128, 128, 128, 480, 256, 1][Math.floor(rand() * 6)];
          const out = new Float32Array(n);
          ring.process([], [[out]]);
          let sum = 0;
          for (const x of out) sum += x;
          ops.push({ op: 'process', n, first: out[0], last: out[n - 1], sum, depth: ring.depth, underruns: ring.underruns, dropped: ring.dropped });
        }
      }
      scripts.push({ config: cfg, mix: mix.push, ops });
    }
  }
  writeJson(join(OUT, 'ring.json'), { source: 'client/src/voice/MumbleVoice.ts VOICE_WORKLET (PaVoicePlayout), evaluated as written', scripts }, false);
  log('ring', scripts.length);
}

/* ---- meter and gate ------------------------------------------------------------------------------- */
{
  const fn = extractMethod<(this: any) => void>(MIC, 'startLevelLoop', {
    LEVEL_INTERVAL_MS: extractConst(MIC, 'LEVEL_INTERVAL_MS'),
    GATE_HOLD_MS: extractConst(MIC, 'GATE_HOLD_MS'),
    window: { setInterval: (cb: () => void) => { captured = cb; return 1; } },
    performance: { now: () => clock },
  }).fn;
  let captured: (() => void) | null = null;
  let clock = 0;
  let amp = 0;
  const runs: unknown[] = [];
  const rand = lcg(55);
  for (const threshold of [0, 0.2, 0.5, 0.9, 1.0]) {
    const events: { level: number; gate: boolean | null }[] = [];
    let lastGate: boolean | null = null;
    const self = {
      analyser: { getFloatTimeDomainData: (b: Float32Array) => { for (let i = 0; i < b.length; i++) b[i] = i % 2 === 0 ? amp : -amp; } },
      buf: new Float32Array(512), threshold, openUntil: 0, gateOpen: false, timer: null,
      onLevel: (l: number) => { events.push({ level: l, gate: null }); },
      onGate: (o: boolean) => { lastGate = o; },
    };
    fn.call(self);
    const ticks: unknown[] = [];
    clock = 0;
    for (let i = 0; i < 200; i++) {
      clock += 50 + (rand() < 0.1 ? Math.floor(rand() * 40) : 0);
      amp = rand() < 0.45 ? 0 : rand() < 0.5 ? rand() * 0.9 : 10 ** (-4 + rand() * 4);
      lastGate = null;
      events.length = 0;
      captured!();
      ticks.push({ now: clock, amp, level: events[0].level, edge: lastGate, open: self.gateOpen });
    }
    runs.push({ threshold, ticks });
  }
  writeJson(join(OUT, 'gate.json'), { source: 'client/src/voice/micGraph.ts MicGraph.startLevelLoop, as written', note: 'samples alternate +amp/-amp over 512 samples, so rms == amp', runs }, false);
  log('gate', runs.length);
}

/* ---- opus duration, talking indicator, loss ------------------------------------------------------- */
const opusDurationUs = extractFn<(p: Uint8Array) => number>(MV, 'opusDurationUs', {
  OPUS_CONFIG_US: extractConst(MV, 'OPUS_CONFIG_US'),
  FRAME_US: extractConst(MV, 'FRAME_US', { FRAME_MS: extractConst(MV, 'FRAME_MS') }),
}).fn;
{
  const rows: { hex: string; us: number }[] = [];
  for (let toc = 0; toc < 256; toc++) {
    for (const rest of [[], [0], [1], [0x3f], [0x45], [0xc0], [0x7f, 9]]) {
      const p = Uint8Array.from([toc, ...rest]);
      rows.push({ hex: hex(p), us: opusDurationUs(p) });
    }
  }
  rows.push({ hex: '', us: opusDurationUs(new Uint8Array(0)) });
  writeJson(join(OUT, 'opus_duration.json'), { source: 'client/src/voice/MumbleVoice.ts opusDurationUs', rows }, false);
  log('opus_duration', rows.length);
}
{
  let clock = 0;
  const TALK_HOLD_MS = extractConst(MV, 'TALK_HOLD_MS');
  const peers = new Map<number, any>();
  const trees: { talking: Set<number> }[] = [];
  const self: any = {
    outCtx: {}, masterGain: {}, peers, micOn: false, mic: { open: false }, mySession: 1,
    channels: new Map(), users: new Map(),
    ensurePeer(session: number) {
      let p = peers.get(session);
      if (!p) {
        p = { decoder: { state: 'configured', decode() {} }, tsUs: 0, talkingUntil: 0, lastSeq: -1, lost: 0 };
        peers.set(session, p);
      }
      return p;
    },
    dropPeer(session: number) { peers.delete(session); },
    onTree(t: { talking: Set<number> }) { trees.push(t); },
  };
  class EncodedAudioChunk { constructor(public init: unknown) {} }
  const scope = { performance: { now: () => clock }, TALK_HOLD_MS, EncodedAudioChunk, opusDurationUs, console: { warn() {} } };
  const onAudio = extractMethod<(this: any, a: unknown) => void>(MV, 'onAudio', scope).fn;
  const emitTree = extractMethod<(this: any) => void>(MV, 'emitTree', scope).fn;
  const runs: unknown[] = [];
  for (let r = 0; r < 6; r++) {
    peers.clear();
    const rand = lcg(900 + r);
    const ops: unknown[] = [];
    clock = 0;
    const seqs = new Map<number, number>();
    for (let i = 0; i < 300; i++) {
      clock += Math.floor(rand() * (r % 2 === 0 ? 60 : 400));
      const roll = rand();
      if (roll < 0.7) {
        const session = 2 + Math.floor(rand() * 3);
        let seq = seqs.get(session) ?? 0;
        const skip = rand() < 0.15 ? 2 + Math.floor(rand() * 6) : 0;
        seq += skip;
        const term = rand() < 0.1;
        const empty = term && rand() < 0.5;
        const toc = [0x78, 0x79, 0x7b, 0x08, 0x90, 0xf8][Math.floor(rand() * 6)];
        const opus = empty ? new Uint8Array(0) : Uint8Array.from([toc, rand() < 0.5 ? 0x02 : 0x3f, 1, 2]);
        onAudio.call(self, { session, sequence: seq, terminator: term, opus });
        seqs.set(session, term ? 0 : seq + 2);
        trees.length = 0;
        emitTree.call(self);
        ops.push({ now: clock, op: 'packet', session, sequence: seq, opus: hex(opus), terminator: term, talking: [...trees[0].talking].sort((a, b) => a - b), lost: [...peers].map(([s, p]) => [s, p.lost]) });
      } else {
        trees.length = 0;
        emitTree.call(self);
        ops.push({ now: clock, op: 'tree', talking: [...trees[0].talking].sort((a, b) => a - b) });
      }
    }
    runs.push({ ops });
  }
  writeJson(join(OUT, 'talking.json'), { source: 'client/src/voice/MumbleVoice.ts onAudio + emitTree, as written (ensurePeer is a stub: the real one builds Web Audio nodes)', runs }, false);
  log('talking', runs.length);
}

/* ---- settings ----------------------------------------------------------------------------------- */
{
  const slice = (name: string): string => {
    const src = readFileSync(SETTINGS, 'utf8');
    const m = new RegExp(`(?:export\\s+)?(async\\s+)?function\\s+${name}\\b`).exec(src);
    if (!m) throw new Error(`no ${name}`);
    const text = sliceFunction(SETTINGS, name);
    return (m[1] ? 'async ' : '') + text;
  };
  const compile = (names: string[], scope: Record<string, unknown>): Record<string, any> => {
    const code = names.map((n) => esbuild.transformSync(slice(n).replace(/^export\s+/, ''), { loader: 'ts', target: 'es2022' }).code as string).join('\n');
    const keys = Object.keys(scope);
    return new Function(...keys, `${code}\nreturn { ${names.join(', ')} };`)(...keys.map((k) => scope[k]));
  };
  const defaults = extractConst(SETTINGS, 'DEFAULT_MUMBLE_SETTINGS') as Record<string, unknown>;
  const fileTexts = [
    undefined, '', '{', 'null', '5', '[]', '"x"', '{}',
    JSON.stringify(defaults),
    JSON.stringify({ host: 'mumble.example.com', port: 12345, username: 'Zoë', channel: 'Lobby', certPath: '/x/id.p12', autoConnect: true, hotkeyMuteMic: 'Ctrl+Shift+M', hotkeyDeafen: 'Ctrl+Shift+D' }),
    JSON.stringify({ host: 5, port: '8080', username: 'x'.repeat(100), channel: 'c'.repeat(200), certPath: '', autoConnect: 1, hotkeyMuteMic: 'shift+ctrl+m', hotkeyDeafen: 'Shift+Ctrl+D' }),
    JSON.stringify({ host: '  spaced  ', port: 0, username: ' pad ', channel: null, certPath: 7, autoConnect: 'true' }),
    JSON.stringify({ port: 65536 }), JSON.stringify({ port: 65535 }), JSON.stringify({ port: 1.5 }), JSON.stringify({ port: '0x50' }), JSON.stringify({ port: [80] }), JSON.stringify({ port: true }),
    JSON.stringify({ port: '  443 ' }), JSON.stringify({ port: '1e2' }), JSON.stringify({ port: null }), JSON.stringify({ port: {} }), JSON.stringify({ port: '' }), JSON.stringify({ port: -1 }),
    JSON.stringify({ username: '😀'.repeat(40) }), JSON.stringify({ channel: 'é'.repeat(130) }),
    JSON.stringify({ hotkeyMuteMic: 'Ctrl+M', hotkeyDeafen: 'Ctrl+M', extra: 1 }),
    JSON.stringify({ host: 'h', unknown: { a: 1 } }),
  ];
  const patches: unknown[] = [
    {}, null, 5, 'x', [],
    { host: '  new.example  ' }, { host: 7 }, { host: null }, { host: 'h'.repeat(300) }, { host: ' ﻿h ' },
    { port: 80 }, { port: '99999' }, { port: 'abc' }, { port: 0 }, { port: 65535 },
    { username: '  Bob  ' }, { username: 3 }, { username: '😀'.repeat(40) }, { username: 'a'.repeat(70) },
    { channel: ' Lobby ' }, { channel: 'c'.repeat(200) }, { certPath: '/a/b.p12' }, { certPath: '' }, { certPath: null }, { certPath: 5 },
    { autoConnect: true }, { autoConnect: 'true' }, { autoConnect: false },
    { hotkeyMuteMic: 'Shift+Ctrl+M' }, { hotkeyMuteMic: 'M' }, { hotkeyDeafen: 'Ctrl+Shift+M' }, { hotkeyMuteMic: 'Ctrl+K', hotkeyDeafen: 'Ctrl+K' },
    { hotkeyMuteMic: 'F5', hotkeyDeafen: 'F5' }, { hotkeyDeafen: 5 }, { hotkeyMuteMic: '' },
    { host: 'a', port: 1, username: 'u', channel: 'c', certPath: 'p', autoConnect: true, hotkeyMuteMic: 'Alt+1', hotkeyDeafen: 'Alt+2', password: 'secret', unknown: 1 },
  ];
  const rows: unknown[] = [];
  for (const text of fileTexts) {
    const files = new Map<string, string>();
    if (text !== undefined) files.set('mumble.json', text);
    const writes: string[] = [];
    const scope = {
      readFile: async (p: string) => { if (!files.has(p)) throw new Error('ENOENT'); return files.get(p); },
      writeFile: async (p: string, data: string) => { writes.push(data); files.set(p, data); },
      settingsPath: () => 'mumble.json',
      DEFAULT_MUMBLE_SETTINGS: defaults, sanitizeHotkey,
    } as Record<string, unknown>;
    const first = compile(['str', 'port', 'loadMumbleSettings'], scope);
    const all = compile(['str', 'port', 'loadMumbleSettings', 'saveMumbleSettings'], scope);
    const loaded = await first.loadMumbleSettings();
    const saves: unknown[] = [];
    for (const patch of patches) {
      files.clear();
      if (text !== undefined) files.set('mumble.json', text);
      writes.length = 0;
      // service.ts treats a non-object patch as {} before it reaches saveMumbleSettings.
      const normalised = typeof patch === 'object' && patch !== null ? patch : {};
      const saved = await all.saveMumbleSettings(normalised as Record<string, unknown>);
      saves.push({ patch, saved, written: writes[0] });
    }
    rows.push({ text: text ?? null, loaded, saves });
  }
  writeJson(join(OUT, 'settings.json'), { source: 'desktop/src/mumble/settings.ts loadMumbleSettings / saveMumbleSettings, as written, over an in-memory file', rows }, false);
  log('settings', rows.length, 'files x', patches.length, 'patches');
}

/* ---- the mic-gain lift -------------------------------------------------------------------------- */
{
  const DEFAULT_MIC_GAIN = extractConst(MV, 'DEFAULT_MIC_GAIN');
  const states: Record<string, string>[] = [
    {}, { 'pa-mb-micgain': '2' }, { 'pa-mb-micgain': '2', 'pa-mb-gain-v2': '1' }, { 'pa-mb-micgain': '12' }, { 'pa-mb-micgain': '0' },
    { 'pa-mb-micgain': 'abc' }, { 'pa-mb-micgain': '' }, { 'pa-mb-micgain': '4' }, { 'pa-mb-micgain': '3.9' }, { 'pa-mb-micgain': '20' },
    { 'pa-mb-micgain': '25' }, { 'pa-mb-micgain': 'abc', 'pa-mb-gain-v2': '1' }, { 'pa-mb-gain-v2': '1' }, { 'pa-mb-micgain': '1.5', 'pa-mb-gain-v2': '0' },
    { 'pa-mb-micgain': ' 3 ' }, { 'pa-mb-micgain': '1e1' }, { 'pa-mb-micgain': '-2' }, { 'pa-mb-micgain': 'Infinity' },
  ];
  const rows = states.map((st) => {
    const store = new Map(Object.entries(st));
    const localStorage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => { store.set(k, v); } };
    const fn = extractFn<() => number>(MV, 'readMicGain', { localStorage, DEFAULT_MIC_GAIN }).fn;
    const value = fn();
    return { stored: st, value, after: Object.fromEntries(store) };
  });
  writeJson(join(OUT, 'micgain.json'), { source: 'client/src/voice/MumbleVoice.ts readMicGain, as written', rows }, false);
  log('micgain', rows.length);
}
