//! The boot controller: a pure state machine, events in, intents out. pa-app performs the
//! intents and feeds the answers back as events. Nothing here touches the network, the keychain
//! or a clock (ui.md 4.1 - 4.3, http.md 3.3 and 3.9).

use pa_kit::KitIntent;
use pa_net::auth::{
    GENERIC_ERROR, NO_ADMIN_TOKEN, NO_LOGIN_ID, PAIRING_TIMED_OUT, RATE_LIMITED_MESSAGE,
    SignInResult, normalize_login_id,
};
use pa_net::{CloseReason, JoinFailure, Origin};
use pa_shared::consts::DEFAULT_ZONE;

use crate::gate::{UpdateEvent, UpdateRequest, VersionChip};
use crate::loading::{LoadingEvent, LoadingProgress};
use crate::strings;

/// Which boot screen is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    /// Before `Event::Start`.
    #[default]
    Starting,
    /// Enter a server address.
    Connection,
    /// Sign-in overlay.
    SignIn,
    /// Joining and loading the world (the loading overlay).
    Loading,
    /// In the world.
    World,
    /// Connection lost (curtain; the health poll runs in pa-net).
    Lost,
    /// Kicked (4100).
    Kicked,
}

/// Sign-in overlay mode.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SignInMode {
    /// Sign in.
    #[default]
    SignIn,
    /// Register with the admin token.
    Register,
    /// TOTP step (the ticket is in [`SignInState::ticket`]).
    Totp,
}

/// A text field of the boot screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// Connection screen: server URL.
    Server,
    /// Login id.
    Login,
    /// Password.
    Password,
    /// Admin token.
    AdminToken,
    /// Authentication code.
    Code,
}

/// A request to move focus (the view applies it once per `seq`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusRequest {
    /// The field.
    pub field: Field,
    /// Select its text too.
    pub select: bool,
    /// Increments with every request.
    pub seq: u64,
}

/// What the person typed (kept across frames; the controller clears what the flow clears).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drafts {
    /// Server address.
    pub server: String,
    /// Login.
    pub login: String,
    /// Password.
    pub password: String,
    /// Admin token.
    pub admin_token: String,
    /// TOTP code.
    pub code: String,
}

/// Connection screen state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConnectionState {
    /// Probing: input and button disabled, the button says "Checking…".
    pub busy: bool,
    /// The inline error.
    pub error: String,
}

/// Sign-in overlay state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignInState {
    /// The mode.
    pub mode: SignInMode,
    /// A request is in flight: every input, submit, change-server and toggle are disabled.
    pub busy: bool,
    /// The error line (`role=alert`).
    pub error: String,
    /// The identity provider's label when the server offers one.
    pub provider: Option<String>,
    /// The second-step ticket (what stands in for the password in `Totp` mode).
    pub ticket: Option<String>,
    /// The browser was opened and the poll is running: the provider button is "Cancel".
    pub pairing: bool,
    /// The user has not cancelled: the provider button is enabled while this is set.
    pub waiting_for_provider: bool,
}

/// Why the bearer could not be stored (UI-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenStoreError {
    /// No secret service exists: the keychain-specific message.
    NoKeychain,
    /// Anything else: the generic message.
    Other,
}

/// How a provider pairing ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairEnd {
    /// The bearer.
    Token(String),
    /// Refused or failed, with the text to show.
    Failed(String),
    /// The deadline passed.
    TimedOut,
    /// The user cancelled.
    Cancelled,
}

/// What the person did on a boot screen. Views return these; pa-app hands each back to the
/// controller as [`Event::Action`].
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Kit effects (copy, open link, repaint).
    Kit(KitIntent),
    /// Connection screen submit.
    Connect,
    /// Sign-in submit (Enter in any field counts).
    Submit,
    /// The mode toggle (`Create an account` / `Back to sign in`).
    ToggleMode,
    /// `Change server` link.
    ChangeServer,
    /// The provider button: start the pairing, or cancel it while waiting.
    Provider,
    /// `Developer tools` link.
    DevTools,
    /// The version chip.
    ChipClick,
    /// The Kicked card's `Reload`.
    Reload,
}

