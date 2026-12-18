//! The engine-agnostic front door: commands in, events out (new in the Rust port).
//!
//! The native client wired [`SessionHandle`], [`RoomList`], [`RoomVm`], [`MediaCache`] and
//! [`ThreadsVm`] into its egui panels by hand (`native/crates/pa-matrix-ui`). A Bevy client cannot
//! await, so this module owns those objects on an async task and speaks two channels:
//!
//! - [`MatrixService::send`] takes a [`MatrixCommand`] (never blocks, never fails while the
//!   service runs);
//! - [`MatrixEvents::try_recv`] / [`MatrixEvents::drain`] hand out [`MatrixEvent`]s without
//!   blocking, which is what a Bevy system calls once per frame.
//!
//! Every long operation (login, pagination, a download) runs as its own task, so one slow request
//! never holds up another command. Results come back as events; a failure is
//! [`MatrixEvent::Failed`] naming the command, with the display-ready text of the native client.

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::mpsc;

use crate::media::RgbaImage;
use crate::model::attach::{FileContent, ImageContent};
use crate::model::ops::{DirectoryHit, MemberVm, Ops, RoomMeta};
use crate::model::room_list::JsNames;
use crate::model::{
    CountsHub, Diff, EventVm, MediaCache, OwnAvatar, ReaderVm, RoomList, RoomRowVm, RoomVm, ThreadInfoVm, ThreadsVm,
};
use crate::rt::JoinHandle;
use crate::session::notify::Attention;
use crate::session::storage::DevicePrefs;
use crate::session::{
    BackupStatus, Devices, Discovery, HttpClients, ImportOutcome, LoginRequest, MatrixClient, MatrixSession,
    SessionHandle, SessionServices, SessionSignal, SetUpOutcome, StorePaths, UnlockOutcome,
};

/// The media cache's default byte cap: the cache's own default (`media_cache.rs` is the one place
/// that says what it is).
pub const DEFAULT_MEDIA_CACHE_BYTES: usize = crate::model::media_cache::DEFAULT_CAP_BYTES;

/// Everything the service needs to start.
pub struct MatrixConfig {
    /// The pixel-agents account the Matrix session belongs to (`""` before the server said who we
    /// are). A stored session of this account boots at once.
    pub pa_user_id: String,
    /// Where the records and stores live.
    pub paths: StorePaths,
    /// The HTTP clients (TLS trust is the host's decision).
    pub http: HttpClients,
    /// Secret store, notifier, attention request.
    pub services: SessionServices,
    /// Byte cap of the media cache.
    pub media_cache_bytes: usize,
}

impl MatrixConfig {
    /// A config with the default HTTP clients, no OS services and the default cache size.
    pub fn new(pa_user_id: impl Into<String>, paths: StorePaths) -> MatrixConfig {
        MatrixConfig {
            pa_user_id: pa_user_id.into(),
            paths,
            http: HttpClients::default(),
            services: SessionServices::null(),
            media_cache_bytes: DEFAULT_MEDIA_CACHE_BYTES,
        }
    }
}

/// One timeline: a room's main timeline, or a thread of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RoomKey {
    /// The room.
    pub room_id: String,
    /// The thread root, for a thread view.
    pub thread: Option<String>,
}

impl RoomKey {
    /// A room's main timeline.
    pub fn room(room_id: impl Into<String>) -> RoomKey {
        RoomKey {
            room_id: room_id.into(),
            thread: None,
        }
    }

    /// A thread.
    pub fn thread(room_id: impl Into<String>, root: impl Into<String>) -> RoomKey {
        RoomKey {
            room_id: room_id.into(),
            thread: Some(root.into()),
        }
    }
}

/// A message to send or an edit to apply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message {
    /// Plain body.
    pub body: String,
    /// `org.matrix.custom.html` body ([`crate::text::markdown`] makes one from composer input).
    pub formatted: Option<String>,
    /// Mentioned user ids (`m.mentions`).
    pub mentions: Vec<String>,
}

impl Message {
    /// A plain message.
    pub fn plain(body: impl Into<String>) -> Message {
        Message {
            body: body.into(),
            ..Message::default()
        }
    }
}

