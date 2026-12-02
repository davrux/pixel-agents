/**
 * Harness for the Matrix fixtures: the REAL matrix-js-sdk 42.2 and the REAL `MatrixStore` of the
 * TypeScript client, fed recorded `/sync` bodies through a fake `fetch`, with every request the SDK
 * makes recorded. Nothing here talks to a network: the fake homeserver is a function.
 *
 * The store is constructed the way the client constructs it and its private `client` field is set to
 * a client started exactly like `client/src/matrix/client.ts` starts one (memory store, timeline and
 * thread support, lazy-loaded members, detached pending events), minus crypto, which no fixture here
 * needs (an encrypted event simply stays "decrypting").
 */
import { pathToFileURL } from 'node:url';
import { join } from 'node:path';

import { REPO } from './env.mts';

const CLIENT = join(REPO, 'client');

// The store reads `window`/`localStorage`/`document` at import or construction time.
const g = globalThis as any;
g.window = g;
const memory = new Map<string, string>();
g.localStorage = {
  getItem: (k: string) => memory.get(k) ?? null,
  setItem: (k: string, v: string) => void memory.set(k, String(v)),
  removeItem: (k: string) => void memory.delete(k),
  key: () => null,
  length: 0,
};
g.addEventListener = () => {};
g.removeEventListener = () => {};
if (!process.env.PA_FIXTURE_VERBOSE) {
  // The SDK logs every request through console; the generator reports through process.stdout.
  for (const k of ['log', 'info', 'debug', 'warn', 'error', 'trace']) g.console[k] = () => {};
}
g.document = { hidden: false, addEventListener() {}, removeEventListener() {} };

export const sdk: any = await import(pathToFileURL(join(CLIENT, 'node_modules/matrix-js-sdk/lib/index.js')).href);
export const storeModule: any = await import(pathToFileURL(join(CLIENT, 'src/matrix/store.ts')).href);
export const mediaModule: any = await import(pathToFileURL(join(CLIENT, 'src/matrix/media.ts')).href);
export const skinModule: any = await import(pathToFileURL(join(CLIENT, 'src/matrix/matrixSkin.ts')).href);

try {
  sdk.logger.setLevel('silent');
} catch {
  /* logging stays on */
}

process.on('unhandledRejection', () => {});

export const HS = 'https://hs.test';
export const ME = '@me:hs.test';

export interface Recorded {
  method: string;
  /** Path below the origin, e.g. `/_matrix/client/v3/rooms/!r/send/m.room.message/txn`. */
  path: string;
  query: Record<string, string>;
  headers: Record<string, string>;
  body: unknown;
  /** Present for binary bodies: length and sha256 hex. */
  bytes?: { length: number; sha256: string };
}

export interface Route {
  /** Matches against `METHOD path` (no query). */
  match: RegExp;
  status?: number;
  body: unknown | ((req: Recorded) => unknown);
  /** Wait until this resolves before answering. */
  delay?: Promise<unknown>;
}

export interface Harness {
  client: any;
  store: any;
  requests: Recorded[];
  /** Requests excluding the ones the SDK sends on its own at start (versions, filter, pushrules, sync...). */
  since(mark: number): Recorded[];
  addRoutes(routes: Route[]): void;
  stop(): void;
}

