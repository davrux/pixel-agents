//! Calls (CONFERENCE-*): the call controller and windows of `pa-call` over the media engine of
//! `pa-conference`, hosted by the application.
//!
//! **Two flows exist for one feature, and exactly one of them may talk to the server.** `pa-scene`
//! carries the scene spec's own call state machine (it sends `meetingRoomToken` and friends), and
//! `pa-call` carries the conference spec's (the same messages, plus the kiosk dialogs and the
//! windows). Running both would request every token twice, so the application picks `pa-call` as
//! the one that decides and filters the scene's duplicates before they reach the room
//! ([`App::call_filter`]): the scene's `Call` intents, its `meetingRoom*` sends and the dialogs it
//! would open are dropped, and the scene is told about the join only so that it keeps clearing the
//! pending join where the TypeScript did (another action, a seat, a double click on the floor):
//! [`App::call_sync_scene`] reads that off the scene and tells the controller.
//!
//! Without the `conference` feature the same entry points exist and do nothing.

use crate::window::App;

/// What the call views ask for (an empty list where calls are not built).
#[cfg(feature = "conference")]
pub type Intents = Vec<pa_call::Intent>;
/// What the call views ask for (an empty list where calls are not built).
#[cfg(not(feature = "conference"))]
pub type Intents = Vec<()>;

#[cfg(feature = "conference")]
mod real {
    use super::*;
    use std::collections::HashMap;

    use pa_call::{CallController, CallView, Intent as CallIntent, MiniView};
    use pa_conference::{
        Call, CallError, CallEvent, CallHandle, CallOptions, RgbaFrame, ScreenSource,
    };
    use pa_scene::{DialogRequest, SceneIntent};
    use pa_wire::{ClientMsg, ServerMsg, Tile};

    use crate::hooks::Answer;
    use crate::session::AppEvent;

    /// What the call workers say to the main thread.
    #[derive(Debug)]
    pub enum CallAnswer {
        /// An event of the media engine of the call with this generation.
        Event(u64, Box<CallEvent>),
    }

    struct TileTexture {
        handle: egui::TextureHandle,
        seq: u64,
        size: egui::Vec2,
    }

    /// The call state of the application.
    pub struct CallHost {
        ctrl: CallController,
        view: CallView,
        mini: MiniView,
        handle: Option<CallHandle>,
        /// Which `Connect` the events belong to: a late event of a call that was left is dropped.
        generation: u64,
        textures: HashMap<String, TileTexture>,
        /// The monitor the scene was told was confirmed, for the pending-join sync.
        scene_pending: bool,
    }

    impl Default for CallHost {
        fn default() -> CallHost {
            CallHost::new()
        }
    }

    impl CallHost {
        /// No call.
        pub fn new() -> CallHost {
            CallHost {
                ctrl: CallController::new(),
                view: CallView::default(),
                mini: MiniView::default(),
                handle: None,
                generation: 0,
                textures: HashMap::new(),
                scene_pending: false,
            }
        }

        /// A call window or popup is up.
        pub fn visible(&self) -> bool {
            let s = self.ctrl.state();
            s.window_open() || s.popup_open()
        }

        /// A media call is connected (what the `M` key and the Audio popover need to know).
        pub fn live(&self) -> bool {
            self.handle.is_some() && self.ctrl.state().engine.connected
        }
    }

    fn is_meeting_send(m: &ClientMsg) -> bool {
        matches!(
            m,
            ClientMsg::MeetingRoomToken { .. }
                | ClientMsg::MeetingRoomLeave(_)
                | ClientMsg::MeetingRoomList
        )
    }

    impl App {
        /// Whether a call is live (the Audio popover's `Test` is blocked while one is).
        pub(crate) fn call_live(&self) -> bool {
            self.call.live()
        }

        /// A kiosk or join dialog of the call controller is up.
        #[cfg_attr(not(feature = "webhost"), allow(dead_code))]
        pub(crate) fn call_dialog_open(&self) -> bool {
            self.call.ctrl.dialogs.is_open()
        }

        /// A call window or popup is on screen: the loop draws video at about 30 frames a second.
        pub(crate) fn call_deadline(&self) -> Option<std::time::Instant> {
            let video = self.call.live() && self.call.visible();
            let timers = self.call.ctrl.next_deadline().map(|ms| {
                let now = crate::exec::monotonic_ms() as u64;
                std::time::Instant::now() + std::time::Duration::from_millis(ms.saturating_sub(now))
            });
            let frame =
                video.then(|| std::time::Instant::now() + std::time::Duration::from_millis(33));
            [timers, frame].into_iter().flatten().min()
        }

