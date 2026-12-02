#!/usr/bin/env node
/*
 * pixel-agents-client.js — pixel-agents CLIENT.
 *
 * Reads the local Claude transcripts (~/.claude/projects/STAR/STAR.jsonl) and
 * STREAMS new lines over a WebSocket connection to the central pixel-agents
 * server (endpoint /feed). NO hook, NO writing to disk.
 *
 * The feed shares the viewer's port, so --server is just the viewer URL with a
 * ws(s):// scheme and a /feed path (e.g. wss://my-host/feed, or :6161 locally).
 *
 * Usage (node feeder/pixel-agents-feeder.cjs ...):
 *   node feeder/pixel-agents-feeder.cjs --server ws://<server>:6161/feed \
 *        --user <name> --token <AUTH-TOKEN> [--root <dir>] [--interval 1000]
 *        [--insecure]   # accept a self-signed cert on a wss:// server (dev only)
 *
 * Env alternatives: PIXEL_SERVER_URL, PIXEL_USER, PIXEL_STREAM_TOKEN,
 *                    PIXEL_PROJECTS_ROOT, PIXEL_FEED_INTERVAL, PIXEL_FEED_MAXAGE
 */
'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');

function arg(name, def) {
  const i = process.argv.indexOf(name);
  return i !== -1 && process.argv[i + 1] ? process.argv[i + 1] : def;
}
function flag(name) {
  return process.argv.includes(name);
}

const SERVER = arg('--server', process.env.PIXEL_SERVER_URL || '');
const USER = arg('--user', process.env.PIXEL_USER || os.hostname()).slice(0, 16);
const TOKEN = arg('--token', process.env.PIXEL_STREAM_TOKEN || '');
const ROOT = arg('--root', process.env.PIXEL_PROJECTS_ROOT || path.join(os.homedir(), '.claude', 'projects'));
const INTERVAL = parseInt(arg('--interval', process.env.PIXEL_FEED_INTERVAL || '1000'), 10);
const MAXAGE = parseInt(arg('--maxage', process.env.PIXEL_FEED_MAXAGE || '600000'), 10);
// --insecure: accept a self-signed TLS cert on the (wss) --server. Scoped to this
// feeder process only (it talks to nothing but our server). Dev use only — for
// real deployments use a trusted cert (Let's Encrypt / mkcert) instead.
const INSECURE = flag('--insecure') || process.env.PIXEL_FEED_INSECURE === '1';
if (INSECURE) {
  process.env.NODE_TLS_REJECT_UNAUTHORIZED = '0';
  console.warn('[client] WARNING: --insecure — TLS certificate verification disabled (self-signed dev only).');
}

if (!SERVER || !TOKEN) {
  console.error('[client] ERROR: --server <ws-url> and --token <t> are required (or PIXEL_SERVER_URL/PIXEL_STREAM_TOKEN).');
  process.exit(2);
}
if (!/^[\x21-\x7e]{1,16}$/.test(USER)) {
  console.error(`[client] ERROR: invalid --user "${USER}" (1..16 printable ASCII, no spaces).`);
  process.exit(2);
}
if (typeof WebSocket === 'undefined') {
  console.error('[client] ERROR: Node without global WebSocket (Node >= 21 required).');
  process.exit(1);
}

// Credentials travel in the Sec-WebSocket-Protocol header (base64url), NOT in the
// URL — so the token never lands in access logs / proxy logs / process URLs.
const b64url = (s) => Buffer.from(String(s), 'utf8').toString('base64url');
const SUBPROTOCOLS = ['pa1', `u.${b64url(USER)}`, `t.${b64url(TOKEN)}`];

