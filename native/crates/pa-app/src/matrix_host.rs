//! The Matrix client (MATRIX-*): the session of `pa-matrix-session`, the room models of
//! `pa-matrix-model` and the panel of `pa-matrix-ui` in the left dock, hosted by the application.
//!
//! `pa-matrix-session` owns the login, the store and the sync; `pa-matrix-model` the room list and
//! the timelines; `pa-matrix-ui` the panel, which is a pure view that returns intents. This file is
//! the one place that executes them: the session calls, the room model calls (send, reply, edit,
//! react, redact, paginate, read), the homeserver operations behind the panel's other views
//! ([`pa_matrix_ui::ops::Ops`]), and the answers that go back into the panel.
//!
//! What this build does and does not do is recorded in `native/docs/OPEN.md` (DEV-APP-22): the
//! encryption views' calls and attachments are executed, pictures and avatars are not yet drawn
//! (the panel shows initials), and a hosted homeserver has not been available to run any of it
//! against; the session and the model have been tested against matrix-sdk's mock server by their
//! own crates.
//!
//! Without the `matrix` feature the same entry points exist and do nothing.

use crate::window::App;

#[cfg(feature = "matrix")]
mod real {
    use super::*;
    use std::sync::Arc;

    use pa_matrix_model::{Diff, EventVm, MediaCache, RoomList, RoomRowVm, RoomVm};

    use crate::matrix_media::MediaHost;
    use crate::matrix_pictures::{self as pics, Combined, PanelPictures, Pictures};
    use pa_matrix_session::error::Surface;
    use pa_matrix_session::{
        ConnStatus, MatrixSession, SessionHandle, SessionServices, SessionSignal, StorePaths,
    };
    use pa_matrix_ui::ops::{DirectoryHit, Ops, RoomMeta};

    /// The typing strip's text (MATRIX-54): "A is typing…", "A and B are typing…", "n people…".
    pub(super) fn typing_strip_text(names: &[String]) -> Option<String> {
        pa_matrix_model::content::typing_line(names)
    }

    /// The model's readers as the timeline's gutter takes them (MATRIX-52).
    pub(super) fn readers_to_feed(
        map: std::collections::HashMap<String, Vec<pa_matrix_model::ReaderVm>>,
    ) -> std::collections::HashMap<String, Vec<pa_matrix_timeline::Reader>> {
        map.into_iter()
            .map(|(id, list)| {
                let list = list
                    .into_iter()
                    .map(|r| pa_matrix_timeline::Reader {
                        user_id: r.user_id,
                        display_name: r.display_name,
                        avatar_mxc: r.avatar_mxc,
                    })
                    .collect();
                (id, list)
            })
            .collect()
    }

    #[cfg(test)]
    mod attention_tests {
        use super::MatrixHost;

        #[test]
        fn matrix_90_attention_reaches_the_session_and_only_on_change() {
            let mut h = MatrixHost {
                open: true,
                ..MatrixHost::default()
            };
            h.panel.set_docked(true);
            let a = h.attention_update(true).expect("first sync sends");
            assert!(a.panel_open && a.app_focused);
            assert!(h.attention_update(true).is_none());
            let b = h.attention_update(false).expect("focus loss sends");
            assert!(!b.app_focused);
            h.open = false;
            h.panel.set_docked(false);
            assert!(
                !h.attention_update(false)
                    .expect("panel close sends")
                    .panel_open
            );
        }
    }

    #[cfg(test)]
    mod readers_tests {
        use super::readers_to_feed;
        use pa_matrix_model::ReaderVm;

        #[test]
        fn the_model_readers_reach_the_gutter_feed() {
            let mut m = std::collections::HashMap::new();
            m.insert(
                "$1".to_owned(),
                vec![ReaderVm {
                    user_id: "@a:x".into(),
                    display_name: "A".into(),
                    avatar_mxc: Some("mxc://x/1".into()),
                }],
            );
            let f = readers_to_feed(m);
            let r = &f["$1"][0];
            assert_eq!((r.user_id.as_str(), r.display_name.as_str()), ("@a:x", "A"));
            assert_eq!(r.avatar_mxc.as_deref(), Some("mxc://x/1"));
        }
    }

    #[cfg(test)]
    mod typing_tests {
        use super::typing_strip_text;

        fn n(v: &[&str]) -> Vec<String> {
            v.iter().map(|s| s.to_string()).collect()
        }

        #[test]
        fn typing_strip_reads_as_a_sentence() {
            assert_eq!(typing_strip_text(&[]), None);
            assert_eq!(
                typing_strip_text(&n(&["Alice"])).as_deref(),
                Some("Alice is typing…")
            );
            assert_eq!(
                typing_strip_text(&n(&["Alice", "Bob"])).as_deref(),
                Some("Alice and Bob are typing…")
            );
            assert_eq!(
                typing_strip_text(&n(&["A", "B", "C"])).as_deref(),
                Some("3 people are typing…")
            );
        }
    }
    use pa_matrix_ui::{Intent as PanelIntent, MatrixPanel, PanelEnv};

    /// What a picture or a file says when no session cache exists (signed out).
    const NO_MEDIA: &str = "Signed out.";

    use crate::hooks::Answer;
    use crate::matrix_encryption::{self as enc, EncAnswer};
    use crate::session::AppEvent;

    /// What the Matrix workers say to the main thread.
    pub enum MatrixAnswer {
        /// A session signal.
        Signal(SessionSignal),
        /// The room list changed.
        Rooms(Vec<RoomRowVm>),
        /// A room (or thread) model finished opening for the open generation.
        Opened {
            /// The generation of the open request.
            generation: u64,
            /// The model, or the text to show.
            result: Result<Arc<RoomVm>, String>,
        },
        /// Timeline rows changed.
        Diffs(u64, Vec<Diff<EventVm>>),
        /// The pagination state changed.
        Pagination(u64, bool, bool, String),
        /// The typing strip.
        Typing(u64, Option<String>),
        /// Who has read what in the open room (MATRIX-52).
        Readers(
            u64,
            std::collections::HashMap<String, Vec<pa_matrix_model::ReaderVm>>,
        ),
        /// `user id -> mxc` of the open room's members (MATRIX-44): the pictures beside messages.
        Avatars(u64, std::collections::HashMap<String, String>),
        /// What a paste into the message box held, read off the main thread: the files to offer
        /// (only the first is sent), or the text for a toast.
        Pasted(
            u64,
            Result<Vec<pa_matrix_timeline::attach::PickedFile>, String>,
        ),
        /// The login call ended (`Err` is the text for the login view).
        LoginDone(Result<(), String>),
        /// Discovery answered.
        Discovered(Result<Option<String>, String>),
        /// A homeserver operation of a panel view ended.
        Op(Box<OpAnswer>),
        /// A text for the panel's toast.
        Toast(String),
        /// An avatar thumbnail ended: its key and the decoded picture (MATRIX-44).
        Avatar(String, Result<pa_media::RgbaImage, String>),
        /// The own picture resolved (`None`: no source has one yet).
        OwnMxc(Option<String>),
        /// The profile picture upload ended: the new `mxc://` address (MATRIX-78).
        OwnPicture(Result<String, String>),
        /// The window must be attended (the notification pipeline asked).
        Attention,
        /// The encryption page's calls answered.
        Enc(Box<EncAnswer>),
        /// The set-up of recovery needs the account password: a dialog, then the answer goes
        /// into the sender.
        AskPassword(tokio::sync::oneshot::Sender<Option<String>>),
        /// A picture row's download ended (generation, media key).
        Picture(u64, String, Result<Arc<pa_media::RgbaImage>, String>),
        /// A file chip's download ended (generation, media key, file name, play, bytes).
        File(u64, String, String, bool, Result<Arc<Vec<u8>>, String>),
        /// The original bytes of a picture, to be saved under its name.
        SavePicture(String, Result<Arc<Vec<u8>>, String>),
        /// The pixels of a picture to put on the clipboard.
        CopyPicture(Result<Arc<pa_media::RgbaImage>, String>),
        /// Upload progress in percent (generation, file name, percent).
        UploadProgress(u64, String, u32),
        /// The upload and the send ended (`Some` is the line for the composer's status).
        UploadDone(Option<String>),
        /// The threads of a room, for the open generation (MATRIX-82): room, list, the words of a
        /// failed fetch (empty when it worked).
        Threads(u64, String, Vec<pa_matrix_model::ThreadInfoVm>, String),
        /// `Start fresh` ended (MATRIX-19): whether the namespace generation was bumped.
        FreshStarted(bool),
    }

