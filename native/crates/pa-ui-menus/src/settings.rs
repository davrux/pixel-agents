//! The settings panel (UI-39..45, UI-48..51, UI-84, UI-88; WIRE-32..34): identity, display name,
//! password, agent token, single sign-on, two-factor, avatar, skins, toggles, warp style, helmets,
//! updates.
//!
//! The panel never touches the network. Plain account calls are [`Intent::Account`] and their
//! answers come back through [`SettingsPanel::on_account_reply`]; the single-sign-on poll is its
//! own intent pair because it is a loop with a clock. The server decides every answer
//! (`totpApi.ts`, the OIDC routes): this file renders them and forwards what was typed.

use std::collections::HashMap;

use egui::{
    Align, Color32, Id, Layout, Pos2, Rect, Role, Sense, Stroke, TextureId, Ui, UiBuilder,
    WidgetInfo, vec2,
};
use pa_kit::dialogs::DialogResult;
use pa_kit::tokens::*;
use pa_kit::{
    FieldLayout, FieldLook, KitIntent, TextField, TextHost, bevel_colored, house_label, seg_sized,
};
use pa_net::NetError;
use pa_net::routes::account as acct;
use pa_scene::SceneView;
use pa_shared::js;
use pa_shared::names::is_player_avatar_skin;
use pa_shared::race::{HelmetStyle, helmets};
use pa_shared::templates::TemplateData;
use pa_shared::warp::{is_warp_style_id, warp_styles};
use pa_wire::{ClientMsg, ViewerSettings};
use serde_json::{Value, json};

use crate::Intent;
use crate::dialogs::{Dialogs, Qr, Then, TotpExtra, TotpForm, TotpStep};
use crate::form::{
    self, BtnSpec, CODE_TEXT, COL_GAP, FIELD_W, HINT, HINT_GAP, LABEL, ROW_GAP, field_row,
    flex_row, hint_under_row, wrapped,
};

/// `GET /account/totp`.
pub const TOTP_PATH: &str = "/account/totp";
/// `POST /account/totp/setup`.
pub const TOTP_SETUP: &str = "/account/totp/setup";
/// `POST /account/totp/enable`.
pub const TOTP_ENABLE: &str = "/account/totp/enable";
/// `POST /account/totp/cancel`.
pub const TOTP_CANCEL: &str = "/account/totp/cancel";
/// `POST /account/totp/disable`.
pub const TOTP_DISABLE: &str = "/account/totp/disable";
/// `POST /account/totp/recovery`.
pub const TOTP_RECOVERY: &str = "/account/totp/recovery";
/// `GET /auth/oauth/link/status`.
pub const SSO_STATUS: &str = "/auth/oauth/link/status";
/// `POST /auth/oauth/link/start`.
pub const SSO_START: &str = "/auth/oauth/link/start";
/// `POST /auth/oauth/link/disconnect`.
pub const SSO_DISCONNECT: &str = "/auth/oauth/link/disconnect";

/// The state of two-factor sign-in (`GET /account/totp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotpState {
    /// On.
    pub enabled: bool,
    /// An enrolment is half done.
    pub pending: bool,
    /// Recovery codes left.
    pub recovery_left: u32,
    /// The account has a password.
    pub has_password: bool,
}

/// `Two-factor sign-in: on|off`.
pub fn totp_state_text(s: &TotpState) -> String {
    format!(
        "Two-factor sign-in: {}",
        if s.enabled { "on" } else { "off" }
    )
}

/// The hint under the two-factor block.
pub fn totp_hint(s: &TotpState) -> String {
    if !s.has_password {
        "Set a password first \u{2014} two-factor protects signing in with it. Single sign-on uses your provider\u{2019}s own.".to_owned()
    } else if s.enabled {
        format!(
            "Signing in with your password also asks for a code from your authenticator app. {} recovery code{} left.",
            s.recovery_left,
            if s.recovery_left == 1 { "" } else { "s" }
        )
    } else {
        "Ask for a code from an authenticator app (Aegis, Google Authenticator, 1Password, \u{2026}) whenever you sign in with your password.".to_owned()
    }
}

/// `GET /auth/oauth/link/status`, the fields the block reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsoLink {
    /// A provider is configured (the block shows only then).
    pub enabled: bool,
    /// Its label.
    pub label: String,
    /// This account is connected.
    pub linked: bool,
    /// Disconnecting is allowed.
    pub can_disconnect: bool,
    /// Why it is not.
    pub reason: Option<String>,
}

/// `<label>: waiting for your browser…` / `connected` / `not connected`.
pub fn sso_state_text(l: &SsoLink, linking: bool) -> String {
    if linking {
        format!("{}: waiting for your browser\u{2026}", l.label)
    } else if l.linked {
        format!("{}: connected", l.label)
    } else {
        format!("{}: not connected", l.label)
    }
}

/// The button of the block.
pub fn sso_button_text(l: &SsoLink, linking: bool) -> String {
    if linking {
        "Cancel".to_owned()
    } else if l.linked {
        "Disconnect".to_owned()
    } else {
        format!("Connect {}", l.label)
    }
}

/// The hint of the block.
pub fn sso_hint(l: &SsoLink, linking: bool, user_id: &str) -> String {
    if linking {
        format!(
            "Finish signing in to {} in the tab that opened, then confirm the connection there.",
            l.label
        )
    } else if l.linked {
        l.reason
            .clone()
            .unwrap_or_else(|| format!("Signing in with {} signs you in as {}.", l.label, user_id))
    } else {
        format!(
            "Connect your {} account and you can sign in with it instead of a password. Your avatar, agents and settings stay as they are.",
            l.label
        )
    }
}

/// How the single-sign-on poll ended (what `pa_net::routes::account::sso_run` answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SsoEnd {
    /// The server says the link exists.
    Done,
    /// Refused: the message the alert shows.
    Refused(String),
    /// The deadline passed: the block silently returns to its unlinked state.
    TimedOut,
}

/// What the updater told us (`desktopCheckForUpdates`, ui.md 3.20).
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateEvent {
    /// There is no updater in this build.
    NoUpdater,
    /// Download progress, percent.
    Progress(f64),
    /// `unsupported`, with the reason.
    Unsupported(String),
    /// `error`.
    Error(String),
    /// `none`: the published version.
    UpToDate(String),
    /// `available`: the version.
    Available(String),
    /// The download finished.
    Downloaded {
        /// Success.
        ok: bool,
        /// The reason when not.
        error: Option<String>,
    },
    /// Anything thrown; its message becomes the status.
    Failed(String),
}

/// The button and status of the update flow.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateUi {
    /// A run is in flight (the guard).
    pub busy: bool,
    /// The button's text.
    pub button: String,
    /// The status line, hidden until written.
    pub status: Option<String>,
    version: String,
}

