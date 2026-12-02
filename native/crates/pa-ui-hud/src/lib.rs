//! In-world chrome (wave 4): the chat panel, slash parsing and client-side commands, line rendering
//! with linkify, ambient lines and history replay, the online list, the HUD strip, the hover
//! tooltip, the portal picker, the television dialog, the race HUD with per-block change guards,
//! the boards and the perf overlay.
//!
//! Views are pure: [`Hud::show`] draws from a [`pa_scene::SceneView`] and the [`HudState`] and
//! returns [`Intent`]s; only pa-app executes them (a room message, a scene action, an HTTP upload,
//! opening a window). What the scene raises for the chrome ([`pa_scene::SceneIntent::Chat`],
//! `Deliver(OnlineUsers)`, `Open(Tv | PetScores | RaceBoard)`, `TogglePerf`) goes through
//! [`HudState::on_scene_intent`].
//!
//! World-anchored text (names over heads, speech bubbles, the kart prompt) is not drawn here: the
//! scene places it ([`pa_scene::Overlays`]) and pa-drawlist rasterises it into the world atlas.

pub mod boards;
pub mod chat;
pub mod linkify;
mod look;
pub mod online;
pub mod perf_overlay;
pub mod portal;
pub mod race_hud;
mod strip;
pub mod tooltip;
pub mod tv_dialog;

use pa_kit::{KitIntent, ModalStack};
use pa_scene::{DialogRequest, RaceAction, SceneIntent, SceneView};
use pa_wire::{ClientMsg, ServerMsg};

pub use strip::{BUTTON as STRIP_BUTTON, CHAT_TITLE, HUD_BOTTOM, ONLINE_TITLE};

/// What the HUD asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects (copy, open a link, repaint later).
    Kit(KitIntent),
    /// A room message (`chat`, `command`).
    Send(ClientMsg),
    /// A race HUD button: pa-app calls `Scene::race_action`, which mirrors what must be local
    /// (the kart spec, the sound setting) and returns the message to send (WIRE-44: the speaker is
    /// never a race message).
    Race(RaceAction),
    /// A portal destination: pa-app calls `Scene::portal_go`, which closes the picker and sends
    /// `portalGo {zone}`.
    PortalGo(String),
    /// The portal picker's Cancel: pa-app calls `Scene::portal_cancel`.
    PortalCancel,
    /// Upload a packed TV picture: `POST /tv/screen` with `content-type: image/png`, `header` as
    /// `x-pixel-tv` and `packed.png` as the body.
    TvUpload {
        /// The ticket the room issued.
        ticket: String,
        /// The exact `x-pixel-tv` header value.
        header: String,
        /// The packed picture.
        packed: pa_media::tv::PackedTv,
    },
    /// Switch the television off: `POST /tv/screen/clear` with `header` as `x-pixel-tv`, no body.
    TvClear {
        /// The ticket.
        ticket: String,
        /// The exact `x-pixel-tv` header value, `{"ticket":"…"}`.
        header: String,
    },
    /// Choose a picture file for the television dialog (`image/*,.gif`); answer with
    /// [`tv_dialog::TvDialog::begin_pack`] and [`tv_dialog::TvDialog::packed`].
    PickTvFile,
    /// Close the open panel dialog (`pa_kit::close_pa_dialog`): an operation of the television
    /// dialog succeeded.
    ClosePaDialog,
    /// Open the admin site (`/admin-site`, admins).
    OpenAdminSite,
    /// Restart the session (`/reload`).
    Reload,
    /// Open the Matrix panel (optionally a direct chat with this id).
    OpenMatrix(Option<String>),
}

/// HUD state across frames.
#[derive(Debug, Clone)]
pub struct HudState {
    /// Chat panel.
    pub chat: chat::ChatState,
    /// Online list.
    pub online: online::OnlineState,
    /// Race HUD (last built content).
    pub race: race_hud::RaceHudState,
    /// What changed in the race HUD at the last [`Hud::show`].
    pub race_changes: race_hud::BlockChanges,
    /// Perf overlay on (F8, `?perf=1`).
    pub perf: bool,
    /// The numbers the perf overlay shows (the host refreshes them while the loop runs).
    pub perf_numbers: perf_overlay::PerfNumbers,
    /// The open television dialog, if any.
    pub tv: Option<tv_dialog::TvDialog>,
    /// Width of the left docked window, px.
    pub dock_l: f32,
    /// Width of the right docked window, px.
    pub dock_r: f32,
    /// The widest a corner panel may be (`hud-gap - 1rem`); `f32::INFINITY` = unconstrained.
    pub hud_gap: f32,
    /// Enter may open the chat (no arcade, no Matrix composer, no dialog owns the keyboard).
    pub can_focus_chat: bool,
    /// The clocks, set by the host each frame.
    pub now: chat::Now,
    saved_size: (f32, f32),
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            chat: chat::ChatState::default(),
            online: online::OnlineState::default(),
            race: race_hud::RaceHudState::default(),
            race_changes: race_hud::BlockChanges::default(),
            perf: false,
            perf_numbers: perf_overlay::PerfNumbers::default(),
            tv: None,
            dock_l: 0.0,
            dock_r: 0.0,
            hud_gap: f32::INFINITY,
            can_focus_chat: true,
            now: chat::Now {
                mono_ms: 0.0,
                epoch_ms: 0.0,
            },
            saved_size: (chat::DEFAULT_WIDTH, chat::DEFAULT_LOG_HEIGHT),
        }
    }
}