/// What a host asks for.
#[derive(Debug, Clone)]
pub enum MatrixCommand {
    // ------------------------------------------------------------------ session
    /// The pixel-agents identity arrived or changed (MATRIX-02): restart under it.
    SetIdentity(String),
    /// Discovery of a typed homeserver (MATRIX-09/10) → [`MatrixEvent::Discovered`].
    Discover(String),
    /// Password login (MATRIX-11) → [`MatrixEvent::LoggedIn`] or [`MatrixEvent::Failed`].
    Login(LoginRequest),
    /// Sign out; `hard` wipes this device's keys (MATRIX-16).
    Logout {
        /// Wipe the store.
        hard: bool,
    },
    /// `Retry now` of the connection strip.
    RetryNow,
    /// The OS network state.
    SetOnline(bool),
    /// "Start fresh" after a wipe that did not finish (MATRIX-19).
    StartFresh,
    /// The device preferences (MATRIX-93).
    SetPrefs(DevicePrefs),
    /// What the reader attends to; decides whether a message notifies (MATRIX-90).
    SetAttention(Attention),
    // ------------------------------------------------------------------ encryption
    /// Unlock with a recovery key or phrase → [`MatrixEvent::Unlocked`].
    Unlock(String),
    /// Cancel a pending secret request.
    CancelUnlock,
    /// Set up recovery (MATRIX-26). `password` answers the account-password step if the server
    /// asks for one → [`MatrixEvent::RecoverySetUp`].
    SetUpRecovery {
        /// The account password, if the host already asked for it.
        password: Option<String>,
    },
    /// Re-derive the crypto state.
    RefreshCrypto,
    /// → [`MatrixEvent::Backup`].
    BackupStatus,
    /// Connect the key backup.
    ConnectBackup,
    /// Restore keys from the backup → [`MatrixEvent::RestoreProgress`], [`MatrixEvent::Restored`].
    RestoreBackup,
    /// → [`MatrixEvent::Devices`].
    Devices,
    /// → [`MatrixEvent::KeysExported`] (native only; a browser gets [`MatrixEvent::Failed`]).
    ExportKeys {
        /// Passphrase.
        passphrase: String,
    },
    /// → [`MatrixEvent::KeysImported`] (native only).
    ImportKeys {
        /// The key file.
        file: Vec<u8>,
        /// Passphrase.
        passphrase: String,
    },
    // ------------------------------------------------------------------ rooms
    /// Open a timeline: [`MatrixEvent::Timeline`] starts with a reset, then diffs.
    Open(RoomKey),
    /// Close a timeline (stops its streams, withdraws typing).
    Close(RoomKey),
    /// Load earlier messages → [`MatrixEvent::Pagination`].
    Paginate(RoomKey),
    /// Send a message.
    Send {
        /// Where.
        key: RoomKey,
        /// What.
        message: Message,
    },
    /// Reply to an event.
    Reply {
        /// Where.
        key: RoomKey,
        /// The replied-to event.
        to: String,
        /// What.
        message: Message,
    },
    /// Edit one of our events.
    Edit {
        /// Where.
        key: RoomKey,
        /// The event.
        event_id: String,
        /// The new content.
        message: Message,
    },
    /// Toggle a reaction.
    React {
        /// Where.
        key: RoomKey,
        /// The event.
        event_id: String,
        /// The annotation key.
        reaction: String,
    },
    /// Delete an event.
    Redact {
        /// Where.
        key: RoomKey,
        /// The event.
        event_id: String,
    },
    /// Retry a failed local echo.
    Retry {
        /// Where.
        key: RoomKey,
        /// Its transaction id.
        txn_id: String,
    },
    /// The composer is (not) being typed in.
    Typing {
        /// Where.
        key: RoomKey,
        /// Typing.
        typing: bool,
    },
    /// The reader saw the newest event (debounced read receipt).
    MarkRead(RoomKey),
    /// Send a file → [`MatrixEvent::UploadProgress`].
    Upload {
        /// Where.
        key: RoomKey,
        /// File name.
        name: String,
        /// The type the host declares (sniffed again here).
        mime: String,
        /// The file.
        bytes: Vec<u8>,
    },
    /// The room's threads → [`MatrixEvent::Threads`].
    LoadThreads(String),
    // ------------------------------------------------------------------ room management
    /// Accept an invitation (MATRIX-40); a direct one is recorded in `m.direct` →
    /// [`MatrixEvent::InviteAnswered`].
    AcceptInvite {
        /// The invited room.
        room_id: String,
        /// Who invited us (the row's `inviter_id`).
        inviter: String,
        /// Our invite member event said `is_direct`.
        is_direct: bool,
    },
    /// Decline an invitation (a leave) → [`MatrixEvent::InviteAnswered`].
    DeclineInvite(String),
    /// New chat with a person (MATRIX-87): the first known `m.direct` room, else a new trusted
    /// private chat → [`MatrixEvent::RoomReady`] with [`RoomVia::Chat`].
    StartChat(String),
    /// `/matrix @user:server` and the user card's `Message` (MATRIX-01): an existing direct chat by
    /// `m.direct`, else by membership, else a new one → [`MatrixEvent::RoomReady`] with
    /// [`RoomVia::Dm`].
    OpenDm(String),
    /// New group (MATRIX-88) → [`MatrixEvent::RoomReady`] with [`RoomVia::Group`].
    CreateGroup {
        /// The name (required, trimmed).
        name: String,
        /// Public rather than private.
        public: bool,
        /// The alias localpart (public only; empty is omitted).
        alias: Option<String>,
    },
    /// Join by alias or id (MATRIX-89, matrix.md 3.4.10) → [`MatrixEvent::RoomReady`] with
    /// [`RoomVia::Join`].
    JoinRoom(String),
    /// Search the user directory (MATRIX-87) → [`MatrixEvent::UserSearch`].
    SearchUsers(String),
    /// The room's member snapshot (MATRIX-84) → [`MatrixEvent::Members`].
    LoadMembers(String),
    /// Invite a user (MATRIX-84) → [`MatrixEvent::Invited`].
    Invite {
        /// The room.
        room_id: String,
        /// `@user:server`.
        user_id: String,
    },
    /// Leave a room (MATRIX-84) → [`MatrixEvent::Left`].
    Leave(String),
    /// Mark every joined room that the list shows as unread (threads included) as read →
    /// [`MatrixEvent::AllMarkedRead`].
    MarkAllRead,
    /// Topic and history visibility of a room (MATRIX-86) → [`MatrixEvent::RoomMeta`].
    LoadRoomMeta(String),
    /// Upload and set the profile picture (MATRIX-78) → [`MatrixEvent::AvatarSet`] and, on
    /// success, [`MatrixEvent::OwnAvatar`].
    SetAvatar(Vec<u8>),
    // ------------------------------------------------------------------ media
    /// A picture of a message, decoded → [`MatrixEvent::Media`] under `key`.
    FetchImage {
        /// The host's name for the answer.
        key: String,
        /// The picture.
        content: ImageContent,
    },
    /// The bytes of a file → [`MatrixEvent::Media`].
    FetchFile {
        /// The host's name for the answer.
        key: String,
        /// The file.
        content: FileContent,
    },
    /// An avatar (thumbnail of `px` when given), decoded → [`MatrixEvent::Media`] under the mxc.
    FetchAvatar {
        /// `mxc://…`.
        mxc: String,
        /// Thumbnail size.
        px: Option<u32>,
    },
    /// Stop everything (sync, the store lock); nothing is deleted. The service ends.
    Shutdown,
}

