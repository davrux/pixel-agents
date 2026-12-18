//! What the panel asks the host for. Views are pure: only pa-app executes intents (WORKSPACE.md).
//! Every request that ends in a homeserver call has an answer method on [`crate::MatrixPanel`].

use pa_kit::KitIntent;
use pa_matrix_session::storage::DevicePrefs;

use crate::nav::NavSnapshot;

/// What the panel asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects (clipboard, repaint timers).
    Kit(KitIntent),
    /// The session views' intents (login, unlock, sign out, ...).
    Session(pa_matrix_session::Intent),
    /// The timeline's and composer's intents for the open room.
    Timeline(pa_matrix_timeline::Intent),
    /// The window's `✕`, or Escape on the room list: close the panel.
    Close,
    /// The unread badge changed (MATRIX-04): `total unread + invitations`.
    UnreadChanged(u32),
    /// The view on top changed: persist it (`pa-mx-view`) for the next frame or run.
    PersistNav(NavSnapshot),
    /// A room (or thread) came on screen: `RoomVm::open` / `open_thread` and feed the rows.
    OpenRoom {
        /// The room.
        room_id: String,
        /// The thread root, for a thread view.
        thread: Option<String>,
    },
    /// The room on screen was left: close its model (withdraw typing, save nothing else).
    CloseRoom,
    /// Members snapshot (`Ops::members`) -> [`crate::MatrixPanel::members_loaded`].
    LoadMembers {
        /// The room.
        room_id: String,
    },
    /// `Invite` -> `Ops::invite` -> [`crate::MatrixPanel::member_invited`].
    InviteMember {
        /// The room.
        room_id: String,
        /// A validated MXID.
        user_id: String,
    },
    /// `Leave room`: the host asks `Leave <name>?` ([`crate::leave_confirm`]), then `Ops::leave`
    /// and [`crate::MatrixPanel::left_room`].
    ConfirmLeave {
        /// The room.
        room_id: String,
        /// Its name at render time, else the id.
        name: String,
    },
    /// `Accept` -> `Ops::accept_invite` -> [`crate::MatrixPanel::invite_answered`].
    Accept {
        /// The invited room.
        room_id: String,
        /// The inviter's id (the key in `m.direct`).
        inviter_id: String,
        /// The invitation was flagged `is_direct`.
        is_direct: bool,
    },
    /// `Decline` -> `Ops::leave` -> [`crate::MatrixPanel::invite_answered`].
    Decline {
        /// The invited room.
        room_id: String,
    },
    /// The directory search, after the 300 ms debounce -> `Ops::search_users` ->
    /// [`crate::MatrixPanel::directory_results`].
    SearchUsers {
        /// The trimmed term.
        term: String,
        /// Echoed back so a stale answer is discarded.
        seq: u64,
    },
    /// `Chat` / `Start a chat with` / `💬 Message` -> `Ops::start_chat` ->
    /// [`crate::MatrixPanel::chat_started`].
    StartChat {
        /// The person.
        user_id: String,
    },
    /// `Create` -> `Ops::create_group` -> [`crate::MatrixPanel::group_created`].
    CreateGroup {
        /// Trimmed, non-empty.
        name: String,
        /// `Public` rather than `Private`.
        public: bool,
        /// The alias localpart, public rooms only.
        alias: Option<String>,
    },
    /// `Join` -> `Ops::join` -> [`crate::MatrixPanel::join_done`].
    JoinRoom {
        /// The raw input.
        input: String,
    },
    /// `✓ Read all` -> `Ops::mark_all_read` -> [`crate::MatrixPanel::mark_all_read_done`].
    MarkAllRead,
    /// The info view opened -> `Ops::room_meta` -> [`crate::MatrixPanel::set_room_meta`].
    LoadMeta {
        /// The room.
        room_id: String,
    },
    /// The threads list opened (once per room per run is the model's business).
    LoadThreads {
        /// The room.
        room_id: String,
    },
    /// `Load older messages` of the media overview (`RoomVm::paginate_back`).
    LoadOlderMedia,
    /// The header's picture button: an original-size download of the room's (or the partner's)
    /// avatar, then `TimelineState::open_lightbox`; failures come back as
    /// [`crate::MatrixPanel::toast`].
    ViewRoomPicture {
        /// The avatar's `mxc://` address.
        mxc: String,
    },
    /// A preference changed (device-scoped, survives sign-out).
    SetPrefs(DevicePrefs),
}
