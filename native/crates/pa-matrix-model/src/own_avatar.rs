//! Our own profile picture for the panel's status strip (MATRIX-44, `store.ts` `myAvatarMxc`): the
//! picture just set this run, else the one the presence event of our own user carries (some
//! homeservers never send presence), else our member avatar in the first room that has one.

use std::sync::{Arc, Mutex};

use matrix_sdk::ruma::UserId;
use pa_matrix_session::MatrixClient;
use serde_json::Value;

/// Resolves the own avatar; holds the picture set during this run.
#[derive(Default)]
pub struct OwnAvatar {
    set_now: Mutex<Option<String>>,
}

impl OwnAvatar {
    /// A resolver with nothing set.
    pub fn new() -> Arc<OwnAvatar> {
        Arc::default()
    }

    /// The picture the user just set (`myAvatarOverride_`): shown at once, before the profile makes
    /// the round trip through `/sync`.
    pub fn set(&self, mxc: &str) {
        *self
            .set_now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            (!mxc.is_empty()).then(|| mxc.to_owned());
    }

    /// Forgets the picture set this run (sign-out).
    pub fn clear(&self) {
        *self
            .set_now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The `mxc://` address of our picture, `None` when no source has one.
    pub async fn resolve(&self, client: &MatrixClient) -> Option<String> {
        let set = self
            .set_now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(s) = set {
            return Some(s);
        }
        let sdk = client.sdk();
        let me = client.user_id();
        let me_id = <&UserId>::try_from(me.as_str()).ok()?;
        // The User object of the SDK is filled from presence.
        if let Ok(Some(raw)) = sdk.state_store().get_presence_event(me_id).await
            && let Ok(v) = serde_json::from_str::<Value>(raw.json().get())
            && let Some(url) = v
                .pointer("/content/avatar_url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            return Some(url.to_owned());
        }
        for room in sdk.rooms() {
            if let Ok(Some(m)) = room.get_member_no_sync(me_id).await
                && let Some(url) = m.avatar_url()
            {
                return Some(url.to_string());
            }
        }
        None
    }
}
