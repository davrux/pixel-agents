//! The panel: its state, the feeds the host writes and the answers it gives. Drawing lives in
//! `view_*.rs`; every view is a method of [`MatrixPanel`] returning [`Intent`]s through `out`.

use std::collections::{HashMap, HashSet};

use egui::{Frame, Margin, Rect, Ui};
use pa_kit::tokens::SURFACE;
use pa_matrix_model::vm::{EventVm, RoomRowVm, ThreadInfoVm};
use pa_matrix_session::notify::Attention;
use pa_matrix_session::storage::DevicePrefs;
use pa_matrix_session::views::{
    EncryptionDrafts, EncryptionView, LoginDrafts, LoginView, StripView,
};
use pa_matrix_session::{ConnStatus, CryptoState};
use pa_matrix_timeline::{Composer, Reader, TimelineState};

use crate::env::PanelEnv;
use crate::intent::Intent;
use crate::join::is_mxid;
use crate::members::{MemberVm, RoomInfoVm};
use crate::model::{Tab, unread_total};
use crate::nav::{NavSnapshot, NavStack, View};
use crate::ops::{DirectoryHit, RoomMeta};
use crate::widgets::is_compact;

/// How long a toast stays (MATRIX-95).
pub const TOAST_SECS: f64 = 4.0;
/// The debounce of the directory search (MATRIX-87).
pub const SEARCH_DEBOUNCE_SECS: f64 = 0.3;

/// What the timeline needs besides its rows; written by the host from the room model's streams.
#[derive(Debug, Default)]
pub struct RoomFeed {
    /// A page is loading.
    pub loading: bool,
    /// The start of the room or thread was reached.
    pub at_start: bool,
    /// The last pagination error, `""` when none.
    pub error: String,
    /// The typing strip text (`RoomVm::typing_names`, worded by the model).
    pub typing: Option<String>,
    /// Readers per event id.
    pub receipts: HashMap<String, Vec<Reader>>,
}

/// The members view's state (MATRIX-84).
#[derive(Debug, Default)]
pub(crate) struct MembersState {
    pub cache: HashMap<String, Vec<MemberVm>>,
    pub loading: bool,
    pub error: String,
    pub invite_input: String,
    pub invite_err: String,
    pub inviting: bool,
}

/// The threads list's state (MATRIX-82).
#[derive(Debug, Default)]
pub(crate) struct ThreadsState {
    pub list: Vec<ThreadInfoVm>,
    pub loading: bool,
    pub error: String,
}

/// The media overview's state (MATRIX-85).
#[derive(Debug, Default)]
pub(crate) struct MediaViewState {
    pub requested: HashSet<String>,
    pub loading_older: bool,
    pub error: String,
}

/// The new-chat view's state (MATRIX-87). The input and the results persist between openings.
#[derive(Debug, Default)]
pub(crate) struct DmState {
    pub input: String,
    pub results: Vec<DirectoryHit>,
    pub searching: bool,
    pub error: String,
    pub starting: Option<String>,
    pub edited_at: Option<f64>,
    pub seq: u64,
    /// The term the visible results answer.
    pub answered: String,
}

/// The new-group view's state (MATRIX-88).
#[derive(Debug, Default)]
pub(crate) struct GroupState {
    pub name: String,
    pub alias: String,
    pub public: bool,
    pub err: String,
    pub busy: bool,
}

/// The join view's state (MATRIX-89).
#[derive(Debug, Default)]
pub(crate) struct JoinState {
    pub input: String,
    pub err: String,
    pub busy: bool,
}

/// The room list's "Read all" (MATRIX-104).
#[derive(Debug, Default)]
pub(crate) struct ReadAllState {
    pub busy: bool,
    pub err: String,
}

/// A toast in flight.
#[derive(Debug, Clone)]
pub(crate) struct Toast {
    pub text: String,
    /// Stamped on the first frame it is drawn.
    pub since: Option<f64>,
}

/// The user card (MATRIX-60).
#[derive(Debug, Clone)]
pub(crate) struct UserCard {
    pub user_id: String,
    pub pos: egui::Pos2,
    /// Opened by the click of this frame: that click must not dismiss it.
    pub fresh: bool,
}

