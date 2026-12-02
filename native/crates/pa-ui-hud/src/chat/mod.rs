//! The chat panel's state and rules (UI-52..57, UI-59, UI-60, UI-61; WIRE-23, WIRE-24, WIRE-43).
//!
//! Everything here is a pure function of what happened: the log (120 lines), the input with its
//! 200 UTF-16 unit cap, the 100-entry history with draft restore, TAB completion, the unread dot,
//! the 8 s idle fade and the routing of a submitted line (`/help`, the client-handled commands, the
//! registry check, `chat` or `command` to the server). Drawing is `view.rs`.

mod view;

pub use view::{ChatView, show_chat};

use std::collections::VecDeque;

use pa_scene::ChatEvent;
use pa_shared::commands::{
    self, ClientOutcome, Submit, client_command, commands_for_group, may_run,
};
use pa_shared::consts::CHAT_MAX_UTF16;
use pa_shared::js;
use pa_wire::ClientMsg;

use crate::Intent;

/// Log lines kept (`trim()` in the TS: the oldest are removed past this).
pub const LOG_MAX_LINES: usize = 120;
/// Sent lines remembered for Up/Down.
pub const HISTORY_MAX: usize = 100;
/// Activity keeps the panel opaque for this long (`activeUntil = now + 8000`).
pub const ACTIVE_MS: f64 = 8000.0;
/// Opacity while idle.
pub const IDLE_OPACITY: f32 = 0.1;
/// Default panel width, 24 rem.
pub const DEFAULT_WIDTH: f32 = 24.0 * 20.0;
/// Default log height, 13 rem.
pub const DEFAULT_LOG_HEIGHT: f32 = 13.0 * 20.0;
/// Resize minimum width.
pub const MIN_WIDTH: f32 = 220.0;
/// Resize minimum log height.
pub const MIN_LOG_HEIGHT: f32 = 64.0;
/// The input's placeholder.
pub const PLACEHOLDER: &str = "Press Enter to chat\u{2026}";

/// A `/command` split on whitespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slash {
    /// Lower-cased name, no slash.
    pub name: String,
    /// Remaining words joined by one space.
    pub args: String,
}

/// Splits `/<name> <args…>` on whitespace; `None` if the line is not a command.
pub fn parse_slash(line: &str) -> Option<Slash> {
    let rest = line.strip_prefix('/')?;
    let mut words = rest
        .split(pa_shared::js::is_js_whitespace)
        .filter(|w| !w.is_empty());
    let name = words.next()?.to_lowercase();
    let args = words.collect::<Vec<_>>().join(" ");
    Some(Slash { name, args })
}

/// What routing one submitted line produced (WIRE-43).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Routed {
    /// Local system lines, in order (help output, refusals, `Reloading…`).
    pub system: Vec<String>,
    /// What leaves the chat panel.
    pub intents: Vec<Intent>,
}

/// Routes a submitted (already trimmed, non-empty) line in the TS order: not a command is a
/// `chat`; `help` is local; `admin-site`, `reload` and `matrix` are the client's; a name the
/// registry does not know, or an admin name for a non-admin, is refused locally with the client's
/// own wording; only a known, permitted name is sent as `command {name, args}`.
pub fn route(line: &str, is_admin: bool, identity_known: bool) -> Routed {
    let mut r = Routed::default();
    match commands::submit(line, is_admin) {
        Submit::Chat(text) => r.intents.push(Intent::Send(ClientMsg::Chat { text })),
        Submit::System(s) => r.system.push(s),
        Submit::Send { name, args } => r
            .intents
            .push(Intent::Send(ClientMsg::Command { name, args })),
        Submit::Client { name, args } => {
            match client_command(&name, &args, is_admin, identity_known) {
                ClientOutcome::System(s) => r.system.push(s),
                ClientOutcome::OpenAdmin => r.intents.push(Intent::OpenAdminSite),
                ClientOutcome::Reload => {
                    r.system.push("Reloading\u{2026}".to_owned());
                    r.intents.push(Intent::Reload);
                }
                ClientOutcome::OpenMatrix { dm } => r.intents.push(Intent::OpenMatrix(dm)),
            }
        }
    }
    r
}

/// The two clocks a line needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Now {
    /// Monotonic ms (the idle fade).
    pub mono_ms: f64,
    /// Epoch ms (a line without its own `at` is stamped with this).
    pub epoch_ms: f64,
}

/// Local `HH:MM` of an epoch time. The host installs the real zone; the default is UTC.
pub type LocalHhmm = fn(epoch_ms: f64) -> (u32, u32);

/// UTC `HH:MM`, the default [`LocalHhmm`].
pub fn utc_hhmm(epoch_ms: f64) -> (u32, u32) {
    let mins = (epoch_ms / 60_000.0).floor() as i64;
    let day = mins.rem_euclid(24 * 60);
    ((day / 60) as u32, (day % 60) as u32)
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// `HH:MM`.
    pub ts: String,
    /// Sender (empty for a system line).
    pub from: String,
    /// The text.
    pub text: String,
    /// A local italic system line.
    pub system: bool,
}