        /// A server message, BEFORE the scene sees it: the controller decides and its sends go out.
        /// The order matters: the scene clears its pending join when the arrival roster comes, and
        /// the controller must read that roster first.
        pub(crate) fn call_on_server_msg(&mut self, msg: &ServerMsg) {
            if !matches!(
                msg,
                ServerMsg::MeetingRoomMembers(_)
                    | ServerMsg::MeetingRoomToken(_)
                    | ServerMsg::MeetingRoomList(_)
                    | ServerMsg::MeetingRoomCreated(_)
                    | ServerMsg::MeetingRoomDeleted(_)
                    | ServerMsg::ActionReady { .. }
            ) {
                return;
            }
            let Some(r) = &self.win else { return };
            let own = r.engine.world.scene.view().my_player_id.unwrap_or(-1);
            if let ServerMsg::MeetingRoomMembers(v) = msg
                && let (Some(c), Some(w)) = (
                    v.get("col").and_then(serde_json::Value::as_i64),
                    v.get("row").and_then(serde_json::Value::as_i64),
                )
                && let Some(l) = r.engine.world.scene.view().layout.as_ref()
                && let (Ok(c), Ok(w)) = (i32::try_from(c), i32::try_from(w))
                && let Some(n) = pa_shared::layout::tile_queries::meeting_room_name_at(l, c, w)
            {
                let mut names = HashMap::new();
                names.insert((c, w), n.to_owned());
                self.call.ctrl.set_area_names(names);
            }
            let i = self.call.ctrl.on_server_msg(msg, own);
            self.run_call_intents(i);
        }

        /// After the scene handled something: keeps it from holding calls the controller owns, and
        /// carries the clearing of a pending join over.
        pub(crate) fn call_sync_scene(&mut self) {
            let Some(r) = &mut self.win else { return };
            let scene = &mut r.engine.world.scene;
            if scene.calls().conference().is_some() {
                // The scene joined by itself (its pending join matched an arrival roster): its
                // intents are the controller's business, so they are dropped, and the scene returns
                // to "in no call" so that the next click on the monitor asks the controller.
                let _ = scene.leave_conference();
            }
            let scene_pending = scene.calls().pending().is_some();
            if self.call.scene_pending && !scene_pending && self.call.ctrl.pending().is_some() {
                let i = self
                    .call
                    .ctrl
                    .on_scene_intent(&pa_call::scene_input::SceneCallIntent::ClearPending);
                self.run_call_intents(i);
            }
            self.call.scene_pending = scene_pending;
            let live = self.call.live();
            if let Some(r) = &mut self.win {
                r.engine.world.scene.set_media_connected(live);
            }
        }

        /// A new visit (zone change, reconnect): everything local to a call goes (CONFERENCE-06).
        pub(crate) fn call_new_visit(&mut self) {
            let i = self
                .call
                .ctrl
                .on_scene_intent(&pa_call::scene_input::SceneCallIntent::Reset);
            self.call.scene_pending = false;
            self.run_call_intents(i);
        }

        /// What the scene raised that a call owns. Returns whether the intent was consumed.
        pub(crate) fn call_filter(&mut self, i: &SceneIntent) -> bool {
            match i {
                SceneIntent::Call(_) => true,
                SceneIntent::Send(m) if is_meeting_send(m) => true,
                SceneIntent::Open(DialogRequest::MeetingRooms { .. })
                | SceneIntent::Open(DialogRequest::MeetingRoomCreated(_)) => true,
                SceneIntent::Open(DialogRequest::ConfirmConference {
                    col, row, label, ..
                }) => {
                    let at = Tile {
                        col: *col,
                        row: *row,
                    };
                    let out = self.call.ctrl.on_scene_intent(
                        &pa_call::scene_input::SceneCallIntent::ClickMonitor {
                            at,
                            label: label.clone(),
                        },
                    );
                    self.run_call_intents(out);
                    true
                }
                SceneIntent::ToggleMic => {
                    let out = self
                        .call
                        .ctrl
                        .on_scene_intent(&pa_call::scene_input::SceneCallIntent::MicKey);
                    self.run_call_intents(out);
                    true
                }
                _ => false,
            }
        }