    impl std::fmt::Debug for MatrixAnswer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("MatrixAnswer")
        }
    }

    /// The answers of the operations behind the panel's views.
    pub enum OpAnswer {
        /// Members of a room.
        Members(String, Result<Vec<pa_matrix_ui::members::MemberVm>, String>),
        /// An invitation sent.
        Invited(String, Result<(), String>),
        /// A room left.
        Left(Result<(), String>),
        /// An invitation answered.
        InviteAnswered(String, bool, Result<(), String>),
        /// The directory search.
        Directory(u64, Result<Vec<DirectoryHit>, String>),
        /// A chat started.
        ChatStarted(Result<String, String>),
        /// A group created.
        GroupCreated(Result<String, String>),
        /// A room joined.
        Joined(Result<String, String>),
        /// "Read all" finished: how many rooms stayed unread.
        ReadAllDone(u32),
        /// The info view's facts.
        Meta(String, Option<RoomMeta>),
    }

    /// Starts a thumbnail download: key, `mxc://` address, thumbnail side.
    type AvatarRequest = Box<dyn Fn(String, String, Option<u32>)>;

    /// The Matrix state of the application.
    pub struct MatrixHost {
        pub(crate) session: Option<SessionHandle>,
        /// The account the session runs under.
        identity: Option<String>,
        /// The panel.
        pub panel: MatrixPanel,
        /// The left dock is open.
        pub open: bool,
        vm: Option<Arc<RoomVm>>,
        generation: u64,
        /// A room the panel asked for while no client existed; opened when the session is ready.
        /// The panel does not ask before it is signed in, so this is the net under that rule: a
        /// request that is dropped leaves a room that reads `No messages yet` for good.
        pub(crate) pending_open: Option<(String, Option<String>)>,
        ops: Option<Ops>,
        /// The session's counts hub, which "Read all" updates alongside the room list.
        counts: Option<Arc<pa_matrix_model::CountsHub>>,
        /// The account the room says the viewer is, before a session runs under it.
        known: Option<String>,
        leave_pending: Option<(String, pa_kit::dialogs::Outcome)>,
        redact_pending: Option<(String, pa_kit::dialogs::Outcome)>,
        signout_pending: Option<pa_kit::dialogs::Outcome>,
        /// The chosen key file's bytes (the page shows its name).
        key_file: Option<Vec<u8>>,
        /// The password dialog of `Set up recovery` and where its answer goes.
        password_pending: Option<(
            pa_kit::dialogs::Outcome,
            tokio::sync::oneshot::Sender<Option<String>>,
        )>,
        /// The pictures and file chips of the open room (MATRIX-74..77).
        pub(crate) media: MediaHost,
        /// The session's download cache; uploads are pre-seeded into it.
        pub(crate) cache: Option<Arc<MediaCache>>,
        /// The `Send this file?` dialogs' answers: (attachment id, sent).
        pub(crate) attach_answers: Arc<std::sync::Mutex<Vec<(u64, bool)>>>,
        /// Avatar thumbnails as textures (MATRIX-44, MATRIX-46).
        pictures: Pictures,
        /// `user id -> mxc` the OPEN room knows for its members: whose picture stands beside a
        /// message. Room-scoped like the original's `memberAvatarMxc`, so it is emptied with the
        /// room.
        pub(crate) sender_mxc: std::collections::HashMap<String, String>,
        /// Our own picture's address, once known.
        pub(crate) own_mxc: Option<String>,
        own_avatar: Arc<pa_matrix_model::OwnAvatar>,
        /// A resolve of the own picture is in flight.
        own_resolving: bool,
        /// The threads lists of this session (MATRIX-82).
        threads: Option<pa_matrix_model::ThreadsVm>,
        /// The attention last handed to the session (MATRIX-90); sent again only on a change.
        sent_attention: Option<pa_matrix_session::notify::Attention>,
        /// The window's width as it was last dragged or read from the prefs (`pa-mx-win-w`), so
        /// closing and reopening keeps it and so does a restart.
        pub(crate) width: Option<f32>,
        /// A dragged width that is not written yet (the grip is still held).
        width_unsaved: bool,
        /// Where the session's token is kept, when it is not the OS keyring (tests: the real
        /// keyring belongs to the person at the machine).
        pub(crate) secrets: Option<Arc<dyn pa_platform::SecretStore>>,
    }

    impl Default for MatrixHost {
        fn default() -> MatrixHost {
            MatrixHost {
                session: None,
                identity: None,
                panel: MatrixPanel::new(),
                open: false,
                vm: None,
                generation: 0,
                pending_open: None,
                ops: None,
                counts: None,
                known: None,
                leave_pending: None,
                redact_pending: None,
                signout_pending: None,
                key_file: None,
                password_pending: None,
                media: MediaHost::default(),
                cache: None,
                attach_answers: Arc::default(),
                pictures: Pictures::default(),
                sender_mxc: std::collections::HashMap::new(),
                own_mxc: None,
                own_avatar: pa_matrix_model::OwnAvatar::new(),
                own_resolving: false,
                threads: None,
                sent_attention: None,
                width: None,
                width_unsaved: false,
                secrets: None,
            }
        }
    }

    impl MatrixHost {
        /// MATRIX-90: what the reader attends to, when it differs from what the session was last
        /// told (panel open, app focused and visible, the room on screen). `None` = unchanged.
        pub(crate) fn attention_update(
            &mut self,
            app_focused: bool,
        ) -> Option<pa_matrix_session::notify::Attention> {
            let mut a = self.panel.attention(app_focused);
            a.panel_open = a.panel_open && self.open;
            if self.sent_attention.as_ref() == Some(&a) {
                return None;
            }
            self.sent_attention = Some(a.clone());
            Some(a)
        }

        /// A host with no session.
        pub fn new() -> MatrixHost {
            MatrixHost::default()
        }

        /// The session is up and a client exists.
        pub fn ready(&self) -> bool {
            self.session.as_ref().is_some_and(|s| s.client().is_some())
        }

        /// The generation of the open room request: an answer for an older one is dropped.
        #[cfg(test)]
        pub(crate) fn generation(&self) -> u64 {
            self.generation
        }

        /// Unread messages plus invitations (the badge).
        pub fn unread(&self) -> u32 {
            self.panel.unread()
        }
    }

    /// The prefs key of the Matrix window's width, as the original's `localStorage` named it.
    const MX_WIN_W: &str = "pa-mx-win-w";

    /// A stored window width (`"512px"`; the original wrote the bare number): positive and
    /// finite, or nothing. The dock clamps it to the window when it is drawn.
    pub(crate) fn stored_dock_width(text: Option<&str>) -> Option<f32> {
        let t = text?.trim();
        t.strip_suffix("px")
            .unwrap_or(t)
            .parse::<f32>()
            .ok()
            .filter(|w| w.is_finite() && *w > 0.0)
    }

    impl App {
        /// The viewer's account became known (a join succeeded): the session starts under it, once.
        pub(crate) fn matrix_identity(&mut self, user_id: &str) {
            if user_id.is_empty() {
                return;
            }
            self.matrix.known = Some(user_id.to_owned());
            // The button is usable as soon as an account is known: pressing it is how a first-time
            // user reaches the sign-in, so it cannot wait for a session that only the press starts.
            self.menus.bar.matrix_ready = true;
            if self.matrix.identity.as_deref() == Some(user_id) {
                return;
            }
            // MATRIX-03: nothing Matrix starts before there is a stored session, or until the person
            // opens the panel to sign in. A viewer who never uses Matrix pays for none of it (the
            // idle budget), and one who does is synced and notified with the panel closed.
            if self.matrix.session.is_none() && !self.matrix.open {
                let paths = StorePaths {
                    dir: self.paths.data_dir.join("matrix"),
                };
                if MatrixSession::stored_identity(&paths, self.matrix_secrets()).is_none() {
                    return;
                }
            }
            if let Some(s) = self.matrix.session.clone() {
                let id = user_id.to_owned();
                self.rt.spawn(async move { s.set_identity(&id).await });
                self.matrix.identity = Some(user_id.to_owned());
                return;
            }
            self.matrix_begin(user_id);
        }

        /// The session's secret store: the OS keyring.
        fn matrix_secrets(&self) -> Arc<dyn pa_platform::SecretStore> {
            self.matrix
                .secrets
                .clone()
                .unwrap_or_else(|| Arc::new(pa_platform::KeyringSecretStore::new()))
        }

        /// MATRIX-02: Matrix does not wait for the game server. At launch the one login stored on
        /// this device starts its session, so the rooms, the unread count and the notifications
        /// are there while the server is down or still answering; when the server says who the
        /// viewer is, [`matrix_identity`](Self::matrix_identity) keeps the session if it is the
        /// same account and restarts it under the right one if not. With no stored login, or with
        /// more than one, nothing starts here.
        ///
        /// It used to start only from the room's `viewerIdentity`, so a server that answered 502
        /// took Matrix down with it, which is a homeserver the game server has no part in.
        pub(crate) fn matrix_start_stored(&mut self) {
            if self.matrix.session.is_some() {
                return;
            }
            let paths = StorePaths {
                dir: self.paths.data_dir.join("matrix"),
            };
            if let Some(id) = MatrixSession::stored_identity(&paths, self.matrix_secrets()) {
                self.matrix_begin(&id);
            }
        }

        /// Starts the session under `user_id` and puts the window back the way it was left.
        fn matrix_begin(&mut self, user_id: &str) {
            let auto_start = !self.matrix.open;
            // Only the TLS settings are taken from it, so with no server chosen yet any origin
            // does.
            let Some(http) = self.http().or_else(|| self.tls_only_http()) else {
                return;
            };
            let services = SessionServices {
                secrets: self.matrix_secrets(),
                notifier: Arc::new(pa_platform::DesktopNotifier::new()),
                attention: {
                    let out = self.out.clone();
                    Arc::new(move || {
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Attention)));
                    })
                },
            };
            let paths = StorePaths {
                dir: self.paths.data_dir.join("matrix"),
            };
            let (handle, mut rx) =
                MatrixSession::start_on(self.rt.handle().clone(), user_id, paths, &http, services);
            let out = self.out.clone();
            self.rt.spawn(async move {
                while let Some(sig) = rx.recv().await {
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Signal(sig))));
                }
            });
            self.matrix.identity = Some(user_id.to_owned());
            self.matrix.session = Some(handle);
            // MATRIX-03: the dock was open when the app last ran, so it comes back open.
            if auto_start
                && self
                    .matrix
                    .session
                    .as_ref()
                    .is_some_and(|s| s.window_was_open())
            {
                self.matrix.open = true;
                self.matrix.panel.set_docked(true);
                if let Some(r) = &mut self.win {
                    r.ui_dirty = true;
                }
            }
            if let Some(text) = self.prefs.get_str("pa-mx-view") {
                let snap = pa_matrix_ui::nav::snapshot_from_json(text);
                self.matrix.panel.restore_nav(&snap);
            }
        }

        /// Looks at who the room says the viewer is (called every wake cycle; cheap): the session
        /// starts the first time an account is known and follows a change.
        pub(crate) fn matrix_follow_identity(&mut self) {
            let id = self.win.as_ref().and_then(|r| {
                r.engine
                    .world
                    .scene
                    .view()
                    .identity
                    .as_ref()
                    .map(|i| i.user_id.clone())
            });
            if let Some(id) = id {
                self.matrix_identity(&id);
            }
        }

        /// Tells the session what the reader attends to, so notifications are suppressed while
        /// the panel shows that room in a focused window (MATRIX-90). Called every wake cycle.
        pub(crate) fn matrix_sync_attention(&mut self, app_focused: bool) {
            if let Some(a) = self.matrix.attention_update(app_focused)
                && let Some(s) = &self.matrix.session
            {
                s.set_attention(a);
            }
        }

        /// The top bar's `Matrix` button, `/matrix` and a Matrix link: shows or hides the dock.
        pub(crate) fn matrix_toggle(&mut self, dm: Option<&str>) {
            if dm.is_some() || !self.matrix.open {
                // Opening the panel starts the session if a stored login did not.
                self.matrix.open = true;
                if let Some(id) = self.matrix.known.clone() {
                    self.matrix_identity(&id);
                }
                self.matrix.open = false;
            }
            if let Some(mxid) = dm {
                self.matrix.open = true;
                let i = self.matrix.panel.open_dm(mxid);
                self.run_matrix_intents(i);
            } else {
                self.matrix.open = !self.matrix.open;
            }
            self.matrix.panel.set_docked(self.matrix.open);
            if let Some(s) = &self.matrix.session {
                s.set_window_open(self.matrix.open);
            }
            if let Some(r) = &mut self.win {
                r.ui_dirty = true;
            }
        }

        /// Quit: the sync stops cleanly.
        pub(crate) fn matrix_shutdown(&mut self) {
            // A quit while the grip is held still keeps the width.
            self.matrix_save_width();
            if let Some(s) = self.matrix.session.take() {
                self.rt.block_on(async {
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(2), s.shutdown()).await;
                });
            }
        }

        /// An answer of a Matrix worker.
        pub(crate) fn on_matrix_answer(&mut self, a: MatrixAnswer) {
            // The Matrix models start their tasks with `tokio::spawn` (the room list, a room's
            // typing stream, marking a room read), which needs the runtime's context on the
            // calling thread, and this runs on the main thread.
            let rt = self.rt.handle().clone();
            let _in_runtime = rt.enter();
            match a {
                MatrixAnswer::Signal(s) => self.on_matrix_signal(s),
                MatrixAnswer::Rooms(rows) => {
                    if self.matrix.own_mxc.is_none() {
                        self.resolve_own_avatar();
                    }
                    let i = self.matrix.panel.set_rooms(rows);
                    self.run_matrix_intents(i);
                }
                MatrixAnswer::Opened { generation, result } => {
                    if generation != self.matrix.generation {
                        return;
                    }
                    match result {
                        Ok(vm) => self.matrix_attach_vm(vm),
                        Err(e) => self.matrix.panel.toast(&e),
                    }
                }
                MatrixAnswer::Diffs(g, diffs) => {
                    if g == self.matrix.generation {
                        self.matrix.panel.timeline_mut().apply(&diffs);
                    }
                }
                MatrixAnswer::Pagination(g, loading, at_start, error) => {
                    if g == self.matrix.generation {
                        let f = self.matrix.panel.feed_mut();
                        f.loading = loading;
                        f.at_start = at_start;
                        f.error = error;
                    }
                }
                MatrixAnswer::Typing(g, text) => {
                    if g == self.matrix.generation {
                        self.matrix.panel.feed_mut().typing = text;
                    }
                }
                MatrixAnswer::Readers(g, map) => {
                    if g == self.matrix.generation {
                        self.matrix.panel.feed_mut().receipts = readers_to_feed(map);
                    }
                }
                MatrixAnswer::Avatars(g, map) => {
                    if g == self.matrix.generation {
                        self.matrix.sender_mxc = map;
                    }
                }
                MatrixAnswer::Pasted(g, r) => {
                    // The room it was pasted into is still the open one.
                    if g != self.matrix.generation {
                        return;
                    }
                    match r {
                        Ok(files) => {
                            let more = self.matrix.panel.composer_mut().offer_files(files);
                            for i in more {
                                self.run_matrix_timeline_intent(i);
                            }
                        }
                        Err(e) => self.matrix.panel.toast(&e),
                    }
                }
                MatrixAnswer::LoginDone(r) => {
                    self.matrix.panel.login.busy = false;
                    if let Err(e) = r {
                        self.matrix.panel.login.error = Some(e);
                    }
                }
                MatrixAnswer::Discovered(r) => {
                    if let Ok(hint) = r {
                        self.matrix.panel.login.hint = hint;
                    }
                }
                MatrixAnswer::Op(o) => self.on_matrix_op(*o),
                MatrixAnswer::Toast(t) => self.matrix.panel.toast(&t),
                MatrixAnswer::Avatar(key, r) => self.matrix.pictures.finish(&key, r),
                MatrixAnswer::OwnMxc(m) => {
                    self.matrix.own_resolving = false;
                    if m.is_some() {
                        self.matrix.own_mxc = m;
                    }
                }
                MatrixAnswer::OwnPicture(r) => match r {
                    Ok(mxc) => {
                        self.matrix.own_avatar.set(&mxc);
                        self.matrix.own_mxc = Some(mxc);
                        self.matrix.panel.profile_picture_done(Ok(()));
                    }
                    Err(e) => self.matrix.panel.profile_picture_done(Err(e)),
                },
                MatrixAnswer::Attention => {
                    pa_matrix_ui::request_attention(&mut self.platform);
                }
                MatrixAnswer::Enc(a) => self.on_encryption_answer(*a),
                MatrixAnswer::AskPassword(tx) => {
                    let o = pa_kit::dialogs::outcome();
                    self.modals
                        .push(pa_matrix_session::views::recovery_password_prompt(
                            o.clone(),
                        ));
                    self.matrix.password_pending = Some((o, tx));
                }
                MatrixAnswer::Picture(g, key, r) => {
                    if g == self.matrix.generation {
                        self.matrix.media.picture_done(&key, r);
                    }
                }
                MatrixAnswer::File(g, key, name, _play, r) => {
                    if g == self.matrix.generation {
                        self.matrix.media.file_done(&key, r.as_ref().err().cloned());
                    }
                    match r {
                        // Playing needs a player this build does not have (DEV-APP-23): the video
                        // is saved like any file.
                        Ok(bytes) => self.matrix_save_bytes(&name, bytes),
                        Err(e) => self.matrix.panel.toast(&e),
                    }
                }
                MatrixAnswer::SavePicture(name, r) => match r {
                    Ok(bytes) => self.matrix_save_bytes(&name, bytes),
                    Err(e) => self.matrix.panel.toast(&e),
                },
                MatrixAnswer::CopyPicture(r) => {
                    let ok = match r {
                        Ok(img) => {
                            let ci = egui::ColorImage::from_rgba_unmultiplied(
                                [img.width as usize, img.height as usize],
                                &img.pixels,
                            );
                            if let Some(run) = &self.win {
                                run.layer.ctx.copy_image(ci);
                                true
                            } else {
                                false
                            }
                        }
                        Err(_) => false,
                    };
                    self.matrix
                        .panel
                        .timeline_mut()
                        .copy_result(ok, now_epoch_ms() as f64 / 1000.0);
                }
                MatrixAnswer::UploadProgress(g, name, pct) => {
                    if g == self.matrix.generation {
                        self.matrix.panel.composer_mut().upload_progress(
                            &name,
                            u64::from(pct),
                            100,
                        );
                    }
                }
                MatrixAnswer::UploadDone(err) => {
                    self.matrix
                        .panel
                        .composer_mut()
                        .upload_finished(err.as_deref());
                }
                MatrixAnswer::Threads(g, _room, list, error) => {
                    // A list for a room that is no longer open is dropped.
                    if g == self.matrix.generation {
                        self.matrix.panel.set_threads(list, false, &error);
                    }
                }
                MatrixAnswer::FreshStarted(ok) => {
                    let p = &mut self.matrix.panel;
                    if ok {
                        // The refusal is lifted: the next sign-in derives a new namespace.
                        p.login.refusal = None;
                        p.login.error = None;
                        p.login.busy = false;
                        p.strip.wipe_failed = false;
                    } else {
                        p.toast("Could not start fresh: this device's storage cannot be written.");
                    }
                }
            }
            if let Some(r) = &mut self.win {
                r.ui_dirty = true;
            }
        }

        fn on_matrix_signal(&mut self, s: SessionSignal) {
            let panel = &mut self.matrix.panel;
            match s {
                SessionSignal::SignedOut => {
                    let i = panel.set_signed_in(false);
                    panel.strip.status = ConnStatus::SignedOut;
                    self.matrix.ops = None;
                    self.matrix.counts = None;
                    self.matrix.threads = None;
                    self.matrix.vm = None;
                    self.matrix_drop_media();
                    self.run_matrix_intents(i);
                }
                SessionSignal::Phase(p) => panel.strip.phase = p,
                SessionSignal::Refused(r) => panel.login.refusal = Some(r),
                SessionSignal::Ready { user_id, .. } => {
                    panel.strip.own_mxid = user_id;
                    panel.login.busy = false;
                    if let Some(id) = &self.matrix.identity {
                        panel.encryption.pa_user_id.clone_from(id);
                    }
                    let i = panel.set_signed_in(true);
                    if let Some(c) = self.matrix.session.as_ref().and_then(SessionHandle::client) {
                        self.matrix.ops = Some(Ops::new(c.clone()));
                        if self.matrix.cache.is_none()
                            && let Some(http) = self.http()
                            && let Ok(client) = pa_net::reqwest_client(&http.tls())
                        {
                            self.matrix.cache = Some(Arc::new(MediaCache::for_client(
                                &c,
                                client,
                                pa_matrix_model::media_cache::DEFAULT_CAP_BYTES,
                            )));
                        }
                        let out = self.out.clone();
                        // One counts hub for the room list and the threads lists, so a thread whose
                        // replies are not loaded still shows the server's count (MATRIX-83).
                        let features = self
                            .matrix
                            .session
                            .as_ref()
                            .map(|s| s.server_features())
                            .unwrap_or_default();
                        let hub = pa_matrix_model::CountsHub::new(features);
                        if let Some(http) = self.http()
                            && let Ok(rc) = pa_net::reqwest_client(&http.tls())
                        {
                            self.matrix.threads = Some(
                                pa_matrix_model::ThreadsVm::new(&c, rc, features)
                                    .with_counts(hub.clone()),
                            );
                        }
                        self.matrix.counts = Some(hub.clone());
                        let mut rx = RoomList::subscribe_with(&c, hub);
                        self.rt.spawn(async move {
                            while let Some(rows) = rx.recv().await {
                                out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Rooms(
                                    rows,
                                ))));
                            }
                        });
                        if let Some(s) = &self.matrix.session {
                            self.matrix.panel.set_prefs(s.prefs());
                        }
                    }
                    self.run_matrix_intents(i);
                    if let Some((room, thread)) = self.matrix.pending_open.take() {
                        self.matrix_open_room(room, thread);
                    }
                }
                SessionSignal::Connection { status, .. } => panel.strip.status = status,
                SessionSignal::Warning(w) => panel.strip.warning = w,
                SessionSignal::Crypto(c) => {
                    panel.strip.crypto = c;
                    panel.encryption.crypto = c;
                    self.matrix_refresh_encryption();
                }
                SessionSignal::SecretRequest { has_passphrase } => {
                    panel.secret_request(has_passphrase);
                }
                SessionSignal::Devices => self.matrix_refresh_encryption(),
                SessionSignal::VerificationRequest { .. } => {
                    panel.encryption.verification_note = true;
                }
                SessionSignal::LoggedOut { .. } => {
                    let i = panel.set_signed_in(false);
                    panel.strip.status = ConnStatus::SignedOut;
                    self.matrix.ops = None;
                    self.matrix.counts = None;
                    self.matrix.threads = None;
                    self.matrix.vm = None;
                    self.matrix_drop_media();
                    self.run_matrix_intents(i);
                }
                SessionSignal::WipeFailed => panel.strip.wipe_failed = true,
                SessionSignal::Error(t) => panel.toast(&t),
            }
        }

        /// A room model is open: its streams feed the panel.
        fn matrix_attach_vm(&mut self, vm: Arc<RoomVm>) {
            let g = self.matrix.generation;
            if let Some(cache) = &self.matrix.cache {
                vm.set_media_cache(cache.clone());
            }
            self.matrix.panel.timeline_mut().set_rows(vm.rows());
            let (loading, at_start, error) = vm.pagination();
            let feed = self.matrix.panel.feed_mut();
            feed.loading = loading;
            feed.at_start = at_start;
            feed.error = error;
            let out = self.out.clone();
            let (v, mut rx) = (vm.clone(), vm.timeline());
            self.rt.spawn(async move {
                v.load_first_page_if_short().await;
                while let Some(d) = rx.recv().await {
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Diffs(g, d))));
                    let (l, s, e) = v.pagination();
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Pagination(
                        g, l, s, e,
                    ))));
                }
            });
            let out = self.out.clone();
            let mut typing = vm.typing();
            self.rt.spawn(async move {
                while let Some(names) = typing.recv().await {
                    let text = typing_strip_text(&names);
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Typing(
                        g, text,
                    ))));
                }
            });
            let out = self.out.clone();
            let mut people = vm.people_stream();
            self.rt.spawn(async move {
                // Posted only when they differ: a receipt arrives far more often than a picture
                // changes, and every post is a repaint.
                let mut sent: Option<std::collections::HashMap<String, String>> = None;
                while let Some(p) = people.recv().await {
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Readers(
                        g, p.readers,
                    ))));
                    if sent.as_ref() != Some(&p.avatars) {
                        sent = Some(p.avatars.clone());
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Avatars(
                            g, p.avatars,
                        ))));
                    }
                }
            });
            // The stored `Let others see when I'm typing` reaches the model, whose default is on
            // (MATRIX-54, 93).
            let prefs = self
                .matrix
                .session
                .as_ref()
                .map(|s| s.prefs())
                .unwrap_or_default();
            crate::matrix_threads::apply_typing_pref(Some(&vm), &prefs);
            self.matrix.vm = Some(vm);
        }

        /// The threads list of a room was opened (MATRIX-82): the server's list once per room per
        /// run, merged with the threads the loaded events show.
        fn matrix_load_threads(&mut self, room_id: String) {
            let g = self.matrix.generation;
            let client = self.matrix.session.as_ref().and_then(SessionHandle::client);
            let (Some(t), Some(client)) = (self.matrix.threads.clone(), client) else {
                self.matrix
                    .panel
                    .set_threads(Vec::new(), false, "Matrix is not connected.");
                return;
            };
            let out = self.out.clone();
            self.rt.spawn(async move {
                let o = crate::matrix_threads::load_threads(&t, &client, &room_id).await;
                out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Threads(
                    g, room_id, o.list, o.error,
                ))));
            });
        }

        /// `Load older messages` of the media overview (MATRIX-85, MatrixUI.ts `mediaOlderBtn`):
        /// one more page of the open room, the same request as the timeline's `Load earlier
        /// messages`. The overview is drawn from the loaded rows, so the pictures and files of
        /// the page appear as its rows arrive; `Loading…`, the reached start and an error are the
        /// room's pagination state, which is posted when the page is done (the row stream posts
        /// it only with a change of rows, and a page may bring none).
        fn matrix_load_older_media(&mut self) {
            let Some(vm) = self.matrix.vm.clone() else {
                self.matrix
                    .panel
                    .older_media_loaded("Matrix is not connected.");
                return;
            };
            let (g, out) = (self.matrix.generation, self.out.clone());
            self.matrix.panel.older_media_loaded("");
            let feed = self.matrix.panel.feed_mut();
            feed.loading = true;
            feed.error.clear();
            self.rt.spawn(async move {
                // The error is part of the pagination state read below.
                let _ = vm.paginate_back().await;
                let (l, s, e) = vm.pagination();
                out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Pagination(
                    g, l, s, e,
                ))));
            });
        }

        fn matrix_open_room(&mut self, room_id: String, thread: Option<String>) {
            self.matrix.generation += 1;
            let g = self.matrix.generation;
            if let Some(old) = self.matrix.vm.take() {
                self.rt.spawn(async move { old.close().await });
            }
            self.matrix.panel.timeline_mut().reset();
            self.matrix.sender_mxc.clear();
            self.matrix.media.reset();
            let Some(client) = self.matrix.session.as_ref().and_then(SessionHandle::client) else {
                self.matrix.pending_open = Some((room_id, thread));
                return;
            };
            self.matrix.pending_open = None;
            let out = self.out.clone();
            self.rt.spawn(async move {
                let r = match thread {
                    Some(root) => RoomVm::open_thread(&client, &room_id, &root).await,
                    None => RoomVm::open(&client, &room_id).await,
                };
                let result = r.map(Arc::new).map_err(|e| e.to_string());
                out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Opened {
                    generation: g,
                    result,
                })));
            });
        }

        /// A paste while the message box has the focus (MatrixUI.ts, the textarea's `paste`): a
        /// picture or copied files on the clipboard are offered as an attachment, the first one
        /// only, and the paste is TAKEN, so no text goes into the box. Returns whether it was
        /// taken; with nothing but text on the clipboard it is not, and the text is pasted as
        /// always.
        ///
        /// The clipboard is asked here, on the key press (the answer decides who gets the key).
        /// Turning pixels into a PNG and reading a file happen off the main thread.
        pub(crate) fn matrix_paste_attachment(&mut self) -> bool {
            let Some(ctx) = self.win.as_ref().map(|r| r.layer.ctx.clone()) else {
                return false;
            };
            if !self.matrix.open || !self.matrix.panel.composer_mut().has_focus(&ctx) {
                return false;
            }
            let Ok(Some(what)) = self.platform.clipboard.get_attachment() else {
                return false;
            };
            let (g, out) = (self.matrix.generation, self.out.clone());
            self.rt.spawn_blocking(move || {
                let r = pasted_files(what);
                out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Pasted(g, r))));
            });
            true
        }

        /// The session ended: the download cache refuses what is in flight and the textures go.
        fn matrix_drop_media(&mut self) {
            if let Some(c) = self.matrix.cache.take() {
                c.clear();
            }
            self.matrix.media.reset();
            self.matrix.pictures.clear();
            self.matrix.sender_mxc.clear();
            self.matrix.own_mxc = None;
            self.matrix.own_avatar.clear();
        }

        fn matrix_vm_call<F>(&self, f: F)
        where
            F: FnOnce(Arc<RoomVm>) -> futures_util::future::BoxFuture<'static, Result<(), String>>
                + Send
                + 'static,
        {
            let Some(vm) = self.matrix.vm.clone() else {
                return;
            };
            let out = self.out.clone();
            self.rt.spawn(async move {
                if let Err(e) = f(vm).await {
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Toast(e))));
                }
            });
        }

        fn spawn_op<F, Fut>(&self, f: F)
        where
            F: FnOnce(Ops) -> Fut + Send + 'static,
            Fut: std::future::Future<Output = OpAnswer> + Send + 'static,
        {
            let Some(ops) = self.matrix.ops.clone() else {
                return;
            };
            let out = self.out.clone();
            self.rt.spawn(async move {
                let a = f(ops).await;
                out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Op(
                    Box::new(a),
                ))));
            });
        }

        fn on_matrix_op(&mut self, a: OpAnswer) {
            let p = &mut self.matrix.panel;
            match a {
                OpAnswer::Members(room, r) => p.members_loaded(&room, r),
                OpAnswer::Invited(room, r) => {
                    let i = p.member_invited(&room, r);
                    self.run_matrix_intents(i);
                }
                OpAnswer::Left(r) => p.left_room(r),
                OpAnswer::InviteAnswered(room, accepted, r) => {
                    p.invite_answered(&room, accepted, r);
                }
                OpAnswer::Directory(seq, r) => p.directory_results(seq, r),
                OpAnswer::ChatStarted(r) => p.chat_started(r),
                OpAnswer::GroupCreated(r) => p.group_created(r),
                OpAnswer::Joined(r) => p.join_done(r),
                OpAnswer::ReadAllDone(n) => p.mark_all_read_done(n),
                OpAnswer::Meta(room, m) => p.set_room_meta(&room, m),
            }
        }

        /// Draws the left dock: the Matrix panel. Returns what it asked for.
        pub(crate) fn show_matrix_dock(
            &mut self,
            ctx: &egui::Context,
            dock: &mut pa_kit::Dock,
        ) -> Vec<PanelIntent> {
            if !self.matrix.open {
                dock.left = None;
                return Vec::new();
            }
            // The width the reader gave it: this run's, else the stored one, else the default.
            // It was the default on every start and after every close, since nothing kept it.
            if self.matrix.width.is_none() {
                self.matrix.width = stored_dock_width(self.prefs.get_str(MX_WIN_W));
            }
            dock.left = Some(
                dock.left
                    .or(self.matrix.width)
                    .unwrap_or(pa_kit::MATRIX_DOCK.default_rem * pa_kit::tokens::REM),
            );
            let width_before = dock.left;
            let env_clock = pa_matrix_timeline::fmt::SystemClock::new();
            self.matrix.media.upload_textures(ctx);
            let request = self.avatar_requester();
            let host = Combined {
                media: &self.matrix.media,
                senders: &self.matrix.sender_mxc,
                avatars: PanelPictures {
                    pics: &self.matrix.pictures,
                    ctx,
                    request: request.as_deref(),
                },
            };
            self.matrix.panel.strip.avatar = self
                .matrix
                .own_mxc
                .as_deref()
                .and_then(|m| host.avatars.avatar_texture(m));
            // `.pa-compact` is on below 23 rem, and the window's chrome is the head and body of every
            // docked window; the panel itself takes back the body's padding (`PanelEnv::dock`).
            let compact = dock.left_compact(ctx.content_rect().width());
            let env = PanelEnv {
                now_ms: now_epoch_ms(),
                clock: &env_clock,
                window_visible: true,
                modal_open: self.modals.is_open(),
                host: &host,
                dock: Some(compact),
            };
            let panel = &mut self.matrix.panel;
            let mut out = Vec::new();
            // Its own side only: the right window is the voice host's to draw.
            dock.show_left(ctx, |ui| {
                if pa_kit::dock_panel(ui, pa_matrix_ui::texts::WINDOW_TITLE, compact, |ui| {
                    out = panel.show(ui, &env);
                }) {
                    out.push(PanelIntent::Close);
                }
            });
            // A drag moves the width on every frame it moves and on none after it: remember
            // that it changed, and write it once the grip is let go.
            if dock.left != width_before {
                self.matrix.width = dock.left;
                self.matrix.width_unsaved = true;
            }
            if self.matrix.width_unsaved && !dock.dragging {
                self.matrix_save_width();
            }
            out
        }

        /// Writes a dragged width to the prefs (`pa-mx-win-w`, whole pixels).
        pub(crate) fn matrix_save_width(&mut self) {
            if !std::mem::take(&mut self.matrix.width_unsaved) {
                return;
            }
            if let Some(w) = self.matrix.width {
                self.prefs.set(
                    MX_WIN_W,
                    serde_json::Value::String(format!("{}px", w.round())),
                );
                let _ = self.prefs.save_if_dirty(&self.paths);
            }
        }

        /// Executes what the panel asked for.
        pub(crate) fn run_matrix_intents(&mut self, intents: Vec<PanelIntent>) {
            // The Matrix models start their tasks with `tokio::spawn` (the room list, a room's
            // typing stream, marking a room read), which needs the runtime's context on the
            // calling thread, and this runs on the main thread.
            let rt = self.rt.handle().clone();
            let _in_runtime = rt.enter();
            for i in intents {
                match i {
                    PanelIntent::Kit(k) => self.run_kit(k),
                    PanelIntent::Session(s) => self.run_matrix_session_intent(s),
                    PanelIntent::Timeline(t) => self.run_matrix_timeline_intent(t),
                    PanelIntent::Close => self.matrix_toggle(None),
                    PanelIntent::UnreadChanged(n) => {
                        self.menus.bar.matrix_unread = n;
                        let s = self.shell.set_unread_count(f64::from(n));
                        self.run_shell_intents(s);
                    }
                    PanelIntent::PersistNav(snap) => {
                        self.prefs.set(
                            "pa-mx-view",
                            serde_json::Value::String(pa_matrix_ui::nav::snapshot_json(&snap)),
                        );
                        let _ = self.prefs.save_if_dirty(&self.paths);
                    }
                    PanelIntent::OpenRoom { room_id, thread } => {
                        self.matrix_open_room(room_id, thread);
                    }
                    PanelIntent::CloseRoom => {
                        self.matrix.generation += 1;
                        self.matrix.pending_open = None;
                        if let Some(vm) = self.matrix.vm.take() {
                            self.rt.spawn(async move { vm.close().await });
                        }
                    }
                    PanelIntent::LoadMembers { room_id } => {
                        self.spawn_op(move |ops| async move {
                            let r = ops.members(&room_id).await;
                            OpAnswer::Members(room_id, r)
                        });
                    }
                    PanelIntent::InviteMember { room_id, user_id } => {
                        self.spawn_op(move |ops| async move {
                            let r = ops.invite(&room_id, &user_id).await;
                            OpAnswer::Invited(room_id, r)
                        });
                    }
                    PanelIntent::ConfirmLeave { room_id, name } => {
                        let o = pa_kit::dialogs::outcome();
                        self.modals
                            .push(pa_matrix_ui::leave_confirm(&name, o.clone()));
                        self.matrix.leave_pending = Some((room_id, o));
                    }
                    PanelIntent::Accept {
                        room_id,
                        inviter_id,
                        is_direct,
                    } => {
                        self.spawn_op(move |ops| async move {
                            let r = ops.accept_invite(&room_id, &inviter_id, is_direct).await;
                            OpAnswer::InviteAnswered(room_id, true, r)
                        });
                    }
                    PanelIntent::Decline { room_id } => {
                        self.spawn_op(move |ops| async move {
                            let r = ops.leave(&room_id, Surface::InviteAnswer).await;
                            OpAnswer::InviteAnswered(room_id, false, r)
                        });
                    }
                    PanelIntent::SearchUsers { term, seq } => {
                        self.spawn_op(move |ops| async move {
                            OpAnswer::Directory(seq, ops.search_users(&term).await)
                        });
                    }
                    PanelIntent::StartChat { user_id } => {
                        self.spawn_op(move |ops| async move {
                            OpAnswer::ChatStarted(ops.start_chat(&user_id).await)
                        });
                    }
                    PanelIntent::CreateGroup {
                        name,
                        public,
                        alias,
                    } => {
                        self.spawn_op(move |ops| async move {
                            OpAnswer::GroupCreated(
                                ops.create_group(&name, public, alias.as_deref()).await,
                            )
                        });
                    }
                    PanelIntent::JoinRoom { input } => {
                        self.spawn_op(move |ops| async move {
                            OpAnswer::Joined(ops.join(&input).await)
                        });
                    }
                    PanelIntent::MarkAllRead => {
                        let Some(hub) = self.matrix.counts.clone() else {
                            self.matrix.panel.mark_all_read_done(0);
                            continue;
                        };
                        self.spawn_op(move |ops| async move {
                            OpAnswer::ReadAllDone(ops.mark_all_read(&hub).await)
                        });
                    }
                    PanelIntent::LoadMeta { room_id } => {
                        self.spawn_op(move |ops| async move {
                            let m = ops.room_meta(&room_id).await;
                            OpAnswer::Meta(room_id, m)
                        });
                    }
                    PanelIntent::SetPrefs(p) => {
                        if let Some(s) = &self.matrix.session {
                            s.set_prefs(p);
                        }
                        crate::matrix_threads::apply_typing_pref(self.matrix.vm.as_ref(), &p);
                    }
                    PanelIntent::ViewRoomPicture { mxc } => self.view_room_picture(mxc),
                    PanelIntent::LoadThreads { room_id } => self.matrix_load_threads(room_id),
                    PanelIntent::LoadOlderMedia => self.matrix_load_older_media(),
                }
            }
        }

        pub(crate) fn run_matrix_session_intent(&mut self, i: pa_matrix_session::Intent) {
            use pa_matrix_session::Intent as S;
            let Some(s) = self.matrix.session.clone() else {
                self.matrix
                    .panel
                    .toast("Matrix starts once you are in a zone.");
                return;
            };
            let out = self.out.clone();
            match i {
                S::Kit(k) => self.run_kit(k),
                S::Login(req) => {
                    self.matrix.panel.login.busy = true;
                    self.matrix.panel.login.error = None;
                    let host = req.homeserver.clone();
                    self.rt.spawn(async move {
                        let r = s
                            .login(req)
                            .await
                            .map_err(|e| e.text_for(Surface::Login, &host));
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::LoginDone(r))));
                    });
                }
                S::Logout { hard } => {
                    self.rt.spawn(async move {
                        let _ = s.logout(hard).await;
                    });
                }
                S::Discover(typed) => {
                    self.rt.spawn(async move {
                        let r = s
                            .discover(&typed)
                            .await
                            .map(|d| d.hint)
                            .map_err(|e| e.text_for(Surface::Login, &typed));
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Discovered(
                            r,
                        ))));
                    });
                }
                S::RetryNow => s.retry_now(),
                S::CancelUnlock => s.cancel_unlock(),
                S::AskSignOut => {
                    let o = pa_kit::dialogs::outcome();
                    self.modals
                        .push(pa_matrix_session::views::sign_out_confirm(o.clone()));
                    self.matrix.signout_pending = Some(o);
                }
                S::StartFresh => {
                    // MATRIX-19: the next boot derives a new namespace, and the boot is run again
                    // (`startFresh()` ends in `start()`). The session only restarts under a
                    // CHANGED identity, so it is bounced through the anonymous one.
                    self.rt.spawn(async move {
                        let ok = s.start_fresh().await;
                        if ok {
                            let id = s.identity();
                            s.set_identity("").await;
                            s.set_identity(&id).await;
                        }
                        out.post(AppEvent::Answer(Answer::Matrix(
                            MatrixAnswer::FreshStarted(ok),
                        )));
                    });
                }
                S::TryDifferentServer | S::Back | S::OpenEncryption => {
                    // View navigation the panel keeps itself.
                }
                other if enc::is_encryption_intent(&other) => self.run_encryption_intent(s, other),
                other => {
                    tracing::info!("matrix: {other:?} is not executed by this build");
                    self.matrix.panel.toast("Not available in this build yet.");
                }
            }
        }

        /// Reads the device list and the backup chip into the encryption page.
        fn matrix_refresh_encryption(&mut self) {
            let Some(s) = self.matrix.session.clone() else {
                return;
            };
            let out = self.out.clone();
            self.rt.spawn(async move {
                let d = s.devices().await;
                out.post(enc_answer(EncAnswer::Devices(d)));
                let b = s.backup_status().await;
                out.post(enc_answer(EncAnswer::Backup(b)));
            });
        }

        fn on_encryption_answer(&mut self, a: EncAnswer) {
            let p = &mut self.matrix.panel;
            let fx = enc::apply(&mut p.encryption, &mut p.enc_drafts, a);
            if let Some(t) = fx.toast {
                p.toast(&t);
            }
            if let Some(bytes) = fx.save_export {
                self.save_key_export(bytes);
            }
        }

        /// Asks where to put the exported keys and writes them there (owner-only on Unix).
        fn save_key_export(&mut self, bytes: Vec<u8>) {
            let name = pa_matrix_session::format::build_export_filename(
                &self.matrix.panel.strip.own_mxid,
                &enc::utc_date(now_epoch_ms() / 1000),
            );
            let r = self
                .platform
                .files
                .save("Save room keys", &name)
                .map(|path| write_private(&path, &bytes).map_err(|e| e.to_string()));
            let fx = enc::apply(
                &mut self.matrix.panel.encryption,
                &mut self.matrix.panel.enc_drafts,
                EncAnswer::ExportSaved(r),
            );
            if let Some(t) = fx.toast {
                self.matrix.panel.toast(&t);
            }
        }

        /// The encryption page's calls (MATRIX-24/26/27/28/29/30) and the profile picture.
        fn run_encryption_intent(
            &mut self,
            s: pa_matrix_session::SessionHandle,
            i: pa_matrix_session::Intent,
        ) {
            use pa_matrix_session::Intent as S;
            let out = self.out.clone();
            let start = enc::begin(&mut self.matrix.panel.encryption, &i);
            if !start && !matches!(i, S::ChooseKeyFile | S::ChangePicture) {
                return;
            }
            let msg = |e: pa_matrix_session::MatrixError| e.to_string();
            match i {
                S::Unlock(key) => {
                    self.rt.spawn(async move {
                        let r = s.unlock(&key).await.map_err(msg);
                        out.post(enc_answer(EncAnswer::Unlocked(r)));
                    });
                }
                S::SetUpRecovery => {
                    let ask = out.clone();
                    let prompt: pa_matrix_session::PasswordPrompt = Arc::new(move |_| {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        ask.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::AskPassword(
                            tx,
                        ))));
                        Box::pin(async move { rx.await.ok().flatten() })
                    });
                    self.rt.spawn(async move {
                        let r = s.set_up_recovery(prompt).await.map_err(msg);
                        out.post(enc_answer(EncAnswer::SetUp(r)));
                    });
                }
                S::RetryRecoveryCheck => {
                    self.rt.spawn(async move {
                        s.refresh_crypto().await;
                        out.post(enc_answer(EncAnswer::RecoveryChecked));
                    });
                }
                S::ConnectBackup => {
                    self.rt.spawn(async move {
                        let r = s.connect_backup().await.map_err(msg);
                        let b = s.backup_status().await;
                        out.post(enc_answer(EncAnswer::BackupConnected(r, b)));
                    });
                }
                S::RestoreBackup => {
                    self.rt.spawn(async move {
                        let tick = out.clone();
                        let progress = move |p: Option<u32>| {
                            tick.post(enc_answer(EncAnswer::Progress(p)));
                        };
                        let r = s.restore_backup(&progress).await.map_err(msg);
                        out.post(enc_answer(EncAnswer::Restored(r)));
                    });
                }
                S::ExportKeys { passphrase } => {
                    self.rt.spawn(async move {
                        let r = s.export_keys(&passphrase).await.map_err(msg);
                        out.post(enc_answer(EncAnswer::ExportReady(r)));
                    });
                }
                S::ChooseKeyFile => self.choose_key_file(),
                S::ImportKeys { passphrase } => {
                    let Some(bytes) = self.matrix.key_file.clone() else {
                        return;
                    };
                    self.rt.spawn(async move {
                        let r = s.import_keys(&bytes, &passphrase).await.map_err(msg);
                        out.post(enc_answer(EncAnswer::Imported(r)));
                    });
                }
                S::ClearKeyFile => self.matrix.key_file = None,
                S::ChangePicture => self.change_picture(),
                _ => {}
            }
        }

        fn choose_key_file(&mut self) {
            let Some(path) = self.platform.files.open("Choose a key file", &[]) else {
                return;
            };
            let name = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let read = std::fs::metadata(&path)
                .map_err(|e| e.to_string())
                .and_then(|m| {
                    if m.len() > pa_matrix_session::keyfile::MAX_FILE_BYTES {
                        Err(pa_matrix_session::texts::KEY_FILE_TOO_LARGE.to_owned())
                    } else {
                        std::fs::read(&path).map_err(|e| e.to_string())
                    }
                });
            match read {
                Ok(bytes) => {
                    enc::key_file_chosen(
                        &mut self.matrix.panel.encryption,
                        name,
                        bytes.len() as u64,
                    );
                    self.matrix.key_file = Some(bytes);
                }
                Err(e) => self.matrix.panel.encryption.import_err = Some(e),
            }
        }

        /// MATRIX-78: pick a picture and make it the profile picture.
        fn change_picture(&mut self) {
            let Some(path) = self.platform.files.open(
                "Choose a profile picture",
                &[("Pictures", &["png", "jpg", "jpeg", "gif"])],
            ) else {
                return;
            };
            let Some(ops) = self.matrix.ops.clone() else {
                return;
            };
            let bytes = match std::fs::metadata(&path) {
                Ok(m) if m.len() > 16 * 1024 * 1024 => {
                    self.matrix
                        .panel
                        .toast("That picture is too big (limit 16 MB).");
                    return;
                }
                _ => match std::fs::read(&path) {
                    Ok(b) => b,
                    Err(e) => {
                        self.matrix.panel.toast(&e.to_string());
                        return;
                    }
                },
            };
            let out = self.out.clone();
            self.rt.spawn(async move {
                let r = ops.set_avatar(bytes).await;
                out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::OwnPicture(
                    r,
                ))));
            });
        }

        /// The way the panel's avatars start a download: the cache's thumbnail (or original), decoded
        /// on the blocking pool, answered as [`MatrixAnswer::Avatar`]. `None` without a session cache.
        fn avatar_requester(&self) -> Option<AvatarRequest> {
            let cache = self.matrix.cache.clone()?;
            let handle = self.rt.handle().clone();
            let out = self.out.clone();
            Some(Box::new(move |key, mxc, px| {
                let (cache, out) = (cache.clone(), out.clone());
                handle.spawn(async move {
                    let r = match cache.avatar(&mxc, px).await {
                        Ok(bytes) => {
                            tokio::task::spawn_blocking(move || pics::decode_bytes(&bytes))
                                .await
                                .unwrap_or_else(|_| Err("The picture could not be decoded.".into()))
                        }
                        Err(e) => Err(e.to_string()),
                    };
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Avatar(
                        key, r,
                    ))));
                });
            }))
        }

        /// MATRIX-44: finds our own picture (the one just set, the presence event, a member avatar).
        fn resolve_own_avatar(&mut self) {
            if self.matrix.own_resolving {
                return;
            }
            let Some(c) = self.matrix.session.as_ref().and_then(SessionHandle::client) else {
                return;
            };
            self.matrix.own_resolving = true;
            let own = self.matrix.own_avatar.clone();
            let out = self.out.clone();
            self.rt.spawn(async move {
                let m = own.resolve(&c).await;
                out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::OwnMxc(m))));
            });
        }

        /// MATRIX-46: the header's picture button. The original is downloaded through the cache
        /// into the open room's picture map (`MediaHost`), and the lightbox opens on it at once: it
        /// shows the spinner, then the picture, or the reason it failed.
        fn view_room_picture(&mut self, mxc: String) {
            if !mxc.starts_with("mxc://") {
                return;
            }
            let Some(cache) = self.matrix.cache.clone() else {
                self.matrix.panel.toast("Matrix is not connected.");
                return;
            };
            if self.matrix.media.request_picture(&mxc, true) {
                let (out, g, key, addr) = (
                    self.out.clone(),
                    self.matrix.generation,
                    mxc.clone(),
                    mxc.clone(),
                );
                self.rt.spawn(async move {
                    let r = match cache.avatar(&addr, None).await {
                        Ok(bytes) => tokio::task::spawn_blocking(move || {
                            pics::decode_bytes(&bytes).map(Arc::new)
                        })
                        .await
                        .unwrap_or_else(|_| Err("The picture could not be decoded.".into())),
                        Err(e) => Err(e.to_string()),
                    };
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Picture(
                        g, key, r,
                    ))));
                });
            }
            self.matrix.panel.timeline_mut().open_lightbox(Box::new(
                pa_matrix_model::attach::ImageContent {
                    body: "Room picture".to_owned(),
                    mimetype: String::new(),
                    size: 0.0,
                    w: None,
                    h: None,
                    url: Some(mxc),
                    file: None,
                },
            ));
        }

        fn run_matrix_timeline_intent(&mut self, i: pa_matrix_timeline::Intent) {
            use pa_matrix_timeline::Intent as T;
            match i {
                T::Kit(k) => self.run_kit(k),
                T::OpenLink(u) => {
                    let _ = pa_platform::open_external(&u);
                }
                T::OpenUser(u) => {
                    let pos = egui::pos2(60.0, 120.0);
                    self.matrix.panel.open_user_card(&u, pos);
                }
                T::Send {
                    body,
                    formatted,
                    mentions,
                } => self.matrix_vm_call(move |vm| {
                    Box::pin(async move {
                        vm.send_text(&body, formatted.as_deref(), &mentions)
                            .await
                            .map_err(|e| e.to_string())
                    })
                }),
                T::Reply {
                    to,
                    body,
                    formatted,
                    mentions,
                } => self.matrix_vm_call(move |vm| {
                    Box::pin(async move {
                        vm.reply(&to, &body, formatted.as_deref(), &mentions)
                            .await
                            .map_err(|e| e.to_string())
                    })
                }),
                T::Edit {
                    id,
                    body,
                    formatted,
                    mentions,
                } => self.matrix_vm_call(move |vm| {
                    Box::pin(async move {
                        vm.edit(&id, &body, formatted.as_deref(), &mentions)
                            .await
                            .map_err(|e| e.to_string())
                    })
                }),
                T::React { id, key } => self.matrix_vm_call(move |vm| {
                    Box::pin(async move { vm.react(&id, &key).await.map_err(|e| e.to_string()) })
                }),
                T::Redact(id) => {
                    let o = pa_kit::dialogs::outcome();
                    self.modals.push(pa_kit::dialogs::confirm(
                        pa_matrix_timeline::texts::DELETE_CONFIRM,
                        pa_matrix_timeline::texts::DELETE_CONFIRM,
                        "Delete",
                        true,
                        o.clone(),
                    ));
                    self.matrix.redact_pending = Some((id, o));
                }
                T::Retry(txn) => self.matrix_vm_call(move |vm| {
                    Box::pin(async move { vm.retry(&txn).await.map_err(|e| e.to_string()) })
                }),
                T::PaginateBack => self.matrix_vm_call(move |vm| {
                    Box::pin(async move {
                        vm.paginate_back()
                            .await
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    })
                }),
                T::MarkRead => {
                    if let Some(vm) = &self.matrix.vm {
                        vm.mark_read();
                    }
                }
                T::Typing(on) => {
                    if let Some(vm) = self.matrix.vm.clone() {
                        self.rt.spawn(async move { vm.notify_typing(on).await });
                    }
                }
                T::Toast(t) => self.matrix.panel.toast(&t),
                T::StartReply(target) => {
                    self.matrix.panel.composer_mut().start_reply(target);
                }
                T::OpenThread(root) | T::ReplyInThread(root) => {
                    let room = self.matrix.panel.nav().top().room_id.clone();
                    if let Some(room) = room {
                        self.matrix_open_room(room, Some(root));
                    }
                }
                T::LoadPicture { content, force } => {
                    let key = pa_matrix_model::attach::media_key_of(
                        content.url.as_deref(),
                        content.file.as_ref(),
                    );
                    if !self.matrix.media.request_picture(&key, force) {
                        return;
                    }
                    let g = self.matrix.generation;
                    let out = self.out.clone();
                    let cache = self.matrix.cache.clone();
                    self.rt.spawn(async move {
                        let r = match cache {
                            Some(c) => c.image(&content).await.map_err(|e| e.to_string()),
                            None => Err(NO_MEDIA.to_owned()),
                        };
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Picture(
                            g, key, r,
                        ))));
                    });
                }
                T::LoadFile { content, play } => {
                    let key = pa_matrix_model::attach::media_key_of(
                        content.url.as_deref(),
                        content.file.as_ref(),
                    );
                    if !self.matrix.media.request_file(&key) {
                        return;
                    }
                    let g = self.matrix.generation;
                    let out = self.out.clone();
                    let cache = self.matrix.cache.clone();
                    self.rt.spawn(async move {
                        let name =
                            pa_matrix_model::attach::sanitize_filename(&content.body, "file");
                        let r = match cache {
                            Some(c)
                                if play && pa_matrix_model::attach::is_playable_video(&content) =>
                            {
                                c.video(&content).await.map_err(|e| e.to_string())
                            }
                            Some(c) => c.file(&content).await.map_err(|e| e.to_string()),
                            None => Err(NO_MEDIA.to_owned()),
                        };
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::File(
                            g, key, name, play, r,
                        ))));
                    });
                }
                T::SavePicture(content) => {
                    let out = self.out.clone();
                    let cache = self.matrix.cache.clone();
                    self.rt.spawn(async move {
                        let name =
                            pa_matrix_model::attach::sanitize_filename(&content.body, "picture");
                        let r = match cache {
                            Some(c) => c
                                .bytes(
                                    content.url.as_deref(),
                                    content.file.as_ref(),
                                    pa_matrix_model::attach::MAX_IMAGE_BYTES,
                                    "picture",
                                )
                                .await
                                .map_err(|e| e.to_string()),
                            None => Err(NO_MEDIA.to_owned()),
                        };
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::SavePicture(
                            name, r,
                        ))));
                    });
                }
                T::CopyPicture(content) => {
                    let out = self.out.clone();
                    let cache = self.matrix.cache.clone();
                    self.rt.spawn(async move {
                        let r = match cache {
                            Some(c) => c.image(&content).await.map_err(|e| e.to_string()),
                            None => Err(NO_MEDIA.to_owned()),
                        };
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::CopyPicture(
                            r,
                        ))));
                    });
                }
                T::ChooseFile => {
                    let Some(path) = self.platform.files.open("Choose a file", &[]) else {
                        return;
                    };
                    let picked = picked_from_path(&path);
                    match picked {
                        Ok(f) => {
                            let more = self.matrix.panel.composer_mut().offer_files(vec![f]);
                            for i in more {
                                self.run_matrix_timeline_intent(i);
                            }
                        }
                        Err(_) => self.matrix.panel.toast("Couldn't read that file."),
                    }
                }
                T::ConfirmAttachment(prompt) => {
                    let id = prompt.id;
                    let (yes, no) = (
                        self.matrix.attach_answers.clone(),
                        self.matrix.attach_answers.clone(),
                    );
                    let push = move |v: &Arc<std::sync::Mutex<Vec<(u64, bool)>>>, sent: bool| {
                        v.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push((id, sent));
                    };
                    let d = pa_matrix_timeline::attach::confirm_dialog(
                        *prompt,
                        move || push(&yes, true),
                        move || push(&no, false),
                    );
                    pa_kit::open_pa_dialog(&mut self.modals, d);
                }
                T::SendAttachment {
                    name,
                    mimetype,
                    bytes,
                } => {
                    let Some(vm) = self.matrix.vm.clone() else {
                        self.matrix
                            .panel
                            .composer_mut()
                            .upload_finished(Some("Couldn't send that file."));
                        return;
                    };
                    let g = self.matrix.generation;
                    let out = self.out.clone();
                    self.rt.spawn(async move {
                        let progress = {
                            let (out, name) = (out.clone(), name.clone());
                            Arc::new(move |pct: u32| {
                                out.post(AppEvent::Answer(Answer::Matrix(
                                    MatrixAnswer::UploadProgress(g, name.clone(), pct),
                                )));
                            }) as Arc<dyn Fn(u32) + Send + Sync>
                        };
                        let r = vm
                            .upload(&name, &mimetype, bytes.as_ref().clone(), Some(progress))
                            .await;
                        out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::UploadDone(
                            r.err().map(|e| e.to_string()),
                        ))));
                    });
                }
                _ => {
                    // The decryption links and the picker's own intents: DEV-APP-22.
                    self.matrix.panel.toast("Not available in this build yet.");
                }
            }
        }

        /// A downloaded file or picture goes where the person says: the save dialog, then the disk.
        fn matrix_save_bytes(&mut self, name: &str, bytes: Arc<Vec<u8>>) {
            let Some(path) = self.platform.files.save("Save", name) else {
                return;
            };
            let out = self.out.clone();
            self.rt.spawn_blocking(move || {
                if std::fs::write(&path, bytes.as_slice()).is_err() {
                    out.post(AppEvent::Answer(Answer::Matrix(MatrixAnswer::Toast(
                        "Couldn't save that file.".to_owned(),
                    ))));
                }
            });
        }

        /// The answers of the dialogs the Matrix host opened (leave, delete, sign out).
        pub(crate) fn settle_matrix_dialogs(&mut self) {
            use pa_kit::dialogs::DialogResult;
            let read = |o: &pa_kit::dialogs::Outcome| {
                o.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone()
            };
            let answers: Vec<(u64, bool)> = std::mem::take(
                &mut *self
                    .matrix
                    .attach_answers
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            for (id, sent) in answers {
                let more = if sent {
                    self.matrix.panel.composer_mut().attachment_confirmed(id)
                } else {
                    self.matrix.panel.composer_mut().attachment_cancelled(id);
                    Vec::new()
                };
                for i in more {
                    self.run_matrix_timeline_intent(i);
                }
            }
            if let Some((room, o)) = self.matrix.leave_pending.take() {
                match read(&o) {
                    Some(DialogResult::Ok(_)) => {
                        self.spawn_op(move |ops| async move {
                            OpAnswer::Left(ops.leave(&room, Surface::LeaveRoom).await)
                        });
                    }
                    Some(_) => {}
                    None => self.matrix.leave_pending = Some((room, o)),
                }
            }
            if let Some((o, tx)) = self.matrix.password_pending.take() {
                match read(&o) {
                    Some(DialogResult::Ok(v)) => {
                        let _ = tx.send(v.into_iter().next());
                    }
                    Some(_) => {
                        let _ = tx.send(None);
                    }
                    None => self.matrix.password_pending = Some((o, tx)),
                }
            }
            if let Some((id, o)) = self.matrix.redact_pending.take() {
                match read(&o) {
                    Some(DialogResult::Ok(_)) => self.matrix_vm_call(move |vm| {
                        Box::pin(async move { vm.redact(&id).await.map_err(|e| e.to_string()) })
                    }),
                    Some(_) => {}
                    None => self.matrix.redact_pending = Some((id, o)),
                }
            }
            if let Some(o) = self.matrix.signout_pending.take() {
                match read(&o) {
                    Some(DialogResult::Ok(_)) => {
                        self.run_matrix_session_intent(pa_matrix_session::Intent::Logout {
                            hard: true,
                        });
                    }
                    Some(_) => {}
                    None => self.matrix.signout_pending = Some(o),
                }
            }
        }
    }

    fn enc_answer(a: EncAnswer) -> AppEvent {
        AppEvent::Answer(Answer::Matrix(MatrixAnswer::Enc(Box::new(a))))
    }

    /// Writes a secret file readable by its owner only (where the OS has such a thing).
    fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        o.open(path)?.write_all(bytes)
    }

    fn now_epoch_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
    }

    /// A file on disk as something to attach. A file over the cap is not read at all.
    fn picked_from_path(
        path: &std::path::Path,
    ) -> std::io::Result<pa_matrix_timeline::attach::PickedFile> {
        use pa_matrix_timeline::attach::{MAX_FILE_BYTES, PickedFile};
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        let mimetype = crate::matrix_media::declared_type_of(path);
        // One byte more than the cap is enough for the composer to refuse it by size, with its
        // own sentence; reading a file of gigabytes to learn that it is too big is not.
        let len = std::fs::metadata(path)?.len();
        let bytes = if len > MAX_FILE_BYTES {
            vec![0; MAX_FILE_BYTES as usize + 1]
        } else {
            std::fs::read(path)?
        };
        Ok(PickedFile {
            name,
            mimetype,
            bytes: Arc::new(bytes),
        })
    }

    /// What a pasted clipboard content becomes (blocking: PNG encoding, a file read). A picture
    /// has no name and is sent as a PNG, which `attach::name_of` calls `pasted.png`. Of several
    /// copied files the first is read; the rest only count, for the dialog's note.
    pub(crate) fn pasted_files(
        what: pa_platform::ClipAttachment,
    ) -> Result<Vec<pa_matrix_timeline::attach::PickedFile>, String> {
        use pa_matrix_timeline::attach::PickedFile;
        match what {
            pa_platform::ClipAttachment::Image {
                width,
                height,
                rgba,
            } => {
                let img = pa_media::RgbaImage {
                    width,
                    height,
                    pixels: rgba,
                };
                let png = pa_media::encode_png(&img)
                    .map_err(|_| "Couldn't read the picture on the clipboard.".to_owned())?;
                Ok(vec![PickedFile {
                    name: String::new(),
                    mimetype: "image/png".to_owned(),
                    bytes: Arc::new(png),
                }])
            }
            pa_platform::ClipAttachment::Files(paths) => {
                let first = paths
                    .first()
                    .ok_or_else(|| "Couldn't read that file.".to_owned())?;
                let f =
                    picked_from_path(first).map_err(|_| "Couldn't read that file.".to_owned())?;
                Ok(vec![f; paths.len()])
            }
        }
    }

    /// The Matrix views' intents (the type the UI collection holds).
    pub type Intents = Vec<PanelIntent>;
}

