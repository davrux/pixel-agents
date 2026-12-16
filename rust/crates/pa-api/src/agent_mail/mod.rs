//! Messages from one person's Claude Code agent to another's, through the mod in the session
//! (`mods/pixel-agents`).
//!
//! A message from somebody else ends up in a session that can run commands on its owner's machine,
//! so three rules hold this together:
//!
//! - **Nobody may write to you until you allow them**, one person at a time, one direction at a
//!   time. Allowing needs the SESSION of a signed-in person (`/account/agents/*`). No token an
//!   agent can hold reaches those routes, or an agent could let people in by itself.
//! - **Nothing runs by itself.** A message is HELD ([`store`]) until a person accepts or dismisses
//!   it; this server has no path that delivers one to a model. That includes messages between your
//!   own agents.
//! - **What you read is what Claude reads.** [`visible`] removes every character that does not
//!   show (bidi controls, zero-width, tag characters), so an accepted message cannot carry text its
//!   reader never saw.
//!
//! The sender is always the account the token belongs to, never a field of the request. The
//! messaging token is separate from the agent token on purpose: that one only lets an agent show
//! up in the world, travels on command lines, and has been handed around accordingly.

pub mod store;
mod stream;

pub use stream::Streams;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use sha2::Digest;

use crate::ApiState;
use crate::gate::{Viewer, bearer, blocking, error, no_store, unauthorized};
use crate::user_store::UserRecord;
use store::{AllowError, SendError};

type St = State<Arc<ApiState>>;

/// Marks a messaging token, so a person (and [`caller`]) can tell the two tokens apart.
pub const TOKEN_PREFIX: &str = "pxm_";
/// Characters of one message — short enough that its reader really can read all of it.
pub const MAX_TEXT: usize = 4000;
const MAX_BODY: usize = 32 * 1024;
const MAX_SESSION: usize = 128;
const SENDS_PER_WINDOW: usize = 20;
const SEND_WINDOW: Duration = Duration::from_secs(60);

/// The shared half: open inbox streams and the send limiter.
#[derive(Default)]
pub struct AgentMail {
    pub streams: Streams,
    /// Recent sends per account; an account whose window is empty is dropped on the next send.
    sends: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl AgentMail {
    fn may_send(&self, user: &str, now: Instant) -> bool {
        let mut m = self.sends.lock().unwrap_or_else(|p| p.into_inner());
        m.retain(|_, q| {
            while q.front().is_some_and(|t| now.duration_since(*t) >= SEND_WINDOW) {
                q.pop_front();
            }
            !q.is_empty()
        });
        let q = m.entry(user.to_owned()).or_default();
        if q.len() >= SENDS_PER_WINDOW {
            return false;
        }
        q.push_back(now);
        true
    }
}

/// Who a mod's request is from.
pub struct Caller {
    pub user: UserRecord,
    /// It presented the messaging token, not merely the agent token.
    pub may_message: bool,
    token: String,
}

fn token_hash(token: &str) -> String {
    crate::text::hex(&sha2::Sha256::digest(token.as_bytes()))
}

fn resolve(state: &ApiState, token: &str) -> Option<(UserRecord, bool)> {
    let may_message = token.starts_with(TOKEN_PREFIX);
    let user = if may_message {
        // Its own statement: the lock must be gone before `users.get` takes it again.
        let owner = store::link_owner(&state.db.lock(), &token_hash(token));
        state.users.get(&owner?)
    } else {
        state.users.get_by_agent_token(token)
    };
    user.filter(|u| !u.disabled).map(|u| (u, may_message))
}

/// The account behind the bearer of a mod's request — a messaging or an agent token.
pub async fn caller(state: &Arc<ApiState>, headers: &HeaderMap) -> Option<Caller> {
    let token = bearer(headers).filter(|t| t.len() <= 256)?;
    let st = state.clone();
    let t = token.clone();
    let (user, may_message) = blocking(move || resolve(&st, &t)).await.ok().flatten()?;
    Some(Caller {
        user,
        may_message,
        token,
    })
}

/// [`caller`], for the routes that need the messaging token.
async fn messenger(state: &Arc<ApiState>, headers: &HeaderMap) -> Result<Caller, Response> {
    match caller(state, headers).await {
        Some(c) if c.may_message => Ok(c),
        Some(_) => Err(error(
            StatusCode::FORBIDDEN,
            "This is the agent token. Messages need the messaging token from Settings → Agent messages.",
        )),
        None => Err(unauthorized()),
    }
}

/// `text` without the characters a reader cannot see. Newlines and tabs stay.
///
/// An approval is only worth something if the person saw what they approved: tag characters spell
/// ASCII that no font draws, bidi controls reorder a line, zero-width ones hide a word's seams.
pub fn visible(text: &str) -> String {
    text.chars()
        .filter(|&c| match c {
            '\n' | '\t' => true,
            c if c.is_control() => false,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{3164}'
            | '\u{feff}' | '\u{ffa0}' => false,
            '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' => {
                false
            }
            '\u{fe00}'..='\u{fe0f}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' => false,
            '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}' => false,
            _ => true,
        })
        .collect()
}

/// What other people see instead of a session id: stable for the session, no use for anything else.
pub fn agent_handle(user: &str, session: &str) -> String {
    crate::text::hex(&sha2::Sha256::digest(format!("{user}\n{session}").as_bytes()))[..8].to_owned()
}

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        // The mod, with the messaging token.
        .route("/agents/inbox", get(stream::inbox))
        .route("/agents/peers", get(peers))
        .route("/agents/messages", post(send))
        .route("/agents/messages/settle", post(settle))
        // The person, with their session.
        .route("/account/agents", get(overview))
        .route("/account/agents/allow", post(allow))
        .route("/account/agents/revoke", post(revoke))
        .route("/account/agents/link", post(link))
        .route("/account/agents/unlink", post(unlink))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

fn parse<T: serde::de::DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|_| error(StatusCode::BAD_REQUEST, "bad request"))
}

