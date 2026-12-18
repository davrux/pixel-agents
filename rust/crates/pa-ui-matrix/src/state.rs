//! What the panel knows and remembers: the session as the service reported it, the room list, the
//! open timelines, the navigation stack, the composer, the encryption view's fields. Pure data plus
//! [`Chat::apply`], which folds one [`MatrixEvent`] in, so everything here is testable without a
//! window or a homeserver.
//!
//! Views never call the service: they push [`MatrixCommand`]s onto [`Chat::out`] and side effects
//! (a file dialog, the clipboard, a URL) onto [`Chat::fx`]; the plugin executes both after drawing.

use std::collections::{HashMap, HashSet};

use pa_matrix::model::{Diff, EventVm, ReaderVm, RoomRowVm, RowKind, ThreadInfoVm};
use pa_matrix::session::storage::DevicePrefs;
use pa_matrix::session::{
    BackupStatus, BootRefusal, ConnStatus, CryptoState, Devices, ImportOutcome, SessionSignal, SetUpOutcome,
    UnlockOutcome,
};
use pa_matrix::text::mentions::Candidate;
use pa_matrix::{MatrixCommand, MatrixEvent, Message, RoomKey};

/// Toasts stay this long (MATRIX-95).
pub const TOAST_SECS: f64 = 4.0;
/// The discovery debounce (MATRIX-99).
pub const DISCOVER_DEBOUNCE_SECS: f64 = 0.3;
/// Files larger than this are refused before the dialog (MATRIX-70).
pub const MAX_UPLOAD_BYTES: usize = 50 * 1024 * 1024;
/// A key file larger than this is refused (MATRIX-29).
pub const MAX_KEY_FILE_BYTES: usize = 32 * 1024 * 1024;

// ------------------------------------------------------------------------------------- texts

/// `Copied to clipboard.`
pub const COPIED: &str = "Copied to clipboard.";
/// `Picture copied to clipboard.`
pub const PICTURE_COPIED: &str = "Picture copied to clipboard.";
/// The video chip's note: no player in this client.
pub const VIDEO_SAVE_HINT: &str = "This client can\u{2019}t play videos \u{2014} save it and open it in a player.";
/// `That message isn't loaded any more.` (MATRIX-80).
pub const THREAD_ROOT_GONE: &str = "That message isn\u{2019}t loaded any more.";

/// `^@[^:\s]+:[^:\s]+$` (MATRIX-01, MATRIX-05).
pub fn is_mxid(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('@') else {
        return false;
    };
    let mut parts = rest.splitn(2, ':');
    let (Some(local), Some(server)) = (parts.next(), parts.next()) else {
        return false;
    };
    let ok = |p: &str| !p.is_empty() && !p.chars().any(|c| c == ':' || c.is_whitespace());
    ok(local) && ok(server)
}

/// The server name of an MXID (`@a:b.c` → `b.c`), for the error wording of the encryption view.
pub fn server_of(mxid: &str) -> &str {
    mxid.split_once(':').map(|(_, s)| s).unwrap_or("")
}

/// The badge on a count: hidden at 0, `99+` above 99 (MATRIX-04).
pub fn badge_text(n: u32) -> Option<String> {
    match n {
        0 => None,
        1..=99 => Some(n.to_string()),
        _ => Some("99+".to_owned()),
    }
}

/// `Thread` / `1 reply` / `<n> replies` on a root (MATRIX-79).
pub fn summary_count(n: u32) -> String {
    match n {
        0 => "Thread".to_owned(),
        1 => "1 reply".to_owned(),
        n => format!("{n} replies"),
    }
}

/// `1 reply` / `<n> replies` in the threads list, `0 replies` included (MATRIX-82).
pub fn list_count(n: u32) -> String {
    if n == 1 {
        "1 reply".to_owned()
    } else {
        format!("{n} replies")
    }
}

/// The second line of an invitation row (MATRIX-40).
pub fn invite_line(r: &RoomRowVm) -> String {
    let inviter = r.inviter_name.trim();
    if r.invite_is_direct || r.is_dm {
        if inviter.is_empty() || inviter == r.name {
            "Wants to chat with you".to_owned()
        } else {
            format!("{inviter} wants to chat with you")
        }
    } else if inviter.is_empty() {
        "You were invited".to_owned()
    } else {
        format!("Invited by {inviter}")
    }
}

/// `Direct message` / `1 member` / `<n> members[, <k> invited]` (MATRIX-86).
pub fn member_line(r: &RoomRowVm) -> String {
    if r.is_dm {
        return "Direct message".to_owned();
    }
    let mut s = if r.joined_count == 1 {
        "1 member".to_owned()
    } else {
        format!("{} members", r.joined_count)
    };
    if r.invited_count > 0 {
        s.push_str(&format!(", {} invited", r.invited_count));
    }
    s
}

/// The two tabs (MATRIX-37).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// Direct chats.
    #[default]
    People,
    /// Everything else.
    Groups,
}

/// The room list as drawn: pinned invitations, then the active tab's rooms, both filtered
/// (MATRIX-38..40). The rows come sorted from the service.
pub struct ListView<'a> {
    /// Invitations matching the filter.
    pub invites: Vec<&'a RoomRowVm>,
    /// The active tab's rooms matching the filter.
    pub rooms: Vec<&'a RoomRowVm>,
    /// People count (unfiltered, joined only).
    pub people: usize,
    /// Groups count.
    pub groups: usize,
}

/// Splits and filters the rows (case-insensitive substring of the name).
pub fn list_view<'a>(rows: &'a [RoomRowVm], tab: Tab, filter: &str) -> ListView<'a> {
    let f = filter.trim().to_lowercase();
    let matches = |r: &RoomRowVm| f.is_empty() || r.name.to_lowercase().contains(&f);
    let joined = || rows.iter().filter(|r| !r.is_invite);
    ListView {
        invites: rows.iter().filter(|r| r.is_invite && matches(r)).collect(),
        rooms: joined()
            .filter(|r| (r.is_dm == (tab == Tab::People)) && matches(r))
            .collect(),
        people: joined().filter(|r| r.is_dm).count(),
        groups: joined().filter(|r| !r.is_dm).count(),
    }
}

/// The rail's squares (MATRIX-47): joined rooms by newest first (ties keep list order), at most
/// 100, the open room always among them.
pub fn rail_rooms<'a>(rows: &'a [RoomRowVm], open: Option<&str>) -> Vec<&'a RoomRowVm> {
    let mut joined: Vec<&RoomRowVm> = rows.iter().filter(|r| !r.is_invite).collect();
    joined.sort_by_key(|r| std::cmp::Reverse(r.last_ts));
    joined.truncate(100);
    if let Some(id) = open
        && !joined.iter().any(|r| r.room_id == id)
        && let Some(r) = rows.iter().find(|r| r.room_id == id)
    {
        if joined.len() == 100 {
            joined.pop();
        }
        joined.push(r);
    }
    joined
}

