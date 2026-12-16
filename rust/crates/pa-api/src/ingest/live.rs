//! `POST /agents/events` — what a Claude Code session is doing, reported by the mod inside it
//! (`mods/pixel-agents`). The Node server has the same route (`server/src/ingest/agentEvents.ts`).
//!
//! One request is `{ s: <session id>, e: [event, …] }`, authorized by the owner's agent token (or
//! messaging token) as a bearer. Unlike `/feed` it carries no transcript: every event is a state
//! change with a short label the mod wrote, so a file's contents never leave the owner's machine.
//!
//! There is no connection whose end would remove an agent, so the mod sends a `beat` every 30 s
//! and a session not heard from for [`SILENT_AFTER`] is gone. A session that is open but quiet
//! keeps its claim and loses its character after the feed's usual time ([`super::session_ttl`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde::Deserialize;
use serde_json::Value;

use super::parser::{MAX_ACTIVE_TOOLS, MAX_TOOL_ID, SUBAGENT_TOOLS, agent_count, trunc};
use super::{AgentEvent, FeedHub, MAX_AGENTS_PER_FEED, MAX_SESSION_KEY_LEN, session_ttl};
use crate::ApiState;
use crate::gate::{error, unauthorized};

const MAX_BODY: usize = 64 * 1024;
const MAX_EVENTS: usize = 200;
/// Characters of a label drawn over an avatar.
const MAX_LABEL: usize = 60;
const MAX_TOOL_NAME: usize = 64;
/// Three missed beats.
const SILENT_AFTER: Duration = Duration::from_secs(90);
const SWEEP_EVERY: Duration = Duration::from_secs(5);

struct LiveAgent {
    /// The character, while there is one.
    id: Option<u64>,
    /// Last request of any kind, beats included.
    seen: Instant,
    /// Last request that said something happened.
    active: Instant,
    /// Tool calls under way, and whether each is a sub-agent.
    tools: HashMap<String, bool>,
}

/// Every session a mod reports, by (owner, session). An entry leaves when its session goes silent.
#[derive(Default)]
pub struct LiveAgents {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    map: HashMap<(String, String), LiveAgent>,
    sweeping: bool,
}

impl LiveAgents {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether the mod speaks for this session, so a transcript feed must not.
    pub fn claims(&self, owner: &str, session: &str) -> bool {
        self.lock().map.contains_key(&(owner.to_owned(), session.to_owned()))
    }

    /// Apply one request. `false` when the owner is at the cap and this session is new.
    fn apply(&self, hub: &FeedHub, owner: &str, session: &str, events: &[Value], now: Instant) -> bool {
        let mut inner = self.lock();
        let key = (owner.to_owned(), session.to_owned());
        if !inner.map.contains_key(&key) && inner.map.keys().filter(|(o, _)| o == owner).count() >= MAX_AGENTS_PER_FEED
        {
            return false;
        }
        let a = inner.map.entry(key).or_insert_with(|| LiveAgent {
            id: None,
            seen: now,
            active: now,
            tools: HashMap::new(),
        });
        a.seen = now;
        for e in events.iter().take(MAX_EVENTS) {
            a.event(hub, owner, e, now);
        }
        true
    }

    /// Remove what went silent or quiet; `false` when nothing is left to watch.
    fn sweep(&self, hub: &FeedHub, now: Instant, quiet_after: Duration) -> bool {
        let mut inner = self.lock();
        inner.map.retain(|(owner, _), a| {
            let silent = now.duration_since(a.seen) >= SILENT_AFTER;
            let quiet = a.tools.is_empty() && now.duration_since(a.active) >= quiet_after;
            if silent || quiet {
                a.leave(hub, owner);
            }
            !silent
        });
        inner.sweeping = !inner.map.is_empty();
        inner.sweeping
    }

    /// True for the one caller that must start the sweeper.
    fn start_sweeping(&self) -> bool {
        !std::mem::replace(&mut self.lock().sweeping, true)
    }
}

impl LiveAgent {
    fn leave(&mut self, hub: &FeedHub, owner: &str) {
        self.tools.clear();
        if let Some(id) = self.id.take() {
            hub.send(owner, AgentEvent::Removed { id });
        }
    }

