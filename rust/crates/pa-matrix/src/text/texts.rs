//! Fixed texts of the timeline and the composer (matrix.md §3.10, MATRIX-51/56/65/70/75/76).
//! Wording that speaks of a browser says session or window (DEV-MXS-02).
//!
//! Ported from `native/crates/pa-matrix-timeline/src/texts.rs`.

/// The delete confirmation (MATRIX-64): danger style, button `Delete`.
pub const DELETE_CONFIRM: &str = "Delete this message for everyone?";
/// An empty edit.
pub const EDIT_EMPTY: &str = "An edited message cannot be empty \u{2014} delete it instead.";
/// The composer's context bar in edit mode.
pub const EDITING_TITLE: &str = "\u{270e} Editing your message";
/// The second line of the edit bar.
pub const EDITING_HINT: &str = "Enter saves \u{b7} Esc cancels";
/// A reply to a message that is not loaded.
pub const REPLY_NOT_LOADED_TOAST: &str = "That message isn't loaded \u{2014} load earlier messages to reach it.";
/// The quote of a reply whose target is not loaded.
pub const QUOTE_MISSING_WHO: &str = "Quoted message";
/// Its second line.
pub const QUOTE_MISSING_WHAT: &str = "not loaded \u{2014} scroll up to find it";
/// Its tooltip.
pub const QUOTE_MISSING_TIP: &str = "That message isn't loaded yet";
/// `Load earlier messages`.
pub const LOAD_EARLIER: &str = "Load earlier messages";
/// A picture that downloaded and does not decode.
pub const PICTURE_UNDISPLAYABLE: &str = "this client can't display that picture format";
/// Sending is not available (crypto is unavailable): DEV-MXS-02 wording.
pub const SENDING_UNAVAILABLE: &str = "Sending isn't available in this session.";
/// Another upload is running.
pub const STILL_SENDING: &str = "Still sending the last file\u{2026}";
/// The 50 MB cap.
pub const FILE_TOO_BIG: &str = "That file is too big (limit 50 MB).";
/// The upload failed without a message.
pub const SEND_FILE_FAILED: &str = "Couldn't send that file.";
/// The code block copy button's failure tooltip.
pub const COPY_FAILED_TIP: &str = "Couldn't copy";
