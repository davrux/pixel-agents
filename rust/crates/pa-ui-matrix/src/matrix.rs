//! Matrix chat UI: the Bevy side. Starts the [`MatrixService`] at launch from the login stored on
//! this device, or else once the server has said who we are (MATRIX-02/03: the session boots in the
//! background, so unread counts and notifications run with the panel closed, and without the game
//! server), pumps its events into [`Chat`] every frame, draws the panel when `"matrix"`
//! is open, and executes what the views asked for.
//!
//! Ports: client/src/matrix/*; native/docs/spec/matrix.md.

use std::sync::Arc;

use bevy::prelude::*;
use bevy::tasks::Task;
use bevy::window::{FileDragAndDrop, PrimaryWindow};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use pa_client_core::net::Viewer;
use pa_client_core::{OpenMatrix, Panels};
use pa_matrix::platform::KvStore;
use pa_matrix::session::notify::Attention;
use pa_matrix::text::emoji::Recents;
use pa_matrix::{MatrixCommand, MatrixConfig, MatrixEvent, MatrixEvents, MatrixService, Media};

use crate::files::{self, Accept, PickedFile};
use crate::media::MediaStore;
use crate::platform;
use crate::state::{Chat, Fx, Phase, PickFor};
use crate::view;

/// The panel id in [`Panels`].
pub const PANEL: &str = "matrix";
const RECENTS_KEY: &str = "emoji-recents.json";
/// The dock's width, as the TypeScript's `localStorage` named it (`"512px"`).
const WIDTH_KEY: &str = "pa-mx-win-w";

/// A stored dock width (`"512px"`; the original wrote the bare number too): positive and finite,
/// or nothing. The dock clamps it to the window when it is drawn.
pub fn stored_dock_width(text: Option<&str>) -> Option<f32> {
    let t = text?.trim();
    t.strip_suffix("px")
        .unwrap_or(t)
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|w| w.is_finite() && *w > 0.0)
}

pub struct MatrixPlugin;

impl Plugin for MatrixPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MatrixUi>()
            .init_resource::<MatrixUnread>()
            .init_resource::<MatrixLink>()
            .add_systems(Update, (start_service, pump, take_open_requests, take_drops).chain())
            .add_systems(Update, take_paste)
            .add_systems(EguiPrimaryContextPass, draw)
            .add_systems(Last, shutdown_on_exit);
    }
}

/// The service's two halves, once started.
#[derive(Resource, Default)]
pub struct MatrixLink {
    service: Option<MatrixService>,
    events: Option<MatrixEvents>,
    /// Why it could not start, if it could not.
    pub error: Option<String>,
}

/// Unread messages plus invitations over all rooms (MATRIX-04): the core type, so the menu bar
/// (another crate) can show the badge.
pub use pa_client_core::MatrixUnread;

/// The panel's state.
#[derive(Resource)]
pub struct MatrixUi {
    chat: Chat,
    media: MediaStore,
    recents: Recents,
    kv: Arc<dyn KvStore>,
    picks: Vec<(PickFor, Task<Vec<PickedFile>>)>,
    reads: Vec<(pa_matrix::RoomKey, Task<Vec<PickedFile>>)>,
    /// `/matrix @user` waiting for a session.
    pending_dm: Option<String>,
    attention: Option<Attention>,
    recents_saved: Vec<String>,
    /// The dock's width as last dragged, or as stored (`pa-mx-win-w`).
    width: Option<f32>,
    /// The message box's text before a paste that became an attachment: put back after the frame,
    /// so the clipboard's text form (a copied file's path) does not also land in the box.
    paste_restore: Option<String>,
    /// A dragged width not written yet: a drag moves the width on every frame it moves and on
    /// none after it, so the write waits for the pointer to be let go (native/ 8ec604a8).
    width_unsaved: bool,
    /// Probe only (`PIXEL_RS_PROBE`): a staged state is on screen, so no service starts and none
    /// of its events are folded in.
    probe: bool,
}