    fn event(&mut self, hub: &FeedHub, owner: &str, e: &Value, now: Instant) {
        let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("");
        let t = s("t");
        match t {
            "end" => return self.leave(hub, owner),
            "start" | "prompt" | "toolStart" | "toolDone" | "turnEnd" | "waiting" | "resumed" | "tokens" => {}
            // `beat`, and whatever a newer mod sends that this server does not know.
            _ => return,
        }
        self.active = now;
        let id = *self.id.get_or_insert_with(|| {
            let id = hub.next_agent();
            let label = Some(owner.to_owned());
            hub.send(owner, AgentEvent::Created { id, label });
            id
        });
        let send = |ev| hub.send(owner, ev);
        match t {
            // A fresh or reconnected session: whatever was believed before is void.
            "start" => {
                self.tools.clear();
                send(AgentEvent::ToolsClear { id });
                send(AgentEvent::Status { id, status: "idle" });
            }
            "prompt" => {
                self.tools.clear();
                send(AgentEvent::ToolsClear { id });
                send(AgentEvent::Status { id, status: "active" });
            }
            "toolStart" => {
                let tool_id = s("id");
                if tool_id.is_empty() || tool_id.len() > MAX_TOOL_ID || self.tools.len() >= MAX_ACTIVE_TOOLS {
                    return;
                }
                let tool_name = trunc(s("tool"), MAX_TOOL_NAME);
                let status = match label(s("label")) {
                    l if l.is_empty() => format!("Using {tool_name}"),
                    l => l,
                };
                let sub = SUBAGENT_TOOLS.contains(&tool_name.as_str());
                self.tools.insert(tool_id.to_owned(), sub);
                send(AgentEvent::ToolStart {
                    id,
                    tool_id: tool_id.to_owned(),
                    status: status.clone(),
                    tool_name,
                });
                if sub {
                    send(AgentEvent::SubagentStart {
                        id,
                        parent_tool_id: tool_id.to_owned(),
                        tool_id: tool_id.to_owned(),
                        status,
                    });
                }
            }
            "toolDone" => {
                let tool_id = s("id").to_owned();
                match self.tools.remove(&tool_id) {
                    Some(true) => send(AgentEvent::SubagentClear {
                        id,
                        parent_tool_id: tool_id.clone(),
                    }),
                    Some(false) => {}
                    None => return,
                }
                send(AgentEvent::ToolDone { id, tool_id });
            }
            "turnEnd" => {
                self.tools.clear();
                send(AgentEvent::ToolsClear { id });
                send(AgentEvent::Status { id, status: "waiting" });
            }
            "waiting" => send(AgentEvent::Permission { id }),
            "resumed" => send(AgentEvent::PermissionClear { id }),
            "tokens" => {
                let (i, o) = (agent_count(e.get("in")), agent_count(e.get("out")));
                if i.is_some() || o.is_some() {
                    send(AgentEvent::Tokens {
                        id,
                        input_tokens: i.unwrap_or(0),
                        output_tokens: o.unwrap_or(0),
                    });
                }
            }
            _ => {}
        }
    }
}