const em = (key: string, pattern: string): any => ({ kind: 'event_match', key, pattern });
const rule = (rule_id: string, conditions: any[], actions: any[], extra: any = {}): any => ({ rule_id, default: true, enabled: true, conditions, actions, ...extra });
const NOTIFY = ['notify', { set_tweak: 'sound', value: 'default' }];
const HIGHLIGHT = ['notify', { set_tweak: 'sound', value: 'default' }, { set_tweak: 'highlight' }];
/** The server default push rules of the Matrix spec (what Synapse installs for every account). */
export const PUSH_RULES = {
  global: {
    override: [
      rule('.m.rule.master', [], [], { enabled: false }),
      rule('.m.rule.suppress_notices', [em('content.msgtype', 'm.notice')], []),
      rule('.m.rule.invite_for_me', [em('type', 'm.room.member'), em('content.membership', 'invite'), em('state_key', '@me:hs.test')], NOTIFY),
      rule('.m.rule.member_event', [em('type', 'm.room.member')], []),
      rule('.m.rule.is_user_mention', [{ kind: 'event_property_contains', key: 'content.m\\.mentions.user_ids', value: '@me:hs.test' }], HIGHLIGHT),
      rule('.m.rule.contains_display_name', [{ kind: 'contains_display_name' }], HIGHLIGHT),
      rule('.m.rule.is_room_mention', [{ kind: 'event_property_is', key: 'content.m\\.mentions.room', value: true }, { kind: 'sender_notification_permission', key: 'room' }], HIGHLIGHT),
      rule('.m.rule.roomnotif', [{ kind: 'event_match', key: 'content.body', pattern: '@room' }, { kind: 'sender_notification_permission', key: 'room' }], HIGHLIGHT),
      rule('.m.rule.tombstone', [em('type', 'm.room.tombstone'), em('state_key', '')], HIGHLIGHT),
      rule('.m.rule.reaction', [em('type', 'm.reaction')], []),
      rule('.m.rule.room.server_acl', [em('type', 'm.room.server_acl'), em('state_key', '')], []),
      rule('.m.rule.suppress_edits', [{ kind: 'event_property_is', key: 'content.m\\.relates_to.rel_type', value: 'm.replace' }], []),
    ],
    content: [rule('.m.rule.contains_user_name', [], HIGHLIGHT, { pattern: 'me' })],
    room: [],
    sender: [],
    underride: [
      rule('.m.rule.call', [em('type', 'm.call.invite')], ['notify', { set_tweak: 'sound', value: 'ring' }]),
      rule('.m.rule.encrypted_room_one_to_one', [{ kind: 'room_member_count', is: '2' }, em('type', 'm.room.encrypted')], NOTIFY),
      rule('.m.rule.room_one_to_one', [{ kind: 'room_member_count', is: '2' }, em('type', 'm.room.message')], NOTIFY),
      rule('.m.rule.message', [em('type', 'm.room.message')], ['notify']),
      rule('.m.rule.encrypted', [em('type', 'm.room.encrypted')], ['notify']),
    ],
  },
};