// ── the mod ─────────────────────────────────────────────────────────

/// Whom this account's agents can write to: people who allowed it, and its own other sessions.
async fn peers(State(state): St, headers: HeaderMap) -> Response {
    let c = match messenger(&state, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let st = state.clone();
    blocking(move || {
        let mut ids = vec![c.user.user_id.clone()];
        ids.extend(store::allowed_by(&st.db.lock(), &c.user.user_id));
        let people: Vec<_> = ids
            .iter()
            .filter_map(|id| st.users.get(id).filter(|u| !u.disabled))
            .map(|u| {
                json!({
                    "user": u.user_id,
                    "name": one_line(&u.username),
                    "own": u.user_id == c.user.user_id,
                    "agents": st.agent_mail.streams.agents_of(&u.user_id),
                })
            })
            .collect();
        Json(json!({ "people": people })).into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

fn one_line(s: &str) -> String {
    visible(s).split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Deserialize)]
struct SendBody {
    /// The sending session.
    s: String,
    to: String,
    /// One agent of the recipient ([`agent_handle`]), to answer the one that wrote.
    #[serde(default)]
    agent: Option<String>,
    text: String,
}

async fn send(State(state): St, headers: HeaderMap, body: Bytes) -> Response {
    let c = match messenger(&state, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let b: SendBody = match parse(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let text = visible(&b.text).trim().to_owned();
    if b.s.is_empty() || b.s.len() > MAX_SESSION || b.to.len() > 64 || text.is_empty() {
        return error(StatusCode::BAD_REQUEST, "bad request");
    }
    let chars = text.chars().count();
    if chars > MAX_TEXT {
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("The message has {chars} characters; at most {MAX_TEXT} are allowed."),
        );
    }
    let agent = b.agent.filter(|a| !a.is_empty());
    if agent
        .as_deref()
        .is_some_and(|a| a.len() != 8 || !a.bytes().all(|x| x.is_ascii_hexdigit()))
    {
        return error(StatusCode::BAD_REQUEST, "unknown agent");
    }
    if !state.agent_mail.may_send(&c.user.user_id, Instant::now()) {
        return error(StatusCode::TOO_MANY_REQUESTS, "Too many messages. Wait a minute.");
    }
    let st = state.clone();
    blocking(move || {
        let from = c.user.user_id;
        let to = crate::auth::normalize_login_id(&b.to);
        let sent = store::send(
            &mut st.db.lock(),
            &store::NewMessage {
                from: &from,
                from_agent: &agent_handle(&from, &b.s),
                to: &to,
                to_agent: agent.as_deref(),
                text: &text,
            },
            crate::db::now_ms(),
        );
        match sent {
            Ok(id) => {
                st.agent_mail.streams.changed(&to);
                // Consent has a direction, so a sender may be asking somebody who cannot answer.
                let can_answer = to == from || store::contacts(&st.db.lock(), &from).contains(&to);
                Json(json!({ "id": id, "to": to, "canAnswer": can_answer })).into_response()
            }
            // One answer for "no such person", "switched off" and "has not allowed you": the
            // difference is none of the sender's business.
            Err(SendError::NotAllowed) => error(
                StatusCode::FORBIDDEN,
                format!("{to} does not accept messages from {from}. They can allow it in Settings → Agent messages."),
            ),
            Err(SendError::Full) => error(
                StatusCode::TOO_MANY_REQUESTS,
                format!("{to} has not answered your earlier messages yet. Wait until they do."),
            ),
            Err(SendError::Db) => error(StatusCode::INTERNAL_SERVER_ERROR, "could not store the message"),
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

#[derive(Deserialize)]
struct SettleBody {
    id: String,
}

/// The person accepted or dismissed a message. Whoever is first settles it, for every session; what
/// they decided stays in their session, the server only stops holding it.
async fn settle(State(state): St, headers: HeaderMap, body: Bytes) -> Response {
    let c = match messenger(&state, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let b: SettleBody = match parse(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    blocking(move || {
        if store::settle(&st.db.lock(), &c.user.user_id, &b.id) {
            st.agent_mail.streams.changed(&c.user.user_id);
            StatusCode::NO_CONTENT.into_response()
        } else {
            error(StatusCode::GONE, "already settled")
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

// ── the person ──────────────────────────────────────────────────────

async fn overview(State(state): St, Viewer(u): Viewer) -> Response {
    let st = state.clone();
    blocking(move || {
        let (ids, linked) = {
            let db = st.db.lock();
            (store::contacts(&db, &u.user_id), store::linked_at(&db, &u.user_id))
        };
        let contacts: Vec<_> = ids
            .iter()
            .filter_map(|id| st.users.get(id))
            .map(|c| json!({ "user": c.user_id, "name": one_line(&c.username) }))
            .collect();
        no_store(Json(json!({ "contacts": contacts, "linkedAt": linked })).into_response())
    })
    .await
    .unwrap_or_else(|r| r)
}

#[derive(Deserialize)]
struct ContactBody {
    user: String,
}

async fn allow(State(state): St, Viewer(u): Viewer, body: Bytes) -> Response {
    let b: ContactBody = match parse(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    blocking(move || {
        let other = crate::auth::normalize_login_id(&b.user);
        if other == u.user_id {
            return error(
                StatusCode::BAD_REQUEST,
                "Your own agents can always write to each other.",
            );
        }
        if !st.users.exists(&other) {
            return error(StatusCode::NOT_FOUND, "There is no account with that user ID.");
        }
        match store::allow(&st.db.lock(), &u.user_id, &other, crate::db::now_ms()) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(AllowError::Full) => error(StatusCode::CONFLICT, "Your list is full. Remove somebody first."),
            Err(AllowError::Db) => error(StatusCode::INTERNAL_SERVER_ERROR, "could not save"),
        }
    })
    .await
    .unwrap_or_else(|r| r)
}

/// Takes back an allowance, and with it every message of theirs that is still waiting.
async fn revoke(State(state): St, Viewer(u): Viewer, body: Bytes) -> Response {
    let b: ContactBody = match parse(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    blocking(move || {
        let other = crate::auth::normalize_login_id(&b.user);
        if !store::revoke(&mut st.db.lock(), &u.user_id, &other) {
            return error(StatusCode::INTERNAL_SERVER_ERROR, "could not save");
        }
        st.agent_mail.streams.changed(&u.user_id);
        StatusCode::NO_CONTENT.into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

/// A new messaging token, shown this once. The previous one stops working.
async fn link(State(state): St, Viewer(u): Viewer) -> Response {
    let st = state.clone();
    blocking(move || {
        let token = format!("{TOKEN_PREFIX}{}", crate::text::random_b64url(32));
        if !store::set_link(&st.db.lock(), &u.user_id, &token_hash(&token), crate::db::now_ms()) {
            return error(StatusCode::INTERNAL_SERVER_ERROR, "could not save");
        }
        st.agent_mail.streams.changed(&u.user_id);
        no_store(Json(json!({ "token": token })).into_response())
    })
    .await
    .unwrap_or_else(|r| r)
}

async fn unlink(State(state): St, Viewer(u): Viewer) -> Response {
    let st = state.clone();
    blocking(move || {
        store::drop_link(&st.db.lock(), &u.user_id);
        st.agent_mail.streams.changed(&u.user_id);
        StatusCode::NO_CONTENT.into_response()
    })
    .await
    .unwrap_or_else(|r| r)
}

#[cfg(test)]
mod tests;
