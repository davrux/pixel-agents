//! The desktop's boot and sign-in screens (ui.md §2.1, §3.1, §4.1, §4.2): which server, then who.
//! The browser never shows them — its sign-in is the server's own `/login` page and its server the
//! page's origin.
//!
//! The flow, as the desktop app had it:
//! - **Connect to server** — a URL, checked with `GET /health` before it is kept.
//! - **Sign in** — login id and password at `/desktop/token`; with two-factor on, the answer is a
//!   ticket and the **code** step sends the ticket and the code (never the password again). "Create
//!   an account" adds the server's admin token, which is the only way to create a local account.
//! - **Sign in with <provider>** — `/desktop/oauth/start` hands back an authorize URL (opened in the
//!   system browser; an embedded view is the wrong place for a provider's MFA) and a device code,
//!   polled at `/desktop/oauth/token` until the bearer is handed over, exactly once.
//!
//! The server and the bearer are remembered (`pa_client_core::app::saved`, a 0600 file), so the
//! next start goes straight into the world; a bearer the server no longer accepts brings this
//! screen back (the connect token answers 401). `PIXEL_RS_TOKEN` / `PIXEL_RS_USER` +
//! `PIXEL_RS_PASSWORD` stay as a development shortcut that skips the screen.

use bevy::prelude::*;
use bevy::tasks::futures_lite::future::{block_on, poll_once};
use bevy::tasks::{IoTaskPool, Task};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::Endpoints;
use pa_client_core::app::{AppPhase, save_session, saved_session};
use pa_client_core::egui::{self, Align2, Color32, CornerRadius, Margin, RichText, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::server_io::{self, Pairing, ServerAccess, SignIn};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Connect,
    SignIn,
    Totp,
    Pairing,
}

enum Outcome {
    Probed(Result<(), String>),
    Provider(Option<String>),
    SignedIn(Result<SignIn, String>),
    Paired(Result<Pairing, String>),
    Polled(Result<Option<String>, String>),
}

#[derive(Resource, Default)]
pub struct Boot {
    pub screen: Screen,
    pub server: String,
    pub login: String,
    pub password: String,
    pub admin_token: String,
    pub code: String,
    pub register: bool,
    ticket: String,
    pub error: Option<String>,
    /// The provider's label when the server offers single sign-on.
    pub provider: Option<String>,
    busy: Option<Task<Outcome>>,
    side: Option<Task<Outcome>>,
    pairing: Option<(Pairing, f64, f64)>,
    focus_once: bool,
    want_provider: bool,
    /// The provider's authorize URL, for the draw pass to hand to the system browser.
    open_url: Option<String>,
}

impl Boot {
    /// Start on the sign-in form when a server is known, else on the connect screen.
    pub fn new(server: Option<String>) -> Boot {
        let mut b = Boot::default();
        if let Some(s) = server {
            b.server = s;
            b.screen = Screen::SignIn;
            // Asked on the first frame: the task pools do not exist before the app does.
            b.want_provider = true;
        } else {
            b.server = "https://".into();
        }
        b
    }

    pub fn busy(&self) -> bool {
        self.busy.is_some()
    }

    fn run(&mut self, f: impl FnOnce() -> Outcome + Send + 'static) {
        self.error = None;
        self.busy = Some(IoTaskPool::get().spawn(blocking::unblock(f)));
    }

    fn ask_provider(&mut self) {
        let base = self.server.clone();
        self.side = Some(IoTaskPool::get().spawn(blocking::unblock(move || {
            Outcome::Provider(server_io::oauth_config(&base))
        })));
    }

    pub fn connect(&mut self) {
        let Some(base) = normalize_server(&self.server) else {
            self.error = Some("Server unreachable \u{2014} check the URL".into());
            return;
        };
        self.server = base.clone();
        self.run(move || Outcome::Probed(server_io::probe(&base)));
    }

    pub fn submit(&mut self) {
        let base = self.server.clone();
        match self.screen {
            Screen::SignIn => {
                let (user, pw) = (self.login.trim().to_owned(), self.password.clone());
                if user.is_empty() || pw.is_empty() {
                    self.error = Some("Enter your login id and password.".into());
                    return;
                }
                let token = self.register.then(|| self.admin_token.trim().to_owned());
                self.run(move || Outcome::SignedIn(server_io::password_sign_in(&base, &user, &pw, token.as_deref())));
            }
            Screen::Totp => {
                let (ticket, code) = (self.ticket.clone(), self.code.trim().to_owned());
                if code.is_empty() {
                    return;
                }
                self.run(move || Outcome::SignedIn(server_io::totp_sign_in(&base, &ticket, &code)));
            }
            _ => {}
        }
    }

