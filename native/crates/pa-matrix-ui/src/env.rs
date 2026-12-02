//! What the panel reads from the host on every frame.

use egui::TextureId;
use pa_matrix_timeline::TimelineHost;
use pa_matrix_timeline::fmt::LocalClock;

/// The timeline's host plus avatars by address (rooms, members, directory rows).
pub trait PanelHost: TimelineHost {
    /// The picture at `mxc` as a texture, when loaded. Asking is the request: the host starts the
    /// download the first time it is asked and answers `None` until it lands.
    fn mxc_picture(&self, mxc: &str) -> Option<TextureId>;
}

/// A host with nothing loaded (tests).
#[derive(Debug, Default)]
pub struct NoPanelHost;

impl TimelineHost for NoPanelHost {
    fn picture(&self, _: &str) -> pa_matrix_timeline::MediaState {
        pa_matrix_timeline::MediaState::Idle
    }
    fn file(&self, _: &str) -> pa_matrix_timeline::FileState {
        pa_matrix_timeline::FileState::Idle
    }
    fn avatar(&self, _: &str, _: Option<&str>) -> Option<TextureId> {
        None
    }
    fn avatar_mxc(&self, _: &str) -> Option<String> {
        None
    }
}

impl PanelHost for NoPanelHost {
    fn mxc_picture(&self, _: &str) -> Option<TextureId> {
        None
    }
}

/// One frame's environment.
pub struct PanelEnv<'a> {
    /// Now, ms since the epoch.
    pub now_ms: i64,
    /// The reader's calendar.
    pub clock: &'a dyn LocalClock,
    /// The window is visible: every time-driven redraw stops when it is not (MATRIX-99).
    pub window_visible: bool,
    /// A modal dialog of the host is open: Escape is its business.
    pub modal_open: bool,
    /// Pictures and avatars.
    pub host: &'a dyn PanelHost,
    /// `Some(compact)` when the panel is drawn inside the body of `pa_kit::dock_panel` (how the
    /// application hosts it); `None` when it fills the ui it is given. The original's Matrix window
    /// has no body padding (`#pa-matrix-panel .pa-body{padding:0}`: the pinned strips reach the
    /// window's edges), so the panel takes back what `dock_panel` pads.
    pub dock: Option<bool>,
}
