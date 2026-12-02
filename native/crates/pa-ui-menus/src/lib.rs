//! Menus and settings (wave 5): the top bar and its exactly-one-popover machine, zone quick travel,
//! the Space panel and zone settings (embedding pa-admin's widgets), both sides of the invite flow,
//! help, the settings panel (identity, password, token, SSO, TOTP with QR, toggles, warp style,
//! helmets, updates) and the zone pets editor.
//!
//! Views are pure: [`TopBar::show`] draws from a [`SceneView`] and the [`MenuState`] and returns
//! [`Intent`]s; only pa-app executes them (a room message, an account route, a scene action, the
//! updater). What the scene raises for these panels goes through [`MenuState::on_scene_intent`];
//! the answers of the calls they asked for come back through [`MenuState::on_account_reply`],
//! [`MenuState::on_admin_reply`], [`MenuState::on_sso_end`] and [`MenuState::on_update_event`].
//!
//! Where the original is a browser, the differences are these and nothing else: dialogs are the
//! kit's modal stack (owned here, drawn by `TopBar::show`), `window.open` is a kit `OpenLink`, and
//! the SSO poll loop is the host's (`SsoPoll` and `on_sso_end`), because a pure view has no clock.
//! Zone travel after an accepted invite is the SCENE's (`zoneInviteAccepted` -> `go_to_zone` ->
//! `Restart`): nothing here travels on its own except the `Go` buttons, which emit
//! [`Intent::GoToZone`].

mod bar;
mod dialogs;
mod form;
mod help;
mod look;
mod settings;
mod space;

use std::collections::HashMap;

use egui::{Align2, Area, Context, Id, Order, Rect, vec2};
use pa_kit::KitIntent;
use pa_kit::dialogs::DialogResult;
use pa_kit::tokens::REM;
use pa_scene::{DialogRequest, SceneIntent, SceneView};
use pa_shared::js;
use pa_wire::{ClientMsg, ServerMsg};

pub use bar::{BarAction, BarInfo, badge_text, matrix_title, mic_title};
pub use dialogs::{Dialogs, Qr, Then, TotpExtra, TotpStep, group_secret};
pub use help::{HelpPanel, SECTIONS as HELP_SECTIONS};
pub use settings::{
    CHECK_LABEL, SettingsPanel, SsoEnd, SsoLink, TotpState, UpdateEvent, UpdateUi,
    recovery_message, skin_label, sso_button_text, sso_hint, sso_state_text, totp_hint,
    totp_state_text,
};
pub use space::{
    ARRIVE_STATUS, EMPTY_NAME, PetsCard, RowControls, SpacePanel, Who, ZoneDlg, invite_sent_line,
    pet_count, pet_roster, pets_message, privacy_hint, privacy_label, row_controls,
};

use bar::{BarClick, MenuClick};

/// Which popover is open; opening one closes any other (UI-27, UI-28). The Audio, Assets and Time
/// panels are drawn by other crates; the bar only owns their buttons and this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Popover {
    /// None.
    #[default]
    None,
    /// The audio panel (`audio`).
    Audio,
    /// The ☰ main menu (`more`).
    Menu,
    /// Zone quick travel (`zone`).
    Zones,
    /// Space panel (`space`).
    Space,
    /// The assets browser (`assets`).
    Assets,
    /// The time clock (`time`).
    Time,
    /// Settings.
    Settings,
    /// Help (Controls).
    Help,
}

impl Popover {
    /// Left-hand popovers; the rest hang from the right edge.
    pub fn is_left(self) -> bool {
        matches!(
            self,
            Popover::Audio | Popover::Zones | Popover::Space | Popover::Assets
        )
    }
}

/// Menu state.
#[derive(Default)]
pub struct MenuState {
    /// The open popover.
    pub open: Popover,
    /// Settings drafts.
    pub settings: SettingsPanel,
    /// Space panel state.
    pub space: SpacePanel,
    /// What the host tells the bar.
    pub bar: BarInfo,
    /// The toolbar is collapsed (in-memory only, never persisted).
    pub collapsed: bool,
    /// The character editor is open: a menu change first asks it to confirm leaving.
    pub editor_open: bool,
    /// Rectangles the outside-click rule must not treat as outside (`pa-chars`, `pa-furn`,
    /// `pa-floor-ed`, `pa-c-import`, the open Audio / Assets / Time panels, ...). The host sets
    /// them each frame.
    pub exempt: Vec<Rect>,
    /// Skin id -> texture of its front standing frame, for the swatches (the host's atlas).
    pub thumbs: HashMap<String, egui::TextureId>,
    /// The dialogs these panels open.
    pub dialogs: Dialogs,
    /// Forces the scroll offset of the open popover for as long as it is set (a picture of its
    /// lower half; the offset the original reports for its own end). `None` leaves the scrolling to the viewer.
    pub scroll_y: Option<f32>,
    logged_in: bool,
}