        /// A call event of the media engine.
        pub(crate) fn on_call_answer(&mut self, a: CallAnswer) {
            let CallAnswer::Event(generation, ev) = a;
            if generation != self.call.generation {
                return;
            }
            if let CallEvent::MicLevel(l) = *ev {
                self.menus.bar.mic_level = l;
            }
            if let CallEvent::State(s) = &*ev {
                self.menus.bar.call_connected = s.connected;
                self.menus.bar.mic_muted = !s.mic_on;
            }
            // The filter in force is remembered, a fallback to `none` included (`rememberFilter`).
            if let CallEvent::Filter(f) = &*ev {
                crate::call_store::remember_filter(&mut self.prefs, *f);
                let _ = self.prefs.save_if_dirty(&self.paths);
            }
            // The roster is re-announced after every volume choice, and by then the engine holds
            // the new book: that is when it is written (CONFERENCE-71).
            if matches!(*ev, CallEvent::Participants(_)) {
                self.remember_call_volumes();
            }
            let i = self.call.ctrl.on_call_event(&ev);
            self.run_call_intents(i);
            if let Some(r) = &mut self.win {
                r.ui_dirty = true;
            }
        }

        /// Writes the per-member volumes the engine holds (`pa-conf-peervol`), when they changed.
        pub(crate) fn remember_call_volumes(&mut self) {
            let Some(h) = &self.call.handle else { return };
            let saved = h.saved_volumes();
            self.store_call_volumes(&saved);
        }

        /// Stores a volume book in the preferences file.
        pub(crate) fn store_call_volumes(&mut self, saved: &HashMap<String, f32>) {
            if crate::call_store::remember_peer_volumes(&mut self.prefs, saved) {
                let _ = self.prefs.save_if_dirty(&self.paths);
            }
        }

        /// Draws the kiosk and join dialogs, the call window and the popup; returns their intents.
        pub(crate) fn show_calls(&mut self, ctx: &egui::Context) -> Intents {
            self.call.ctrl.set_now(crate::exec::monotonic_ms() as u64);
            let origin = self.origin.clone().unwrap_or_default();
            let mut out = self.call.ctrl.show_dialogs(ctx, &origin);
            if self.call.visible() {
                self.refresh_tile_textures(ctx);
            }
            let tex = |k: &str| self.call.textures.get(k).map(|t| (t.handle.id(), t.size));
            let state = self.call.ctrl.state().clone();
            out.extend(pa_call::CallWindow::show(
                ctx,
                &state,
                &mut self.call.view,
                &tex,
            ));
            self.call.mini.dock_shift = self.dock.effective(ctx.content_rect().width()).1;
            out.extend(pa_call::MiniPopup::show(
                ctx,
                &state,
                &mut self.call.mini,
                &tex,
            ));
            out
        }

        /// One texture per tile, replaced only when the latest frame is a new one (a texture that
        /// does not belong to a tile any more is dropped: GPU memory is not collected).
        fn refresh_tile_textures(&mut self, ctx: &egui::Context) {
            let tiles = self.call.ctrl.state().tiles.clone();
            self.call
                .textures
                .retain(|k, _| tiles.iter().any(|t| &t.key == k));
            for t in &tiles {
                let Some(frame) = t.slot.latest_arc() else {
                    continue;
                };
                self.upload_tile(ctx, &t.key, &frame);
            }
        }

        fn upload_tile(&mut self, ctx: &egui::Context, key: &str, f: &RgbaFrame) {
            if f.width == 0 || f.height == 0 {
                return;
            }
            if self.call.textures.get(key).is_some_and(|t| t.seq == f.seq) {
                return;
            }
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [f.width as usize, f.height as usize],
                &f.pixels,
            );
            let size = egui::vec2(f.width as f32, f.height as f32);
            match self.call.textures.get_mut(key) {
                Some(t) => {
                    t.handle.set(img, egui::TextureOptions::LINEAR);
                    t.seq = f.seq;
                    t.size = size;
                }
                None => {
                    let handle =
                        ctx.load_texture(format!("call/{key}"), img, egui::TextureOptions::LINEAR);
                    self.call.textures.insert(
                        key.to_owned(),
                        TileTexture {
                            handle,
                            seq: f.seq,
                            size,
                        },
                    );
                }
            }
        }