impl Default for UpdateUi {
    fn default() -> Self {
        UpdateUi {
            busy: false,
            button: CHECK_LABEL.to_owned(),
            status: None,
            version: String::new(),
        }
    }
}

/// The idle button text.
pub const CHECK_LABEL: &str = "Check for updates";

/// What the settings panel keeps between frames.
#[derive(Debug, Clone)]
pub struct SettingsPanel {
    /// Display-name draft.
    pub name: String,
    /// Password draft.
    pub password: String,
    /// The `otpauth://` URI while enrolling.
    pub totp_uri: Option<String>,
    /// Running in the desktop app (Check for updates and Change server exist only there).
    pub desktop: bool,
    /// An action asked for every popover to close (Create, Edit); the owner clears it.
    pub close_requested: bool,
    name_seen: String,
    name_committed: String,
    mirror: ViewerSettings,
    seen: ViewerSettings,
    seen_sound: bool,
    /// Two-factor state; `None` hides the block (the call failed or has not answered).
    pub totp: Option<TotpState>,
    /// SSO link state; `None` hides the block.
    pub sso: Option<SsoLink>,
    /// A link flow is waiting for the browser.
    pub sso_linking: bool,
    totp_inflight: bool,
    sso_inflight: bool,
    extra: Option<TotpExtra>,
    /// The update flow.
    pub update: UpdateUi,
    /// Swatches have been scrolled / drawn at least once (tests).
    pub drawn: bool,
}

impl Default for SettingsPanel {
    fn default() -> Self {
        SettingsPanel {
            name: String::new(),
            password: String::new(),
            totp_uri: None,
            desktop: false,
            close_requested: false,
            name_seen: String::new(),
            name_committed: String::new(),
            // UI-88: the values shown before `settingsLoaded` arrives.
            mirror: ViewerSettings::default(),
            seen: ViewerSettings::default(),
            seen_sound: true,
            totp: None,
            sso: None,
            sso_linking: false,
            totp_inflight: false,
            sso_inflight: false,
            extra: None,
            update: UpdateUi::default(),
            drawn: false,
        }
    }
}

/// `skinLabel(c, all)`: the name, or the id when unnamed; the id in parentheses only when another
/// skin shares the name.
pub fn skin_label(id: &str, data: &TemplateData, all: &[(String, TemplateData)]) -> String {
    match data.name.as_deref().filter(|n| !n.is_empty()) {
        None => id.to_owned(),
        Some(name) => {
            let dup = all
                .iter()
                .any(|(o, d)| o != id && d.name.as_deref() == Some(name));
            if dup {
                format!("{name} ({id})")
            } else {
                name.to_owned()
            }
        }
    }
}

fn logged_in(view: &SceneView) -> bool {
    view.identity
        .as_ref()
        .is_some_and(|i| !i.user_id.is_empty())
}

/// `errorOf(data, fallback)` for a failed call: the server's text, else the fallback; a request
/// that never got an answer says the server could not be reached.
fn failure_text(e: &NetError, fallback: &str) -> String {
    match e {
        NetError::Status { reason, .. } if !reason.is_empty() => reason.clone(),
        NetError::Status { .. } => fallback.to_owned(),
        _ => acct::UNREACHABLE.to_owned(),
    }
}

fn get(path: &str) -> Intent {
    Intent::Account {
        method: "GET",
        path: path.to_owned(),
        body: None,
    }
}

fn post(path: &str, body: Option<Value>) -> Intent {
    Intent::Account {
        method: "POST",
        path: path.to_owned(),
        body,
    }
}

impl SettingsPanel {
    /// Opening Settings (and every identity or settings application while it is open) re-fetches
    /// the two blocks whose truth lives on the server (UI-88). A request still in flight is not
    /// asked twice.
    pub fn refresh_account(&mut self, logged_in: bool) -> Vec<Intent> {
        let mut out = Vec::new();
        if !logged_in {
            return out;
        }
        if !self.sso_inflight {
            self.sso_inflight = true;
            out.push(get(SSO_STATUS));
        }
        if !self.totp_inflight {
            self.totp_inflight = true;
            out.push(get(TOTP_PATH));
        }
        out
    }

    /// Takes the view's identity and settings when they changed (UI-40, UI-88). The display name
    /// field is not overwritten while it has focus.
    fn sync(&mut self, view: &SceneView, name_focused: bool) {
        if view.settings != self.seen {
            self.seen = view.settings.clone();
            self.mirror = view.settings.clone();
        }
        if view.sound_on != self.seen_sound {
            self.seen_sound = view.sound_on;
            self.mirror.sound_enabled = view.sound_on;
        }
        let shown = view.identity.as_ref().map_or("", |i| i.username.as_str());
        if shown != self.name_seen {
            self.name_seen = shown.to_owned();
            if !name_focused {
                self.name = shown.to_owned();
                self.name_committed = shown.to_owned();
            }
        }
    }

