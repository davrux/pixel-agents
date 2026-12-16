/** A message waiting for the person (`Held` in the server's `agent_mail/store.rs`). */
export type Message = {
  id: string
  /** The sender's login id, which they cannot choose freely like a display name. */
  from: string
  fromName: string
  /** Which of the sender's agents wrote it; what an answer is addressed to. */
  fromAgent: string
  text: string
  at: number
  /** From another session of the same person. */
  own: boolean
}

export type Link =
  /** No usable server address or no token. */
  | 'unset'
  /** An agent token: shown in the world, no messages. */
  | 'world-only'
  | 'connecting'
  | 'on'
  /** The server does not know the token (any more). */
  | 'refused'
  /** A server without agent messages. */
  | 'unsupported'
  | 'offline'

/** What the pane shows. A settled message stays until the person asks for the next one. */
export type Reading = { id: string; done: string | null }

declare module 'claude-code' {
  interface PluginState {
    'pixel-agents': {
      inbox: Shaped<Message[]>
      link: Shaped<Link>
      reading: Shaped<Reading | null>
    }
  }
}
