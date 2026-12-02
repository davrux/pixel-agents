//! The shell: identity, window policy, start-up order, reveal, close-to-tray, the quit sequence,
//! the navigation allow-list, the tray model, the unread count, liveness while hidden
//! (shell.md 3, 4.1-4.4, 4.11).
//!
//! The shell is a state machine over a model of the window that pa-app keeps up to date; it never
//! touches a window or the tray itself. Every effect is an [`Intent`] that only pa-app executes
//! (WORKSPACE.md: views and subsystems are pure).

use pa_kit::KitIntent;
use pa_platform::paths::HostOs;
use pa_platform::tray::{TrayEvent, TrayHost, TrayItem, VoiceState, ids, standard_menu};
use pa_platform::{AppPaths, Platform};

use crate::Config;

/// Window title (SHELL-59; the page `<title>` of the Electron client, U+00B7).
pub const WINDOW_TITLE: &str = "pixel-agents \u{b7} MetroCity";
/// Initial window size (SHELL-04): 1280x800, no remembered size or position, no minimum.
pub const WINDOW_SIZE: (u32, u32) = (1280, 800);
/// Window background (SHELL-04), the canvas colour.
pub const WINDOW_BACKGROUND: &str = "#14161c";
/// The application menu bar is dropped on Linux and Windows (SHELL-04); macOS ships a minimal
/// real menu regardless (P-02).
pub const WINDOW_HAS_MENU_BAR: bool = false;
/// Close-to-tray is off unless the user turns it on (`CLOSE_TO_TRAY_DEFAULT`).
pub const CLOSE_TO_TRAY_DEFAULT: bool = false;
/// The log line of the "no tray host" rule (`main.ts`).
pub const NO_TRAY_HOST_LOG: &str =
    "[tray] no StatusNotifier host on this session; close-to-tray disabled";
/// No in-app permission prompt exists (SHELL-56): the page's requests were granted without one
/// and only the OS asks (macOS TCC).
pub const SHOWS_PERMISSION_PROMPTS: bool = false;

/// App identity (SHELL-01, DEV-18). The data directory name is a constant, not derived from the
/// display name.
pub mod identity {
    pub use pa_platform::identity::{APP_ID, DATA_DIR_NAME, DISPLAY_NAME};
    /// Linux executable name.
    pub const EXECUTABLE: &str = "pixel-agents-native";
    /// Linux desktop file name (`<app id>.desktop`).
    pub const DESKTOP_FILE: &str = "org.pixelagents.native.desktop";
}

/// `Info.plist` usage descriptions the OS needs to be able to ask at all (SHELL-56, P-09).
pub const MACOS_USAGE_DESCRIPTIONS: [(&str, &str); 2] = [
    (
        "NSMicrophoneUsageDescription",
        "Pixel Agents uses the microphone for voice chat and calls.",
    ),
    (
        "NSCameraUsageDescription",
        "Pixel Agents uses the camera when you turn it on in a call.",
    ),
];

/// One step of the start-up order (SHELL-05, 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartStep {
    /// The state directory exists and the data-directory-keyed single-instance lock is taken
    /// (a second launch reveals the first and exits).
    SingleInstance,
    /// Trusted certificates load, then the one verifier is installed: the first connection is
    /// already intercepted.
    TrustStore,
    /// The close-to-tray preference loads, so a close can never read an unloaded default.
    CloseToTray,
    /// The TimeTracking poller starts when an account is configured, with no window and no user
    /// action; its first push reaches nobody (the clock panel asks for the status itself).
    TimeTracking,
    /// The window is created.
    Window,
    /// The tray is created, after the window and never gating it.
    Tray,
    /// The two "no tray means close-to-tray off" rules apply.
    TrayRules,
    /// Mumble hotkeys, best effort.
    Hotkeys,
    /// macOS dock activation is wired to `reveal`.
    Activate,
}

/// The order of 4.1, as data.
pub const START_ORDER: [StartStep; 9] = [
    StartStep::SingleInstance,
    StartStep::TrustStore,
    StartStep::CloseToTray,
    StartStep::TimeTracking,
    StartStep::Window,
    StartStep::Tray,
    StartStep::TrayRules,
    StartStep::Hotkeys,
    StartStep::Activate,
];

/// What closing the window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Hide the window (close-to-tray, or a macOS close: DEV-SHELL-1).
    Hide,
    /// Run the quit sequence.
    Quit,
}