/// A downloaded piece of media.
#[derive(Debug, Clone)]
pub enum Media {
    /// A decoded picture (straight RGBA).
    Image(Arc<RgbaImage>),
    /// Raw bytes (a file).
    Bytes(Arc<Vec<u8>>),
}

/// Which command a [`MatrixEvent::RoomReady`] answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomVia {
    /// [`MatrixCommand::StartChat`] for this user.
    Chat(String),
    /// [`MatrixCommand::OpenDm`] for this user.
    Dm(String),
    /// [`MatrixCommand::CreateGroup`].
    Group,
    /// [`MatrixCommand::JoinRoom`].
    Join,
}

/// What the service tells the host.
#[derive(Debug, Clone)]
pub enum MatrixEvent {
    /// A session lifecycle signal: signed out, ready, connection strip, crypto state, secret
    /// request, verification request, warnings, errors.
    Session(SessionSignal),
    /// Discovery answered.
    Discovered(Discovery),
    /// Login succeeded (the session's own `Session(Ready)` follows or preceded it).
    LoggedIn,
    /// The room list (sorted, unread and highlight counts per row).
    Rooms(Vec<RoomRowVm>),
    /// Totals over the room list, for a badge.
    Unread {
        /// Unread messages over all rooms.
        total: u32,
        /// Highlights over all rooms.
        highlight: u32,
    },
    /// Timeline diffs of an open room; the first is a `Reset`.
    Timeline {
        /// Which timeline.
        key: RoomKey,
        /// Apply in order ([`Diff::apply`]).
        diffs: Vec<Diff<EventVm>>,
    },
    /// Back-pagination state.
    Pagination {
        /// Which timeline.
        key: RoomKey,
        /// A request is running.
        loading: bool,
        /// The start of the room was reached.
        hit_start: bool,
        /// The last error, `""` when none.
        error: String,
    },
    /// Who is typing (names).
    Typing {
        /// Which timeline.
        key: RoomKey,
        /// Names.
        names: Vec<String>,
    },
    /// Read receipts per event id.
    Readers {
        /// Which timeline.
        key: RoomKey,
        /// Event id → readers.
        readers: HashMap<String, Vec<ReaderVm>>,
    },
    /// The picture of every member a room knows one for (MATRIX-44): senders are drawn from this,
    /// ourselves included, and whoever has left.
    Avatars {
        /// Which timeline.
        key: RoomKey,
        /// User id → `mxc://`.
        avatars: HashMap<String, String>,
    },
    /// The threads of a room.
    Threads {
        /// The room.
        room_id: String,
        /// Unread first, then newest.
        threads: Vec<ThreadInfoVm>,
    },
    /// Upload progress in percent.
    UploadProgress {
        /// Which timeline.
        key: RoomKey,
        /// 0..=100.
        percent: u32,
    },
    /// Media arrived (or failed) under the key the command named.
    Media {
        /// The command's key (the mxc for avatars).
        key: String,
        /// The media or the display-ready error.
        result: Result<Media, String>,
    },
    /// The unlock attempt's outcome ([`UnlockOutcome::text`] is the line under the field).
    Unlocked(UnlockOutcome),
    /// Set-up recovery finished.
    RecoverySetUp(SetUpOutcome),
    /// The key backup's state.
    Backup(BackupStatus),
    /// Restore progress in percent (`None`: indeterminate).
    RestoreProgress(Option<u32>),
    /// Restore finished.
    Restored {
        /// Keys imported.
        imported: u32,
        /// Keys in the backup.
        total: u32,
    },
    /// The device panel's data.
    Devices(Option<Devices>),
    /// The exported key file.
    KeysExported(Vec<u8>),
    /// The import's outcome.
    KeysImported(ImportOutcome),
    /// A command failed; `message` is display-ready.
    Failed {
        /// The command (its variant name).
        command: &'static str,
        /// What to show.
        message: String,
    },
    /// An invitation was answered (or not).
    InviteAnswered {
        /// The room.
        room_id: String,
        /// Accept rather than decline.
        accepted: bool,
        /// `Err`: the display-ready text for under the row.
        result: Result<(), String>,
    },
    /// A room to open: a chat started, a group created, a room joined.
    RoomReady {
        /// What asked for it.
        via: RoomVia,
        /// The room id, or the display-ready error.
        result: Result<String, String>,
    },
    /// The directory answered a search.
    UserSearch {
        /// The term as sent (a host discards stale answers by it).
        term: String,
        /// The people, or the display-ready error.
        result: Result<Vec<DirectoryHit>, String>,
    },
    /// A member snapshot.
    Members {
        /// The room.
        room_id: String,
        /// Joined first, then invited, each by name; or the display-ready error.
        result: Result<Vec<MemberVm>, String>,
    },
    /// An invite went out (or not).
    Invited {
        /// The room.
        room_id: String,
        /// Who.
        user_id: String,
        /// `Err`: the display-ready text for under the field.
        result: Result<(), String>,
    },
    /// A room was left (or not).
    Left {
        /// The room.
        room_id: String,
        /// `Err`: the display-ready text for a toast.
        result: Result<(), String>,
    },
    /// [`MatrixCommand::MarkAllRead`] finished.
    AllMarkedRead {
        /// Rooms whose receipt the server accepted.
        marked: u32,
        /// Rooms that stay unread.
        failed: u32,
    },
    /// Topic and history visibility; `None` when the room is not known.
    RoomMeta {
        /// The room.
        room_id: String,
        /// What the room's state says.
        meta: Option<RoomMeta>,
    },
    /// The profile picture upload finished: the new `mxc://`, or the display-ready error.
    AvatarSet(Result<String, String>),
    /// Our own picture (MATRIX-44): resolved after sign-in, replaced by a picture just set.
    OwnAvatar(Option<String>),
    /// The service ended (after [`MatrixCommand::Shutdown`]).
    Stopped,
}

