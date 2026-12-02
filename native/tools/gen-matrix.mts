/**
 * Golden fixtures for pa-matrix-model, produced by the unchanged TypeScript client and the real
 * matrix-js-sdk 42.2 (see lib/matrix-harness.mts):
 *
 *   fixtures/matrix/rooms.json      store.rooms() / member names / avatar fallback over recorded /sync bodies
 *   fixtures/matrix/timeline.json   store.timeline() / threadTimeline() / threads() / readReceipts() / typing
 *   fixtures/matrix/unread.json     hasUserReadEvent, threadIdForReceipt, fixNotificationCountOnDecryption, count sums
 *   fixtures/matrix/actions.json    the requests store.send/edit/toggleReaction/redact/markRead/paginate/... make
 *   fixtures/matrix/pure.json       previewText, stripReplyFallback, sniffing, content narrowing, media keys, tint/initials,
 *                                   the collator order, mxc -> URL, attachment decryption vectors
 *
 * No server and no network: the homeserver is a function. Run through native/scripts/gen-matrix-fixtures.sh.
 */
import { join } from 'node:path';

import { FIXTURES, lcg, writeJson } from './lib/env.mts';
import {
  ME,
  PUSH_RULES,
  T0,
  alias,
  create,
  encryption,
  ev,
  inviteRoom,
  member,
  mediaModule,
  msg,
  resetIds,
  roomName,
  roomSync,
  sdk,
  skinModule,
  startHarness,
  stateEv,
  storeModule,
  syncBody,
} from './lib/matrix-harness.mts';

const OUT = join(FIXTURES, 'matrix');
/**
 * JSON cannot carry a lone surrogate in a way every parser accepts, and JavaScript truncation can make one
 * (`slice` through an emoji). Such a string is written well-formed (U+FFFD) with a sibling `<key>$lone: true`;
 * the native side cuts before the pair instead (DEV-MXM-02) and the tests know the difference.
 */
function wellFormed(v: any): any {
  if (Array.isArray(v)) return v.map(wellFormed);
  if (v && typeof v === 'object') {
    const o: any = {};
    for (const [k, x] of Object.entries(v)) {
      if (typeof x === 'string' && !x.isWellFormed()) {
        o[k] = x.toWellFormed();
        o[`${k}$lone`] = true;
      } else o[k] = wellFormed(x);
    }
    return o;
  }
  return v;
}
const writeFixture = (path: string, value: unknown): void => writeJson(path, wellFormed(value));
const out = (s: string): void => void process.stdout.write(`[matrix-fixtures] ${s}\n`);
const ALICE = '@alice:hs.test';
const BOB = '@Bob:hs.test';
const CAROL = '@carol:other.org';

/* ======================================================================================== rooms */

interface RoomCase {
  id: string;
  roomId: string;
  room: any;
  kind?: 'join' | 'invite';
}

function roomCases(): RoomCase[] {
  const cases: RoomCase[] = [];
  let n = 0;
  const add = (id: string, state: any[], extra: Parameters<typeof roomSync>[0] = {}): void => {
    const roomId = `!r${String(++n).padStart(3, '0')}:hs.test`;
    cases.push({ id, roomId, room: roomSync({ ...extra, state: [create(), member(ME, 'join', 'Me'), ...state] }) });
  };
  const sum = (heroes: string[] | undefined, j: number, i: number): any => ({
    ...(heroes ? { 'm.heroes': heroes } : {}),
    'm.joined_member_count': j,
    'm.invited_member_count': i,
  });
  add('explicit-name', [roomName('The Room'), member(ALICE, 'join', 'Alice')], { summary: sum([ALICE], 2, 0) });
  add('empty-name-falls-to-alias', [roomName(''), alias('#room:hs.test'), member(ALICE, 'join', 'Alice')], { summary: sum([ALICE], 2, 0) });
  add('alias-only', [alias('#lobby:hs.test')], { summary: sum([], 1, 0) });
  add('dm-hero', [member(ALICE, 'join', 'Alice')], { summary: sum([ALICE], 2, 0) });
  add('dm-hero-no-displayname', [member(ALICE, 'join')], { summary: sum([ALICE], 2, 0) });
  add('dm-hero-null-displayname', [member(ALICE, 'join', null)], { summary: sum([ALICE], 2, 0) });
  add('two-heroes', [member(ALICE, 'join', 'Alice'), member(BOB, 'join', 'Bob')], { summary: sum([ALICE, BOB], 3, 0) });
  add('three-heroes-four-members', [member(ALICE, 'join', 'Alice'), member(BOB, 'join', 'Bob'), member(CAROL, 'join', 'Carol')], { summary: sum([ALICE, BOB, CAROL], 4, 0) });
  add('five-others', [member(ALICE, 'join', 'Alice'), member(BOB, 'join', 'Bob'), member(CAROL, 'join', 'Carol'), member('@d:hs.test', 'join', 'Dee'), member('@e:hs.test', 'join', 'Eve')], { summary: sum([ALICE, BOB, CAROL, '@d:hs.test', '@e:hs.test'], 6, 0) });
  add('two-others-three-members-no-heroes', [member(ALICE, 'join', 'Alice'), member(BOB, 'join', 'Bob')], { summary: sum(undefined, 3, 0) });
  add('no-summary-at-all', [member(ALICE, 'join', 'Alice'), member(BOB, 'invite', 'Bob')]);
  add('no-heroes-seven-members-sorted', ['@z:hs.test', '@a:hs.test', '@B:hs.test', '@_u:hs.test', '@a.b:hs.test', '@a-b:hs.test', '@1:hs.test'].map((u, i) => member(u, 'join', `N${i}`)), {});
  add('invited-counts', [member(ALICE, 'join', 'Alice'), member(BOB, 'invite', 'Bob')], { summary: sum([ALICE, BOB], 2, 1) });
  add('empty-room-alone', [], { summary: sum([], 1, 0) });
  add('empty-room-was-alice', [member(ALICE, 'leave', 'Alice')], { summary: sum([], 1, 0) });
  add('empty-room-was-alice-bob', [member(ALICE, 'leave', 'Alice'), member(BOB, 'ban', 'Bob')], { summary: sum([], 1, 0) });
  add('inviting-third-party', [stateEv('m.room.third_party_invite', 'tok', { display_name: 'carol@example.org', key_validity_url: 'x', public_key: 'y' }, ME)], { summary: sum([], 1, 0) });
  add('functional-members', [member(ALICE, 'join', 'Alice'), member('@bot:hs.test', 'join', 'Bot'), stateEv('io.element.functional_members', '', { service_members: ['@bot:hs.test'] }, ME)], { summary: sum([ALICE, '@bot:hs.test'], 3, 0) });
  add('functional-members-no-heroes', [member(ALICE, 'join', 'Alice'), member('@bot:hs.test', 'join', 'Bot'), stateEv('io.element.functional_members', '', { service_members: ['@bot:hs.test'] }, ME)], {});
  add('hero-not-a-member', [member(ALICE, 'join', 'Alice')], { summary: sum([ALICE, '@ghost:hs.test'], 3, 0) });
  add('hero-is-me', [member(ALICE, 'join', 'Alice')], { summary: sum([ME, ALICE], 2, 0) });
  add('same-displayname', [member(ALICE, 'join', 'Sam'), member(BOB, 'join', 'Sam')], { summary: sum([ALICE, BOB], 3, 0) });
  add('same-displayname-hidden-chars', [member(ALICE, 'join', 'Sam'), member(BOB, 'join', 'S\u200bam')], { summary: sum([ALICE, BOB], 3, 0) });
  add('homoglyph-O-and-0', [member(ALICE, 'join', 'O'), member(BOB, 'join', '0')], { summary: sum([ALICE, BOB], 3, 0) });
  add('displayname-looks-like-mxid', [member(ALICE, 'join', '@bob:evil.org')], { summary: sum([ALICE], 2, 0) });
  add('rtl-override-name', [member(ALICE, 'join', '\u202egnp.exe')], { summary: sum([ALICE], 2, 0) });
  add('ltr-mark-name', [member(ALICE, 'join', 'Al\u200eice')], { summary: sum([ALICE], 2, 0) });
  add('displayname-equals-mxid', [member(ALICE, 'join', ALICE)], { summary: sum([ALICE], 2, 0) });
  add('displayname-only-spaces', [member(ALICE, 'join', '   ')], { summary: sum([ALICE], 2, 0) });
  add('displayname-combining', [member(ALICE, 'join', 'Zoe\u0301'), member(BOB, 'join', 'Zoe')], { summary: sum([ALICE, BOB], 3, 0) });
  add('displayname-with-me-name', [member(ALICE, 'join', 'Me')], { summary: sum([ALICE], 2, 0) });
  add('name-not-a-string', [stateEv('m.room.name', '', { name: 5 }, ME), member(ALICE, 'join', 'Alice')], { summary: sum([ALICE], 2, 0) });
  add('encrypted-dm', [encryption(), member(ALICE, 'join', 'Alice')], { summary: sum([ALICE], 2, 0) });
  add('topic-and-avatar', [stateEv('m.room.avatar', '', { url: 'mxc://hs.test/roomavatar' }, ME), stateEv('m.room.topic', '', { topic: 'Chat' }, ME), roomName('Pic'), member(ALICE, 'join', 'Alice')], { summary: sum([ALICE], 2, 0) });
  add('dm-partner-avatar', [member(ALICE, 'join', 'Alice', { avatar_url: 'mxc://hs.test/alice' })], { summary: sum([ALICE], 2, 0) });
  add('group-no-avatar-fallback', [member(ALICE, 'join', 'Alice', { avatar_url: 'mxc://hs.test/alice' }), member(BOB, 'join', 'Bob'), member(CAROL, 'join', 'Carol')], { summary: sum([ALICE, BOB, CAROL], 4, 0) });
  add('own-is-direct-flag', [member(ME, 'join', 'Me', { is_direct: true }), member(ALICE, 'join', 'Alice'), member(BOB, 'join', 'Bob'), member(CAROL, 'join', 'Carol')], { summary: sum([ALICE, BOB, CAROL], 4, 0) });

  // A deterministic random sweep over the same ingredients.
  const rnd = lcg(0x5eed);
  const pick = <T,>(a: T[]): T => a[Math.floor(rnd() * a.length)]!;
  const names: (string | null | undefined)[] = [
    'Alice', 'Bob', 'Carol', 'alice', 'Ålice', 'Dave (work)', '@fake:evil.org', 'Mark', 'kraM', '\u202egnp.exe', '\u202dabc', '\u200bhidden',
    '  ', '', null, undefined, 'O', '0', 'l', '1', 'Ann Lee', 'Ann  Lee', '😀 Emoji', 'Zoë', 'zoe', 'Zoe\u0301', 'Sam', 'sam', 'S\u0430m', 'Ⅰ', 'Ι',
  ];
  const ids = ['@alice:hs.test', '@Bob:hs.test', '@carol:other.org', '@dave_1:hs.test', '@dave.2:hs.test', '@Zed:hs.test', '@x-y:hs.test', '@Y:hs.test', '@12:hs.test', '@a:hs.test', '@B:hs.test', '@_u:hs.test', '@m:hs.test'];
  const memberships = ['join', 'join', 'join', 'invite', 'leave', 'ban', 'knock'];
  for (let k = 0; k < 160; k++) {
    const nOthers = Math.floor(rnd() * 9);
    const chosen = [...ids].sort(() => rnd() - 0.5).slice(0, nOthers);
    const state: any[] = [];
    const ms = new Map<string, string>();
    for (const u of chosen) {
      const m = pick(memberships);
      ms.set(u, m);
      const dn = pick(names);
      state.push(member(u, m, dn));
    }
    if (rnd() < 0.2) state.push(roomName(pick(['Named', '', 'Ünï', ' '])));
    if (rnd() < 0.15) state.push(alias(pick(['#a:hs.test', '#b:other.org'])));
    if (rnd() < 0.1) state.push(stateEv('io.element.functional_members', '', { service_members: chosen.slice(0, 1) }, ME));
    if (rnd() < 0.08) state.push(stateEv('m.room.third_party_invite', `t${k}`, { display_name: `x${k}@e.org`, key_validity_url: 'x', public_key: 'y' }, ME));
    const joined = 1 + [...ms.values()].filter((m) => m === 'join').length;
    const invited = [...ms.values()].filter((m) => m === 'invite').length;
    const heroPool = [...chosen, ...(rnd() < 0.1 ? ['@ghost:hs.test'] : []), ...(rnd() < 0.05 ? [ME] : [])];
    const heroes = heroPool.sort(() => rnd() - 0.5).slice(0, Math.floor(rnd() * 6));
    const mode = rnd();
    // A homeserver sends an empty hero list only for a room with nobody else; with others it omits the field.
    const heroesOrNone = heroes.length === 0 && chosen.length > 0 ? undefined : heroes;
    const summary = mode < 0.45 ? sum(heroesOrNone, joined, invited) : mode < 0.6 ? sum(heroesOrNone, joined + Math.floor(rnd() * 3), invited) : mode < 0.75 ? sum(undefined, joined, invited) : {};
    add(`random-${k}`, state, { summary });
  }
  return cases;
}

