//! Television pictures — a port of `server/src/tvTickets.ts`, `tvScreenStore.ts` and
//! `tvScreenApi.ts`, with the grid rules of `shared/office/tvScreen.ts`.
//!
//! The upload names no television: the WORLD issues a ticket when a player arrives at one
//! ([`TvTickets::issue`]), and `POST /tv/screen` honours it only for the account it was issued to.
//! Screens are keyed by anchor TILE (`col,row`), synced as a capability URL
//! (`/tv/<zone>/<col,row>/<hash>`) whose GET answers only the CURRENT hash.

pub mod api;
pub mod store;

use std::collections::HashMap;
use std::sync::Mutex;

use crate::db::now_ms;
use crate::text::random_b64url;

pub const TV_MAX_FRAME_W: u32 = 128;
pub const TV_MAX_FRAME_H: u32 = 96;
pub const TV_MAX_FRAMES: u32 = 48;
pub const TV_SHEET_MAX_W: u32 = 2048;
pub const TV_DEFAULT_DELAY_MS: i64 = 100;
pub const TV_MAX_DELAY_MS: i64 = 10_000;
pub const TV_UPLOAD_HEADER: &str = "x-pixel-tv";
pub const TV_TICKET_TTL_MS: i64 = 10 * 60_000;
const MAX_TICKETS: usize = 10_000;

/// `tvFrameDelay`.
pub fn tv_frame_delay(v: &serde_json::Value) -> i64 {
    let n = match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.trim().parse::<f64>().ok(),
        serde_json::Value::Bool(b) => Some(*b as i64 as f64),
        serde_json::Value::Null => Some(0.0),
        _ => None,
    }
    .map(f64::round);
    match n {
        Some(n) if n.is_finite() && n > 10.0 => (n as i64).min(TV_MAX_DELAY_MS),
        _ => TV_DEFAULT_DELAY_MS,
    }
}

/// `tvGrid`: (width, height) of the packed sheet.
pub fn tv_grid(w: u32, h: u32, frames: u32) -> (u32, u32) {
    let cols = frames.min(TV_SHEET_MAX_W / w.max(1)).max(1);
    let rows = frames.div_ceil(cols).max(1);
    (cols * w, rows * h)
}

/// `TV_SCREEN_KEY_RE`: `^\d{1,4},\d{1,4}$`.
pub fn is_screen_key(s: &str) -> bool {
    let ok = |p: &str| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    s.split_once(',').is_some_and(|(a, b)| ok(a) && ok(b))
}

/// `tvScreenSrc`: the URL a room syncs for a stored picture.
pub fn tv_screen_src(zone: &str, screen: &str, hash: &str) -> String {
    let enc = |s: &str| percent_encoding::utf8_percent_encode(s, crate::art::bundle::URI_COMPONENT).to_string();
    format!("/tv/{}/{}/{hash}", enc(zone), enc(screen))
}

#[derive(Clone, Debug, PartialEq)]
pub struct TvTicket {
    pub user_id: String,
    pub zone_id: String,
    /// The television's anchor tile.
    pub screen: String,
    pub expires: i64,
}

/// Tickets in memory: TTL, cap, spent on success.
#[derive(Default)]
pub struct TvTickets(Mutex<HashMap<String, TvTicket>>);

impl TvTickets {
    /// Issued by the world on ARRIVAL at a television, sent to that one client.
    pub fn issue(&self, user_id: &str, zone_id: &str, screen: &str) -> String {
        let now = now_ms();
        let mut m = self.0.lock().unwrap_or_else(|p| p.into_inner());
        m.retain(|_, t| t.expires > now);
        if m.len() >= MAX_TICKETS
            && let Some(k) = m.iter().min_by_key(|(_, t)| t.expires).map(|(k, _)| k.clone())
        {
            m.remove(&k);
        }
        let id = random_b64url(24);
        m.insert(
            id.clone(),
            TvTicket {
                user_id: user_id.into(),
                zone_id: zone_id.into(),
                screen: screen.into(),
                expires: now + TV_TICKET_TTL_MS,
            },
        );
        id
    }

    /// The ticket, only for the account it was issued to.
    pub fn ticket_for(&self, raw: &str, user_id: &str) -> Option<TvTicket> {
        let id: String = raw.chars().take(64).collect();
        let mut m = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let t = m.get(&id)?.clone();
        if t.expires <= now_ms() {
            m.remove(&id);
            return None;
        }
        (t.user_id == user_id).then_some(t)
    }

    pub fn consume(&self, raw: &str) {
        let id: String = raw.chars().take(64).collect();
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
    }

    pub fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