impl Default for MatrixUi {
    fn default() -> Self {
        let kv = platform::ui_kv();
        let recents = kv
            .read(RECENTS_KEY)
            .map(|b| Recents::from_json(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();
        let width = stored_dock_width(kv.read(WIDTH_KEY).as_deref().map(String::from_utf8_lossy).as_deref());
        MatrixUi {
            width,
            width_unsaved: false,
            probe: false,
            paste_restore: None,
            chat: Chat::default(),
            media: MediaStore::default(),
            recents: recents.clone(),
            kv,
            picks: Vec::new(),
            reads: Vec::new(),
            pending_dm: None,
            attention: None,
            recents_saved: recents.0.clone(),
        }
    }
}

impl MatrixUi {
    /// Probe only: stages the window in a state the comparison tool names (`probe::stage`). From
    /// then on no service starts and no event reaches the chat. Never called without the probe.
    pub fn probe_stage(&mut self, arg: &str) {
        self.probe = true;
        // Every shot starts from the same pictures, whatever an earlier shot of the session loaded.
        self.media = crate::media::MediaStore::default();
        crate::probe::stage(&mut self.chat, arg);
        if arg.split_whitespace().any(|w| w == "lightbox") {
            crate::probe::picture(&mut self.chat, &mut self.media);
        }
        self.width = arg.split_whitespace().any(|w| w == "compact").then_some(400.0);
    }

    /// The chat state (read-only, for tests and other systems).
    pub fn chat(&self) -> &Chat {
        &self.chat
    }

    /// The chat state, mutable: for the bench's `PIXEL_RS_USE` hook (`pa-client/src/stats.rs`), which opens
    /// rooms and the emoji picker the way a hand would.
    pub fn chat_mut(&mut self) -> &mut Chat {
        &mut self.chat
    }

    /// Signs in with a password, as the login form's Sign in does: the same command through the
    /// same queue. For the bench (`PIXEL_RS_MATRIX_LOGIN`, `pa-client/src/stats.rs`), which has no
    /// hands to fill the form; `false` when the form is not what the session is showing.
    pub fn sign_in(&mut self, homeserver: &str, user: &str, password: &str) -> bool {
        if self.chat.phase != Phase::SignedOut || self.chat.login.busy {
            return false;
        }
        self.chat.login.busy = true;
        self.chat.login.error = None;
        self.chat.out.push(MatrixCommand::Login(pa_matrix::session::LoginRequest {
            homeserver: homeserver.to_owned(),
            user: user.to_owned(),
            password: password.to_owned(),
        }));
        true
    }
}

/// What the launch-time look at this device's stored login found (MATRIX-02).
#[derive(Default)]
enum StoredLogin {
    /// Not asked yet.
    #[default]
    Unasked,
    /// The keyring is being read.
    #[cfg(not(target_arch = "wasm32"))]
    Asking(Task<Option<String>>),
    /// Answered (and acted on).
    Done,
}

/// MATRIX-02: Matrix does not wait for the game server. At launch the one login stored on this
/// device starts its session, so the rooms, the unread count and the notifications are there while
/// the server is down or still answering. When the server then names the viewer, the same account
/// keeps that session and a different one restarts it under the right identity (`SetIdentity`).
/// With no stored login, or more than one, nothing starts before the server has spoken.
///
/// It used to start only from the room's `viewerIdentity`, so a game server that was down took a
/// homeserver it has no part in down with it (native/ 2e48e677).
fn start_service(
    viewer: Res<Viewer>,
    mut link: ResMut<MatrixLink>,
    mut ui: ResMut<MatrixUi>,
    mut stored: Local<StoredLogin>,
) {
    if ui.probe {
        return;
    }
    match &mut *stored {
        StoredLogin::Unasked => {
            // The keyring answers over D-Bus: off the frame on the desktop.
            #[cfg(not(target_arch = "wasm32"))]
            {
                *stored = StoredLogin::Asking(pa_client_core::http::spawn_future(blocking::unblock(
                    platform::stored_identity,
                )));
            }
            #[cfg(target_arch = "wasm32")]
            {
                *stored = StoredLogin::Done;
                if let Some(id) = platform::stored_identity() {
                    begin(&mut link, &mut ui, id);
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        StoredLogin::Asking(task) => {
            // A viewer named before the keyring answered has started the session already, under
            // the account that is certainly right; the stored login then has nothing to add.
            if let Some(found) = pa_client_core::http::poll(task) {
                *stored = StoredLogin::Done;
                if let Some(id) = found
                    && link.service.is_none()
                {
                    begin(&mut link, &mut ui, id);
                }
            }
        }
        StoredLogin::Done => {}
    }
    if viewer.user_id.is_empty() || viewer.user_id == ui.chat.identity {
        return;
    }
    let id = viewer.user_id.clone();
    if let Some(s) = &link.service {
        // MATRIX-02: a different identity restarts the session under it.
        s.send(MatrixCommand::SetIdentity(id.clone()));
        ui.chat = Chat {
            identity: id,
            ..Chat::default()
        };
        ui.media.clear();
        return;
    }
    begin(&mut link, &mut ui, id);
}

/// Starts the service under `id` (the stored login's game account, or the viewer's).
fn begin(link: &mut MatrixLink, ui: &mut MatrixUi, id: String) {
    let paths = platform::store_paths();
    let services = platform::services();
    let prefs = pa_matrix::session::storage::LocalState::from_paths(&paths, services.secrets.clone()).read_prefs();
    let mut config = MatrixConfig::new(id.clone(), paths);
    config.services = services;
    #[cfg(not(target_arch = "wasm32"))]
    let started = MatrixService::spawn(config, None).map_err(|e| e.to_string());
    #[cfg(target_arch = "wasm32")]
    let started: Result<_, String> = Ok(MatrixService::spawn(config));
    match started {
        Ok((svc, events)) => {
            link.service = Some(svc);
            link.events = Some(events);
            link.error = None;
        }
        Err(e) => {
            link.error = Some(format!("Could not load Matrix chat \u{2014} try restarting. ({e})"));
        }
    }
    ui.chat.identity = id;
    ui.chat.prefs = prefs;
}

fn pump(mut link: ResMut<MatrixLink>, mut ui: ResMut<MatrixUi>, mut unread: Local<u32>, mut commands: Commands) {
    if ui.probe {
        // A staged window starts no service, but the bar's unread badge follows the staged rooms.
        if *unread != ui.chat.unread_total {
            *unread = ui.chat.unread_total;
            commands.insert_resource(MatrixUnread(*unread));
        }
        return;
    }
    let Some(events) = link.events.as_mut() else { return };
    let batch = events.drain();
    if batch.is_empty() {
        return;
    }
    let ui = &mut *ui;
    for ev in batch {
        match ev {
            MatrixEvent::Media { key, result } => media_answer(ui, key, result),
            MatrixEvent::Session(
                s
                @ (pa_matrix::session::SessionSignal::SignedOut | pa_matrix::session::SessionSignal::LoggedOut { .. }),
            ) => {
                ui.media.clear();
                ui.chat.apply(MatrixEvent::Session(s));
            }
            MatrixEvent::Session(s @ pa_matrix::session::SessionSignal::Ready { .. }) => {
                ui.chat.apply(MatrixEvent::Session(s));
                if let Some(t) = ui.pending_dm.take() {
                    ui.chat.open_dm(&t);
                }
            }
            MatrixEvent::Stopped => {
                link.service = None;
                link.events = None;
                return;
            }
            other => ui.chat.apply(other),
        }
    }
    if *unread != ui.chat.unread_total {
        *unread = ui.chat.unread_total;
        commands.insert_resource(MatrixUnread(*unread));
    }
}

fn media_answer(ui: &mut MatrixUi, key: String, result: Result<Media, String>) {
    if key.starts_with("copy:") {
        match result {
            Ok(Media::Image(img)) => {
                ui.media.put_copy(key.clone(), img);
                ui.chat.fx.push(Fx::CopyImage(key));
            }
            Ok(Media::Bytes(_)) => {}
            Err(e) => ui.chat.toast(e),
        }
        return;
    }
    let Some((key, bytes)) = ui.media.on_media(key, result) else {
        return;
    };
    let Some(at) = ui.chat.saves.iter().position(|s| s.key == key) else {
        return;
    };
    let save = ui.chat.saves.remove(at);
    let plain = key.strip_prefix("save:").unwrap_or(&key).to_owned();
    ui.media.downloading.remove(&plain);
    match bytes {
        Ok(b) => files::download(&save.name, b.to_vec()),
        Err(e) => {
            ui.media.file_errors.insert(plain, e.clone());
            ui.chat.toast(e);
        }
    }
}

fn take_open_requests(mut rx: MessageReader<OpenMatrix>, mut panels: ResMut<Panels>, mut ui: ResMut<MatrixUi>) {
    for m in rx.read() {
        panels.open(PANEL);
        if let Some(t) = &m.target {
            if matches!(ui.chat.phase, Phase::Ready { .. }) {
                ui.chat.open_dm(t);
            } else if crate::state::is_mxid(t) {
                // MATRIX-17: remembered and replayed after the next sign-in.
                ui.pending_dm = Some(t.clone());
            }
        }
    }
    if platform::take_notification_click() {
        panels.open(PANEL);
    }
}

fn take_drops(mut rx: MessageReader<FileDragAndDrop>, panels: Res<Panels>, mut ui: ResMut<MatrixUi>) {
    for ev in rx.read() {
        #[cfg(not(target_arch = "wasm32"))]
        if let FileDragAndDrop::DroppedFile { path_buf, .. } = ev
            && panels.is_open(PANEL)
            && let Some(key) = ui.chat.open_key.clone()
        {
            let path = path_buf.clone();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let task = pa_client_core::http::spawn_future(async move {
                match files::read_capped(path).await {
                    Ok(bytes) => vec![PickedFile {
                        name,
                        mime: String::new(),
                        bytes,
                    }],
                    Err(_) => Vec::new(),
                }
            });
            ui.reads.push((key, task));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (ev, &panels, &mut ui);
    }
}

/// A paste into the message box (Ctrl+V; Cmd+V on macOS) with a picture or copied files on the
/// clipboard offers it as an attachment — the same `Send this picture?` dialog as 📎 and a drop,
/// where Enter sends (native/ acfb8007). With only text on the clipboard nothing happens here and
/// the text is pasted as always. Desktop only: the browser's paste event carries no files into the
/// canvas, so there the behaviour is unchanged.
#[cfg(not(target_arch = "wasm32"))]
fn take_paste(
    mut keys: MessageReader<bevy::input::keyboard::KeyboardInput>,
    held: Res<ButtonInput<KeyCode>>,
    mut contexts: EguiContexts,
    panels: Res<Panels>,
    mut ui: ResMut<MatrixUi>,
) -> Result {
    use bevy::input::keyboard::Key;
    let command = if cfg!(target_os = "macos") {
        held.any_pressed([KeyCode::SuperLeft, KeyCode::SuperRight])
    } else {
        held.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
    };
    // Every message is read (not `any`, which would stop early and leave the rest for next frame).
    let mut pasted = false;
    for k in keys.read() {
        pasted |= k.state.is_pressed()
            && !k.repeat
            && (k.key_code == KeyCode::KeyV
                || matches!(&k.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("v")));
    }
    if !pasted || !command || !panels.is_open(PANEL) || ui.chat.pending_file.is_some() {
        return Ok(());
    }
    let Some(key) = ui.chat.open_key.clone() else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    if !ctx.memory(|m| m.has_focus(view::room::composer_id())) {
        return Ok(());
    }
    let Some(clip) = files::clipboard_attachment() else {
        return Ok(());
    };
    ui.paste_restore = Some(ui.chat.composer.text.clone());
    ui.reads.push((key, files::pasted(clip)));
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn take_paste() {}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    mut docks: ResMut<pa_client_core::Docks>,
    mut ui_res: ResMut<MatrixUi>,
    link: Res<MatrixLink>,
    windows: Query<&Window, With<PrimaryWindow>>,
    time: Res<Time<Real>>,
    mut images: ResMut<Assets<Image>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let ui = &mut *ui_res;
    ui.chat.now = time.elapsed_secs_f64();
    let open = panels.is_open(PANEL);
    let shown_room = ui.chat.open_key.as_ref().filter(|_| open).map(|k| k.room_id.clone());
    ui.media.set_room(shown_room.as_deref(), ui.chat.now);
    ui.media
        .upload(&mut images, |id| contexts.add_image(bevy_egui::EguiTextureHandle::Weak(id)));
    let app_visible = windows.single().map(|w| w.focused && w.visible).unwrap_or(true);
    let mut dock_w = 0.0;
    if open {
        if let Some(e) = &link.error {
            let mut keep = true;
            pa_client_core::kit::panel(
                &ctx,
                "pa-mx-error",
                "Matrix",
                &mut keep,
                egui::pos2(12.0, 60.0),
                320.0,
                |u| {
                    u.label(e.as_str());
                },
            );
            if !keep {
                panels.close(PANEL);
            }
        } else {
            let drawn = view::panel(
                &ctx,
                &mut ui.chat,
                view::Frame {
                    media: &mut ui.media,
                    recents: &mut ui.recents,
                    app_visible,
                    width: ui.width,
                },
            );
            if drawn.open {
                dock_w = drawn.dock;
            } else {
                panels.close(PANEL);
            }
            ui.note_width(drawn.width, ctx.input(|i| i.pointer.any_down()));
        }
    }
    ui.undo_pasted_text();
    if docks.left != dock_w {
        docks.left = dock_w;
    }
    finish_picks(ui);
    ui.chat.sync_open();
    // What the reader attends to decides notifications (MATRIX-90).
    let attention = Attention {
        panel_open: open,
        app_focused: app_visible,
        open_room_id: shown_room,
    };
    if ui.attention.as_ref() != Some(&attention) {
        ui.chat.send(MatrixCommand::SetAttention(attention.clone()));
        ui.attention = Some(attention);
    }
    for fx in std::mem::take(&mut ui.chat.fx) {
        match fx {
            Fx::OpenUrl(u) => ctx.open_url(egui::OpenUrl::new_tab(u)),
            Fx::CopyText(t) => files::copy_text(&ctx, &t),
            Fx::CopyImage(k) => copy_image(&ctx, ui, &k),
            Fx::Pick(p) => {
                let accept = match p {
                    PickFor::KeyFile => Accept::Text,
                    PickFor::Avatar => Accept::Picture,
                    PickFor::Attachment(_) => Accept::Any,
                };
                ui.picks.push((p, files::pick(accept)));
            }
            Fx::Save { name, bytes } => files::download(&name, bytes),
            Fx::ClosePanel => panels.close(PANEL),
            Fx::AskNotifyPermission => platform::ask_notify_permission(),
        }
    }
    if let Some(s) = &link.service {
        for c in ui.chat.out.drain(..) {
            s.send(c);
        }
    } else {
        ui.chat.out.clear();
    }
    if ui.recents_dirty() {
        let json = ui.recents.to_json();
        let _ = ui.kv.write(RECENTS_KEY, json.as_bytes());
    }
    Ok(())
}

impl MatrixUi {
    /// A paste became an attachment: whatever text form the clipboard also had is taken out of the
    /// message box (and its draft) again.
    fn undo_pasted_text(&mut self) {
        let Some(before) = self.paste_restore.take() else {
            return;
        };
        if self.chat.composer.text == before {
            return;
        }
        if !matches!(self.chat.composer.mode, crate::state::ComposerMode::Edit { .. })
            && let Some(k) = self.chat.open_key.clone()
        {
            self.chat.drafts.insert(k, before.clone());
        }
        self.chat.composer.text = before;
    }

    /// Takes the dock's width after a frame; writes it once the pointer is let go.
    fn note_width(&mut self, width: f32, pointer_down: bool) {
        if width <= 0.0 {
            return;
        }
        let w = width.round();
        if self.width.map(f32::round) != Some(w) {
            // Only a drag is the reader's choice. The first frame of a run with no stored width
            // learns the default, and a window too narrow for the stored width clamps it, and
            // neither may overwrite what was stored.
            if self.width.is_some() && pointer_down {
                self.width_unsaved = true;
            }
            self.width = Some(w);
        }
        if self.width_unsaved && !pointer_down {
            self.save_width();
        }
    }

    /// Writes an unsaved width (`pa-mx-win-w`, whole pixels).
    fn save_width(&mut self) {
        if !std::mem::take(&mut self.width_unsaved) {
            return;
        }
        if let Some(w) = self.width {
            let _ = self.kv.write(WIDTH_KEY, format!("{}px", w.round()).as_bytes());
        }
    }

    fn recents_dirty(&mut self) -> bool {
        if self.recents.0 == self.recents_saved {
            return false;
        }
        self.recents_saved = self.recents.0.clone();
        true
    }
}

fn copy_image(ctx: &egui::Context, ui: &mut MatrixUi, key: &str) {
    if key.starts_with("copy:") {
        // The picture arrived: onto the clipboard (MATRIX-65).
        if let Some(img) = ui.media.take_copy(key) {
            ctx.copy_image(crate::media::to_color_image(&img));
            ui.chat.toast(crate::state::PICTURE_COPIED);
        }
        return;
    }
    // Fetch the original as a picture and copy it when it lands.
    // The viewer's key is `view:` plus a message picture's own (encrypted address included, found
    // by that) or `full:` plus a room picture's address.
    let plain = key.strip_prefix("full:").or_else(|| key.strip_prefix("view:")).unwrap_or(key);
    let content = ui
        .chat
        .timeline()
        .and_then(|t| {
            t.rows.iter().find_map(|r| match &r.kind {
                pa_matrix::model::RowKind::Message { image: Some(i), .. } if crate::media::image_key(i) == plain => {
                    Some((**i).clone())
                }
                _ => None,
            })
        })
        .or_else(|| {
            key.strip_prefix("full:").map(|mxc| pa_matrix::model::attach::ImageContent {
                body: "picture".into(),
                mimetype: String::new(),
                size: 0.0,
                w: None,
                h: None,
                url: Some(mxc.to_owned()),
                file: None,
            })
        });
    match content {
        Some(c) => ui.chat.send(MatrixCommand::FetchImage {
            key: format!("copy:{key}"),
            content: c,
        }),
        None => ui.chat.toast("Couldn\u{2019}t copy the picture."),
    }
}

fn finish_picks(ui: &mut MatrixUi) {
    let mut i = 0;
    while i < ui.picks.len() {
        if let Some(files) = pa_client_core::http::poll(&mut ui.picks[i].1) {
            let (purpose, _) = ui.picks.remove(i);
            match purpose {
                PickFor::Attachment(key) => {
                    let list = files.into_iter().map(|f| (f.name, f.mime, f.bytes)).collect();
                    ui.chat.offer_file(key, list);
                }
                PickFor::KeyFile => {
                    if let Some(f) = files.into_iter().next() {
                        view::session::key_file_picked(&mut ui.chat, f.name, f.bytes);
                    }
                }
                PickFor::Avatar => {
                    if let Some(f) = files.into_iter().next() {
                        ui.chat.set_avatar(f.bytes);
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    let mut i = 0;
    while i < ui.reads.len() {
        if let Some(files) = pa_client_core::http::poll(&mut ui.reads[i].1) {
            let (key, _) = ui.reads.remove(i);
            let list = files.into_iter().map(|f| (f.name, f.mime, f.bytes)).collect();
            ui.chat.offer_file(key, list);
        } else {
            i += 1;
        }
    }
}

fn shutdown_on_exit(mut exit: MessageReader<AppExit>, link: Res<MatrixLink>, mut ui: ResMut<MatrixUi>) {
    if exit.read().next().is_none() {
        return;
    }
    // A quit while the grip is still held keeps the width too.
    ui.save_width();
    if let Some(s) = &link.service {
        // Stops sync and releases the store lock; nothing is deleted (MATRIX-07).
        s.send(MatrixCommand::Shutdown);
    }
}