async function genRooms(): Promise<void> {
  resetIds();
  const cases = roomCases();
  const joined: Record<string, any> = {};
  for (const c of cases) joined[c.roomId] = c.room;

  // Rooms with messages: previews, sort order, unread, threads.
  const msgRooms: any = {};
  const add = (roomId: string, o: Parameters<typeof roomSync>[0], state: any[] = []): void => {
    msgRooms[roomId] = roomSync({ ...o, state: [create(), member(ME, 'join', 'Me'), member(ALICE, 'join', 'Alice'), ...state, ...(o.state ?? [])] });
  };
  const long = 'x'.repeat(75) + '😀😀😀😀 and more words after';
  const surrogate = 'a'.repeat(79) + '😀tail';
  add('!p-text:hs.test', { timeline: [msg(ALICE, '  hello\n\n  there\tworld  ', T0 + 10)], summary: { 'm.heroes': [ALICE], 'm.joined_member_count': 2, 'm.invited_member_count': 0 } });
  add('!p-long:hs.test', { timeline: [msg(ALICE, long, T0 + 20)] });
  add('!p-surrogate:hs.test', { timeline: [msg(ALICE, surrogate, T0 + 21)] });
  add('!p-exact80:hs.test', { timeline: [msg(ALICE, 'y'.repeat(80), T0 + 22)] });
  add('!p-81:hs.test', { timeline: [msg(ALICE, 'y'.repeat(81), T0 + 23)] });
  add('!p-image:hs.test', { timeline: [msg(ALICE, 'cat.png', T0 + 30, { msgtype: 'm.image', url: 'mxc://hs.test/img', info: { mimetype: 'image/png', w: 1, h: 1 } })] });
  add('!p-image-nobody:hs.test', { timeline: [msg(ALICE, '', T0 + 31, { msgtype: 'm.image', url: 'mxc://hs.test/img' })] });
  add('!p-file:hs.test', { timeline: [msg(ALICE, 'doc.pdf', T0 + 32, { msgtype: 'm.file', url: 'mxc://hs.test/f' })] });
  add('!p-audio:hs.test', { timeline: [msg(ALICE, 'v.ogg', T0 + 33, { msgtype: 'm.audio', url: 'mxc://hs.test/a' })] });
  add('!p-video-nobody:hs.test', { timeline: [msg(ALICE, '', T0 + 34, { msgtype: 'm.video', url: 'mxc://hs.test/v' })] });
  add('!p-nobody:hs.test', { timeline: [ev('m.room.message', ALICE, T0 + 35, { msgtype: 'm.text' })] });
  add('!p-body-number:hs.test', { timeline: [ev('m.room.message', ALICE, T0 + 36, { msgtype: 'm.text', body: 12 })] });
  add('!p-notice:hs.test', { timeline: [msg(ALICE, 'robot says', T0 + 37, { msgtype: 'm.notice' })] });
  add('!p-emote:hs.test', { timeline: [msg(ALICE, 'waves', T0 + 38, { msgtype: 'm.emote' })] });
  add('!p-unknown-msgtype:hs.test', { timeline: [msg(ALICE, 'weird', T0 + 39, { msgtype: 'org.example.fancy' })] });
  const rm = msg(ALICE, 'gone soon', T0 + 40);
  add('!p-redacted:hs.test', {
    timeline: [{ ...rm, content: {}, unsigned: { redacted_because: { type: 'm.room.redaction', event_id: '$red1', sender: ALICE, origin_server_ts: T0 + 41, redacts: rm.event_id, content: {} } } }],
  });
  add('!p-encrypted:hs.test', { timeline: [ev('m.room.encrypted', ALICE, T0 + 42, { algorithm: 'm.megolm.v1.aes-sha2', ciphertext: 'zzz', session_id: 's', sender_key: 'k', device_id: 'D' })] }, [encryption()]);
  const orig = msg(ALICE, 'original text', T0 + 50);
  add('!p-edit-newest:hs.test', {
    timeline: [orig, ev('m.room.message', ALICE, T0 + 51, { msgtype: 'm.text', body: '* edited text', 'm.new_content': { msgtype: 'm.text', body: 'edited text' }, 'm.relates_to': { rel_type: 'm.replace', event_id: orig.event_id } })],
  });
  const tgt = msg(ALICE, 'target message', T0 + 60);
  add('!p-reply-fallback:hs.test', {
    timeline: [tgt, ev('m.room.message', ALICE, T0 + 61, { msgtype: 'm.text', body: '> <@alice:hs.test> target message\n\nthe real reply', 'm.relates_to': { 'm.in_reply_to': { event_id: tgt.event_id } } })],
  });
  const tgt2 = msg(ALICE, 'target two', T0 + 62);
  add('!p-reply-only-quote:hs.test', {
    timeline: [tgt2, ev('m.room.message', ALICE, T0 + 63, { msgtype: 'm.text', body: '> quoted only\n> more', 'm.relates_to': { 'm.in_reply_to': { event_id: tgt2.event_id } } })],
  });
  const root = msg(ALICE, 'thread root', T0 + 100);
  add('!p-thread-newer:hs.test', {
    timeline: [
      root,
      msg(ALICE, 'main later', T0 + 110),
      ev('m.room.message', ALICE, T0 + 120, { msgtype: 'm.text', body: 'in the thread', 'm.relates_to': { rel_type: 'm.thread', event_id: root.event_id, is_falling_back: true, 'm.in_reply_to': { event_id: root.event_id } } }),
    ],
    unread: { notification_count: 1 },
    threadUnread: { [root.event_id]: { notification_count: 2, highlight_count: 1 } },
  });
  const root2 = msg(ALICE, 'thread root older', T0 + 130);
  add('!p-thread-older:hs.test', {
    timeline: [
      root2,
      ev('m.room.message', ALICE, T0 + 135, { msgtype: 'm.text', body: 'older thread reply', 'm.relates_to': { rel_type: 'm.thread', event_id: root2.event_id } }),
      msg(ALICE, 'main newest', T0 + 140),
    ],
  });
  add('!p-reaction-last:hs.test', { timeline: [msg(ALICE, 'react to me', T0 + 150)] });
  add('!p-unread:hs.test', { timeline: [msg(ALICE, 'old but unread', T0 + 1)], unread: { notification_count: 3, highlight_count: 2 } });
  add('!p-empty-a:hs.test', {});
  add('!p-empty-b:hs.test', {});
  add('!p-state-only:hs.test', { timeline: [stateEv('m.room.topic', '', { topic: 'T' }, ALICE, T0 + 999)] });
  add('!p-same-ts-1:hs.test', { timeline: [msg(ALICE, 'tie', T0 + 500)] });
  add('!p-same-ts-2:hs.test', { timeline: [msg(ALICE, 'tie', T0 + 500)] });
  // The reaction in !p-reaction-last: a reaction event is never the preview.
  const reactTarget = msgRooms['!p-reaction-last:hs.test'].timeline.events[0];
  msgRooms['!p-reaction-last:hs.test'].timeline.events.push(ev('m.reaction', ALICE, T0 + 160, { 'm.relates_to': { rel_type: 'm.annotation', event_id: reactTarget.event_id, key: '👍' } }));
  Object.assign(joined, msgRooms);

  const invites: Record<string, any> = {
    '!inv-dm:hs.test': inviteRoom(ALICE, null, 'Alice', true),
    '!inv-group:hs.test': inviteRoom(BOB, 'Cool group', 'Bob', false),
    '!inv-noname-inviter:hs.test': inviteRoom('@ghost:hs.test', null, null, false),
  };
  const leave: Record<string, any> = { '!left:hs.test': { state: { events: [create(), member(ME, 'leave', 'Me')] }, timeline: { events: [], limited: false }, account_data: { events: [] } } };
  const direct = ev('m.direct', ME, 0, { [ALICE]: ['!p-text:hs.test', '!gone:hs.test'], [BOB]: [cases[3]!.roomId] });
  delete (direct as any).event_id;
  delete (direct as any).origin_server_ts;
  delete (direct as any).sender;

  const body = syncBody({ next: 's1', join: joined, invite: invites, leave, accountData: [direct] });
  const h = await startHarness({ syncs: [body] });
  const rooms = h.store.rooms();
  const members: Record<string, Record<string, any>> = {};
  const fallback: Record<string, string | null> = {};
  const roomInfo: Record<string, any> = {};
  for (const room of h.client.getRooms()) {
    const m: Record<string, any> = {};
    for (const mm of room.currentState.getMembers()) {
      m[mm.userId] = { name: mm.name, membership: mm.membership, rawDisplayName: mm.rawDisplayName, disambiguate: !!mm.disambiguate };
    }
    members[room.roomId] = m;
    fallback[room.roomId] = room.getAvatarFallbackMember()?.userId ?? null;
    const info = h.store.roomInfo(room.roomId);
    if (info) roomInfo[room.roomId] = info;
  }
  writeFixture(join(OUT, 'rooms.json'), {
    source: 'client/src/matrix/store.ts MatrixStore.rooms() over matrix-js-sdk 42.2.0',
    own: ME,
    sync: body,
    caseIds: Object.fromEntries(cases.map((c) => [c.roomId, c.id])),
    rooms,
    members,
    avatarFallback: fallback,
    roomInfo,
  });
  out(`rooms.json: ${rooms.length} rooms`);
  h.stop();
}

