//! The time clock's face and the settings view behind it (SHELL-47, shell.md 4.8, UI-76).
//!
//! The clock has three distinct things to say and says them precisely: "it does not work here",
//! "you have not set it up" and "here is today's total". The panel is a state machine
//! ([`ClockPanel`]) plus a pure view ([`clock_panel`]) that returns [`PanelIntent`]s; pa-app runs
//! them against the TimeTracking handle and feeds the answers back through the `on_*` methods.
//! Nothing here touches the network or a credential.

use egui::{Align, Color32, Layout, Ui};
use pa_kit::tokens::{MUTED, TEXT, TEXT_BRIGHT};
use pa_kit::{FieldLayout, KitIntent, TextField, house_label};
use pa_shared::worktime::format_worked_time;

use super::look;
use super::protocol::Booking;
use super::service::{Can, WorkSnapshot};
use super::settings::{SettingsPatch, SettingsView};

/// A stored password is shown as this placeholder, never read back.
pub const SECRET_PLACEHOLDER: &str =
    "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";
/// How often the face repaints its local clock while an entry runs.
pub const TICK_MS: u32 = 1000;
/// Title and accessible name of the back button.
pub const BACK_TITLE: &str = "Back to the clock";
/// Title of the settings view.
pub const SETTINGS_TITLE: &str = "Your TimeTracking account";
/// Tooltip of a disabled button.
pub const DISABLED_TOOLTIP: &str = "TimeTracking doesn't allow this right now";
/// What a failed booking says when the call gave no sentence.
pub const BOOK_FALLBACK: &str = "Could not book your working time.";
/// What a failed save says when the call gave no sentence.
pub const SAVE_FALLBACK: &str = "Could not connect.";
/// The confirmation of Disconnect.
pub const DISCONNECT_CONFIRM: &str =
    "Disconnect TimeTracking? The stored login is deleted from this computer.";
/// The fixed hint of the settings view (`TimeTrackingUI.ts:167`).
pub const SETTINGS_HINT: &str = "Stored on this computer only \u{2014} the address and username in the app's own data, the password in your system keychain. The pixel-agents server never receives them; it only learns whether you are working, on a break or off the clock, so your character can show it.";
/// The keychain warning of the settings view.
pub const KEYCHAIN_WARNING: &str =
    "No system keychain \u{2014} the password can't be saved on this machine.";
/// Placeholder of the server field.
pub const SERVER_PLACEHOLDER: &str = "https://timetracking.example.com";

/// Which view the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The clock.
    Clock,
    /// The account settings.
    Settings,
}

/// What the clock view shows, decided from the settings and the snapshot (the F-15 table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClockFace {
    /// No account is connected: a prompt, and the button that fixes it.
    Unconfigured {
        /// The sentence.
        text: &'static str,
        /// The config button is shown (not when the keychain is missing).
        config_button: bool,
        /// Its label.
        config_label: &'static str,
    },
    /// Connected: the clock proper.
    Connected(Connected),
}

/// The connected clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    /// `H:MM`.
    pub total: String,
    /// The status glyph (may be empty).
    pub glyph: &'static str,
    /// The label, `Reading your card…` before the first snapshot, `Unknown` for no label.
    pub label: String,
    /// The snapshot's error line.
    pub error: Option<String>,
    /// Per button: enabled.
    pub enabled: [bool; 3],
    /// Per button: tooltip.
    pub tooltips: [&'static str; 3],
}

/// What the panel asks pa-app for.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelIntent {
    /// Kit effects (copy, open a link).
    Kit(KitIntent),
    /// `book(action)`; the panel is busy until [`ClockPanel::on_booked`].
    Book(Booking),
    /// `getStatus()`, then [`ClockPanel::on_snapshot`] with the answer (also forwarded to the room).
    Refresh,
    /// `getSettings()`, then [`ClockPanel::on_settings`].
    LoadSettings,
    /// `setSettings(...)`, then [`ClockPanel::on_saved`].
    Save(SettingsPatch),
    /// Ask the user to confirm Disconnect (a modal), then call [`ClockPanel::disconnect_confirmed`].
    ConfirmDisconnect(&'static str),
    /// `disconnect()`, then [`ClockPanel::on_disconnected`].
    Disconnect,
    /// A modal alert with this sentence.
    Alert(String),
    /// `/timetracking/config` for the address suggestion, then [`ClockPanel::on_suggestion`].
    FetchSuggestion,
    /// Forward this status to the room as `workStatus`.
    Report(WorkSnapshot),
    /// Repaint after this many ms (the 1 s local ticker, only while an entry runs).
    RepaintAfter(u32),
}