#[cfg(all(feature = "matrix", test))]
pub(crate) use real::pasted_files;
#[cfg(feature = "matrix")]
pub use real::{Intents, MatrixAnswer, MatrixHost};
#[cfg(all(feature = "matrix", test))]
pub(crate) use real::stored_dock_width;

#[cfg(not(feature = "matrix"))]
mod stub {
    use super::*;

    /// What the Matrix views ask for (nothing: this build has no Matrix).
    pub type Intents = Vec<()>;

    /// What the Matrix workers say (nothing).
    #[derive(Debug)]
    pub enum MatrixAnswer {}

    /// No Matrix in this build.
    pub struct MatrixHost;

    impl MatrixHost {
        /// Nothing to start.
        #[allow(clippy::new_without_default)]
        pub fn new() -> MatrixHost {
            MatrixHost
        }
    }

    impl App {
        pub(crate) fn matrix_follow_identity(&mut self) {}
        pub(crate) fn matrix_start_stored(&mut self) {}
        pub(crate) fn matrix_sync_attention(&mut self, _: bool) {}
        pub(crate) fn matrix_toggle(&mut self, _: Option<&str>) {
            self.say_status("This build has no Matrix client.");
        }
        pub(crate) fn matrix_shutdown(&mut self) {}
        pub(crate) fn on_matrix_answer(&mut self, a: MatrixAnswer) {
            match a {}
        }
        pub(crate) fn show_matrix_dock(
            &mut self,
            _: &egui::Context,
            _: &mut pa_kit::Dock,
        ) -> Intents {
            Vec::new()
        }
        pub(crate) fn run_matrix_intents(&mut self, _: Intents) {}
        pub(crate) fn settle_matrix_dialogs(&mut self) {}
        pub(crate) fn matrix_paste_attachment(&mut self) -> bool {
            false
        }
    }
}

#[cfg(not(feature = "matrix"))]
pub use stub::{Intents, MatrixAnswer, MatrixHost};