/// Events the controller consumes.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// App start (and every "reload") with what was saved. Unreadable values count as absent.
    Start {
        /// Saved server.
        server: Option<String>,
        /// A non-empty token exists.
        has_token: bool,
    },
    /// A user action from a view.
    Action(Action),
    /// `GET /health` result of [`Intent::Probe`].
    Probe(Result<(), String>),
    /// Result of [`Intent::PersistServer`].
    ServerPersisted(Result<(), String>),
    /// `GET /auth/oauth/config`: the provider label when one is configured.
    ProviderConfig(Option<String>),
    /// Result of [`Intent::SignIn`] / [`Intent::Register`]; `Err` is a transport failure.
    SignIn(Result<SignInResult, String>),
    /// Result of [`Intent::Totp`].
    Totp(Result<SignInResult, String>),
    /// Result of [`Intent::PairStart`]: the authorize URL, or the text to show.
    PairStarted(Result<String, String>),
    /// The pairing poll ended.
    PairEnded(PairEnd),
    /// Result of [`Intent::StoreToken`].
    TokenStored(Result<(), TokenStoreError>),
    /// The room joined.
    Joined,
    /// The join failed, for this zone.
    JoinFailed {
        /// Classification.
        failure: JoinFailure,
        /// The zone that was asked for.
        zone: String,
    },
    /// The session closed.
    Closed(CloseReason),
    /// `/health` answers again after a drop.
    ServerBack,
    /// The loading phase finished.
    Loaded,
    /// The scene's loading progress.
    Loading(LoadingEvent),
    /// `viewerIdentity`: the server's protocol and build version.
    Viewer {
        /// Protocol number, when sent.
        protocol: Option<u32>,
        /// Build version, when sent.
        version: Option<String>,
    },
    /// An undecodable-state report (UI-21).
    Undecodable(String),
    /// The updater answered.
    Update(UpdateEvent),
    /// Someone else writes the status line (arrival point, zone rename, ...).
    Status(String),
    /// Menu "Log out" (UI-13).
    SignOut,
    /// Settings "Change server" was confirmed (UI-14).
    ChangeServerConfirmed,
}

/// What the boot chrome asks pa-app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects.
    Kit(KitIntent),
    /// Make this origin (or none) the configured origin in memory.
    SetOrigin(Option<String>),
    /// `GET /health` of an origin; answer [`Event::Probe`].
    Probe(String),
    /// Persist the origin as the saved server; answer [`Event::ServerPersisted`].
    PersistServer(String),
    /// `GET /auth/oauth/config`; answer [`Event::ProviderConfig`].
    ProbeProvider,
    /// `POST /desktop/token`; the login id is already normalised, the password as typed.
    SignIn {
        /// Login id.
        login: String,
        /// Password.
        password: String,
    },
    /// `POST /desktop/token` with the admin token (registration).
    Register {
        /// Login id.
        login: String,
        /// Password.
        password: String,
        /// Admin token, trimmed.
        admin_token: String,
    },
    /// `POST /desktop/token/totp`.
    Totp {
        /// The ticket.
        ticket: String,
        /// The code as typed.
        code: String,
    },
    /// `POST /desktop/oauth/start`; answer [`Event::PairStarted`].
    PairStart,
    /// Poll the pairing started last; answer [`Event::PairEnded`].
    PairRun,
    /// Flip the pairing's cancel flag.
    PairCancel,
    /// Open this URL in the system browser.
    OpenExternal(String),
    /// Hand the bearer to the secret store; answer [`Event::TokenStored`].
    StoreToken(String),
    /// Clear the stored token (no request).
    ClearToken,
    /// Join the room (the session starts).
    Join,
    /// Leave the room with a consented close (DEV-BOOT-1), best-effort `POST /desktop/signout`,
    /// then clear the token.
    SignOut,
    /// Leave the room, best-effort sign-out, clear the token AND the saved server, then restart
    /// the boot flow (it lands on the connection screen).
    ChangeServer,
    /// Remember the default zone as the last zone (a private zone fell back).
    FallbackToDefaultZone,
    /// A modal alert.
    Alert(String),
    /// Tear the world down and re-run the boot flow: re-read the saved server and token and feed
    /// [`Event::Start`].
    Reload,
    /// `toggleDevTools`.
    ToggleDevTools,
    /// Ask the updater.
    Update(UpdateRequest),
}