/// The panel's state.
#[derive(Debug, Clone, Default)]
pub struct ClockPanel {
    settings: Option<SettingsView>,
    snapshot: Option<WorkSnapshot>,
    view: Option<View>,
    open: bool,
    busy: bool,
    // settings form
    url: String,
    user: String,
    password: String,
    placeholder_secret: bool,
    form_error: Option<String>,
    suggestion: Option<String>,
    suggestion_asked: bool,
    saving: bool,
    pending: Vec<PanelIntent>,
}

impl ClockPanel {
    /// A panel for a desktop build (always "desktop": the browser texts are unreachable but exist
    /// as constants below for a pixel-compatible port).
    pub fn new() -> ClockPanel {
        ClockPanel::default()
    }

    /// The view shown.
    /// The password field shows the stored-password placeholder (a stored one is never read back).
    pub fn shows_secret_placeholder(&self) -> bool {
        self.placeholder_secret
    }

    /// The view shown.
    pub fn view(&self) -> View {
        self.view.unwrap_or(View::Clock)
    }

    /// A booking is in flight.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// The panel is visible.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The stored snapshot.
    pub fn snapshot(&self) -> Option<&WorkSnapshot> {
        self.snapshot.as_ref()
    }

    /// Construction: load the settings (and, if configured, the status).
    pub fn start(&mut self) -> Vec<PanelIntent> {
        vec![PanelIntent::LoadSettings]
    }

    /// `getSettings()` answered (`None`: the call failed).
    pub fn on_settings(&mut self, s: Option<SettingsView>) -> Vec<PanelIntent> {
        self.settings = s;
        if self.settings.as_ref().is_some_and(|s| s.configured) {
            vec![PanelIntent::Refresh]
        } else {
            Vec::new()
        }
    }

    /// A walk up to a time clock (or away). Opening shows the clock, refreshes, and starts the 1 s
    /// ticker; closing stops it.
    pub fn set_open(&mut self, open: bool) -> Vec<PanelIntent> {
        self.open = open;
        if !open {
            return Vec::new();
        }
        self.view = Some(View::Clock);
        vec![PanelIntent::Refresh, PanelIntent::RepaintAfter(TICK_MS)]
    }

    /// A snapshot, pushed or answered: stored, reported to the room, and (when the panel is open)
    /// redrawn. `None` is a failed `getStatus()`, which stores nothing and reports nothing.
    pub fn on_snapshot(&mut self, s: Option<WorkSnapshot>) -> Vec<PanelIntent> {
        match s {
            Some(s) => {
                self.snapshot = Some(s.clone());
                vec![PanelIntent::Report(s)]
            }
            None => Vec::new(),
        }
    }

    /// The booking answered. On success the snapshot is replaced by the returned one, otherwise a
    /// modal alert shows the sentence; then the status is reported if there is one.
    pub fn on_booked(&mut self, res: Option<Result<WorkSnapshot, String>>) -> Vec<PanelIntent> {
        self.busy = false;
        let mut out = Vec::new();
        match res {
            Some(Ok(s)) => self.snapshot = Some(s),
            Some(Err(e)) => out.push(PanelIntent::Alert(e)),
            None => out.push(PanelIntent::Alert(BOOK_FALLBACK.to_owned())),
        }
        if let Some(s) = self.snapshot.clone() {
            out.push(PanelIntent::Report(s));
        }
        out
    }

    // ---- settings view -------------------------------------------------------------------------

    /// The settings view, as the clock's gear button opens it.
    pub fn open_settings(&mut self) -> Vec<PanelIntent> {
        self.show_view(View::Settings)
    }

    fn show_view(&mut self, v: View) -> Vec<PanelIntent> {
        self.view = Some(v);
        if v != View::Settings {
            return Vec::new();
        }
        let s = self.settings.clone().unwrap_or_default();
        self.url = s.base_url.clone();
        self.user = s.username.clone();
        self.password.clear();
        // A stored password is never read back, only replaced.
        self.placeholder_secret = s.has_password;
        self.form_error = None;
        self.saving = false;
        self.suggestion = None;
        // The pixel-agents server can suggest the company's address, so users do not type one the
        // operator already knows.
        if self.url.trim().is_empty() {
            self.suggestion_asked = true;
            vec![PanelIntent::FetchSuggestion]
        } else {
            self.suggestion_asked = false;
            Vec::new()
        }
    }

