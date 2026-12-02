//! What the views ask the host for. Views are pure functions returning intents; only the app
//! executes them (`RoomVm::send_text`, `reply`, `edit`, `react`, `redact`, `retry`, `paginate_back`,
//! `mark_read`, the media cache, the file dialogs, the clipboard).

use std::sync::Arc;

use pa_kit::KitIntent;
use pa_matrix_model::attach::{FileContent, ImageContent};
use pa_matrix_session::utd::UtdAction;

/// What the timeline and the composer ask for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects (clipboard, repaint timers).
    Kit(KitIntent),
    /// Open a link in the system browser (any allowed scheme: http, https, ftp, mailto, matrix,
    /// magnet, tel, xmpp).
    OpenLink(String),
    /// A matrix.to user link was clicked: show that person's card (MATRIX-60).
    OpenUser(String),
    /// Send a text message (`RoomVm::send_text`).
    Send {
        /// Plain body, always the literal text.
        body: String,
        /// `formatted_body` when the text has markup or a mention.
        formatted: Option<String>,
        /// Mentioned user ids, first-occurrence order.
        mentions: Vec<String>,
    },
    /// Send a reply (`RoomVm::reply`).
    Reply {
        /// The replied-to event.
        to: String,
        /// Plain body.
        body: String,
        /// `formatted_body`.
        formatted: Option<String>,
        /// Mentioned user ids.
        mentions: Vec<String>,
    },
    /// Save an edit (`RoomVm::edit`).
    Edit {
        /// The edited event.
        id: String,
        /// New plain body.
        body: String,
        /// New `formatted_body`.
        formatted: Option<String>,
        /// Mentioned user ids.
        mentions: Vec<String>,
    },
    /// Toggle a reaction (`RoomVm::react`).
    React {
        /// The reacted-to event.
        id: String,
        /// The annotation key.
        key: String,
    },
    /// Delete a message for everyone: the host asks `Delete this message for everyone?` (danger,
    /// `Delete`) and then calls `RoomVm::redact`; see [`crate::texts::DELETE_CONFIRM`].
    Redact(String),
    /// Resend a failed echo (`RoomVm::retry`).
    Retry(String),
    /// Load one more page of history (`RoomVm::paginate_back`).
    PaginateBack,
    /// The reader sits at the bottom and the window is visible: the newest event may be marked
    /// read (the model debounces, MATRIX-53).
    MarkRead,
    /// Open a thread rooted at this event (MATRIX-79/80).
    OpenThread(String),
    /// Start the thread for this event (`🧵 Reply in thread`).
    ReplyInThread(String),
    /// Start downloading a picture (once per key until it fails).
    LoadPicture {
        /// The validated content.
        content: Box<ImageContent>,
        /// A retry after a failure.
        force: bool,
    },
    /// A file chip was clicked: download, then save (or play, for a playable video).
    LoadFile {
        /// The validated content.
        content: Box<FileContent>,
        /// Open in a player instead of the save dialog.
        play: bool,
    },
    /// Lightbox `Save`: the save dialog with the picture's original name.
    SavePicture(Box<ImageContent>),
    /// `⧉ Copy image` / lightbox `Copy`: the picture on the clipboard as PNG.
    CopyPicture(Box<ImageContent>),
    /// The `Unlock` / `Verify` link of an undecryptable row.
    DecryptAction(UtdAction),
    /// The reader is (not) typing: advertise it (MATRIX-54), at most once per 6 s while typing.
    Typing(bool),
    /// A short message for the host's toast.
    Toast(String),
    /// `📎`: open the file chooser; the host answers with [`crate::Composer::offer_files`].
    ChooseFile,
    /// A file was picked, pasted or dropped: the host shows the `Send this file?` dialog built by
    /// [`crate::attach::confirm_dialog`] and answers with [`crate::Composer::attachment_confirmed`]
    /// or [`crate::Composer::attachment_cancelled`].
    ConfirmAttachment(Box<crate::attach::AttachPrompt>),
    /// The confirmed attachment to upload and send (to the room or thread that was open).
    SendAttachment {
        /// The raw file name (the upload sanitises it).
        name: String,
        /// The OS-declared type.
        mimetype: String,
        /// The bytes.
        bytes: Arc<Vec<u8>>,
    },
    /// `↩ Reply` was chosen: start the reply bar of the composer (`Composer::start_reply`).
    StartReply(crate::composer::ReplyTarget),
    /// `✎ Edit` was chosen: the box takes `body` (`Composer::start_edit`).
    StartEdit {
        /// The edited event.
        id: String,
        /// Its current plain body.
        body: String,
    },
    /// The quote of a reply was clicked; the timeline handles it itself (scrolls and flashes the
    /// target, or asks for the `isn't loaded` toast) and never returns it.
    JumpToReply(String),
}
