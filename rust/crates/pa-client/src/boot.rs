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
use pa_client_core::egui::{self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use pa_client_core::kit::{self, tok};
use pa_client_core::server_io::{self, Pairing, ServerAccess, SignIn};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Connect,
    SignIn,
    Totp,
    Pairing,
}

/// The inputs of the two screens: which one is asked to take the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Server,
    Login,
    Password,
    Token,
    Code,
}

impl Field {
    fn id(self) -> egui::Id {
        egui::Id::new(("pa-boot-field", self as u8))
    }
}

/// `connection.ts`: the two refusals of the server URL, word for word.
const INVALID_URL: &str = "Enter a valid http(s) server URL";
const UNREACHABLE: &str = "Server unreachable \u{2014} check the URL";
/// `signin.ts`'s own messages.
const NETWORK_ERROR: &str = "Sign-in failed \u{2014} check your connection and try again.";
const MISSING_LOGIN: &str = "Enter a login id.";
const MISSING_TOKEN: &str = "An admin token is required to create an account.";
const PROVIDER_START_ERROR: &str = "Could not start the sign-in \u{2014} check your connection and try again.";
const PROVIDER_TOO_LONG: &str = "The sign-in took too long \u{2014} try again.";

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
    /// The input to take the focus on the next frame (`input.focus()` in the original).
    want_focus: Option<Field>,
    /// Select the whole text of the focused input on the next frame (`input.select()`).
    select_once: bool,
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
            b.want_focus = Some(Field::Login);
        } else {
            b.want_focus = Some(Field::Server);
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
            self.error = Some(INVALID_URL.into());
            self.want_focus = Some(Field::Server);
            return;
        };
        self.server = base.clone();
        self.run(move || Outcome::Probed(server_io::probe(&base)));
    }

    pub fn submit(&mut self) {
        let base = self.server.clone();
        match self.screen {
            Screen::SignIn => {
                let (user, pw) = (normalize_login_id(&self.login), self.password.clone());
                if user.is_empty() {
                    self.error = Some(MISSING_LOGIN.into());
                    self.want_focus = Some(Field::Login);
                    return;
                }
                let token = self.register.then(|| self.admin_token.trim().to_owned());
                if token.as_deref() == Some("") {
                    self.error = Some(MISSING_TOKEN.into());
                    self.want_focus = Some(Field::Token);
                    return;
                }
                self.error = None;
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

    /// An answer that is a refusal: the message under the field, and the focus where the original
    /// puts it again — the login id after a password, the code (selected, to be typed over) after a
    /// code. A code that is no longer good (expired, or too many wrong ones) is a trip back to the
    /// password step.
    fn refuse(&mut self, message: String) {
        if self.screen == Screen::Totp {
            if message.to_lowercase().contains("expired") {
                self.screen = Screen::SignIn;
                self.password.clear();
                self.want_focus = Some(Field::Password);
                self.ask_provider();
            } else {
                self.want_focus = Some(Field::Code);
                self.select_once = true;
            }
        } else {
            self.want_focus = Some(Field::Login);
        }
        self.error = Some(message);
    }

    /// PROBE-ONLY (`scripts/rust-ui-compare.sh`, `PIXEL_RS_PROBE=…boot <state>`): the screen put into
    /// a state without a service, through the fields the real flow sets. Words: `connect`, `signin`,
    /// `register`, `totp`, `pairing` (which screen), `provider` (the server offers "Zitadel"), `busy`
    /// (a request that never answers). Everything typed is cleared first.
    pub fn probe_state(&mut self, spec: &str) {
        // `+words` adds to what is on screen instead of starting from a blank form.
        let add = spec.starts_with('+');
        if !add {
            let server = self.server.clone();
            *self = Boot { server, ..Boot::default() };
        }
        for word in spec.trim_start_matches('+').split_whitespace() {
            match word {
                "connect" => {
                    self.screen = Screen::Connect;
                    self.server.clear();
                    self.want_focus = Some(Field::Server);
                }
                "signin" => {
                    self.screen = Screen::SignIn;
                    self.want_focus = Some(Field::Login);
                }
                "register" => {
                    self.screen = Screen::SignIn;
                    self.register = true;
                    self.want_focus = Some(Field::Login);
                }
                "totp" => {
                    self.screen = Screen::Totp;
                    self.ticket = "t-1".into();
                    self.want_focus = Some(Field::Code);
                }
                "pairing" => {
                    self.screen = Screen::Pairing;
                    self.want_focus = Some(Field::Login);
                }
                "provider" => self.provider = Some("Zitadel".into()),
                "busy" => self.busy = Some(IoTaskPool::get().spawn(async { std::future::pending::<Outcome>().await })),
                other => warn!("probe: boot state word {other}"),
            }
        }
    }

    /// PROBE-ONLY: a refusal as the real flow would have shown it (`boot err <message>`).
    pub fn probe_error(&mut self, message: &str) {
        self.refuse(message.to_owned());
    }

    fn start_pairing(&mut self) {
        let base = self.server.clone();
        self.run(move || Outcome::Paired(server_io::oauth_start(&base)));
    }
}

/// `normalizeLoginId` of `signin.ts` (and the server's): trim, lowercase, printable ASCII only, 32 at most.
pub fn normalize_login_id(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .chars()
        .filter(|c| ('\u{21}'..='\u{7e}').contains(c))
        .take(32)
        .collect()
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
            boot.error = Some(PROVIDER_TOO_LONG.into());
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
            boot.want_focus = Some(Field::Login);
            boot.ask_provider();
        }
        Outcome::Probed(Err(e)) => {
            warn!("server probe: {e}");
            boot.error = Some(UNREACHABLE.into());
            boot.want_focus = Some(Field::Server);
        }
        Outcome::Provider(p) => boot.provider = p,
        Outcome::SignedIn(Ok(SignIn::Token(t))) => token = Some(t),
        Outcome::SignedIn(Ok(SignIn::Totp { ticket })) => {
            boot.ticket = ticket;
            boot.code.clear();
            boot.screen = Screen::Totp;
            boot.want_focus = Some(Field::Code);
        }
        Outcome::SignedIn(Ok(SignIn::Refused(e))) => boot.refuse(e),
        Outcome::SignedIn(Err(e)) => {
            warn!("sign-in: {e}");
            boot.refuse(NETWORK_ERROR.into());
        }
        Outcome::Paired(Ok(p)) => {
            boot.open_url = Some(p.auth_url.clone());
            info!("sign-in: opened the provider in the system browser");
            boot.pairing = Some((p.clone(), now + p.interval as f64, now + p.expires_in as f64));
            boot.screen = Screen::Pairing;
        }
        Outcome::Paired(Err(e)) => {
            warn!("provider sign-in: {e}");
            boot.error = Some(PROVIDER_START_ERROR.into());
        }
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

// ---------------------------------------------------------------------------------------------
// The card. `connection.ts` / `signin.ts` lay it out in CSS: a 26 rem content box with 1.3/1.4 rem
// padding and a 2 px border, children stacked with the margins of those style sheets. The same
// numbers are applied here to rectangles, because the screen is compared with the original's to the
// pixel (rust-ui-compare, shots `boot-*`) and egui's own layout has other spacing.

const REM: f32 = tok::REM;
/// The card's content width, 26 rem (`max-width: 92vw` applies to the content box).
const CONTENT_W: f32 = 26.0 * REM;
const PAD_X: f32 = 1.4 * REM + 2.0;
const PAD_TOP: f32 = 1.3 * REM + 2.0;
const PAD_BOTTOM: f32 = 1.4 * REM + 2.0;
/// An input is 2 + 12 px of padding on each side of a 21 px line; a button the same around its text.
const INPUT_H: f32 = 49.0;
const BUTTON_H: f32 = 51.0;
const LABEL_H: f32 = 16.0;
const ERR_MIN_H: f32 = 1.2 * REM;
const HINT_LINE: f32 = 25.2;
const BODY: f32 = 1.05 * REM;
const PLACEHOLDER: Color32 = Color32::from_rgb(0x75, 0x75, 0x75);
const ERR_COLOR: Color32 = Color32::from_rgb(0xf6, 0xcd, 0xd4);
const SEP_COLOR: Color32 = Color32::from_rgb(0x52, 0x55, 0x56);
const BACKDROP: Color32 = Color32::from_rgb(0x14, 0x13, 0x12);

fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// One row of the card, top to bottom: what it is, and where it ends up.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Oauth,
    Or,
    Label(&'static str, Field),
    Input(Field),
    Err,
    Submit,
    Server,
    Alt,
}

struct Placed {
    row: Row,
    /// Top, relative to the card's top-left.
    y: f32,
    h: f32,
}

/// The rows of a screen and the card's height.
fn plan(b: &Boot, painter: &egui::Painter, content_w: f32) -> (Vec<Placed>, f32, Vec<String>, Vec<String>) {
    let (title_hint, hint_lines) = {
        let hint = hint_of(b);
        (hint, kit::wrap_words(painter, hint, &font(0.9 * REM), content_w))
    };
    let _ = title_hint;
    let err_lines = match &b.error {
        Some(e) => kit::wrap_words(painter, e, &font(0.9 * REM), content_w - 4.0),
        None => Vec::new(),
    };
    let mut rows = Vec::new();
    let mut y = PAD_TOP + 28.0 + 0.3 * REM;
    y += hint_lines.len() as f32 * HINT_LINE + 1.1 * REM;
    let add = |rows: &mut Vec<Placed>, row: Row, h: f32, y: &mut f32, gap_after: f32| {
        rows.push(Placed { row, y: *y, h });
        *y += h + gap_after;
    };
    let signin_like = b.screen == Screen::SignIn || b.screen == Screen::Pairing;
    let provider = b.provider.is_some() && signin_like && !b.register;
    if b.screen == Screen::Connect {
        add(&mut rows, Row::Label("Server URL", Field::Server), LABEL_H, &mut y, 0.35 * REM);
        add(&mut rows, Row::Input(Field::Server), INPUT_H, &mut y, 0.55 * REM);
    } else if b.screen == Screen::Totp {
        add(&mut rows, Row::Label("Authentication code", Field::Code), LABEL_H, &mut y, 0.35 * REM);
        add(&mut rows, Row::Input(Field::Code), INPUT_H, &mut y, 0.55 * REM);
    } else {
        if provider {
            // The button, its .2 rem, the "or" line (0.85 rem above, 0.1 rem below).
            add(&mut rows, Row::Oauth, BUTTON_H, &mut y, 0.2 * REM + 0.85 * REM);
            add(&mut rows, Row::Or, 15.0, &mut y, 0.1 * REM);
        }
        add(&mut rows, Row::Label("Login id", Field::Login), LABEL_H, &mut y, 0.35 * REM);
        add(&mut rows, Row::Input(Field::Login), INPUT_H, &mut y, 0.9 * REM);
        add(&mut rows, Row::Label("Password", Field::Password), LABEL_H, &mut y, 0.35 * REM);
        let after = if b.register { 0.9 * REM } else { 0.55 * REM };
        add(&mut rows, Row::Input(Field::Password), INPUT_H, &mut y, after);
        if b.register {
            add(&mut rows, Row::Label("Admin token", Field::Token), LABEL_H, &mut y, 0.35 * REM);
            add(&mut rows, Row::Input(Field::Token), INPUT_H, &mut y, 0.55 * REM);
        }
    }
    let err_h = (err_lines.len() as f32 * 21.0).max(ERR_MIN_H);
    add(&mut rows, Row::Err, err_h, &mut y, 1.1 * REM);
    add(&mut rows, Row::Submit, BUTTON_H, &mut y, 0.0);
    if b.screen != Screen::Connect {
        y += 0.9 * REM;
        add(&mut rows, Row::Server, 22.0, &mut y, 0.35 * REM);
        add(&mut rows, Row::Alt, 29.0, &mut y, 0.0);
    }
    (rows, y + PAD_BOTTOM, hint_lines, err_lines)
}

fn hint_of(b: &Boot) -> &'static str {
    match b.screen {
        Screen::Connect => "Enter the address of the pixel-agents server you want to join.",
        Screen::SignIn | Screen::Pairing if b.register => {
            "Pick a login id and password, and enter the server's admin token. The account it creates is an admin."
        }
        Screen::SignIn | Screen::Pairing => "Enter your login id and password.",
        Screen::Totp => "Enter the 6-digit code from your authenticator app \u{2014} or one of your recovery codes.",
    }
}

fn title_of(b: &Boot) -> &'static str {
    match b.screen {
        Screen::Connect => "Connect to server",
        Screen::SignIn | Screen::Pairing if b.register => "Create account",
        Screen::SignIn | Screen::Pairing => "Sign in",
        Screen::Totp => "Two-factor sign-in",
    }
}

