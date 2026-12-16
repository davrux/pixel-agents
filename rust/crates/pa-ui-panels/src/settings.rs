//! The Settings panel (UI-39..UI-51, UI-84, UI-88; ui.md §3.8, §3.3b, §3.20), panel id
//! `"settings"`.
//!
//! Rows, in the Phaser client's order: user info, display name, account (password, two-factor,
//! agent token, sign-in provider), your avatar, start from a template, agents' avatar, the
//! toggles and volume, how you arrive and leave, your helmet, and on the desktop
//! "Check for updates" / "Change server".
//!
//! Every change is a request (`setUsername`, `setSoundEnabled`, …); the server stores it and the
//! next `settingsLoaded` is what the panel shows. Like the TypeScript, the local value is updated
//! at once so the control does not flicker back. Opening the panel re-fetches the two-factor and
//! provider status (UI-88): both can change server-side between two opens.

use bevy::prelude::*;
use pa_client_core::Panels;
use pa_client_core::app::AppControl;
use pa_client_core::egui::{self, Color32, CornerRadius, Sense, Stroke, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::{Outbox, ServerMsg, Viewer};
use pa_client_core::server_io::ServerAccess;
use serde_json::{Value, json};

use crate::avatars::{Roster, parse_templates, skin_label};
use crate::http::{self, Pending, Reply, Req};
use crate::modal::{Answer, Field, Modals, Qr, Tag};
use crate::state::{Account, ViewerSettings, WARP_STYLES};

pub const PANEL: &str = "settings";
/// Opened by "✨ Create" (the avatar creator, drawn by the editor area).
pub const PANEL_AVATAR_CREATOR: &str = "avatar-creator";
/// Opened by "✏ Edit" (the pixel editor on your own avatar).
pub const PANEL_AVATAR_EDITOR: &str = "avatar-editor";

pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Account>()
            .init_resource::<Roster>()
            .init_resource::<SettingsUi>()
            .add_systems(Update, (settings_messages, settings_net).chain())
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                draw_settings.in_set(crate::PanelsDraw),
            );
    }
}

/// `GET /account/totp`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TotpStatus {
    pub enabled: bool,
    pub recovery_codes_left: i64,
    pub has_password: bool,
}

impl TotpStatus {
    pub fn parse(v: &Value) -> Option<TotpStatus> {
        Some(TotpStatus {
            enabled: v.get("enabled")?.as_bool()?,
            recovery_codes_left: v.get("recoveryCodesLeft").and_then(Value::as_i64).unwrap_or(0),
            has_password: v.get("hasPassword").and_then(Value::as_bool).unwrap_or(false),
        })
    }

    /// The block's label.
    pub fn label(&self) -> String {
        format!("Two-factor sign-in: {}", if self.enabled { "on" } else { "off" })
    }

    /// The block's hint, string for string.
    pub fn hint(&self) -> String {
        if !self.has_password {
            "Set a password first \u{2014} two-factor protects signing in with it. Single sign-on uses your provider\u{2019}s own.".into()
        } else if self.enabled {
            let n = self.recovery_codes_left;
            format!(
                "Signing in with your password also asks for a code from your authenticator app. {n} recovery code{} left.",
                if n == 1 { "" } else { "s" }
            )
        } else {
            "Ask for a code from an authenticator app (Aegis, Google Authenticator, 1Password, \u{2026}) whenever you sign in with your password.".into()
        }
    }
}

/// `GET /auth/oauth/link/status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SsoStatus {
    pub enabled: bool,
    pub label: String,
    pub linked: bool,
    pub can_disconnect: bool,
    pub reason: Option<String>,
}