/// The controller.
#[derive(Debug, Clone)]
pub struct BootController {
    /// Current screen.
    pub screen: Screen,
    /// Status line (`connecting…` until written; never cleared, the last write stays).
    pub status: String,
    /// Version chip.
    pub chip: VersionChip,
    /// The loading overlay's model.
    pub loading: LoadingProgress,
    /// What the person typed.
    pub drafts: Drafts,
    /// Connection screen.
    pub connection: ConnectionState,
    /// Sign-in overlay.
    pub sign_in: SignInState,
    /// The configured origin (in memory), when one exists.
    pub origin: Option<String>,
    /// A focus request for the view.
    pub focus: Option<FocusRequest>,
    /// The Kicked card's button was pressed (it disables itself).
    pub kicked_reload_pressed: bool,
    has_token: bool,
    detour: bool,
    reload_after_sign_in: bool,
    pending: Option<(String, Option<String>)>,
    focus_seq: u64,
}

impl Default for BootController {
    fn default() -> Self {
        BootController {
            screen: Screen::Starting,
            status: strings::STATUS_INITIAL.to_owned(),
            chip: VersionChip::new(),
            loading: LoadingProgress::default(),
            drafts: Drafts::default(),
            connection: ConnectionState::default(),
            sign_in: SignInState::default(),
            origin: None,
            focus: None,
            kicked_reload_pressed: false,
            has_token: false,
            detour: false,
            reload_after_sign_in: false,
            pending: None,
            focus_seq: 0,
        }
    }
}

impl BootController {
    /// New controller.
    pub fn new() -> BootController {
        BootController::default()
    }

    fn focus(&mut self, field: Field, select: bool) {
        self.focus_seq += 1;
        self.focus = Some(FocusRequest {
            field,
            select,
            seq: self.focus_seq,
        });
    }

    /// Steps the machine.
    pub fn step(&mut self, ev: Event) -> Vec<Intent> {
        let mut out = Vec::new();
        match ev {
            Event::Start { server, has_token } => self.start(server, has_token, &mut out),
            Event::Action(a) => self.action(a, &mut out),
            Event::Probe(r) => self.probed(r, &mut out),
            Event::ServerPersisted(r) => self.persisted(r, &mut out),
            Event::ProviderConfig(label) => self.sign_in.provider = label,
            Event::SignIn(r) => self.first_factor(r, &mut out),
            Event::Totp(r) => self.second_factor(r, &mut out),
            Event::PairStarted(r) => self.pair_started(r, &mut out),
            Event::PairEnded(e) => self.pair_ended(e, &mut out),
            Event::TokenStored(r) => self.token_stored(r, &mut out),
            Event::Joined => strings::STATUS_CONNECTED.clone_into(&mut self.status),
            Event::JoinFailed { failure, zone } => self.join_failed(&failure, &zone, &mut out),
            Event::Closed(reason) => match reason {
                CloseReason::Kicked => {
                    self.screen = Screen::Kicked;
                    self.kicked_reload_pressed = false;
                }
                CloseReason::ServerGone => self.screen = Screen::Lost,
                CloseReason::Deliberate | CloseReason::Code(_) => {}
            },
            Event::ServerBack => {
                if self.screen == Screen::Lost {
                    out.push(Intent::Reload);
                }
            }
            Event::Loaded => {
                self.loading.finish();
                if self.screen == Screen::Loading {
                    self.screen = Screen::World;
                }
            }
            Event::Loading(l) => match l {
                LoadingEvent::Expect(n) => self.loading.expect(n),
                LoadingEvent::Advance(label) => self.loading.advance(label.as_deref()),
                LoadingEvent::Say(s) => self.loading.say(&s),
                LoadingEvent::Finish => self.loading.finish(),
            },
            Event::Viewer { protocol, version } => {
                if let Some(v) = version.as_deref().filter(|v| !v.is_empty()) {
                    self.status = format!("{} · {v}", strings::STATUS_CONNECTED);
                }
                let asks = self.chip.check_protocol(protocol, version.as_deref());
                out.extend(asks.into_iter().map(Intent::Update));
            }
            Event::Undecodable(what) => {
                let asks = self.chip.report_mismatch(&what);
                out.extend(asks.into_iter().map(Intent::Update));
            }
            Event::Update(u) => {
                let asks = self.chip.on_update(u);
                out.extend(asks.into_iter().map(Intent::Update));
            }
            Event::Status(s) => self.status = s,
            Event::SignOut => {
                self.has_token = false;
                self.reload_after_sign_in = true;
                self.show_sign_in(&mut out);
                // The exact order of the contract: leave, best-effort sign-out, clear the token.
                out.insert(0, Intent::SignOut);
            }
            Event::ChangeServerConfirmed => {
                self.has_token = false;
                self.origin = None;
                self.screen = Screen::Starting;
                out.push(Intent::ChangeServer);
            }
        }
        out
    }