// ------------------------------------------------------------------------------- navigation

/// A view of the panel (MATRIX-94).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The room list.
    Rooms,
    /// A room, or a thread of it.
    Room,
    /// Pictures and files of the loaded messages.
    Media,
    /// The threads list.
    Threads,
    /// About this chat.
    Info,
    /// The members of a room (MATRIX-84).
    Members,
    /// New chat (MATRIX-87).
    NewDm,
    /// New group (MATRIX-88).
    NewGroup,
    /// Join a room (MATRIX-89).
    Join,
    /// Encryption and keys.
    Encryption,
    /// Notification preferences.
    Notifications,
}

/// One frame of the stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Which view.
    pub view: View,
    /// The room, for room-scoped views.
    pub room: Option<String>,
    /// The thread root, for a room view inside a thread.
    pub thread: Option<String>,
}

impl Frame {
    fn new(view: View, room: Option<&str>, thread: Option<&str>) -> Frame {
        Frame {
            view,
            room: room.map(str::to_owned),
            thread: thread.map(str::to_owned),
        }
    }
}

/// The stack: `rooms` at the root, never popped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nav {
    frames: Vec<Frame>,
}

impl Default for Nav {
    fn default() -> Self {
        Nav {
            frames: vec![Frame::new(View::Rooms, None, None)],
        }
    }
}

impl Nav {
    /// The top frame.
    pub fn top(&self) -> &Frame {
        self.frames.last().expect("root frame")
    }

    /// Back to the list.
    pub fn go_root(&mut self) {
        self.frames.truncate(1);
    }

    /// One frame back (never past the root).
    pub fn back(&mut self) {
        if self.frames.len() > 1 {
            self.frames.pop();
        }
    }

    /// `[rooms, room]`: any thread is left.
    pub fn open_room(&mut self, room: &str) {
        self.go_root();
        self.frames.push(Frame::new(View::Room, Some(room), None));
    }

    /// A thread of the open room: a thread frame on top is replaced, else it goes on the room.
    pub fn open_thread(&mut self, room: &str, root: &str) {
        if self.top().view == View::Room && self.top().thread.is_some() {
            self.frames.pop();
        }
        if !(self.top().view == View::Room && self.top().room.as_deref() == Some(room)) {
            self.open_room(room);
        }
        self.frames.push(Frame::new(View::Room, Some(room), Some(root)));
    }

    /// A view about the open room (media, threads, info) on top of its room frame.
    pub fn push_room_view(&mut self, view: View, room: &str) {
        if self.top().view != View::Room || self.top().room.as_deref() != Some(room) {
            self.open_room(room);
        }
        self.frames.push(Frame::new(view, Some(room), None));
    }

    /// 🔐 and 🔔 toggle a view on the root: a second press returns to the list.
    pub fn toggle_root_view(&mut self, view: View) {
        let on = self.top().view == view;
        self.go_root();
        if !on {
            self.frames.push(Frame::new(view, None, None));
        }
    }

    /// Shows a root view (the secret request jumps here).
    pub fn show_root_view(&mut self, view: View) {
        self.go_root();
        self.frames.push(Frame::new(view, None, None));
    }

    /// The timeline the stack wants open: the topmost room frame's key.
    pub fn wanted_timeline(&self) -> Option<RoomKey> {
        let f = self.frames.iter().rev().find(|f| f.view == View::Room)?;
        let room = f.room.clone()?;
        Some(RoomKey {
            room_id: room,
            thread: f.thread.clone(),
        })
    }

    /// The room any room-scoped frame is about.
    pub fn room(&self) -> Option<&str> {
        self.frames.iter().rev().find_map(|f| f.room.as_deref())
    }
}

// ---------------------------------------------------------------------------- session state

/// Where the session is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Phase {
    /// No identity yet, or the service has not spoken.
    #[default]
    Starting,
    /// The login form.
    SignedOut,
    /// Logged in.
    Ready {
        /// Own MXID.
        user_id: String,
        /// This device.
        device_id: String,
    },
}

/// The login form (MATRIX-08..11).
#[derive(Debug, Clone, Default)]
pub struct LoginForm {
    /// Homeserver as typed.
    pub homeserver: String,
    /// User.
    pub user: String,
    /// Password.
    pub password: String,
    /// Password shown.
    pub show_password: bool,
    /// `Signing in to <origin>`.
    pub hint: Option<String>,
    /// The error line.
    pub error: Option<String>,
    /// A login runs.
    pub busy: bool,
    /// The homeserver text when it last changed, and when (for the debounce).
    pub typed_at: Option<f64>,
    /// The text discovery last ran for.
    pub discovered_for: String,
}

/// The encryption view's fields (MATRIX-24..31).
#[derive(Debug, Clone, Default)]
pub struct EncryptionForm {
    /// The unlock field.
    pub unlock: String,
    /// The line under it.
    pub unlock_error: Option<String>,
    /// An unlock is being checked.
    pub unlock_busy: bool,
    /// The label says `Recovery key` only.
    pub key_only: bool,
    /// Focus the unlock field on the next frame.
    pub focus_unlock: bool,
    /// Set up recovery runs.
    pub setup_busy: bool,
    /// Its error.
    pub setup_error: Option<String>,
    /// The server wants the account password (the UIA step).
    pub setup_needs_password: bool,
    /// The password typed for it.
    pub setup_password: String,
    /// The revealed recovery key.
    pub revealed_key: Option<String>,
    /// The backup chip.
    pub backup: Option<BackupStatus>,
    /// Connect runs.
    pub backup_busy: bool,
    /// Restore runs, with its percentage.
    pub restore: Option<Option<u32>>,
    /// The restore result line.
    pub restore_result: Option<String>,
    /// The device panel; `None` while loading.
    pub devices: Option<Devices>,
    /// Devices were asked for and not answered yet.
    pub devices_loading: bool,
    /// The persistent verification line (MATRIX-31).
    pub verification_line: bool,
    /// Export passphrase.
    pub export_pass: String,
    /// Export confirmation.
    pub export_confirm: String,
    /// Export error.
    pub export_error: Option<String>,
    /// Export runs.
    pub export_busy: bool,
    /// The picked key file: name and bytes.
    pub import_file: Option<(String, Vec<u8>)>,
    /// Import passphrase.
    pub import_pass: String,
    /// Import error.
    pub import_error: Option<String>,
    /// Import result line.
    pub import_result: Option<String>,
    /// Import runs.
    pub import_busy: bool,
    /// The view asked for its data since it was last opened.
    pub loaded: bool,
}