export async function startHarness(opts: {
  syncs: unknown[];
  routes?: Route[];
  versions?: unknown;
  userId?: string;
  /** Account data of the first sync is part of the sync body; nothing extra here. */
}): Promise<Harness> {
  const userId = opts.userId ?? ME;
  const requests: Recorded[] = [];
  const routes: Route[] = [...(opts.routes ?? [])];
  let syncIndex = 0;
  let processed = 0;
  let wake: (() => void) | undefined;
  const never = new Promise<never>(() => {});
  const known = new Map<string, any>();
  for (const body of opts.syncs as any[]) {
    for (const [roomId, room] of Object.entries<any>(body?.rooms?.join ?? {})) {
      for (const e of room.timeline?.events ?? []) known.set(e.event_id, { ...e, room_id: roomId });
    }
  }

  const fetchFn = async (input: any, init: any = {}): Promise<Response> => {
    const url = new URL(typeof input === 'string' ? input : input instanceof URL ? input.href : input.url);
    const method = (init.method ?? 'GET').toUpperCase();
    const path = decodeURIComponent(url.pathname);
    const query: Record<string, string> = {};
    url.searchParams.forEach((v, k) => (query[k] = v));
    const headers: Record<string, string> = {};
    const h = init.headers;
    if (h) {
      const entries: [string, string][] = typeof h.entries === 'function' ? [...h.entries()] : Object.entries(h);
      for (const [k, v] of entries) headers[k.toLowerCase()] = String(v);
    }
    let body: unknown;
    let bytes: Recorded['bytes'];
    const raw = init.body;
    if (typeof raw === 'string') {
      try {
        body = JSON.parse(raw);
      } catch {
        body = raw;
      }
    } else if (raw !== undefined && raw !== null) {
      const buf = Buffer.from(await new Response(raw).arrayBuffer());
      const { createHash } = await import('node:crypto');
      bytes = { length: buf.length, sha256: createHash('sha256').update(buf).digest('hex') };
    }
    const rec: Recorded = { method, path, query, headers, body, ...(bytes ? { bytes } : {}) };
    requests.push(rec);

    const json = (status: number, b: unknown): Response =>
      new Response(JSON.stringify(b), { status, headers: { 'content-type': 'application/json' } });

    for (const r of routes) {
      if (r.match.test(`${method} ${path}`)) {
        if (r.delay) await r.delay;
        const b = typeof r.body === 'function' ? (r.body as (q: Recorded) => unknown)(rec) : r.body;
        return json(r.status ?? 200, b);
      }
    }
    if (/\/_matrix\/client\/versions$/.test(path)) {
      return json(200, opts.versions ?? { versions: ['v1.1', 'v1.4', 'v1.11'], unstable_features: {} });
    }
    if (/\/pushrules\/?$/.test(path)) return json(200, PUSH_RULES);
    if (method === 'POST' && /\/user\/[^/]+\/filter$/.test(path)) return json(200, { filter_id: '1' });
    if (method === 'GET' && /\/user\/[^/]+\/filter\/\w+$/.test(path)) return json(200, {});
    if (method === 'GET' && /\/_matrix\/client\/v3\/sync$/.test(path)) {
      if (syncIndex < opts.syncs.length) return json(200, opts.syncs[syncIndex++]);
      await never;
    }
    // What a homeserver knows about the events it has been told about: /event and the thread relations.
    {
      const em = /\/rooms\/([^/]+)\/event\/([^/]+)$/.exec(path);
      if (method === 'GET' && em) {
        const e = known.get(em[2]!);
        if (e) return json(200, e);
        return json(404, { errcode: 'M_NOT_FOUND', error: 'Event not found.' });
      }
      const rm = /\/rooms\/([^/]+)\/relations\/([^/]+)(?:\/([^/]+))?(?:\/([^/]+))?$/.exec(path);
      if (method === 'GET' && rm) {
        const [, , root, relType] = rm;
        const chunk = [...known.values()]
          .filter((e: any) => e.content?.['m.relates_to']?.event_id === root && (!relType || e.content['m.relates_to'].rel_type === relType))
          .sort((a: any, b: any) => b.origin_server_ts - a.origin_server_ts);
        return json(200, { chunk });
      }
    }
    // The homeserver's answers to the actions the fixtures perform.
    {
      let sent = 0;
      void sent;
      if (method === 'PUT' && /\/rooms\/[^/]+\/send\//.test(path)) return json(200, { event_id: `$srv${requests.length}` });
      if (method === 'PUT' && /\/rooms\/[^/]+\/redact\//.test(path)) return json(200, { event_id: `$srv${requests.length}` });
      if (method === 'PUT' && /\/typing\//.test(path)) return json(200, {});
      if (method === 'POST' && /\/(receipt\/|read_markers)/.test(path)) return json(200, {});
      if (method === 'POST' && /\/media\/v3\/upload$/.test(path)) return json(200, { content_uri: 'mxc://hs.test/uploaded' });
      if (method === 'GET' && /\/rooms\/[^/]+\/messages$/.test(path)) return json(200, { chunk: [], start: 'p1' });
      if (method === 'GET' && /\/rooms\/[^/]+\/threads$/.test(path)) {
        const include = url.searchParams.get('include');
        const roots = new Map<string, any>();
        for (const e of known.values()) {
          const rel = e.content?.['m.relates_to'];
          if (rel?.rel_type === 'm.thread') {
            const r = roots.get(rel.event_id) ?? { count: 0, latest: undefined as any, mine: false };
            r.count++;
            if (!r.latest || e.origin_server_ts > r.latest.origin_server_ts) r.latest = e;
            if (e.sender === userId) r.mine = true;
            roots.set(rel.event_id, r);
          }
        }
        const chunk = [...roots.entries()]
          .filter(([, r]) => include !== 'participated' || r.mine)
          .map(([id, r]) => ({ ...known.get(id), unsigned: { 'm.relations': { 'm.thread': { count: r.count, latest_event: r.latest, current_user_participated: r.mine } } } }))
          .filter((e) => e.event_id);
        return json(200, { chunk });
      }
    }
    if (/\/capabilities$/.test(path)) return json(200, { capabilities: {} });
    if (/\.well-known/.test(path)) return json(404, { errcode: 'M_NOT_FOUND' });
    return json(404, { errcode: 'M_UNRECOGNIZED', error: `no fixture route for ${method} ${path}` });
  };

  const client = sdk.createClient({
    baseUrl: HS,
    accessToken: 'syt_fixture',
    userId,
    deviceId: 'FIXTUREDEV',
    store: new sdk.MemoryStore({ localStorage: undefined }),
    timelineSupport: true,
    useAuthorizationHeader: true,
    fetchFn,
  });

  const done = new Promise<void>((resolve, reject) => {
    const t = setTimeout(() => reject(new Error(`sync did not settle (${processed}/${opts.syncs.length})`)), 20000);
    client.on(sdk.ClientEvent.Sync, (state: string) => {
      if (state === 'PREPARED' || state === 'SYNCING') {
        processed++;
        if (processed >= opts.syncs.length) {
          clearTimeout(t);
          resolve();
        }
      }
      wake?.();
    });
  });
  await client.startClient({
    initialSyncLimit: 20,
    lazyLoadMembers: true,
    threadSupport: true,
    pollTimeout: 30000,
    pendingEventOrdering: sdk.PendingEventOrdering.Detached,
  });
  await done;
  // Let the SDK's own microtask chains (thread creation, receipts) settle.
  await new Promise((r) => setTimeout(r, 50));

  const store = new storeModule.MatrixStore({
    session: { hsBaseUrl: HS, hsOrigin: HS, userId, deviceId: 'FIXTUREDEV', accessToken: 'syt_fixture', savedAt: 0 },
    paUserId: 'fixture',
  });
  store.client = client;
  store.everPrepared = true;
  store.media_ = new mediaModule.MatrixMedia(client);

  return {
    client,
    store,
    requests,
    since: (mark) => requests.slice(mark),
    addRoutes: (r) => void routes.unshift(...r),
    stop: () => client.stopClient(),
  };
}

// ----------------------------------------------------------------------------------------- builders

let seq = 0;
export const resetIds = (): void => void (seq = 0);
export const nextId = (p = 'e'): string => `$${p}${String(++seq).padStart(4, '0')}`;
export const T0 = 1_700_000_000_000;

export const stateEv = (type: string, stateKey: string, content: unknown, sender: string, ts = T0): any => ({
  type,
  state_key: stateKey,
  sender,
  event_id: nextId('s'),
  origin_server_ts: ts,
  content,
});
export const member = (userId: string, membership: string, displayname?: string | null, extra: Record<string, unknown> = {}, sender = userId, ts = T0): any =>
  stateEv(
    'm.room.member',
    userId,
    { membership, ...(displayname === undefined ? {} : displayname === null ? { displayname: null } : { displayname }), ...extra },
    sender,
    ts,
  );
export const roomName = (name: string, sender = ME): any => stateEv('m.room.name', '', { name }, sender);
export const alias = (a: string, sender = ME): any => stateEv('m.room.canonical_alias', '', { alias: a }, sender);
export const create = (sender = ME): any => stateEv('m.room.create', '', { room_version: '10', creator: sender }, sender);
export const encryption = (sender = ME): any =>
  stateEv('m.room.encryption', '', { algorithm: 'm.megolm.v1.aes-sha2' }, sender);

export function msg(sender: string, body: unknown, ts: number, extra: Record<string, unknown> = {}, type = 'm.room.message', id = nextId()): any {
  return {
    type,
    event_id: id,
    sender,
    origin_server_ts: ts,
    content: { msgtype: 'm.text', body, ...extra },
  };
}
export function ev(type: string, sender: string, ts: number, content: unknown, extra: Record<string, unknown> = {}): any {
  return { type, event_id: nextId(), sender, origin_server_ts: ts, content, ...extra };
}

export function roomSync(o: {
  state?: any[];
  timeline?: any[];
  limited?: boolean;
  prevBatch?: string;
  summary?: Record<string, unknown>;
  unread?: { notification_count?: number; highlight_count?: number };
  threadUnread?: Record<string, { notification_count: number; highlight_count: number }>;
  ephemeral?: any[];
  accountData?: any[];
}): any {
  return {
    summary: o.summary ?? {},
    state: { events: o.state ?? [] },
    timeline: { events: o.timeline ?? [], limited: o.limited ?? false, ...(o.prevBatch ? { prev_batch: o.prevBatch } : {}) },
    ephemeral: { events: o.ephemeral ?? [] },
    account_data: { events: o.accountData ?? [] },
    unread_notifications: o.unread ?? {},
    ...(o.threadUnread ? { unread_thread_notifications: o.threadUnread } : {}),
  };
}

export function syncBody(o: {
  next: string;
  join?: Record<string, any>;
  invite?: Record<string, any>;
  leave?: Record<string, any>;
  accountData?: any[];
}): any {
  return {
    next_batch: o.next,
    rooms: { join: o.join ?? {}, invite: o.invite ?? {}, leave: o.leave ?? {} },
    account_data: { events: o.accountData ?? [] },
    to_device: { events: [] },
    device_lists: { changed: [], left: [] },
    device_one_time_keys_count: {},
  };
}

export function inviteRoom(inviter: string, roomName_: string | null, displayname: string | null, isDirect = false): any {
  const events: any[] = [
    stateEv('m.room.member', ME, { membership: 'invite', ...(isDirect ? { is_direct: true } : {}) }, inviter),
  ];
  if (roomName_) events.push(stateEv('m.room.name', '', { name: roomName_ }, inviter));
  if (displayname !== null) events.push(stateEv('m.room.member', inviter, { membership: 'join', displayname }, inviter));
  return { invite_state: { events } };
}