impl MenuState {
    /// Toggles a popover (exactly one open): the state change alone, no side effects.
    pub fn toggle(&mut self, p: Popover) {
        self.open = if self.open == p { Popover::None } else { p };
    }

    /// A click outside closes the popover.
    pub fn click_outside(&mut self) {
        self.open = Popover::None;
    }

    /// `setMenu(menu)` (UI-28): with the editor open it asks to leave first; otherwise shows
    /// exactly the matching popover and runs its side effects (`space` -> `requestZones`,
    /// `settings` -> the SSO and TOTP re-fetch).
    pub fn set_menu(&mut self, target: Popover) -> Vec<Intent> {
        if self.editor_open {
            return vec![Intent::LeaveEditor(target)];
        }
        self.apply_menu(target)
    }

    /// The toggle rule on top of [`set_menu`](Self::set_menu): clicking the active button closes.
    pub fn toggle_menu(&mut self, p: Popover) -> Vec<Intent> {
        let target = if self.open == p { Popover::None } else { p };
        self.set_menu(target)
    }

    /// Applies a menu change after the editor agreed to be left (`Intent::LeaveEditor` answered
    /// yes), or directly when no editor is open.
    pub fn apply_menu(&mut self, target: Popover) -> Vec<Intent> {
        self.editor_open = false;
        self.open = target;
        match target {
            // WIRE-52: opening Space is one of only three points where the zone list refreshes.
            Popover::Space => vec![Intent::Send(ClientMsg::RequestZones)],
            Popover::Settings => self.settings.refresh_account(self.logged_in),
            _ => Vec::new(),
        }
    }