    fn start_pairing(&mut self) {
        let base = self.server.clone();
        self.run(move || Outcome::Paired(server_io::oauth_start(&base)));
    }
}

/// `https://` unless the host is this machine; no trailing slash; nothing but scheme://host[:port][/path].
pub fn normalize_server(raw: &str) -> Option<String> {
    let t = raw.trim().trim_end_matches('/');
    if t.is_empty() || t == "https:" || t == "http:" {
        return None;
    }
    let with_scheme = if t.starts_with("http://") || t.starts_with("https://") {
        t.to_owned()
    } else {
        let local = t.starts_with("localhost") || t.starts_with("127.") || t.starts_with("[::1]");
        format!("{}://{t}", if local { "http" } else { "https" })
    };
    let host = with_scheme.split("://").nth(1).unwrap_or("");
    if host.is_empty() || host.contains(char::is_whitespace) || host.contains(['?', '#', '@']) {
        return None;
    }
    Some(with_scheme)
}

pub struct BootPlugin;

impl Plugin for BootPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, poll_boot)
            .add_systems(EguiPrimaryContextPass, draw_boot.after(pa_ui_panels::PanelsDraw));
    }
}

#[allow(clippy::too_many_arguments)]
fn poll_boot(
    time: Res<Time<Real>>,
    mut boot: ResMut<Boot>,
    mut phase: ResMut<AppPhase>,
    mut access: ResMut<ServerAccess>,
    mut endpoints: ResMut<Endpoints>,
) {
    if *phase != AppPhase::SignIn {
        return;
    }
    let now = time.elapsed_secs_f64();
    if std::mem::take(&mut boot.want_provider) {
        boot.ask_provider();
    }
    if let Some(t) = boot.side.as_mut()
        && let Some(Outcome::Provider(p)) = block_on(poll_once(t))
    {
        boot.side = None;
        boot.provider = p;
    }
    // The provider pairing: poll on its own cadence until the bearer arrives or it expires.
    if boot.busy.is_none()
        && let Some((p, next, deadline)) = boot.pairing.clone()
    {
        if now > deadline {
            boot.pairing = None;
            boot.screen = Screen::SignIn;
            boot.error = Some("The sign-in in your browser took too long \u{2014} try again.".into());
        } else if now >= next {
            boot.pairing = Some((p.clone(), now + p.interval as f64, deadline));
            let base = boot.server.clone();
            boot.busy = Some(IoTaskPool::get().spawn(blocking::unblock(move || {
                Outcome::Polled(server_io::oauth_poll(&base, &p.device_code))
            })));
        }
    }
    let Some(task) = boot.busy.as_mut() else { return };
    let Some(outcome) = block_on(poll_once(task)) else {
        return;
    };
    boot.busy = None;
    let mut token = None;
    match outcome {
        Outcome::Probed(Ok(())) => {
            boot.screen = Screen::SignIn;
            boot.focus_once = true;
            boot.ask_provider();
        }
        Outcome::Probed(Err(e)) => {
            warn!("server probe: {e}");
            boot.error = Some("Server unreachable \u{2014} check the URL".into());
        }
        Outcome::Provider(p) => boot.provider = p,
        Outcome::SignedIn(Ok(SignIn::Token(t))) => token = Some(t),
        Outcome::SignedIn(Ok(SignIn::Totp { ticket })) => {
            boot.ticket = ticket;
            boot.code.clear();
            boot.screen = Screen::Totp;
            boot.focus_once = true;
        }
        Outcome::SignedIn(Ok(SignIn::Refused(e))) => {
            boot.error = Some(e);
            if boot.screen == Screen::Totp && boot.error.as_deref().is_some_and(|e| e.contains("expired")) {
                boot.screen = Screen::SignIn;
            }
        }
        Outcome::SignedIn(Err(e)) => boot.error = Some(format!("Could not reach the server: {e}")),
        Outcome::Paired(Ok(p)) => {
            boot.open_url = Some(p.auth_url.clone());
            info!("sign-in: opened the provider in the system browser");
            boot.pairing = Some((p.clone(), now + p.interval as f64, now + p.expires_in as f64));
            boot.screen = Screen::Pairing;
        }
        Outcome::Paired(Err(e)) => boot.error = Some(e),
        Outcome::Polled(Ok(None)) => {}
        Outcome::Polled(Ok(Some(t))) => {
            boot.pairing = None;
            token = Some(t);
        }
        Outcome::Polled(Err(e)) => {
            boot.pairing = None;
            boot.screen = Screen::SignIn;
            boot.error = Some(e);
        }
    }
    if let Some(t) = token {
        let mut s = saved_session();
        if s.server.as_deref() != Some(boot.server.as_str()) {
            s.zone = None;
        }
        s.server = Some(boot.server.clone());
        s.token = Some(t.clone());
        save_session(&s);
        access.base = boot.server.clone();
        access.bearer = Some(t);
        *endpoints = Endpoints::from_base(boot.server.clone());
        boot.password.clear();
        boot.admin_token.clear();
        boot.code.clear();
        boot.error = None;
        *phase = AppPhase::World;
        info!("signed in to {}", boot.server);
    }
}