/// `#pa-signin button` / `.oauth` / the connect button: 2 px border, .45 rem corners, the bevel, the
/// 1.05 rem label centred. `fill` is the resting colour, `hover` the one under the pointer.
#[allow(clippy::too_many_arguments)]
fn big_button(ui: &mut egui::Ui, rect: Rect, enabled: bool, label: &str, id: egui::Id, fill: Color32, hover: Color32, text: Color32, bevel: (Color32, Color32)) -> egui::Response {
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let fill = if enabled && resp.hovered() { hover } else { fill };
    // `button:disabled { opacity: .6 }` composites the whole button as ONE group over the box's
    // surface. Painting fill, bevel and text each at .6 over what is below double-fades the bevel and
    // the label, so every colour is pre-blended against the surface and drawn opaque instead.
    let dim = |c: Color32| -> Color32 {
        if enabled {
            return c;
        }
        let bg = tok::SURFACE;
        let mix = |a: u8, b: u8| (f32::from(a) * 0.6 + f32::from(b) * 0.4).round() as u8;
        Color32::from_rgb(mix(c.r(), bg.r()), mix(c.g(), bg.g()), mix(c.b(), bg.b()))
    };
    let (fill, text, bevel) = (dim(fill), dim(text), (dim(bevel.0), dim(bevel.1)));
    ui.painter().rect(rect, CornerRadius::same(9), fill, Stroke::new(tok::BORDER_W, dim(tok::BORDER)), egui::StrokeKind::Inside);
    kit::paint_bevel(ui, rect, bevel.0, bevel.1, 9);
    let f = font(BODY);
    let tw = pa_client_core::emoji::text_width(ui.painter(), label, &f, text);
    pa_client_core::emoji::paint_text(ui.painter(), (rect.center().x - tw / 2.0).floor(), rect.center().y, label, &f, text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// The ring Chromium draws round a focused input (`outline: 3px solid #4998c0; outline-offset: 2px`).
fn focus_ring(ui: &egui::Ui, rect: Rect) {
    ui.painter().rect_stroke(
        rect.expand(2.0 + 3.0),
        CornerRadius::same(12),
        Stroke::new(3.0, tok::LINK),
        egui::StrokeKind::Inside,
    );
}

/// `#pa-signin input`: 1.05 rem type, .6 / .7 rem padding, a 2 px border, the bevel. Returns the
/// edit's response.
#[allow(clippy::too_many_arguments)]
fn input(ui: &mut egui::Ui, rect: Rect, enabled: bool, field: Field, text: &mut String, hint: &str, password: bool, limit: usize) -> egui::Response {
    let id = field.id();
    let focused = enabled && ui.memory(|m| m.has_focus(id));
    // `input:disabled { opacity: .55 }`
    let opacity = ui.opacity();
    if !enabled {
        ui.set_opacity(opacity * 0.55);
    }
    ui.painter().rect(rect, CornerRadius::same(7), tok::INSET, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    let inner = rect.shrink2(Vec2::new(tok::BORDER_W + 0.7 * REM, tok::BORDER_W + 0.6 * REM));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.visuals_mut().override_text_color = Some(tok::TEXT);
    child.visuals_mut().selection.bg_fill = Color32::from_rgb(0x0a, 0x3c, 0xb4);
    if std::env::var_os("PIXEL_RS_PROBE").is_some() {
        // A blinking caret is a different picture every frame; the comparison pictures are taken without it.
        child.visuals_mut().text_cursor.stroke = Stroke::NONE;
    }
    let r = child.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .font(font(BODY))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .password(password)
            .interactive(enabled)
            .char_limit(limit)
            .desired_width(inner.width()),
    );
    if text.is_empty() {
        ui.painter().text(
            Pos2::new(inner.left(), inner.center().y),
            egui::Align2::LEFT_CENTER,
            hint,
            font(BODY),
            PLACEHOLDER,
        );
    }
    if focused {
        focus_ring(ui, rect);
    }
    ui.set_opacity(opacity);
    r
}

/// `h1`: weight 600 of a font with one face (Chromium thickens every stem by about a pixel, in both
/// directions) and `letter-spacing: .3px`. Painted per character, four times, a pixel apart.
fn paint_title(painter: &egui::Painter, x: f32, cy: f32, text: &str, f: &FontId) {
    let mut cx = x - 1.0;
    pa_client_core::emoji::record_text(painter, cx, cy - 1.0, text, f);
    for ch in text.chars() {
        let t = ch.to_string();
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            pa_client_core::emoji::paint_text(painter, cx + dx, cy - 1.0 + dy, &t, f, tok::TEXT_BRIGHT);
        }
        cx += pa_client_core::emoji::text_width(painter, &t, f, tok::TEXT_BRIGHT) + 0.3;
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
            ui.painter().rect_filled(screen, CornerRadius::ZERO, BACKDROP);
            ui.allocate_rect(screen, Sense::click());
        });
    // The fonts (the monospace one among them) are installed in the first pass and usable from the next.
    if ctx.cumulative_pass_nr() < 3 {
        ctx.request_repaint();
        return Ok(());
    }
    let b = &mut *boot;
    if let Some(f) = b.want_focus.take() {
        ctx.memory_mut(|m| m.request_focus(f.id()));
        if std::mem::take(&mut b.select_once) {
            select_all(&ctx, f.id(), if f == Field::Code { b.code.chars().count() } else { b.server.chars().count() });
        }
    }
    let content_w = CONTENT_W.min(0.92 * screen.width());
    let (rows, height, hint_lines, err_lines) = {
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("pa-boot-measure")));
        plan(b, &painter, content_w)
    };
    let size = Vec2::new(content_w + 2.0 * PAD_X, height);
    // Centred at a fraction of a pixel, as the browser's flexbox does; the edges are then snapped.
    let card = Rect::from_center_size(screen.center(), size);
    let busy = b.busy();
    let waiting = b.screen == Screen::Pairing;
    let locked = busy || waiting;
    egui::Area::new(egui::Id::new("pa-boot"))
        .order(egui::Order::Foreground)
        .fixed_pos(card.min)
        .show(&ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let painter = ui.painter().clone();
            painter.add(kit::panel_frame().shadow.as_shape(card, CornerRadius::same(tok::PANEL_RADIUS)));
            painter.rect(card, CornerRadius::same(tok::PANEL_RADIUS), tok::SURFACE, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
            kit::paint_bevel(ui, card, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, tok::PANEL_RADIUS);
            ui.allocate_rect(card, Sense::hover());
            let x0 = card.left() + PAD_X;
            let at = |y: f32| card.top() + y;
            let tf = font(1.4 * REM);
            paint_title(&painter, x0, at(PAD_TOP) + 14.0, title_of(b), &tf);
            let hy = PAD_TOP + 28.0 + 0.3 * REM;
            for (i, l) in hint_lines.iter().enumerate() {
                pa_client_core::emoji::paint_text(&painter, x0, at(hy) + i as f32 * HINT_LINE + HINT_LINE / 2.0 - 1.0, l, &font(0.9 * REM), tok::MUTED);
            }
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut submit = false;
            let mut connect = false;
            let mut pair = false;
            let mut toggle = false;
            let mut change_server = false;
            let mut to_signin = false;
            for p in &rows {
                let top = at(p.y);
                let ttop = top;
                let rect = Rect::from_min_size(Pos2::new(x0, top), Vec2::new(content_w, p.h));
                match p.row {
                    Row::Label(text, _) => {
                        kit::paint_spaced(&painter, x0 + 0.1 * REM, ttop + p.h / 2.0, text, &font(0.78 * REM), tok::DIM, 1.0);
                    }
                    Row::Or => {
                        let f = font(0.72 * REM);
                        let t = "OR SIGN IN WITH A PASSWORD";
                        let w: f32 = t.chars().map(|c| pa_client_core::emoji::text_width(&painter, &c.to_string(), &f, tok::DIM) + 1.0).sum();
                        kit::paint_spaced(&painter, rect.center().x - w / 2.0, ttop + p.h / 2.0, t, &f, tok::DIM, 1.0);
                    }
                    Row::Oauth => {
                        let label = if waiting {
                            "Cancel \u{2014} waiting for your browser\u{2026}".to_owned()
                        } else {
                            format!("Sign in with {}", b.provider.clone().unwrap_or_default())
                        };
                        // Disabled while a sign-in is in flight — except while it waits for the
                        // provider, where it is the Cancel button.
                        let on = !busy;
                        let r = {
                            let ui = &mut *ui;
                            {
                                big_button(
                                    ui,
                                    rect,
                                    on,
                                    &label,
                                    egui::Id::new("pa-boot-oauth"),
                                    tok::SEGMENT_ON,
                                    Color32::from_rgb(0x41, 0x3d, 0x38),
                                    tok::TEXT,
                                    (tok::BEVEL_TOP, tok::BEVEL_BOTTOM),
                                )
                            }
                        };
                        if r.clicked() {
                            pair = true;
                        }
                    }
                    Row::Input(f) => {
                        {
                            let on = !locked;
                            match f {
                            Field::Server => {
                                input(ui, rect, on, f, &mut b.server, "https://server.example.com", false, usize::MAX);
                            }
                            Field::Login => {
                                input(ui, rect, on, f, &mut b.login, "your login id", false, 32);
                            }
                            Field::Password => {
                                let hint = if b.register { "at least 6 characters" } else { "password" };
                                input(ui, rect, on, f, &mut b.password, hint, true, usize::MAX);
                            }
                            Field::Token => {
                                input(ui, rect, on, f, &mut b.admin_token, "the server's admin token", true, usize::MAX);
                            }
                            Field::Code => {
                                input(ui, rect, on, f, &mut b.code, "123456 or a recovery code", false, 16);
                            }
                            }
                        }
                    }
                    Row::Err => {
                        for (i, l) in err_lines.iter().enumerate() {
                            pa_client_core::emoji::paint_text(&painter, x0 + 0.1 * REM, ttop + i as f32 * 21.0 + 9.5, l, &font(0.9 * REM), ERR_COLOR);
                        }
                    }
                    Row::Submit => {
                        let label = match (b.screen, b.register, locked) {
                            (Screen::Connect, _, true) => "Checking\u{2026}",
                            (Screen::Connect, _, false) => "Connect",
                            (Screen::Totp, _, true) => "Verifying\u{2026}",
                            (Screen::Totp, _, false) => "Verify",
                            (_, true, true) => "Creating account\u{2026}",
                            (_, true, false) => "Create account",
                            (_, false, true) => "Signing in\u{2026}",
                            (_, false, false) => "Sign in",
                        };
                        let r = {
                            let ui = &mut *ui;
                            {
                                big_button(
                                    ui,
                                    rect,
                                    !locked,
                                    label,
                                    egui::Id::new("pa-boot-submit"),
                                    tok::PRIMARY,
                                    Color32::from_rgb(0xd4, 0x20, 0x21),
                                    Color32::WHITE,
                                    (tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM),
                                )
                            }
                        };
                        if r.clicked() {
                            if b.screen == Screen::Connect {
                                connect = true;
                            } else {
                                submit = true;
                            }
                        }
                    }
                    Row::Server => {
                        let line = match (b.screen, b.register) {
                            (Screen::Connect, _) => "",
                            (_, true) => "Creating an account on ",
                            _ => "Signing in to ",
                        };
                        let f = font(0.8 * REM);
                        let code = FontId::new(0.8 * REM, FontFamily::Name("mono".into()));
                        let w1 = pa_client_core::emoji::text_width(&painter, line, &f, tok::DIM);
                        let w2 = painter.layout_no_wrap(b.server.clone(), code.clone(), tok::MUTED).size().x;
                        let x = x0 + 0.1 * REM + ((content_w - 0.2 * REM) - (w1 + w2)) / 2.0;
                        // The caption sits a pixel lower than the monospace address beside it (measured: ink rows 408-415).
                        pa_client_core::emoji::paint_text(&painter, x, ttop + p.h / 2.0 + 1.0, line, &f, tok::DIM);
                        pa_client_core::emoji::paint_text(&painter, x + w1, ttop + p.h / 2.0, &b.server, &code, tok::MUTED);
                    }
                    Row::Alt => {
                        let f = font(0.85 * REM);
                        let toggle_label = if b.register || b.screen == Screen::Totp { "Back to sign in" } else { "Create an account" };
                        let items = [(toggle_label, 0u8), ("Change server", 1), ("Developer tools", 2)];
                        let widths: Vec<f32> = items
                            .iter()
                            .map(|(t, _)| pa_client_core::emoji::text_width(&painter, t, &f, tok::LINK) + 0.8 * REM)
                            .collect();
                        let sep_w = pa_client_core::emoji::text_width(&painter, "\u{00b7}", &f, SEP_COLOR) + 0.4 * REM;
                        let total = widths.iter().sum::<f32>() + 2.0 * sep_w;
                        let mut x = rect.center().x - total / 2.0;
                        for (i, (t, kind)) in items.iter().enumerate() {
                            let r = Rect::from_min_size(Pos2::new(x, ttop), Vec2::new(widths[i], p.h));
                            // Everything but the developer tools is disabled while a request is in flight.
                            let on = *kind == 2 || !locked;
                            let resp = ui.interact(r, egui::Id::new(("pa-boot-alt", *kind)), if on { Sense::click() } else { Sense::hover() });
                            let color = if on && resp.hovered() { tok::TEXT } else { tok::LINK };
                            let color = if on { color } else { color.gamma_multiply(0.5) };
                            let tw = pa_client_core::emoji::text_width(&painter, t, &f, color);
                            let tx = r.left() + 0.4 * REM;
                            pa_client_core::emoji::paint_text(&painter, tx, r.center().y, t, &f, color);
                            // text-decoration: underline
                            let uy = r.center().y + 0.5 * f.size * 0.5 + 3.0;
                            painter.hline(tx..=tx + tw, uy.round() + 0.5, Stroke::new(1.0, color));
                            if on && resp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() && on {
                                match kind {
                                    0 if b.screen == Screen::Totp => to_signin = true,
                                    0 => toggle = true,
                                    1 => change_server = true,
                                    _ => info!("developer tools: the desktop shell's DevTools do not exist in this client"),
                                }
                            }
                            x += widths[i];
                            if i < 2 {
                                pa_client_core::emoji::paint_text(&painter, x + 0.2 * REM, r.center().y, "\u{00b7}", &f, SEP_COLOR);
                                x += sep_w;
                            }
                        }
                    }
                }
            }
            // Enter in any input is the form's submit.
            if enter && !locked {
                let in_field = [Field::Server, Field::Login, Field::Password, Field::Token, Field::Code]
                    .iter()
                    .any(|f| ui.memory(|m| m.has_focus(f.id())));
                if in_field {
                    if b.screen == Screen::Connect {
                        connect = true;
                    } else {
                        submit = true;
                    }
                }
            }
            if connect && !locked {
                b.connect();
            }
            if submit && !locked {
                b.submit();
            }
            if pair {
                if waiting {
                    // Cancel: stop polling, put the screen back the way it was.
                    b.pairing = None;
                    b.busy = None;
                    b.screen = Screen::SignIn;
                } else if !busy {
                    b.error = None;
                    b.start_pairing();
                }
            }
            if toggle {
                b.register = !b.register;
                b.error = None;
                b.admin_token.clear();
                b.want_focus = Some(if b.register && !b.login.is_empty() { Field::Token } else { Field::Login });
            }
            if to_signin {
                b.screen = Screen::SignIn;
                b.ticket.clear();
                b.code.clear();
                b.error = None;
                b.want_focus = Some(Field::Login);
                b.ask_provider();
            }
            if change_server {
                b.screen = Screen::Connect;
                b.provider = None;
                b.error = None;
                b.register = false;
                b.want_focus = Some(Field::Server);
                b.select_once = !b.server.is_empty();
            }
        });
    Ok(())
}

/// `input.select()`: the whole text of the field with this id, selected.
fn select_all(ctx: &egui::Context, id: egui::Id, len: usize) {
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(len))));
        state.store(ctx, id);
    }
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