impl SsoStatus {
    pub fn parse(v: &Value) -> Option<SsoStatus> {
        Some(SsoStatus {
            enabled: v.get("enabled")?.as_bool()?,
            label: v.get("label").and_then(Value::as_str).unwrap_or("").to_owned(),
            linked: v.get("linked").and_then(Value::as_bool).unwrap_or(false),
            can_disconnect: v.get("canDisconnect").and_then(Value::as_bool).unwrap_or(false),
            reason: v
                .get("disconnectBlockedReason")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }

    /// (state line, button label, hint) for the block, given whether a connect is waiting.
    pub fn texts(&self, waiting: bool, user_id: &str) -> (String, String, String) {
        let l = &self.label;
        if waiting {
            return (
                format!("{l}: waiting for your browser\u{2026}"),
                "Cancel".into(),
                format!("Finish signing in to {l} in the tab that opened, then confirm the connection there."),
            );
        }
        let state = format!("{l}: {}", if self.linked { "connected" } else { "not connected" });
        let button = if self.linked {
            "Disconnect".to_owned()
        } else {
            format!("Connect {l}")
        };
        let hint = if self.linked {
            self.reason
                .clone()
                .unwrap_or_else(|| format!("Signing in with {l} signs you in as {user_id}."))
        } else {
            format!(
                "Connect your {l} account and you can sign in with it instead of a password. Your avatar, agents and settings stay as they are."
            )
        };
        (state, button, hint)
    }
}

/// A connect waiting on the provider tab.
#[derive(Clone, Debug, PartialEq)]
pub struct Linking {
    pub device_code: String,
    pub interval: f64,
    pub deadline: f64,
    pub next_poll: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TotpOp {
    Start,
    Enable,
    Disable,
    Recovery,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SsoOp {
    Start,
    Poll,
    Disconnect,
}

/// The panel's own state: inputs, and what is in flight.
#[derive(Resource, Default)]
pub struct SettingsUi {
    pub name: String,
    name_focused: bool,
    password: String,
    volume_drag: Option<f32>,
    was_open: bool,
    want_sync: bool,
    pub totp: Option<TotpStatus>,
    totp_get: Option<Pending>,
    totp_op: Option<(TotpOp, Pending)>,
    totp_qr: Option<Qr>,
    pub sso: Option<SsoStatus>,
    sso_get: Option<Pending>,
    sso_op: Option<(SsoOp, Pending)>,
    pub linking: Option<Linking>,
    pub mail: crate::agent_mail::AgentMailUi,
    /// For the egui pass: a URL to open in the system browser, text to put on the clipboard.
    open_url: Option<String>,
    copy: Option<String>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    update_status: Option<String>,
}

/// Trim and cut to 32 characters (the display-name rule).
pub fn clean_name(raw: &str) -> String {
    raw.trim().chars().take(32).collect()
}

fn settings_messages(
    mut rx: MessageReader<ServerMsg>,
    mut account: ResMut<Account>,
    mut viewer: ResMut<Viewer>,
    mut roster: ResMut<Roster>,
    mut ui: ResMut<SettingsUi>,
) {
    for m in rx.read() {
        match m.ty.as_str() {
            // Core applied it to `ViewerSettings` already (PreUpdate); the panel only resyncs.
            "settingsLoaded" => {
                account.generation += 1;
                ui.want_sync = true;
            }
            "viewerIdentity" => {
                account.agent_token = m.str("agentToken").to_owned();
                if let Some(s) = m.body.get("playerSkin").and_then(Value::as_str) {
                    account.avatar_id = Some(s.to_owned());
                }
                // Adopt the server-pinned agent skin only when none was picked here.
                if account.agent_skin.is_none()
                    && let Some(s) = m.body.get("characterSkin").and_then(Value::as_str)
                {
                    account.agent_skin = Some(s.to_owned()).filter(|s| !s.is_empty());
                }
                if !ui.name_focused {
                    ui.name = m.str("username").to_owned();
                }
                account.generation += 1;
                ui.want_sync = true;
            }
            "agentToken" => {
                account.agent_token = m.str("token").to_owned();
                ui.want_sync = true;
            }
            // Visibility toggled at runtime: our avatar id comes and goes without a new identity.
            "playerSpawned" => {
                viewer.player_id = m.i64("playerId").map(|v| v as i32);
                account.generation += 1;
            }
            "characterSpritesLoaded" => roster.set(parse_templates(&m.body)),
            "playerAvatar" => {
                let wrapped = json!({ "characters": [{ "id": m.str("id"), "data": m.body }] });
                if let Some(t) = parse_templates(&wrapped).into_iter().next() {
                    roster.upsert(t);
                }
            }
            "playerAvatarGone" => roster.remove(m.str("id")),
            _ => {}
        }
    }
}

fn reply_or_unreachable(r: Result<Reply, String>) -> Reply {
    r.unwrap_or_else(|_| Reply {
        status: 0,
        body: json!({ "error": "Could not reach the server \u{2014} try again." }),
    })
}

fn code_field(placeholder: &'static str) -> Field {
    Field {
        name: "code",
        label: "Code",
        password: false,
        placeholder,
        max_len: 16,
    }
}
const PASSWORD_FIELD: Field = Field {
    name: "password",
    label: "Password",
    password: true,
    placeholder: "",
    max_len: 128,
};
const RECOVERY_PLACEHOLDER: &str = "123456 or a recovery code";
const SETUP_MSG: &str = "Scan this with your authenticator app (or type the key below it), then enter the 6-digit code it shows and your password.";
const OFF_MSG: &str = "Turn off two-factor sign-in? Your password alone will sign you in again.";
const CODES_MSG: &str = "Replace your recovery codes? The old ones stop working.";
const TRY_AGAIN: &str = "That did not work \u{2014} try again.";

/// For the probe (`totpform`): the two-factor forms, put up without the server state that normally
/// leads to them (an account with 2FA on). `which` is `off` or `setup`; `error` adds the server's line.
pub fn probe_totp_form(modals: &mut Modals, which: &str, error: bool) {
    let err = error.then(|| "That code did not match. Check your authenticator app and try again.".to_owned());
    match which {
        "off" => totp_form(modals, Tag::TotpOff, err, None),
        _ => totp_form(modals, Tag::TotpSetup, err, None),
    }
}

fn totp_form(modals: &mut Modals, tag: Tag, error: Option<String>, qr: Option<Qr>) {
    match tag {
        Tag::TotpSetup => modals.form(
            tag,
            SETUP_MSG,
            vec![code_field("123456"), PASSWORD_FIELD],
            "Turn on",
            false,
            error,
            qr,
        ),
        Tag::TotpOff => modals.form(
            tag,
            OFF_MSG,
            vec![code_field(RECOVERY_PLACEHOLDER), PASSWORD_FIELD],
            "Turn off",
            true,
            error,
            None,
        ),
        _ => modals.form(
            Tag::TotpCodes,
            CODES_MSG,
            vec![code_field(RECOVERY_PLACEHOLDER), PASSWORD_FIELD],
            "Replace",
            false,
            error,
            None,
        ),
    }
}

fn show_recovery_codes(modals: &mut Modals, codes: &Value) {
    let list: Vec<String> = codes
        .as_array()
        .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    if list.is_empty() {
        return;
    }
    let msg = format!(
        "Your recovery codes \u{2014} each one works once, if you lose your phone. Keep them somewhere safe; they will not be shown again.\n\n{}",
        list.join("\n")
    );
    modals.confirm2(Tag::RecoveryCodes(list), msg, "Copy and close", "Close", false);
}

fn form_body(values: &[(String, String)]) -> Value {
    json!({ "code": Answer::field(values, "code"), "password": Answer::field(values, "password") })
}

#[allow(clippy::too_many_arguments)]
fn settings_net(
    panels: Res<Panels>,
    viewer: Res<Viewer>,
    access: Option<Res<ServerAccess>>,
    time: Res<Time<Real>>,
    mut ui: ResMut<SettingsUi>,
    mut modals: ResMut<Modals>,
    mut outbox: ResMut<Outbox>,
    roster: Res<Roster>,
    mut control: MessageWriter<AppControl>,
) {
    let Some(access) = access else { return };
    let ui = &mut *ui;
    let now = time.elapsed_secs_f64();
    let open = panels.is_open(PANEL);
    if open && !ui.was_open {
        ui.want_sync = true;
    }
    ui.was_open = open;
    let logged_in = !viewer.user_id.is_empty();
    let sync = ui.want_sync && open;
    if sync {
        ui.want_sync = false;
        if logged_in {
            if ui.totp_get.is_none() {
                ui.totp_get = Some(http::spawn(&access, Req::get("/account/totp")));
            }
            if ui.sso_get.is_none() {
                ui.sso_get = Some(http::spawn(&access, Req::get("/auth/oauth/link/status")));
            }
        }
    }
    if let Some(r) = http::take(&mut ui.totp_get) {
        // A failure hides the block: Settings must not depend on it.
        ui.totp = r.ok().filter(Reply::ok).and_then(|r| TotpStatus::parse(&r.body));
    }
    if let Some(r) = http::take(&mut ui.sso_get) {
        ui.sso = r.ok().filter(Reply::ok).and_then(|r| SsoStatus::parse(&r.body));
    }
    crate::agent_mail::net(&mut ui.mail, &access, &mut modals, sync && logged_in);
    if let Some(token) = crate::agent_mail::copied(&mut modals) {
        ui.copy = Some(token);
    }
    let refresh = |ui: &mut SettingsUi| ui.want_sync = true;

    // --- two-factor: replies ---
    if let Some((op, pending)) = &mut ui.totp_op
        && let Some(r) = pending.poll()
    {
        let op = *op;
        ui.totp_op = None;
        let r = reply_or_unreachable(r);
        match op {
            TotpOp::Start => {
                let secret = r.body.get("secret").and_then(Value::as_str);
                let has_svg = r.body.get("qrSvg").and_then(Value::as_str).is_some();
                match (r.ok(), secret, has_svg) {
                    (true, Some(secret), true) => {
                        let uri = r.body.get("uri").and_then(Value::as_str).unwrap_or("");
                        let qr = Qr::new(uri, secret).or_else(|| {
                            Some(Qr {
                                width: 0,
                                dark: Vec::new(),
                                key: crate::modal::group_key(secret),
                            })
                        });
                        ui.totp_qr = qr.clone();
                        totp_form(&mut modals, Tag::TotpSetup, None, qr);
                    }
                    _ => modals.alert(r.error_or("Could not start the setup.")),
                }
            }
            TotpOp::Enable => {
                if r.ok() {
                    show_recovery_codes(&mut modals, r.body.get("recoveryCodes").unwrap_or(&Value::Null));
                    ui.totp_qr = None;
                    refresh(ui);
                } else {
                    totp_form(
                        &mut modals,
                        Tag::TotpSetup,
                        Some(r.error_or(TRY_AGAIN)),
                        ui.totp_qr.clone(),
                    );
                }
            }
            TotpOp::Disable => {
                if r.ok() {
                    refresh(ui);
                } else {
                    totp_form(&mut modals, Tag::TotpOff, Some(r.error_or(TRY_AGAIN)), None);
                }
            }
            TotpOp::Recovery => {
                if r.ok() {
                    show_recovery_codes(&mut modals, r.body.get("recoveryCodes").unwrap_or(&Value::Null));
                    refresh(ui);
                } else {
                    totp_form(&mut modals, Tag::TotpCodes, Some(r.error_or(TRY_AGAIN)), None);
                }
            }
            TotpOp::Cancel => refresh(ui),
        }
    }

    // --- provider link: replies and the poll clock ---
    if let Some((op, pending)) = &mut ui.sso_op
        && let Some(r) = pending.poll()
    {
        let op = *op;
        ui.sso_op = None;
        match op {
            SsoOp::Start => {
                let r = r.unwrap_or(Reply {
                    status: 0,
                    body: Value::Null,
                });
                let url = r.body.get("authUrl").and_then(Value::as_str);
                let code = r.body.get("deviceCode").and_then(Value::as_str);
                match (r.ok(), url, code) {
                    (true, Some(url), Some(code)) => {
                        let interval = r
                            .body
                            .get("intervalSeconds")
                            .and_then(Value::as_f64)
                            .unwrap_or(2.0)
                            .max(1.0);
                        let expires = r.body.get("expiresInSeconds").and_then(Value::as_f64).unwrap_or(600.0);
                        ui.open_url = Some(url.to_owned());
                        ui.linking = Some(Linking {
                            device_code: code.to_owned(),
                            interval,
                            deadline: now + expires,
                            next_poll: now + interval,
                        });
                    }
                    _ => modals.alert(r.error_or("Could not start the connection \u{2014} try again.")),
                }
            }
            SsoOp::Poll => match r {
                // The tab is open and the user is mid-flow; one failed poll is not a failure.
                Err(_) => {}
                Ok(r) if r.status == 202 => {}
                Ok(r) => {
                    ui.linking = None;
                    if !r.ok() {
                        modals.alert(r.error_or("The connection did not complete."));
                    }
                    refresh(ui);
                }
            },
            SsoOp::Disconnect => {
                let r = reply_or_unreachable(r);
                if !r.ok() {
                    modals.alert(r.error_or("Could not disconnect."));
                }
                refresh(ui);
            }
        }
    }
    if let Some(l) = &mut ui.linking {
        if now >= l.deadline {
            // Reaching the deadline ends the wait silently: the block returns to "not connected".
            ui.linking = None;
        } else if now >= l.next_poll && ui.sso_op.is_none() {
            l.next_poll = now + l.interval;
            let body = json!({ "deviceCode": l.device_code });
            ui.sso_op = Some((
                SsoOp::Poll,
                http::spawn(&access, Req::post("/auth/oauth/link/poll", body)),
            ));
        }
    }

    // --- answers to the dialogs this panel opened ---
    for (tag, answer) in modals.take(|t| {
        matches!(
            t,
            Tag::RegenerateToken
                | Tag::TotpSetup
                | Tag::TotpOff
                | Tag::TotpCodes
                | Tag::RecoveryCodes(_)
                | Tag::SsoDisconnect
                | Tag::SaveTemplate
                | Tag::ChangeServer
        )
    }) {
        match (tag, answer) {
            (Tag::RegenerateToken, a) if a.yes() => outbox.send("regenerateAgentToken", json!({})),
            (Tag::TotpSetup, Answer::Form(Some(v))) => {
                ui.totp_op = Some((
                    TotpOp::Enable,
                    http::spawn(&access, Req::post("/account/totp/enable", form_body(&v))),
                ));
            }
            (Tag::TotpSetup, Answer::Form(None)) => {
                ui.totp_qr = None;
                ui.totp_op = Some((
                    TotpOp::Cancel,
                    http::spawn(&access, Req::post("/account/totp/cancel", json!({}))),
                ));
            }
            (Tag::TotpOff, Answer::Form(Some(v))) => {
                ui.totp_op = Some((
                    TotpOp::Disable,
                    http::spawn(&access, Req::post("/account/totp/disable", form_body(&v))),
                ));
            }
            (Tag::TotpCodes, Answer::Form(Some(v))) => {
                ui.totp_op = Some((
                    TotpOp::Recovery,
                    http::spawn(&access, Req::post("/account/totp/recovery", form_body(&v))),
                ));
            }
            (Tag::TotpOff | Tag::TotpCodes, _) => refresh(ui),
            (Tag::RecoveryCodes(list), a) if a.yes() => ui.copy = Some(list.join("\n")),
            (Tag::SsoDisconnect, a) if a.yes() => {
                ui.sso_op = Some((
                    SsoOp::Disconnect,
                    http::spawn(&access, Req::post("/auth/oauth/link/disconnect", json!({}))),
                ));
            }
            (Tag::SaveTemplate, Answer::Text(Some(name))) => outbox.send("avatarToTemplate", json!({ "name": name })),
            // Signs this device out and comes back on the connect screen (core's app control).
            (Tag::ChangeServer, a) if a.yes() => {
                control.write(AppControl::ChangeServer);
            }
            _ => {}
        }
    }
    let _ = roster;
}

/// What the draw pass asks the net side to start (requests need the access, the draw pass the ctx).
#[derive(Default)]
struct Asks {
    totp: Option<TotpOp>,
    sso: Option<SsoOp>,
}

#[allow(clippy::too_many_arguments)]
fn draw_settings(
    mut contexts: bevy_egui::EguiContexts,
    mut panels: ResMut<Panels>,
    viewer: Res<Viewer>,
    access: Option<Res<ServerAccess>>,
    mut ui_state: ResMut<SettingsUi>,
    mut settings: ResMut<ViewerSettings>,
    mut account: ResMut<Account>,
    mut roster: ResMut<Roster>,
    mut modals: ResMut<Modals>,
    mut outbox: ResMut<Outbox>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let st = &mut *ui_state;
    if let Some(url) = st.open_url.take() {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
    if let Some(text) = st.copy.take() {
        ctx.copy_text(text);
    }
    let mut open = panels.is_open(PANEL);
    if !open {
        return Ok(());
    }
    let Some(access) = access else { return Ok(()) };
    let mut asks = Asks::default();
    let mut close_and_open: Option<&'static str> = None;
    kit::popover_pad(&ctx, "pa-settings", "Settings", true, &mut open, 10.0, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let logged_in = !viewer.user_id.is_empty();
        let w = ui.available_width();
        let row = |ui: &mut egui::Ui, h: f32| {
            ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover())
                .0
        };
        let text_font = egui::FontId::proportional(tok::REM);
        // A `.row` of a label and a field: the label takes what the 223 px field leaves.
        let field_row = |ui: &mut egui::Ui,
                         label: &str,
                         text: &mut String,
                         hint: &str,
                         password: bool,
                         editable: bool|
         -> egui::Response {
            let r = row(ui, 35.0);
            pa_client_core::emoji::paint_text(ui.painter(), r.left(), r.center().y, label, &text_font, tok::TEXT);
            let input = egui::Rect::from_min_size(egui::pos2(r.right() - 223.0, r.top()), Vec2::new(223.0, 35.0));
            kit::pa_input_inset(ui, input, None, text, hint, password, editable, usize::MAX, 2.0)
        };
        let label_row = |ui: &mut egui::Ui, label: &str| {
            let r = row(ui, 20.0);
            pa_client_core::emoji::paint_text(ui.painter(), r.left(), r.center().y, label, &text_font, tok::TEXT);
        };

        // 1. User info
        if logged_in {
            let r = row(ui, 29.0);
            pa_client_core::emoji::paint_text(
                ui.painter(),
                r.left(),
                r.center().y,
                "User ID",
                &egui::FontId::proportional(0.85 * tok::REM),
                tok::MUTED,
            );
            let code_font = egui::FontId::new(0.85 * tok::REM, egui::FontFamily::Name("code".into()));
            let cw = ui
                .painter()
                .layout_no_wrap(viewer.user_id.clone(), code_font.clone(), tok::TEXT)
                .size()
                .x
                + 12.0;
            let code = egui::Rect::from_min_size(
                egui::pos2(r.left() + 46.8, r.top()),
                Vec2::new(cw + 2.0 * tok::BORDER_W - 0.0, 29.0),
            );
            ui.painter().rect(
                code,
                CornerRadius::same(5),
                tok::DEEP_INSET,
                Stroke::new(tok::BORDER_W, tok::BORDER),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                egui::pos2(code.left() + tok::BORDER_W + 6.0, code.center().y),
                egui::Align2::LEFT_CENTER,
                &viewer.user_id,
                code_font,
                Color32::from_rgb(0xd7, 0xd9, 0xda),
            );
            if viewer.is_admin {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                    egui::pos2(code.right() + 8.0, r.top() + 1.5),
                    Vec2::new(120.0, 26.0),
                )));
                kit::admin_chip(&mut child, 0.85 * tok::REM);
            }
            ui.add_space(0.7 * tok::REM);
        }

        // 2. Display name
        let r = field_row(ui, "Display name", &mut st.name, "(your login id)", false, true);
        if st.name.chars().count() > 32 {
            st.name = st.name.chars().take(32).collect();
        }
        st.name_focused = r.has_focus();
        if r.lost_focus() {
            let name = clean_name(&st.name);
            st.name = name.clone();
            if name != viewer.username {
                if logged_in {
                    outbox.send("setUsername", json!({ "username": name }));
                } else {
                    outbox.send("setPlayerName", json!({ "name": name }));
                }
                account.generation += 1;
            }
        }
        ui.add_space(8.0);
        kit::hint_block(ui, "Shown on your avatar. Empty = your login id.");

        // 3. Account
        if logged_in {
            ui.add_space(13.0);
            field_row(ui, "New password", &mut st.password, "min 6 chars", true, true);
            if st.password.chars().count() > 64 {
                st.password = st.password.chars().take(64).collect();
            }
            ui.add_space(13.0);
            let rr = row(ui, 38.0);
            if kit::button_at_look(ui, rr, "Change password", kit::Look::PA_B, Tone::Plain).clicked() {
                if st.password.chars().count() < 6 {
                    modals.alert("Password must be at least 6 characters.");
                } else {
                    outbox.send("setPassword", json!({ "password": std::mem::take(&mut st.password) }));
                    modals.alert("Password changed.");
                }
            }

            // Two-factor (§3.3b): hidden unless the status arrived.
            if let Some(t) = st.totp.clone() {
                ui.add_space(13.0);
                label_row(ui, &t.label());
                ui.add_space(13.0);
                let busy = st.totp_op.is_some();
                if !t.enabled {
                    let rr = row(ui, 38.0);
                    let enabled = t.has_password && !busy;
                    if ui
                        .add_enabled_ui(enabled, |ui| {
                            kit::button_at_look(ui, rr, "Set up", kit::Look::PA_B, Tone::Plain)
                        })
                        .inner
                        .clicked()
                    {
                        asks.totp = Some(TotpOp::Start);
                    }
                } else {
                    let rr = row(ui, 38.0);
                    let half = (rr.width() - 10.0) / 2.0;
                    let a = egui::Rect::from_min_size(rr.min, Vec2::new(half, 38.0));
                    let b =
                        egui::Rect::from_min_size(egui::pos2(rr.left() + half + 10.0, rr.top()), Vec2::new(half, 38.0));
                    if kit::button_at_look(ui, a, "New recovery codes", kit::Look::PA_B, Tone::Plain).clicked() && !busy
                    {
                        totp_form(&mut modals, Tag::TotpCodes, None, None);
                    }
                    if kit::button_at_look(ui, b, "Turn off", kit::Look::PA_B, Tone::Plain).clicked() && !busy {
                        totp_form(&mut modals, Tag::TotpOff, None, None);
                    }
                }
                ui.add_space(8.0);
                kit::hint_block(ui, &t.hint());
            }

            // Agent token
            ui.add_space(13.0);
            let mut token = account.agent_token.clone();
            field_row(ui, "Agent token", &mut token, "", false, false);
            ui.add_space(13.0);
            let rr = row(ui, 38.0);
            let half = (rr.width() - 10.0) / 2.0;
            let a = egui::Rect::from_min_size(rr.min, Vec2::new(half, 38.0));
            let b = egui::Rect::from_min_size(egui::pos2(rr.left() + half + 10.0, rr.top()), Vec2::new(half, 38.0));
            if kit::button_at_look(ui, a, "Copy", kit::Look::PA_B, Tone::Plain).clicked() {
                ctx.copy_text(account.agent_token.clone());
            }
            if kit::button_at_look(ui, b, "Regenerate", kit::Look::PA_B, Tone::Plain).clicked() {
                modals.confirm(
                    Tag::RegenerateToken,
                    "Regenerate your agent token? The old one stops working.",
                    "Regenerate",
                    true,
                );
            }
            ui.add_space(8.0);
            // "… with this token (`--token`); keep it secret." — the code run is monospace.
            let hf = egui::FontId::proportional(0.8 * tok::REM);
            let cf = egui::FontId::new(0.8 * tok::REM, egui::FontFamily::Name("code".into()));
            let hr = row(ui, 22.0);
            let mut x = hr.left();
            x += pa_client_core::emoji::paint_text(
                ui.painter(),
                x,
                hr.center().y,
                "Your agents authenticate with this token (",
                &hf,
                tok::DIM,
            );
            x += ui
                .painter()
                .text(
                    egui::pos2(x, hr.center().y),
                    egui::Align2::LEFT_CENTER,
                    "--token",
                    cf,
                    tok::DIM,
                )
                .width();
            pa_client_core::emoji::paint_text(ui.painter(), x, hr.center().y, "); keep it secret.", &hf, tok::DIM);

            // Sign-in provider (UI-44)
            if let Some(s) = st.sso.clone().filter(|s| s.enabled) {
                ui.add_space(13.0);
                let waiting = st.linking.is_some();
                let (state, button, h) = s.texts(waiting, &viewer.user_id);
                label_row(ui, &state);
                ui.add_space(13.0);
                let enabled = waiting || !s.linked || s.can_disconnect;
                let rr = row(ui, 38.0);
                if ui
                    .add_enabled_ui(enabled, |ui| {
                        kit::button_at_look(ui, rr, &button, kit::Look::PA_B, Tone::Plain)
                    })
                    .inner
                    .clicked()
                {
                    if waiting {
                        // The pairing simply expires server-side.
                        st.linking = None;
                    } else if s.linked {
                        modals.confirm(
                            Tag::SsoDisconnect,
                            format!(
                                "Disconnect {} from this account? You will sign in with your password again.",
                                s.label
                            ),
                            "Disconnect",
                            true,
                        );
                    } else if st.sso_op.is_none() {
                        asks.sso = Some(SsoOp::Start);
                    }
                }
                ui.add_space(8.0);
                kit::hint_block(ui, &h);
            }
        }

        // 4. Your avatar
        ui.add_space(13.0);
        label_row(ui, "Your avatar");
        ui.add_space(13.0);
        let avatar = account.avatar_id.clone();
        let has_art = avatar
            .as_deref()
            .is_some_and(|id| roster.thumb(&ctx, &access, id).is_some() || roster.has_art(id));
        let ar = row(ui, 134.0);
        {
            let pic = egui::Rect::from_min_size(egui::pos2(ar.left(), ar.top() + 25.0), Vec2::new(44.0, 84.0));
            ui.painter().rect(
                pic,
                CornerRadius::same(5),
                tok::DEEP_INSET,
                Stroke::new(tok::BORDER_W, tok::BORDER),
                egui::StrokeKind::Inside,
            );
            if let Some(id) = avatar.as_deref()
                && let (Some(tex), Some(t)) = (roster.thumb(&ctx, &access, id), roster.get(id))
            {
                let inner = pic.shrink(tok::BORDER_W);
                let sc = (inner.width() / t.frame_w as f32).min(inner.height() / t.frame_h as f32);
                let r = egui::Rect::from_center_size(
                    inner.center(),
                    Vec2::new(t.frame_w as f32 * sc, t.frame_h as f32 * sc),
                );
                ui.painter()
                    .image(tex, r, crate::avatars::thumb_uv(t.frame_w, t.frame_h), Color32::WHITE);
            }
            let bx = ar.left() + 56.0;
            let bw = ar.width() - 56.0;
            let b1 = egui::Rect::from_min_size(egui::pos2(bx, ar.top()), Vec2::new(bw, 41.0));
            let b2 = egui::Rect::from_min_size(egui::pos2(bx, ar.top() + 48.0), Vec2::new(bw, 41.0));
            let b3 = egui::Rect::from_min_size(egui::pos2(bx, ar.top() + 96.0), Vec2::new(bw, 38.0));
            if kit::button_at_look(ui, b1, "\u{2728} Create", kit::Look::PA_B, Tone::Plain).clicked() {
                close_and_open = Some(PANEL_AVATAR_CREATOR);
            }
            if ui
                .add_enabled_ui(has_art, |ui| {
                    kit::button_at_look(ui, b2, "\u{270f} Edit", kit::Look::PA_B, Tone::Plain)
                })
                .inner
                .clicked()
            {
                close_and_open = Some(PANEL_AVATAR_EDITOR);
            }
            let assets_admin = viewer.user_id.is_empty() || viewer.is_admin;
            if assets_admin
                && ui
                    .add_enabled_ui(has_art, |ui| {
                        kit::button_at_look(ui, b3, "Save as template", kit::Look::PA_B, Tone::Plain)
                    })
                    .inner
                    .clicked()
            {
                let default = if viewer.username.is_empty() {
                    "My Avatar"
                } else {
                    viewer.username.as_str()
                };
                modals.prompt(Tag::SaveTemplate, "Name for the new template:", default, 16, "Save");
            }
        }
        ui.add_space(-1.0);
        kit::hint_block(
            ui,
            "Your avatar is your own copy \u{2014} editing or deleting a template never changes it.",
        );

        // 5. Start from a template
        ui.add_space(13.0);
        label_row(ui, "Start from a template");
        ui.add_space(13.0);
        let offered: Vec<_> = roster.offered().cloned().collect();
        if let Some(Some(id)) = swatch_row(ui, &ctx, &access, &mut roster, &offered, None, false) {
            outbox.send("avatarFromTemplate", json!({ "templateId": id }));
        }

        // 6. Agents' avatar
        ui.add_space(13.0);
        label_row(ui, "Agents' avatar");
        ui.add_space(13.0);
        let sel = account.agent_skin.clone();
        if let Some(pick) = swatch_row(ui, &ctx, &access, &mut roster, &offered, Some(sel.as_deref()), true) {
            account.agent_skin = pick.clone();
            let name = clean_name(&st.name);
            outbox.send(
                "setCharacter",
                json!({ "skin": pick.unwrap_or_default(), "name": name }),
            );
        }
        ui.add_space(8.0);
        kit::hint_block(ui, "Pick a skin to keep your agents' look consistent.");

        // 7. Toggles: the browser's own checkboxes and range.
        let check_row = |ui: &mut egui::Ui, label: &str, on: &mut bool| -> bool {
            let r = row(ui, 20.0);
            let before = *on;
            let boxr = egui::Rect::from_min_size(egui::pos2(r.left() + 4.0, r.top() + 3.5), Vec2::splat(13.0));
            kit::chrome_checkbox(ui, boxr, on);
            pa_client_core::emoji::paint_text(
                ui.painter(),
                r.left() + 30.0,
                r.center().y,
                label,
                &text_font,
                tok::TEXT,
            );
            let lab = ui.interact(
                egui::Rect::from_min_size(r.min + Vec2::new(30.0, 0.0), Vec2::new(r.width() - 30.0, 20.0)),
                ui.id().with(("chk-label", label)),
                Sense::click(),
            );
            if lab.clicked() {
                *on = !*on;
            }
            *on != before
        };
        ui.add_space(13.0);
        if check_row(ui, "Sound notifications", &mut settings.sound_on) {
            outbox.send("setSoundEnabled", json!({ "enabled": settings.sound_on }));
        }
        ui.add_space(13.0);
        {
            let r = row(ui, 20.0);
            pa_client_core::emoji::paint_text(ui.painter(), r.left(), r.center().y, "Volume", &text_font, tok::TEXT);
            let rng = egui::Rect::from_min_size(egui::pos2(r.left() + 222.0, r.top() + 2.0), Vec2::new(210.0, 16.0));
            let mut v = st.volume_drag.unwrap_or((settings.volume * 100.0).round()) / 100.0;
            let resp = kit::chrome_range(ui, rng, &mut v);
            let v = (v * 100.0).round();
            if resp.changed() {
                // `input` applies locally …
                settings.volume = v / 100.0;
                st.volume_drag = Some(v);
            }
            // … `change` (release, or a click without a drag) is what is stored.
            if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                st.volume_drag = None;
                outbox.send("setAlertVolume", json!({ "volume": v / 100.0 }));
            }
        }
        ui.add_space(13.0);
        if check_row(ui, "Show player names", &mut settings.always_show_labels) {
            outbox.send("setAlwaysShowLabels", json!({ "enabled": settings.always_show_labels }));
            account.generation += 1;
        }
        ui.add_space(13.0);
        if check_row(ui, "Camera follows you", &mut settings.camera_follow) {
            outbox.send("setCameraFollow", json!({ "enabled": settings.camera_follow }));
        }
        ui.add_space(13.0);
        if check_row(ui, "Web pages open as an overlay", &mut settings.iframe_overlay) {
            outbox.send("setIframeOverlay", json!({ "enabled": settings.iframe_overlay }));
        }
        ui.add_space(8.0);
        kit::hint_block(
            ui,
            "On: a window over the world. Off: a column beside it, and the world makes room.",
        );

        // 8. How you arrive and leave
        ui.add_space(13.0);
        label_row(ui, "How you arrive and leave");
        let sr = row(ui, 51.0);
        let labels: Vec<&str> = WARP_STYLES.iter().map(|(_, l)| *l).collect();
        let on = WARP_STYLES
            .iter()
            .position(|(id, _)| *id == settings.warp_style)
            .unwrap_or(0);
        if let Some(i) = kit::seg_at(ui, sr, &labels, on) {
            let warp = WARP_STYLES[i].0.to_owned();
            outbox.send("setWarpStyle", json!({ "style": warp }));
            settings.warp_style = warp;
        }
        ui.add_space(12.0);
        kit::hint_block(
            ui,
            "Everyone sees this one \u{2014} it plays on your avatar and on your agents.",
        );

        // 9. Your helmet
        ui.add_space(13.0);
        label_row(ui, "Your helmet");
        if let Some(h) = crate::helmet::picker(ui, &settings.helmet) {
            settings.helmet = h.clone();
            outbox.send("setHelmet", json!({ "helmet": h }));
        }
        ui.add_space(12.0);
        kit::hint_block(
            ui,
            "What everyone sees of you from above once you are in a kart. The first one takes the colours of your own avatar.",
        );
        let _ = w;

        // 10. Agent messages (not in the original: it belongs to the Claude Code mod)
        if logged_in {
            crate::agent_mail::draw(ui, &mut st.mail, &mut modals);
        }

        // 11. Desktop: updates and server
        #[cfg(not(target_arch = "wasm32"))]
        {
            ui.add_space(23.0);
            let rr = row(ui, 45.0);
            if kit::button_at_look(ui, rr, "Check for updates", kit::Look::WIDE, Tone::Plain).clicked() {
                // No self-updater (decided with the owner): the release page, in the browser.
                st.open_url = Some(pa_client_core::app::RELEASE_PAGE.to_owned());
                st.update_status = Some(format!(
                    "This is version {}. Newer builds are on the release page; install one over this app.",
                    pa_client_core::app::BUILD_VERSION
                ));
            }
            if let Some(s) = &st.update_status {
                ui.add_space(8.0);
                kit::hint_block(ui, s);
            }
            ui.add_space(10.0);
            let rr = row(ui, 45.0);
            if kit::button_at_look(ui, rr, "Change server", kit::Look::WIDE, Tone::Plain).clicked() {
                modals.confirm(
                    Tag::ChangeServer,
                    "Disconnect and connect to a different server? You will need to sign in again.",
                    "Change server",
                    false,
                );
            }
        }
    });
    if let Some(p) = close_and_open {
        open = false;
        panels.open(p);
    }
    panels.set(PANEL, open);
    match asks.totp {
        Some(TotpOp::Start) if st.totp_op.is_none() => {
            st.totp_op = Some((
                TotpOp::Start,
                http::spawn(&access, Req::post("/account/totp/setup", json!({}))),
            ));
        }
        _ => {}
    }
    if asks.sso == Some(SsoOp::Start) {
        st.sso_op = Some((
            SsoOp::Start,
            http::spawn(&access, Req::post("/auth/oauth/link/start", json!({}))),
        ));
    }
    Ok(())
}