    /// Feeds the answer of an [`Intent::Account`] call. Refusal texts are the server's, verbatim.
    pub fn on_account_reply(
        &mut self,
        path: &str,
        result: Result<Value, NetError>,
        dlg: &mut Dialogs,
    ) -> Vec<Intent> {
        let mut out = Vec::new();
        match path {
            TOTP_PATH => {
                self.totp_inflight = false;
                self.totp = result.ok().map(|v| {
                    let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
                    TotpState {
                        enabled: b("enabled"),
                        pending: b("pending"),
                        recovery_left: v
                            .get("recoveryCodesLeft")
                            .and_then(Value::as_u64)
                            .unwrap_or(0) as u32,
                        has_password: b("hasPassword"),
                    }
                });
            }
            SSO_STATUS => {
                self.sso_inflight = false;
                self.sso = result.ok().map(|v| {
                    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
                    let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
                    SsoLink {
                        enabled: b("enabled"),
                        label: s("label").unwrap_or_default(),
                        linked: b("linked"),
                        can_disconnect: b("canDisconnect"),
                        reason: s("disconnectBlockedReason"),
                    }
                });
            }
            TOTP_SETUP => match result {
                Ok(v) => {
                    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
                    match (s("secret"), s("qrSvg")) {
                        (Some(secret), Some(_)) => {
                            let uri = s("uri").unwrap_or_default();
                            self.totp_uri = Some(uri.clone());
                            self.extra = Some(TotpExtra {
                                qr: Qr::new(&uri),
                                secret,
                            });
                            self.open_totp(dlg, TotpStep::Setup, None);
                        }
                        _ => dlg.alert("Two-factor sign-in", "Could not start the setup."),
                    }
                }
                Err(e) => dlg.alert(
                    "Two-factor sign-in",
                    &failure_text(&e, "Could not start the setup."),
                ),
            },
            TOTP_ENABLE | TOTP_DISABLE | TOTP_RECOVERY => {
                let step = match path {
                    TOTP_ENABLE => TotpStep::Setup,
                    TOTP_DISABLE => TotpStep::Off,
                    _ => TotpStep::Codes,
                };
                match result {
                    Ok(v) => {
                        if step != TotpStep::Off {
                            let codes: Vec<String> = v
                                .get("recoveryCodes")
                                .and_then(Value::as_array)
                                .map(|a| {
                                    a.iter()
                                        .filter_map(|c| c.as_str().map(str::to_owned))
                                        .collect()
                                })
                                .unwrap_or_default();
                            if !codes.is_empty() {
                                dlg.confirm_labels(
                                    "Recovery codes",
                                    &recovery_message(&codes),
                                    "Copy and close",
                                    "Close",
                                    Then::RecoveryCodes(codes),
                                );
                            }
                        }
                        self.totp_uri = None;
                        self.extra = None;
                        out.extend(self.refresh_totp());
                    }
                    Err(e) => {
                        let msg = failure_text(&e, acct::DIDNT_WORK);
                        self.open_totp(dlg, step, Some(msg));
                    }
                }
            }
            TOTP_CANCEL => out.extend(self.refresh_totp()),
            SSO_START => match result {
                Ok(v) => {
                    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
                    match (s("authUrl"), s("deviceCode")) {
                        (Some(url), Some(code)) => {
                            self.sso_linking = true;
                            let secs =
                                |k: &str, d: f64| v.get(k).and_then(Value::as_f64).unwrap_or(d);
                            out.push(Intent::Kit(KitIntent::OpenLink(url)));
                            out.push(Intent::SsoPoll {
                                device_code: code,
                                interval_ms: (secs("intervalSeconds", 2.0) * 1000.0).max(1000.0)
                                    as u64,
                                expires_ms: (secs("expiresInSeconds", 600.0) * 1000.0).max(0.0)
                                    as u64,
                            });
                        }
                        _ => dlg.alert("Single sign-on", acct::LINK_START_ERROR),
                    }
                }
                Err(e) => dlg.alert("Single sign-on", &failure_text(&e, acct::LINK_START_ERROR)),
            },
            SSO_DISCONNECT => {
                if let Err(e) = result {
                    dlg.alert(
                        "Single sign-on",
                        &match &e {
                            NetError::Status { reason, .. } if !reason.is_empty() => reason.clone(),
                            _ => acct::DISCONNECT_FAILED.to_owned(),
                        },
                    );
                }
                out.extend(self.refresh_sso());
            }
            _ => {}
        }
        out
    }

    fn refresh_totp(&mut self) -> Vec<Intent> {
        if self.totp_inflight {
            return Vec::new();
        }
        self.totp_inflight = true;
        vec![get(TOTP_PATH)]
    }

    fn refresh_sso(&mut self) -> Vec<Intent> {
        if self.sso_inflight {
            return Vec::new();
        }
        self.sso_inflight = true;
        vec![get(SSO_STATUS)]
    }

    /// The poll of the link flow ended.
    pub fn on_sso_end(&mut self, end: SsoEnd, dlg: &mut Dialogs) -> Vec<Intent> {
        if !self.sso_linking {
            return Vec::new();
        }
        self.sso_linking = false;
        match end {
            SsoEnd::TimedOut => Vec::new(),
            SsoEnd::Done => self.refresh_sso(),
            SsoEnd::Refused(m) => {
                dlg.alert("Single sign-on", &m);
                self.refresh_sso()
            }
        }
    }

    fn open_totp(&mut self, dlg: &mut Dialogs, step: TotpStep, error: Option<String>) {
        let (msg, ok, danger, placeholder, extra) = match step {
            TotpStep::Setup => (
                "Scan this with your authenticator app (or type the key below it), then enter the 6-digit code it shows and your password.",
                "Turn on",
                false,
                "123456",
                self.extra.clone(),
            ),
            TotpStep::Off => (
                "Turn off two-factor sign-in? Your password alone will sign you in again.",
                "Turn off",
                true,
                "123456 or a recovery code",
                None,
            ),
            TotpStep::Codes => (
                "Replace your recovery codes? The old ones stop working.",
                "Replace",
                false,
                "123456 or a recovery code",
                None,
            ),
        };
        let (m, outcome) = TotpForm::build(msg, ok, danger, placeholder, error, extra);
        dlg.modal(m, outcome, Then::Totp(step));
    }

    /// An answered two-factor form: send it, or (setup only) cancel the enrolment.
    pub fn on_totp_answer(&mut self, step: TotpStep, r: DialogResult) -> Vec<Intent> {
        match r {
            DialogResult::Ok(v) => {
                let path = match step {
                    TotpStep::Setup => TOTP_ENABLE,
                    TotpStep::Off => TOTP_DISABLE,
                    TotpStep::Codes => TOTP_RECOVERY,
                };
                vec![post(
                    path,
                    Some(json!({
                        "code": v.first().cloned().unwrap_or_default(),
                        "password": v.get(1).cloned().unwrap_or_default(),
                    })),
                )]
            }
            DialogResult::Cancel => {
                let mut out = Vec::new();
                if step == TotpStep::Setup {
                    self.totp_uri = None;
                    self.extra = None;
                    out.push(post(TOTP_CANCEL, Some(json!({}))));
                } else {
                    out.extend(self.refresh_totp());
                }
                out
            }
        }
    }

    /// The updater answered.
    pub fn on_update_event(&mut self, ev: UpdateEvent, dlg: &mut Dialogs) -> Vec<Intent> {
        let mut out = Vec::new();
        let done = |u: &mut UpdateUi, msg: Option<String>| {
            if let Some(m) = msg {
                u.status = Some(m);
            }
            u.button = CHECK_LABEL.to_owned();
            u.busy = false;
        };
        match ev {
            UpdateEvent::NoUpdater => {
                self.update.status = Some("This build cannot self-update yet \u{2014} update it by hand once, from the release page.".to_owned());
                self.update.busy = false;
                self.update.button = CHECK_LABEL.to_owned();
            }
            UpdateEvent::Progress(p) => {
                self.update.button = format!("Downloading\u{2026} {} %", js::math_round(p));
            }
            UpdateEvent::Unsupported(r) => {
                done(
                    &mut self.update,
                    Some(format!("Self-update is not available here: {r}.")),
                );
            }
            UpdateEvent::Error(e) => {
                done(&mut self.update, Some(format!("Update check failed: {e}")))
            }
            UpdateEvent::UpToDate(v) => {
                done(
                    &mut self.update,
                    Some(format!("You are up to date (published: {v}).")),
                );
            }
            UpdateEvent::Available(v) => {
                self.update.version.clone_from(&v);
                dlg.confirm(
                    "Update",
                    &format!("Update to {v}? The app downloads the update and restarts."),
                    "Update and restart",
                    false,
                    Then::UpdateConfirm,
                );
            }
            UpdateEvent::Downloaded { ok: false, error } => done(
                &mut self.update,
                Some(format!(
                    "Download failed: {}",
                    error.unwrap_or_else(|| "unknown error".to_owned())
                )),
            ),
            UpdateEvent::Downloaded { ok: true, .. } => {
                self.update.button = "Restarting\u{2026}".to_owned();
                self.update.status = Some(format!(
                    "Installing {} \u{2014} the app restarts itself.",
                    self.update.version
                ));
                out.push(Intent::InstallUpdate);
            }
            UpdateEvent::Failed(m) => done(&mut self.update, Some(m)),
        }
        out
    }