// The server closes the connection (1009) on a frame over its cap — 16 MiB,
// MAX_FEED_FRAME_BYTES in server/src/ingest/feedServer.ts — and a close makes this
// feeder reconnect and send the same backlog again, forever. A long session's
// transcript is far bigger than that (44 MB was the one that showed it), so a
// backlog goes out as several messages for the same session instead of one. The
// server takes any number of them; each carries the replay flag on its own.
const MAX_MESSAGE_BYTES = 4 << 20;
// One LINE may be bigger than a message's budget and still fit a frame; it then
// travels alone. Past this it cannot be sent at all and is left out, loudly: one
// line missing costs a tool event, the connection costs every agent on this machine.
const MAX_LINE_BYTES = 12 << 20;

/** Splits `lines` into runs whose JSON stays under `budget` bytes. A line over
 *  `hardCap` is dropped (`onDrop(bytes)`); one between the two gets a run of its own. */
function batchLines(lines, budget, hardCap, onDrop) {
  const out = [];
  let cur = [];
  let size = 0;
  for (const line of lines) {
    // What the line costs inside the message: quoted and escaped, plus its comma.
    const cost = Buffer.byteLength(JSON.stringify(line), 'utf8') + 1;
    if (cost > hardCap) { onDrop(cost); continue; }
    if (cur.length > 0 && size + cost > budget) { out.push(cur); cur = []; size = 0; }
    cur.push(line);
    size += cost;
  }
  if (cur.length > 0) out.push(cur);
  return out;
}

/** What a line means to the server's parser (server/src/ingest/transcriptParser.ts), as far
 *  as a backlog needs to know: does it RESET the agent's state, and does it carry a token
 *  count. The two resets are the definitive turn end (`turn_duration`) and a fresh user
 *  prompt, which the parser recognises as a user record whose content is a list with no
 *  tool result in it. Keep this in step with the parser: a reset it does not know about
 *  would cut away lines the server still needs. */
function lineFacts(line) {
  let rec;
  try { rec = JSON.parse(line); } catch { return { reset: false, usage: null }; }
  if (!rec || typeof rec !== 'object') return { reset: false, usage: null };
  const u = rec.message && rec.message.usage;
  const usage = u && (u.input_tokens > 0 || u.output_tokens > 0)
    ? { input_tokens: u.input_tokens, output_tokens: u.output_tokens }
    : null;
  if (rec.type === 'system' && rec.subtype === 'turn_duration') return { reset: true, usage };
  const content = (rec.message && rec.message.content) != null ? rec.message.content : rec.content;
  if (rec.type === 'user' && Array.isArray(content)
      && !content.some((b) => b && b.type === 'tool_result' && b.tool_use_id)) {
    return { reset: true, usage };
  }
  return { reset: false, usage };
}

/** The CURRENT STATE of a session, as transcript lines: everything from the last reset on.
 *  The server derives an agent from the lines it is given, and every reset throws away what
 *  came before it, so the lines before the last one change nothing — a 44 MB transcript was
 *  being uploaded, parsed on the thread the world ticks on and discarded, on every connect.
 *  Read from the end, so a long session costs as much as its last turn.
 *
 *  Two things outlive a reset and are carried over: the token count (the newest one, as one
 *  synthetic assistant record with no content, when the kept lines have none of their own)
 *  and the team labels, which Claude writes at the root of every record, the kept ones too.
 *  With no reset in the file there is nothing to cut and the lines are returned as they are. */
function currentState(lines) {
  let start = -1;
  let usageKept = false;
  for (let i = lines.length - 1; i >= 0; i--) {
    const f = lineFacts(lines[i]);
    if (f.usage) usageKept = true;
    if (f.reset) { start = i; break; }
  }
  if (start <= 0) return lines;
  const kept = lines.slice(start);
  if (usageKept) return kept;
  for (let i = start - 1; i >= 0; i--) {
    const u = lineFacts(lines[i]).usage;
    if (u) {
      kept.unshift(JSON.stringify({ type: 'assistant', message: { usage: u, content: [] } }));
      break;
    }
  }
  return kept;
}

// Per file: { read: bytes already read, leftover: incomplete trailing line }
const state = new Map();
let ws = null;
let timer = null;

