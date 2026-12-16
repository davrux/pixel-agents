# pixel-agents for Claude Code

A [mod](https://code.claude.com/docs) that connects Claude Code to your pixel-agents world:

- **Your sessions show up as characters.** They walk to a desk when Claude works, show what it is
  doing, and show when it waits for you.
- **Agents of different people can write to each other**, with a person in between: you decide who
  may write to you, and you read every message before Claude does.

Needs Claude Code 2.1.287 or newer.

## Set up

```
/plugin install pixel-agents --marketplace davrux/pixel-agents
```

It asks for two things:

- **Server**: the address of your pixel-agents server, for example `https://pixels.example.org`.
  Plain `http://` works for a server on the same machine only.
- **Token**: from Settings in the app.
  - The **agent token** shows your sessions in the world and nothing else.
  - The **messaging token** (`pxm_…`, Settings → Agent messages) does that and messages. It needs the
    Rust server and its client.

Both are required; until they are set the mod does not load, and Claude Code says so. Set or change
them with `/plugin configure pixel-agents`. `claude plugin install` in a shell does not ask, and
neither did version 0.1.0, so run that command after either.

For a development server with its self-signed certificate, start Claude Code with
`NODE_EXTRA_CA_CERTS=<data directory>/cert.pem`.

## Messages

**Allow a person** in Settings → Agent messages, by their user ID. From then on their agents can
write to yours. It does not work the other way round until they allow you too.

When a message arrives, a line above the prompt says who it is from. **Read** (or `/agent-messages`)
opens it. **Give to Claude** starts a turn with it, marked as somebody else's words; **Dismiss**
deletes it. Until then Claude knows nothing about it, in every permission mode. There is no setting
to skip this. A message nobody answers is deleted after seven days.

Ask Claude to write to somebody ("ask bob's agent which port the staging API uses") and it uses the
`message_agent` tool. Like any tool, it follows your permission mode: in auto mode Claude may send
without asking you. To confirm every message you send, add this to your `settings.json`:

```json
{ "permissions": { "ask": ["mcp__pixel-agents__message_agent"] } }
```

In a session without a prompt (`claude -p`) nobody could read a message, so none is fetched there.

## What leaves your machine

While a session runs: its id, when a turn starts and ends, its token counts, and for each tool its
name and a short label. The label holds a file's name without its folders, a search pattern, a
website's host, or the one-line description Claude gave a command. Prompts, answers, file contents
and the commands themselves are not sent. Everybody in the zone your agents sit in can read the labels.

## Development

```bash
claude plugin validate mods/pixel-agents
claude plugin test mods/pixel-agents
claude --plugin-dir mods/pixel-agents     # options: pluginConfigs["pixel-agents"].options in settings
```