/// One open timeline.
#[derive(Debug, Clone, Default)]
pub struct Timeline {
    /// The rows, oldest first.
    pub rows: Vec<EventVm>,
    /// Back-pagination runs.
    pub loading: bool,
    /// The start was reached.
    pub hit_start: bool,
    /// The last pagination error.
    pub error: String,
    /// Who is typing.
    pub typing: Vec<String>,
    /// Readers per event id.
    pub readers: HashMap<String, Vec<ReaderVm>>,
    /// The picture of every member the room knows one for: user id → `mxc://`.
    pub avatars: HashMap<String, String>,
    /// Rows were prepended since the view last drew (keep the reader's place).
    pub prepended: bool,
    /// The service answered the open (a reset arrived).
    pub ready: bool,
}

impl Timeline {
    /// The row with this event id.
    pub fn find(&self, event_id: &str) -> Option<&EventVm> {
        self.rows.iter().find(|r| r.event_id.as_deref() == Some(event_id))
    }
}

/// An upload in flight (MATRIX-70).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    /// Where it goes.
    pub key: RoomKey,
    /// Raw file name.
    pub name: String,
    /// 0..=100.
    pub percent: u32,
}

/// A file waiting for the confirm dialog.
#[derive(Debug, Clone)]
pub struct PendingFile {
    /// Where it goes (the room open when it was picked).
    pub key: RoomKey,
    /// Raw name.
    pub name: String,
    /// Declared type.
    pub mime: String,
    /// The bytes.
    pub bytes: Vec<u8>,
    /// How many were picked (only the first is sent).
    pub picked: usize,
}

/// What the composer is doing besides writing a new message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerMode {
    /// A new message.
    Plain,
    /// Replying.
    Reply {
        /// The target.
        event_id: String,
        /// Its sender's name.
        name: String,
        /// Its body, whitespace collapsed.
        body: String,
    },
    /// Editing one of ours.
    Edit {
        /// The target.
        event_id: String,
        /// The draft put aside.
        stash: String,
    },
}

/// The composer of the open timeline.
#[derive(Debug, Clone)]
pub struct Composer {
    /// The text.
    pub text: String,
    /// Reply / edit.
    pub mode: ComposerMode,
    /// The highlighted mention entry (by user id).
    pub mention_pick: Option<String>,
    /// Focus it on the next frame.
    pub focus: bool,
    /// Put the caret at the end on the next frame.
    pub caret_to_end: bool,
}

impl Default for Composer {
    fn default() -> Self {
        Composer {
            text: String::new(),
            mode: ComposerMode::Plain,
            mention_pick: None,
            focus: false,
            caret_to_end: false,
        }
    }
}

/// A side effect a view asks for.
#[derive(Debug, Clone)]
pub enum Fx {
    /// Open a URL in the system browser.
    OpenUrl(String),
    /// Put text on the clipboard.
    CopyText(String),
    /// Put the picture under this media key on the clipboard.
    CopyImage(String),
    /// Pick a file for this purpose.
    Pick(PickFor),
    /// Offer bytes as a download.
    Save {
        /// Suggested name.
        name: String,
        /// The bytes.
        bytes: Vec<u8>,
    },
    /// Close the panel.
    ClosePanel,
    /// Ask the browser for notification permission.
    AskNotifyPermission,
}

/// Why a file is picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickFor {
    /// An attachment for this timeline.
    Attachment(RoomKey),
    /// A key file to import.
    KeyFile,
    /// A new profile picture (MATRIX-78).
    Avatar,
}

/// The popover open over the panel (one at a time).
#[derive(Debug, Clone, PartialEq)]
pub enum Popover {
    /// The `⋯` menu of a row.
    Menu {
        /// The row key.
        row: String,
        /// Anchor position (screen px).
        at: [f32; 2],
    },
    /// The emoji picker, for the composer or as a reaction to a row.
    Emoji {
        /// The row to react to; `None` inserts into the composer.
        react_to: Option<String>,
        /// Anchor position.
        at: [f32; 2],
    },
    /// A user card.
    User {
        /// The user.
        user_id: String,
        /// Anchor position.
        at: [f32; 2],
    },
}

/// A download the user asked for (a file chip, the lightbox's Save).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRequest {
    /// The media key it arrives under.
    pub key: String,
    /// The name to save as.
    pub name: String,
}

/// Everything the panel keeps.
#[derive(Default)]
pub struct Chat {
    /// The identity the service runs under.
    pub identity: String,
    /// Where the session is.
    pub phase: Phase,
    /// The strip.
    pub conn: Option<(ConnStatus, Option<String>)>,
    /// The boot phase label.
    pub boot_phase: Option<String>,
    /// The warning under the strip.
    pub warning: Option<String>,
    /// The boot refusal.
    pub refusal: Option<BootRefusal>,
    /// Sign-out left data behind (sticky).
    pub wipe_failed: bool,
    /// Crypto state.
    pub crypto: CryptoState,
    /// The device preferences.
    pub prefs: DevicePrefs,
    /// The login form.
    pub login: LoginForm,
    /// The encryption view.
    pub enc: EncryptionForm,
    /// The rooms.
    pub rooms: Vec<RoomRowVm>,
    /// Totals for the badge (unread + invites).
    pub unread_total: u32,
    /// The active tab.
    pub tab: Tab,
    /// The filter.
    pub filter: String,
    /// The stack.
    pub nav: Nav,
    /// Open timelines.
    pub timelines: HashMap<RoomKey, Timeline>,
    /// The key the service has open.
    pub open_key: Option<RoomKey>,
    /// Threads per room: list, loading, error.
    pub threads: HashMap<String, (Vec<ThreadInfoVm>, bool, String)>,
    /// Drafts per timeline (this run only, like the TypeScript's session storage).
    pub drafts: HashMap<RoomKey, String>,
    /// The composer.
    pub composer: Composer,
    /// Rooms seen unencrypted this run (for the one-shot notice).
    pub seen_plain: HashSet<String>,
    /// Rooms that became encrypted while we watched.
    pub newly_encrypted: HashSet<String>,
    /// The upload in flight.
    pub upload: Option<Upload>,
    /// The upload status line's error.
    pub upload_error: Option<(RoomKey, String)>,
    /// The confirm dialog's file.
    pub pending_file: Option<PendingFile>,
    /// The open popover.
    pub popover: Option<Popover>,
    /// The lightbox: media key and file name.
    pub lightbox: Option<(String, String)>,
    /// A row to delete, waiting for the confirmation.
    pub confirm_delete: Option<(RoomKey, String)>,
    /// The sign-out confirmation is up.
    pub confirm_sign_out: bool,
    /// The toast and when it goes.
    pub toast: Option<(String, f64)>,
    /// A row to scroll to and flash (key, flash start).
    pub jump: Option<(String, f64)>,
    /// Downloads waiting to be saved.
    pub saves: Vec<SaveRequest>,
    /// Pin the timeline to the bottom on the next frame.
    pub pin_bottom: bool,
    /// Probe only: open the timeline at this offset instead of its bottom (`probe::stage`).
    pub probe_offset: Option<f32>,
    /// Probe only: focus the room filter on the next frame (`probe::stage`).
    pub probe_focus_filter: bool,
    /// Recent speakers (for mention ranking), newest first.
    pub recent_speakers: Vec<String>,
    /// Room management: invitations, members, new chat / group, join, profile picture.
    pub manage: crate::manage::Manage,
    /// Commands for the service.
    pub out: Vec<MatrixCommand>,
    /// Side effects.
    pub fx: Vec<Fx>,
    /// The time of the frame (seconds), for toasts and debounces.
    pub now: f64,
}