/// The model of the window the shell decides against. pa-app reports changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowState {
    /// A window exists.
    pub exists: bool,
    /// It is shown (not hidden to the tray).
    pub visible: bool,
    /// It is minimised.
    pub minimized: bool,
    /// It has input focus.
    pub focused: bool,
}

/// What may run while the window is in a state (SHELL-55): hiding removes the window from view
/// and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Liveness {
    /// Frames are drawn.
    pub render: bool,
    /// Room connection, `workStatus`, Matrix sync, Mumble stay up.
    pub network: bool,
    /// The TimeTracking poller runs.
    pub timetracking: bool,
}

/// What the tray menu is derived from (F-11 cross product).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrayState {
    /// Unread count.
    pub unread: u32,
    /// Mumble state mirrored on the menu.
    pub voice: VoiceState,
    /// Close to tray (read at build time).
    pub close_to_tray: bool,
}

/// What the bridge's window-control calls ask for (SHELL-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowControl {
    /// `closeWindow`: the same path as the titlebar close, so it honours close-to-tray.
    Close,
    /// `reload`: restart the session (replaces `reloadApp`).
    Reload,
    /// `toggleDevTools`: no native analogue; the intent exists so the HUD button keeps its place.
    ToggleDevTools,
}

/// A desktop-only HUD control (SHELL-58).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HudControl {
    /// The button's glyph.
    pub glyph: &'static str,
    /// Tooltip / accessible name.
    pub title: &'static str,
    /// CSS class of the original.
    pub class: &'static str,
    /// What it asks for.
    pub action: WindowControl,
}

/// The two controls appended after the `☰` menu in a desktop build (`OfficeScene.ts:3099-3114`).
pub const HUD_CONTROLS: [HudControl; 2] = [
    HudControl {
        glyph: "\u{1F6E0}",
        title: "Toggle developer tools",
        class: "pa-btn",
        action: WindowControl::ToggleDevTools,
    },
    HudControl {
        glyph: "\u{2715}",
        title: "Close app",
        class: "pa-btn pa-close",
        action: WindowControl::Close,
    },
];

/// Title of the time clock's docked panel (`OfficeScene.ts:3176-3185`).
pub const TIME_CLOCK_PANEL_TITLE: &str = "Time Clock";

/// Shell effects. Only pa-app executes them.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// Kit effects.
    Kit(KitIntent),
    /// Create the window (there is none).
    CreateWindow,
    /// Restore it from minimised.
    Restore,
    /// Show it (it was hidden).
    Show,
    /// Focus it.
    Focus,
    /// Hide the window (not minimise: leave the taskbar and dock too).
    Hide,
    /// Quit step 1: tear down voice (a clean leave for the voice server).
    ShutdownVoice,
    /// Quit step 2: stop the TimeTracking poller and drop its session.
    ShutdownTimeTracking,
    /// Quit step 3: destroy the tray icon (a stale one lingers in some panels).
    DestroyTray,
    /// Quit step 4: exit the process.
    Quit,
    /// Remember an accepted certificate and retry.
    TrustAccepted {
        /// Host.
        host: String,
        /// Fingerprint.
        fingerprint: String,
    },
    /// Rebuild the tray menu (only when something it shows changed: rebuilding closes an open
    /// menu).
    TrayMenu(Vec<TrayItem>),
    /// Tray icon variant and tooltip for this unread count.
    TrayUnread(u32),
    /// Dock / launcher badge count (set even with no tray).
    Badge(u32),
    /// Show a desktop notification (already capped).
    Notify {
        /// Title, at most 120 UTF-16 units.
        title: String,
        /// Body, at most 500 UTF-16 units.
        body: String,
        /// No sound.
        silent: bool,
    },
    /// Open an http(s) URL in the system browser.
    OpenExternal(String),
    /// Ask the voice client to toggle the microphone (the tray flips nothing itself).
    ToggleMic,
    /// Ask the voice client to toggle deafen.
    ToggleDeafen,
    /// Run the interactive update check.
    CheckForUpdates,
    /// Restart the session (the reload call).
    Reload,
    /// Developer tools (no native analogue; pa-app may open diagnostics).
    ToggleDevTools,
}

/// What the navigation allow-list decides about a URL (SHELL-10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Navigation {
    /// An http(s) URL: the system browser opens it.
    OpenExternal(String),
    /// Anything else is dropped without an error.
    Drop,
}