    /// What the scene raised for these panels. `Some` when consumed (with what to do about it).
    pub fn on_scene_intent(
        &mut self,
        intent: &SceneIntent,
        view: &SceneView,
    ) -> Option<Vec<Intent>> {
        match intent {
            SceneIntent::Deliver(ServerMsg::ZoneMembers(v)) => {
                self.space.on_zone_members(v, view, &mut self.dialogs);
            }
            SceneIntent::Deliver(ServerMsg::UserList(v)) => self.space.on_user_list(v),
            SceneIntent::Deliver(ServerMsg::ZoneInviteSent(v)) => {
                self.space.on_invite_sent(v, &self.dialogs);
            }
            SceneIntent::Open(DialogRequest::InvitePrompt {
                zone_id,
                zone_label,
                from_name,
            }) => {
                self.dialogs.confirm(
                    "Zone invite",
                    &format!("{from_name} invites you into their zone \u{201c}{zone_label}\u{201d}. Join now?"),
                    "Join",
                    false,
                    Then::InviteJoin(zone_id.clone()),
                );
            }
            // A press on the world closes the popover and is still a world click.
            SceneIntent::DismissPopovers => self.open = Popover::None,
            SceneIntent::IdentityApplied | SceneIntent::SettingsApplied => {
                self.logged_in = view
                    .identity
                    .as_ref()
                    .is_some_and(|i| !i.user_id.is_empty());
                if self.open == Popover::Settings {
                    return Some(self.settings.refresh_account(self.logged_in));
                }
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    /// The answer of an [`Intent::Account`] call.
    pub fn on_account_reply(
        &mut self,
        path: &str,
        result: Result<serde_json::Value, pa_net::NetError>,
    ) -> Vec<Intent> {
        self.settings
            .on_account_reply(path, result, &mut self.dialogs)
    }

    /// The answer of an [`Intent::Admin`] call: the widgets of the zone dialogs take their own.
    pub fn on_admin_reply(&mut self, id: u64, r: &pa_net::routes::admin::ApiResult) {
        self.space.on_admin_reply(id, r);
    }

    /// How the single-sign-on poll ended.
    pub fn on_sso_end(&mut self, end: SsoEnd) -> Vec<Intent> {
        self.settings.on_sso_end(end, &mut self.dialogs)
    }

    /// The updater answered.
    pub fn on_update_event(&mut self, ev: UpdateEvent) -> Vec<Intent> {
        self.settings.on_update_event(ev, &mut self.dialogs)
    }

    /// Answered dialogs turned into what they mean.
    fn answers(&mut self) -> Vec<Intent> {
        let mut out = Vec::new();
        for (then, r) in self.dialogs.poll() {
            let yes = matches!(r, DialogResult::Ok(_));
            let first = match &r {
                DialogResult::Ok(v) => v.first().cloned().unwrap_or_default(),
                DialogResult::Cancel => String::new(),
            };
            match then {
                Then::DeleteZone(id) if yes => out.push(Intent::Send(ClientMsg::DeleteZone(id))),
                Then::RenameZone(id) if yes => {
                    let name = js::trim(&first).to_owned();
                    if name.is_empty() {
                        out.push(Intent::Status(EMPTY_NAME.to_owned()));
                    } else {
                        out.push(Intent::Send(ClientMsg::EditZone {
                            id,
                            label: Some(name),
                            arrive: None,
                        }));
                    }
                }
                Then::InviteJoin(zone_id) => out.push(Intent::Send(ClientMsg::ZoneInviteRespond {
                    zone_id,
                    accept: yes,
                })),
                Then::RegenerateToken if yes => {
                    out.push(Intent::Send(ClientMsg::RegenerateAgentToken));
                }
                Then::SsoDisconnect if yes => out.push(Intent::Account {
                    method: "POST",
                    path: settings::SSO_DISCONNECT.to_owned(),
                    body: None,
                }),
                Then::Totp(step) => out.extend(self.settings.on_totp_answer(step, r)),
                Then::RecoveryCodes(codes) if yes => {
                    out.push(Intent::Kit(KitIntent::Copy(codes.join("\n"))));
                }
                Then::TemplateName if yes => {
                    let name = js::trim(&first).to_owned();
                    if !name.is_empty() {
                        out.push(Intent::Send(ClientMsg::AvatarToTemplate(name)));
                    }
                }
                Then::UpdateConfirm => out.extend(self.settings.on_update_answer(yes)),
                Then::ChangeServer if yes => out.push(Intent::ChangeServer),
                _ => {}
            }
        }
        out
    }
}

/// What the menus ask for.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects (clipboard, open a link, repaint later).
    Kit(KitIntent),
    /// Room message.
    Send(ClientMsg),
    /// Admin widget intents (zone password, zone admins): run through `pa_admin::run_call`, answer
    /// with [`MenuState::on_admin_reply`].
    Admin(pa_admin::Intent),
    /// Travel to a zone (session restart): `Scene::go_to_zone`.
    GoToZone(String),
    /// Account HTTP route (TOTP/SSO) for pa-app to run; answer with
    /// [`MenuState::on_account_reply`].
    Account {
        /// Method.
        method: &'static str,
        /// Path.
        path: String,
        /// Body.
        body: Option<serde_json::Value>,
    },
    /// Run the SSO link poll (`pa_net::routes::account::sso_run`) and answer with
    /// [`MenuState::on_sso_end`].
    SsoPoll {
        /// The device code.
        device_code: String,
        /// Poll interval, ms (at least 1000).
        interval_ms: u64,
        /// Lifetime, ms.
        expires_ms: u64,
    },
    /// Stop the SSO poll (Cancel; the pairing just expires server-side).
    SsoCancel,
    /// Check for updates; answer with [`MenuState::on_update_event`].
    CheckUpdates,
    /// Download the update that was confirmed.
    DownloadUpdate,
    /// Install it and restart.
    InstallUpdate,
    /// Open the avatar creator (menus close).
    OpenAvatarCreator,
    /// Open the avatar editor on `me` (Back returns to Settings).
    OpenAvatarEditor,
    /// Open the admin overlay.
    OpenAdmin,
    /// `Log out` (the desktop sign-out flow, UI-13).
    LogOut,
    /// `Change server` was confirmed: sign out, clear the token and server URL, restart.
    ChangeServer,
    /// A bar button that is not a popover.
    Bar(BarAction),
    /// The camera-follow checkbox: `Scene::set_camera_follow`, which also sends the message.
    CameraFollow(bool),
    /// The volume slider moved: apply to the audio gate now (the message goes on release).
    VolumeLocal(f64),
    /// Remember (or forget) the pinned agent skin locally (`pa-viewer-char`).
    RememberSkin(Option<String>),
    /// `Set arrival point`: the next floor click sends `editZone {id, arrive}`.
    ArmArrivePick,
    /// Write the status line.
    Status(String),
    /// A menu change was blocked by the open character editor: ask it to confirm leaving, then call
    /// [`MenuState::apply_menu`] with this target.
    LeaveEditor(Popover),
}

/// The top bar.
pub struct TopBar;

const POPOVER_TOP: f32 = 3.7 * REM;
const GUTTER: f32 = 0.75 * REM;

impl TopBar {
    /// Draws the bar, whichever popover is open, the pets card and the dialogs.
    pub fn show(ctx: &Context, view: &SceneView, state: &mut MenuState) -> Vec<Intent> {
        let mut out = Vec::new();
        state.logged_in = view
            .identity
            .as_ref()
            .is_some_and(|i| !i.user_id.is_empty());
        state.settings.desktop = state.bar.desktop;
        let screen = ctx.content_rect();
        let mut rects: Vec<Rect> = Vec::new();

        // The bar.
        let width = (screen.width()
            - 2.0 * GUTTER
            - state.bar.dock_l
            - state.bar.dock_r
            - state.bar.side_panel_w)
            .max(200.0);
        // Never pushed back onto the screen: a row wider than the bar runs on to the right, and
        // what does not fit the window is cut off there, as it is in the original.
        let area = Area::new(Id::unique("pa-menubar"))
            .order(Order::Foreground)
            .constrain(false)
            .fixed_pos(egui::pos2(GUTTER + state.bar.dock_l, 0.6 * REM))
            .show(ctx, |ui| {
                ui.set_width(width);
                bar::draw_bar(ui, view, state.open, &state.bar, state.collapsed)
            });
        rects.push(area.response.rect);
        for c in area.inner {
            match c {
                BarClick::Toggle(p) => out.extend(state.toggle_menu(p)),
                BarClick::Menu => {
                    let t = if matches!(
                        state.open,
                        Popover::Menu | Popover::Settings | Popover::Help
                    ) {
                        Popover::None
                    } else {
                        Popover::Menu
                    };
                    out.extend(state.set_menu(t));
                }
                BarClick::Act(a) => out.push(Intent::Bar(a)),
            }
        }

        // The open popover.
        let w = (24.0 * REM).min(screen.width() * 0.94);
        let open = state.open;
        let mut closed = false;
        let mut follow: Vec<Intent> = Vec::new();
        let rect = match open {
            Popover::Menu => {
                let (r, c, clicks) = popover(
                    ctx,
                    "pa-pop-menu",
                    open,
                    &state.bar,
                    w,
                    "Menu",
                    state.scroll_y,
                    |ui| bar::draw_menu(ui, view, state.collapsed),
                );
                closed = c;
                for k in clicks {
                    match k {
                        MenuClick::Space => follow.extend(state.set_menu(Popover::Space)),
                        MenuClick::Assets => follow.extend(state.set_menu(Popover::Assets)),
                        MenuClick::Settings => follow.extend(state.set_menu(Popover::Settings)),
                        MenuClick::Help => follow.extend(state.set_menu(Popover::Help)),
                        MenuClick::Admin => follow.push(Intent::OpenAdmin),
                        MenuClick::LogOut => follow.push(Intent::LogOut),
                        MenuClick::Collapse => state.collapsed = !state.collapsed,
                    }
                }
                Some(r)
            }
            Popover::Zones => {
                let (r, c, go) = popover(
                    ctx,
                    "pa-pop-zones",
                    open,
                    &state.bar,
                    w,
                    "Travel",
                    state.scroll_y,
                    |ui| bar::draw_zone_list(ui, view),
                );
                closed = c;
                if let Some(z) = go {
                    follow.push(Intent::GoToZone(z));
                }
                Some(r)
            }
            Popover::Space => {
                let MenuState {
                    space,
                    dialogs,
                    bar,
                    scroll_y,
                    ..
                } = state;
                let (r, c, i) = popover(
                    ctx,
                    "pa-pop-space",
                    open,
                    bar,
                    w,
                    "Space",
                    *scroll_y,
                    |ui| space.show(ui, view, dialogs),
                );
                closed = c;
                follow.extend(i);
                Some(r)
            }
            Popover::Settings => {
                let MenuState {
                    settings,
                    dialogs,
                    bar,
                    thumbs,
                    scroll_y,
                    ..
                } = state;
                let (r, c, i) = popover(
                    ctx,
                    "pa-pop-settings",
                    open,
                    bar,
                    w,
                    "Settings",
                    *scroll_y,
                    |ui| settings.show(ui, view, dialogs, thumbs),
                );
                closed = c;
                follow.extend(i);
                Some(r)
            }
            Popover::Help => {
                let (r, c, ()) = popover(
                    ctx,
                    "pa-pop-help",
                    open,
                    &state.bar,
                    w,
                    "Controls",
                    state.scroll_y,
                    |ui| {
                        HelpPanel::show(ui);
                    },
                );
                closed = c;
                Some(r)
            }
            Popover::None | Popover::Audio | Popover::Assets | Popover::Time => None,
        };
        rects.extend(rect);
        if closed {
            out.extend(state.set_menu(Popover::None));
        }
        out.extend(follow);
        if state.space.close_requested || state.settings.close_requested {
            state.space.close_requested = false;
            state.settings.close_requested = false;
            state.open = Popover::None;
        }

        // The pets card: not modal, exempt from the outside-click rule.
        let (pets, pets_rect) = state.space.show_pets(ctx, view);
        out.extend(pets);
        rects.extend(pets_rect);

        // Dialogs and what their answers mean.
        let mut kit: Vec<KitIntent> = Vec::new();
        state.dialogs.stack.show(ctx, &mut kit);
        out.extend(kit.into_iter().map(Intent::Kit));
        let dialog_open = state.dialogs.is_open();
        out.extend(state.answers());
        out.extend(state.dialogs.drain_outbox());

        // UI-29: a press outside the bar, every popover, the dialogs and the exempt rectangles.
        if state.open != Popover::None && !dialog_open {
            let press = ctx.input(|i| {
                if i.pointer.any_pressed() {
                    i.pointer.interact_pos()
                } else {
                    None
                }
            });
            if let Some(p) = press
                && !rects
                    .iter()
                    .chain(state.exempt.iter())
                    .any(|r| r.contains(p))
            {
                state.click_outside();
            }
        }
        out
    }
}

/// One popover: an area under the bar, left or right by kind, in a scrolling `.pa-panel`.
fn popover<R>(
    ctx: &Context,
    id: &'static str,
    kind: Popover,
    bar: &BarInfo,
    width: f32,
    title: &str,
    scroll_y: Option<f32>,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> (Rect, bool, R) {
    let screen = ctx.content_rect();
    // `default_size`: the first (sizing) pass is limited to 600x400 otherwise, and a scroll area
    // inside would then shrink the area to that for good.
    let mut a = Area::new(Id::unique(id))
        .order(Order::Foreground)
        .constrain(true)
        .default_size(vec2(width, screen.height()));
    a = if kind.is_left() {
        a.fixed_pos(egui::pos2(GUTTER + bar.dock_l, POPOVER_TOP))
    } else {
        a.anchor(
            Align2::RIGHT_TOP,
            vec2(-(GUTTER + bar.dock_r + bar.side_panel_w), POPOVER_TOP),
        )
    };
    let mut closed = false;
    let mut result = None;
    let max_h = (screen.height() - 4.7 * REM).max(120.0);
    let out = a.show(ctx, |ui| {
        ui.set_width(width);
        closed = pa_kit::scroll_panel(ui, id, title, max_h, scroll_y, |ui| {
            result = Some(body(ui));
        });
    });
    (
        out.response.rect,
        closed,
        result.expect("the panel body always runs"),
    )
}

/// Warp style choices for the settings panel.
pub fn warp_choices() -> &'static [pa_shared::warp::WarpStyle] {
    pa_shared::warp::warp_styles()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_27_exactly_one_popover() {
        let mut s = MenuState::default();
        s.toggle(Popover::Menu);
        s.toggle(Popover::Settings);
        assert_eq!(s.open, Popover::Settings);
        s.toggle(Popover::Settings);
        assert_eq!(s.open, Popover::None);
        s.toggle(Popover::Zones);
        s.click_outside();
        assert_eq!(s.open, Popover::None);
    }
}
