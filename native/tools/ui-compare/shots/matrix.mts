/**
 * The Matrix window (the left docked window): sign-in, room list, a room, its menus, settings.
 *
 * The original talks to a homeserver through the real matrix-js-sdk, so the shots that need one run
 * against a fake: `window.fetch` answers everything addressed to https://hs.test from a small table
 * (the `FIXTURE` below, run in the page before any script), the stored session is seeded into
 * localStorage and the clock is fixed, so the same relative times show on every run.
 */
import { click, type Page, type Shot } from '../lib.mts';

const WIN = '.pa-panel.pa-window.left';

const openMatrix = async (page: Page): Promise<void> => {
  await page.waitForSelector('#pa-matrix-btn:not([disabled])', { timeout: 10_000 });
  await click(page, '#pa-matrix-btn');
  await page.waitForTimeout(500);
};

/** Runs in the page, before its scripts: the fixed clock, the stored session, the fake homeserver. */
function installHomeserver(opts: { rooms: string; session: boolean }): void {
  const HS = 'https://hs.test';
  const ME = '@me:hs.test';
  // ---- the clock: 2026-12-01 12:00 local time, still running.
  const RealDate = Date;
  const fixed = new RealDate(2026, 11, 1, 12, 0, 0).getTime();
  const shift = fixed - RealDate.now();
  class FixedDate extends RealDate {
    constructor(...a: unknown[]) {
      if (a.length === 0) super(RealDate.now() + shift);
      else super(...(a as [number]));
    }
    static now(): number {
      return RealDate.now() + shift;
    }
  }
  (window as any).Date = FixedDate;
  const NOW = fixed;
  const MIN = 60_000;
  const HOUR = 3_600_000;
  const DAY = 86_400_000;

  if (opts.session) {
    localStorage.setItem(
      'pa-mx:shots',
      JSON.stringify({ hsBaseUrl: HS, hsOrigin: HS, userId: ME, deviceId: 'SHOTDEV', accessToken: 'syt_shot', savedAt: NOW }),
    );
  }

  let n = 0;
  const id = (p = 'e'): string => `$${p}${String(++n).padStart(4, '0')}`;
  const state = (type: string, key: string, content: unknown, sender: string, ts = NOW - 30 * DAY): any => ({
    type,
    state_key: key,
    sender,
    event_id: id('s'),
    origin_server_ts: ts,
    content,
  });
  const member = (user: string, name: string | null, membership = 'join', extra: object = {}): any =>
    state('m.room.member', user, { membership, ...(name ? { displayname: name } : {}), ...extra }, user);
  const text = (sender: string, body: string, ts: number, extra: Record<string, unknown> = {}, evId = id()): any => ({
    type: 'm.room.message',
    event_id: evId,
    sender,
    origin_server_ts: ts,
    content: { msgtype: 'm.text', body, ...extra },
  });
  const react = (sender: string, target: string, key: string, ts: number): any => ({
    type: 'm.reaction',
    event_id: id('r'),
    sender,
    origin_server_ts: ts,
    content: { 'm.relates_to': { rel_type: 'm.annotation', event_id: target, key } },
  });
  const room = (o: {
    state: any[];
    timeline?: any[];
    unread?: number;
    highlight?: number;
    ephemeral?: any[];
    summary?: object;
  }): any => ({
    summary: o.summary ?? {},
    state: { events: o.state },
    timeline: { events: o.timeline ?? [], limited: false, prev_batch: 'p0' },
    ephemeral: { events: o.ephemeral ?? [] },
    account_data: { events: [] },
    unread_notifications: { notification_count: o.unread ?? 0, highlight_count: o.highlight ?? 0 },
  });
  const ADA = '@ada:hs.test';
  const GRACE = '@grace:hs.test';
  const LINUS = '@linus:hs.test';
  const people = [member(ME, 'Tester'), member(ADA, 'Ada Lovelace'), member(GRACE, 'Grace Hopper'), member(LINUS, 'Linus')];
  const dm = (other: string, name: string, tl: any[], unread: number): any =>
    room({
      state: [
        state('m.room.create', '', { room_version: '10', creator: ME }, ME),
        member(ME, 'Tester'),
        member(other, name),
      ],
      timeline: tl,
      unread,
      summary: { 'm.heroes': [other], 'm.joined_member_count': 2, 'm.invited_member_count': 0 },
    });
  const group = (name: string, tl: any[], unread: number, highlight: number, count = 4, extra: any[] = []): any =>
    room({
      state: [
        state('m.room.create', '', { room_version: '10', creator: ME }, ME),
        state('m.room.name', '', { name }, ME),
        ...people.slice(0, count),
        ...extra,
      ],
      timeline: tl,
      unread,
      highlight,
      summary: { 'm.joined_member_count': count, 'm.invited_member_count': 0 },
    });

  // The ids the room timeline's replies and reactions refer to.
  const rooms: Record<string, any> = {};
  const invite: Record<string, any> = {};
  if (opts.rooms !== 'none') {
    rooms['!ada:hs.test'] = dm(
      ADA,
      'Ada Lovelace',
      [text(ADA, 'Did you see the new build?', NOW - 2 * HOUR), text(ME, 'Not yet, looking now', NOW - 100 * MIN), text(ADA, 'see you at the standup', NOW - 5 * MIN)],
      2,
    );
    rooms['!grace:hs.test'] = dm(GRACE, 'Grace Hopper', [text(GRACE, 'Thanks, that fixed it', NOW - 3 * HOUR), text(ME, 'Great!', NOW - 3 * HOUR + MIN)], 0);
    rooms['!linus:hs.test'] = dm(LINUS, 'Linus', [text(ME, 'Pushed the patch', NOW - 2 * DAY)], 0);
    // The room that is opened: every kind of row the timeline draws, over two days.
    const at = (day: number, h: number, m: number): number => NOW - day * DAY - 12 * HOUR + h * HOUR + m * MIN;
    const PLAN = '$plan0001';
    const SHOT = '$shot0001';
    const MINE = '$mine0001';
    const crew: any[] = [
      text(ADA, 'Kicked off the release branch', at(1, 18, 30)),
      text(ADA, 'CI is green on all targets', at(1, 18, 31)),
      text(GRACE, 'Nice, thanks for driving this', at(1, 18, 40)),
      text(
        LINUS,
        'Plan for today:\n- fix the login bug\n- review PRs',
        at(0, 9, 15),
        {
          format: 'org.matrix.custom.html',
          formatted_body: '<p><strong>Plan</strong> for today:</p><ul><li>fix the <code>login</code> bug</li><li>review PRs</li></ul>',
        },
        PLAN,
      ),
      text(ADA, 'Count me in', at(0, 9, 20), { 'm.relates_to': { 'm.in_reply_to': { event_id: PLAN } } }),
      {
        type: 'm.room.message',
        event_id: SHOT,
        sender: GRACE,
        origin_server_ts: at(0, 9, 30),
        content: { msgtype: 'm.image', body: 'screenshot.png', url: 'mxc://hs.test/shot', info: { w: 640, h: 360, mimetype: 'image/png', size: 48211 } },
      },
      text(ME, 'Looks good to me', at(0, 9, 41), {}, MINE),
      {
        type: 'm.room.message',
        event_id: id(),
        sender: ME,
        origin_server_ts: at(0, 9, 45),
        content: {
          msgtype: 'm.text',
          body: '* Looks good to me! \u{1F44D}',
          'm.new_content': { msgtype: 'm.text', body: 'Looks good to me! \u{1F44D}' },
          'm.relates_to': { rel_type: 'm.replace', event_id: MINE },
        },
      },
      {
        type: 'm.room.message',
        event_id: id(),
        sender: GRACE,
        origin_server_ts: at(0, 10, 5),
        content: { msgtype: 'm.file', body: 'release-notes.pdf', url: 'mxc://hs.test/notes', info: { mimetype: 'application/pdf', size: 2411724 } },
      },
      text(LINUS, 'Deploy finished', at(0, 10, 30), {}, id()),
      text(GRACE, 'waves at everyone', at(0, 10, 31)),
      text(ADA, 'The release notes are long on purpose, so that a message wraps over more than one line in a column this narrow.', at(0, 11, 20)),
      text(ADA, '@Tester can you review?', at(0, 11, 40)),
      react(ADA, PLAN, '\u{1F44D}', at(0, 9, 22)),
      react(ME, PLAN, '\u{1F44D}', at(0, 9, 23)),
      react(GRACE, PLAN, '\u{1F389}', at(0, 9, 24)),
    ];
    crew[9].content.msgtype = 'm.notice';
    crew[10].content.msgtype = 'm.emote';
    rooms['!crew:hs.test'] = group('Pixel Crew', crew, 3, 1);
    // Who has read up to where, and who is typing.
    rooms['!crew:hs.test'].ephemeral.events.push(
      { type: 'm.receipt', content: { [MINE]: { 'm.read': { [ADA]: { ts: at(0, 11, 41) }, [GRACE]: { ts: at(0, 11, 42) } } } } },
      { type: 'm.typing', content: { user_ids: [LINUS] } },
    );
    rooms['!design:hs.test'] = group('Design', [text(ME, 'Mockups are in the folder', NOW - 3 * DAY)], 0, 0, 3);
    invite['!lunch:hs.test'] = {
      invite_state: {
        events: [
          state('m.room.member', ME, { membership: 'invite' }, LINUS, NOW - HOUR),
          state('m.room.name', '', { name: 'Lunch crew' }, LINUS, NOW - HOUR),
          state('m.room.member', LINUS, { membership: 'join', displayname: 'Linus' }, LINUS, NOW - HOUR),
        ],
      },
    };
    invite['!mallory:hs.test'] = {
      invite_state: {
        events: [
          state('m.room.member', ME, { membership: 'invite', is_direct: true }, '@mallory:hs.test', NOW - 2 * HOUR),
          state('m.room.member', '@mallory:hs.test', { membership: 'join', displayname: 'Mallory' }, '@mallory:hs.test', NOW - 2 * HOUR),
        ],
      },
    };
  }
  const sync = {
    next_batch: 's1',
    rooms: { join: rooms, invite, leave: {} },
    account_data: {
      events: [
        {
          type: 'm.direct',
          content: { [ADA]: ['!ada:hs.test'], [GRACE]: ['!grace:hs.test'], [LINUS]: ['!linus:hs.test'] },
        },
      ],
    },
    to_device: { events: [] },
    device_lists: { changed: [], left: [] },
    device_one_time_keys_count: { signed_curve25519: 50 },
  };

  const real = window.fetch.bind(window);
  const json = (status: number, body: unknown): Response =>
    new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
  let synced = false;
  window.fetch = (input: any, init: any = {}): Promise<Response> => {
    const url = new URL(typeof input === 'string' ? input : input instanceof URL ? input.href : input.url, location.href);
    if (url.origin !== HS) return real(input, init);
    const path = decodeURIComponent(url.pathname);
    const method = String(init.method ?? (typeof input === 'object' && input.method) ?? 'GET').toUpperCase();
    if (/\/versions$/.test(path)) return Promise.resolve(json(200, { versions: ['v1.1', 'v1.4', 'v1.11'], unstable_features: {} }));
    if (/\/login$/.test(path)) return Promise.resolve(json(200, { flows: [{ type: 'm.login.password' }] }));
    if (/\/pushrules\/?$/.test(path)) return Promise.resolve(json(200, { global: {} }));
    if (method === 'POST' && /\/filter$/.test(path)) return Promise.resolve(json(200, { filter_id: '1' }));
    if (/\/filter\/\w+$/.test(path)) return Promise.resolve(json(200, {}));
    if (/\/keys\/upload$/.test(path)) return Promise.resolve(json(200, { one_time_key_counts: { signed_curve25519: 50 } }));
    if (/\/keys\/query$/.test(path)) return Promise.resolve(json(200, { device_keys: {}, failures: {}, master_keys: {}, self_signing_keys: {}, user_signing_keys: {} }));
    if (/\/keys\/claim$/.test(path)) return Promise.resolve(json(200, { one_time_keys: {}, failures: {} }));
    if (/\/capabilities$/.test(path)) return Promise.resolve(json(200, { capabilities: {} }));
    if (/\/profile\//.test(path)) return Promise.resolve(json(200, { displayname: 'Tester' }));
    if (/\/sync$/.test(path)) {
      if (!synced) {
        synced = true;
        return Promise.resolve(json(200, sync));
      }
      // A long poll: never answers, ends when the SDK aborts it.
      return new Promise((_, reject) => init.signal?.addEventListener('abort', () => reject(new DOMException('Aborted', 'AbortError'))));
    }
    if (/\/media\//.test(path)) {
      // Pictures never arrive, except in the shots that are about a loaded picture: those get one
      // drawn here (640x360, the size the message declares).
      if (!opts.media) return new Promise(() => {});
      const c = new OffscreenCanvas(640, 360);
      const g = c.getContext('2d')!;
      g.fillStyle = '#2f6f9f';
      g.fillRect(0, 0, 640, 360);
      g.fillStyle = '#e7da00';
      g.fillRect(40, 40, 200, 120);
      g.fillStyle = '#c51a1b';
      g.fillRect(400, 200, 200, 120);
      return c.convertToBlob({ type: 'image/png' }).then((b) => new Response(b, { status: 200, headers: { 'Content-Type': 'image/png' } }));
    }
    if (/\/threads$/.test(path)) return Promise.resolve(json(200, { chunk: [] }));
    if (/\/messages$/.test(path)) return Promise.resolve(json(200, { chunk: [], start: 'p0' }));
    if (/\/(members|joined_members)$/.test(path)) return Promise.resolve(json(200, { chunk: [], joined: {} }));
    return Promise.resolve(json(404, { errcode: 'M_NOT_FOUND', error: `no fixture for ${method} ${path}` }));
  };
}

/** The shot's page script: the installer above with its options. */
const homeserver = (opts: { rooms?: string; session?: boolean; media?: boolean } = {}): string =>
  `{ const __name = (f) => f; (${installHomeserver.toString()})(${JSON.stringify({ rooms: opts.rooms ?? 'all', session: opts.session ?? true, media: opts.media ?? false })}); }`;

/** The window dragged to 20 rem: below 23 rem it is `.pa-compact`. */
const NARROW = `localStorage.setItem('pa-mx-win-w', '400');`;

/** The room "Pixel Crew" open, then one of its header buttons pressed. */
const roomView = (name: string, button: string, wait: string): Shot => ({
  name,
  initScript: homeserver(),
  run: async (page) => {
    await openMatrix(page);
    await page.waitForSelector('.mx-room', { timeout: 20_000 });
    await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
    await click(page, '.mx-room:has-text("Pixel Crew")');
    await page.waitForSelector('.mx-msg', { timeout: 20_000 });
    await page.waitForTimeout(500);
    await click(page, `.mx-subhead .pa-b:has-text("${button}")`);
    await page.waitForSelector(wait, { timeout: 10_000 });
    await page.waitForTimeout(600);
    await page.mouse.move(700, 450);
    return WIN;
  },
});

export const shots: Shot[] = [
  // The full-size viewer: a picture of the room opened from the media overview. The whole window,
  // because half of what it is is the backdrop over everything else.
  {
    name: 'matrix-lightbox',
    initScript: homeserver({ media: true }),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
      await click(page, '.mx-room:has-text("Pixel Crew")');
      await page.waitForSelector('.mx-msg', { timeout: 20_000 });
      await click(page, '.mx-subhead .pa-b:has-text("\u{1F5BC}")');
      await page.waitForSelector('.mx-media-grid img', { timeout: 20_000 });
      await click(page, '.mx-media-grid img');
      await page.waitForSelector('dialog.mx-lightbox[open] img', { timeout: 10_000 });
      await page.waitForTimeout(600);
      const rows = await page.evaluate(() => {
        const d = document.querySelector('dialog.mx-lightbox')!;
        return [d, ...d.querySelectorAll('*')].map((e) => {
          const r = e.getBoundingClientRect();
          const cs = getComputedStyle(e);
          return `${e.tagName.toLowerCase()}.${e.className} [${r.left.toFixed(1)},${r.top.toFixed(1)} ${r.width.toFixed(1)}x${r.height.toFixed(1)}] ${cs.fontSize} ${cs.color} bg=${cs.backgroundColor} "${(e.childElementCount ? '' : e.textContent || '').slice(0, 24)}"`;
        });
      });
      console.log('--- matrix-lightbox\n' + rows.join('\n'));
      return null;
    },
  },
  {
    name: 'matrix-reply',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
      await click(page, '.mx-room:has-text("Pixel Crew")');
      await page.waitForSelector('.mx-msg', { timeout: 20_000 });
      await page.waitForTimeout(800);
      await page.hover('.mx-msg:has-text("review?")');
      await click(page, '.mx-msg:has-text("review?") .mx-msg-menu');
      await page.waitForTimeout(300);
      await click(page, '.mx-menu-row:has-text("Reply")');
      await page.waitForTimeout(500);
      return WIN;
    },
  },
  roomView('matrix-info', '\u2139', '.mx-info-id'),
  roomView('matrix-members', '\u{1F465}', '#pa-mx section[data-view="members"]'),
  roomView('matrix-threads', '\u{1F9F5}', '#pa-mx section[data-view="threads"]'),
  roomView('matrix-media', '\u{1F5BC}', '#pa-mx section[data-view="media"]'),
  {
    name: 'matrix-login',
    run: async (page) => {
      await openMatrix(page);
      return WIN;
    },
  },
  {
    name: 'matrix-rooms',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await page.waitForTimeout(500);
      return WIN;
    },
  },
  {
    name: 'matrix-groups',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
      return WIN;
    },
  },
  {
    name: 'matrix-rooms-compact',
    initScript: NARROW + homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await page.waitForTimeout(500);
      return WIN;
    },
  },
  {
    name: 'matrix-room',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
      await click(page, '.mx-room:has-text("Pixel Crew")');
      await page.waitForSelector('.mx-msg', { timeout: 20_000 });
      await page.waitForTimeout(800);
      await page.mouse.move(700, 450);
      await page.waitForTimeout(200);
      return WIN;
    },
  },
  {
    // The emoji picker over the open room (emojiPicker.ts): the composer's button opens it above itself.
    name: 'matrix-emoji',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
      await click(page, '.mx-room:has-text("Pixel Crew")');
      await page.waitForSelector('.mx-msg', { timeout: 20_000 });
      await page.waitForTimeout(800);
      await click(page, '#pa-mx button.pa-b:has-text("\u{1f60a}")');
      await page.waitForSelector('.mx-emoji .mx-emoji-b', { timeout: 5_000 });
      await page.mouse.move(700, 450);
      await page.waitForTimeout(300);
      return WIN;
    },
  },
  {
    // The picker searched and walked with the keyboard: the Results section, the second hit focused.
    name: 'matrix-emoji-keys',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
      await click(page, '.mx-room:has-text("Pixel Crew")');
      await page.waitForSelector('.mx-msg', { timeout: 20_000 });
      await page.waitForTimeout(800);
      await click(page, '#pa-mx button.pa-b:has-text("\u{1f60a}")');
      await page.waitForSelector('.mx-emoji .mx-emoji-b', { timeout: 5_000 });
      await page.mouse.move(700, 450);
      await page.keyboard.type('fire');
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('ArrowRight');
      await page.waitForTimeout(300);
      return WIN;
    },
  },
  {
    name: 'matrix-room-top',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
      await click(page, '.mx-room:has-text("Pixel Crew")');
      await page.waitForSelector('.mx-msg', { timeout: 20_000 });
      await page.waitForTimeout(800);
      await page.evaluate(() => {
        document.querySelector('#pa-mx-tl')!.scrollTop = 0;
      });
      await page.mouse.move(700, 450);
      await page.waitForTimeout(300);
      return WIN;
    },
  },
  {
    name: 'matrix-room-mid',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-seg .seg:has-text("Groups")');
      await click(page, '.mx-room:has-text("Pixel Crew")');
      await page.waitForSelector('.mx-msg', { timeout: 20_000 });
      await page.waitForTimeout(800);
      await page.evaluate(() => {
        const tl = document.querySelector('#pa-mx-tl')!;
        const el = [...tl.querySelectorAll('.mx-txt')].find((e) => e.textContent?.includes('Count me in'))!;
        tl.scrollTop += el.getBoundingClientRect().top - tl.getBoundingClientRect().top - 60;
      });
      await page.mouse.move(700, 450);
      await page.waitForTimeout(300);
      return WIN;
    },
  },
  {
    name: 'matrix-notifications',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '.mx-notifybtn');
      return WIN;
    },
  },
  {
    name: 'matrix-newchat',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-b:has-text("New chat")');
      return WIN;
    },
  },
  {
    name: 'matrix-newgroup',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-b:has-text("New group")');
      return WIN;
    },
  },
  {
    name: 'matrix-join',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await click(page, '#pa-mx .pa-b:has-text("Join room")');
      return WIN;
    },
  },
  {
    name: 'matrix-rooms-empty',
    initScript: homeserver({ rooms: 'none' }),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-notice', { timeout: 20_000 });
      return WIN;
    },
  },
  {
    name: 'matrix-rooms-nomatch',
    initScript: homeserver(),
    run: async (page) => {
      await openMatrix(page);
      await page.waitForSelector('.mx-room', { timeout: 20_000 });
      await page.fill('.mx-filter', 'zzz');
      await page.waitForTimeout(300);
      return WIN;
    },
  },
];
