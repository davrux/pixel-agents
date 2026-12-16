//! The agent feed — a port of `server/src/ingest/feedServer.ts`.
//!
//! `GET /feed` upgrades to a WebSocket authenticated by the OWNER's agent token, which travels in
//! `Sec-WebSocket-Protocol` (`t.<base64url>`), never the URL. Each frame `{ s, ls, r? }` carries a
//! session key and transcript lines; each session key becomes one agent (at most
//! [`MAX_AGENTS_PER_FEED`] per connection — every agent is an entity every viewer renders). The
//! parsed [`AgentEvent`]s go to the world through [`FeedHub`], labelled with the owner's user id.
//!
//! The feed REPORTS, it does not decide: nothing here is a behaviour tree.
//!
//! [`live`] is its successor: `POST /agents/events` from the Claude Code mod (`mods/pixel-agents`),
//! which sends what happened instead of transcript lines. A session the mod reports is ignored
//! here, so running both never shows one agent twice.

pub mod live;
pub mod parser;

pub use parser::{AgentEvent, ParseState, agent_count, parse_line};

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::ApiState;
use crate::gate::blocking;

const MAX_FEED_FRAME_BYTES: usize = 16 << 20;
const MAX_SESSION_KEY_LEN: usize = 128;
pub const MAX_AGENTS_PER_FEED: usize = 128;
const TEXT_IDLE_AFTER: Duration = Duration::from_secs(4);
const ACTIVE_IDLE_AFTER: Duration = Duration::from_secs(90);
/// Events buffered for the world. A world that stops consuming loses events (logged), never memory.
const CHANNEL_CAPACITY: usize = 8192;

/// One event for the world, with the account whose agents these are.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedEvent {
    /// The owner's user id — the label an agent's `created` carries.
    pub owner: String,
    pub event: AgentEvent,
}

/// The channel from every feed connection to the world.
pub struct FeedHub {
    tx: mpsc::Sender<FeedEvent>,
    rx: Mutex<Option<mpsc::Receiver<FeedEvent>>>,
    next_id: AtomicU64,
    /// Sessions reported by the mod.
    pub live: live::LiveAgents,
}

impl Default for FeedHub {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
        FeedHub {
            tx,
            rx: Mutex::new(Some(rx)),
            next_id: AtomicU64::new(1),
            live: live::LiveAgents::default(),
        }
    }
}

impl FeedHub {
    /// The receiving end, once — the world takes it at startup.
    pub fn take_receiver(&self) -> Option<mpsc::Receiver<FeedEvent>> {
        self.rx.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    fn send(&self, owner: &str, event: AgentEvent) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.tx.try_send(FeedEvent {
            owner: owner.to_owned(),
            event,
        }) {
            tracing::warn!("[feed] the world is not consuming agent events; dropping");
        }
    }

    /// Agent ids are process-wide, like `nextAgentId`.
    fn next_agent(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }
}

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/feed", get(feed)).merge(live::routes())
}

/// `decodeProtocols`: `u.<b64url user>`, `t.<b64url token>`.
fn decode_protocols(headers: &HeaderMap) -> (Option<String>, Vec<String>) {
    let raw = headers
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let offered: Vec<String> = raw
        .split(',')
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    let token = offered.iter().find_map(|p| {
        let b = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(p.strip_prefix("t.")?.trim_end_matches('='))
            .ok()?;
        String::from_utf8(b).ok()
    });
    (token, offered)
}

async fn feed(State(state): State<Arc<ApiState>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let (token, offered) = decode_protocols(&headers);
    let st = state.clone();
    let owner = match token {
        Some(t) => blocking(move || st.users.get_by_agent_token(&t).filter(|u| !u.disabled))
            .await
            .ok()
            .flatten(),
        None => None,
    };
    // `ws` selects the first offered subprotocol; do the same so existing feeders connect.
    let ws = ws
        .max_message_size(MAX_FEED_FRAME_BYTES)
        .max_frame_size(MAX_FEED_FRAME_BYTES);
    let ws = match offered.first() {
        Some(p) => ws.protocols([p.clone()]),
        None => ws,
    };
    ws.on_upgrade(move |socket| async move {
        match owner {
            Some(u) => run_conn(state, u.user_id, socket).await,
            None => {
                let mut socket = socket;
                let _ = socket
                    .send(Message::Close(Some(axum::extract::ws::CloseFrame {
                        code: 4001,
                        reason: "unauthorized".into(),
                    })))
                    .await;
            }
        }
    })
    .into_response()
}

