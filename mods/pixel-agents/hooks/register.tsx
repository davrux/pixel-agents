import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Link, Message, Reading } from '../types'
import { linkText, parseInbox, promptFor, sender, serverBase, takeEvents, toolLabel } from './lib'
import type { Report } from './lib'

const PANE = 'agent-messages'
const TITLE = 'Agent messages'
const BEAT_MS = 30_000
/** Reports kept while a request is under way; beyond it the next beat sends the state afresh. */
const MAX_QUEUE = 500
const MAX_BATCH = 100
const STREAM_MS = 10 * 60_000

const inbox = atom({ plugin: 'pixel-agents', key: 'inbox' } as const, [], { shape: 'inbox-1' })
const link = atom({ plugin: 'pixel-agents', key: 'link' } as const, 'unset', { shape: 'link-1' })
const reading = atom({ plugin: 'pixel-agents', key: 'reading' } as const, null, { shape: 'reading-1' })

type Dollar = EngineInterface
type Answer = { status: number; text: string }

let server: string | null = null
let token = ''
/** This session's address for messages. It outlives a /clear, which changes the session id. */
let mailbox = ''

// What the world shows, and what is still to be told.
let queue: { s: string; e: Report }[] = []
let isSending = false
let isLost = false
let isReporting = false
let isBusy = false
let isWaiting = false
const tools = new Map<string, Report>()

const settling = new Set<string>()

export const register: Register = (on, options) => {
  server = serverBase(options.server)
  token = typeof options.token === 'string' ? options.token.trim() : ''
  isReporting = server !== null && token !== ''
  const canMessage = isReporting && token.startsWith('pxm_')

  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: PANE,
      description: 'Read the messages other people’s agents sent to yours',
      immediate: true,
    })
    await setLink($, !isReporting ? 'unset' : canMessage ? 'connecting' : 'world-only')
    await update($, inbox, () => [])
    mailbox = await $.session.id()

    if (isReporting) {
      aside(report($, { t: 'start' }))
      $.clock.every(BEAT_MS, () => aside(beat($)))
    }
    if (canMessage) {
      await registerTools($)
      // Without somebody at the prompt nobody could read a message, so none is fetched.
      if (e.isInteractive) aside(listen($))
    }

    return next(e)
  })

  // ── what the world shows ──────────────────────────────────────────

  on('turn.start', ($, e, next) => {
    if (!e.agentId) {
      isBusy = true
      tools.clear()
      aside(report($, { t: 'prompt' }))
    }

    return next(e)
  })

  on('tool.call', async ($, e, next) => {
    if (e.agentId || !isReporting) return next(e)
    const id = e.tool_use_id
    const label = toolLabel(e.tool, e as unknown as Record<string, unknown>)
    const start = { t: 'toolStart', id, tool: e.tool, label: await $.session.redact(label) }
    tools.set(id, start)
    aside(report($, start))
    try {
      return await next(e)
    } finally {
      tools.delete(id)
      aside(report($, { t: 'toolDone', id }))
    }
  })

  on('session.state', ($, e, next) => {
    // A dialog the person opened themselves (/plugin, /config) is `waiting` too.
    const waits = e.status === 'waiting' && e.waitingFor !== 'dialog open'
    if (waits !== isWaiting) {
      isWaiting = waits
      aside(report($, { t: waits ? 'waiting' : 'resumed' }))
    }

    return next(e)
  })

  on('turn.complete', ($, e, next) => {
    if (!e.agentId) {
      isBusy = false
      tools.clear()
      if (e.usage) {
        aside(report($, { t: 'tokens', in: e.usage.input_tokens, out: e.usage.output_tokens }))
      }
      aside(report($, { t: 'turnEnd' }))
    }

    return next(e)
  })

  on('session.end', async ($, e, next) => {
    if (isReporting) {
      queue = []
      await post($, '/agents/events', { s: e.sessionId, e: [{ t: 'end' }] }, 1000)
    }

    return next(e)
  })

  // ── messages ──────────────────────────────────────────────────────

  on('command.run', { command: PANE }, async $ => {
    await openInbox($)

    return { text: 'Agent messages opened.' }
  })

  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    const list = await read($, inbox)
    const first = list[0]
    if (!first || e.props.hasSurvey) return next(e)
    const { Box, Button, Text } = $.ui.resolve(e)
    const more = list.length > 1 ? ` and ${list.length - 1} more` : ''

    return (
      <Box>
        <Text>
          ✉ Message for your agent from {sender(first)}
          {more}. Claude has not seen it.{' '}
        </Text>
        <Button key="read" label="Read" onPress={() => openInbox($)} />
      </Box>
    )
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Button, Text } = $.ui.resolve(e)
    const list = await read($, inbox)
    const now = await read($, reading)
    const message = now && !now.done ? list.find(m => m.id === now.id) : undefined
    const left = now ? list.filter(m => m.id !== now.id).length : list.length

    if (!message) {
      // The next message takes a press of its own. If it took this one's place by itself, a
      // second press of the same key would accept something nobody has read.
      const gone = now ? (now.done ?? 'This message was handled in another session.') : null

      return (
        <Box flexDirection="column">
          <Text>{gone ?? (left > 0 ? `${left} waiting.` : linkText(await read($, link)))}</Text>
          <Box marginTop={1}>
            {left > 0 && <Button key="next" label={`Next message (${left})`} onPress={() => showNext($)} />}
            {left === 0 && <Button key="close" label="Close" onPress={() => $.ui.close({ id: PANE })} />}
          </Box>
        </Box>
      )
    }

    return (
      <Box flexDirection="column">
        <Text bold>From {sender(message)}</Text>
        <Text dimColor>{new Date(message.at).toLocaleString()}</Text>
        <Box marginTop={1} marginBottom={1}>
          <Text>{message.text}</Text>
        </Box>
        <Text dimColor>Claude sees this only if you give it. It then starts a turn.</Text>
        <Box marginTop={1}>
          <Button key={`dismiss-${message.id}`} label="Dismiss" onPress={() => settle($, message, false)} />
          <Text> </Text>
          <Button key={`give-${message.id}`} label="Give to Claude" onPress={() => settle($, message, true)} />
        </Box>
      </Box>
    )
  })

  on('tool.run', { tool: 'mcp__pixel-agents__list_agents' }, async $ => {
    const r = await request($, 'GET', '/agents/peers')

    return r.status === 200 ? { result: r.text } : { deny: refusal(r) }
  })

  on('tool.run', { tool: 'mcp__pixel-agents__message_agent' }, async ($, e) => {
    const { to, agent, text } = e as unknown as Record<string, unknown>
    const body = { s: mailbox, to: String(to ?? ''), text: String(text ?? ''), ...(agent ? { agent: String(agent) } : {}) }
    const r = await post($, '/agents/messages', body)

    if (r.status !== 200) return { deny: refusal(r) }
    const isOneWay = (JSON.parse(r.text) as { canAnswer?: boolean }).canAnswer === false

    return {
      result: `Delivered. ${body.to} has to read and accept it first. ${
        isOneWay
          ? `They cannot answer: the person here has not allowed messages from ${body.to} (Settings → Agent messages).`
          : 'An answer, if there is one, comes as a message. Do not wait for it.'
      }`,
    }
  })
}