impl HudState {
    /// Opens the chat (closing the online list: they share the corner).
    pub fn open_chat(&mut self) {
        self.online.open = false;
        self.chat.open_panel(self.now);
    }

    /// Opens the online list (closing the chat).
    pub fn open_online(&mut self) {
        self.chat.close_panel();
        self.online.open = true;
    }

    /// The HUD button of the chat: a toggle.
    pub fn toggle_chat(&mut self) {
        if self.chat.open {
            self.chat.close_panel();
        } else {
            self.open_chat();
        }
    }

    /// The HUD button of the online list: a toggle.
    pub fn toggle_online(&mut self) {
        if self.online.open {
            self.online.open = false;
        } else {
            self.open_online();
        }
    }

    /// F8: the perf overlay.
    pub fn toggle_perf(&mut self) {
        self.perf = !self.perf;
    }

    /// The game must not see keys while the chat input has focus.
    pub fn wants_keyboard(&self) -> bool {
        self.chat.focused
    }

    /// The chat panel's size when the user has resized it since the last call (width, log
    /// height), for the host to persist (`pa-chat-w`, `pa-chat-h`).
    pub fn take_chat_size_changed(&mut self) -> Option<(f32, f32)> {
        let now = (self.chat.width, self.chat.log_height);
        (now != self.saved_size).then(|| {
            self.saved_size = now;
            now
        })
    }

    /// What the scene raised for the chrome. Returns `true` when this consumed the intent.
    ///
    /// Chat lines and system lines, the `onlineUsers` push, the television, scuffle and timing
    /// dialogs (opened on the app's modal stack) and the perf toggle. Everything else is the
    /// app's, and the portal picker is read from the view.
    pub fn on_scene_intent(&mut self, intent: &SceneIntent, stack: &mut ModalStack) -> bool {
        match intent {
            SceneIntent::Chat(ev) => self.chat.on_event(ev, self.now),
            SceneIntent::Deliver(ServerMsg::OnlineUsers(v)) => self.online.set_users(v),
            SceneIntent::TogglePerf => self.toggle_perf(),
            SceneIntent::Open(DialogRequest::Tv { ticket, showing }) => {
                self.tv = Some(tv_dialog::TvDialog::open(stack, ticket, *showing));
            }
            SceneIntent::Open(DialogRequest::PetScores(v)) => {
                boards::open_scuffle(stack, v);
            }
            SceneIntent::Open(DialogRequest::RaceBoard { season, records }) => {
                boards::open_timing(stack, season, records.as_ref());
            }
            SceneIntent::Open(DialogRequest::Portal(_)) => {}
            _ => return false,
        }
        true
    }
}

/// The HUD.
pub struct Hud;

impl Hud {
    /// Draws all in-world chrome and returns what it asks for.
    pub fn show(ctx: &egui::Context, view: &SceneView, state: &mut HudState) -> Vec<Intent> {
        let mut out = Vec::new();
        let screen = ctx.content_rect();
        let max_w = (screen.width() * 0.46).min(state.hud_gap - pa_kit::tokens::REM);
        let identity = view.identity.as_ref();
        let is_admin = identity.is_some_and(|i| i.is_admin);

        // Enter opens the chat from anywhere nothing else owns the keyboard.
        if !state.chat.open
            && state.can_focus_chat
            && !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        {
            state.open_chat();
        }

        let clicks = strip::show_strip(
            ctx,
            state.dock_l,
            state.chat.open,
            state.online.open,
            state.chat.unread,
        );
        if clicks.chat {
            state.toggle_chat();
        }
        if clicks.online {
            state.toggle_online();
        }

        let cv = chat::ChatView {
            is_admin,
            identity_known: identity.is_some(),
            now: state.now,
            dock_l: state.dock_l,
            max_width: max_w,
        };
        out.extend(chat::show_chat(ctx, &mut state.chat, &cv));
        let me = identity.map(|i| i.user_id.as_str()).unwrap_or("");
        out.extend(online::show_online(
            ctx,
            &mut state.online,
            &view.zone,
            me,
            state.dock_l,
            max_w,
        ));

        if let Some(tip) = &view.overlays.tooltip {
            tooltip::show_tooltip(ctx, tip, state.dock_l);
        }
        if let Some(p) = &view.portal_picker {
            out.extend(portal::show_portal(ctx, p));
        }

        state.race_changes = state.race.update(view.race_model.as_ref());
        if let Some(c) = &state.race.content {
            race_hud::set_column(ctx, state.dock_l, state.dock_r);
            out.extend(race_hud::show_race_hud(ctx, c));
        }

        if state.perf {
            perf_overlay::show(ctx, &state.perf_numbers);
        }

        if state.tv.as_ref().is_some_and(tv_dialog::TvDialog::is_gone) {
            state.tv = None;
        }
        if let Some(tv) = &state.tv {
            out.extend(tv.drain());
        }
        out
    }
}