/// Chat panel state.
#[derive(Debug, Clone)]
pub struct ChatState {
    /// The log, oldest first, at most [`LOG_MAX_LINES`].
    pub lines: VecDeque<Line>,
    /// The input box's text (at most 200 UTF-16 units).
    pub input: String,
    /// Sent history, oldest first.
    pub history: Vec<String>,
    /// History cursor: -1 = not browsing, else steps back from the newest.
    pub hist_idx: i32,
    /// The text that was being typed when browsing started.
    pub draft: String,
    /// The panel is open (it starts closed every time, nothing persists it).
    pub open: bool,
    /// A non-ambient line arrived while the panel was closed.
    pub unread: bool,
    /// Monotonic ms until which the panel counts as active.
    pub active_until: f64,
    /// Panel width, px.
    pub width: f32,
    /// Log height, px.
    pub log_height: f32,
    /// One-shot: put the keyboard focus in the input at the next draw.
    pub want_focus: bool,
    /// One-shot: scroll the log to the bottom at the next draw.
    pub force_bottom: bool,
    /// The input had focus at the last draw (the host suspends game keys meanwhile).
    pub focused: bool,
    /// Local clock.
    pub local_hhmm: LocalHhmm,
}

impl Default for ChatState {
    fn default() -> Self {
        Self {
            lines: VecDeque::new(),
            input: String::new(),
            history: Vec::new(),
            hist_idx: -1,
            draft: String::new(),
            open: false,
            unread: false,
            active_until: 0.0,
            width: DEFAULT_WIDTH,
            log_height: DEFAULT_LOG_HEIGHT,
            want_focus: false,
            force_bottom: false,
            focused: false,
            local_hhmm: utc_hhmm,
        }
    }
}

impl ChatState {
    fn stamp(&self, at: Option<f64>, now: Now) -> String {
        // `at ? new Date(at) : new Date()`; a value `Date` cannot represent would print `NaN:NaN`
        // in the TS (DEV-HUD-2), here it reads as "now".
        let t = at.filter(|a| a.is_finite() && *a != 0.0 && a.abs() <= 8.64e15);
        let (h, m) = (self.local_hhmm)(t.unwrap_or(now.epoch_ms));
        format!("{h:02}:{m:02}")
    }

    fn trim_log(&mut self) {
        while self.lines.len() > LOG_MAX_LINES {
            self.lines.pop_front();
        }
    }

    /// Any activity keeps the panel opaque for 8 s.
    pub fn bump(&mut self, now: Now) {
        self.active_until = now.mono_ms + ACTIVE_MS;
    }

    /// A line somebody (or something) said. `ambient` is the world talking on a timer: it reads
    /// like any line and never lights the unread dot.
    pub fn add_chat_line(
        &mut self,
        from: &str,
        text: &str,
        at: Option<f64>,
        ambient: bool,
        now: Now,
    ) {
        let ts = self.stamp(at, now);
        self.lines.push_back(Line {
            ts,
            from: from.to_owned(),
            text: text.to_owned(),
            system: false,
        });
        self.trim_log();
        if !self.open && !ambient {
            self.unread = true;
        }
        self.bump(now);
    }

    /// A local italic system line. It always scrolls to the bottom and never lights the dot.
    pub fn add_system_line(&mut self, text: &str, now: Now) {
        let ts = self.stamp(None, now);
        self.lines.push_back(Line {
            ts,
            from: String::new(),
            text: text.to_owned(),
            system: true,
        });
        self.trim_log();
        self.force_bottom = true;
        self.bump(now);
    }

    /// The scene's chat events (`chat`, `furnitureSay`, `chatHistory`, `system`).
    ///
    /// A history replay goes through [`add_chat_line`](Self::add_chat_line) like the TS, so a
    /// zone whose history holds a non-ambient line lights the dot at once (the panel starts
    /// closed): the spec keeps that.
    pub fn on_event(&mut self, ev: &ChatEvent, now: Now) {
        match ev {
            ChatEvent::Line {
                from,
                text,
                at,
                ambient,
            } => self.add_chat_line(from, text, *at, *ambient, now),
            ChatEvent::History(lines) => {
                for l in lines {
                    let from = if l.from.is_empty() { "?" } else { &l.from };
                    self.add_chat_line(
                        from,
                        &l.text,
                        (l.at != 0.0).then_some(l.at),
                        l.ambient,
                        now,
                    );
                }
            }
            ChatEvent::System(t) => self.add_system_line(t, now),
        }
    }

    /// Opens the panel (clears the unread dot, restarts the fade, asks for focus). The caller
    /// closes the online list: they are mutually exclusive.
    pub fn open_panel(&mut self, now: Now) {
        self.open = true;
        self.unread = false;
        self.want_focus = true;
        self.bump(now);
    }

    /// Closes the panel.
    pub fn close_panel(&mut self) {
        self.open = false;
        self.focused = false;
    }