/// The Matrix panel (left dock content).
pub struct MatrixPanel {
    /// The connection strip's data (MATRIX-22); the host writes it from the session signals.
    pub strip: StripView,
    /// The login view's data.
    pub login: LoginView,
    /// What was typed in the login view.
    pub login_drafts: LoginDrafts,
    pub(crate) login_local: crate::chrome::LoginLocal,
    /// The encryption view's data.
    pub encryption: EncryptionView,
    /// What was typed in the encryption view.
    pub enc_drafts: EncryptionDrafts,
    pub(crate) signed_in: bool,
    pub(crate) rooms: Vec<RoomRowVm>,
    pub(crate) prefs: DevicePrefs,
    pub(crate) reported_unread: u32,
    pub(crate) nav: NavStack,
    pub(crate) tab: Tab,
    pub(crate) filter: String,
    pub(crate) docked: bool,
    pub(crate) focus_inside: bool,
    pub(crate) pending_dm: Option<String>,
    /// Frames left to ask for the focus of the field of the view just entered (`showView`).
    pub(crate) focus_field: u8,
    pub(crate) invite_busy: HashSet<String>,
    pub(crate) invite_error: HashMap<String, String>,
    pub(crate) timeline: TimelineState,
    pub(crate) composer: Composer,
    pub(crate) feed: RoomFeed,
    pub(crate) opened: Option<(String, Option<String>)>,
    pub(crate) thread_unread: HashMap<String, (u32, u32)>,
    pub(crate) members: MembersState,
    pub(crate) threads: ThreadsState,
    pub(crate) media: MediaViewState,
    pub(crate) meta: HashMap<String, Option<RoomMeta>>,
    pub(crate) dm: DmState,
    pub(crate) group: GroupState,
    pub(crate) join: JoinState,
    pub(crate) read_all: ReadAllState,
    pub(crate) toast: Option<Toast>,
    pub(crate) card: Option<UserCard>,
    pub(crate) thread_rows: HashMap<String, Vec<EventVm>>,
    pub(crate) last_persisted: Option<NavSnapshot>,
    pub(crate) now_secs: f64,
    pub(crate) last_pointer: egui::Pos2,
    pub(crate) was_visible: bool,
    pub(crate) entered: Option<(View, Option<String>)>,
    pub(crate) encryption_seen: HashMap<String, bool>,
    pub(crate) encryption_flip: HashSet<String>,
}

impl Default for MatrixPanel {
    fn default() -> Self {
        MatrixPanel::new()
    }
}

fn blank_encryption() -> EncryptionView {
    EncryptionView {
        crypto: CryptoState::Unknown,
        memory_storage: false,
        pa_user_id: String::new(),
        secret_request_has_passphrase: false,
        revealed_key: None,
        setup_busy: false,
        setup_err: None,
        unlock_busy: false,
        unlock_err: None,
        recovery_check_busy: false,
        backup: None,
        backup_busy: None,
        progress_pct: None,
        backup_result: None,
        key_file: None,
        import_busy: false,
        import_err: None,
        import_result: None,
        export_busy: false,
        export_err: None,
        devices: None,
        verification_note: false,
    }
}

