//! Call control and call UI (wave 5): monitor join/leave, the walk-in area roster, one call at a
//! time, Mumble suspend, token request rules, the meeting kiosk dialogs (share link from the
//! server origin, DEV-08), the full call window (layouts, tiles, people, chat, reactions, toasts,
//! controls, devices, filter picker), the mini popup and the M key.
//!
//! The guest meeting page is browser-only; the native client never shows it (DEV-20).
//!
//! Layers:
//! * [`CallController`] consumes server messages, scene intents and call events and returns
//!   [`Intent`]s; no clocks, no drawing (`controller.rs`).
//! * [`CallWindow::show`], [`MiniPopup::show`] and [`MeetingDialogs::show`] are pure views that
//!   return intents; [`CallController::process`] takes the ones that change controller state.
//! * pa-app executes what is left (`Send` to the room, `Connect` to pa-conference, ...).
//!
//! Deviations (native/docs/OPEN.md): DEV-CALL-1 (date format), DEV-CALL-2 (an unrequested
//! disconnect says so), DEV-CALL-3 (expand and minimise keep chat, people and toasts),
//! DEV-CALL-4 (the participant subtitle follows the list).

mod controller;
mod grid;
mod meeting;
mod mini;
mod previews;
mod skin;
mod state;
mod tiles;
mod window;

use pa_conference::BgFilter;
use pa_kit::KitIntent;
use pa_wire::ClientMsg;

pub use controller::{CallController, PendingMonitor, UNCONFIGURED};
pub use grid::{
    GRID_GAP, GRID_PAD, MIN_TILE_W, grid_cell, grid_columns, grid_layout, grid_tile_width,
};
pub use meeting::{
    COPIED_FLASH_SEC, MIN_PASSWORD_LEN, MeetingDialogs, Room, TTL_CHOICES, encode_uri_component,
    local_date, share_link, ttl_for,
};
pub use mini::{MiniPopup, MiniView, POPUP_INSET, POPUP_WIDTH, STAGE_MAX_HEIGHT};
pub use state::{
    BADGE_MS, Badge, CHAT_LOG_CAP, CallKey, CallState, ChatLine, Fx, HERO_MS, Hero,
    NOT_CONFIGURED_TEXT, PARTICLE_CAP, PARTICLES_PER_REACTION, Particle, Phase, Status,
    TOAST_REMOVED_MS, TOAST_VISIBLE_MS, Toast, conference_label, reaction_emoji, reaction_label,
};
pub use tiles::{TexLookup, contain_rect, cover_uv, tile_label};
pub use window::{
    CallView, CallWindow, DBLCLICK_GUARD_S, Layout, Panel, Popover, THEATRE_IDLE_S, hhmm_local,
};

/// What call control asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects (clipboard, links, repaints).
    Kit(KitIntent),
    /// Room message (`meetingRoomToken`, `meetingRoomLeave`, kiosk messages, `actionApproach`).
    Send(ClientMsg),
    /// Connect LiveKit with a token reply.
    Connect(pa_conference::TokenReply),
    /// Leave the call (disconnect LiveKit).
    Disconnect,
    /// Suspend (true) / resume (false) Mumble around the call.
    SuspendMumble(bool),
    /// Microphone on/off.
    Mic(bool),
    /// Camera on/off.
    Camera(bool),
    /// Screen share on/off.
    Screen(bool),
    /// Chat (at most 500 UTF-16 units).
    Chat(String),
    /// Reaction id.
    React(String),
    /// Ask a participant to mute (`Mute for all`).
    RequestMute(String),
    /// Per-participant volume (the engine persists it by display name, CONFERENCE-71).
    Volume {
        /// LiveKit identity.
        identity: String,
        /// 0..1.
        volume: f32,
    },
    /// "Mute for me".
    MuteLocal {
        /// LiveKit identity.
        identity: String,
        /// Muted.
        muted: bool,
    },
    /// Switch the running call's camera (never writes the shared settings, CONFERENCE-75).
    SwitchCamera(String),
    /// Switch the running call's microphone.
    SwitchMic(String),
    /// Switch the running call's speaker.
    SwitchSpeaker(String),
    /// Background filter.
    Filter(BgFilter),
    /// Open the file chooser for a custom background.
    PickBackground,
    /// Play the reaction jingle of this reaction id.
    Jingle(String),
    /// The window wants OS fullscreen on (theatre, Full) or off.
    Fullscreen(bool),
    /// The popup was dragged: persist `pa-meet-pos`.
    SavePopupPos(f32, f32),
    // ---- handled by [`CallController::process`], never returned from it ----
    /// The viewer confirmed `Join the conference`.
    JoinConfirmed {
        /// Monitor anchor.
        at: pa_wire::Tile,
        /// Label.
        label: String,
    },
    /// Leave / hang up (the window's Leave, the popup's 📵).
    LeaveCall,
    /// Expand the area call into the full window.
    Expand,
    /// Minimise the full window back to the popup.
    Minimise,
    /// Minimise (true) or restore the popup to/from its header.
    MinimisePopup(bool),
}

/// Call-related inputs from the scene, decoupled from pa-scene (not a dependency of this crate).
pub mod scene_input {
    use pa_wire::Tile;

    /// A call-relevant scene happening.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum SceneCallIntent {
        /// A single left click on a `meetingRoom` monitor (CONFERENCE-14): joins (after a confirm)
        /// or, when joined, leaves. `label` is `action.meetingRoomName ?? placement.name`.
        ClickMonitor {
            /// Furniture anchor.
            at: Tile,
            /// Label from the layout (may be empty).
            label: String,
        },
        /// `pendingConference` is cleared (CONFERENCE-14: another action, a seat, a double click on
        /// floor, a right-click warp, a kart; NOT an appliance click or a single floor click).
        ClearPending,
        /// Despawn / zone change / reconnect: forget everything local.
        Reset,
        /// The M key passed the scene's gate (CONFERENCE-74: no repeat, no modifier, avatar known,
        /// arcade closed, not typing).
        MicKey,
        /// Expand an area call into the full window.
        Expand,
        /// Minimise it back to the popup.
        Minimise,
    }
}

/// Call chat input cap (CONFERENCE-66, UTF-16 units).
pub const CHAT_MAX_UTF16: usize = 500;

/// Applies the chat input cap.
pub fn cap_chat(s: &str) -> &str {
    pa_shared::js::truncate_utf16(s, CHAT_MAX_UTF16)
}

/// Rich participant names are user strings (through pa-text).
pub fn participant_label(p: &pa_conference::Participant) -> pa_text::RichText {
    pa_text::RichText::plain(if p.name.is_empty() {
        p.identity.clone()
    } else {
        p.name.clone()
    })
}

/// Notifications for call events go through the platform notifier.
pub fn notify_call(platform: &pa_platform::Platform, title: &str, body: &str) {
    let _ = platform.notifier.notify(title, body, Some("call"));
}