    /// The `Update to <version>?` confirm was answered.
    pub fn on_update_answer(&mut self, yes: bool) -> Vec<Intent> {
        if yes {
            self.update.button = "Downloading\u{2026}".to_owned();
            vec![Intent::DownloadUpdate]
        } else {
            self.update.button = CHECK_LABEL.to_owned();
            self.update.busy = false;
            Vec::new()
        }
    }
    /// Draws the panel body.
    ///
    /// The vertical rhythm is the original's: rows 0.65 rem apart, a hint 8 px under its row, the
    /// first line 7 px above the body's padding (`#pa-userinfo{margin:-0.35rem 0 0.7rem}`). Every
    /// gap is spelled out because the body is laid out with no automatic spacing at all.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        view: &SceneView,
        dlg: &mut Dialogs,
        thumbs: &HashMap<String, TextureId>,
    ) -> Vec<Intent> {
        self.drawn = true;
        let mut out = Vec::new();
        let ident = view.identity.as_ref();
        let in_account = logged_in(view);
        let user_id = ident.map(|i| i.user_id.clone()).unwrap_or_default();
        let is_admin = ident.is_some_and(|i| i.is_admin);
        let assets_admin = !in_account || is_admin;
        let name_id = Id::unique("pa-ui-menus/display-name");
        let name_focused = ui.memory(|m| m.has_focus(name_id));
        self.sync(view, name_focused);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

        // 1. User info: `User ID`, the id in a `<code>`, the admin badge.
        if in_account {
            ui.add_space(-7.0);
            user_info(ui, &user_id, is_admin);
            ui.add_space(14.0);
        }

        // 2. Display name.
        let tf = TextField {
            placeholder: "(your login id)".into(),
            max_utf16: Some(32),
            label: "Display name".into(),
            ..TextField::default()
        };
        let resp = field_row(ui, FIELD_ROW, "Display name", |ui, _| {
            tf.show_look(
                ui,
                &mut self.name,
                FieldLayout {
                    id: Some(name_id),
                    width: Some(FIELD_W),
                },
                FIELD_LOOK,
            )
            .0
        });
        hint_under_row(ui, "Shown on your avatar. Empty = your login id.");
        if resp.lost_focus() {
            let v = pa_shared::js::truncate_utf16(js::trim(&self.name), 32).to_owned();
            self.name.clone_from(&v);
            if v != self.name_committed {
                self.name_committed.clone_from(&v);
                out.push(Intent::Send(if in_account {
                    ClientMsg::SetUsername(v)
                } else {
                    ClientMsg::SetPlayerName(v)
                }));
            }
        }

        // 3. Account.
        if in_account {
            ui.add_space(ROW_GAP);
            let pf = TextField {
                placeholder: "min 6 chars".into(),
                max_utf16: Some(64),
                password: true,
                label: "New password".into(),
            };
            field_row(ui, FIELD_ROW, "New password", |ui, _| {
                pf.show_look(
                    ui,
                    &mut self.password,
                    FieldLayout {
                        id: None,
                        width: Some(FIELD_W),
                    },
                    FIELD_LOOK,
                );
            });
            ui.add_space(ROW_GAP);
            if flex_row(ui, BtnSpec::ACCOUNT.height, |ui, _| {
                form::button(ui, "Change password", BtnSpec::ACCOUNT, None, true)
            })
            .clicked()
            {
                if pa_kit::utf16_len(&self.password) < 6 {
                    dlg.alert("Password", "Password must be at least 6 characters.");
                } else {
                    out.push(Intent::Send(ClientMsg::SetPassword(std::mem::take(
                        &mut self.password,
                    ))));
                    dlg.alert("Password", "Password changed.");
                }
            }
            self.show_totp(ui, &mut out, dlg);
            ui.add_space(ROW_GAP);
            let token = view.agent_token.clone();
            field_row(ui, FIELD_ROW, "Agent token", |ui, rect| {
                readonly_field(ui, rect, &token);
            });
            ui.add_space(ROW_GAP);
            let half = (ui.available_width() - COL_GAP) / 2.0;
            let (copy, regen) = flex_row(ui, BtnSpec::ACCOUNT.height, |ui, _| {
                (
                    form::button(ui, "Copy", BtnSpec::ACCOUNT, Some(half), true).clicked(),
                    form::button(ui, "Regenerate", BtnSpec::ACCOUNT, Some(half), true).clicked(),
                )
            });
            if copy {
                out.push(Intent::Kit(KitIntent::Copy(token.clone())));
            }
            if regen {
                dlg.confirm(
                    "Agent token",
                    "Regenerate your agent token? The old one stops working.",
                    "Regenerate",
                    true,
                    Then::RegenerateToken,
                );
            }
            // The `<code>` in this hint is a monospace line box, 6 px taller than its neighbours.
            ui.add_space(HINT_GAP);
            wrapped_lh(
                ui,
                "Your agents authenticate with this token (--token); keep it secret.",
                HINT,
                22.0,
                DIM,
            );
            self.show_sso(ui, &user_id, dlg, &mut out);
        }

        // 4. Your avatar.
        ui.add_space(ROW_GAP);
        flex_row(ui, LABEL, |ui, _| {
            form::line(ui, "Your avatar", LABEL, TEXT);
        });
        ui.add_space(ROW_GAP);
        let templates = view.templates.character_templates().unwrap_or(&[]);
        let mine = view
            .my_avatar_id
            .as_deref()
            .filter(|id| templates.iter().any(|(t, _)| t == id));
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), AVATAR_H), Sense::hover());
        let pic = Rect::from_min_size(
            Pos2::new(rect.left(), rect.center().y - TILE_H / 2.0),
            vec2(TILE_W, TILE_H),
        );
        let tex = view.my_avatar_id.as_deref().and_then(|id| thumbs.get(id));
        tile_face(ui, pic, tex, false, "");
        let mut col = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    Pos2::new(pic.right() + 0.6 * REM, rect.top()),
                    rect.max,
                ))
                .layout(Layout::top_down(Align::Min)),
        );
        col.spacing_mut().item_spacing = vec2(0.0, 10.0);
        if form::button(&mut col, "\u{2728} Create", BtnSpec::ACCOUNT, None, true).clicked() {
            self.close_requested = true;
            out.push(Intent::OpenAvatarCreator);
        }
        if form::button(
            &mut col,
            "\u{270f} Edit",
            BtnSpec::ACCOUNT,
            None,
            mine.is_some(),
        )
        .clicked()
        {
            self.close_requested = true;
            out.push(Intent::OpenAvatarEditor);
        }
        if assets_admin
            && form::button(
                &mut col,
                "Save as template",
                BtnSpec::ACCOUNT,
                None,
                mine.is_some(),
            )
            .clicked()
        {
            let default = if self.name.is_empty() {
                "My Avatar".to_owned()
            } else {
                self.name.clone()
            };
            dlg.prompt(
                "Save as template",
                "Name for the new template:",
                &default,
                16,
                Some("Save"),
                Then::TemplateName,
            );
        }
        // `#pa-avatar` keeps 0.2 rem under it, the hint pulls 0.25 rem up into it.
        ui.add_space(-1.0);
        wrapped(
            ui,
            "Your avatar is your own copy \u{2014} editing or deleting a template never changes it.",
            HINT,
            DIM,
        );

        // 5. Start from a template.
        ui.add_space(ROW_GAP);
        flex_row(ui, LABEL, |ui, _| {
            form::line(ui, "Start from a template", LABEL, TEXT);
        });
        ui.add_space(ROW_GAP);
        let tpls: Vec<&(String, TemplateData)> = templates
            .iter()
            .filter(|(id, _)| !is_player_avatar_skin(id))
            .collect();
        let tiles: Vec<Tile> = tpls
            .iter()
            .map(|(id, data)| Tile {
                id: id.clone(),
                label: skin_label(id, data, templates),
                tex: thumbs.get(id).copied(),
                selected: false,
                glyph: "",
            })
            .collect();
        if let Some(i) = skin_grid(ui, "pa-ui-menus/templates", &tiles) {
            out.push(Intent::Send(ClientMsg::AvatarFromTemplate(
                tiles[i].id.clone(),
            )));
        }

        // 6. Agents' avatar.
        ui.add_space(ROW_GAP);
        flex_row(ui, LABEL, |ui, _| {
            form::line(ui, "Agents' avatar", LABEL, TEXT);
        });
        ui.add_space(ROW_GAP);
        let pinned = view.my_skin.clone();
        let mut tiles = vec![Tile {
            id: String::new(),
            label: "Default (random skin)".to_owned(),
            tex: None,
            selected: pinned.is_none(),
            glyph: "\u{1f3b2}",
        }];
        tiles.extend(tpls.iter().map(|(id, data)| Tile {
            id: id.clone(),
            label: skin_label(id, data, templates),
            tex: thumbs.get(id).copied(),
            selected: pinned.as_deref() == Some(id.as_str()),
            glyph: "",
        }));
        if let Some(i) = skin_grid(ui, "pa-ui-menus/agent-skin", &tiles) {
            if i == 0 {
                out.push(Intent::RememberSkin(None));
                out.push(Intent::Send(ClientMsg::SetCharacter {
                    skin: String::new(),
                    name: Some(self.name.clone()),
                }));
            } else {
                let id = tiles[i].id.clone();
                out.push(Intent::RememberSkin(Some(id.clone())));
                out.push(Intent::Send(ClientMsg::SetCharacter {
                    skin: id,
                    name: Some(self.name.clone()),
                }));
            }
        }
        hint_under_row(ui, "Pick a skin to keep your agents' look consistent.");

        // 7. Toggles.
        ui.add_space(ROW_GAP);
        let mut on = self.mirror.sound_enabled;
        if form::check_line(ui, "Sound notifications", &mut on, LABEL) {
            self.mirror.sound_enabled = on;
            out.push(Intent::Send(ClientMsg::SetSoundEnabled(on)));
        }
        ui.add_space(ROW_GAP);
        // `<label>` 210 px, 0.5 rem, then the range input with 2 px of margin on each side.
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), LABEL), Sense::hover());
        let half = (rect.width() - COL_GAP) / 2.0;
        let mut l = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(rect.min, vec2(half, LABEL)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        form::line(&mut l, "Volume", LABEL, TEXT);
        let mut s = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    Pos2::new(rect.left() + half + COL_GAP + 2.0, rect.top()),
                    Pos2::new(rect.right() - 2.0, rect.bottom()),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let mut v = (self.mirror.alert_volume * 100.0).round() as f32;
        let r = form::accent_slider(&mut s, "Volume", &mut v, 0.0..=100.0, 1.0, half);
        if r.changed() {
            self.mirror.alert_volume = f64::from(v) / 100.0;
            out.push(Intent::VolumeLocal(f64::from(v) / 100.0));
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            out.push(Intent::Send(ClientMsg::SetAlertVolume(
                f64::from(v) / 100.0,
            )));
        }
        ui.add_space(ROW_GAP);
        let mut on = self.mirror.always_show_labels;
        if form::check_line(ui, "Show player names", &mut on, LABEL) {
            self.mirror.always_show_labels = on;
            out.push(Intent::Send(ClientMsg::SetAlwaysShowLabels(on)));
        }
        ui.add_space(ROW_GAP);
        let mut on = self.mirror.camera_follow;
        if form::check_line(ui, "Camera follows you", &mut on, LABEL) {
            self.mirror.camera_follow = on;
            out.push(Intent::CameraFollow(on));
        }
        ui.add_space(ROW_GAP);
        let mut on = self.mirror.iframe_overlay;
        if form::check_line(ui, "Web pages open as an overlay", &mut on, LABEL) {
            self.mirror.iframe_overlay = on;
            out.push(Intent::Send(ClientMsg::SetIframeOverlay(on)));
        }
        hint_under_row(
            ui,
            "On: a window over the world. Off: a column beside it, and the world makes room.",
        );

        // 8. How you arrive and leave: a bare label, then the segmented strip.
        ui.add_space(ROW_GAP);
        form::line(ui, "How you arrive and leave", LABEL, TEXT);
        let styles = warp_styles();
        let labels: Vec<&str> = styles.iter().map(|s| s.label).collect();
        let sel = styles
            .iter()
            .position(|s| s.id == self.mirror.warp_style)
            .unwrap_or(0);
        if let Some(i) = seg_sized(ui, &labels, sel, 19.0, 37.0, &[]) {
            let id = styles[i].id;
            if is_warp_style_id(id) {
                self.mirror.warp_style = id.to_owned();
                out.push(Intent::Send(ClientMsg::SetWarpStyle(id.to_owned())));
            }
        }
        // `.pa-seg` keeps 0.6 rem under it and the hint pulls 0.25 rem up into that.
        ui.add_space(12.0);
        wrapped(
            ui,
            "Everyone sees this one \u{2014} it plays on your avatar and on your agents.",
            HINT,
            DIM,
        );

        // 9. Your helmet.
        ui.add_space(ROW_GAP);
        form::line(ui, "Your helmet", LABEL, TEXT);
        let chosen = self.mirror.helmet.clone();
        let picked = helmet_well(ui, &chosen);
        if let Some(id) = picked {
            self.mirror.helmet.clone_from(&id);
            out.push(Intent::Send(ClientMsg::SetHelmet(id)));
        }
        // `.pa-helmets` keeps 0.85 rem under it and the hint pulls 0.25 rem up into that.
        ui.add_space(12.0);
        wrapped(
            ui,
            "What everyone sees of you from above once you are in a kart. The first one takes the colours of your own avatar.",
            HINT,
            DIM,
        );

        // 10. Updates and server (desktop).
        if self.desktop {
            // The hint keeps 0.65 rem under it; a button is inline-block, so its 0.5 rem on top
            // does not collapse into that.
            ui.add_space(ROW_GAP + COL_GAP);
            let label = self.update.button.clone();
            if form::button(ui, &label, BtnSpec::WIDE, None, !self.update.busy).clicked() {
                self.update.busy = true;
                self.update.status = None;
                self.update.button = "Checking\u{2026}".to_owned();
                out.push(Intent::CheckUpdates);
            }
            if let Some(s) = &self.update.status {
                ui.add_space(0.35 * REM);
                wrapped(ui, s, HINT, DIM);
            }
            ui.add_space(COL_GAP);
            if form::button(ui, "Change server", BtnSpec::WIDE, None, true).clicked() {
                dlg.confirm(
                    "Change server",
                    "Disconnect and connect to a different server? You will need to sign in again.",
                    "Change server",
                    false,
                    Then::ChangeServer,
                );
            }
        }
        out
    }

    fn show_totp(&mut self, ui: &mut Ui, out: &mut Vec<Intent>, dlg: &mut Dialogs) {
        let Some(s) = self.totp.clone() else { return };
        ui.add_space(ROW_GAP);
        flex_row(ui, LABEL, |ui, _| {
            form::line(ui, &totp_state_text(&s), LABEL, TEXT);
        });
        ui.add_space(ROW_GAP);
        if s.enabled {
            let half = (ui.available_width() - COL_GAP) / 2.0;
            let (codes, off) = flex_row(ui, BtnSpec::ACCOUNT.height, |ui, _| {
                (
                    form::button(ui, "New recovery codes", BtnSpec::ACCOUNT, Some(half), true)
                        .clicked(),
                    form::button(ui, "Turn off", BtnSpec::ACCOUNT, Some(half), true).clicked(),
                )
            });
            if codes {
                self.open_totp(dlg, TotpStep::Codes, None);
            }
            if off {
                self.open_totp(dlg, TotpStep::Off, None);
            }
        } else if flex_row(ui, BtnSpec::ACCOUNT.height, |ui, _| {
            form::button(ui, "Set up", BtnSpec::ACCOUNT, None, s.has_password)
        })
        .clicked()
        {
            out.push(post(TOTP_SETUP, Some(json!({}))));
        }
        hint_under_row(ui, &totp_hint(&s));
    }

    fn show_sso(&mut self, ui: &mut Ui, user_id: &str, dlg: &mut Dialogs, out: &mut Vec<Intent>) {
        let Some(l) = self.sso.clone().filter(|l| l.enabled) else {
            return;
        };
        ui.add_space(ROW_GAP);
        flex_row(ui, LABEL, |ui, _| {
            form::line(ui, &sso_state_text(&l, self.sso_linking), LABEL, TEXT);
        });
        ui.add_space(ROW_GAP);
        let linking = self.sso_linking;
        let enabled = linking || !l.linked || l.can_disconnect;
        if flex_row(ui, BtnSpec::ACCOUNT.height, |ui, _| {
            form::button(
                ui,
                &sso_button_text(&l, linking),
                BtnSpec::ACCOUNT,
                None,
                enabled,
            )
        })
        .clicked()
        {
            if linking {
                // Cancel: the pairing simply expires server-side.
                self.sso_linking = false;
                out.push(Intent::SsoCancel);
            } else if l.linked {
                if l.can_disconnect {
                    dlg.confirm(
                        "Single sign-on",
                        &format!(
                            "Disconnect {} from this account? You will sign in with your password again.",
                            l.label
                        ),
                        "Disconnect",
                        true,
                        Then::SsoDisconnect,
                    );
                }
            } else {
                out.push(post(SSO_START, None));
            }
        }
        ui.add_space(HINT_GAP);
        server_paragraph_lh(ui, &sso_hint(&l, linking, user_id), HINT, HINT, DIM);
    }
}