/// One line, no control characters, capped: it is drawn in every viewer's world.
fn label(raw: &str) -> String {
    let line: String = crate::agent_mail::visible(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    trunc(&line, MAX_LABEL)
}

#[derive(Deserialize)]
struct Report {
    s: String,
    #[serde(default)]
    e: Vec<Value>,
}

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/agents/events", post(events))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

async fn events(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(caller) = crate::agent_mail::caller(&state, &headers).await else {
        return unauthorized();
    };
    let Ok(r) = serde_json::from_slice::<Report>(&body) else {
        return error(StatusCode::BAD_REQUEST, "bad request");
    };
    if r.s.is_empty() || r.s.len() > MAX_SESSION_KEY_LEN {
        return error(StatusCode::BAD_REQUEST, "bad session");
    }
    let hub = &state.feed;
    if !hub.live.apply(hub, &caller.user.user_id, &r.s, &r.e, Instant::now()) {
        return error(StatusCode::TOO_MANY_REQUESTS, "too many agents");
    }
    if hub.live.start_sweeping() {
        let weak = Arc::downgrade(&state);
        tokio::spawn(async move {
            let quiet_after = session_ttl();
            loop {
                tokio::time::sleep(SWEEP_EVERY).await;
                let Some(st) = weak.upgrade() else { return };
                if !st.feed.live.sweep(&st.feed, Instant::now(), quiet_after) {
                    return;
                }
            }
        });
    }
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn drain(rx: &mut tokio::sync::mpsc::Receiver<super::super::FeedEvent>) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(f) = rx.try_recv() {
            assert_eq!(f.owner, "ann");
            let v = serde_json::to_value(&f.event).unwrap();
            let detail = v.get("status").and_then(Value::as_str).unwrap_or("");
            out.push(format!("{} {detail}", v["t"].as_str().unwrap()).trim().to_owned());
        }
        out
    }

    #[test]
    fn a_session_from_start_to_end() {
        let hub = FeedHub::default();
        let mut rx = hub.take_receiver().unwrap();
        let now = Instant::now();
        let go = |e: Value| assert!(hub.live.apply(&hub, "ann", "s1", e.as_array().unwrap(), now));

        go(json!([{ "t": "beat" }]));
        assert!(drain(&mut rx).is_empty(), "a beat alone makes no character");
        assert!(hub.live.claims("ann", "s1") && !hub.live.claims("bob", "s1"));

        go(json!([{ "t": "start" }, { "t": "prompt" }]));
        assert_eq!(
            drain(&mut rx),
            ["created", "toolsClear", "status idle", "toolsClear", "status active"]
        );
        go(
            json!([{ "t": "toolStart", "id": "a", "tool": "Agent", "label": "Look\u{202e} around\n" }, { "t": "waiting" }, { "t": "resumed" }, { "t": "toolDone", "id": "a" }]),
        );
        assert_eq!(
            drain(&mut rx),
            [
                "toolStart Look around",
                "subagentStart Look around",
                "permission",
                "permissionClear",
                "subagentClear",
                "toolDone"
            ]
        );
        go(json!([{ "t": "toolDone", "id": "never-started" }, { "t": "from-the-future" }, 7]));
        assert!(drain(&mut rx).is_empty());
        go(json!([{ "t": "tokens", "in": "99999", "out": -4 }, { "t": "turnEnd" }, { "t": "end" }]));
        assert_eq!(drain(&mut rx), ["tokens", "toolsClear", "status waiting", "removed"]);
        assert!(
            hub.live.claims("ann", "s1"),
            "a late transcript line must not bring it back"
        );
    }

    #[test]
    fn silence_removes_and_quiet_only_hides() {
        let hub = FeedHub::default();
        let mut rx = hub.take_receiver().unwrap();
        let t0 = Instant::now();
        let ttl = Duration::from_secs(600);
        hub.live.apply(&hub, "ann", "s1", &[json!({ "t": "start" })], t0);
        drain(&mut rx);
        // Beats keep the claim; the character goes once nothing has happened for the ttl.
        let quiet = t0 + ttl;
        hub.live.apply(&hub, "ann", "s1", &[json!({ "t": "beat" })], quiet);
        assert!(hub.live.sweep(&hub, quiet, ttl));
        assert_eq!(drain(&mut rx), ["removed"]);
        assert!(hub.live.claims("ann", "s1"));
        // The next thing that happens brings it back.
        hub.live.apply(&hub, "ann", "s1", &[json!({ "t": "prompt" })], quiet);
        assert_eq!(drain(&mut rx)[0], "created");
        // A crashed session sends nothing at all, even with a tool under way.
        hub.live.apply(
            &hub,
            "ann",
            "s1",
            &[json!({ "t": "toolStart", "id": "x", "tool": "Bash" })],
            quiet,
        );
        drain(&mut rx);
        assert!(!hub.live.sweep(&hub, quiet + SILENT_AFTER, ttl));
        assert_eq!(drain(&mut rx), ["removed"]);
        assert!(!hub.live.claims("ann", "s1"));
    }

    #[test]
    fn an_owner_has_a_bounded_number_of_agents() {
        let hub = FeedHub::default();
        let now = Instant::now();
        for i in 0..MAX_AGENTS_PER_FEED {
            assert!(hub.live.apply(&hub, "ann", &format!("s{i}"), &[], now));
        }
        assert!(!hub.live.apply(&hub, "ann", "one-more", &[], now));
        assert!(
            hub.live.apply(&hub, "ann", "s0", &[], now),
            "a known session is never refused"
        );
        assert!(hub.live.apply(&hub, "bob", "s0", &[], now));
    }
}
