//! Desktop shell behaviour inside the one process (wave 4): identity, window policy, start-up
//! order, reveal, close-to-tray (forced off without a tray host), the quit sequence, the
//! navigation allow-list, `pixel-config.json`, the TOFU trust dialog, the tray model and badge,
//! liveness while hidden, the prefs file that replaces localStorage, and the TimeTracking
//! subsystem with its clock panel and the `workStatus` heartbeat.
//!
//! The shell never touches a window, the tray or the network on its own account: [`Shell`] is a
//! state machine over a model of the window and answers with [`Intent`]s that only pa-app runs.
//! The TimeTracking service is the one part with I/O of its own (the install's HTTP API, the
//! OS secret store, its state files).

mod config;
mod fsutil;
mod prefs;
mod shell;
pub mod timetracking;
mod trust;

pub use config::{CONFIG_FILE, Config};
pub use prefs::{PREFS_FILE, Prefs, keys as pref_keys};
pub use shell::{
    CLOSE_TO_TRAY_DEFAULT, CloseAction, HUD_CONTROLS, HudControl, Intent, Liveness,
    MACOS_USAGE_DESCRIPTIONS, NO_TRAY_HOST_LOG, Navigation, SHOWS_PERMISSION_PROMPTS, START_ORDER,
    Shell, StartStep, TIME_CLOCK_PANEL_TITLE, TrayState, WINDOW_BACKGROUND, WINDOW_HAS_MENU_BAR,
    WINDOW_SIZE, WINDOW_TITLE, WindowControl, WindowState, health_url, identity, probe_server,
};
pub use trust::{BUTTONS as TRUST_BUTTONS, Begin, TrustDialog, TrustPrompts};
