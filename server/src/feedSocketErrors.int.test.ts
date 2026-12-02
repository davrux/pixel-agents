/**
 * A bad frame on /feed closes that connection and nothing else.
 *
 * Regression test for a crash reproduced end to end on 2026-12-02: a feeder sent one session's
 * transcript as a single 44 MB message, `ws` refused it (the feed's `maxPayload` is 16 MiB) and
 * reported that as an 'error' event on the socket — and the feed socket had no 'error' listener.
 * Node throws an unlistened 'error' as an uncaught exception, so the process exited: every zone
 * down, the deployment answering 502, and the feeder reconnecting three seconds later to do it
 * again. It needed no account either, because the unauthorized branch returned before anything
 * was attached to the socket.
 *
 * What is pinned here is the property, not the size: ANY protocol error on a feed socket must
 * end at that socket. So the cases are an oversized frame without credentials, the same with
 * the open (dev) feed, and — the reason this is worth a test rather than a comment — that a
 * well-formed feeder connecting afterwards is still served by the same process.
 *
 * TEST BOUNDARIES:
 *   @real-dependency: the real `attachFeedServer` on a real HTTP server, driven by a real `ws`
 *       client over loopback -- Mock? NO. The bug lived in the wiring between `ws`'s receiver
 *       and Node's EventEmitter; a stubbed socket has neither.
 */
import { strict as assert } from 'node:assert';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import test from 'node:test';

import { WebSocket } from 'ws';

import { attachFeedServer } from './ingest/feedServer.js';

/** One byte over the feed's frame cap (`MAX_FEED_FRAME_BYTES`, 16 MiB). */
const OVERSIZED = (16 << 20) + 1;

async function withFeed(authRequired: boolean, body: (url: string) => Promise<void>): Promise<void> {
  const http: Server = createServer();
  const wss = attachFeedServer(http, { authRequired });
  await new Promise<void>((r) => http.listen(0, '127.0.0.1', r));
  const url = `ws://127.0.0.1:${(http.address() as AddressInfo).port}/feed`;
  // An unlistened 'error' surfaces as an uncaught exception in THIS process, since the feed
  // server runs in it: that is the crash, caught here so the test can say what happened.
  const thrown: unknown[] = [];
  const onThrow = (e: unknown): void => void thrown.push(e);
  process.on('uncaughtException', onThrow);
  try {
    await body(url);
    // Let anything still queued on the socket's data path run before judging.
    await new Promise((r) => setTimeout(r, 50));
    assert.deepEqual(thrown, [], 'a frame on /feed threw out of the socket and would have ended the process');
  } finally {
    process.off('uncaughtException', onThrow);
    for (const c of wss.clients) c.terminate();
    wss.close();
    await new Promise<void>((r) => http.close(() => r()));
  }
}

/** Connects, optionally sends, and resolves with the close code. */
function session(url: string, protocols: string[], send?: (ws: WebSocket) => void): Promise<number> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url, protocols);
    const timer = setTimeout(() => reject(new Error('the feed never closed the connection')), 10_000);
    ws.on('open', () => send?.(ws));
    ws.on('error', () => { /* the close that follows carries the code */ });
    ws.on('close', (code) => { clearTimeout(timer); resolve(code); });
  });
}

test('an oversized frame from a caller with no token closes that socket and nothing else', async () => {
  await withFeed(true, async (url) => {
    // No credentials at all: the server answers 4001 — and used to die on what came next.
    const code = await session(url, ['pa1'], (ws) => ws.send(Buffer.alloc(OVERSIZED, 0x20)));
    assert.ok(code === 4001 || code === 1009 || code === 1006, `closed with ${code}`);
    // The same process still answers the next caller.
    assert.equal(await session(url, ['pa1']), 4001);
  });
});

test('an oversized frame on an accepted feed is refused with 1009 and the feed keeps serving', async () => {
  await withFeed(false, async (url) => {
    const code = await session(url, ['pa1'], (ws) => ws.send(Buffer.alloc(OVERSIZED, 0x20)));
    assert.equal(code, 1009, 'ws refuses a frame over maxPayload with "message too big"');
    // A well-formed feeder afterwards: accepted, its message taken, closed by the client.
    const next = await session(url, ['pa1'], (ws) => {
      ws.send(JSON.stringify({ s: 'after-the-big-one', p: 'proj', ls: [] }));
      setTimeout(() => ws.close(1000), 100);
    });
    assert.equal(next, 1000);
  });
});