        fn call_connect(&mut self, reply: pa_conference::TokenReply) {
            let Some(engine) = self.subsystems.engine() else {
                self.call_failed("Calls are unavailable: the audio engine did not start.");
                return;
            };
            #[cfg(feature = "livekit")]
            if let Some(http) = self.http() {
                pa_conference::install_transports(&http);
            }
            let opts = self.call_options(reply.video);
            let _guard = self.rt.enter();
            match Call::connect(reply, &engine, opts) {
                Ok((handle, mut rx)) => {
                    self.call.generation += 1;
                    let generation = self.call.generation;
                    let out = self.out.clone();
                    self.rt.spawn(async move {
                        while let Some(ev) = rx.recv().await {
                            out.post(AppEvent::Answer(Answer::Call(CallAnswer::Event(
                                generation,
                                Box::new(ev),
                            ))));
                        }
                    });
                    self.call.handle = Some(handle);
                }
                Err(CallError::NotBuilt) => self.call_failed(
                    "This build has no call engine: it was made with scripts/build-native.sh --no-calls. A build without that option has one.",
                ),
                Err(e) => self.call_failed(&e.to_string()),
            }
        }

        /// What a call starts with: the shared audio settings, the remembered filter and custom
        /// background, and the per-member volumes of earlier calls (CONFERENCE-71, 91, 93).
        pub(crate) fn call_options(&mut self, video: bool) -> CallOptions {
            let (filter, custom_background) =
                crate::call_store::start_state(&self.prefs, &self.paths.data_dir);
            let segmenter_model = crate::resources::Resources::locate()
                .and_then(|r| std::fs::read(r.segmenter_model()).ok())
                .map(std::sync::Arc::<[u8]>::from);
            self.call.view.filters_unavailable =
                pa_conference::filter::unavailable_reason(segmenter_model.is_some())
                    .map(str::to_owned);
            self.call.view.custom_stored = custom_background.is_some();
            CallOptions {
                audio: self.voice_audio_for_call(),
                video,
                filter,
                custom_background,
                segmenter_model,
                saved_volumes: crate::call_store::load_peer_volumes(&self.prefs),
                ..CallOptions::default()
            }
        }

        fn call_failed(&mut self, why: &str) {
            let ev = CallEvent::Notice(why.to_owned());
            let i = self.call.ctrl.on_call_event(&ev);
            self.run_call_intents(i);
            self.say_status(why);
        }

        /// The top bar's mic button during a call: the call's microphone.
        pub(crate) fn call_toggle_mic(&mut self) -> bool {
            if !self.call.live() {
                return false;
            }
            let on = self.call.ctrl.state().engine.mic_on;
            self.run_call_intents(vec![CallIntent::Mic(!on)]);
            true
        }

        /// Executes what call control asked for.
        pub(crate) fn run_call_intents(&mut self, intents: Vec<CallIntent>) {
            let intents = self.call.ctrl.process(intents);
            for i in intents {
                let h = self.call.handle.clone();
                match i {
                    CallIntent::Kit(k) => self.run_kit(k),
                    CallIntent::Send(m) => {
                        if let ClientMsg::ActionApproach(t) = &m
                            && self.call.ctrl.pending().is_some_and(|p| p.at == *t)
                        {
                            self.call_tell_scene_join(t.col, t.row);
                        }
                        self.send(m);
                    }
                    CallIntent::Connect(reply) => self.call_connect(reply),
                    CallIntent::Disconnect => {
                        if let Some(h) = self.call.handle.take() {
                            h.leave();
                        }
                        self.call.generation += 1;
                        self.menus.bar.call_connected = false;
                        self.call.textures.clear();
                    }
                    CallIntent::SuspendMumble(on) => self.voice_suspend(on),
                    CallIntent::Mic(on) => {
                        if let Some(h) = h {
                            h.set_mic(on);
                        }
                    }
                    CallIntent::Camera(on) => {
                        if let Some(h) = h {
                            h.set_camera(on);
                        }
                    }
                    CallIntent::Screen(on) => {
                        if let Some(h) = h {
                            h.set_screen(on.then_some(ScreenSource::Picker));
                        }
                    }
                    CallIntent::Chat(t) => {
                        if let Some(h) = h {
                            h.send_chat(pa_call::cap_chat(&t));
                        }
                    }
                    CallIntent::React(r) => {
                        if let Some(h) = h {
                            h.send_reaction(&r);
                        }
                    }
                    CallIntent::RequestMute(id) => {
                        if let Some(h) = h {
                            h.request_mute(&id);
                        }
                    }
                    CallIntent::Volume { identity, volume } => {
                        if let Some(h) = h {
                            h.set_volume(&identity, volume);
                        }
                    }
                    CallIntent::MuteLocal { identity, muted } => {
                        if let Some(h) = h {
                            h.set_muted(&identity, muted);
                        }
                    }
                    CallIntent::SwitchCamera(id) => {
                        if let Some(h) = h {
                            h.switch_device(&id);
                        }
                    }
                    CallIntent::SwitchMic(id) => {
                        if let Some(h) = h {
                            h.switch_mic(&id);
                        }
                    }
                    CallIntent::SwitchSpeaker(id) => {
                        if let Some(h) = h {
                            h.switch_speaker(&id);
                        }
                    }
                    CallIntent::Filter(f) => {
                        if let Some(h) = h {
                            h.set_filter(f);
                        }
                    }
                    CallIntent::PickBackground => self.call_pick_background(),
                    CallIntent::Jingle(r) => {
                        if let Some(s) = self.subsystems.engine().map(|e| e.sound()) {
                            s.play_reaction(&r);
                        }
                    }
                    CallIntent::Fullscreen(on) => {
                        if let Some(r) = &self.win {
                            r.window.set_fullscreen(
                                on.then_some(winit::window::Fullscreen::Borderless(None)),
                            );
                        }
                    }
                    CallIntent::SavePopupPos(x, y) => {
                        self.prefs
                            .set("pa-meet-pos", serde_json::json!({ "left": x, "top": y }));
                        let _ = self.prefs.save_if_dirty(&self.paths);
                    }
                    // Taken by `process`.
                    CallIntent::JoinConfirmed { .. }
                    | CallIntent::LeaveCall
                    | CallIntent::Expand
                    | CallIntent::Minimise
                    | CallIntent::MinimisePopup(_) => {}
                }
            }
            if let Some(r) = &mut self.win {
                r.ui_dirty = true;
            }
        }