/// The receiving half: drain it from a Bevy system with [`try_recv`](Self::try_recv).
pub struct MatrixEvents {
    rx: mpsc::UnboundedReceiver<MatrixEvent>,
}

impl MatrixEvents {
    /// The next event, if one is waiting. Never blocks.
    pub fn try_recv(&mut self) -> Option<MatrixEvent> {
        self.rx.try_recv().ok()
    }

    /// Every waiting event. Never blocks.
    pub fn drain(&mut self) -> Vec<MatrixEvent> {
        let mut out = Vec::new();
        while let Ok(e) = self.rx.try_recv() {
            out.push(e);
        }
        out
    }

    /// Waits for the next event (async hosts and tests). `None` once the service is gone.
    pub async fn recv(&mut self) -> Option<MatrixEvent> {
        self.rx.recv().await
    }
}

/// The sending half. Cheap to clone; dropping the last clone (and an owned runtime) shuts the
/// service down.
#[derive(Clone)]
pub struct MatrixService {
    tx: mpsc::UnboundedSender<MatrixCommand>,
    #[cfg(not(target_family = "wasm"))]
    _runtime: Option<Arc<OwnedRuntime>>,
}

#[cfg(not(target_family = "wasm"))]
struct OwnedRuntime(Option<tokio::runtime::Runtime>);

#[cfg(not(target_family = "wasm"))]
impl Drop for OwnedRuntime {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            rt.shutdown_background();
        }
    }
}

impl MatrixService {
    /// Starts the service. With `runtime` it runs there; without, it builds its own two-thread
    /// tokio runtime, which lives as long as a clone of the returned handle does.
    ///
    /// # Errors
    /// The runtime could not be built.
    #[cfg(not(target_family = "wasm"))]
    pub fn spawn(
        config: MatrixConfig,
        runtime: Option<tokio::runtime::Handle>,
    ) -> std::io::Result<(MatrixService, MatrixEvents)> {
        let (handle, owned) = match runtime {
            Some(h) => (h, None),
            None => {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("pa-matrix")
                    .enable_all()
                    .build()?;
                (rt.handle().clone(), Some(Arc::new(OwnedRuntime(Some(rt)))))
            }
        };
        let spawner = crate::rt::Spawner::from_handle(handle.clone());
        let _enter = handle.enter();
        let (svc, events) = Self::start(spawner, config);
        Ok((MatrixService { _runtime: owned, ..svc }, events))
    }

    /// Starts the service on the page's executor.
    #[cfg(target_family = "wasm")]
    pub fn spawn(config: MatrixConfig) -> (MatrixService, MatrixEvents) {
        Self::start(crate::rt::Spawner::current(), config)
    }

    fn start(spawner: crate::rt::Spawner, config: MatrixConfig) -> (MatrixService, MatrixEvents) {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (opened_tx, opened_rx) = mpsc::unbounded_channel();
        let (session, signals) = MatrixSession::start_on(
            spawner.clone(),
            &config.pa_user_id,
            config.paths,
            &config.http,
            config.services,
        );
        session.set_names(Arc::new(JsNames));
        let actor = Actor {
            session,
            out: out_tx,
            http: config.http,
            media_cap: config.media_cache_bytes,
            live: None,
            rooms: HashMap::new(),
            generation: 0,
            opened_tx,
        };
        spawner.spawn(actor.run(cmd_rx, signals, opened_rx));
        (
            MatrixService {
                tx: cmd_tx,
                #[cfg(not(target_family = "wasm"))]
                _runtime: None,
            },
            MatrixEvents { rx: out_rx },
        )
    }

    /// Queues a command. `false` once the service has stopped.
    pub fn send(&self, cmd: MatrixCommand) -> bool {
        self.tx.send(cmd).is_ok()
    }
}

/// What exists while a client runs.
struct Live {
    client: MatrixClient,
    hub: Arc<CountsHub>,
    media: MediaCache,
    threads: ThreadsVm,
    own_avatar: Arc<OwnAvatar>,
    /// The room list as last emitted: what "unread" means for [`MatrixCommand::MarkAllRead`].
    rows: Arc<std::sync::Mutex<Vec<RoomRowVm>>>,
    tasks: Vec<JoinHandle<()>>,
}

struct OpenRoom {
    vm: RoomVm,
    tasks: Vec<JoinHandle<()>>,
}

struct Actor {
    session: SessionHandle,
    out: mpsc::UnboundedSender<MatrixEvent>,
    http: HttpClients,
    media_cap: usize,
    live: Option<Live>,
    rooms: HashMap<RoomKey, OpenRoom>,
    /// Bumped whenever the client goes away, so a room that finishes opening late is dropped.
    generation: u64,
    opened_tx: mpsc::UnboundedSender<Opened>,
}

type Opened = (u64, RoomKey, OpenRoom);

type Out = mpsc::UnboundedSender<MatrixEvent>;

fn emit(out: &Out, e: MatrixEvent) {
    let _ = out.send(e);
}

fn failed(out: &Out, command: &'static str, message: impl ToString) {
    emit(
        out,
        MatrixEvent::Failed {
            command,
            message: message.to_string(),
        },
    );
}