impl Chat {
    /// Queues a command.
    pub fn send(&mut self, c: MatrixCommand) {
        self.out.push(c);
    }

    /// Shows a toast.
    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), self.now + TOAST_SECS));
    }

    /// Own MXID once ready.
    pub fn own_user(&self) -> &str {
        match &self.phase {
            Phase::Ready { user_id, .. } => user_id,
            _ => "",
        }
    }

    /// The row of a room.
    pub fn row(&self, room: &str) -> Option<&RoomRowVm> {
        self.rooms.iter().find(|r| r.room_id == room)
    }

    /// The composer may be used (crypto not `unavailable`).
    pub fn composer_usable(&self) -> bool {
        self.crypto != CryptoState::Unavailable
    }

    /// The open timeline.
    pub fn timeline(&self) -> Option<&Timeline> {
        self.open_key.as_ref().and_then(|k| self.timelines.get(k))
    }

    /// Mention candidates for the open room: everyone seen in the loaded timeline or its read
    /// receipts, except ourselves. The service has no member list yet; the people who wrote or read
    /// recently are who a mention is almost always for.
    pub fn mention_candidates(&self) -> Vec<Candidate> {
        let me = self.own_user();
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        let Some(tl) = self.timeline() else { return out };
        for r in tl.rows.iter().rev() {
            if r.sender != me && !r.sender.is_empty() && seen.insert(r.sender.clone()) {
                out.push(Candidate {
                    user_id: r.sender.clone(),
                    name: r.sender_name.clone(),
                    avatar_mxc: tl.avatars.get(&r.sender).cloned(),
                });
            }
        }
        for readers in tl.readers.values() {
            for rd in readers {
                if rd.user_id != me && seen.insert(rd.user_id.clone()) {
                    out.push(Candidate {
                        user_id: rd.user_id.clone(),
                        name: rd.display_name.clone(),
                        avatar_mxc: rd.avatar_mxc.clone(),
                    });
                }
            }
        }
        out
    }

    /// Opens a room (MATRIX-94 `openRoomView`).
    pub fn open_room(&mut self, room: &str) {
        self.nav.open_room(room);
        self.popover = None;
    }

    /// Opens a thread of a room.
    pub fn open_thread(&mut self, room: &str, root: &str) {
        self.nav.open_thread(room, root);
        self.popover = None;
    }

    /// Keeps the service's open timeline in step with the stack: closes the old one (withdrawing
    /// typing, keeping its draft) and opens the new one.
    pub fn sync_open(&mut self) {
        let want = if matches!(self.phase, Phase::Ready { .. }) {
            self.nav.wanted_timeline()
        } else {
            None
        };
        if want == self.open_key {
            return;
        }
        if let Some(old) = self.open_key.take() {
            self.out.push(MatrixCommand::Typing {
                key: old.clone(),
                typing: false,
            });
            self.out.push(MatrixCommand::Close(old.clone()));
            self.timelines.remove(&old);
            if !matches!(self.composer.mode, ComposerMode::Edit { .. }) {
                self.drafts.insert(old.clone(), std::mem::take(&mut self.composer.text));
            } else if let ComposerMode::Edit { stash, .. } = &self.composer.mode {
                self.drafts.insert(old.clone(), stash.clone());
            }
            self.composer = Composer::default();
            self.popover = None;
        }
        if let Some(k) = want {
            self.out.push(MatrixCommand::Open(k.clone()));
            self.timelines.insert(k.clone(), Timeline::default());
            self.composer = Composer {
                text: self.drafts.get(&k).cloned().unwrap_or_default(),
                focus: true,
                caret_to_end: true,
                ..Composer::default()
            };
            self.pin_bottom = true;
            self.open_key = Some(k);
        }
    }

    fn reset_account(&mut self) {
        self.rooms.clear();
        self.unread_total = 0;
        self.timelines.clear();
        self.open_key = None;
        self.threads.clear();
        self.drafts.clear();
        self.composer = Composer::default();
        self.nav = Nav::default();
        self.popover = None;
        self.lightbox = None;
        self.upload = None;
        self.pending_file = None;
        self.enc = EncryptionForm::default();
        self.seen_plain.clear();
        self.newly_encrypted.clear();
        self.manage = crate::manage::Manage::default();
    }

    /// Folds one event in.
    pub fn apply(&mut self, ev: MatrixEvent) {
        if self.apply_manage(&ev) {
            return;
        }
        match ev {
            MatrixEvent::Session(s) => self.signal(s),
            MatrixEvent::Discovered(d) => {
                self.login.hint = d.hint;
            }
            MatrixEvent::LoggedIn => {
                self.login.busy = false;
                self.login.password.clear();
                self.login.error = None;
            }
            MatrixEvent::Rooms(rows) => {
                for r in &rows {
                    if r.is_invite {
                        continue;
                    }
                    if !r.encrypted {
                        self.seen_plain.insert(r.room_id.clone());
                    } else if self.seen_plain.remove(&r.room_id) {
                        self.newly_encrypted.insert(r.room_id.clone());
                    }
                }
                let invites = rows.iter().filter(|r| r.is_invite).count() as u32;
                let unread: u32 = rows.iter().map(|r| r.unread).sum();
                self.unread_total = unread + invites;
                self.rooms = rows;
                // The info view repaints with what changed (a topic, the history visibility).
                if self.nav.top().view == View::Info
                    && let Some(room) = self.nav.top().room.clone()
                {
                    self.out.push(MatrixCommand::LoadRoomMeta(room));
                }
            }
            MatrixEvent::Unread { .. } => {}
            MatrixEvent::Timeline { key, diffs } => {
                let Some(tl) = self.timelines.get_mut(&key) else { return };
                for d in &diffs {
                    if matches!(d, Diff::PushFront(_)) || matches!(d, Diff::Insert(0, _)) && !tl.rows.is_empty() {
                        tl.prepended = true;
                    }
                    if matches!(d, Diff::Reset(_)) {
                        tl.ready = true;
                    }
                    if let Diff::Set(i, _) | Diff::Remove(i) = d
                        && *i >= tl.rows.len()
                    {
                        continue;
                    }
                    if let Diff::Insert(i, _) = d
                        && *i > tl.rows.len()
                    {
                        continue;
                    }
                    d.apply(&mut tl.rows);
                }
                let speakers: Vec<String> = tl.rows.iter().rev().take(50).map(|r| r.sender.clone()).collect();
                let mut seen = HashSet::new();
                self.recent_speakers = speakers.into_iter().filter(|s| seen.insert(s.clone())).collect();
                // A reply or edit whose target is gone: drop it.
                if let ComposerMode::Edit { event_id, .. } | ComposerMode::Reply { event_id, .. } = &self.composer.mode
                    && self.open_key.as_ref() == Some(&key)
                    && let Some(tl) = self.timelines.get(&key)
                    && tl.find(event_id).is_some_and(|r| r.redacted)
                {
                    self.cancel_mode();
                }
            }
            MatrixEvent::Pagination {
                key,
                loading,
                hit_start,
                error,
            } => {
                if let Some(tl) = self.timelines.get_mut(&key) {
                    tl.loading = loading;
                    tl.hit_start = hit_start;
                    tl.error = error;
                }
            }
            MatrixEvent::Typing { key, names } => {
                if let Some(tl) = self.timelines.get_mut(&key) {
                    tl.typing = names;
                }
            }
            MatrixEvent::Readers { key, readers } => {
                if let Some(tl) = self.timelines.get_mut(&key) {
                    tl.readers = readers;
                }
            }
            MatrixEvent::Avatars { key, avatars } => {
                if let Some(tl) = self.timelines.get_mut(&key) {
                    tl.avatars = avatars;
                }
            }
            MatrixEvent::Threads { room_id, threads } => {
                let e = self.threads.entry(room_id).or_default();
                e.0 = threads;
                e.1 = false;
            }
            MatrixEvent::UploadProgress { key, percent } => {
                if let Some(u) = &mut self.upload
                    && u.key == key
                {
                    u.percent = percent;
                    if percent >= 100 {
                        self.upload = None;
                    }
                }
            }
            MatrixEvent::Media { .. } => {}
            MatrixEvent::Unlocked(o) => {
                self.enc.unlock_busy = false;
                self.enc.unlock_error = o.text().map(str::to_owned);
                self.enc.focus_unlock = o != UnlockOutcome::Ok;
                if o == UnlockOutcome::Ok {
                    self.enc.loaded = false;
                }
            }
            MatrixEvent::RecoverySetUp(o) => {
                self.enc.setup_busy = false;
                self.enc.setup_password.clear();
                self.enc.setup_needs_password = false;
                match o {
                    SetUpOutcome::Created { key } => self.enc.revealed_key = Some(key),
                    SetUpOutcome::AlreadySetUp => {
                        self.toast(pa_matrix::session::texts::ALREADY_SET_UP);
                        self.enc.focus_unlock = true;
                    }
                }
            }
            MatrixEvent::Backup(b) => {
                self.enc.backup_busy = false;
                self.enc.backup = Some(b);
            }
            MatrixEvent::RestoreProgress(p) => self.enc.restore = Some(p),
            MatrixEvent::Restored { imported, total } => {
                self.enc.restore = None;
                self.enc.restore_result = Some(format!("Restored {imported} of {total} keys."));
            }
            MatrixEvent::Devices(d) => {
                self.enc.devices_loading = false;
                self.enc.devices = d;
            }
            MatrixEvent::KeysExported(bytes) => {
                self.enc.export_busy = false;
                let date = utc_date();
                let name = pa_matrix::session::format::build_export_filename(self.own_user(), &date);
                self.fx.push(Fx::Save { name, bytes });
                self.toast(pa_matrix::session::texts::EXPORTED);
            }
            MatrixEvent::KeysImported(o) => {
                self.enc.import_busy = false;
                self.enc.import_result = Some(match o {
                    ImportOutcome::NoKeys => pa_matrix::session::texts::NO_KEYS_IN_FILE.to_owned(),
                    ImportOutcome::Imported(r) => pa_matrix::session::format::describe_import_result(&r),
                });
            }
            MatrixEvent::Failed { command, message } => self.failed(command, message),
            MatrixEvent::Stopped => {}
            // Room management: folded in by `apply_manage` above.
            MatrixEvent::InviteAnswered { .. }
            | MatrixEvent::RoomReady { .. }
            | MatrixEvent::UserSearch { .. }
            | MatrixEvent::Members { .. }
            | MatrixEvent::Invited { .. }
            | MatrixEvent::Left { .. }
            | MatrixEvent::AllMarkedRead { .. }
            | MatrixEvent::RoomMeta { .. }
            | MatrixEvent::AvatarSet(_)
            | MatrixEvent::OwnAvatar(_) => {}
        }
    }

    fn failed(&mut self, command: &str, message: String) {
        match command {
            "Login" => {
                self.login.busy = false;
                self.login.error = Some(message);
            }
            "Discover" => {}
            "MarkAllRead" => {
                self.manage.read_all_busy = false;
                self.manage.read_all_error = Some(message);
            }
            "Unlock" => {
                self.enc.unlock_busy = false;
                self.enc.unlock_error = Some(message);
                self.enc.focus_unlock = true;
            }
            "SetUpRecovery" => {
                self.enc.setup_busy = false;
                // The prompt answered "no password" and the server wanted one: ask for it.
                if message.contains("Cancelled") && !self.enc.setup_needs_password {
                    self.enc.setup_needs_password = true;
                } else {
                    self.enc.setup_error = Some(message);
                }
            }
            "ConnectBackup" => {
                self.enc.backup_busy = false;
                self.toast(message);
            }
            "RestoreBackup" => {
                self.enc.restore = None;
                self.toast(message);
            }
            "ExportKeys" => {
                self.enc.export_busy = false;
                self.enc.export_error = Some(message);
            }
            "ImportKeys" => {
                self.enc.import_busy = false;
                self.enc.import_error = Some(message);
            }
            "LoadThreads" => {
                for (_, (_, loading, err)) in self.threads.iter_mut().filter(|(_, t)| t.1) {
                    *loading = false;
                    *err = message.clone();
                }
            }
            "Upload" => {
                if let Some(u) = self.upload.take() {
                    self.upload_error = Some((u.key, message));
                }
            }
            "Open" => {
                if self.nav.top().thread.is_some() {
                    self.toast(THREAD_ROOT_GONE);
                    self.nav.back();
                } else {
                    self.toast(message);
                }
            }
            // Media failures arrive as `Media` events; the rest are toasts (MATRIX-101).
            "FetchImage" | "FetchFile" | "FetchAvatar" | "Typing" | "MarkRead" | "Close" => {}
            _ => self.toast(message),
        }
    }

    fn signal(&mut self, s: SessionSignal) {
        match s {
            SessionSignal::SignedOut => {
                if matches!(self.phase, Phase::Ready { .. }) {
                    self.reset_account();
                }
                self.phase = Phase::SignedOut;
                self.conn = None;
            }
            SessionSignal::Phase(p) => self.boot_phase = p,
            SessionSignal::Refused(r) => {
                self.refusal = Some(r);
                self.phase = Phase::SignedOut;
            }
            SessionSignal::Ready { user_id, device_id } => {
                self.refusal = None;
                if self.login.user.is_empty() {
                    self.login.user = user_id.clone();
                }
                self.phase = Phase::Ready { user_id, device_id };
            }
            SessionSignal::Connection { status, detail, .. } => self.conn = Some((status, detail)),
            SessionSignal::Warning(w) => self.warning = w,
            SessionSignal::Crypto(c) => {
                self.crypto = c;
                if c == CryptoState::Ready {
                    self.enc.unlock_busy = false;
                }
            }
            SessionSignal::SecretRequest { has_passphrase } => {
                self.enc.key_only = !has_passphrase;
                self.enc.focus_unlock = true;
                self.nav.show_root_view(View::Encryption);
            }
            SessionSignal::Devices => {
                if self.nav.top().view == View::Encryption {
                    self.enc.devices_loading = true;
                    self.out.push(MatrixCommand::Devices);
                }
            }
            SessionSignal::VerificationRequest { .. } => {
                self.enc.verification_line = true;
                self.toast(pa_matrix::session::texts::VERIFICATION_REQUESTED);
            }
            SessionSignal::LoggedOut { expired, .. } => {
                self.reset_account();
                self.phase = Phase::SignedOut;
                self.conn = None;
                if expired {
                    self.login.error = Some(pa_matrix::session::texts::SESSION_EXPIRED.to_owned());
                }
            }
            SessionSignal::WipeFailed => self.wipe_failed = true,
            SessionSignal::Error(e) => self.toast(e),
        }
    }

    // --------------------------------------------------------------------------- composer

    /// Cancels a reply or an edit; an edit puts the stashed draft back.
    pub fn cancel_mode(&mut self) {
        if let ComposerMode::Edit { stash, .. } = std::mem::replace(&mut self.composer.mode, ComposerMode::Plain) {
            self.composer.text = stash;
            self.composer.caret_to_end = true;
        }
        self.composer.focus = true;
    }

    /// `↩ Reply` (MATRIX-61): an edit is cancelled first.
    pub fn start_reply(&mut self, row: &EventVm) {
        if matches!(self.composer.mode, ComposerMode::Edit { .. }) {
            self.cancel_mode();
        }
        let Some(id) = row.event_id.clone() else { return };
        let body = match &row.kind {
            RowKind::Message { body, .. } => body.split_whitespace().collect::<Vec<_>>().join(" "),
            RowKind::Encrypted { .. } => String::new(),
        };
        self.composer.mode = ComposerMode::Reply {
            event_id: id,
            name: row.sender_name.clone(),
            body,
        };
        self.composer.focus = true;
    }

    /// `✎ Edit` (MATRIX-62): a reply is dropped, an existing stash kept.
    pub fn start_edit(&mut self, row: &EventVm) {
        let Some(id) = row.event_id.clone() else { return };
        let RowKind::Message { body, .. } = &row.kind else {
            return;
        };
        let stash = match &self.composer.mode {
            ComposerMode::Edit { stash, .. } => stash.clone(),
            _ => std::mem::take(&mut self.composer.text),
        };
        self.composer.mode = ComposerMode::Edit { event_id: id, stash };
        self.composer.text = body.clone();
        self.composer.focus = true;
        self.composer.caret_to_end = true;
    }

    /// Enter in the composer (MATRIX-56): sends, replies or saves the edit.
    pub fn submit(&mut self) {
        let Some(key) = self.open_key.clone() else { return };
        let text = self.composer.text.trim().to_owned();
        let mode = std::mem::replace(&mut self.composer.mode, ComposerMode::Plain);
        if let ComposerMode::Edit { event_id, stash } = mode {
            if text.is_empty() {
                self.composer.mode = ComposerMode::Edit { event_id, stash };
                self.toast(pa_matrix::text::texts::EDIT_EMPTY);
                return;
            }
            self.composer.text = stash;
            self.composer.caret_to_end = true;
            let message = compose_message(&text, &self.mention_candidates());
            self.out.push(MatrixCommand::Edit {
                key: key.clone(),
                event_id,
                message,
            });
            self.out.push(MatrixCommand::Typing { key, typing: false });
            return;
        }
        if text.is_empty() {
            self.composer.mode = mode;
            return;
        }
        let message = compose_message(&text, &self.mention_candidates());
        match mode {
            ComposerMode::Reply { event_id, .. } => self.out.push(MatrixCommand::Reply {
                key: key.clone(),
                to: event_id,
                message,
            }),
            _ => self.out.push(MatrixCommand::Send {
                key: key.clone(),
                message,
            }),
        }
        self.out.push(MatrixCommand::Typing {
            key: key.clone(),
            typing: false,
        });
        self.composer.text.clear();
        self.drafts.remove(&key);
        self.pin_bottom = true;
    }

    /// The composer text changed: advertise typing (the service throttles it).
    pub fn typed(&mut self) {
        let Some(key) = self.open_key.clone() else { return };
        let typing = !self.composer.text.is_empty();
        self.out.push(MatrixCommand::Typing { key, typing });
    }

    /// A file arrived for the open timeline (📎, a drop): refusals first, then the dialog.
    pub fn offer_file(&mut self, key: RoomKey, files: Vec<(String, String, Vec<u8>)>) {
        let picked = files.len();
        let Some((name, mime, bytes)) = files.into_iter().next() else {
            return;
        };
        if !self.composer_usable() {
            self.upload_error = Some((key, pa_matrix::session::texts::SENDING_UNAVAILABLE.to_owned()));
            return;
        }
        if self.upload.is_some() {
            self.upload_error = Some((key, pa_matrix::text::texts::STILL_SENDING.to_owned()));
            return;
        }
        if bytes.len() > MAX_UPLOAD_BYTES {
            self.upload_error = Some((key, pa_matrix::text::texts::FILE_TOO_BIG.to_owned()));
            return;
        }
        let name = if name.is_empty() {
            "pasted-file".to_owned()
        } else {
            name
        };
        self.pending_file = Some(PendingFile {
            key,
            name,
            mime,
            bytes,
            picked,
        });
    }

    /// `Send` in the confirm dialog.
    pub fn confirm_file(&mut self) {
        let Some(f) = self.pending_file.take() else { return };
        self.upload_error = None;
        self.upload = Some(Upload {
            key: f.key.clone(),
            name: f.name.clone(),
            percent: 0,
        });
        self.pin_bottom = true;
        self.out.push(MatrixCommand::Upload {
            key: f.key,
            name: f.name,
            mime: if f.mime.is_empty() {
                guess_mime(&f.bytes)
            } else {
                f.mime
            },
            bytes: f.bytes,
        });
    }

    /// Toggles a reaction (MATRIX-63): nothing while ours is still pending.
    pub fn toggle_reaction(&mut self, row: &EventVm, reaction: &str) {
        let Some(key) = self.open_key.clone() else { return };
        let Some(event_id) = row.event_id.clone() else { return };
        if row.reactions.iter().any(|r| r.key == reaction && r.mine && r.pending) {
            return;
        }
        self.out.push(MatrixCommand::React {
            key,
            event_id,
            reaction: reaction.to_owned(),
        });
        self.composer.focus = true;
    }

    /// Opens the encryption view's data (backup chip, devices) once per opening.
    pub fn load_encryption(&mut self) {
        if self.enc.loaded {
            return;
        }
        self.enc.loaded = true;
        self.enc.devices_loading = true;
        self.out.push(MatrixCommand::BackupStatus);
        self.out.push(MatrixCommand::Devices);
    }

    /// Asks for the threads of a room (MATRIX-82).
    pub fn load_threads(&mut self, room: &str) {
        let e = self.threads.entry(room.to_owned()).or_default();
        e.1 = true;
        e.2.clear();
        self.out.push(MatrixCommand::LoadThreads(room.to_owned()));
    }
}

