//! The Mumble panel (right dock) and the shared audio settings panel (wave 5): toggle, mic and
//! deafen, channel tree and row menu, self-register, volumes, activity log, notifications,
//! settings and the hotkey recorder, device pickers, docking, and the `voiceChannel` report.
//!
//! Views are pure: [`MumblePanel::show`] and [`AudioSettingsPanel::show`] draw from a view struct
//! and a small piece of panel state and return [`Intent`]s; only pa-app executes them (a call on
//! `pa_mumble::MumbleHandle`, a preference write, an OS notification, a room message).
//!
//! What `MumbleVoice.ts` kept besides the connection lives in [`VoiceModel`]: the activity log, the
//! coalesced join/leave alerts and the `voiceChannel` reporter, fed with the service's events.
//!
//! Strings: what the CODE wrote goes through the house widgets; names, channels, the server's
//! error text and the log's names go through `pa_kit::user_text`. Device labels in the pickers are
//! drawn by egui's own combo box (system-written, not user-written; recorded in the crate notes).

pub mod activity;
pub mod alerts;
mod audio_panel;
mod channel_menu;
mod hotkey;
mod model;
mod mumble_panel;
mod settings_form;
mod widgets;

pub use activity::{ActivityEntry, ActivityKind, ActivityLog, format_full, format_hhmm};
pub use alerts::{AlertQueue, Notification};
pub use audio_panel::{AudioSettings, AudioSettingsPanel, AudioView, key as audio_key};
pub use hotkey::{HotkeyRecorder, RecorderMods, RecorderOutcome, accelerator_from_key, key_name};
pub use model::{ChannelReporter, Now, VoiceModel};
pub use mumble_panel::{
    DockPrefs, MumblePanel, MumblePanelState, MumbleView, Suggestion, Tab, available,
    boost_readout, status_line,
};
pub use settings_form::{SettingsDraft, SettingsError};

use pa_kit::KitIntent;

/// What the voice UI asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects (copy, open a link, repaint later).
    Kit(KitIntent),
    /// Enable or disable Mumble (`pa-mb-enabled`).
    Enable(bool),
    /// Set the mic (the service un-deafens when it turns on while deafened).
    Mic(bool),
    /// Set deafen (the service restores the remembered mic state).
    Deaf(bool),
    /// Join a channel.
    Join(u32),
    /// Place or remove an ear.
    Listen(u32, bool),
    /// Self-register (`UserState{user_id: 0}`).
    Register,
    /// A user's local volume, 0..2, by display name.
    UserVolume(String, f32),
    /// A user's local mute, by display name.
    UserMute(String, bool),
    /// Master volume 0..2.
    Master(f32),
    /// Mic boost 0..20.
    MicGain(f32),
    /// Voice-activity threshold 0..1.
    Threshold(f32),
    /// The neural noise filter.
    NoiseFilter(bool),
    /// Join/leave alerts.
    JoinAlerts(bool),
    /// The Mumble panel's device pickers: the chosen id (`""` = system default) of the side that
    /// changed. The app switches the live capture or the sink and stores `pa-zv-mic` /
    /// `pa-zv-speaker`.
    Devices {
        /// New input, if the input changed.
        input: Option<String>,
        /// New output, if the output changed.
        output: Option<String>,
    },
    /// Save the settings: a patch for `MumbleHandle::save_settings` (host, port, username, channel,
    /// certPath, autoConnect, the hotkeys, and `password`/`passphrase` only when typed). Always
    /// reconnects (MUMBLE-57).
    Save(serde_json::Value),
    /// Open the identity (PKCS#12) file picker; the app answers with
    /// [`MumblePanelState::set_identity_path`].
    PickIdentity,
    /// A message box (save refused, no keychain).
    Alert {
        /// Title.
        title: String,
        /// Text.
        message: String,
    },
    /// Whether the panel wants the live input level (`MumbleHandle::watch_level`).
    WatchLevel(bool),
    /// The audio settings panel changed a value: the whole record, to persist (`pa-zv-*`) and apply
    /// to a running call (CONFERENCE-72).
    Audio(AudioSettings),
    /// The audio panel's `Test` button: start or stop a mic test on the stored device.
    AudioTest(bool),
    /// Report the channel to the world: room message `voiceChannel {name}` (`""` = none).
    ReportChannel(String),
}