        fn call_pick_background(&mut self) {
            let Some(path) = self.platform.files.open(
                "Choose a background",
                &[("Images", &["png", "jpg", "jpeg", "webp"])],
            ) else {
                return;
            };
            let Ok(bytes) = std::fs::read(&path) else {
                return;
            };
            match pa_editor::editor::decode_picked_image(&bytes) {
                Ok(img) => {
                    if let Some(h) = &self.call.handle {
                        self.call.view.custom_stored =
                            crate::call_store::store_custom(&self.paths.data_dir, &img);
                        h.set_custom_background(Some(img));
                    }
                }
                Err(e) => self.say_status(&format!("That image could not be read: {e}")),
            }
        }

        /// A confirmed join also tells the scene, which keeps clearing the pending join (the
        /// scene's own sends are dropped by [`App::call_filter`]).
        pub(crate) fn call_tell_scene_join(&mut self, col: i32, row: i32) {
            if let Some(r) = &mut self.win {
                let _ = r.engine.world.scene.confirm_conference(col, row, None);
            }
            self.call.scene_pending = true;
        }

        /// Quit: the call is left.
        pub(crate) fn call_shutdown(&mut self) {
            if let Some(h) = self.call.handle.take() {
                h.leave();
            }
        }
    }
}

#[cfg(feature = "conference")]
pub use real::{CallAnswer, CallHost};

#[cfg(not(feature = "conference"))]
mod stub {
    use super::*;
    use pa_scene::SceneIntent;
    use pa_wire::ServerMsg;

    /// What the call workers say (nothing: this build has no calls).
    #[derive(Debug)]
    pub enum CallAnswer {}

    /// No calls in this build.
    pub struct CallHost;

    impl CallHost {
        /// Nothing to start.
        #[allow(clippy::new_without_default)]
        pub fn new() -> CallHost {
            CallHost
        }
    }

    impl App {
        #[allow(dead_code)]
        pub(crate) fn call_live(&self) -> bool {
            false
        }
        pub(crate) fn call_deadline(&self) -> Option<std::time::Instant> {
            None
        }
        #[cfg_attr(not(feature = "webhost"), allow(dead_code))]
        pub(crate) fn call_dialog_open(&self) -> bool {
            false
        }
        pub(crate) fn call_on_server_msg(&mut self, _: &ServerMsg) {}
        pub(crate) fn call_sync_scene(&mut self) {}
        pub(crate) fn call_new_visit(&mut self) {}
        pub(crate) fn call_filter(&mut self, _: &SceneIntent) -> bool {
            false
        }
        pub(crate) fn on_call_answer(&mut self, a: CallAnswer) {
            match a {}
        }
        pub(crate) fn show_calls(&mut self, _: &egui::Context) -> Intents {
            Vec::new()
        }
        pub(crate) fn run_call_intents(&mut self, _: Intents) {}
        pub(crate) fn call_toggle_mic(&mut self) -> bool {
            false
        }
        pub(crate) fn call_shutdown(&mut self) {}
    }
}

#[cfg(not(feature = "conference"))]
pub use stub::{CallAnswer, CallHost};