impl MatrixPanel {
    /// A panel, signed out, docked and closed.
    pub fn new() -> MatrixPanel {
        MatrixPanel {
            strip: StripView {
                status: ConnStatus::SignedOut,
                phase: None,
                own_mxid: String::new(),
                crypto: CryptoState::Unknown,
                notifications_on: true,
                avatar: None,
                warning: None,
                wipe_failed: false,
                compact: false,
            },
            login: LoginView::default(),
            login_drafts: LoginDrafts::default(),
            login_local: crate::chrome::LoginLocal::default(),
            encryption: blank_encryption(),
            enc_drafts: EncryptionDrafts::default(),
            signed_in: false,
            rooms: Vec::new(),
            prefs: DevicePrefs::default(),
            reported_unread: 0,
            nav: NavStack::new(),
            tab: Tab::People,
            filter: String::new(),
            docked: false,
            focus_inside: false,
            pending_dm: None,
            focus_field: 0,
            invite_busy: HashSet::new(),
            invite_error: HashMap::new(),
            timeline: TimelineState::new(),
            composer: Composer::new(),
            feed: RoomFeed::default(),
            opened: None,
            thread_unread: HashMap::new(),
            members: MembersState::default(),
            threads: ThreadsState::default(),
            media: MediaViewState::default(),
            meta: HashMap::new(),
            dm: DmState::default(),
            group: GroupState::default(),
            join: JoinState::default(),
            read_all: ReadAllState::default(),
            toast: None,
            card: None,
            thread_rows: HashMap::new(),
            last_persisted: None,
            now_secs: 0.0,
            last_pointer: egui::Pos2::ZERO,
            was_visible: true,
            entered: None,
            encryption_seen: HashMap::new(),
            encryption_flip: HashSet::new(),
        }
    }

    // ---- MATRIX-01: the handle -----------------------------------------------------------

    /// `setDocked`: the window opened or closed (only the time refresh and the notification
    /// attention depend on it).
    pub fn set_docked(&mut self, docked: bool) {
        self.docked = docked;
    }

    /// Whether the window is open.
    pub fn docked(&self) -> bool {
        self.docked
    }

    /// `ownsFocus`: keyboard focus is inside the panel (the host stops WASD and Enter reaching the
    /// game and zone chat).
    pub fn owns_focus(&self) -> bool {
        self.docked && self.focus_inside
    }

    /// `openDm(mxid)`: ignored unless the address matches; signed out it is remembered and replayed
    /// by [`set_signed_in`](Self::set_signed_in) (MATRIX-17).
    pub fn open_dm(&mut self, mxid: &str) -> Vec<Intent> {
        if !is_mxid(mxid) {
            return Vec::new();
        }
        if !self.signed_in {
            self.pending_dm = Some(mxid.to_owned());
            return Vec::new();
        }
        vec![Intent::StartChat {
            user_id: mxid.to_owned(),
        }]
    }

    /// The badge total (MATRIX-04).
    pub fn unread(&self) -> u32 {
        unread_total(&self.rooms)
    }

    /// The rows the panel lists.
    pub fn rows(&self) -> &[RoomRowVm] {
        &self.rooms
    }

    /// What the notification pipeline reads (MATRIX-90): the panel open, the app focused, the room
    /// on screen.
    pub fn attention(&self, app_focused: bool) -> Attention {
        Attention {
            panel_open: self.docked,
            app_focused,
            open_room_id: self.nav.open_in_view().map(|(r, _)| r.to_owned()),
        }
    }

    // ---- feeds ----------------------------------------------------------------------------

    /// The session started (`true`) or ended. Signing out drops everything the account owned: the
    /// rooms, the caches, the drafts, the navigation; the badge goes to 0. Signing in replays a
    /// deferred `open_dm`.
    pub fn set_signed_in(&mut self, signed_in: bool) -> Vec<Intent> {
        let mut out = Vec::new();
        if signed_in == self.signed_in {
            return out;
        }
        self.signed_in = signed_in;
        if signed_in {
            if let Some(dm) = self.pending_dm.take() {
                out.push(Intent::StartChat { user_id: dm });
            }
            return out;
        }
        out.extend(self.reset_account());
        out
    }