    // ---- boot routing (UI-02, HTTP-03) ---------------------------------------------------------

    fn start(&mut self, server: Option<String>, has_token: bool, out: &mut Vec<Intent>) {
        let chip = std::mem::take(&mut self.chip);
        *self = BootController::new();
        // A reload is a fresh process in effect, but a raised gate chip would only be raised
        // again by the next `viewerIdentity`; keeping it avoids a flicker.
        self.chip = chip;
        self.has_token = has_token;
        match server.filter(|s| !s.is_empty()) {
            Some(s) => {
                // No validation and no probe: a dead server surfaces as a join error (ui.md 4.1).
                self.origin = Some(s.clone());
                out.push(Intent::SetOrigin(Some(s)));
                self.after_origin(out);
            }
            None => {
                self.screen = Screen::Connection;
                self.focus(Field::Server, false);
            }
        }
    }

    /// Step 3 of the boot flow: a stored token skips sign-in.
    fn after_origin(&mut self, out: &mut Vec<Intent>) {
        if self.has_token {
            self.begin_join(out);
        } else {
            self.show_sign_in(out);
        }
    }

    fn begin_join(&mut self, out: &mut Vec<Intent>) {
        self.screen = Screen::Loading;
        self.loading = LoadingProgress::default();
        out.push(Intent::Join);
    }

    fn show_sign_in(&mut self, out: &mut Vec<Intent>) {
        self.screen = Screen::SignIn;
        self.sign_in = SignInState::default();
        self.drafts.password.clear();
        self.drafts.admin_token.clear();
        self.drafts.code.clear();
        self.focus(Field::Login, false);
        out.push(Intent::ProbeProvider);
    }

    // ---- actions --------------------------------------------------------------------------------

