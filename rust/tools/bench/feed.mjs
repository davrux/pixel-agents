// Keeps N agents working on a server's /feed for as long as it runs: the bench's stand-in for N
// Claude sessions. Each agent opens a tool (an assistant `tool_use`), closes it about two seconds
// later (a user `tool_result`) and opens the next after a short gap, so the figure stays in a
// working pose and the server never idles it (it idles a session only when no tool is open and the
// feed has been quiet).
//
//   node feed.mjs <ws://host:port/feed> <agent-token> <agents> [<user-id>]
//
// Needs Node >= 21 (global WebSocket). Credentials travel in the subprotocol header, like
// feeder/pixel-agents-feeder.cjs does. Exits when the socket closes (the bench restarts nothing).
const [url, token, countArg, user = 'bench'] = process.argv.slice(2);
const count = Number.parseInt(countArg, 10);
if (!url || !token || !(count >= 0)) {
  console.error('usage: node feed.mjs <ws-url> <agent-token> <agents> [<user-id>]');
  process.exit(2);
}
const b64 = (s) => Buffer.from(String(s), 'utf8').toString('base64url');
const ws = new WebSocket(url, ['pa1', `u.${b64(user)}`, `t.${b64(token)}`]);

const TOOLS = [
  ['Edit', (n) => ({ file_path: `/work/src/module${n}.rs` })],
  ['Read', (n) => ({ file_path: `/work/src/lib${n}.rs` })],
  ['Bash', (n) => ({ description: `Running test ${n}` })],
  ['Grep', (n) => ({ pattern: `fn handler${n}` })],
];

function send(session, lines) {
  if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ s: session, p: 'bench', ls: lines.map((l) => JSON.stringify(l)) }));
}

function agent(i) {
  const session = `bench-${i}`;
  let n = 0;
  const step = () => {
    const [name, input] = TOOLS[(i + n) % TOOLS.length];
    const id = `tool-${i}-${n++}`;
    send(session, [
      { type: 'assistant', message: { usage: { input_tokens: 1000 + n * 37, output_tokens: 200 + n * 11 }, content: [{ type: 'tool_use', id, name, input: input(n) }] } },
    ]);
    setTimeout(() => {
      send(session, [{ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: id }] } }]);
      setTimeout(step, 300 + Math.random() * 400);
    }, 1800 + Math.random() * 800);
  };
  // A fresh prompt first (what a real session starts with), staggered so the agents do not move in step.
  send(session, [{ type: 'user', message: { content: [{ type: 'text', text: 'go' }] } }]);
  setTimeout(step, 200 + Math.random() * 2000);
}

ws.onopen = () => {
  console.log(`feed: ${count} agents on ${url}`);
  for (let i = 0; i < count; i++) agent(i);
};
ws.onclose = (e) => {
  console.log(`feed: closed (${e.code})`);
  process.exit(0);
};
ws.onerror = () => {};