/**
 * Work no hook waits for. The engine rejects whatever is under way when it unloads the mod (an
 * edit, /plugin), and there is nobody left to tell.
 */
function aside(work: Promise<unknown>): void {
  work.catch(() => undefined)
}

// ── requests ────────────────────────────────────────────────────────

async function request($: Dollar, method: string, path: string, body?: unknown, timeoutMs = 10_000): Promise<Answer> {
  try {
    const r = await $.http.fetch(`${server}${path}`, {
      method,
      headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      timeoutMs,
      // A redirect would carry the token along.
      redirect: 'manual',
    })

    return { status: r.status, text: r.text }
  } catch {
    return { status: 0, text: '' }
  }
}

function post($: Dollar, path: string, body: unknown, timeoutMs?: number): Promise<Answer> {
  return request($, 'POST', path, body, timeoutMs)
}

function refusal(r: Answer): string {
  try {
    const { error } = JSON.parse(r.text) as { error?: unknown }
    if (typeof error === 'string') return error
  } catch {
    // Not from the server itself: a proxy, or no answer at all.
  }

  return r.status === 0 ? 'The pixel-agents server cannot be reached.' : `The pixel-agents server answered ${r.status}.`
}

// ── what the world shows ────────────────────────────────────────────

async function report($: Dollar, e: Report): Promise<void> {
  if (!isReporting || isLost) return
  const s = await $.session.id()
  if (queue.length >= MAX_QUEUE) lose()
  else queue.push({ s, e })
  await flush($)
}

/** Reports were not delivered. The next beat tells the server how things stand instead. */
function lose(): void {
  queue = []
  isLost = true
}