/// `#pa-userinfo`: `User ID`, the id in a `<code>` (a 2 px bordered inset), the admin badge. 0.4 rem
/// between them, 29 px tall (the `<code>`'s monospace line box sets that).
fn user_info(ui: &mut Ui, user_id: &str, is_admin: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
    let mut x = rect.left();
    let host = TextHost::of(ui.ctx());
    let size = 17.0;
    let lay = |text: &str, color: Color32| {
        host.layout(
            ui.ctx(),
            &pa_kit::RichText::plain(text),
            size,
            size,
            color,
            None,
            pa_text::Align::Start,
        )
    };
    let label = lay("User ID", MUTED);
    let (lw, lh) = label.size();
    form::name_node(
        ui,
        Rect::from_min_size(Pos2::new(x, rect.top()), vec2(lw, 29.0)),
        "User ID",
    );
    host.paint(
        ui.painter(),
        Pos2::new(x, rect.center().y - lh / 2.0),
        &label,
        None,
    );
    x += lw + 8.0;
    let code = lay(user_id, CODE_TEXT);
    let (cw, ch) = code.size();
    let code_box = Rect::from_min_size(
        Pos2::new(x, rect.top()),
        vec2(cw.ceil() + 2.0 * 0.3 * REM + 2.0 * BORDER_WIDTH, 29.0),
    );
    // `border:2px solid #0a0908; border-radius:0.25rem; background:#141312`, no bevel.
    ui.painter().rect(
        code_box,
        0.25 * REM,
        DEEP_INSET,
        Stroke::new(BORDER_WIDTH, BORDER),
        egui::StrokeKind::Inside,
    );
    host.paint(
        ui.painter(),
        Pos2::new(
            code_box.left() + BORDER_WIDTH + 0.3 * REM,
            code_box.center().y - ch / 2.0,
        ),
        &code,
        None,
    );
    form::name_node(ui, code_box, user_id);
    x = code_box.right() + 8.0;
    if is_admin {
        let badge = lay("\u{2605} Admin", Color32::WHITE);
        let (bw, bh) = badge.size();
        let r = Rect::from_min_size(
            Pos2::new(x, rect.center().y - 13.0),
            vec2(bw.ceil() + 2.0 * 0.4 * REM + 2.0 * BORDER_WIDTH, 26.0),
        );
        bevel_colored(
            ui.painter(),
            r,
            0.3 * REM,
            PRIMARY,
            PRIMARY_TOP,
            PRIMARY_BOTTOM,
        );
        host.paint(
            ui.painter(),
            Pos2::new(r.left() + BORDER_WIDTH + 0.4 * REM, r.center().y - bh / 2.0),
            &badge,
            None,
        );
        form::name_node(ui, r, "\u{2605} Admin");
    }
}

