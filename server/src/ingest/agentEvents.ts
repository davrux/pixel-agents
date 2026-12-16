/**
 * `POST /agents/events` — what a Claude Code session is doing, reported by the mod inside it
 * (`mods/pixel-agents`). The Rust server has the same route (`rust/crates/pa-api/src/ingest/live.rs`),
 * and the two must read a report the same way.
 *
 * One request is `{ s: <session id>, e: [event, …] }`, authorized by the owner's agent token (or
 * messaging token) as a bearer. Unlike `/feed` it carries no transcript: every event is a state
 * change with a short label the mod wrote, so a file's contents never leave the owner's machine.
 *
 * There is no connection whose end would remove an agent, so the mod sends a `beat` every 30 s and
 * a session not heard from for SILENT_AFTER_MS is gone. A session that is open but quiet keeps its
 * claim and loses its character after the feed's usual time.
 *
 * Messages BETWEEN agents are not here: they exist on the Rust server only (`agent_mail`), and the
 * mod notices by the 404.
 */
import crypto from 'node:crypto';

import type { AgentEvent } from '@pixel/shared';
import { isSubagentToolName } from '@pixel/shared/office/toolUtils.js';
import { agentCount } from '@pixel/shared/protocol';
import type { Express, Request, Response } from 'express';
import express from 'express';

import { db } from '../db.js';
import { userChildDdl } from '../schema/tables.js';
import { director } from '../sim/director.js';
import { userStore } from '../userStore.js';
import { nextAgentId } from './agentIds.js';

// The Rust server keeps contacts, messaging tokens and held messages in these. They are created
// here too because it can run as a guest on this server's database, where it creates nothing.
for (const t of ['agent_contacts', 'agent_links', 'agent_messages']) db.exec(userChildDdl(t));

const MAX_SESSION_KEY_LEN = 128;
const MAX_AGENTS_PER_USER = 128;
const MAX_EVENTS = 200;
const MAX_TOOL_ID = 128;
const MAX_ACTIVE_TOOLS = 256;
/** Characters of a label drawn over an avatar. */
const MAX_LABEL = 60;
const MAX_TOOL_NAME = 64;
/** Three missed beats. */
export const SILENT_AFTER_MS = 90_000;
const QUIET_AFTER_MS = Number(process.env.PIXEL_FEED_SESSION_TTL_MS ?? 600_000);

interface LiveAgent {
  owner: string;
  /** The character, while there is one. */
  id: number | null;
  /** Last request of any kind, beats included. */
  seen: number;
  /** Last request that said something happened. */
  active: number;
  /** Tool calls under way, and whether each is a sub-agent. */
  tools: Map<string, boolean>;
}

const trunc = (s: string, n: number): string => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

/** One line, nothing that does not show, capped: it is drawn in every viewer's world. */
function label(raw: unknown): string {
  if (typeof raw !== 'string') return '';
  return trunc(raw.slice(0, 1000).replace(/[\p{Cc}\p{Cf}]+/gu, ' ').replace(/\s+/g, ' ').trim(), MAX_LABEL);
}

/** Every session a mod reports. An entry leaves when its session goes silent. */
export class LiveAgents {
  private readonly map = new Map<string, LiveAgent>();

  constructor(private readonly emit: (ev: AgentEvent) => void) {}

  private key(owner: string, session: string): string {
    return `${owner}\n${session}`;
  }

  /** Whether the mod speaks for this session, so a transcript feed must not. */
  claims(owner: string, session: string): boolean {
    return this.map.has(this.key(owner, session));
  }

  /** Apply one request. False when the owner is at the cap and this session is new. */
  apply(owner: string, session: string, events: readonly unknown[], now: number): boolean {
    const key = this.key(owner, session);
    let a = this.map.get(key);
    if (!a) {
      let mine = 0;
      for (const o of this.map.values()) if (o.owner === owner) mine++;
      if (mine >= MAX_AGENTS_PER_USER) return false;
      a = { owner, id: null, seen: now, active: now, tools: new Map() };
      this.map.set(key, a);
    }
    a.seen = now;
    for (const e of events.slice(0, MAX_EVENTS)) {
      if (e && typeof e === 'object') this.event(a, e as Record<string, unknown>, now);
    }
    return true;
  }

  /** Remove what went silent or quiet. */
  sweep(now: number, quietAfter = QUIET_AFTER_MS): void {
    for (const [key, a] of this.map) {
      const silent = now - a.seen >= SILENT_AFTER_MS;
      const quiet = a.tools.size === 0 && now - a.active >= quietAfter;
      if (silent || quiet) this.leave(a);
      if (silent) this.map.delete(key);
    }
  }