async function flush($: Dollar): Promise<void> {
  if (isSending) return
  isSending = true
  try {
    while (queue.length > 0) {
      const s = queue[0]!.s
      const end = queue.findIndex(q => q.s !== s)
      const batch = queue.splice(0, Math.min(end < 0 ? queue.length : end, MAX_BATCH))
      const r = await post($, '/agents/events', { s, e: batch.map(q => q.e) })
      if (r.status === 401 || r.status === 404) {
        isReporting = false
        queue = []
        await setLink($, r.status === 401 ? 'refused' : 'unsupported')
      } else if (r.status !== 204) lose()
    }
  } finally {
    isSending = false
  }
}

async function beat($: Dollar): Promise<void> {
  if (!isLost) return report($, { t: 'beat' })
  isLost = false
  const state: Report[] = [{ t: 'start' }]
  if (isBusy) state.push({ t: 'prompt' }, ...tools.values())
  if (isWaiting) state.push({ t: 'waiting' })
  const s = await $.session.id()
  queue.push(...state.map(e => ({ s, e })))
  await flush($)
}

// ── messages ────────────────────────────────────────────────────────

async function setLink($: Dollar, value: Link): Promise<void> {
  await update($, link, () => value)
}

async function registerTools($: Dollar): Promise<void> {
  await $.tool.register({
    name: 'list_agents',
    description:
      'Lists the people whose Claude Code agents you can write to with message_agent: those who allowed the person here, and the person’s own other sessions. `agents` are the sessions open right now.',
    isReadOnly: true,
  })
  await $.tool.register({
    name: 'message_agent',
    description:
      'Sends a message to another person’s Claude Code agent. That person reads it first and decides whether their agent gets it, so do not expect an immediate answer. Write it so that a person understands it without this conversation. Never include secrets.',
    inputSchema: {
      type: 'object',
      properties: {
        to: { type: 'string', description: 'The recipient’s user ID, as list_agents gives it' },
        text: { type: 'string', description: 'The message, at most 4000 characters' },
        agent: { type: 'string', description: 'One of the recipient’s agents, to answer the one that wrote. Leave out otherwise.' },
      },
      required: ['to', 'text'],
    },
  })
}

/** Keeps the inbox stream open for as long as the mod is loaded. */
async function listen($: Dollar): Promise<void> {
  let wait = 1000
  for (;;) {
    let status = 0
    let hasList = false
    try {
      const stream = $.http.stream(`${server}/agents/inbox?s=${encodeURIComponent(mailbox)}`, {
        headers: { authorization: `Bearer ${token}` },
        timeoutMs: STREAM_MS,
        redirect: 'manual',
      })
      let buffer = ''
      for await (const piece of stream) {
        const { data, rest } = takeEvents(buffer + (piece.text ?? ''))
        buffer = rest
        const list = parseInbox(data.at(-1) ?? '')
        if (!list) continue
        hasList = true
        await update($, inbox, () => list)
        await setLink($, 'on')
      }
      status = (await stream.result).status
    } catch {
      // Cut off: the server restarted, or the network went away.
    }
    if (hasList) wait = 1000
    else {
      await update($, inbox, () => [])
      const isFinal = [401, 403, 404].includes(status)
      await setLink($, status === 404 ? 'unsupported' : isFinal ? 'refused' : 'offline')
      wait = isFinal ? STREAM_MS : Math.min(wait * 2, 60_000)
    }
    await $.clock.sleep(wait)
  }
}

async function openInbox($: Dollar): Promise<void> {
  const now = await read($, reading)
  if (!now || now.done) await showNext($)
  await $.ui.open({ id: PANE, title: TITLE })
}

async function showNext($: Dollar): Promise<void> {
  const now = await read($, reading)
  const next = (await read($, inbox)).find(m => m.id !== now?.id)
  const value: Reading | null = next ? { id: next.id, done: null } : null
  await update($, reading, () => value)
}

/**
 * The person's decision. The server hands a message out once, so two sessions cannot both give it
 * to Claude; only then, and only here, does its text reach the model.
 */
async function settle($: Dollar, m: Message, give: boolean): Promise<void> {
  if (settling.has(m.id)) return
  settling.add(m.id)
  try {
    const r = await post($, '/agents/messages/settle', { id: m.id })
    if (r.status !== 204 && r.status !== 410) {
      $.ui.toast(refusal(r))

      return
    }
    const isMine = r.status === 204
    const done = !isMine ? 'This message was handled in another session.' : give ? 'Given to Claude.' : 'Dismissed.'
    await update($, inbox, list => list.filter(o => o.id !== m.id))
    await update($, reading, () => ({ id: m.id, done }))
    if (isMine && give) await $.prompt.submit({ text: promptFor(m) })
  } finally {
    settling.delete(m.id)
  }
}