    /// The suggestion answered; shown only while the field is still empty.
    pub fn on_suggestion(&mut self, url: Option<String>) {
        if self.url.trim().is_empty() {
            self.suggestion = url.filter(|u| !u.is_empty());
        }
    }

    /// The save answered: a failure shows the sentence under the form; a success stores the view,
    /// refreshes and returns to the clock.
    pub fn on_saved(&mut self, res: Option<Result<SettingsView, String>>) -> Vec<PanelIntent> {
        self.saving = false;
        match res {
            Some(Ok(view)) => {
                self.settings = Some(view);
                let mut out = vec![PanelIntent::Refresh];
                out.extend(self.show_view(View::Clock));
                out
            }
            Some(Err(e)) => {
                self.form_error = Some(e);
                Vec::new()
            }
            None => {
                self.form_error = Some(SAVE_FALLBACK.to_owned());
                Vec::new()
            }
        }
    }

    /// The user confirmed Disconnect.
    pub fn disconnect_confirmed(&mut self) -> Vec<PanelIntent> {
        vec![PanelIntent::Disconnect]
    }

    /// `disconnect()` answered (`None`: it failed, keep the old settings). The snapshot is
    /// cleared and an EMPTY status is forwarded explicitly, so the server drops the glyph instead
    /// of waiting for its TTL; then the clock shows.
    pub fn on_disconnected(&mut self, now_ms: i64, view: Option<SettingsView>) -> Vec<PanelIntent> {
        if let Some(v) = view {
            self.settings = Some(v);
        }
        self.snapshot = None;
        let mut out = vec![PanelIntent::Report(WorkSnapshot {
            as_of: now_ms,
            ..WorkSnapshot::empty()
        })];
        out.extend(self.show_view(View::Clock));
        out
    }

    // ---- what the clock face says ------------------------------------------------------------------

    /// Today's total right now: what is booked plus the running entry.
    pub fn worked_ms(&self, now_ms: i64) -> i64 {
        let Some(s) = &self.snapshot else { return 0 };
        let live = s.running_since.map_or(0, |r| (now_ms - r).max(0));
        s.completed_ms + live
    }

    /// The face: unconfigured, or the connected clock (`renderClock`, in its order).
    pub fn face(&self, now_ms: i64) -> ClockFace {
        let configured = self.settings.as_ref().is_some_and(|s| s.configured);
        if !configured {
            let no_keychain = self
                .settings
                .as_ref()
                .is_some_and(|s| !s.keychain_available);
            return ClockFace::Unconfigured {
                text: if no_keychain {
                    "This system has no keychain, so a TimeTracking password cannot be stored safely. The clock stays unavailable until one is available."
                } else {
                    "No card in this clock yet. Connect your TimeTracking account to punch in and out from the world."
                },
                config_button: !no_keychain,
                config_label: "\u{2699} Connect your TimeTracking account",
            };
        }
        let snap = self.snapshot.as_ref();
        let can = snap.map_or(Can::default(), |s| s.can);
        let mut enabled = [false; 3];
        let mut tooltips = [""; 3];
        for (i, b) in Booking::ALL.into_iter().enumerate() {
            let allowed = can.of(b);
            enabled[i] = !self.busy && allowed;
            tooltips[i] = if !self.busy && !allowed {
                DISABLED_TOOLTIP
            } else {
                ""
            };
        }
        ClockFace::Connected(Connected {
            total: format_worked_time(self.worked_ms(now_ms) as f64),
            glyph: snap.map_or("", |s| s.status.icon()),
            label: match snap {
                Some(s) => match s.status.label() {
                    "" => "Unknown".to_owned(),
                    l => l.to_owned(),
                },
                None => "Reading your card\u{2026}".to_owned(),
            },
            error: snap.and_then(|s| s.error.clone()).filter(|e| !e.is_empty()),
            enabled,
            tooltips,
        })
    }

    /// Whether a local repaint every second is needed (only a running entry moves the number).
    pub fn ticking(&self) -> bool {
        self.open
            && self.view() == View::Clock
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.running_since.is_some())
    }
}

/// The browser-build texts, kept for a pixel-compatible port; a native client is always the
/// desktop and never shows them.
pub const UNAVAILABLE_TOO_OLD: &str =
    "This copy of the desktop app is too old to punch the clock \u{2014} update it and try again.";
/// See [`UNAVAILABLE_TOO_OLD`].
pub const UNAVAILABLE_BROWSER: &str = "The time clock only works in the pixel-agents desktop app. Your TimeTracking password is kept in your computer's keychain, which a browser tab has no access to \u{2014} so there is nothing here to punch with.";

