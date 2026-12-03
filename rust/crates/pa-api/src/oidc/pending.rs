//! Flows, desktop pairings and pending links, in memory with a TTL, a cap and a delete on use — a
//! port of `server/src/oidc/pending.ts`. Every insert sweeps what expired and trims oldest-first,
//! so a flood can cost at most `MAX_PENDING` entries per map.

use std::collections::HashMap;
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::Digest;

use crate::db::now_ms;
use crate::text::random_b64url;

pub const FLOW_TTL_MS: i64 = 10 * 60 * 1000;
pub const PAIRING_TTL_MS: i64 = 10 * 60 * 1000;
pub const PAIRING_POLL_INTERVAL_S: i64 = 2;
const MAX_PENDING: usize = 500;
const MAX_POLLS: u32 = 600;

#[derive(Clone, Debug)]
pub struct PendingFlow {
    pub state: String,
    pub verifier: String,
    pub nonce: String,
    pub created_at: i64,
    /// The pairing this flow belongs to (desktop sign-in or any link); `None` for a browser login.
    pub device_code: Option<String>,
    /// A link's target account, taken from the SESSION that started it and kept server-side.
    pub link_user_id: Option<String>,
}

#[derive(Clone, Debug)]
struct Pairing {
    created_at: i64,
    sid: Option<String>,
    linked: bool,
    error: Option<String>,
    polls: u32,
}

#[derive(Clone, Debug)]
pub struct PendingLink {
    pub token: String,
    pub user_id: String,
    pub subject: String,
    pub provider_name: String,
    pub device_code: Option<String>,
    pub created_at: i64,
}

pub enum Outcome {
    Sid(String),
    Linked,
    Error(String),
}

#[derive(Debug, PartialEq)]
pub enum Poll {
    Pending,
    Ready(String),
    Linked,
    Error(String),
}

#[derive(Default)]
pub struct Pending {
    inner: Mutex<Maps>,
}

#[derive(Default)]
struct Maps {
    flows: HashMap<String, PendingFlow>,
    pairings: HashMap<String, Pairing>,
    links: HashMap<String, PendingLink>,
}

/// S256 code challenge for a verifier (RFC 7636).
pub fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()))
}

fn trim<V>(map: &mut HashMap<String, V>, at: impl Fn(&V) -> i64) {
    if map.len() <= MAX_PENDING {
        return;
    }
    let mut keys: Vec<(i64, String)> = map.iter().map(|(k, v)| (at(v), k.clone())).collect();
    keys.sort();
    let excess = map.len() - MAX_PENDING;
    for (_, k) in keys.into_iter().take(excess) {
        map.remove(&k);
    }
}

impl Maps {
    fn sweep(&mut self) {
        let now = now_ms();
        self.flows.retain(|_, f| now - f.created_at <= FLOW_TTL_MS);
        self.pairings.retain(|_, p| now - p.created_at <= PAIRING_TTL_MS);
        self.links.retain(|_, l| now - l.created_at <= FLOW_TTL_MS);
        trim(&mut self.flows, |v| v.created_at);
        trim(&mut self.pairings, |v| v.created_at);
        trim(&mut self.links, |v| v.created_at);
    }
}

impl Pending {
    fn maps(&self) -> std::sync::MutexGuard<'_, Maps> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn create_flow(&self, device_code: Option<String>, link_user_id: Option<String>) -> PendingFlow {
        let mut m = self.maps();
        m.sweep();
        let f = PendingFlow {
            state: random_b64url(32),
            verifier: random_b64url(32),
            nonce: random_b64url(32),
            created_at: now_ms(),
            device_code,
            link_user_id,
        };
        m.flows.insert(f.state.clone(), f.clone());
        f
    }

    /// Consumed on read, so a code cannot be replayed.
    pub fn take_flow(&self, state: &str) -> Option<PendingFlow> {
        if state.is_empty() {
            return None;
        }
        let f = self.maps().flows.remove(state)?;
        (now_ms() - f.created_at <= FLOW_TTL_MS).then_some(f)
    }

    /// A desktop pairing. The device code is the app's only claim to the session.
    pub fn create_pairing(&self) -> String {
        let mut m = self.maps();
        m.sweep();
        let code = random_b64url(32);
        m.pairings.insert(
            code.clone(),
            Pairing {
                created_at: now_ms(),
                sid: None,
                linked: false,
                error: None,
                polls: 0,
            },
        );
        code
    }

    pub fn complete_pairing(&self, device_code: &str, outcome: Outcome) {
        if let Some(p) = self.maps().pairings.get_mut(device_code) {
            match outcome {
                Outcome::Sid(s) => p.sid = Some(s),
                Outcome::Linked => p.linked = true,
                Outcome::Error(e) => p.error = Some(e),
            }
        }
    }

    pub fn create_link(
        &self,
        user_id: String,
        subject: String,
        provider_name: String,
        device_code: Option<String>,
    ) -> PendingLink {
        let mut m = self.maps();
        m.sweep();
        let l = PendingLink {
            token: random_b64url(32),
            user_id,
            subject,
            provider_name,
            device_code,
            created_at: now_ms(),
        };
        m.links.insert(l.token.clone(), l.clone());
        l
    }

    /// One-shot.
    pub fn take_link(&self, token: &str) -> Option<PendingLink> {
        if token.is_empty() {
            return None;
        }
        let l = self.maps().links.remove(token)?;
        (now_ms() - l.created_at <= FLOW_TTL_MS).then_some(l)
    }

    /// The outcome is handed over once; a pairing polled past `MAX_POLLS` dies.
    pub fn poll(&self, device_code: &str) -> Poll {
        const EXPIRED: &str = "This sign-in request has expired — try again.";
        if device_code.is_empty() {
            return Poll::Error("Unknown or expired sign-in request.".into());
        }
        let mut m = self.maps();
        let Some(p) = m.pairings.get_mut(device_code) else {
            return Poll::Error(EXPIRED.into());
        };
        if now_ms() - p.created_at > PAIRING_TTL_MS {
            m.pairings.remove(device_code);
            return Poll::Error(EXPIRED.into());
        }
        let done = if let Some(e) = p.error.clone() {
            Some(Poll::Error(e))
        } else if let Some(s) = p.sid.clone() {
            Some(Poll::Ready(s))
        } else if p.linked {
            Some(Poll::Linked)
        } else {
            p.polls += 1;
            (p.polls > MAX_POLLS).then(|| Poll::Error(EXPIRED.into()))
        };
        match done {
            Some(r) => {
                m.pairings.remove(device_code);
                r
            }
            None => Poll::Pending,
        }
    }

    /// Entries in flight (for tests and the memory check).
    pub fn len(&self) -> (usize, usize, usize) {
        let m = self.maps();
        (m.flows.len(), m.pairings.len(), m.links.len())
    }
}