/// How long a quiet session keeps its character.
fn session_ttl() -> Duration {
    Duration::from_millis(
        std::env::var("PIXEL_FEED_SESSION_TTL_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(600_000),
    )
}

struct Agent {
    id: u64,
    parser: ParseState,
    last: Instant,
    idled: bool,
}

async fn run_conn(state: Arc<ApiState>, owner: String, mut socket: WebSocket) {
    tracing::info!("[feed] client connected: {owner}");
    let hub = &state.feed;
    let session_ttl = session_ttl();
    let mut sessions: HashMap<String, Agent> = HashMap::new();
    let mut cap_warned = false;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            msg = socket.recv() => {
                let text = match msg {
                    Some(Ok(Message::Text(t))) => t.to_string(),
                    Some(Ok(Message::Binary(b))) => String::from_utf8_lossy(&b).into_owned(),
                    Some(Ok(_)) => continue,
                    // A protocol violation (a frame over MAX_FEED_FRAME_BYTES, bad UTF-8, a reset)
                    // ends THIS connection and nothing else — the Node server once lost every
                    // zone to one oversized frame (e08eeec9). One line, never a stack per frame.
                    Some(Err(e)) => {
                        tracing::warn!("[feed] connection error, closed: {e}");
                        break;
                    }
                    None => break,
                };
                let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) else { continue };
                let Some(s) = m.get("s").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= MAX_SESSION_KEY_LEN) else { continue };
                let Some(lines) = m.get("ls").and_then(Value::as_array) else { continue };
                // The mod speaks for this session: it knows more than the transcript does.
                if hub.live.claims(&owner, s) {
                    if let Some(a) = sessions.remove(s) {
                        hub.send(&owner, AgentEvent::Removed { id: a.id });
                    }
                    continue;
                }
                if !sessions.contains_key(s) {
                    if sessions.len() >= MAX_AGENTS_PER_FEED {
                        if !cap_warned {
                            cap_warned = true;
                            tracing::warn!("[feed] {owner}: at {MAX_AGENTS_PER_FEED} agents, ignoring further sessions");
                        }
                        continue;
                    }
                    let id = hub.next_agent();
                    sessions.insert(s.to_owned(), Agent { id, parser: ParseState::default(), last: Instant::now(), idled: false });
                    hub.send(&owner, AgentEvent::Created { id, label: Some(owner.clone()) });
                }
                let a = sessions.get_mut(s).expect("inserted above");
                // A replayed backlog keeps the main agent but not its historical sub-agent churn.
                let replay = m.get("r").and_then(Value::as_i64) == Some(1);
                for line in lines.iter().filter_map(Value::as_str) {
                    parse_line(a.id, line, &mut a.parser, &mut |ev| {
                        if replay {
                            match &ev {
                                AgentEvent::SubagentStart { .. } | AgentEvent::SubagentClear { .. } => return,
                                AgentEvent::ToolStart { tool_name, .. } if parser::SUBAGENT_TOOLS.contains(&tool_name.as_str()) => return,
                                _ => {}
                            }
                        }
                        hub.send(&owner, ev);
                    });
                }
                a.last = Instant::now();
                a.idled = false;
            }
            _ = tick.tick() => {
                // Inactivity → idle (not a turn end), and a long-quiet session despawns.
                sessions.retain(|s, a| {
                    if hub.live.claims(&owner, s) {
                        hub.send(&owner, AgentEvent::Removed { id: a.id });
                        return false;
                    }
                    if !a.parser.active_tool_names.is_empty() {
                        return true;
                    }
                    let quiet = a.last.elapsed();
                    if quiet >= session_ttl {
                        hub.send(&owner, AgentEvent::Removed { id: a.id });
                        return false;
                    }
                    let after = if a.parser.had_tools_in_turn { ACTIVE_IDLE_AFTER } else { TEXT_IDLE_AFTER };
                    if !a.idled && quiet >= after {
                        a.idled = true;
                        hub.send(&owner, AgentEvent::ToolsClear { id: a.id });
                        hub.send(&owner, AgentEvent::Status { id: a.id, status: "idle" });
                    }
                    true
                });
            }
        }
    }
    for a in sessions.values() {
        hub.send(&owner, AgentEvent::Removed { id: a.id });
    }
    tracing::info!("[feed] client disconnected: {owner}");
}