fn draw_boot(mut contexts: EguiContexts, phase: Res<AppPhase>, mut boot: ResMut<Boot>) -> Result {
    if *phase != AppPhase::SignIn {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    if let Some(url) = boot.open_url.take() {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
    let screen = ctx.content_rect();
    // Over everything else: nothing behind this screen is connected yet.
    egui::Area::new(egui::Id::new("pa-boot-backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(&ctx, |ui| {
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, Color32::from_rgb(0x17, 0x15, 0x14));
            ui.allocate_rect(screen, egui::Sense::click());
        });
    let b = &mut *boot;
    let busy = b.busy();
    let w = (24.0 * tok::REM).min(screen.width() - 32.0);
    egui::Window::new("pa-boot")
        .id(egui::Id::new("pa-boot"))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(&ctx, |ui| {
            ui.set_width(w);
            egui::Frame::new().inner_margin(Margin::same(20)).show(ui, |ui| {
                let (title, hint) = match b.screen {
                    Screen::Connect => (
                        "Connect to server",
                        "Enter the address of the pixel-agents server you want to join.",
                    ),
                    Screen::SignIn if b.register => (
                        "Create account",
                        "Pick a login id and password, and enter the server's admin token. The account it creates is an admin.",
                    ),
                    Screen::SignIn => ("Sign in", "Enter your login id and password."),
                    Screen::Totp => (
                        "Two-factor sign-in",
                        "Enter the 6-digit code from your authenticator app \u{2014} or one of your recovery codes.",
                    ),
                    Screen::Pairing => ("Sign in", "Finish signing in in your browser."),
                };
                ui.label(RichText::new(title).size(20.0).color(tok::TEXT_BRIGHT));
                ui.add_space(4.0);
                ui.label(RichText::new(hint).color(tok::MUTED));
                if b.screen != Screen::Connect {
                    let line = if b.register { "Creating an account on " } else { "Signing in to " };
                    ui.label(RichText::new(format!("{line}{}", b.server)).size(13.0).color(tok::DIM));
                }
                ui.add_space(12.0);
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                let fw = ui.available_width();
                let focus = std::mem::take(&mut b.focus_once);
                match b.screen {
                    Screen::Connect => {
                        kit::caption(ui, "Server URL");
                        let r = kit::text_field(ui, &mut b.server, "https://server.example.com", fw);
                        if focus || ui.memory(|m| m.focused().is_none()) {
                            r.request_focus();
                        }
                        ui.add_space(10.0);
                        let label = if busy { "Checking\u{2026}" } else { "Connect" };
                        let go = ui.add_enabled_ui(!busy, |ui| kit::button_wide(ui, label, Tone::Primary)).inner.clicked();
                        if (go || (enter && r.lost_focus())) && !busy {
                            b.connect();
                        }
                    }
                    Screen::SignIn => {
                        if let Some(label) = b.provider.clone()
                            && !b.register
                        {
                            if ui
                                .add_enabled_ui(!busy, |ui| kit::button_wide(ui, format!("Sign in with {label}"), Tone::Primary))
                                .inner
                                .clicked()
                            {
                                b.start_pairing();
                            }
                            ui.add_space(6.0);
                            ui.vertical_centered(|ui| kit::caption(ui, "or sign in with a password"));
                            ui.add_space(6.0);
                        }
                        kit::caption(ui, "Login id");
                        let r1 = kit::text_field(ui, &mut b.login, "your login id", fw);
                        if focus || (ui.memory(|m| m.focused().is_none()) && b.login.is_empty()) {
                            r1.request_focus();
                        }
                        kit::caption(ui, "Password");
                        let pw_hint = if b.register { "at least 6 characters" } else { "password" };
                        let r2 = ui.add(
                            egui::TextEdit::singleline(&mut b.password)
                                .password(true)
                                .hint_text(RichText::new(pw_hint).color(tok::DIM))
                                .desired_width(fw)
                                .background_color(tok::DEEP_INSET)
                                .margin(Margin::symmetric(8, 6)),
                        );
                        let mut last = r2.clone();
                        if b.register {
                            kit::caption(ui, "Admin token");
                            last = ui.add(
                                egui::TextEdit::singleline(&mut b.admin_token)
                                    .password(true)
                                    .hint_text(RichText::new("the server's admin token").color(tok::DIM))
                                    .desired_width(fw)
                                    .background_color(tok::DEEP_INSET)
                                    .margin(Margin::symmetric(8, 6)),
                            );
                        }
                        if enter && r1.lost_focus() {
                            r2.request_focus();
                        }
                        ui.add_space(10.0);
                        let (submit, busy_label) =
                            if b.register { ("Create account", "Creating account\u{2026}") } else { ("Sign in", "Signing in\u{2026}") };
                        let label = if busy { busy_label } else { submit };
                        let go = ui.add_enabled_ui(!busy, |ui| kit::button_wide(ui, label, Tone::Primary)).inner.clicked();
                        if (go || (enter && last.lost_focus())) && !busy {
                            b.submit();
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let toggle = if b.register { "Back to sign in" } else { "Create an account" };
                            if ui.link(RichText::new(toggle).color(tok::LINK)).clicked() {
                                b.register = !b.register;
                                b.error = None;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.link(RichText::new("Change server").color(tok::LINK)).clicked() && !busy {
                                    b.screen = Screen::Connect;
                                    b.provider = None;
                                    b.error = None;
                                }
                            });
                        });
                    }
                    Screen::Totp => {
                        kit::caption(ui, "Authentication code");
                        let r = kit::text_field(ui, &mut b.code, "123456 or a recovery code", fw);
                        if focus || ui.memory(|m| m.focused().is_none()) {
                            r.request_focus();
                        }
                        ui.add_space(10.0);
                        let label = if busy { "Verifying\u{2026}" } else { "Verify" };
                        let go = ui.add_enabled_ui(!busy, |ui| kit::button_wide(ui, label, Tone::Primary)).inner.clicked();
                        if (go || (enter && r.lost_focus())) && !busy {
                            b.submit();
                        }
                        ui.add_space(6.0);
                        if ui.link(RichText::new("Back to sign in").color(tok::LINK)).clicked() {
                            b.screen = Screen::SignIn;
                            b.ticket.clear();
                            b.error = None;
                        }
                    }
                    Screen::Pairing => {
                        if kit::button_wide(ui, "Cancel \u{2014} waiting for your browser\u{2026}", Tone::Plain).clicked() {
                            b.pairing = None;
                            b.busy = None;
                            b.screen = Screen::SignIn;
                        }
                    }
                }
                if let Some(e) = &b.error {
                    ui.add_space(8.0);
                    ui.label(RichText::new(e).color(Color32::from_rgb(0xf0, 0xa6, 0xa2)));
                }
            });
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_urls_are_normalised() {
        assert_eq!(
            normalize_server(" example.org/ ").as_deref(),
            Some("https://example.org")
        );
        assert_eq!(
            normalize_server("127.0.0.1:2620").as_deref(),
            Some("http://127.0.0.1:2620")
        );
        assert_eq!(
            normalize_server("localhost:2620").as_deref(),
            Some("http://localhost:2620")
        );
        assert_eq!(normalize_server("http://h:1/").as_deref(), Some("http://h:1"));
        assert_eq!(normalize_server("https://"), None);
        assert_eq!(normalize_server("https://a b"), None);
        assert_eq!(normalize_server("https://u@evil"), None);
    }
}