/// The shell.
pub struct Shell {
    paths: AppPaths,
    os: HostOs,
    /// What the file says (never rewritten by a forced-off).
    stored_close_to_tray: bool,
    /// What this run honours.
    close_to_tray: bool,
    /// True once the app is shutting down, so a close stops being intercepted.
    quitting: bool,
    window: WindowState,
    unread: u32,
    voice: VoiceState,
    tray_present: bool,
}

impl Shell {
    /// Creates the shell: reads the config, decides close-to-tray against the tray host (no host
    /// forces it off for this run and leaves the stored value alone).
    pub fn new(platform: &Platform, paths: AppPaths) -> Shell {
        Shell::with_os(platform, paths, HostOs::current())
    }

    /// [`Shell::new`] for an explicit OS (the macOS rules are testable on any host).
    pub fn with_os(platform: &Platform, paths: AppPaths, os: HostOs) -> Shell {
        // The state directory exists before anything writes to it (owner-only on Unix).
        if let Err(e) = paths.ensure() {
            tracing::warn!("state directory not created: {e}");
        }
        let config = Config::read(&paths);
        let stored = config.close_to_tray.unwrap_or(CLOSE_TO_TRAY_DEFAULT);
        let mut shell = Shell {
            paths,
            os,
            stored_close_to_tray: stored,
            close_to_tray: stored,
            quitting: false,
            window: WindowState::default(),
            unread: 0,
            voice: VoiceState::default(),
            tray_present: true,
        };
        if !platform.tray.host_available() {
            shell.tray_unavailable(true);
        }
        shell
    }

    /// The tray could not be shown (the icon failed to build, or the session bus says outright
    /// that nothing listens): no way back from a hidden window and no way to switch the
    /// preference off, so close-to-tray is off for this run. The stored value stays.
    pub fn tray_unavailable(&mut self, log: bool) {
        self.tray_present = false;
        if self.close_to_tray {
            if log {
                tracing::info!("{NO_TRAY_HOST_LOG}");
            }
            self.close_to_tray = false;
        }
    }

    /// The late answer of an asynchronous tray probe: only an outright absence has an effect,
    /// `Unknown` is never absence.
    pub fn tray_probed(&mut self, host: TrayHost) {
        if host.forces_close_to_tray_off() {
            self.tray_unavailable(true);
        }
    }

    /// Whether this run honours close-to-tray.
    pub fn close_to_tray(&self) -> bool {
        self.close_to_tray
    }

    /// What `pixel-config.json` holds for close-to-tray.
    pub fn stored_close_to_tray(&self) -> bool {
        self.stored_close_to_tray
    }

    /// The tray checkbox: the in-memory value is authoritative at once (and is true again even
    /// after a force: the force is not sticky), the write is fire-and-forget.
    pub fn set_close_to_tray(&mut self, on: bool) {
        self.close_to_tray = on;
        self.stored_close_to_tray = on;
        if let Err(e) = Config::set_close_to_tray(&self.paths, on) {
            tracing::debug!("closeToTray not saved: {e}");
        }
    }

    // ---- window model ------------------------------------------------------------------------

    /// The window model.
    pub fn window(&self) -> WindowState {
        self.window
    }

    /// A window was created (visible, focused).
    pub fn window_created(&mut self) {
        self.window = WindowState {
            exists: true,
            visible: true,
            minimized: false,
            focused: true,
        };
    }

    /// The window is gone.
    pub fn window_destroyed(&mut self) {
        self.window = WindowState::default();
    }

    /// The window was shown or hidden.
    pub fn window_visible(&mut self, visible: bool) {
        self.window.visible = visible;
        if !visible {
            self.window.focused = false;
        }
    }

    /// The window was minimised or restored.
    pub fn window_minimized(&mut self, minimized: bool) {
        self.window.minimized = minimized;
        if minimized {
            self.window.focused = false;
        }
    }

    /// The window gained or lost focus.
    pub fn window_focused(&mut self, focused: bool) {
        self.window.focused = focused;
    }

    /// SHELL-54: the Matrix notifier's "is the app focused" (`!document.hidden &&
    /// document.hasFocus()`). Hidden to tray, minimised, no window: not focused.
    pub fn app_focused(&self) -> bool {
        let w = self.window;
        w.exists && w.visible && !w.minimized && w.focused
    }

    /// SHELL-55: hiding or minimising stops the drawing and nothing else; a window that does not
    /// exist at all (macOS, last window closed) draws nothing either, while the shell-side
    /// TimeTracking keeps running.
    pub fn liveness(&self) -> Liveness {
        let w = self.window;
        Liveness {
            render: w.exists && w.visible && !w.minimized,
            network: true,
            timetracking: true,
        }
    }