/// A read-only `<input>` (the agent token): the control box with the first part of the text, cut
/// at the box's edge.
fn readonly_field(ui: &mut Ui, rect: Rect, text: &str) {
    pa_kit::input_box(ui.painter(), rect, false);
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + BORDER_WIDTH + 9.0, rect.top() + BORDER_WIDTH),
        Pos2::new(
            rect.right() - BORDER_WIDTH - 9.0,
            rect.bottom() - BORDER_WIDTH,
        ),
    );
    let mut c = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c.set_clip_rect(inner);
    let mut sink = Vec::new();
    pa_kit::user_text_ext(
        &mut c,
        &pa_kit::RichText::plain(text),
        &pa_kit::UserTextOpts {
            size: 19.0,
            line_height: 19.0,
            color: TEXT,
            selectable: false,
            wrap: false,
            ..pa_kit::UserTextOpts::default()
        },
        &mut sink,
    );
}

/// A wrapped paragraph with its own line height.
fn wrapped_lh(ui: &mut Ui, text: &str, size: f32, line_height: f32, color: Color32) {
    let mut sink = Vec::new();
    pa_kit::user_text_ext(
        ui,
        &pa_kit::RichText::plain(text),
        &pa_kit::UserTextOpts {
            size,
            line_height,
            color,
            selectable: false,
            wrap: true,
            ..pa_kit::UserTextOpts::default()
        },
        &mut sink,
    );
}