/// A swatch row (2 × 4 rem tiles on `#141312`, selected = `#e2585a` border). `selected` is None
/// for a row without a selection (templates), `Some(None)` when the random tile is selected.
/// Returns `Some(pick)` on a click: `Some(None)` is the 🎲 tile.
fn swatch_row(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    access: &ServerAccess,
    roster: &mut Roster,
    templates: &[crate::avatars::Template],
    selected: Option<Option<&str>>,
    random: bool,
) -> Option<Option<String>> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let tile = Vec2::new(44.0, 84.0);
        let frame = |ui: &mut egui::Ui, sel: bool, label: &str, draw: &mut dyn FnMut(&egui::Painter, egui::Rect)| {
            let (rect, resp) = ui.allocate_exact_size(tile, Sense::click());
            let p = ui.painter();
            p.rect_filled(rect, CornerRadius::same(6), tok::DEEP_INSET);
            draw(p, rect);
            let stroke = if sel {
                Stroke::new(2.0, tok::PRIMARY_TOP)
            } else if resp.hovered() {
                Stroke::new(2.0, tok::LINK)
            } else {
                Stroke::new(tok::BORDER_W, tok::BORDER)
            };
            p.rect_stroke(rect, CornerRadius::same(6), stroke, egui::StrokeKind::Inside);
            resp.on_hover_text(label).clicked()
        };
        if random {
            let sel = selected == Some(None);
            if frame(ui, sel, "Default (random skin)", &mut |p, rect| {
                let f = egui::FontId::proportional(22.0);
                let w = pa_client_core::emoji::text_width(p, "\u{1f3b2}", &f, tok::TEXT);
                pa_client_core::emoji::paint_text(
                    p,
                    rect.center().x - w / 2.0,
                    rect.center().y + 1.0,
                    "\u{1f3b2}",
                    &f,
                    tok::TEXT,
                );
            }) {
                picked = Some(None);
            }
        }
        for t in templates {
            let tex = roster.thumb(ctx, access, &t.id);
            let sel = selected.flatten() == Some(t.id.as_str());
            let (fw, fh) = (t.frame_w as f32, t.frame_h as f32);
            if frame(ui, sel, &skin_label(t, templates), &mut |p, rect| {
                if let Some(tex) = tex {
                    let inner = rect.shrink(tok::BORDER_W);
                    let scale = (inner.width() / fw).min(inner.height() / fh);
                    let r = egui::Rect::from_center_size(inner.center(), Vec2::new(fw * scale, fh * scale));
                    p.image(tex, r, crate::avatars::thumb_uv(t.frame_w, t.frame_h), Color32::WHITE);
                }
            }) {
                picked = Some(Some(t.id.clone()));
            }
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_is_trimmed_and_cut() {
        assert_eq!(clean_name("  Ada  "), "Ada");
        assert_eq!(clean_name(&"x".repeat(40)).len(), 32);
    }

    #[test]
    fn totp_hints() {
        let mut s = TotpStatus {
            enabled: true,
            recovery_codes_left: 1,
            has_password: true,
        };
        assert_eq!(s.label(), "Two-factor sign-in: on");
        assert!(s.hint().ends_with("1 recovery code left."));
        s.recovery_codes_left = 3;
        assert!(s.hint().ends_with("3 recovery codes left."));
        s.has_password = false;
        assert!(s.hint().starts_with("Set a password first"));
        assert!(TotpStatus::parse(&json!({ "error": "unauthorized" })).is_none());
    }

    #[test]
    fn sso_texts() {
        let s = SsoStatus {
            enabled: true,
            label: "Zitadel".into(),
            linked: false,
            can_disconnect: false,
            reason: None,
        };
        let (state, button, _) = s.texts(false, "ada");
        assert_eq!(
            (state.as_str(), button.as_str()),
            ("Zitadel: not connected", "Connect Zitadel")
        );
        let (state, button, hint) = s.texts(true, "ada");
        assert_eq!(state, "Zitadel: waiting for your browser\u{2026}");
        assert_eq!(button, "Cancel");
        assert!(hint.starts_with("Finish signing in to Zitadel"));
        let linked = SsoStatus {
            linked: true,
            can_disconnect: true,
            ..s
        };
        assert_eq!(
            linked.texts(false, "ada").2,
            "Signing in with Zitadel signs you in as ada."
        );
        let blocked = SsoStatus {
            reason: Some("only way in".into()),
            ..linked
        };
        assert_eq!(blocked.texts(false, "ada").2, "only way in");
    }
}