/* ====================================================================================== pure */

async function genPure(): Promise<void> {
  // The attachment vectors use fresh keys; a seeded source makes the fixture reproducible.
  const prng = lcg(0xa77ac4);
  (globalThis.crypto as any).getRandomValues = (a: Uint8Array): Uint8Array => {
    for (let i = 0; i < a.length; i++) a[i] = Math.floor(prng() * 256);
    return a;
  };
  const h = await startHarness({ syncs: [syncBody({ next: 's1' })] });
  const store: any = h.store;

  const stripCases = [
    '', 'plain', '>', '> quote', '> a\n> b', '> a\n\nreal', '> a\n\n\n  \nreal\nmore', '>a\n>b\n\n', '> only\n\n  ', 'x\n> not a fallback',
    '> <@a:b> hello\n\nreply', '>\n>\n\nr', '\n> late', '> a\r\n\r\nreal', '> a\n \t \nreal\n',
  ];
  // stripReplyFallback is module-private: drive it through a real reply event on a real store.
  const R = '!strip:hs.test';
  const tgt = msg(ALICE, 'target', T0 + 1);
  const events: any[] = [tgt];
  stripCases.forEach((b, i) => events.push(ev('m.room.message', ALICE, T0 + 10 + i, { msgtype: 'm.text', body: b, 'm.relates_to': { 'm.in_reply_to': { event_id: tgt.event_id } } })));
  const hh = await startHarness({ syncs: [syncBody({ next: 's1', join: { [R]: roomSync({ state: [create(), member(ME, 'join', 'Me'), member(ALICE, 'join', 'Alice')], timeline: events }) } })] });
  const tl = hh.store.timeline(R);
  const stripOut = stripCases.map((input, i) => ({ input, output: tl[i + 1].content.body }));
  hh.stop();

  // previewText through rooms(): one room per body.
  const previewBodies: unknown[] = [
    'plain', '  spaced   out\n\ttext ', 'a'.repeat(80), 'a'.repeat(81), 'é'.repeat(100), '😀'.repeat(41), '😀'.repeat(40), 'a'.repeat(79) + '😀' + 'b', '', '   ', '\u00a0\u00a0nbsp\u2003em\u00a0', 'line1\nline2', 12, null, true,
  ];
  const previews: any[] = [];
  const pjoin: any = {};
  previewBodies.forEach((b, i) => {
    pjoin[`!pv${i}:hs.test`] = roomSync({ state: [create(), member(ME, 'join', 'Me'), member(ALICE, 'join', 'Alice')], timeline: [ev('m.room.message', ALICE, T0 + i, { msgtype: 'm.text', body: b })] });
  });
  const ph = await startHarness({ syncs: [syncBody({ next: 's1', join: pjoin })] });
  const byId = new Map(ph.store.rooms().map((r: any) => [r.roomId, r]));
  previewBodies.forEach((b, i) => previews.push({ body: b, preview: (byId.get(`!pv${i}:hs.test`) as any).preview }));
  ph.stop();

  // Sniffing.
  const png = (w: number, hgt: number): Buffer => {
    const b = Buffer.alloc(33);
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(b, 0);
    b.writeUInt32BE(13, 8);
    b.write('IHDR', 12, 'latin1');
    b.writeUInt32BE(w, 16);
    b.writeUInt32BE(hgt, 20);
    return b;
  };
  const jpeg = (opts: { sof?: number; w?: number; h?: number; padFF?: boolean; sos?: boolean; segLen?: number; app?: number }): Buffer => {
    const parts: number[] = [0xff, 0xd8];
    parts.push(0xff, 0xe0, 0x00, (opts.app ?? 16) & 0xff, ...new Array(Math.max(0, (opts.app ?? 16) - 2)).fill(0));
    if (opts.padFF) parts.push(0xff, 0xff);
    if (opts.sos) parts.push(0xff, 0xda, 0x00, 0x04, 0, 0);
    const sof = opts.sof ?? 0xc0;
    parts.push(0xff, sof, 0x00, opts.segLen ?? 17, 8, (opts.h ?? 20) >> 8, (opts.h ?? 20) & 255, (opts.w ?? 30) >> 8, (opts.w ?? 30) & 255, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1);
    return Buffer.from(parts);
  };
  const gif = (sig: string, w: number, hgt: number, len = 13): Buffer => {
    const b = Buffer.alloc(len);
    b.write(sig, 0, 'latin1');
    if (len >= 10) {
      b.writeUInt16LE(w, 6);
      b.writeUInt16LE(hgt, 8);
    }
    return b;
  };
  const webp = Buffer.concat([Buffer.from('RIFF'), Buffer.from([0, 0, 0, 0]), Buffer.from('WEBP'), Buffer.alloc(8)]);
  const sniffInputs: { name: string; bytes: Buffer }[] = [
    { name: 'png-ok', bytes: png(640, 480) },
    { name: 'png-zero-w', bytes: png(0, 5) },
    { name: 'png-zero-h', bytes: png(5, 0) },
    { name: 'png-23-bytes', bytes: png(1, 1).subarray(0, 23) },
    { name: 'png-24-bytes', bytes: png(1, 1).subarray(0, 24) },
    { name: 'png-bad-ihdr', bytes: (() => { const b = png(1, 1); b.write('IDAT', 12, 'latin1'); return b; })() },
    { name: 'png-magic-only', bytes: png(1, 1).subarray(0, 8) },
    { name: 'jpeg-baseline', bytes: jpeg({}) },
    { name: 'jpeg-progressive', bytes: jpeg({ sof: 0xc2 }) },
    { name: 'jpeg-sof-c4-skipped-then-eof', bytes: jpeg({ sof: 0xc4 }) },
    { name: 'jpeg-c8', bytes: jpeg({ sof: 0xc8 }) },
    { name: 'jpeg-cc', bytes: jpeg({ sof: 0xcc }) },
    { name: 'jpeg-cf', bytes: jpeg({ sof: 0xcf }) },
    { name: 'jpeg-ff-padding', bytes: jpeg({ padFF: true }) },
    { name: 'jpeg-sos-first', bytes: jpeg({ sos: true }) },
    { name: 'jpeg-seg-len-1', bytes: jpeg({ app: 1 }) },
    { name: 'jpeg-zero-dim', bytes: jpeg({ w: 0 }) },
    { name: 'jpeg-truncated', bytes: jpeg({}).subarray(0, 24) },
    { name: 'jpeg-3-bytes', bytes: Buffer.from([0xff, 0xd8, 0xff]) },
    { name: 'jpeg-4-bytes', bytes: Buffer.from([0xff, 0xd8, 0xff, 0xe0]) },
    { name: 'gif89', bytes: gif('GIF89a', 12, 34) },
    { name: 'gif87', bytes: gif('GIF87a', 1, 1) },
    { name: 'gif-zero', bytes: gif('GIF89a', 0, 5) },
    { name: 'gif-9-bytes', bytes: gif('GIF89a', 3, 3, 9) },
    { name: 'gif-10-bytes', bytes: gif('GIF89a', 3, 3, 10) },
    { name: 'gif-bad-sig', bytes: gif('GIF90a', 3, 3) },
    { name: 'webp', bytes: webp },
    { name: 'webp-11-bytes', bytes: webp.subarray(0, 11) },
    { name: 'garbage', bytes: Buffer.from('hello world, not an image at all') },
    { name: 'empty', bytes: Buffer.alloc(0) },
    { name: 'html', bytes: Buffer.from('<!doctype html><svg onload=alert(1)>') },
  ];
  const sniff = sniffInputs.map((c) => ({
    name: c.name,
    hex: c.bytes.toString('hex'),
    image: mediaModule.sniffImage(new Uint8Array(c.bytes)),
    type: mediaModule.sniffImageType(new Uint8Array(c.bytes)),
    isPng: mediaModule.isPng(new Uint8Array(c.bytes)),
  }));

  // sanitizeFilename / declaredType are module-private: reach them through uploadAttachment's content.
  const upl = await startHarness({
    syncs: [syncBody({ next: 's1' })],
    routes: [{ match: /POST .*\/upload$/, body: { content_uri: 'mxc://hs.test/up1' } }],
  });
  const media = (upl.store as any).media_;
  const nameCases = ['photo.png', 'dir/sub/file.txt', 'C:\\Users\\me\\a b.doc', 'ev\u0000il\u001f\u007fname.bin', '   spaced   ', '', 'x'.repeat(130) + '.ext', '😀'.repeat(70), '.hidden', 'trailing/', 'a/b\\', '\n\t'];
  const typeCases = ['', 'text/plain', 'TEXT/PLAIN; charset=utf-8', ' application/pdf ', 'image/svg+xml', 'text/html', 'text/xml', 'application/xml', 'application/xhtml+xml', 'text/javascript', 'application/javascript', 'application/x-sh', 'bad', 'a/b/c', '/x', 'x/', 'application/vnd.ms-excel', 'application/octet-stream', 'x'.repeat(70) + '/y', 'audio/ogg;codecs=opus', 'video/mp4', 'Image/PNG'];
  const fileContents: any[] = [];
  for (const name of nameCases) {
    const f = new File([new Uint8Array([1, 2, 3])], name, { type: 'text/plain' });
    const c = await media.uploadAttachment({ file: f, encrypt: false });
    fileContents.push({ name, body: c.body });
  }
  const typeOut: any[] = [];
  for (const type of typeCases) {
    const f = new File([new Uint8Array([1, 2, 3])], 'f.bin', { type });
    const c = await media.uploadAttachment({ file: f, encrypt: false });
    typeOut.push({ type, mimetype: c.info.mimetype });
  }
  // Uploaded picture content incl. default names.
  const pic = async (bytes: Buffer, name: string): Promise<any> => {
    const f = new File([new Uint8Array(bytes)], name, { type: 'application/x-weird' });
    return media.uploadAttachment({ file: f, encrypt: false });
  };
  const pictures = [
    { name: 'pic.png', bytesHex: png(7, 9).toString('hex'), content: await pic(png(7, 9), 'pic.png') },
    { name: '', bytesHex: png(7, 9).toString('hex'), content: await pic(png(7, 9), '') },
    { name: '', bytesHex: jpeg({}).toString('hex'), content: await pic(jpeg({}), '') },
    { name: '', bytesHex: gif('GIF89a', 5, 6).toString('hex'), content: await pic(gif('GIF89a', 5, 6), '') },
    { name: 'renamed.png', bytesHex: gif('GIF89a', 5, 6).toString('hex'), content: await pic(gif('GIF89a', 5, 6), 'renamed.png') },
  ];
  const tooBig: any = {};
  try {
    await media.uploadAttachment({ file: new File([new Uint8Array(51 * 1024 * 1024)], 'big.bin'), encrypt: false });
  } catch (e: any) {
    tooBig.file = e.message;
  }
  try {
    const bigPng = Buffer.concat([png(5, 5), Buffer.alloc(16 * 1024 * 1024)]);
    await media.uploadAttachment({ file: new File([new Uint8Array(bigPng)], 'big.png'), encrypt: false });
  } catch (e: any) {
    tooBig.picture = e.message;
  }
  try {
    await media.uploadImage({ file: new File([new Uint8Array([1, 2, 3])], 'x.txt'), encrypt: false });
  } catch (e: any) {
    tooBig.notPicture = e.message;
  }
  upl.stop();

  // imageContentOf / fileContentOf / isPlayableVideo / mediaKeyOf.
  const encFile = (extra: any = {}): any => ({ url: 'mxc://hs.test/enc', key: { k: 'AAAA', kty: 'x' }, iv: 'BBBB', hashes: { sha256: 'CCCC' }, ...extra });
  const contents: any[] = [
    { msgtype: 'm.image', body: 'a.png', url: 'mxc://hs.test/a', info: { mimetype: 'image/png', size: 10, w: 5, h: 6 } },
    { msgtype: 'm.image', url: 'mxc://hs.test/a' },
    { msgtype: 'm.image', body: '', url: 'mxc://hs.test/a', info: { mimetype: 5, size: '9', w: -1, h: 0 } },
    { msgtype: 'm.image', body: 'x', url: 'http://evil/a' },
    { msgtype: 'm.image', body: 'x' },
    { msgtype: 'm.image', body: 'e', file: encFile() },
    { msgtype: 'm.image', body: 'e', file: encFile({ v: 'v1' }) },
    { msgtype: 'm.image', body: 'e', file: encFile({ v: 3 }) },
    { msgtype: 'm.image', body: 'e', file: encFile({ url: 'http://x' }) },
    { msgtype: 'm.image', body: 'e', file: { ...encFile(), hashes: {} } },
    { msgtype: 'm.image', body: 'e', file: { ...encFile(), iv: 5 } },
    { msgtype: 'm.image', body: 'e', file: { ...encFile(), key: {} } },
    { msgtype: 'm.image', body: 'both', url: 'mxc://hs.test/plain', file: encFile() },
    { msgtype: 'm.file', body: 'd.pdf', url: 'mxc://hs.test/f', info: { mimetype: 'application/pdf', size: 99 } },
    { msgtype: 'm.file', url: 'mxc://hs.test/f', info: { size: 0 } },
    { msgtype: 'm.file', body: 'neg', url: 'mxc://hs.test/f', info: { size: -4 } },
    { msgtype: 'm.audio', body: 'a.ogg', url: 'mxc://hs.test/au', info: { mimetype: 'audio/ogg', size: 5 } },
    { msgtype: 'm.video', body: 'v.mp4', url: 'mxc://hs.test/v', info: { mimetype: 'video/mp4', size: 5 } },
    { msgtype: 'm.video', body: 'v.mkv', url: 'mxc://hs.test/v', info: { mimetype: 'video/x-matroska', size: 5 } },
    { msgtype: 'm.video', body: 'v.webm', url: 'mxc://hs.test/v', info: { mimetype: 'video/webm' } },
    { msgtype: 'm.video', body: 'v.ogv', url: 'mxc://hs.test/v', info: { mimetype: 'video/ogg' } },
    { msgtype: 'm.video', body: 'upper', url: 'mxc://hs.test/v', info: { mimetype: 'VIDEO/MP4' } },
    { msgtype: 'm.text', body: 'hi' },
    { msgtype: 5 },
    {},
  ];
  const narrow = contents.map((c) => {
    const image = mediaModule.imageContentOf(c);
    const file = mediaModule.fileContentOf(c);
    return {
      content: c,
      image,
      file,
      playable: file ? mediaModule.isPlayableVideo(file) : null,
      key: image ? mediaModule.mediaKeyOf(image) : file ? mediaModule.mediaKeyOf(file) : null,
    };
  });

  // Encrypted attachments: TS-made vectors the native decryptor must open, plus tolerance and failure cases.
  const plain = Buffer.from(Array.from({ length: 1000 }, (_, i) => (i * 7 + 3) & 255));
  const enc = await mediaModule.encryptAttachment(new Uint8Array(plain).buffer);
  const cipher = Buffer.from(enc.ciphertext);
  const file = { url: 'mxc://hs.test/enc1', ...enc.file };
  const decryptCases: any[] = [];
  const tryDecrypt = async (name: string, c: Buffer, f: any): Promise<void> => {
    try {
      const o = await mediaModule.decryptAttachment(new Uint8Array(c).buffer, f);
      decryptCases.push({ name, cipherHex: c.toString('hex'), file: f, ok: Buffer.from(o).toString('hex') });
    } catch (e: any) {
      decryptCases.push({ name, cipherHex: c.toString('hex'), file: f, error: e.message });
    }
  };
  await tryDecrypt('ok', cipher, file);
  await tryDecrypt('padded-hash', cipher, { ...file, hashes: { sha256: file.hashes.sha256 + '=' } });
  await tryDecrypt('urlsafe-hash-and-iv', cipher, { ...file, hashes: { sha256: file.hashes.sha256.replace(/\+/g, '-').replace(/\//g, '_') }, iv: file.iv.replace(/\+/g, '-').replace(/\//g, '_') + '==' });
  await tryDecrypt('v1', cipher, { ...file, v: 'v1' });
  await tryDecrypt('v3', cipher, { ...file, v: 'v3' });
  await tryDecrypt('missing-hash', cipher, { ...file, hashes: {} });
  await tryDecrypt('empty-hash', cipher, { ...file, hashes: { sha256: '' } });
  await tryDecrypt('flipped-bit', Buffer.concat([Buffer.from([cipher[0]! ^ 1]), cipher.subarray(1)]), file);
  await tryDecrypt('truncated', cipher.subarray(0, 999), file);
  // The empty vector: its own ciphertext (empty) with its own key.
  {
    const e = await mediaModule.encryptAttachment(new ArrayBuffer(0));
    decryptCases.push({ name: 'empty-plain', cipherHex: Buffer.from(e.ciphertext).toString('hex'), file: { url: 'mxc://hs.test/e', ...e.file }, ok: '' });
  }
  // Counter behaviour across the 32-bit boundary is out of reach (needs 64 GiB); a 3-block file checks the counter steps.
  const big = Buffer.alloc(16 * 5 + 3, 0xab);
  const e2 = await mediaModule.encryptAttachment(new Uint8Array(big).buffer);
  decryptCases.push({ name: 'multi-block', cipherHex: Buffer.from(e2.ciphertext).toString('hex'), file: { url: 'mxc://hs.test/m', ...e2.file }, ok: big.toString('hex') });

  // mxc -> URL (the SDK's own resolution, used by media.ts).
  const mxcCases = [
    'mxc://hs.test/abc', 'mxc://hs.test:8448/abc', 'mxc://127.0.0.1/abc', 'mxc://[::1]/abc', 'mxc://[::1]:8448/abc', 'mxc://a_b.test/abc', 'mxc://hs.test/a-b_C9',
    'mxc://hs.test/abc/extra', 'mxc://hs.test/', 'mxc://hs.test', 'mxc:///abc', 'mxc://hs.test/a b', 'mxc://hs.test/ab?x=1', 'http://hs.test/abc', 'mxc://hs.test/abc#frag',
    'mxc://' + 'a'.repeat(256) + '/id', 'mxc://hs.test:99999/abc', 'mxc://hs.test:123456/abc', 'mxc://1.2.3.4.5/abc', 'mxc://hs/ü',
  ];
  const mxcOut = mxcCases.map((m) => ({
    mxc: m,
    auth: h.client.mxcUrlToHttp(m, undefined, undefined, undefined, false, true, true),
    legacy: h.client.mxcUrlToHttp(m, undefined, undefined, undefined, false, true, false),
    thumbAuth: h.client.mxcUrlToHttp(m, 64.4, 64.6, 'crop', false, true, true),
    thumbLegacy: h.client.mxcUrlToHttp(m, 64, 64, 'crop', false, true, false),
  }));

  // Avatars.
  const seeds = ['', '@alice:hs.test', '!room:hs.test', '#alias:hs.test', 'Ünï', '😀', '@bob:hs.test', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', '\u00e9\u0301', 'x'.repeat(100)];
  const labels = ['', ' ', '@alice:hs.test', '!room', '#a', '@', '@@x', 'Ann Lee', '  Ann   Lee  Third ', 'ann', 'zoë', 'Zoë Ünï', '😀 Emoji', '😀', '123 456', '_x', '日本語', 'a日', '日 a', '@ #', '#!x', 'A-B', '- -', 'élan vital', 'x y z w', '\u2003 x', '!'];
  const tints = seeds.map((s) => ({ seed: s, tint: skinModule.avatarTint(s) }));
  const initials = labels.map((l) => ({ label: l, initials: skinModule.initialsOf(l) }));

  // The collator order (Intl.Collator() with the default locale) over user ids.
  const lc = lcg(77);
  const alphabet = 'abcXYZ019_.-=/+@:ÄéÉßñ'.split('');
  const collIds: string[] = ['@a:x', '@A:x', '@b:x', '@B:x', '@_a:x', '@.a:x', '@-a:x', '@1:x', '@10:x', '@2:x', '@a1:x', '@a_1:x', '@a.1:x', '@aa:x', '@a:y', '@a:X', '@Z:x', '@é:x', '@e:x', '@f:x', '@ä:x', '@a:xx'];
  for (let i = 0; i < 200; i++) {
    const len = 2 + Math.floor(lc() * 7);
    collIds.push('@' + Array.from({ length: len }, () => alphabet[Math.floor(lc() * alphabet.length)]).join('') + ':hs.test');
  }
  const collator = new Intl.Collator();
  const sorted = [...new Set(collIds)].sort((a, b) => collator.compare(a, b));
  const collPairs: { a: string; b: string; cmp: number }[] = [];
  for (let i = 0; i < 400; i++) {
    const a = collIds[Math.floor(lc() * collIds.length)]!;
    const b = collIds[Math.floor(lc() * collIds.length)]!;
    collPairs.push({ a, b, cmp: Math.sign(collator.compare(a, b)) });
  }
  const lcmp = ['a', 'B', 'b', 'A', 'ä', 'z', 'Z', '1', '', 'é', 'e'].flatMap((a) => ['a', 'B', 'b', 'ä', 'z', '1', '', 'é'].map((b) => ({ a, b, cmp: Math.sign(a.localeCompare(b)) })));

  writeFixture(join(OUT, 'pure.json'), {
    source: 'client/src/matrix (store.ts, media.ts, matrixSkin.ts) under matrix-js-sdk 42.2.0; Node Intl.Collator',
    stripReplyFallback: stripOut,
    previews,
    sniff,
    filenames: fileContents,
    declaredTypes: typeOut,
    pictures,
    uploadRefusals: tooBig,
    narrow,
    decrypt: decryptCases,
    mxc: mxcOut,
    tints,
    initials,
    collator: { sorted, pairs: collPairs, localeCompare: lcmp },
  });
  out(`pure.json written`);
  h.stop();
}


/* ===================================================================================== unread */

async function genUnread(): Promise<void> {
  resetIds();
  const scenarios: any[] = [];
  const R = '!unread:hs.test';
  const thr = (root: string, extra: Record<string, unknown> = {}): any => ({ 'm.relates_to': { rel_type: 'm.thread', event_id: root, ...extra } });
  const run = async (id: string, build: () => { timeline: any[]; ephemeral?: any[]; unread?: any; threadUnread?: any; extraState?: any[] }): Promise<void> => {
    resetIds();
    const b = build();
    const body = syncBody({
      next: 's1',
      join: {
        [R]: roomSync({
          state: [create(), member(ME, 'join', 'Me'), member(ALICE, 'join', 'Alice'), member(BOB, 'join', 'Bob'), ...(b.extraState ?? [])],
          timeline: b.timeline,
          ephemeral: b.ephemeral ?? [],
          unread: b.unread,
          threadUnread: b.threadUnread,
          summary: { 'm.heroes': [ALICE, BOB], 'm.joined_member_count': 3, 'm.invited_member_count': 0 },
        }),
      },
    });
    const h = await startHarness({ syncs: [body] });
    const room = h.client.getRoom(R);
    const evs: any[] = [...room.getLiveTimeline().getEvents(), ...room.getThreads().flatMap((t: any) => t.events)];
    const seen = new Set<string>();
    const events: any[] = [];
    for (const e of evs) {
      if (seen.has(e.getId())) continue;
      seen.add(e.getId());
      const rel = e.getRelation();
      const actions = h.client.getPushActionsForEvent(e, true);
      events.push({
        id: e.getId(),
        sender: e.getSender(),
        type: e.getType(),
        ts: e.getTs(),
        threadRoot: e.threadRootId ?? null,
        isThreadRoot: !!e.isThreadRoot,
        relType: rel?.rel_type ?? null,
        relEventId: rel?.event_id ?? null,
        push: { notify: !!actions?.notify, highlight: !!actions?.tweaks?.highlight },
        receiptThread: sdk.threadIdForReceipt(e),
        read: room.hasUserReadEvent(ME, e.getId()),
      });
    }
    const main = room.getLiveTimeline().getEvents().map((e: any) => e.getId());
    const threads: Record<string, string[]> = {};
    for (const t of room.getThreads()) threads[t.id] = t.events.map((e: any) => e.getId());
    const countsOf = (): any => {
      const o: any = { room: { total: room.getRoomUnreadNotificationCount('total'), highlight: room.getRoomUnreadNotificationCount('highlight') }, threads: {} };
      for (const t of room.getThreads()) {
        const total = room.getThreadUnreadNotificationCount(t.id, 'total');
        const highlight = room.getThreadUnreadNotificationCount(t.id, 'highlight');
        if (total || highlight) o.threads[t.id] = { total, highlight };
      }
      return o;
    };
    const fromSync = countsOf();
    const sums = {
      total: room.getUnreadNotificationCount('total'),
      highlight: room.getUnreadNotificationCount('highlight'),
      roomTotal: room.getRoomUnreadNotificationCount('total'),
      roomHighlight: room.getRoomUnreadNotificationCount('highlight'),
    };
    const storeRoom = h.store.rooms().find((r: any) => r.roomId === R);
    // The recount: counts zeroed, every event "decrypts" in order.
    room.setUnreadNotificationCount('total', 0);
    room.setUnreadNotificationCount('highlight', 0);
    for (const t of room.getThreads()) {
      room.setThreadUnreadNotificationCount(t.id, 'total', 0);
      room.setThreadUnreadNotificationCount(t.id, 'highlight', 0);
    }
    for (const e of evs.filter((x, i) => evs.findIndex((y) => y.getId() === x.getId()) === i)) sdk.fixNotificationCountOnDecryption(h.client, e);
    const recount = countsOf();
    // Receipt targets of the TypeScript store.
    const targets: any = { main: h.store.readTarget(room, R)?.getId() ?? null, threads: {} };
    for (const t of room.getThreads()) targets.threads[t.id] = h.store.readTarget(room, t.id)?.getId() ?? null;
    const receipts = (b.ephemeral ?? []).flatMap((x: any) => Object.entries<any>(x.content).flatMap(([eid, byType]) => Object.entries<any>(byType).flatMap(([, byUser]) => Object.entries<any>(byUser).map(([user, r]) => ({ event: eid, user, thread: r.thread_id ?? null, ts: r.ts })))));
    scenarios.push({ id, own: ME, main, threads, events, receipts, fromSync, sums, rowUnread: storeRoom.unread, rowHighlight: storeRoom.highlight, recount, targets });
    h.stop();
  };
  const root = () => msg(ALICE, 'root', T0 + 10);
  await run('no-receipts', () => ({ timeline: [msg(ALICE, 'a', T0 + 1), msg(BOB, 'b', T0 + 2), msg(ALICE, 'c', T0 + 3)], unread: { notification_count: 3, highlight_count: 0 } }));
  await run('receipt-in-the-middle', () => {
    const e = [msg(ALICE, 'a', T0 + 1), msg(BOB, 'b', T0 + 2), msg(ALICE, 'c', T0 + 3), msg(BOB, 'd', T0 + 4)];
    return { timeline: e, ephemeral: [{ type: 'm.receipt', content: { [e[1].event_id]: { 'm.read': { [ME]: { ts: T0 + 5 } } } } }], unread: { notification_count: 2 } };
  });
  await run('receipt-at-newest', () => {
    const e = [msg(ALICE, 'a', T0 + 1), msg(BOB, 'b', T0 + 2)];
    return { timeline: e, ephemeral: [{ type: 'm.receipt', content: { [e[1].event_id]: { 'm.read': { [ME]: { ts: T0 + 5 } } } } }] };
  });
  await run('i-sent-the-last-event', () => ({ timeline: [msg(ALICE, 'a', T0 + 1), msg(ME, 'mine', T0 + 2)] }));
  await run('mention-highlights', () => ({
    timeline: [msg(ALICE, 'hey Me', T0 + 1, { 'm.mentions': { user_ids: [ME] } }), msg(ALICE, 'plain', T0 + 2, { 'm.mentions': {} }), msg(ALICE, 'notice', T0 + 3, { msgtype: 'm.notice' })],
  }));
  await run('thread-with-receipts', () => {
    const r = root();
    const rep1 = ev('m.room.message', ALICE, T0 + 11, { msgtype: 'm.text', body: 'r1', ...thr(r.event_id, { is_falling_back: true, 'm.in_reply_to': { event_id: r.event_id } }) });
    const rep2 = ev('m.room.message', BOB, T0 + 12, { msgtype: 'm.text', body: 'r2', ...thr(r.event_id) });
    return {
      timeline: [msg(ALICE, 'before', T0 + 1), r, rep1, rep2, msg(BOB, 'after', T0 + 20)],
      ephemeral: [{ type: 'm.receipt', content: { [rep1.event_id]: { 'm.read': { [ME]: { ts: T0 + 30, thread_id: r.event_id } } } } }],
      unread: { notification_count: 2 },
      threadUnread: { [r.event_id]: { notification_count: 1, highlight_count: 0 } },
    };
  });
  await run('thread-root-only-receipt-main', () => {
    const r = root();
    return { timeline: [r], ephemeral: [{ type: 'm.receipt', content: { [r.event_id]: { 'm.read': { [ME]: { ts: T0 + 30, thread_id: 'main' } } } } }] };
  });
  await run('reaction-to-root-and-to-reply', () => {
    const r = root();
    const rep = ev('m.room.message', ALICE, T0 + 11, { msgtype: 'm.text', body: 'r1', ...thr(r.event_id) });
    const react1 = ev('m.reaction', BOB, T0 + 12, { 'm.relates_to': { rel_type: 'm.annotation', event_id: r.event_id, key: '👍' } });
    const react2 = ev('m.reaction', BOB, T0 + 13, { 'm.relates_to': { rel_type: 'm.annotation', event_id: rep.event_id, key: '👍' } });
    return { timeline: [r, rep, react1, react2], unread: { notification_count: 1 } };
  });
  await run('thread-reply-to-reply', () => {
    const r = root();
    const rep = ev('m.room.message', ALICE, T0 + 11, { msgtype: 'm.text', body: 'r1', ...thr(r.event_id) });
    const rep2 = ev('m.room.message', BOB, T0 + 12, { msgtype: 'm.text', body: 'r2', 'm.relates_to': { rel_type: 'm.thread', event_id: r.event_id, is_falling_back: false, 'm.in_reply_to': { event_id: rep.event_id } } });
    return { timeline: [r, rep, rep2], ephemeral: [{ type: 'm.receipt', content: { [rep.event_id]: { 'm.read': { [ME]: { ts: T0 + 30, thread_id: r.event_id } } } } }] };
  });
  await run('dangling-receipt', () => ({
    timeline: [msg(ALICE, 'a', T0 + 1)],
    ephemeral: [{ type: 'm.receipt', content: { $nowhere: { 'm.read': { [ME]: { ts: T0 + 30 } } } } }],
  }));
  await run('unthreaded-receipt-covers-thread-reply', () => {
    const r = root();
    const rep = ev('m.room.message', ALICE, T0 + 11, { msgtype: 'm.text', body: 'r1', ...thr(r.event_id) });
    return { timeline: [r, rep, msg(ALICE, 'later', T0 + 20)], ephemeral: [{ type: 'm.receipt', content: { [rep.event_id]: { 'm.read': { [ME]: { ts: T0 + 30 } } } } }] };
  });
  await run('thread-unread-after-an-old-threaded-receipt', () => {
    const r = root();
    const rep1 = ev('m.room.message', ALICE, T0 + 11, { msgtype: 'm.text', body: 'r1', ...thr(r.event_id) });
    const rep2 = ev('m.room.message', BOB, T0 + 12, { msgtype: 'm.text', body: 'r2', 'm.mentions': { user_ids: [ME] }, ...thr(r.event_id) });
    return {
      timeline: [r, rep1, rep2],
      ephemeral: [{ type: 'm.receipt', content: { [rep1.event_id]: { 'm.read': { [ME]: { ts: T0 + 5, thread_id: r.event_id } } } } }],
      threadUnread: { [r.event_id]: { notification_count: 1, highlight_count: 1 } },
    };
  });
  writeFixture(join(OUT, 'unread.json'), { pushRules: PUSH_RULES, source: 'matrix-js-sdk 42.2.0 models/room-receipts.js, client.js (threadIdForReceipt, fixNotificationCountOnDecryption), store.ts readTarget', scenarios });
  out(`unread.json: ${scenarios.length} scenarios`);
}

/* ====================================================================================== actions */

const ACTION_PATH = /\/send\/|\/redact\/|\/typing\/|\/receipt\/|\/read_markers|\/messages$|\/relations\/|\/threads$|\/media\/v3\/upload$|\/user\/[^/]+\/filter$/;
const norm = (r: any): any => ({
  method: r.method,
  path: r.path.replace(/(\/send\/[^/]+)\/[^/]+$/, '$1/{txn}').replace(/(\/redact\/[^/]+)\/[^/]+$/, '$1/{txn}'),
  query: r.query,
  ...(r.body !== undefined ? { body: r.body } : {}),
  ...(r.bytes ? { bytes: r.bytes } : {}),
  contentType: r.headers['content-type'] ?? null,
  auth: r.headers['authorization'] ? 'Bearer' : null,
});

async function genActions(): Promise<void> {
  const R = '!act:hs.test';
  const RE = '!enc:hs.test';
  const scenarios: any[] = [];
  resetIds();
  const a1 = msg(ALICE, 'alice one', T0 + 10);
  const a2 = msg(ALICE, 'alice two', T0 + 20);
  const m1 = msg(ME, 'my message', T0 + 30, { 'm.mentions': { user_ids: [ALICE] } });
  const react = ev('m.reaction', ME, T0 + 31, { 'm.relates_to': { rel_type: 'm.annotation', event_id: a1.event_id, key: '👍' } });
  const tr = msg(ALICE, 'thread root', T0 + 40);
  const t1 = ev('m.room.message', ALICE, T0 + 41, { msgtype: 'm.text', body: 'alice in thread', 'm.relates_to': { rel_type: 'm.thread', event_id: tr.event_id, is_falling_back: true, 'm.in_reply_to': { event_id: tr.event_id } } });
  const t2 = ev('m.room.message', ME, T0 + 42, { msgtype: 'm.text', body: 'my thread reply', 'm.relates_to': { rel_type: 'm.thread', event_id: tr.event_id, is_falling_back: true, 'm.in_reply_to': { event_id: t1.event_id } } });
  const tro = msg(BOB, 'thread root with nothing loaded', T0 + 50);
  const tw = msg(BOB, 'root of an unopened thread', T0 + 60);
  const tw1 = ev('m.room.message', BOB, T0 + 61, { msgtype: 'm.text', body: 'its reply', 'm.relates_to': { rel_type: 'm.thread', event_id: tw.event_id } });
  const roomBody = (id: string, extraState: any[] = []): any =>
    syncBody({
      next: 's1',
      join: {
        [id]: roomSync({
          state: [create(), member(ME, 'join', 'Me'), member(ALICE, 'join', 'Alice'), member(BOB, 'join', 'Bob'), ...extraState],
          timeline: [a1, a2, m1, react, tr, t1, t2, tro, tw, tw1],
          prevBatch: 'prev-token-1',
          limited: true,
          summary: { 'm.heroes': [ALICE, BOB], 'm.joined_member_count': 3, 'm.invited_member_count': 0 },
        }),
      },
    });
  const png = Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13]), Buffer.from('IHDR'), Buffer.from([0, 0, 0, 7, 0, 0, 0, 9]), Buffer.alloc(9)]);
  const jpgish = Buffer.from('not a picture, just bytes');

  const op = async (id: string, fn: (h: any) => Promise<void>, o: { room?: string; state?: any[]; wait?: number; setup?: (h: any) => void } = {}): Promise<void> => {
    const room = o.room ?? R;
    const body = roomBody(room, o.state ?? []);
    const h = await startHarness({ syncs: [body] });
    o.setup?.(h);
    const mark = h.requests.length;
    let error: string | null = null;
    let result: any = null;
    try {
      result = await fn(h);
    } catch (e: any) {
      error = e?.message ?? String(e);
    }
    await new Promise((r) => setTimeout(r, o.wait ?? 300));
    const requests = h.since(mark).filter((r) => ACTION_PATH.test(r.path)).map(norm);
    // The ciphertext of an encrypted upload depends on a random key: its length is the fact.
    if (o.state?.length) for (const r of requests) if (r.bytes) delete r.bytes.sha256;
    scenarios.push({ id, room, encrypted: !!o.state?.length, sync: body, error, result, requests });
    h.stop();
  };
  const ids = { a1: a1.event_id, a2: a2.event_id, m1: m1.event_id, tr: tr.event_id, t1: t1.event_id, t2: t2.event_id, tro: tro.event_id, tw: tw.event_id, react: react.event_id };

  await op('send-plain', (h) => h.store.send(R, 'hello world'));
  await op('send-bold', (h) => h.store.send(R, 'a **bold** word'));
  await op('send-mention', (h) => h.store.send(R, 'hello @Alice and welcome'));
  await op('send-two-mentions', (h) => h.store.send(R, '@Alice @Bob @Alice again'));
  await op('send-reply', (h) => h.store.send(R, 'my answer', ids.a1));
  await op('send-reply-with-mention', (h) => h.store.send(R, '@Bob look', ids.a1));
  await op('send-reply-to-own', (h) => h.store.send(R, '@Bob self reply', ids.m1));
  await op('send-reply-not-loaded', (h) => h.store.send(R, '@Bob stray reply', '$nowhere'));
  await op('send-in-thread', (h) => h.store.send(R, 'into the thread', undefined, ids.tr));
  await op('send-in-thread-as-reply', (h) => h.store.send(R, 'reply in thread', ids.t1, ids.tr));
  await op('send-in-thread-without-replies', async (h) => {
    // The thread view creates the thread when it opens (store.openThread), so the first reply sees one.
    await h.store.openThread(R, ids.tro);
    await h.store.send(R, 'first reply', undefined, ids.tro);
  });
  await op('edit', (h) => h.store.editMessage(R, ids.m1, 'edited text'));
  await op('edit-adds-mention', (h) => h.store.editMessage(R, ids.m1, 'edited @Alice and @Bob'));
  await op('edit-same-mention', (h) => h.store.editMessage(R, ids.m1, 'again @Alice'));
  await op('edit-in-thread', (h) => h.store.editMessage(R, ids.t2, 'edited thread reply', ids.tr));
  await op('edit-not-loaded', (h) => h.store.editMessage(R, '$nowhere', 'x'));
  await op('react-add', (h) => h.store.toggleReaction(R, ids.a2, '🎉'));
  await op('react-remove-mine', (h) => h.store.toggleReaction(R, ids.a1, '👍'));
  await op('react-second-key', (h) => h.store.toggleReaction(R, ids.a1, '❤️'));
  await op('react-in-thread', (h) => h.store.toggleReaction(R, ids.t1, '🚀', ids.tr));
  await op('redact', (h) => h.store.redact(R, ids.m1));
  await op('redact-in-thread', (h) => h.store.redact(R, ids.t2, ids.tr));
  await op('typing-on', async (h) => h.store.notifyTyping(R, true));
  await op('typing-on-then-off', async (h) => {
    h.store.notifyTyping(R, true);
    await new Promise((r) => setTimeout(r, 100));
    h.store.notifyTyping(R, false);
  });
  await op('typing-off-without-on', async (h) => h.store.notifyTyping(R, false));
  await op('typing-twice-within-6s', async (h) => {
    h.store.notifyTyping(R, true);
    await new Promise((r) => setTimeout(r, 100));
    h.store.notifyTyping(R, true);
  });
  await op('read-main', async (h) => h.store.markRead(R), { wait: 1500 });
  await op('read-thread-with-replies', async (h) => h.store.markThreadRead(R, ids.tr), { wait: 1500 });
  await op('read-thread-root-only', async (h) => {
    await h.store.openThread(R, ids.tro);
    h.store.markThreadRead(R, ids.tro);
  }, { wait: 1500 });
  await op('paginate-room', (h) => h.store.paginate(R));
  await op('open-thread-unopened', (h) => h.store.openThread(R, ids.tw));
  await op('threads-list', (h) => h.store.loadThreads(R));
  await op('upload-picture', async (h) => h.store.sendAttachment(R, new File([new Uint8Array(png)], 'cat.png', { type: 'image/png' })));
  await op('upload-file', async (h) => h.store.sendAttachment(R, new File([new Uint8Array(jpgish)], 'dir/notes.txt', { type: 'text/plain; charset=utf-8' })));
  await op('upload-picture-in-thread', async (h) => h.store.sendAttachment(R, new File([new Uint8Array(png)], 'cat.png', { type: 'image/png' }), undefined, ids.tr));
  await op('upload-too-big-file', async (h) => h.store.sendAttachment(R, new File([new Uint8Array(51 * 1024 * 1024)], 'big.bin')));
  await op('upload-picture-encrypted', async (h) => h.store.sendAttachment(RE, new File([new Uint8Array(png)], 'secret.png', { type: 'image/png' })), { room: RE, state: [encryption()] });
  await op('upload-file-encrypted', async (h) => h.store.sendAttachment(RE, new File([new Uint8Array(jpgish)], 'secret.txt', { type: 'text/plain' })), { room: RE, state: [encryption()] });
  await op('upload-refused-too-large', async (h) => h.store.sendAttachment(R, new File([new Uint8Array(png)], 'cat.png', { type: 'image/png' })), {
    setup: (h) => h.addRoutes([{ match: /POST .*\/upload$/, status: 413, body: { errcode: 'M_TOO_LARGE', error: 'too big' } }]),
  });
  await op('upload-refused-forbidden', async (h) => h.store.sendAttachment(R, new File([new Uint8Array(jpgish)], 'a.txt')), {
    setup: (h) => h.addRoutes([{ match: /POST .*\/upload$/, status: 403, body: { errcode: 'M_FORBIDDEN', error: 'no' } }]),
  });
  writeFixture(join(OUT, 'actions.json'), { source: 'client/src/matrix/store.ts + media.ts executed over matrix-js-sdk 42.2.0 with a recording fake fetch', own: ME, ids, scenarios });
  out(`actions.json: ${scenarios.length} scenarios, ${scenarios.reduce((n, s) => n + s.requests.length, 0)} requests`);
}

/* ===================================================================================== timeline */

async function genTimeline(): Promise<void> {
  resetIds();
  const R = '!tl:hs.test';
  const events: any[] = [];
  const push = (e: any): any => (events.push(e), e);
  const plain = push(msg(ALICE, 'good morning', T0 + 10));
  const mine = push(msg(ME, 'my own words', T0 + 20));
  const bobMsg = push(msg(BOB, 'bob here', T0 + 30, { format: 'org.matrix.custom.html', formatted_body: '<b>bob</b> here' }));
  // An edit by the sender, and one by somebody else (invalid).
  push(ev('m.room.message', ME, T0 + 21, { msgtype: 'm.text', body: '* my edited words', 'm.new_content': { msgtype: 'm.text', body: 'my edited words' }, 'm.relates_to': { rel_type: 'm.replace', event_id: mine.event_id } }));
  push(ev('m.room.message', BOB, T0 + 22, { msgtype: 'm.text', body: '* forged', 'm.new_content': { msgtype: 'm.text', body: 'forged' }, 'm.relates_to': { rel_type: 'm.replace', event_id: mine.event_id } }));
  // Reactions: two senders on one key, mine on another, a duplicate, a redacted one.
  push(ev('m.reaction', ALICE, T0 + 40, { 'm.relates_to': { rel_type: 'm.annotation', event_id: plain.event_id, key: '👍' } }));
  push(ev('m.reaction', BOB, T0 + 41, { 'm.relates_to': { rel_type: 'm.annotation', event_id: plain.event_id, key: '👍' } }));
  push(ev('m.reaction', ME, T0 + 42, { 'm.relates_to': { rel_type: 'm.annotation', event_id: plain.event_id, key: '🎉' } }));
  push(ev('m.reaction', ALICE, T0 + 43, { 'm.relates_to': { rel_type: 'm.annotation', event_id: plain.event_id, key: '🎉' } }));
  // Replies: to a loaded message with a fallback, to a missing one, to a redacted one.
  push(ev('m.room.message', BOB, T0 + 50, { msgtype: 'm.text', body: '> <@alice:hs.test> good morning\n\nhello alice', 'm.relates_to': { 'm.in_reply_to': { event_id: plain.event_id } } }));
  push(ev('m.room.message', BOB, T0 + 51, { msgtype: 'm.text', body: 'who said that', 'm.relates_to': { 'm.in_reply_to': { event_id: '$gone' } } }));
  const del = msg(ALICE, 'will be deleted', T0 + 60);
  push({ ...del, content: {}, unsigned: { redacted_because: { type: 'm.room.redaction', event_id: '$redact1', sender: ALICE, origin_server_ts: T0 + 61, redacts: del.event_id, content: {} } } });
  push(ev('m.room.message', BOB, T0 + 62, { msgtype: 'm.text', body: 'about the deleted one', 'm.relates_to': { 'm.in_reply_to': { event_id: del.event_id } } }));
  // Kinds.
  push(msg(ALICE, 'cat.png', T0 + 70, { msgtype: 'm.image', url: 'mxc://hs.test/cat', info: { mimetype: 'image/png', size: 123, w: 40, h: 30 } }));
  push(msg(ALICE, 'doc.pdf', T0 + 71, { msgtype: 'm.file', url: 'mxc://hs.test/doc', info: { mimetype: 'application/pdf', size: 99999 } }));
  push(msg(ALICE, 'orphan.png', T0 + 72, { msgtype: 'm.image' }));
  push(msg(ALICE, 'a notice', T0 + 73, { msgtype: 'm.notice' }));
  push(msg(ALICE, 'waves', T0 + 74, { msgtype: 'm.emote' }));
  push(msg(ALICE, 'weird body', T0 + 75, { msgtype: 'org.example.weird' }));
  push(msg(ALICE, 'a **formatted** one', T0 + 76, { format: 'org.matrix.custom.html', formatted_body: 'a <strong>formatted</strong> one' }));
  push(stateEv('m.room.topic', '', { topic: 'not a row' }, ALICE, T0 + 77));
  // A thread: root, replies by two senders, a reaction to the root.
  const root = push(msg(BOB, 'thread root', T0 + 100));
  push(ev('m.room.message', ALICE, T0 + 101, { msgtype: 'm.text', body: 'first reply', 'm.relates_to': { rel_type: 'm.thread', event_id: root.event_id, is_falling_back: true, 'm.in_reply_to': { event_id: root.event_id } } }));
  push(ev('m.room.message', ME, T0 + 102, { msgtype: 'm.text', body: 'my reply', 'm.relates_to': { rel_type: 'm.thread', event_id: root.event_id, is_falling_back: true, 'm.in_reply_to': { event_id: root.event_id } } }));
  push(ev('m.reaction', ALICE, T0 + 103, { 'm.relates_to': { rel_type: 'm.annotation', event_id: root.event_id, key: '👀' } }));
  const lastReply = push(ev('m.room.message', BOB, T0 + 104, { msgtype: 'm.text', body: 'last reply\nwith  spaces', 'm.relates_to': { rel_type: 'm.thread', event_id: root.event_id } }));
  push(ev('m.reaction', ME, T0 + 105, { 'm.relates_to': { rel_type: 'm.annotation', event_id: lastReply.event_id, key: '🚀' } }));
  const body = syncBody({
    next: 's1',
    join: {
      [R]: roomSync({
        state: [create(), member(ME, 'join', 'Me'), member(ALICE, 'join', 'Alice'), member(BOB, 'join', 'Bob'), stateEv('m.room.power_levels', '', { users: { [ME]: 100 }, users_default: 0, events_default: 0, redact: 50 }, ME)],
        timeline: events,
        summary: { 'm.heroes': [ALICE, BOB], 'm.joined_member_count': 3, 'm.invited_member_count': 0 },
      }),
    },
  });
  const h = await startHarness({ syncs: [body] });
  await h.store.openThread(R, root.event_id);
  const rows = h.store.timeline(R);
  const thread = h.store.threadTimeline(R, root.event_id);
  const threads = h.store.threads(R);
  writeFixture(join(OUT, 'timeline.json'), { source: 'MatrixStore.timeline / threadTimeline / threads over matrix-js-sdk 42.2.0', own: ME, room: R, root: root.event_id, sync: body, rows, thread, threads });
  out(`timeline.json: ${rows.length} rows, ${thread.length} thread rows, ${threads.length} threads`);
  h.stop();
}

await genPure();
await genRooms();
await genTimeline();
await genUnread();
await genActions();
out('done');
process.exit(0);
