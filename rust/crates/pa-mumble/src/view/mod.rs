//! The voice view model, engine-agnostic: what a Mumble panel needs besides the connection.
//!
//! Ported from the non-egui half of `native/crates/pa-voice-ui`: [`activity`] is
//! `pa-voice-ui/src/activity.rs`, [`alerts`] is `pa-voice-ui/src/alerts.rs`, and [`VoiceModel`] is
//! `pa-voice-ui/src/model.rs`. The egui panels (`mumble_panel`, `audio_panel`, `channel_menu`,
//! `settings_form`, `hotkey`, `widgets`) were not ported: the Bevy client draws its own UI.
//!
//! Feed every [`crate::MumbleEvent`] into [`VoiceModel::on_event`] (it returns the `voiceChannel`
//! report to send to the world), every panel action into [`VoiceModel::on_intent`], and poll
//! [`VoiceModel::poll_alerts`] for join/leave notifications. Pure and clock-free: every method takes
//! `now_ms`.

pub mod activity;
pub mod alerts;
mod model;

pub use activity::{ActivityEntry, ActivityKind, ActivityLog, format_full, format_hhmm};
pub use alerts::{AlertQueue, Notification};
pub use model::{ChannelReporter, VoiceModel};

/// The panel actions the view model keeps book of, and what it asks the app to do.
///
/// A subset of `pa-voice-ui`'s `Intent`: the variants the model reads or emits. The connection
/// commands themselves go to [`crate::MumbleHandle`] (or [`crate::MumbleCommand`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// The mic was switched (logged at the press while connected).
    Mic(bool),
    /// Deafen was switched (logged at the press while connected).
    Deaf(bool),
    /// A user's local volume, 0..2, by display name.
    UserVolume(String, f32),
    /// A user's local mute, by display name.
    UserMute(String, bool),
    /// Report the channel to the world: room message `voiceChannel {name}` (`""` = none).
    ReportChannel(String),
}