/// The clock panel's body. Pure: it draws and returns what the user asked for.
///
/// Hosted by [`clock_popover`] the way the original hosts it: a `.pa-panel.right` popover under the
/// bar, whose body is this.
pub fn clock_panel(ui: &mut Ui, p: &mut ClockPanel, now_ms: i64) -> Vec<PanelIntent> {
    let mut out = std::mem::take(&mut p.pending);
    let mut kit: Vec<KitIntent> = Vec::new();
    // Every gap below is a CSS margin stated in px, so the stack's own spacing is nil.
    ui.spacing_mut().item_spacing = egui::vec2(look::GAP, 0.0);
    match p.view() {
        View::Clock => clock_view(ui, p, now_ms, &mut out),
        View::Settings => settings_view(ui, p, &mut out, &mut kit),
    }
    out.extend(kit.into_iter().map(PanelIntent::Kit));
    if p.ticking() {
        out.push(PanelIntent::RepaintAfter(TICK_MS));
    }
    out
}

/// The popover that holds the clock (`mkPanel('Time Clock', 'right')`: `.pa-panel.right`, 24 rem
/// wide, 3.7 rem from the top and 0.75 rem from the right edge of the window). Returns what the
/// panel asked for and whether its close chip was pressed.
pub fn clock_popover(
    ctx: &egui::Context,
    p: &mut ClockPanel,
    now_ms: i64,
) -> (Vec<PanelIntent>, bool) {
    use pa_kit::tokens::REM;
    let at = egui::pos2(ctx.content_rect().right() - 0.75 * REM, 3.7 * REM);
    let mut out = Vec::new();
    let mut closed = false;
    // `default_size`: a first pass is limited to 600x400 otherwise, and the scroll area inside
    // would then keep the popover at that height.
    let screen = ctx.content_rect();
    let max_h = (screen.height() - 4.7 * REM).max(120.0);
    egui::Area::new(egui::Id::unique("pa-time-clock"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::RIGHT_TOP)
        .default_size(egui::vec2(24.0 * REM, screen.height()))
        .fixed_pos(at)
        .show(ctx, |ui| {
            ui.set_width(24.0 * REM);
            closed =
                pa_kit::scroll_panel(ui, "pa-time-clock", TIME_CLOCK_TITLE, max_h, None, |ui| {
                    out = clock_panel(ui, p, now_ms);
                });
        });
    (out, closed)
}

/// Title of the clock's panel.
pub const TIME_CLOCK_TITLE: &str = "Time Clock";

fn clock_view(ui: &mut Ui, p: &mut ClockPanel, now_ms: i64, out: &mut Vec<PanelIntent>) {
    // `.unavailable` and `.clock` both start 0.2 rem down.
    ui.add_space(0.2 * look::REM);
    match p.face(now_ms) {
        ClockFace::Unconfigured {
            text,
            config_button,
            config_label,
        } => {
            // `.unavailable`: 0.9 rem, line-height 1.55, 0.8 rem below.
            look::paragraph(ui, text, 18.0, 18.0 * 1.55, MUTED);
            ui.add_space(0.8 * look::REM);
            if config_button && look::plain_btn(ui, config_label, look::CFG, true).clicked() {
                out.extend(p.show_view(View::Settings));
            }
        }
        ClockFace::Connected(c) => {
            // `.clock`: a centred column, 0.2 rem apart, 0.8 rem below.
            look::centered(ui, &[(c.total.as_str(), 52.0, TEXT_BRIGHT)], 0.0, 52.0);
            ui.add_space(0.2 * look::REM);
            let state: Vec<(&str, f32, Color32)> = if c.glyph.is_empty() {
                vec![(c.label.as_str(), 19.0, MUTED)]
            } else {
                vec![(c.glyph, 19.0, MUTED), (c.label.as_str(), 19.0, MUTED)]
            };
            // A line with the status glyph is as tall as the glyph's font makes it; without one it is 19 px.
            let row = if c.glyph.is_empty() {
                19.0
            } else {
                look::STATE_ROW
            };
            look::centered(ui, &state, 0.4 * look::REM, row);
            ui.add_space(0.8 * look::REM);
            if let Some(e) = &c.error {
                look::paragraph(ui, e, 16.0, look::NOTE_LINE, look::ERR);
                ui.add_space(0.5 * look::REM);
            }
            // `.acts`: three equal buttons 0.4 rem apart, 0.7 rem below.
            let gap = 0.4 * look::REM;
            let w = (ui.available_width() - 2.0 * gap) / 3.0;
            ui.horizontal(|ui| {
                let labels = ["\u{25B6} Start", "\u{23F8} Pause", "\u{23F9} End"];
                for (i, b) in Booking::ALL.into_iter().enumerate() {
                    let resp = look::action_btn(ui, labels[i], w, c.enabled[i]);
                    let resp = if c.tooltips[i].is_empty() {
                        resp
                    } else {
                        resp.on_hover_text(c.tooltips[i])
                    };
                    if c.enabled[i] && resp.clicked() && !p.busy {
                        p.busy = true;
                        out.push(PanelIntent::Book(b));
                    }
                }
            });
            ui.add_space(0.7 * look::REM);
            if look::plain_btn(ui, "\u{2699} Your TimeTracking account", look::CFG, true).clicked()
            {
                out.extend(p.show_view(View::Settings));
            }
        }
    }
}

fn settings_view(
    ui: &mut Ui,
    p: &mut ClockPanel,
    out: &mut Vec<PanelIntent>,
    kit: &mut Vec<KitIntent>,
) {
    // `.subhead`: the back button and the title, 0.5 rem apart, centred on one line; 0.5 rem of
    // padding and the 2 px rule below.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.5 * look::REM;
        ui.set_height(look::BACK_HEIGHT);
        // `aria-label="Back to the clock"` over a bare glyph: the name is what AccessKit reads.
        let back = look::back_btn(ui, BACK_TITLE);
        if back.on_hover_text(BACK_TITLE).clicked() {
            out.extend(p.show_view(View::Clock));
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            house_label(ui, SETTINGS_TITLE, 20.0, TEXT);
        });
    });
    look::subhead_rule(ui);
    let field =
        |ui: &mut Ui, label: &str, hint: &str, max: usize, password: bool, v: &mut String| {
            look::field_label(ui, label);
            TextField {
                placeholder: hint.to_owned(),
                max_utf16: Some(max),
                password,
                label: label.to_owned(),
            }
            .show_look(ui, v, FieldLayout::default(), look::FIELD);
        };
    field(ui, "Server", SERVER_PLACEHOLDER, 300, false, &mut p.url);
    if let Some(s) = p.suggestion.clone().filter(|_| p.url.trim().is_empty()) {
        // `.suggest`: 0.8 rem, 0.25 rem below the field.
        ui.add_space(0.25 * look::REM);
        if look::suggestion(ui, &s).clicked() {
            p.url.clone_from(&s);
            p.suggestion = None;
        }
    }
    field(ui, "Username", "", 200, false, &mut p.user);
    let secret = if p.placeholder_secret {
        SECRET_PLACEHOLDER
    } else {
        ""
    };
    field(ui, "Password", secret, 200, true, &mut p.password);
    // `.hint`: 0.8 rem, line-height 1.5, 0.5 rem above and 0.2 rem below.
    ui.add_space(0.5 * look::REM);
    look::hint(ui, SETTINGS_HINT, kit);
    let s = p.settings.clone().unwrap_or_default();
    // What stands between the hint and the button, in the margins CSS adds up: a margin between
    // blocks collapses to the larger one, the button's own never does.
    let mut below = 0.2 * look::REM;
    if !s.keychain_available && p.settings.is_some() {
        ui.add_space(0.5 * look::REM);
        look::paragraph(ui, KEYCHAIN_WARNING, 16.0, look::NOTE_LINE, look::WARNING);
        below = 0.0;
    }
    if let Some(e) = p.form_error.clone() {
        ui.add_space(0.3 * look::REM);
        look::paragraph(ui, &e, 16.0, look::NOTE_LINE, look::ERR);
        below = 0.5 * look::REM;
    }
    ui.add_space(below + 0.6 * look::REM);
    let save_label = if p.saving {
        "Connecting\u{2026}"
    } else if s.configured {
        "Reconnect"
    } else {
        "Connect"
    };
    if look::plain_btn(ui, save_label, look::SAVE, !p.saving).clicked() {
        p.form_error = None;
        p.saving = true;
        out.push(PanelIntent::Save(SettingsPatch {
            base_url: Some(pa_shared::js::trim(&p.url).to_owned()),
            username: Some(pa_shared::js::trim(&p.user).to_owned()),
            // A blank password field with one already stored means "keep it".
            password: (!p.password.is_empty()).then(|| p.password.clone()),
        }));
    }
    if s.has_password || !s.base_url.is_empty() {
        ui.add_space(0.6 * look::REM);
        if look::plain_btn(ui, "Disconnect", look::OFF, true).clicked() {
            out.push(PanelIntent::ConfirmDisconnect(DISCONNECT_CONFIRM));
        }
    }
}