    fn action(&mut self, a: Action, out: &mut Vec<Intent>) {
        match a {
            Action::Kit(k) => out.push(Intent::Kit(k)),
            Action::Connect => self.connect(out),
            Action::Submit => match self.screen {
                Screen::Connection => self.connect(out),
                Screen::SignIn => self.submit(out),
                _ => {}
            },
            Action::ToggleMode => {
                if self.screen == Screen::SignIn && !self.sign_in.busy {
                    let next = if self.sign_in.mode == SignInMode::SignIn {
                        SignInMode::Register
                    } else {
                        SignInMode::SignIn
                    };
                    self.set_mode(next, out);
                }
            }
            Action::ChangeServer => {
                if self.screen == Screen::SignIn && !self.sign_in.busy {
                    if self.sign_in.mode == SignInMode::Totp {
                        // A ticket belongs to the server that issued it.
                        self.set_mode(SignInMode::SignIn, out);
                    }
                    self.sign_in.error.clear();
                    self.detour = true;
                    self.screen = Screen::Connection;
                    self.connection = ConnectionState::default();
                    self.drafts.server = self.origin.clone().unwrap_or_default();
                    self.focus(Field::Server, !self.drafts.server.is_empty());
                }
            }
            Action::Provider => self.provider_clicked(out),
            Action::DevTools => out.push(Intent::ToggleDevTools),
            Action::ChipClick => {
                let asks = self.chip.click();
                out.extend(asks.into_iter().map(Intent::Update));
            }
            Action::Reload => {
                if self.screen == Screen::Kicked && !self.kicked_reload_pressed {
                    self.kicked_reload_pressed = true;
                    out.push(Intent::Reload);
                }
            }
        }
    }

    // ---- connection screen (UI-03, UI-04, HTTP-04) ---------------------------------------------

    fn connect(&mut self, out: &mut Vec<Intent>) {
        if self.screen != Screen::Connection || self.connection.busy {
            return;
        }
        self.connection.error.clear();
        let origin = match Origin::parse(&self.drafts.server) {
            Ok(o) => o.as_str(),
            Err(e) => {
                self.connection.error = e.to_string();
                self.focus(Field::Server, false);
                return;
            }
        };
        let previous = self.origin.clone();
        self.connection.busy = true;
        // The origin is set BEFORE probing, so the probe targets the candidate.
        self.origin = Some(origin.clone());
        self.pending = Some((origin.clone(), previous));
        out.push(Intent::SetOrigin(Some(origin.clone())));
        out.push(Intent::Probe(origin));
    }

    fn rollback(&mut self, out: &mut Vec<Intent>) {
        if let Some((_, previous)) = self.pending.take() {
            self.origin = previous.clone();
            out.push(Intent::SetOrigin(previous));
        }
        self.connection.busy = false;
        strings::UNREACHABLE.clone_into(&mut self.connection.error);
        self.focus(Field::Server, false);
    }

    fn probed(&mut self, r: Result<(), String>, out: &mut Vec<Intent>) {
        let Some((origin, _)) = self.pending.clone() else {
            return;
        };
        match r {
            Ok(()) => out.push(Intent::PersistServer(origin)),
            Err(_) => self.rollback(out),
        }
    }

    fn persisted(&mut self, r: Result<(), String>, out: &mut Vec<Intent>) {
        if self.pending.is_none() {
            return;
        }
        if r.is_err() {
            self.rollback(out);
            return;
        }
        self.pending = None;
        self.connection = ConnectionState::default();
        if self.detour {
            // Back to sign-in, pointed at the chosen server; the provider is asked again.
            self.detour = false;
            self.screen = Screen::SignIn;
            self.sign_in.busy = false;
            self.sign_in.error.clear();
            self.focus(Field::Login, false);
            out.push(Intent::ProbeProvider);
        } else {
            self.after_origin(out);
        }
    }

    // ---- sign-in (UI-05 .. UI-10) ----------------------------------------------------------------

    fn set_mode(&mut self, next: SignInMode, out: &mut Vec<Intent>) {
        if next == SignInMode::SignIn {
            self.drafts.admin_token.clear();
        }
        if next != SignInMode::Totp {
            self.sign_in.ticket = None;
            self.drafts.code.clear();
            out.push(Intent::ProbeProvider);
        }
        self.sign_in.error.clear();
        let focus = match next {
            SignInMode::Totp => Field::Code,
            SignInMode::Register if !self.drafts.login.is_empty() => Field::AdminToken,
            _ => Field::Login,
        };
        self.sign_in.mode = next;
        self.focus(focus, false);
    }