impl Actor {
    async fn run(
        mut self,
        mut cmds: mpsc::UnboundedReceiver<MatrixCommand>,
        mut signals: crate::session::EventRx<SessionSignal>,
        mut opened: mpsc::UnboundedReceiver<Opened>,
    ) {
        loop {
            tokio::select! {
                Some((generation, key, room)) = opened.recv() => self.opened(generation, key, room),
                cmd = cmds.recv() => match cmd {
                    Some(MatrixCommand::Shutdown) | None => break,
                    Some(c) => self.command(c),
                },
                sig = signals.recv() => match sig {
                    Some(s) => self.signal(s),
                    None => break,
                },
            }
        }
        self.stop_live();
        self.session.shutdown().await;
        emit(&self.out, MatrixEvent::Stopped);
    }

    fn signal(&mut self, s: SessionSignal) {
        match &s {
            SessionSignal::Ready { .. } => self.start_live(),
            SessionSignal::SignedOut | SessionSignal::LoggedOut { .. } | SessionSignal::Refused(_) => {
                self.stop_live();
            }
            _ => {}
        }
        emit(&self.out, MatrixEvent::Session(s));
    }

    fn start_live(&mut self) {
        self.stop_live();
        let Some(client) = self.session.client() else {
            return;
        };
        let features = self.session.server_features();
        let hub = CountsHub::new(features);
        let media = MediaCache::for_client(&client, self.http.sdk.clone(), self.media_cap);
        let threads = ThreadsVm::new(&client, self.http.sdk.clone(), features).with_counts(hub.clone());
        let mut rows = RoomList::subscribe_with(&client, hub.clone());
        let out = self.out.clone();
        let own_avatar = OwnAvatar::new();
        let (own, c2) = (own_avatar.clone(), client.clone());
        let latest: Arc<std::sync::Mutex<Vec<RoomRowVm>>> = Arc::default();
        let l2 = latest.clone();
        let task = crate::rt::spawn(async move {
            // The own picture is looked up until a source has one (the member events arrive with
            // the room list), then left alone; a picture set this run is reported by `SetAvatar`.
            let mut avatar: Option<String> = None;
            while let Some(list) = rows.recv().await {
                let total = list.iter().map(|r| r.unread).sum();
                let highlight = list.iter().map(|r| r.highlight).sum();
                *l2.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = list.clone();
                emit(&out, MatrixEvent::Rooms(list));
                emit(&out, MatrixEvent::Unread { total, highlight });
                if avatar.is_none()
                    && let Some(mxc) = own.resolve(&c2).await
                {
                    avatar = Some(mxc.clone());
                    emit(&out, MatrixEvent::OwnAvatar(Some(mxc)));
                }
            }
        });
        self.live = Some(Live {
            client,
            hub,
            media,
            threads,
            own_avatar,
            rows: latest,
            tasks: vec![task],
        });
    }

    fn stop_live(&mut self) {
        self.generation += 1;
        for (_, r) in self.rooms.drain() {
            for t in r.tasks {
                t.abort();
            }
            let vm = r.vm;
            crate::rt::spawn(async move { vm.close().await });
        }
        if let Some(live) = self.live.take() {
            for t in live.tasks {
                t.abort();
            }
            live.media.clear();
            live.threads.clear();
            live.hub.clear();
            live.own_avatar.clear();
        }
    }

    fn room(&self, command: &'static str, key: &RoomKey) -> Option<RoomVm> {
        let vm = self.rooms.get(key).map(|r| r.vm.clone());
        if vm.is_none() {
            failed(&self.out, command, "That room is not open.");
        }
        vm
    }