  private leave(a: LiveAgent): void {
    a.tools.clear();
    if (a.id !== null) this.emit({ t: 'removed', id: a.id });
    a.id = null;
  }

  private event(a: LiveAgent, e: Record<string, unknown>, now: number): void {
    switch (e.t) {
      case 'end':
        this.leave(a);
        return;
      case 'start':
      case 'prompt':
      case 'toolStart':
      case 'toolDone':
      case 'turnEnd':
      case 'waiting':
      case 'resumed':
      case 'tokens':
        break;
      // `beat`, and whatever a newer mod sends that this server does not know.
      default:
        return;
    }
    a.active = now;
    if (a.id === null) {
      a.id = nextAgentId();
      this.emit({ t: 'created', id: a.id, label: a.owner });
    }
    const id = a.id;
    const toolId = typeof e.id === 'string' ? e.id : '';
    switch (e.t) {
      // A fresh or reconnected session: whatever was believed before is void.
      case 'start':
      case 'prompt':
        a.tools.clear();
        this.emit({ t: 'toolsClear', id });
        this.emit({ t: 'status', id, status: e.t === 'start' ? 'idle' : 'active' });
        return;
      case 'toolStart': {
        if (!toolId || toolId.length > MAX_TOOL_ID || a.tools.size >= MAX_ACTIVE_TOOLS) return;
        const toolName = trunc(typeof e.tool === 'string' ? e.tool : '', MAX_TOOL_NAME);
        const status = label(e.label) || `Using ${toolName}`;
        const sub = isSubagentToolName(toolName);
        a.tools.set(toolId, sub);
        this.emit({ t: 'toolStart', id, toolId, status, toolName });
        if (sub) this.emit({ t: 'subagentStart', id, parentToolId: toolId, toolId, status });
        return;
      }
      case 'toolDone': {
        const sub = a.tools.get(toolId);
        if (sub === undefined) return;
        a.tools.delete(toolId);
        if (sub) this.emit({ t: 'subagentClear', id, parentToolId: toolId });
        this.emit({ t: 'toolDone', id, toolId });
        return;
      }
      case 'turnEnd':
        a.tools.clear();
        this.emit({ t: 'toolsClear', id });
        this.emit({ t: 'status', id, status: 'waiting' });
        return;
      case 'waiting':
        this.emit({ t: 'permission', id });
        return;
      case 'resumed':
        this.emit({ t: 'permissionClear', id });
        return;
      case 'tokens': {
        const input = agentCount(e.in);
        const output = agentCount(e.out);
        if (input !== null || output !== null) {
          this.emit({ t: 'tokens', id, inputTokens: input ?? 0, outputTokens: output ?? 0 });
        }
      }
    }
  }
}

export const liveAgents = new LiveAgents((ev) => director.apply(ev));

/** Marks a messaging token (`TOKEN_PREFIX` in the Rust server's `agent_mail`). */
const LINK_PREFIX = 'pxm_';

/** The account behind a mod's bearer — its agent token, or its messaging token. */
function agentOwner(authorization: string | undefined): string | undefined {
  const token = authorization?.startsWith('Bearer ') ? authorization.slice(7) : '';
  if (!token || token.length > 256) return undefined;
  let user = undefined;
  if (token.startsWith(LINK_PREFIX)) {
    const hash = crypto.createHash('sha256').update(token).digest('hex');
    const r = db.prepare('SELECT user_id FROM agent_links WHERE token_hash = ?').get(hash) as
      | { user_id: string }
      | undefined;
    user = r ? userStore.get(r.user_id) : undefined;
  } else {
    user = userStore.getByAgentToken(token);
  }
  return user && !user.disabled ? user.userId : undefined;
}

/** Mount the route. It authorizes itself: a mod has no session, only its owner's token. */
export function registerAgentEvents(app: Express): void {
  app.post('/agents/events', express.json({ limit: '64kb' }), (req: Request, res: Response) => {
    const owner = agentOwner(req.headers.authorization);
    if (!owner) return void res.status(401).json({ error: 'unauthorized' });
    const { s, e } = (req.body ?? {}) as { s?: unknown; e?: unknown };
    if (typeof s !== 'string' || !s || s.length > MAX_SESSION_KEY_LEN) {
      return void res.status(400).json({ error: 'bad session' });
    }
    if (!liveAgents.apply(owner, s, Array.isArray(e) ? e : [], Date.now())) {
      return void res.status(429).json({ error: 'too many agents' });
    }
    res.status(204).end();
  });
  const sweeper = setInterval(() => liveAgents.sweep(Date.now()), 5000);
  sweeper.unref();
}