    // ---- close, reveal, quit -----------------------------------------------------------------

    /// The window's close button, the titlebar close, `closeWindow`, Alt/Cmd+F4: all raise the
    /// same event. Hides when close-to-tray is on and the app is not quitting. On macOS a close
    /// also hides (DEV-SHELL-1: the page of the Electron client was gone after a close, the
    /// session with it; here the session survives and a reveal needs no reload). Otherwise the
    /// quit sequence runs.
    pub fn on_close_requested(&mut self) -> CloseAction {
        if self.quitting {
            return CloseAction::Quit;
        }
        if self.close_to_tray || self.os == HostOs::MacOs {
            CloseAction::Hide
        } else {
            CloseAction::Quit
        }
    }

    /// [`Shell::on_close_requested`] as intents.
    pub fn close(&mut self) -> Vec<Intent> {
        match self.on_close_requested() {
            CloseAction::Hide => vec![Intent::Hide],
            CloseAction::Quit => self.quit(),
        }
    }

    /// The last window closed: every platform but macOS quits (4.2).
    pub fn window_all_closed(&mut self) -> Vec<Intent> {
        if self.os == HostOs::MacOs {
            Vec::new()
        } else {
            self.quit()
        }
    }

    /// The one way back to the window (tray Show, tray click, second launch, macOS activate):
    /// create it if gone, restore if minimised, show if hidden, focus.
    pub fn reveal(&mut self) -> Vec<Intent> {
        if !self.window.exists {
            return vec![Intent::CreateWindow];
        }
        let mut out = Vec::new();
        if self.window.minimized {
            out.push(Intent::Restore);
        }
        if !self.window.visible {
            out.push(Intent::Show);
        }
        out.push(Intent::Focus);
        out
    }

    /// A second launch asked the running instance to come back.
    pub fn second_instance(&mut self) -> Vec<Intent> {
        self.reveal()
    }

    /// macOS dock or launcher activation.
    pub fn on_activate(&mut self) -> Vec<Intent> {
        self.reveal()
    }

    /// A notification was clicked (SHELL-24): restore, show, focus the window; with no window,
    /// nothing (unlike `reveal`, a click never creates one).
    pub fn notification_clicked(&mut self) -> Vec<Intent> {
        if !self.window.exists {
            return Vec::new();
        }
        self.reveal()
    }

    /// The quit sequence (`before-quit`): `quitting` first, then voice, the TimeTracking poller
    /// and the tray, then the exit. Idempotent in effect: a second call repeats the same list.
    pub fn quit(&mut self) -> Vec<Intent> {
        self.quitting = true;
        vec![
            Intent::ShutdownVoice,
            Intent::ShutdownTimeTracking,
            Intent::DestroyTray,
            Intent::Quit,
        ]
    }

    /// Whether the quit sequence has started.
    pub fn quitting(&self) -> bool {
        self.quitting
    }

    /// The bridge's window-control calls (SHELL-11).
    pub fn window_control(&mut self, c: WindowControl) -> Vec<Intent> {
        match c {
            WindowControl::Close => self.close(),
            WindowControl::Reload => vec![Intent::Reload],
            WindowControl::ToggleDevTools => vec![Intent::ToggleDevTools],
        }
    }

    // ---- navigation --------------------------------------------------------------------------

    /// The navigation allow-list (`openExternalIfWeb`): `http:` and `https:` go to the system
    /// browser, everything else (and anything unparsable) is dropped. The native client has no
    /// page that navigates, so nothing is ever allowed to load in-app.
    pub fn navigate(&self, url: &str) -> Navigation {
        match pa_platform::validate_external_url(url) {
            Some(href) => Navigation::OpenExternal(href),
            None => Navigation::Drop,
        }
    }

    /// Whether the app may hand `url` to the system browser itself.
    pub fn navigation_allowed(&self, url: &str) -> bool {
        matches!(self.navigate(url), Navigation::OpenExternal(_))
    }

    /// [`Shell::navigate`] as intents.
    pub fn open_external(&self, url: &str) -> Vec<Intent> {
        match self.navigate(url) {
            Navigation::OpenExternal(h) => vec![Intent::OpenExternal(h)],
            Navigation::Drop => Vec::new(),
        }
    }

    // ---- tray, unread, voice mirror, notifications ---------------------------------------------