/// [`wrapped_lh`] for text the server wrote.
fn server_paragraph_lh(ui: &mut Ui, text: &str, size: f32, line_height: f32, color: Color32) {
    wrapped_lh(ui, text, size, line_height, color);
}

/// `.pa-helmets`: the inset well (2 px border, 0.5 rem radius, 0.35 rem padding) holding the
/// swatches, which wrap and scroll past 9 rem. Returns the id picked this frame (`""` = own colours).
fn helmet_well(ui: &mut Ui, chosen: &str) -> Option<String> {
    let mut picked = None;
    let w = ui.available_width();
    egui::Frame::new()
        .fill(DEEP_INSET)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(0.5 * REM)
        .inner_margin(egui::Margin::same(7))
        .show(ui, |ui| {
            ui.set_width(w - 2.0 * BORDER_WIDTH - 14.0);
            egui::ScrollArea::vertical()
                .id_salt("pa-ui-menus/helmets")
                .max_height(9.0 * REM)
                .min_scrolled_height(9.0 * REM)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // `display:flex;flex-wrap:wrap;gap:0.3rem` of 1.5 rem discs.
                    let (d, gap) = (1.5 * REM, 0.3 * REM);
                    let per_row =
                        (((ui.available_width() + gap) / (d + gap)).floor() as usize).max(1);
                    let all = helmets();
                    let rows = (all.len() + 1).div_ceil(per_row);
                    let h = rows as f32 * d + (rows - 1) as f32 * gap;
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                    for i in 0..=all.len() {
                        let at = Rect::from_min_size(
                            Pos2::new(
                                rect.left() + (i % per_row) as f32 * (d + gap),
                                rect.top() + (i / per_row) as f32 * (d + gap),
                            ),
                            vec2(d, d),
                        );
                        let mut c = ui.new_child(UiBuilder::new().max_rect(at));
                        let (style, on) = match i.checked_sub(1).and_then(|k| all.get(k)) {
                            None => (None, chosen.is_empty()),
                            Some(h) => (Some(h), chosen == h.id),
                        };
                        if helmet_swatch(&mut c, style, on).clicked() {
                            picked = Some(style.map_or_else(String::new, |h| h.id.clone()));
                        }
                    }
                });
        });
    picked
}

/// One skin tile of a grid.
struct Tile {
    id: String,
    label: String,
    tex: Option<TextureId>,
    selected: bool,
    glyph: &'static str,
}

/// A skin tile's size: 2 rem by 4 rem of art inside the 2 px border.
const TILE_W: f32 = 2.0 * REM + 2.0 * BORDER_WIDTH;
const TILE_H: f32 = 4.0 * REM + 2.0 * BORDER_WIDTH;
/// `#pa-avatar`: the picture, and the three buttons stacked beside it.
const AVATAR_H: f32 = 134.0;
/// A form row holding a text input: 0.95 rem type, padding 0.3 rem, the 2 px border.
const FIELD_ROW: f32 = 35.0;
const FIELD_LOOK: FieldLook = FieldLook {
    font: 19.0,
    pad: vec2(0.45 * REM, 0.3 * REM),
};

/// The tiles in rows of as many as fit, 0.4 rem apart both ways (`display:flex;flex-wrap:wrap`).
/// Returns the index clicked.
fn skin_grid(ui: &mut Ui, salt: &str, tiles: &[Tile]) -> Option<usize> {
    let gap = 0.4 * REM;
    let w = ui.available_width();
    let per_row = (((w + gap) / (TILE_W + gap)).floor() as usize).max(1);
    let rows = tiles.len().div_ceil(per_row).max(1);
    let h = rows as f32 * TILE_H + (rows - 1) as f32 * gap;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let mut clicked = None;
    for (i, t) in tiles.iter().enumerate() {
        let (r, c) = (i / per_row, i % per_row);
        let at = Rect::from_min_size(
            Pos2::new(
                rect.left() + c as f32 * (TILE_W + gap),
                rect.top() + r as f32 * (TILE_H + gap),
            ),
            vec2(TILE_W, TILE_H),
        );
        let resp = ui.interact(at, ui.scope_id().with((salt, i)), Sense::click());
        resp.widget_info(|| {
            let mut w = WidgetInfo::selected(Role::RadioButton, true, t.selected, &t.label);
            w.label = Some(t.label.clone());
            w
        });
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        tile_face(ui, at, t.tex.as_ref(), t.selected, t.glyph);
        if resp.clicked() {
            clicked = Some(i);
        }
        resp.on_hover_ui(|ui| {
            house_label(ui, &t.label, 17.0, TEXT);
        });
    }
    clicked
}

