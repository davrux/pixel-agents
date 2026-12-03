//! What the panels know about the viewer beyond [`pa_client_core::net::Viewer`]: the per-account
//! viewer settings (`settingsLoaded`, UI-40/UI-88) and the account bits Settings shows.
//!
//! [`ViewerSettings`] lives in `pa_client_core::settings` (one copy for the whole client, so the
//! camera can honour `camera_follow`); it is re-exported here.

use bevy::prelude::*;

pub use pa_client_core::settings::{DEFAULT_WARP_STYLE, ViewerSettings, WARP_STYLES, is_warp_style, truthy};

/// The account side of Settings, from `viewerIdentity` / `agentToken`.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub agent_token: String,
    /// The agents' pinned skin (`characterSkin`), None = random.
    pub agent_skin: Option<String>,
    /// The owned avatar's skin id (`playerSkin`, `pa:<user>`).
    pub avatar_id: Option<String>,
    /// Bumped on every identity / settings change, so a name-label pass knows to rebuild.
    pub generation: u32,
}