    /// What the menu is built from right now.
    pub fn tray_state(&self) -> TrayState {
        TrayState {
            unread: self.unread,
            voice: self.voice,
            close_to_tray: self.close_to_tray,
        }
    }

    /// The tray menu for a state (F-11), item for item as `buildMenu`.
    pub fn tray_model(&self, state: &TrayState) -> Vec<TrayItem> {
        standard_menu(state.unread, state.voice, state.close_to_tray)
    }

    /// The menu for the shell's own state.
    pub fn current_tray_menu(&self) -> Vec<TrayItem> {
        self.tray_model(&self.tray_state())
    }

    /// The current unread count.
    pub fn unread(&self) -> u32 {
        self.unread
    }

    /// `setUnreadCount` (SHELL-21): normalise (non-finite and negative are 0, fractions floor),
    /// change-detect, then icon + tooltip + menu line and the dock badge. The badge follows even
    /// with no tray.
    pub fn set_unread_count(&mut self, count: f64) -> Vec<Intent> {
        let next = pa_platform::tray::normalize_unread(count);
        if next == self.unread {
            return Vec::new();
        }
        self.unread = next;
        let mut out = Vec::new();
        if self.tray_present {
            out.push(Intent::TrayUnread(next));
            out.push(Intent::TrayMenu(self.current_tray_menu()));
        }
        out.push(Intent::Badge(next));
        out
    }

    /// SHELL-22: the voice client reports its state; the menu is rebuilt only when one of the
    /// three booleans changed.
    pub fn set_voice_state(&mut self, v: VoiceState) -> Vec<Intent> {
        if v == self.voice {
            return Vec::new();
        }
        self.voice = v;
        if self.tray_present {
            vec![Intent::TrayMenu(self.current_tray_menu())]
        } else {
            Vec::new()
        }
    }

    /// A tray event (SHELL-17..22). A click on a check item flips nothing by itself: the
    /// mic/deafen items only ask the voice client and its report redraws them; the close-to-tray
    /// item sets the preference and rebuilds the menu.
    pub fn on_tray_event(&mut self, e: &TrayEvent) -> Vec<Intent> {
        match e {
            // Windows and macOS reveal on a left click; Linux's click opens the menu on most
            // hosts, and where it reaches us it reveals too (DEV-PLAT-1).
            TrayEvent::IconClicked => self.reveal(),
            TrayEvent::Activated(id) => match id.as_str() {
                ids::SHOW => self.reveal(),
                ids::HIDE => vec![Intent::Hide],
                ids::UPDATES => vec![Intent::CheckForUpdates],
                ids::MUTE => vec![Intent::ToggleMic],
                ids::DEAFEN => vec![Intent::ToggleDeafen],
                ids::CLOSE_TO_TRAY => {
                    let on = !self.close_to_tray;
                    self.set_close_to_tray(on);
                    vec![Intent::TrayMenu(self.current_tray_menu())]
                }
                ids::QUIT => self.quit(),
                _ => Vec::new(),
            },
        }
    }

    /// `notify` (SHELL-23): title capped at 120 and body at 500 UTF-16 units, nothing when both
    /// are empty afterwards, `silent` only when exactly true.
    pub fn notify(&self, title: &str, body: &str, silent: bool) -> Vec<Intent> {
        match pa_platform::notify::clamp_notification(title, body) {
            Some((title, body)) => vec![Intent::Notify {
                title,
                body,
                silent,
            }],
            None => Vec::new(),
        }
    }

    /// The tray tooltip for the current count.
    pub fn tray_tooltip(&self) -> String {
        pa_platform::tray::tooltip(self.unread)
    }
}

/// `https://host[:port]/health` for a server URL the caller typed: `new URL('/health', base)`,
/// so a path on the base is dropped. `None` for anything that is not http(s).
pub fn health_url(raw: &str) -> Option<String> {
    let base = url::Url::parse(raw).ok()?;
    if !matches!(base.scheme(), "http" | "https") {
        return None;
    }
    base.join("/health").ok().map(|u| u.to_string())
}

/// SHELL-15 `probeServer`: reachability of `/health`, true only for a 2xx. Any failure, a
/// non-http(s) URL included, is `false`.
pub async fn probe_server(client: &reqwest::Client, raw: &str) -> bool {
    let Some(url) = health_url(raw) else {
        return false;
    };
    match client.get(url).send().await {
        Ok(r) => r.status().is_success(),
        Err(_) => false,
    }
}