/// A 2 rem x 4 rem canvas: `#141312`, a 2 px border (the red `#e2585a` when selected), the art
/// drawn pixelated inside it, or a glyph centred (the random die).
fn tile_face(ui: &Ui, rect: Rect, tex: Option<&TextureId>, selected: bool, glyph: &str) {
    let p = ui.painter();
    p.rect_filled(rect, 0.35 * REM, DEEP_INSET);
    if let Some(t) = tex {
        p.image(
            *t,
            rect.shrink(BORDER_WIDTH),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else if !glyph.is_empty() {
        form::centered(ui, rect, glyph, 22.0, TEXT);
    }
    let stroke = if selected {
        Stroke::new(BORDER_WIDTH, PRIMARY_TOP)
    } else {
        Stroke::new(BORDER_WIDTH, BORDER)
    };
    ui.painter()
        .rect_stroke(rect, 0.35 * REM, stroke, egui::StrokeKind::Inside);
}

/// The recovery-codes dialog text.
pub fn recovery_message(codes: &[String]) -> String {
    format!(
        "Your recovery codes \u{2014} each one works once, if you lose your phone. Keep them somewhere safe; they will not be shown again.\n\n{}",
        codes.join("\n")
    )
}

fn hex(s: &str) -> Color32 {
    let v = |i: usize| u8::from_str_radix(s.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    Color32::from_rgb(v(1), v(3), v(5))
}

/// Clips a convex polygon to `axis >= v` (`keep_ge`) or `axis <= v`.
fn clip(poly: &[Pos2], horizontal: bool, v: f32, keep_ge: bool) -> Vec<Pos2> {
    let coord = |p: Pos2| if horizontal { p.x } else { p.y };
    let inside = |p: Pos2| {
        if keep_ge {
            coord(p) >= v
        } else {
            coord(p) <= v
        }
    };
    let mut out = Vec::new();
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        match (inside(a), inside(b)) {
            (true, true) => out.push(b),
            (true, false) | (false, true) => {
                let t = (v - coord(a)) / (coord(b) - coord(a));
                out.push(a + (b - a) * t);
                if inside(b) {
                    out.push(b);
                }
            }
            (false, false) => {}
        }
    }
    out
}

fn circle_poly(c: Pos2, r: f32) -> Vec<Pos2> {
    (0..48)
        .map(|i| {
            let a = i as f32 / 48.0 * std::f32::consts::TAU;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect()
}

/// One 1.5 rem helmet swatch: gradients per ui.md 3.8 item 9. `None` is "Your own colours".
fn helmet_swatch(ui: &mut Ui, h: Option<&HelmetStyle>, selected: bool) -> egui::Response {
    let d = 1.5 * REM;
    let label = h.map_or("Your own colours", |h| h.label.as_str());
    let (rect, resp) = ui.allocate_exact_size(vec2(d, d), Sense::click());
    resp.widget_info(|| {
        let mut w = egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, label);
        w.label = Some(label.to_owned());
        w
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    let c = rect.center();
    let r = d / 2.0;
    match h {
        None => {
            p.circle_filled(c, r, RAISED);
            // Dashed `#818586` border.
            for i in 0..16 {
                if i % 2 == 0 {
                    let a0 = i as f32 / 16.0 * std::f32::consts::TAU;
                    let a1 = (i as f32 + 1.0) / 16.0 * std::f32::consts::TAU;
                    let pts: Vec<Pos2> = (0..=4)
                        .map(|k| {
                            let a = a0 + (a1 - a0) * k as f32 / 4.0;
                            c + vec2(a.cos(), a.sin()) * (r - 1.0)
                        })
                        .collect();
                    p.add(egui::Shape::line(pts, Stroke::new(2.0, DIM)));
                }
            }
        }
        Some(h) => {
            let (shell, trim) = (hex(h.shell), hex(h.trim));
            let disc = circle_poly(c, r);
            p.circle_filled(c, r, shell);
            let band = |p: &egui::Painter, a: f32, b: f32| {
                let x0 = rect.left() + d * a;
                let x1 = rect.left() + d * b;
                let poly = clip(&clip(&disc, true, x0, true), true, x1, false);
                if poly.len() >= 3 {
                    p.add(egui::Shape::convex_polygon(poly, trim, Stroke::NONE));
                }
            };
            match h.pattern {
                "stripe" => band(p, 0.38, 0.62),
                "twin" => {
                    band(p, 0.22, 0.34);
                    band(p, 0.66, 0.78);
                }
                "halves" => {
                    let poly = clip(&disc, false, c.y, false);
                    if poly.len() >= 3 {
                        p.add(egui::Shape::convex_polygon(poly, trim, Stroke::NONE));
                    }
                }
                "spots" => {
                    let rr = d * 0.22;
                    for (fx, fy) in [(0.32, 0.32), (0.70, 0.66)] {
                        p.circle_filled(rect.min + vec2(d * fx, d * fy), rr, trim);
                    }
                }
                _ => {}
            }
            p.circle_stroke(c, r - 1.0, Stroke::new(2.0, BORDER));
        }
    }
    gloss(p, c, r - BORDER_WIDTH);
    if selected {
        p.circle_stroke(c, r + 2.5, Stroke::new(3.0, PRIMARY));
    } else if resp.hovered() {
        p.circle_stroke(c, r + 2.0, Stroke::new(2.0, LINK));
    }
    resp.on_hover_ui(|ui| {
        house_label(ui, label, 17.0, TEXT);
    })
}

/// `box-shadow:inset 0 2px 0 rgba(255,255,255,.22)` of a disc whose padding box has radius `r`:
/// the part of the disc that the same disc moved 2 px down does not cover, a crescent along the
/// top, drawn as vertical strips.
fn gloss(p: &egui::Painter, c: Pos2, r: f32) {
    const STRIPS: usize = 24;
    let mut mesh = egui::Mesh::default();
    let color = Color32::from_white_alpha(56);
    let top = |x: f32| c.y - (r * r - (x - c.x).powi(2)).max(0.0).sqrt();
    // Where the two discs cross: at the half-way line, `sqrt(r^2 - 1)` either side of the centre.
    let half = (r * r - 1.0).max(0.0).sqrt();
    for i in 0..=STRIPS {
        let x = c.x - half + 2.0 * half * i as f32 / STRIPS as f32;
        let y = top(x);
        mesh.colored_vertex(Pos2::new(x, y), color);
        mesh.colored_vertex(Pos2::new(x, y + 2.0), color);
        if i > 0 {
            let k = (2 * i) as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}