    /// The HUD button: opens (and focuses) a closed panel, closes an open one.
    pub fn toggle(&mut self, now: Now) {
        if self.open {
            self.close_panel();
        } else {
            self.open_panel(now);
        }
    }

    /// The input's cap: at most 200 UTF-16 units, cut on a character boundary.
    pub fn clamp_input(&mut self) {
        clamp_utf16(&mut self.input, CHAT_MAX_UTF16);
    }

    /// `pushHistory`: consecutive duplicates are not added, the oldest of 100 goes.
    pub fn push_history(&mut self, text: &str) {
        if self.history.last().map(String::as_str) != Some(text) {
            self.history.push(text.to_owned());
        }
        if self.history.len() > HISTORY_MAX {
            self.history.remove(0);
        }
        self.hist_idx = -1;
        self.draft.clear();
    }

    /// `navHistory(dir)`: `-1` is Up (older, clamped at the oldest, the typed text is kept as the
    /// draft when browsing starts), `+1` is Down (newer; past the newest the draft returns;
    /// ignored when not browsing).
    pub fn nav_history(&mut self, dir: i32) {
        if self.history.is_empty() {
            return;
        }
        let n = self.history.len() as i32;
        if dir < 0 {
            if self.hist_idx == -1 {
                self.draft = self.input.clone();
            }
            self.hist_idx = (self.hist_idx + 1).min(n - 1);
        } else {
            if self.hist_idx == -1 {
                return;
            }
            self.hist_idx -= 1;
        }
        self.input = if self.hist_idx == -1 {
            self.draft.clone()
        } else {
            self.history[(n - 1 - self.hist_idx) as usize].clone()
        };
        self.clamp_input();
    }

    /// TAB completion of the command name (UI-55). Only when the input starts with `/` and has no
    /// whitespace yet. One match completes to `/<name> `; several complete to their longest common
    /// prefix, or, when that adds nothing, list them as a system line.
    pub fn autocomplete(&mut self, is_admin: bool, now: Now) {
        let Some(after) = self.input.strip_prefix('/') else {
            return;
        };
        if after.chars().any(js::is_js_whitespace) {
            return;
        }
        let prefix = after.to_lowercase();
        let matches: Vec<&str> = commands_for_group(is_admin)
            .into_iter()
            .map(|c| c.name)
            .filter(|n| n.starts_with(&prefix))
            .collect();
        match matches.as_slice() {
            [] => {}
            [one] => self.input = format!("/{one} "),
            [first, rest @ ..] => {
                let mut lcp: &str = first;
                for n in rest {
                    let common = lcp
                        .chars()
                        .zip(n.chars())
                        .take_while(|(a, b)| a == b)
                        .map(|(a, _)| a.len_utf8())
                        .sum::<usize>();
                    lcp = &lcp[..common];
                }
                if lcp.chars().count() > prefix.chars().count() {
                    self.input = format!("/{lcp}");
                } else {
                    let list: Vec<String> = matches.iter().map(|n| format!("/{n}")).collect();
                    self.add_system_line(&format!("Commands: {}", list.join(", ")), now);
                }
            }
        }
    }

    /// Enter in the input: the trimmed text, if any, goes to the history and is routed; the input
    /// clears either way and the history cursor resets.
    pub fn submit(&mut self, is_admin: bool, identity_known: bool, now: Now) -> Vec<Intent> {
        let text = js::trim(&self.input).to_owned();
        let mut out = Vec::new();
        if !text.is_empty() {
            self.push_history(&text);
            let r = route(&text, is_admin, identity_known);
            for s in &r.system {
                self.add_system_line(s, now);
            }
            out = r.intents;
        }
        self.input.clear();
        self.hist_idx = -1;
        out
    }

    /// Escape in the input: clears it and leaves the history cursor.
    pub fn escape(&mut self) {
        self.input.clear();
        self.hist_idx = -1;
        self.focused = false;
    }

    /// The panel's opacity target: 1 while active, hovered or focused, else [`IDLE_OPACITY`].
    pub fn opacity_target(&self, now_mono_ms: f64, hovered_or_focused: bool) -> f32 {
        if hovered_or_focused || now_mono_ms < self.active_until {
            1.0
        } else {
            IDLE_OPACITY
        }
    }

    /// Milliseconds until the fade starts (for the host's repaint deadline), if it is pending.
    pub fn fade_in_ms(&self, now_mono_ms: f64) -> Option<f64> {
        (self.open && now_mono_ms < self.active_until).then_some(self.active_until - now_mono_ms)
    }
}

/// Cuts `s` to at most `max` UTF-16 units on a character boundary (an astral character that would
/// straddle the limit is dropped whole, as a `maxLength` input refuses it).
pub fn clamp_utf16(s: &mut String, max: usize) {
    let cut = js::truncate_utf16(s, max).len();
    s.truncate(cut);
}

/// Whether `cmd` may be listed or run by this viewer (registry group filter).
pub fn permitted(name: &str, is_admin: bool) -> bool {
    commands::lookup(name).is_some_and(|c| may_run(c, is_admin))
}

#[cfg(test)]
mod tests;