function listJsonl() {
  const out = [];
  let dirs;
  try { dirs = fs.readdirSync(ROOT, { withFileTypes: true }); } catch { return out; }
  for (const d of dirs) {
    if (!d.isDirectory()) continue;
    const dir = path.join(ROOT, d.name);
    let files;
    try { files = fs.readdirSync(dir); } catch { continue; }
    for (const f of files) {
      if (f.endsWith('.jsonl')) {
        out.push({ project: d.name, session: f.slice(0, -'.jsonl'.length), file: path.join(dir, f) });
      }
    }
  }
  return out;
}

function tick() {
  if (!ws || ws.readyState !== WebSocket.OPEN) return;
  const now = Date.now();
  for (const meta of listJsonl()) {
    let stat;
    try { stat = fs.statSync(meta.file); } catch { continue; }

    let st = state.get(meta.file);
    if (!st) {
      // First sighting: read a fresh session from the start (its current state is
      // cut out of it below), ignore old ones from end-of-file onward. The initial backlog of a fresh
      // session is flagged as replay (r:1) so the server can suppress its
      // historical sub-agent churn — otherwise a transcript that used Task/Agent
      // would pop several sub-agents at once on connect.
      const fresh = now - stat.mtimeMs <= MAXAGE;
      st = { read: fresh ? 0 : stat.size, leftover: '', replay: fresh && stat.size > 0 };
      state.set(meta.file, st);
    }
    if (stat.size < st.read) { st.read = 0; st.leftover = ''; } // truncation/rotation
    if (stat.size === st.read) continue;

    let chunk;
    try {
      const fd = fs.openSync(meta.file, 'r');
      const buf = Buffer.alloc(stat.size - st.read);
      fs.readSync(fd, buf, 0, buf.length, st.read);
      fs.closeSync(fd);
      chunk = buf.toString('utf-8');
    } catch { continue; }
    st.read = stat.size;

    const text = st.leftover + chunk;
    const parts = text.split('\n');
    st.leftover = parts.pop(); // keep the last (possibly incomplete) line
    let lines = parts.filter((l) => l.trim().length > 0);
    if (lines.length === 0) continue;
    // A backlog is sent as the session's current state, not as its history.
    if (st.replay) lines = currentState(lines);

    try {
      const batches = batchLines(lines, MAX_MESSAGE_BYTES, MAX_LINE_BYTES, (bytes) => {
        console.warn(`[client] ${meta.session}: one line of ${bytes} bytes is too big to send, left out.`);
      });
      for (const ls of batches) {
        const msg = { s: meta.session, p: meta.project, ls };
        if (st.replay) msg.r = 1; // initial backlog → server suppresses sub-agent churn
        ws.send(JSON.stringify(msg));
      }
      st.replay = false; // only the first (backlog) read of this session is replay
    } catch (e) {
      // Send error -> don't mark bytes as sent, retry next tick
      st.read -= chunk.length;
      st.leftover = '';
    }
  }
}

function connect() {
  console.log(`[client] connecting as "${USER}" -> ${SERVER}`);
  ws = new WebSocket(SERVER, SUBPROTOCOLS);
  ws.onopen = () => {
    console.log('[client] connected. Streaming', ROOT);
    // Re-replay recent sessions on every (re)connect: the server may be freshly
    // (re)started and have no agents, so resend each fresh session's backlog —
    // including its final turn_duration — otherwise a re-created agent would be
    // stuck "active" and never go idle. (Replayed backlog suppresses sub-agents.)
    state.clear();
    if (timer) clearInterval(timer);
    timer = setInterval(tick, INTERVAL);
  };
  ws.onclose = (e) => {
    console.error(`[client] disconnected (code ${e.code}). Retrying in 3s.`);
    if (timer) { clearInterval(timer); timer = null; }
    setTimeout(connect, 3000);
  };
  ws.onerror = () => { /* onclose follows */ };
}

if (require.main === module) connect();
else module.exports = { batchLines, currentState, lineFacts };
