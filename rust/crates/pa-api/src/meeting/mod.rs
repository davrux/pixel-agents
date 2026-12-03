//! Meeting rooms and LiveKit — a port of `server/src/meetingRoomStore.ts`, `meetingRoomApi.ts`
//! and `voice/livekit.ts`.
//!
//! Two kinds of call share the minting: an ad-hoc room behind `/meet/<slug>` (anyone with the
//! link, a guest identity per connection), and an in-world meeting area whose membership the
//! WORLD decides by proximity. For the second, the world records membership in [`Meetings`] and
//! asks [`Meetings::member_token`], which refuses a non-member: a voice token is minted only for
//! a member, and its identity is the caller's own avatar (`p<pawn id>`), never a payload value.
//! LiveKit's key and secret never reach a client; tokens are short-lived (1 h) and room-scoped.

pub mod api;
pub mod store;

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use serde_json::json;

const TOKEN_TTL_SECS: i64 = 60 * 60;

#[derive(Clone)]
pub struct LiveKitConfig {
    pub url: String,
    pub api_key: String,
    pub api_secret: String,
    /// `PIXEL_VOICE_PREFIX`, else the per-deployment `voiceNs` setting.
    pub prefix: Option<String>,
}

impl std::fmt::Debug for LiveKitConfig {
    /// Never prints the secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveKitConfig")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

impl LiveKitConfig {
    /// `voiceConfigured`: all three of `LIVEKIT_URL`, `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET`.
    pub fn from_env() -> Option<LiveKitConfig> {
        let env = |k: &str| {
            std::env::var(k)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        Some(LiveKitConfig {
            url: env("LIVEKIT_URL")?,
            api_key: env("LIVEKIT_API_KEY")?,
            api_secret: env("LIVEKIT_API_SECRET")?,
            prefix: env("PIXEL_VOICE_PREFIX"),
        })
    }
}

/// `voiceRoomName`: namespaced and sanitised.
pub fn voice_room_name(ns: &str, suffix: &str) -> String {
    format!("{ns}-{suffix}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// `mintVoiceToken`: an HS256 LiveKit access token — `sub` = identity, `iss` = API key, a
/// room-join grant for exactly one room, one hour.
pub fn mint_token(cfg: &LiveKitConfig, identity: &str, name: &str, room: &str, now_secs: i64) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let claims = json!({
        "name": name,
        "video": {
            "roomJoin": true, "room": room,
            "canPublish": true, "canSubscribe": true, "canUpdateOwnMetadata": true,
        },
        "sub": identity,
        "jti": identity,
        "iss": cfg.api_key,
        "nbf": 0,
        "exp": now_secs + TOKEN_TTL_SECS,
    });
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let signing = format!("{header}.{payload}");
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(cfg.api_secret.as_bytes()).expect("any key length");
    mac.update(signing.as_bytes());
    format!("{signing}.{}", URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

pub(crate) fn now_secs() -> i64 {
    crate::db::now_ms() / 1000
}

/// In-world call membership, decided by the world (who stands in which meeting area). Keyed by
/// call id; an account leaves every call on disconnect ([`Meetings::leave_all`]) and a call with
/// nobody left is removed, so the map is bounded by live members.
#[derive(Default)]
pub struct Meetings(Mutex<HashMap<String, HashSet<String>>>);

impl Meetings {
    pub fn join(&self, call: &str, user_id: &str) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(call.to_owned())
            .or_default()
            .insert(user_id.to_owned());
    }

    pub fn leave(&self, call: &str, user_id: &str) {
        let mut m = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(s) = m.get_mut(call) {
            s.remove(user_id);
            if s.is_empty() {
                m.remove(call);
            }
        }
    }

    pub fn leave_all(&self, user_id: &str) {
        let mut m = self.0.lock().unwrap_or_else(|p| p.into_inner());
        m.retain(|_, s| {
            s.remove(user_id);
            !s.is_empty()
        });
    }

    pub fn is_member(&self, call: &str, user_id: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(call)
            .is_some_and(|s| s.contains(user_id))
    }

    /// A token for an in-world call — `None` for a non-member or without LiveKit. `identity` is
    /// the caller's own avatar as the world names it (`p<pawn id>`), `room` the namespaced name.
    pub fn member_token(
        &self,
        cfg: Option<&LiveKitConfig>,
        call: &str,
        user_id: &str,
        identity: &str,
        name: &str,
        room: &str,
    ) -> Option<String> {
        if !self.is_member(call, user_id) {
            return None;
        }
        Some(mint_token(cfg?, identity, name, room, now_secs()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_shape_and_membership() {
        let cfg = LiveKitConfig {
            url: "wss://lk".into(),
            api_key: "key".into(),
            api_secret: "secret".into(),
            prefix: None,
        };
        let t = mint_token(&cfg, "p1", "Ann", "ns-room", 1000);
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["sub"], "p1");
        assert_eq!(claims["video"]["room"], "ns-room");
        assert_eq!(claims["exp"], 4600);
        assert!(!t.contains("secret"));
        let m = Meetings::default();
        assert!(
            m.member_token(Some(&cfg), "c", "ann", "p1", "Ann", "r").is_none(),
            "non-member refused"
        );
        m.join("c", "ann");
        assert!(m.member_token(Some(&cfg), "c", "ann", "p1", "Ann", "r").is_some());
        m.leave_all("ann");
        assert!(!m.is_member("c", "ann"));
        assert_eq!(voice_room_name("v1", "z-meet:3,4"), "v1-z-meet-3-4");
    }
}