    #[allow(clippy::too_many_lines)]
    fn command(&mut self, c: MatrixCommand) {
        let out = self.out.clone();
        let s = self.session.clone();
        match c {
            MatrixCommand::Shutdown => {}
            MatrixCommand::SetIdentity(id) => {
                crate::rt::spawn(async move { s.set_identity(&id).await });
            }
            MatrixCommand::Discover(typed) => {
                crate::rt::spawn(async move {
                    match s.discover(&typed).await {
                        Ok(d) => emit(&out, MatrixEvent::Discovered(d)),
                        Err(e) => failed(&out, "Discover", e),
                    }
                });
            }
            MatrixCommand::Login(req) => {
                crate::rt::spawn(async move {
                    match s.login(req).await {
                        Ok(()) => emit(&out, MatrixEvent::LoggedIn),
                        Err(e) => failed(&out, "Login", e),
                    }
                });
            }
            MatrixCommand::Logout { hard } => {
                crate::rt::spawn(async move {
                    if let Err(e) = s.logout(hard).await {
                        failed(&out, "Logout", e);
                    }
                });
            }
            MatrixCommand::RetryNow => s.retry_now(),
            MatrixCommand::SetOnline(on) => s.set_online(on),
            MatrixCommand::StartFresh => {
                crate::rt::spawn(async move {
                    if !s.start_fresh().await {
                        failed(&out, "StartFresh", "Couldn't start fresh.");
                    }
                });
            }
            MatrixCommand::SetPrefs(p) => {
                s.set_prefs(p);
                for r in self.rooms.values() {
                    r.vm.set_send_typing(p.send_typing);
                }
            }
            MatrixCommand::SetAttention(a) => s.set_attention(a),
            MatrixCommand::Unlock(key) => {
                crate::rt::spawn(async move {
                    match s.unlock(&key).await {
                        Ok(o) => emit(&out, MatrixEvent::Unlocked(o)),
                        Err(e) => failed(&out, "Unlock", e),
                    }
                });
            }
            MatrixCommand::CancelUnlock => s.cancel_unlock(),
            MatrixCommand::SetUpRecovery { password } => {
                let prompt: crate::session::PasswordPrompt = Arc::new(move |_msg: String| {
                    let p = password.clone();
                    Box::pin(async move { p })
                });
                crate::rt::spawn(async move {
                    match s.set_up_recovery(prompt).await {
                        Ok(o) => emit(&out, MatrixEvent::RecoverySetUp(o)),
                        Err(e) => failed(&out, "SetUpRecovery", e),
                    }
                });
            }
            MatrixCommand::RefreshCrypto => {
                crate::rt::spawn(async move { s.refresh_crypto().await });
            }
            MatrixCommand::BackupStatus => {
                crate::rt::spawn(async move { emit(&out, MatrixEvent::Backup(s.backup_status().await)) });
            }
            MatrixCommand::ConnectBackup => {
                crate::rt::spawn(async move {
                    match s.connect_backup().await {
                        Ok(()) => emit(&out, MatrixEvent::Backup(s.backup_status().await)),
                        Err(e) => failed(&out, "ConnectBackup", e),
                    }
                });
            }
            MatrixCommand::RestoreBackup => {
                crate::rt::spawn(async move {
                    let o2 = out.clone();
                    let progress = move |p: Option<u32>| emit(&o2, MatrixEvent::RestoreProgress(p));
                    match s.restore_backup(&progress).await {
                        Ok((imported, total)) => emit(&out, MatrixEvent::Restored { imported, total }),
                        Err(e) => failed(&out, "RestoreBackup", e),
                    }
                });
            }
            MatrixCommand::Devices => {
                crate::rt::spawn(async move { emit(&out, MatrixEvent::Devices(s.devices().await)) });
            }
            MatrixCommand::ExportKeys { passphrase } => {
                crate::rt::spawn(async move {
                    match s.export_keys(&passphrase).await {
                        Ok(b) => emit(&out, MatrixEvent::KeysExported(b)),
                        Err(e) => failed(&out, "ExportKeys", e),
                    }
                });
            }
            MatrixCommand::ImportKeys { file, passphrase } => {
                crate::rt::spawn(async move {
                    match s.import_keys(&file, &passphrase).await {
                        Ok(o) => emit(&out, MatrixEvent::KeysImported(o)),
                        Err(e) => failed(&out, "ImportKeys", e),
                    }
                });
            }
            MatrixCommand::Open(key) => self.open(key),
            MatrixCommand::Close(key) => {
                if let Some(r) = self.rooms.remove(&key) {
                    for t in r.tasks {
                        t.abort();
                    }
                    crate::rt::spawn(async move { r.vm.close().await });
                }
            }
            MatrixCommand::Paginate(key) => {
                let Some(vm) = self.room("Paginate", &key) else { return };
                crate::rt::spawn(async move {
                    if let Err(e) = vm.paginate_back().await {
                        failed(&out, "Paginate", e);
                    }
                    pagination(&out, &key, &vm);
                });
            }
            MatrixCommand::Send { key, message } => {
                let Some(vm) = self.room("Send", &key) else { return };
                crate::rt::spawn(async move {
                    if let Err(e) = vm
                        .send_text(&message.body, message.formatted.as_deref(), &message.mentions)
                        .await
                    {
                        failed(&out, "Send", e);
                    }
                });
            }
            MatrixCommand::Reply { key, to, message } => {
                let Some(vm) = self.room("Reply", &key) else { return };
                crate::rt::spawn(async move {
                    if let Err(e) = vm
                        .reply(&to, &message.body, message.formatted.as_deref(), &message.mentions)
                        .await
                    {
                        failed(&out, "Reply", e);
                    }
                });
            }
            MatrixCommand::Edit { key, event_id, message } => {
                let Some(vm) = self.room("Edit", &key) else { return };
                crate::rt::spawn(async move {
                    if let Err(e) = vm
                        .edit(
                            &event_id,
                            &message.body,
                            message.formatted.as_deref(),
                            &message.mentions,
                        )
                        .await
                    {
                        failed(&out, "Edit", e);
                    }
                });
            }
            MatrixCommand::React {
                key,
                event_id,
                reaction,
            } => {
                let Some(vm) = self.room("React", &key) else { return };
                crate::rt::spawn(async move {
                    if let Err(e) = vm.react(&event_id, &reaction).await {
                        failed(&out, "React", e);
                    }
                });
            }
            MatrixCommand::Redact { key, event_id } => {
                let Some(vm) = self.room("Redact", &key) else { return };
                crate::rt::spawn(async move {
                    if let Err(e) = vm.redact(&event_id).await {
                        failed(&out, "Redact", e);
                    }
                });
            }
            MatrixCommand::Retry { key, txn_id } => {
                let Some(vm) = self.room("Retry", &key) else { return };
                crate::rt::spawn(async move {
                    if let Err(e) = vm.retry(&txn_id).await {
                        failed(&out, "Retry", e);
                    }
                });
            }
            MatrixCommand::Typing { key, typing } => {
                let Some(vm) = self.room("Typing", &key) else { return };
                crate::rt::spawn(async move { vm.notify_typing(typing).await });
            }
            MatrixCommand::MarkRead(key) => {
                if let Some(vm) = self.room("MarkRead", &key) {
                    vm.mark_read();
                }
            }
            MatrixCommand::Upload { key, name, mime, bytes } => {
                let Some(vm) = self.room("Upload", &key) else { return };
                let (o2, k2) = (out.clone(), key.clone());
                let progress: Arc<dyn Fn(u32) + Send + Sync> = Arc::new(move |percent| {
                    emit(
                        &o2,
                        MatrixEvent::UploadProgress {
                            key: k2.clone(),
                            percent,
                        },
                    );
                });
                crate::rt::spawn(async move {
                    if let Err(e) = vm.upload(&name, &mime, bytes, Some(progress)).await {
                        failed(&out, "Upload", e);
                    }
                });
            }
            MatrixCommand::MarkAllRead => {
                let Some(live) = &self.live else {
                    return failed(&out, "MarkAllRead", "Signed out.");
                };
                let (client, hub) = (live.client.clone(), live.hub.clone());
                // The list's own unread logic: joined rooms with a count or a highlight.
                let pending: Vec<String> = live
                    .rows
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .filter(|r| !r.is_invite && (r.unread > 0 || r.highlight > 0))
                    .map(|r| r.room_id.clone())
                    .collect();
                crate::rt::spawn(async move {
                    let o = crate::model::mark_all::mark_all_read(client.sdk(), Some(&hub), &pending).await;
                    emit(
                        &out,
                        MatrixEvent::AllMarkedRead {
                            marked: o.marked,
                            failed: o.failed,
                        },
                    );
                });
            }
            MatrixCommand::LoadThreads(room_id) => {
                let Some(live) = &self.live else {
                    return failed(&out, "LoadThreads", "Signed out.");
                };
                let (threads, client) = (live.threads.clone(), live.client.clone());
                crate::rt::spawn(async move {
                    if let Err(e) = threads.load(&room_id).await {
                        failed(&out, "LoadThreads", e);
                    }
                    let Some(room) = room_of(&client, &room_id) else {
                        return failed(&out, "LoadThreads", "That room is not known.");
                    };
                    let list = threads.threads(&room).await;
                    emit(&out, MatrixEvent::Threads { room_id, threads: list });
                });
            }
            c @ (MatrixCommand::AcceptInvite { .. }
            | MatrixCommand::DeclineInvite(_)
            | MatrixCommand::StartChat(_)
            | MatrixCommand::OpenDm(_)
            | MatrixCommand::CreateGroup { .. }
            | MatrixCommand::JoinRoom(_)
            | MatrixCommand::SearchUsers(_)
            | MatrixCommand::LoadMembers(_)
            | MatrixCommand::Invite { .. }
            | MatrixCommand::Leave(_)
            | MatrixCommand::LoadRoomMeta(_)
            | MatrixCommand::SetAvatar(_)) => self.manage(c),
            MatrixCommand::FetchImage { key, content } => {
                let Some(media) = self.media("FetchImage") else { return };
                crate::rt::spawn(async move {
                    let result = media.image(&content).await.map(Media::Image).map_err(|e| e.to_string());
                    emit(&out, MatrixEvent::Media { key, result });
                });
            }
            MatrixCommand::FetchFile { key, content } => {
                let Some(media) = self.media("FetchFile") else { return };
                crate::rt::spawn(async move {
                    let result = media.file(&content).await.map(Media::Bytes).map_err(|e| e.to_string());
                    emit(&out, MatrixEvent::Media { key, result });
                });
            }
            MatrixCommand::FetchAvatar { mxc, px } => {
                let Some(media) = self.media("FetchAvatar") else { return };
                crate::rt::spawn(async move {
                    let result = match media.avatar(&mxc, px).await {
                        Ok(bytes) => crate::rt::blocking(move || crate::media::decode_picture(&bytes))
                            .await
                            .ok()
                            .flatten()
                            .map(|img| Media::Image(Arc::new(img)))
                            .ok_or_else(|| "That picture could not be read.".to_owned()),
                        Err(e) => Err(e.to_string()),
                    };
                    emit(&out, MatrixEvent::Media { key: mxc, result });
                });
            }
        }
    }