    fn submit(&mut self, out: &mut Vec<Intent>) {
        if self.sign_in.busy {
            return;
        }
        if self.sign_in.mode == SignInMode::Totp {
            self.sign_in.error.clear();
            let Some(ticket) = self.sign_in.ticket.clone() else {
                self.set_mode(SignInMode::SignIn, out);
                return;
            };
            self.sign_in.busy = true;
            out.push(Intent::Totp {
                ticket,
                code: self.drafts.code.clone(),
            });
            return;
        }
        self.sign_in.error.clear();
        let login = normalize_login_id(&self.drafts.login);
        if login.is_empty() {
            NO_LOGIN_ID.clone_into(&mut self.sign_in.error);
            self.focus(Field::Login, false);
            return;
        }
        let register = self.sign_in.mode == SignInMode::Register;
        let admin_token = if register {
            pa_shared::js::trim(&self.drafts.admin_token).to_owned()
        } else {
            String::new()
        };
        if register && admin_token.is_empty() {
            NO_ADMIN_TOKEN.clone_into(&mut self.sign_in.error);
            self.focus(Field::AdminToken, false);
            return;
        }
        self.sign_in.busy = true;
        // The password goes as typed, never trimmed.
        let password = self.drafts.password.clone();
        out.push(if register {
            Intent::Register {
                login,
                password,
                admin_token,
            }
        } else {
            Intent::SignIn { login, password }
        });
    }

    fn first_factor(&mut self, r: Result<SignInResult, String>, out: &mut Vec<Intent>) {
        if !self.sign_in.busy {
            return;
        }
        match r {
            Ok(SignInResult::Token(t)) => out.push(Intent::StoreToken(t)),
            Ok(SignInResult::NeedsTotp { ticket }) => {
                self.sign_in.busy = false;
                self.set_mode(SignInMode::Totp, out);
                self.sign_in.ticket = Some(ticket);
            }
            Ok(SignInResult::Refused(m)) => self.refused(m),
            Ok(SignInResult::RateLimited) => self.refused(RATE_LIMITED_MESSAGE.to_owned()),
            Ok(SignInResult::TotpRejected { message, .. }) => self.refused(message),
            Err(_) => self.refused(GENERIC_ERROR.to_owned()),
        }
    }

    fn refused(&mut self, message: String) {
        self.sign_in.busy = false;
        self.sign_in.error = message;
        self.focus(Field::Login, false);
    }

    fn second_factor(&mut self, r: Result<SignInResult, String>, out: &mut Vec<Intent>) {
        if !self.sign_in.busy {
            return;
        }
        match r {
            Ok(SignInResult::Token(t)) => out.push(Intent::StoreToken(t)),
            Ok(SignInResult::TotpRejected { message, restart }) => {
                self.sign_in.busy = false;
                if restart {
                    self.set_mode(SignInMode::SignIn, out);
                    self.drafts.password.clear();
                    self.focus(Field::Password, false);
                    self.sign_in.error = message;
                } else {
                    self.sign_in.error = message;
                    self.focus(Field::Code, true);
                }
            }
            Ok(SignInResult::Refused(m)) => {
                self.sign_in.busy = false;
                self.sign_in.error = m;
                self.focus(Field::Code, true);
            }
            Ok(SignInResult::RateLimited) => {
                self.sign_in.busy = false;
                RATE_LIMITED_MESSAGE.clone_into(&mut self.sign_in.error);
                self.focus(Field::Code, true);
            }
            Ok(SignInResult::NeedsTotp { .. }) | Err(_) => {
                self.sign_in.busy = false;
                GENERIC_ERROR.clone_into(&mut self.sign_in.error);
                self.focus(Field::Code, true);
            }
        }
    }

