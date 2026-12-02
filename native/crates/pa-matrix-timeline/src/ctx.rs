//! What the timeline reads from the host each frame: pictures, avatars, names, receipts.

use std::collections::HashMap;

use egui::TextureId;

use crate::fmt::LocalClock;

/// A reader of a message (a member whose read receipt sits on it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reader {
    /// Their user id.
    pub user_id: String,
    /// Their disambiguated name.
    pub display_name: String,
    /// Their picture.
    pub avatar_mxc: Option<String>,
}

/// The state of a picture download (MATRIX-75, §4.12).
#[derive(Debug, Clone, PartialEq)]
pub enum MediaState {
    /// Not requested.
    Idle,
    /// Downloading.
    Loading,
    /// Ready: a texture the host uploaded.
    Ready {
        /// The texture.
        texture: TextureId,
        /// Pixel size.
        size: [u32; 2],
    },
    /// Failed, with the display-ready reason (`this client can't display that picture format`
    /// for a downloaded picture that cannot be decoded).
    Failed(String),
}

/// The state of a file chip's download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    /// Offering itself.
    Idle,
    /// `Downloading…`.
    Loading,
    /// `<error> — click to retry`.
    Failed(String),
}

/// What the host knows that rows need.
pub trait TimelineHost {
    /// The state of the picture at media key `key` (`attach::media_key_of`).
    fn picture(&self, key: &str) -> MediaState;
    /// The state of a file download.
    fn file(&self, key: &str) -> FileState;
    /// A member's picture as a texture, when they have one and it is loaded.
    fn avatar(&self, user_id: &str, mxc: Option<&str>) -> Option<TextureId>;
    /// The picture mxc this room knows for a member.
    fn avatar_mxc(&self, user_id: &str) -> Option<String>;
    /// A sender's name for a group header.
    fn display_name(&self, user_id: &str, fallback: &str) -> String {
        if fallback.is_empty() {
            user_id.to_owned()
        } else {
            fallback.to_owned()
        }
    }
}

/// A host with nothing loaded (tests, and rooms before the media cache exists).
#[derive(Debug, Default)]
pub struct NoMedia;

impl TimelineHost for NoMedia {
    fn picture(&self, _: &str) -> MediaState {
        MediaState::Idle
    }
    fn file(&self, _: &str) -> FileState {
        FileState::Idle
    }
    fn avatar(&self, _: &str, _: Option<&str>) -> Option<TextureId> {
        None
    }
    fn avatar_mxc(&self, _: &str) -> Option<String> {
        None
    }
}

/// Everything one frame of the timeline needs besides the rows.
pub struct TimelineCtx<'a> {
    /// Our own user id.
    pub own_user: &'a str,
    /// The rows are one thread's.
    pub in_thread: bool,
    /// Now, ms since the epoch.
    pub now_ms: i64,
    /// The reader's calendar.
    pub clock: &'a dyn LocalClock,
    /// A page is loading.
    pub loading: bool,
    /// The start of the room or thread was reached.
    pub at_start: bool,
    /// The last pagination error, `""` when none.
    pub error: &'a str,
    /// A notice for the top slot (the crypto warning).
    pub warning: Option<&'a str>,
    /// Readers per event id (joined members, ours excluded, ordered by user id).
    pub receipts: &'a HashMap<String, Vec<Reader>>,
    /// The typing strip text under the timeline (`typing_line`).
    pub typing: Option<&'a str>,
    /// Crypto is not `unavailable`: reply, thread and edit are offered.
    pub composer_usable: bool,
    /// The window is visible: every time-driven redraw stops when it is not.
    pub window_visible: bool,
    /// Pictures, files, avatars.
    pub host: &'a dyn TimelineHost,
}