    fn ops(&self) -> Option<Ops> {
        self.live.as_ref().map(|l| Ops::new(l.client.clone()))
    }

    /// The room-management commands: each answers with its own event, `Signed out.` included, so a
    /// host's busy flag always clears.
    fn manage(&mut self, c: MatrixCommand) {
        const SIGNED_OUT: &str = "Signed out.";
        let out = self.out.clone();
        let ops = self.ops();
        let own_avatar = self.live.as_ref().map(|l| l.own_avatar.clone());
        match c {
            MatrixCommand::AcceptInvite {
                room_id,
                inviter,
                is_direct,
            } => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.accept_invite(&room_id, &inviter, is_direct).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(
                        &out,
                        MatrixEvent::InviteAnswered {
                            room_id,
                            accepted: true,
                            result,
                        },
                    );
                });
            }
            MatrixCommand::DeclineInvite(room_id) => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.decline_invite(&room_id).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(
                        &out,
                        MatrixEvent::InviteAnswered {
                            room_id,
                            accepted: false,
                            result,
                        },
                    );
                });
            }
            MatrixCommand::StartChat(user) => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.start_chat(&user).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(
                        &out,
                        MatrixEvent::RoomReady {
                            via: RoomVia::Chat(user),
                            result,
                        },
                    );
                });
            }
            MatrixCommand::OpenDm(user) => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.open_dm(&user).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(
                        &out,
                        MatrixEvent::RoomReady {
                            via: RoomVia::Dm(user),
                            result,
                        },
                    );
                });
            }
            MatrixCommand::CreateGroup { name, public, alias } => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.create_group(&name, public, alias.as_deref()).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(
                        &out,
                        MatrixEvent::RoomReady {
                            via: RoomVia::Group,
                            result,
                        },
                    );
                });
            }
            MatrixCommand::JoinRoom(input) => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.join(&input).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(
                        &out,
                        MatrixEvent::RoomReady {
                            via: RoomVia::Join,
                            result,
                        },
                    );
                });
            }
            MatrixCommand::SearchUsers(term) => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.search_users(&term).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(&out, MatrixEvent::UserSearch { term, result });
                });
            }
            MatrixCommand::LoadMembers(room_id) => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.members(&room_id).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(&out, MatrixEvent::Members { room_id, result });
                });
            }
            MatrixCommand::Invite { room_id, user_id } => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.invite(&room_id, &user_id).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(
                        &out,
                        MatrixEvent::Invited {
                            room_id,
                            user_id,
                            result,
                        },
                    );
                });
            }
            MatrixCommand::Leave(room_id) => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.leave(&room_id).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    emit(&out, MatrixEvent::Left { room_id, result });
                });
            }
            MatrixCommand::LoadRoomMeta(room_id) => {
                let meta = ops.and_then(|o| o.room_meta(&room_id));
                emit(&out, MatrixEvent::RoomMeta { room_id, meta });
            }
            MatrixCommand::SetAvatar(bytes) => {
                crate::rt::spawn(async move {
                    let result = match ops {
                        Some(o) => o.set_avatar(bytes).await,
                        None => Err(SIGNED_OUT.to_owned()),
                    };
                    if let (Ok(mxc), Some(own)) = (&result, own_avatar) {
                        own.set(mxc);
                        emit(&out, MatrixEvent::OwnAvatar(Some(mxc.clone())));
                    }
                    emit(&out, MatrixEvent::AvatarSet(result));
                });
            }
            _ => {}
        }
    }

    fn media(&self, command: &'static str) -> Option<MediaCache> {
        let m = self.live.as_ref().map(|l| l.media.clone());
        if m.is_none() {
            failed(&self.out, command, "Signed out.");
        }
        m
    }

    fn open(&mut self, key: RoomKey) {
        let Some(live) = &self.live else {
            return failed(&self.out, "Open", "Signed out.");
        };
        if self.rooms.contains_key(&key) {
            // Re-send the current state so a host that lost it can rebuild the view.
            if let Some(r) = self.rooms.get(&key) {
                emit(
                    &self.out,
                    MatrixEvent::Timeline {
                        key: key.clone(),
                        diffs: vec![Diff::Reset(r.vm.rows())],
                    },
                );
                pagination(&self.out, &key, &r.vm);
            }
            return;
        }
        let client = live.client.clone();
        let hub = live.hub.clone();
        let media = live.media.clone();
        let send_typing = self.session.prefs().send_typing;
        let out = self.out.clone();
        // Opening awaits the SDK; the room becomes addressable once its task hands it back through
        // `opened_tx` (until then commands to it fail with "not open"). A second `Open` meanwhile
        // opens a second view and the later one wins, which is harmless.
        let ready_tx = self.opened_tx.clone();
        let generation = self.generation;
        let k = key.clone();
        crate::rt::spawn(async move {
            let vm = match &k.thread {
                None => RoomVm::open(&client, &k.room_id).await,
                Some(root) => RoomVm::open_thread(&client, &k.room_id, root).await,
            };
            let vm = match vm {
                Ok(vm) => vm,
                Err(e) => return failed(&out, "Open", e),
            };
            vm.set_counts(hub);
            vm.set_media_cache(Arc::new(media));
            vm.set_send_typing(send_typing);
            let mut tasks = Vec::new();
            let mut timeline = vm.timeline();
            let (o, kk) = (out.clone(), k.clone());
            tasks.push(crate::rt::spawn(async move {
                while let Some(diffs) = timeline.recv().await {
                    emit(&o, MatrixEvent::Timeline { key: kk.clone(), diffs });
                }
            }));
            let mut typing = vm.typing();
            let (o, kk) = (out.clone(), k.clone());
            tasks.push(crate::rt::spawn(async move {
                while let Some(names) = typing.recv().await {
                    emit(&o, MatrixEvent::Typing { key: kk.clone(), names });
                }
            }));
            let mut people = vm.people_stream();
            let (o, kk) = (out.clone(), k.clone());
            tasks.push(crate::rt::spawn(async move {
                // Both every time: an `Open` of a room that is already open rebuilds the host's view
                // from what arrives next, and a picture held back as "unchanged" would never come.
                while let Some(p) = people.recv().await {
                    emit(
                        &o,
                        MatrixEvent::Readers {
                            key: kk.clone(),
                            readers: p.readers,
                        },
                    );
                    emit(
                        &o,
                        MatrixEvent::Avatars {
                            key: kk.clone(),
                            avatars: p.avatars,
                        },
                    );
                }
            }));
            let first = vm.clone();
            let (o, kk) = (out.clone(), k.clone());
            tasks.push(crate::rt::spawn(async move {
                first.load_first_page_if_short().await;
                pagination(&o, &kk, &first);
            }));
            let _ = ready_tx.send((generation, k, OpenRoom { vm, tasks }));
        });
    }

    fn opened(&mut self, generation: u64, key: RoomKey, room: OpenRoom) {
        if generation != self.generation || self.live.is_none() {
            // Opened for a client that is gone.
            for t in room.tasks {
                t.abort();
            }
            return;
        }
        if let Some(old) = self.rooms.insert(key, room) {
            for t in old.tasks {
                t.abort();
            }
        }
    }
}

fn pagination(out: &Out, key: &RoomKey, vm: &RoomVm) {
    let (loading, hit_start, error) = vm.pagination();
    emit(
        out,
        MatrixEvent::Pagination {
            key: key.clone(),
            loading,
            hit_start,
            error,
        },
    );
}

fn room_of(client: &MatrixClient, room_id: &str) -> Option<matrix_sdk::Room> {
    let id = matrix_sdk::ruma::RoomId::parse(room_id).ok()?;
    client.sdk().get_room(&id)
}

/// Both halves are Bevy resources on every target (`Resource: Send + Sync`), so this must keep
/// compiling for native and wasm32 alike.
#[allow(dead_code)]
fn halves_are_resources() {
    fn resource<T: Send + Sync + 'static>() {}
    resource::<MatrixService>();
    resource::<MatrixEvents>();
    resource::<MatrixCommand>();
    resource::<MatrixEvent>();
}