    /// Which tab of the room list shows.
    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
    }

    /// The room list's filter text.
    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_owned();
    }

    /// Whether a session exists.
    pub fn signed_in(&self) -> bool {
        self.signed_in
    }

    fn reset_account(&mut self) -> Vec<Intent> {
        let mut out = Vec::new();
        if self.opened.take().is_some() {
            out.push(Intent::CloseRoom);
        }
        self.rooms.clear();
        self.nav = NavStack::new();
        self.tab = Tab::People;
        self.filter.clear();
        self.invite_busy.clear();
        self.invite_error.clear();
        self.timeline = TimelineState::new();
        self.composer = Composer::new();
        self.feed = RoomFeed::default();
        self.thread_unread.clear();
        self.members = MembersState::default();
        self.threads = ThreadsState::default();
        self.media = MediaViewState::default();
        self.meta.clear();
        self.dm = DmState::default();
        self.group = GroupState::default();
        self.join = JoinState::default();
        self.read_all = ReadAllState::default();
        self.card = None;
        self.thread_rows.clear();
        self.last_persisted = None;
        if self.reported_unread != 0 {
            self.reported_unread = 0;
            out.push(Intent::UnreadChanged(0));
        }
        out
    }

    /// A new room list (`RoomList::subscribe`): reports the badge when it changed (MATRIX-04).
    pub fn set_rooms(&mut self, rooms: Vec<RoomRowVm>) -> Vec<Intent> {
        self.rooms = rooms;
        let n = self.unread();
        if n == self.reported_unread {
            return Vec::new();
        }
        self.reported_unread = n;
        vec![Intent::UnreadChanged(n)]
    }

    /// The device preferences (MATRIX-93); the 🔔 follows them.
    pub fn set_prefs(&mut self, prefs: DevicePrefs) {
        self.prefs = prefs;
        self.strip.notifications_on = prefs.notify;
    }

    /// Thread unread and highlight totals of a room, for the header's 🧵 (MATRIX-46).
    pub fn set_thread_unread(&mut self, room_id: &str, unread: u32, highlight: u32) {
        self.thread_unread
            .insert(room_id.to_owned(), (unread, highlight));
    }

    /// The timeline's presentation state (the host applies the model's diffs to it).
    pub fn timeline_mut(&mut self) -> &mut TimelineState {
        &mut self.timeline
    }

    /// The composer (mention candidates, uploads, attachment answers).
    pub fn composer_mut(&mut self) -> &mut Composer {
        &mut self.composer
    }

    /// Pagination, typing and receipts of the open room.
    pub fn feed_mut(&mut self) -> &mut RoomFeed {
        &mut self.feed
    }

    /// The loaded rows of a thread, for the media overview of its room (MATRIX-85).
    pub fn set_thread_rows(&mut self, root_id: &str, rows: Vec<EventVm>) {
        self.thread_rows.insert(root_id.to_owned(), rows);
    }

    /// The threads list of the open room (MATRIX-82).
    pub fn set_threads(&mut self, list: Vec<ThreadInfoVm>, loading: bool, error: &str) {
        self.threads.list = list;
        self.threads.loading = loading;
        self.threads.error = error.to_owned();
    }

    /// The `Load older messages` button of the media overview finished.
    pub fn older_media_loaded(&mut self, error: &str) {
        self.media.loading_older = false;
        self.media.error = error.to_owned();
    }

    /// The topic and history of a room, `None` when the room is not known (MATRIX-86).
    pub fn set_room_meta(&mut self, room_id: &str, meta: Option<RoomMeta>) {
        self.meta.insert(room_id.to_owned(), meta);
    }

    /// A secret request arrived (MATRIX-25): the encryption view opens with the unlock field
    /// focused.
    pub fn secret_request(&mut self, has_passphrase: bool) {
        self.encryption.secret_request_has_passphrase = has_passphrase;
        self.nav.push_root_view(View::Encryption);
        self.enc_drafts.focus_unlock();
    }

    /// A toast (MATRIX-95): one at a time, 4 s, a click dismisses it.
    pub fn toast(&mut self, text: &str) {
        self.toast = Some(Toast {
            text: text.to_owned(),
            since: None,
        });
    }

    // ---- navigation (MATRIX-94) ------------------------------------------------------------

    /// The stack.
    pub fn nav(&self) -> &NavStack {
        &self.nav
    }

    /// The top frame, for `pa-mx-view`.
    pub fn nav_snapshot(&self) -> NavSnapshot {
        self.nav.snapshot()
    }

    /// Restores the persisted frame at startup.
    pub fn restore_nav(&mut self, s: &NavSnapshot) {
        self.nav = NavStack::restore(s);
        self.last_persisted = Some(self.nav.snapshot());
    }

    /// Shows a root view directly on the list (the host's own shortcuts; the strip's 🔐 and 🔔 and
    /// the foot's buttons go through the same stack). `View::Rooms` goes back to the list.
    pub fn show_view(&mut self, view: View) {
        match view {
            View::Rooms => self.go_root(),
            View::NewDm | View::NewGroup | View::Join | View::Encryption | View::Notifications => {
                self.nav.push_root_view(view);
                self.card = None;
            }
            View::Room | View::Members | View::Media | View::Threads | View::Info => {}
        }
    }

    /// The user card of a matrix.to link or a member (MATRIX-60), anchored at `pos`. Opening the
    /// card of the person whose card is open closes it.
    pub fn open_user_card(&mut self, user_id: &str, pos: egui::Pos2) {
        if self.card.as_ref().is_some_and(|c| c.user_id == user_id) {
            self.card = None;
        } else {
            self.card = Some(UserCard {
                user_id: user_id.to_owned(),
                pos,
                fresh: true,
            });
        }
    }

    /// Opens `room_id` and a room-scoped view of it on top (the header's buttons).
    pub fn show_room_view(&mut self, room_id: &str, view: View) {
        self.nav.open_room(room_id);
        self.nav.push_room_view(view);
        self.card = None;
    }

    /// `openRoomView`.
    pub fn open_room(&mut self, room_id: &str) {
        self.nav.open_room(room_id);
        self.card = None;
    }

    pub(crate) fn go_root(&mut self) {
        self.nav.go_root();
        self.card = None;
    }

    pub(crate) fn go_back(&mut self) {
        self.nav.back();
        self.card = None;
    }

    /// What the host's room model should be showing: the room of the top room-scoped frame, and
    /// its thread when the top frame is a thread view.
    fn desired(&self) -> Option<(String, Option<String>)> {
        let top = self.nav.top();
        if !top.view.is_room_scoped() {
            return None;
        }
        let room = top.room_id.clone()?;
        let thread = (top.view == View::Room)
            .then(|| top.thread_id.clone())
            .flatten();
        Some((room, thread))
    }

    /// Tells the host which room to have open, resets what belongs to the previous one and
    /// persists the top frame. Called at the start and end of every frame.
    ///
    /// Nothing is asked of the host before a session exists. The view a restart restores is on
    /// screen from the first frame, and the session is ready some time later: a request made in
    /// between has nobody to answer it and was dropped, so the restored room stayed empty (`No
    /// messages yet`) and a restored members list stayed on `Loading`. Signing in is what opens
    /// the room and enters the view.
    pub(crate) fn sync_nav(&mut self, out: &mut Vec<Intent>) {
        let want = if self.signed_in { self.desired() } else { None };
        if want != self.opened {
            // Leaving: a standing typing advertisement is withdrawn.
            for i in self.composer.leave() {
                out.push(Intent::Timeline(i));
            }
            if self.opened.is_some() {
                out.push(Intent::CloseRoom);
            }
            self.timeline.reset();
            self.feed = RoomFeed::default();
            self.card = None;
            match &want {
                Some((room, thread)) => {
                    let key = match thread {
                        Some(t) => format!("{room}:{t}"),
                        None => room.clone(),
                    };
                    self.composer.open(key);
                    self.composer.focus();
                    out.push(Intent::OpenRoom {
                        room_id: room.clone(),
                        thread: thread.clone(),
                    });
                }
                None => self.composer.open(""),
            }
            self.opened = want;
        }
        let top = self.nav.top();
        let entered = (top.view, top.room_id.clone());
        if !self.signed_in {
            self.entered = None;
        } else if self.entered.as_ref() != Some(&entered) {
            self.entered = Some(entered.clone());
            self.focus_field = if matches!(entered.0, View::NewDm | View::NewGroup | View::Join) {
                4
            } else {
                0
            };
            self.on_enter(entered.0, entered.1.as_deref(), out);
        }
        let snap = self.nav.snapshot();
        if self.last_persisted.as_ref() != Some(&snap) {
            self.last_persisted = Some(snap.clone());
            out.push(Intent::PersistNav(snap));
        }
    }

    // ---- the answers of the host ----------------------------------------------------------

    /// `Accept` / `Decline` finished (MATRIX-40). A successful accept opens the room if the list is
    /// still on screen.
    pub fn invite_answered(&mut self, room_id: &str, accepted: bool, result: Result<(), String>) {
        self.invite_busy.remove(room_id);
        match result {
            Ok(()) => {
                self.invite_error.remove(room_id);
                if accepted && self.nav.top().view == View::Rooms {
                    self.open_room(room_id);
                }
            }
            Err(e) => {
                self.invite_error.insert(room_id.to_owned(), e);
            }
        }
    }

    /// The members snapshot arrived (MATRIX-84).
    pub fn members_loaded(&mut self, room_id: &str, result: Result<Vec<MemberVm>, String>) {
        self.members.loading = false;
        match result {
            Ok(list) => {
                self.members.error.clear();
                self.members.cache.insert(room_id.to_owned(), list);
            }
            Err(e) => self.members.error = e,
        }
    }

    /// An invite from the members view finished: success clears the field and refreshes.
    pub fn member_invited(&mut self, room_id: &str, result: Result<(), String>) -> Vec<Intent> {
        self.members.inviting = false;
        match result {
            Ok(()) => {
                self.members.invite_input.clear();
                self.members.loading = !self.members.cache.contains_key(room_id);
                vec![Intent::LoadMembers {
                    room_id: room_id.to_owned(),
                }]
            }
            Err(e) => {
                self.members.invite_err = e;
                Vec::new()
            }
        }
    }

    /// `Leave room` finished: back to the list, or a toast.
    pub fn left_room(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.go_root(),
            Err(e) => self.toast(&e),
        }
    }

    /// Directory results (MATRIX-87); an answer to an older request is discarded.
    pub fn directory_results(&mut self, seq: u64, result: Result<Vec<DirectoryHit>, String>) {
        if seq != self.dm.seq {
            return;
        }
        self.dm.searching = false;
        match result {
            Ok(rows) => {
                self.dm.error.clear();
                self.dm.results = rows;
            }
            Err(e) => {
                self.dm.error = e;
                self.dm.results.clear();
            }
        }
    }

    /// A chat was started (or found): opens it; a failure toasts.
    pub fn chat_started(&mut self, result: Result<String, String>) {
        self.dm.starting = None;
        match result {
            Ok(room) => self.open_room(&room),
            Err(e) => self.toast(&e),
        }
    }

    /// A group was created: it opens; a failure shows under the form.
    pub fn group_created(&mut self, result: Result<String, String>) {
        self.group.busy = false;
        match result {
            Ok(room) => self.open_room(&room),
            Err(e) => self.group.err = e,
        }
    }

    /// A join finished: success clears the input and opens the room (the header shows the id until
    /// the next room list); a failure shows under the field.
    pub fn join_done(&mut self, result: Result<String, String>) {
        self.join.busy = false;
        match result {
            Ok(room) => {
                self.join.input.clear();
                self.join.err.clear();
                self.open_room(&room);
            }
            Err(e) => self.join.err = e,
        }
    }

    /// Whether no "Read all" is running (for tests and the host).
    pub fn read_all_idle(&self) -> bool {
        !self.read_all.busy
    }

    /// `Mark all read` finished (MATRIX-104): only a refusal is said, the badges clear by themselves.
    pub fn mark_all_read_done(&mut self, failed: u32) {
        self.read_all.busy = false;
        self.read_all.err = if failed == 0 {
            String::new()
        } else {
            crate::texts::read_all_failed(failed)
        };
    }

    /// The profile picture was set (MATRIX-78): a toast either way.
    pub fn profile_picture_done(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.toast(crate::texts::PROFILE_UPDATED),
            Err(e) => self.toast(&e),
        }
    }

    // ---- views ------------------------------------------------------------------------------

    /// The info view's data for a room, when the list knows it.
    pub fn room_info(&self, room_id: &str) -> Option<RoomInfoVm> {
        let row = self.rooms.iter().find(|r| r.room_id == room_id)?;
        let meta = self.meta.get(room_id).cloned().flatten();
        Some(RoomInfoVm {
            name: row.name.clone(),
            avatar_mxc: row.avatar_mxc.clone(),
            topic: meta.as_ref().and_then(|m| m.topic.clone()),
            is_direct: row.is_dm,
            encrypted: row.encrypted,
            joined_count: row.joined_count,
            invited_count: row.invited_count,
            history: meta
                .as_ref()
                .and_then(|m| m.history)
                .unwrap_or(crate::members::History::Shared),
            history_defaulted: meta.as_ref().is_none_or(|m| m.history.is_none()),
        })
    }

    pub(crate) fn row_of(&self, room_id: &str) -> Option<&RoomRowVm> {
        self.rooms.iter().find(|r| r.room_id == room_id)
    }

    /// Draws the panel and returns what it asks for.
    pub fn show(&mut self, ui: &mut Ui, env: &PanelEnv<'_>) -> Vec<Intent> {
        let Some(compact) = env.dock else {
            return self.show_filling(ui, env, None);
        };
        // `dock_panel` pads its body (17/15/20 px, 10/10/12 compact); this window has none.
        let pad = if compact {
            egui::vec2(10.0, 10.0)
        } else {
            egui::vec2(18.0, 17.0)
        };
        let bottom = if compact { 12.0 } else { 20.0 };
        let r = ui.max_rect();
        let full = Rect::from_min_max(r.min - pad, r.max + egui::vec2(pad.x, bottom));
        ui.scope_builder(egui::UiBuilder::new().max_rect(full), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            self.show_filling(ui, env, Some(compact))
        })
        .inner
    }

    fn show_filling(
        &mut self,
        ui: &mut Ui,
        env: &PanelEnv<'_>,
        compact: Option<bool>,
    ) -> Vec<Intent> {
        let mut out = Vec::new();
        let ctx = ui.ctx().clone();
        let panel_rect = ui.max_rect();
        self.now_secs = ctx.input(|i| i.time);
        if let Some(p) = ctx.input(|i| i.pointer.latest_pos()) {
            self.last_pointer = p;
        }
        let compact = compact.unwrap_or_else(|| is_compact(panel_rect.width()));
        self.strip.compact = compact;
        // A hidden window stops every time-driven redraw (MATRIX-99).
        self.was_visible = env.window_visible;
        self.sync_nav(&mut out);

        Frame::new()
            .fill(SURFACE)
            .inner_margin(Margin::ZERO)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.show_body(ui, env, compact, &mut out);
            });

        self.show_toast(&ctx, panel_rect, env, &mut out);
        self.show_card(&ctx, panel_rect, env, &mut out);
        self.handle_escape(&ctx, panel_rect, env, &mut out);
        self.sync_nav(&mut out);
        self.track_focus(&ctx, panel_rect);
        out
    }

    fn handle_escape(
        &mut self,
        ctx: &egui::Context,
        panel: Rect,
        env: &PanelEnv<'_>,
        out: &mut Vec<Intent>,
    ) {
        if env.modal_open {
            return;
        }
        // Escape belongs to the panel while focus is inside it, or while nothing holds the focus
        // and the pointer is over it (a click on a row leaves no widget focused).
        let over = ctx.memory(|m| m.focused()).is_none()
            && ctx
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|p| panel.contains(p));
        if !(self.focus_inside || over) {
            return;
        }
        // Popovers, the composer and the lightbox consume Escape first; what is left is ours.
        if !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return;
        }
        if self.card.take().is_some() {
            return;
        }
        if !self.signed_in || self.nav.top().view == View::Rooms {
            out.push(Intent::Close);
        } else {
            self.go_back();
            ctx.request_repaint();
        }
    }

    fn track_focus(&mut self, ctx: &egui::Context, panel: Rect) {
        self.focus_inside = ctx
            .memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|r| panel.contains(r.rect.center()));
    }
}