    fn token_stored(&mut self, r: Result<(), TokenStoreError>, out: &mut Vec<Intent>) {
        match r {
            Ok(()) => {
                self.has_token = true;
                self.sign_in = SignInState::default();
                self.drafts.password.clear();
                self.drafts.admin_token.clear();
                self.drafts.code.clear();
                if self.reload_after_sign_in {
                    self.reload_after_sign_in = false;
                    out.push(Intent::Reload);
                } else {
                    self.begin_join(out);
                }
            }
            Err(e) => {
                self.sign_in.busy = false;
                self.sign_in.waiting_for_provider = false;
                self.sign_in.pairing = false;
                self.sign_in.error = match e {
                    TokenStoreError::NoKeychain => strings::NO_KEYCHAIN.to_owned(),
                    TokenStoreError::Other => GENERIC_ERROR.to_owned(),
                };
                let f = if self.sign_in.mode == SignInMode::Totp {
                    Field::Code
                } else {
                    Field::Login
                };
                self.focus(f, false);
            }
        }
    }

    // ---- provider pairing (UI-09) ------------------------------------------------------------------

    fn provider_clicked(&mut self, out: &mut Vec<Intent>) {
        if self.screen != Screen::SignIn || self.sign_in.provider.is_none() {
            return;
        }
        if self.sign_in.waiting_for_provider {
            // Cancel: stop polling; the outcome arrives as `PairEnded(Cancelled)`.
            self.sign_in.waiting_for_provider = false;
            out.push(Intent::PairCancel);
        } else if !self.sign_in.busy {
            self.sign_in.error.clear();
            out.push(Intent::PairStart);
        }
    }

    fn pair_started(&mut self, r: Result<String, String>, out: &mut Vec<Intent>) {
        match r {
            Err(m) => self.sign_in.error = m,
            Ok(url) => {
                self.sign_in.waiting_for_provider = true;
                self.sign_in.pairing = true;
                self.sign_in.busy = true;
                out.push(Intent::OpenExternal(url));
                out.push(Intent::PairRun);
            }
        }
    }

    fn pair_ended(&mut self, e: PairEnd, out: &mut Vec<Intent>) {
        let was_waiting = self.sign_in.waiting_for_provider;
        self.sign_in.waiting_for_provider = false;
        self.sign_in.pairing = false;
        self.sign_in.busy = false;
        // Restores the button's label.
        out.push(Intent::ProbeProvider);
        if !was_waiting {
            return;
        }
        match e {
            PairEnd::Cancelled => {}
            PairEnd::Failed(m) => self.sign_in.error = m,
            PairEnd::TimedOut => PAIRING_TIMED_OUT.clone_into(&mut self.sign_in.error),
            PairEnd::Token(t) => {
                self.sign_in.busy = true;
                out.push(Intent::StoreToken(t));
            }
        }
    }

    // ---- joining and ending (UI-12, UI-16, UI-17) --------------------------------------------------

    fn join_failed(&mut self, f: &JoinFailure, zone: &str, out: &mut Vec<Intent>) {
        match f {
            JoinFailure::Auth => {
                // Reauth: clear the token, show sign-in, reload once signed in again.
                strings::STATUS_SESSION_EXPIRED.clone_into(&mut self.status);
                self.has_token = false;
                self.reload_after_sign_in = true;
                self.show_sign_in(out);
                out.insert(0, Intent::ClearToken);
            }
            JoinFailure::Forbidden if zone != DEFAULT_ZONE => {
                strings::STATUS_ZONE_PRIVATE_RETURNING.clone_into(&mut self.status);
                out.push(Intent::FallbackToDefaultZone);
                out.push(Intent::Reload);
            }
            JoinFailure::Forbidden => {
                strings::STATUS_ZONE_PRIVATE.clone_into(&mut self.status);
                out.push(Intent::Alert(strings::ALERT_ZONE_PRIVATE.to_owned()));
                self.abandon_loading();
            }
            other => {
                self.status = strings::join_failure_text(other);
                self.abandon_loading();
            }
        }
    }

    /// A failed join leaves nothing to wait for: the overlay comes down so the status line and
    /// the menus are reachable (DEV-BOOT-2; the TS leaves the overlay to its 15 s deadline).
    fn abandon_loading(&mut self) {
        self.loading.finish();
        if self.screen == Screen::Loading {
            self.screen = Screen::World;
        }
    }
}
