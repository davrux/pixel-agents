//! `GET /agents/inbox?s=<session>` — the messages waiting for this account, as server-sent events.
//!
//! Each `inbox` event is the whole list, not a change to it: the table is the truth, so a mod that
//! reconnects needs no cursor and can never show a message somebody already settled. The mod's HTTP
//! client ends a response at ten minutes or 4 MiB; this ends it a little earlier, on an event's edge.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::broadcast;

use super::{MAX_SESSION, agent_handle, messenger, resolve, store};
use crate::ApiState;
use crate::gate::{blocking, error};

const MAX_STREAMS_PER_USER: usize = 128;
const PING_EVERY: Duration = Duration::from_secs(25);
const MAX_AGE: Duration = Duration::from_secs(9 * 60);
const MAX_BYTES: usize = 3 << 20;

/// Open inbox streams by account and agent handle, and the wake-up they all listen to.
pub struct Streams {
    open: Mutex<HashMap<String, HashMap<String, usize>>>,
    wake: broadcast::Sender<String>,
}

impl Default for Streams {
    fn default() -> Self {
        Streams {
            open: Mutex::default(),
            wake: broadcast::channel(256).0,
        }
    }
}

impl Streams {
    /// `user`'s list changed: their streams read it again.
    pub fn changed(&self, user: &str) {
        let _ = self.wake.send(user.to_owned());
    }

    /// The handles of `user`'s sessions that are listening.
    pub fn agents_of(&self, user: &str) -> Vec<String> {
        let open = self.open.lock().unwrap_or_else(|p| p.into_inner());
        let mut v: Vec<String> = open.get(user).map(|m| m.keys().cloned().collect()).unwrap_or_default();
        v.sort();
        v
    }

    fn enter(&self, user: &str, agent: &str) -> bool {
        let mut open = self.open.lock().unwrap_or_else(|p| p.into_inner());
        let mine = open.entry(user.to_owned()).or_default();
        if mine.values().sum::<usize>() >= MAX_STREAMS_PER_USER {
            return false;
        }
        *mine.entry(agent.to_owned()).or_default() += 1;
        true
    }

    fn leave(&self, user: &str, agent: &str) {
        {
            let mut open = self.open.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(mine) = open.get_mut(user) {
                if let Some(n) = mine.get_mut(agent) {
                    *n -= 1;
                    if *n == 0 {
                        mine.remove(agent);
                    }
                }
                if mine.is_empty() {
                    open.remove(user);
                }
            }
        }
        // A message meant for the agent that left is shown to the others now.
        self.changed(user);
    }
}

/// One open response; dropping it (the client went away) takes the agent off the list.
struct Conn {
    state: Arc<ApiState>,
    user: String,
    agent: String,
    token: String,
    wake: broadcast::Receiver<String>,
    ping: tokio::time::Interval,
    since: Instant,
    sent: usize,
    last: Option<String>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.state.agent_mail.streams.leave(&self.user, &self.agent);
    }
}

impl Conn {
    /// The list as this session should see it, or `None` when its token no longer counts.
    async fn list(&self) -> Option<String> {
        let (st, user, agent, token) = (
            self.state.clone(),
            self.user.clone(),
            self.agent.clone(),
            self.token.clone(),
        );
        blocking(move || {
            resolve(&st, &token).filter(|(u, may)| *may && u.user_id == user)?;
            let held = store::held(&st.db.lock(), &user, crate::db::now_ms());
            let here = st.agent_mail.streams.agents_of(&user);
            let mine: Vec<_> = held
                .into_iter()
                .filter(|m| match &m.to_agent {
                    Some(a) => *a == agent || !here.contains(a),
                    None => true,
                })
                // An agent is not asked about its own message.
                .filter(|m| !(m.own && m.from_agent == agent))
                .collect();
            Some(json!({ "agent": agent, "messages": mine }).to_string())
        })
        .await
        .ok()
        .flatten()
    }

    async fn next(mut self) -> Option<(Result<String, Infallible>, Conn)> {
        loop {
            if self.since.elapsed() >= MAX_AGE || self.sent >= MAX_BYTES {
                return None;
            }
            let mut ping = false;
            if self.last.is_some() {
                tokio::select! {
                    r = self.wake.recv() => match r {
                        Ok(u) if u != self.user => continue,
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return None,
                    },
                    _ = self.ping.tick() => ping = true,
                }
            }
            let list = self.list().await?;
            let out = if self.last.as_ref() != Some(&list) {
                let ev = format!("event: inbox\ndata: {list}\n\n");
                self.last = Some(list);
                ev
            } else if ping {
                ": ping\n\n".to_owned()
            } else {
                continue;
            };
            self.sent += out.len();
            return Some((Ok(out), self));
        }
    }
}

#[derive(Deserialize)]
pub(super) struct InboxQuery {
    s: String,
}

pub(super) async fn inbox(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(q): Query<InboxQuery>,
) -> Response {
    let c = match messenger(&state, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if q.s.is_empty() || q.s.len() > MAX_SESSION {
        return error(StatusCode::BAD_REQUEST, "bad session");
    }
    let user = c.user.user_id;
    let agent = agent_handle(&user, &q.s);
    let streams = &state.agent_mail.streams;
    // Subscribed before the first read, so nothing falls between the two.
    let wake = streams.wake.subscribe();
    if !streams.enter(&user, &agent) {
        return error(StatusCode::TOO_MANY_REQUESTS, "too many open inboxes");
    }
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.reset();
    let conn = Conn {
        state: state.clone(),
        user,
        agent,
        token: c.token,
        wake,
        ping,
        since: Instant::now(),
        sent: 0,
        last: None,
    };
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(futures_util::stream::unfold(conn, Conn::next)),
    )
        .into_response()
}