/// Composer text → the message (MATRIX-57, MATRIX-59): markdown HTML only with markup or a mention.
pub fn compose_message(text: &str, members: &[Candidate]) -> Message {
    let mentions = pa_matrix::text::mentions::find_mentions(text, members);
    let formatted = pa_matrix::text::markdown::to_html(text, &mentions);
    let mut ids: Vec<String> = Vec::new();
    for m in &mentions {
        if !ids.contains(&m.user_id) {
            ids.push(m.user_id.clone());
        }
    }
    Message {
        body: text.to_owned(),
        formatted,
        mentions: ids,
    }
}

/// A declared type for a file the OS named none for: pictures by their bytes, else octet-stream.
pub fn guess_mime(bytes: &[u8]) -> String {
    pa_matrix::model::attach::sniff_image_type(bytes)
        .unwrap_or("application/octet-stream")
        .to_owned()
}

/// Today's UTC date as `YYYY-MM-DD` (the export file name).
pub fn utc_date() -> String {
    let secs = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Milliseconds since the epoch.
pub fn now_ms() -> i64 {
    let pinned = crate::probe::pinned_now();
    if pinned != 0 {
        return pinned;
    }
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use pa_matrix::model::Membership;

    pub(crate) fn row(id: &str, name: &str, dm: bool, invite: bool, ts: u64) -> RoomRowVm {
        RoomRowVm {
            room_id: id.into(),
            membership: if invite { Membership::Invite } else { Membership::Join },
            name: name.into(),
            is_dm: dm,
            is_invite: invite,
            encrypted: false,
            joined_count: 2,
            invited_count: 0,
            unread: 0,
            highlight: 0,
            preview: String::new(),
            last_ts: ts,
            inviter_id: String::new(),
            inviter_name: String::new(),
            invite_is_direct: false,
            avatar_mxc: None,
        }
    }

    #[test]
    fn mxid_pattern() {
        assert!(is_mxid("@a:b.c"));
        assert!(!is_mxid("@a:b.c:8448"));
        assert!(!is_mxid("a:b"));
        assert!(!is_mxid("@a"));
        assert!(!is_mxid("@:b"));
        assert!(!is_mxid("@a :b"));
        assert_eq!(server_of("@a:b.c"), "b.c");
    }

    #[test]
    fn badges_and_counts() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(7).as_deref(), Some("7"));
        assert_eq!(badge_text(100).as_deref(), Some("99+"));
        assert_eq!(summary_count(0), "Thread");
        assert_eq!(summary_count(1), "1 reply");
        assert_eq!(summary_count(3), "3 replies");
        assert_eq!(list_count(0), "0 replies");
    }

    #[test]
    fn list_split_and_filter() {
        let rows = vec![
            row("!a", "Alice", true, false, 3),
            row("!b", "Team", false, false, 2),
            row("!c", "Bob", true, true, 1),
        ];
        let v = list_view(&rows, Tab::People, "");
        assert_eq!(v.invites.len(), 1);
        assert_eq!(v.rooms.len(), 1);
        assert_eq!((v.people, v.groups), (1, 1));
        let v = list_view(&rows, Tab::Groups, "TE");
        assert_eq!(v.rooms[0].room_id, "!b");
        assert!(v.invites.is_empty());
    }

    #[test]
    fn invite_lines() {
        let mut r = row("!a", "Alice", false, true, 0);
        assert_eq!(invite_line(&r), "You were invited");
        r.inviter_name = "Bob".into();
        assert_eq!(invite_line(&r), "Invited by Bob");
        r.invite_is_direct = true;
        assert_eq!(invite_line(&r), "Bob wants to chat with you");
        r.inviter_name = "Alice".into();
        assert_eq!(invite_line(&r), "Wants to chat with you");
    }

    #[test]
    fn member_lines() {
        let mut r = row("!a", "T", false, false, 0);
        r.joined_count = 1;
        assert_eq!(member_line(&r), "1 member");
        r.joined_count = 4;
        r.invited_count = 2;
        assert_eq!(member_line(&r), "4 members, 2 invited");
        r.is_dm = true;
        assert_eq!(member_line(&r), "Direct message");
    }

    #[test]
    fn rail_keeps_the_open_room() {
        let mut rows: Vec<RoomRowVm> = (0..105).map(|i| row(&format!("!{i}"), "r", false, false, i)).collect();
        rows.push(row("!inv", "i", false, true, 999));
        let r = rail_rooms(&rows, Some("!0"));
        assert_eq!(r.len(), 100);
        assert!(r.iter().any(|x| x.room_id == "!0"));
        assert!(!r.iter().any(|x| x.room_id == "!inv"));
        assert_eq!(r[0].room_id, "!104");
    }

    #[test]
    fn navigation() {
        let mut n = Nav::default();
        n.open_room("!a");
        assert_eq!(n.wanted_timeline(), Some(RoomKey::room("!a")));
        n.open_thread("!a", "$r");
        assert_eq!(n.wanted_timeline(), Some(RoomKey::thread("!a", "$r")));
        n.open_thread("!a", "$s");
        n.back();
        assert_eq!(n.wanted_timeline(), Some(RoomKey::room("!a")));
        n.push_room_view(View::Media, "!a");
        assert_eq!(n.top().view, View::Media);
        assert_eq!(n.wanted_timeline(), Some(RoomKey::room("!a")));
        n.toggle_root_view(View::Encryption);
        assert_eq!(n.top().view, View::Encryption);
        n.toggle_root_view(View::Encryption);
        assert_eq!(n.top().view, View::Rooms);
        n.back();
        assert_eq!(n.top().view, View::Rooms);
    }

    #[test]
    fn open_and_close_keep_drafts() {
        let mut c = Chat {
            phase: Phase::Ready {
                user_id: "@me:x".into(),
                device_id: "D".into(),
            },
            ..Chat::default()
        };
        c.open_room("!a");
        c.sync_open();
        assert!(matches!(c.out.last(), Some(MatrixCommand::Open(k)) if k == &RoomKey::room("!a")));
        c.composer.text = "half".into();
        c.open_room("!b");
        c.sync_open();
        assert!(
            c.out
                .iter()
                .any(|m| matches!(m, MatrixCommand::Close(k) if k.room_id == "!a"))
        );
        assert_eq!(c.composer.text, "");
        c.open_room("!a");
        c.sync_open();
        assert_eq!(c.composer.text, "half");
    }

    #[test]
    fn submit_sends_and_edit_restores_the_stash() {
        let mut c = Chat {
            phase: Phase::Ready {
                user_id: "@me:x".into(),
                device_id: "D".into(),
            },
            ..Chat::default()
        };
        c.open_room("!a");
        c.sync_open();
        c.out.clear();
        c.composer.text = "  **hi**  ".into();
        c.submit();
        match &c.out[0] {
            MatrixCommand::Send { message, .. } => {
                assert_eq!(message.body, "**hi**");
                assert!(message.formatted.as_deref().unwrap_or("").contains("<strong>"));
            }
            other => panic!("{other:?}"),
        }
        assert!(c.pin_bottom);
        c.out.clear();
        c.composer.text = "draft".into();
        c.composer.mode = ComposerMode::Edit {
            event_id: "$e".into(),
            stash: "draft".into(),
        };
        c.composer.text = "  ".into();
        c.submit();
        assert!(c.out.is_empty());
        assert!(c.toast.is_some());
        c.composer.text = "fixed".into();
        c.submit();
        assert!(matches!(&c.out[0], MatrixCommand::Edit { event_id, .. } if event_id == "$e"));
        assert_eq!(c.composer.text, "draft");
    }

    #[test]
    fn a_sender_gets_the_picture_the_room_knows_and_not_a_readers() {
        // Our own receipts are never among the readers, so a picture looked up there is a
        // picture we never get for ourselves.
        let mut c = Chat {
            phase: Phase::Ready {
                user_id: "@me:hs".into(),
                device_id: "D".into(),
            },
            ..Chat::default()
        };
        c.open_room("!a");
        c.sync_open();
        let k = RoomKey::room("!a");
        let avatars: HashMap<String, String> =
            [("@me:hs".to_owned(), "mxc://hs/me".to_owned()), ("@al:hs".to_owned(), "mxc://hs/al".to_owned())].into();
        c.apply(MatrixEvent::Avatars { key: k.clone(), avatars });
        c.apply(MatrixEvent::Readers { key: k.clone(), readers: HashMap::new() });
        let tl = c.timeline().expect("the open room");
        assert_eq!(tl.avatars.get("@me:hs").map(String::as_str), Some("mxc://hs/me"));
        assert_eq!(tl.avatars.get("@al:hs").map(String::as_str), Some("mxc://hs/al"));
        // For a timeline that is not open the pictures go nowhere.
        c.apply(MatrixEvent::Avatars { key: RoomKey::room("!b"), avatars: HashMap::new() });
        assert_eq!(c.timeline().map(|t| t.avatars.len()), Some(2));
    }

    #[test]
    fn files_are_refused_before_the_dialog() {
        let mut c = Chat::default();
        let k = RoomKey::room("!a");
        c.offer_file(
            k.clone(),
            vec![("a.bin".into(), String::new(), vec![0; MAX_UPLOAD_BYTES + 1])],
        );
        assert!(c.pending_file.is_none());
        assert!(c.upload_error.is_some());
        c.offer_file(
            k.clone(),
            vec![
                ("a.bin".into(), String::new(), vec![1, 2]),
                ("b".into(), String::new(), vec![]),
            ],
        );
        let p = c.pending_file.as_ref().expect("dialog");
        assert_eq!(p.picked, 2);
        c.confirm_file();
        assert!(matches!(&c.out[0], MatrixCommand::Upload { mime, .. } if mime == "application/octet-stream"));
        c.offer_file(k, vec![("c".into(), String::new(), vec![1])]);
        assert!(c.pending_file.is_none(), "still sending");
    }

    #[test]
    fn rooms_event_counts_invites_and_notes_encryption() {
        let mut c = Chat::default();
        let mut a = row("!a", "A", false, false, 0);
        a.unread = 3;
        c.apply(MatrixEvent::Rooms(vec![a.clone(), row("!i", "I", false, true, 0)]));
        assert_eq!(c.unread_total, 4);
        a.encrypted = true;
        c.apply(MatrixEvent::Rooms(vec![a]));
        assert!(c.newly_encrypted.contains("!a"));
    }

    #[test]
    fn secret_request_jumps_to_encryption() {
        let mut c = Chat::default();
        c.apply(MatrixEvent::Session(SessionSignal::SecretRequest {
            has_passphrase: false,
        }));
        assert_eq!(c.nav.top().view, View::Encryption);
        assert!(c.enc.key_only && c.enc.focus_unlock);
    }

    #[test]
    fn date() {
        let d = utc_date();
        assert_eq!(d.len(), 10);
        assert_eq!(&d[4..5], "-");
    }
}
