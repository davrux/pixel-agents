/**
 * The mod's reports (`POST /agents/events`) become agent events, and only for the account whose
 * token they carry. The Rust server has the same route with the same expectations
 * (`rust/crates/pa-api/src/ingest/live.rs`): a mod does not know which of the two it talks to.
 */
import { strict as assert } from 'node:assert';
import crypto from 'node:crypto';
import type { AddressInfo } from 'node:net';
import test from 'node:test';

import type { AgentEvent } from '@pixel/shared';
import { OfficeState } from '@pixel/shared/office/engine/index.js';
import { setProviderCapabilities } from '@pixel/shared/office/toolUtils.js';
import express from 'express';
import { WebSocket } from 'ws';

import { db } from './db.js';
import { LiveAgents, registerAgentEvents, SILENT_AFTER_MS } from './ingest/agentEvents.js';
import { attachFeedServer } from './ingest/feedServer.js';
import { applyEvent } from './sim/applyEvent.js';
import { director } from './sim/director.js';
import { userStore } from './userStore.js';

// What a room does when it starts (SimRoom.onCreate).
setProviderCapabilities({ readingTools: [], subagentToolNames: ['Task', 'Agent'] });

const brief = (ev: AgentEvent): string => `${ev.t} ${'status' in ev ? ev.status : ''}`.trim();

function harness() {
  const seen: string[] = [];
  const live = new LiveAgents((ev) => void seen.push(brief(ev)));
  return { live, drain: () => seen.splice(0) };
}

test('a session from start to end', () => {
  const { live, drain } = harness();
  const go = (...e: unknown[]) => assert.ok(live.apply('ann', 's1', e, 0));

  go({ t: 'beat' });
  assert.deepEqual(drain(), [], 'a beat alone makes no character');
  assert.ok(live.claims('ann', 's1') && !live.claims('bob', 's1'));

  go({ t: 'start' }, { t: 'prompt' });
  assert.deepEqual(drain(), ['created', 'toolsClear', 'status idle', 'toolsClear', 'status active']);
  go(
    { t: 'toolStart', id: 'a', tool: 'Agent', label: 'Look‮ around\n' },
    { t: 'waiting' },
    { t: 'resumed' },
    { t: 'toolDone', id: 'a' },
  );
  assert.deepEqual(drain(), [
    'toolStart Look around',
    'subagentStart Look around',
    'permission',
    'permissionClear',
    'subagentClear',
    'toolDone',
  ]);
  go({ t: 'toolDone', id: 'never-started' }, { t: 'from-the-future' }, 7, null);
  assert.deepEqual(drain(), []);
  go({ t: 'tokens', in: '99999', out: -4 }, { t: 'turnEnd' }, { t: 'end' });
  assert.deepEqual(drain(), ['tokens', 'toolsClear', 'status waiting', 'removed']);
  assert.ok(live.claims('ann', 's1'), 'a late transcript line must not bring it back');
});

test('silence removes a session, quiet only its character', () => {
  const { live, drain } = harness();
  const ttl = 600_000;
  live.apply('ann', 's1', [{ t: 'start' }], 0);
  drain();
  live.apply('ann', 's1', [{ t: 'beat' }], ttl);
  live.sweep(ttl, ttl);
  assert.deepEqual(drain(), ['removed']);
  assert.ok(live.claims('ann', 's1'));
  live.apply('ann', 's1', [{ t: 'toolStart', id: 'x', tool: 'Bash' }], ttl);
  assert.deepEqual(drain(), ['created', 'toolStart Using Bash']);
  live.sweep(ttl + SILENT_AFTER_MS, ttl);
  assert.deepEqual(drain(), ['removed']);
  assert.equal(live.claims('ann', 's1'), false);
});

test('the route takes the owner from the token, and the mod wins over the transcript feed', async () => {
  const ann = userStore.createUser('ann', 'password-123', {});
  const link = 'pxm_test-token';
  db.prepare('INSERT INTO agent_links VALUES(?, ?, 0)').run(
    'ann',
    crypto.createHash('sha256').update(link).digest('hex'),
  );
  const app = express();
  registerAgentEvents(app);
  const http = app.listen(0, '127.0.0.1');
  await new Promise((r) => http.once('listening', r));
  const wss = attachFeedServer(http, { authRequired: true });
  const base = `127.0.0.1:${(http.address() as AddressInfo).port}`;
  const post = async (token: string | null, body: unknown): Promise<number> => {
    const r = await fetch(`http://${base}/agents/events`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', ...(token ? { authorization: `Bearer ${token}` } : {}) },
      body: JSON.stringify(body),
    });
    return r.status;
  };
  const mine = () => director.snapshot().filter((a) => a.label === 'ann').length;
  try {
    const report = { s: 'sess', u: 'bob', e: [{ t: 'start', label: 'bob' }] };
    for (const bad of [null, '', 'nope', 'pxm_nope']) assert.equal(await post(bad, report), 401);
    assert.equal(await post(ann.agentToken, { s: 7 }), 400);
    assert.equal(director.snapshot().length, 0);

    // The feeder is already showing this session when the mod starts to report it.
    const b64 = (s: string) => Buffer.from(s).toString('base64url');
    const ws = new WebSocket(`ws://${base}/feed`, ['pa1', `t.${b64(ann.agentToken)}`]);
    await new Promise((r) => ws.once('open', r));
    const line = JSON.stringify({ s: 'sess', ls: ['{}'] });
    const until = async (n: number, why: string) => {
      for (let i = 0; i < 100 && mine() !== n; i++) await new Promise((r) => setTimeout(r, 20));
      assert.equal(mine(), n, why);
    };
    ws.send(line);
    await until(1, 'the feeder shows it');
    const before = director.snapshot()[0].id;
    assert.equal(await post(link, report), 204);
    ws.send(line);
    await until(1, 'one session is one character');
    assert.notEqual(director.snapshot()[0].id, before, 'and it is the one the mod reports');

    userStore.setDisabled('ann', true);
    assert.equal(await post(link, report), 401);
    assert.equal(await post(ann.agentToken, report), 401);
    ws.terminate();
  } finally {
    wss.close();
    http.closeAllConnections();
    http.close();
  }
});

test('once a prompt is answered, the agent shows its work again', () => {
  const os = new OfficeState();
  const activity = new Map<number, string>();
  const go = (ev: AgentEvent) => applyEvent(os, ev, activity);
  go({ t: 'created', id: 7, label: 'ann' });
  go({ t: 'toolStart', id: 7, toolId: 't1', status: 'Running command', toolName: 'Bash' });
  go({ t: 'permission', id: 7 });
  assert.equal(os.characters.get(7)?.bubbleType, 'permission');
  go({ t: 'permissionClear', id: 7 });
  assert.equal(os.characters.get(7)?.bubbleType, null);
  assert.equal(activity.get(7), 'Running command');
});

test('a room opened later does not replay a prompt that is over', () => {
  const flag = () => director.snapshot().find((a) => a.id === 9001)?.permission;
  const over: AgentEvent[] = [
    { t: 'permissionClear', id: 9001 },
    { t: 'toolsClear', id: 9001 },
    { t: 'toolStart', id: 9001, toolId: 't2', status: 'Running command', toolName: 'Bash' },
  ];
  director.apply({ t: 'created', id: 9001, label: 'ann' });
  for (const ev of over) {
    director.apply({ t: 'permission', id: 9001 });
    assert.equal(flag(), true);
    director.apply(ev);
    assert.equal(flag(), false, ev.t);
  }
  director.apply({ t: 'removed', id: 9001 });
});
