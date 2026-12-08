//! The time clock: client/src/timetracking/TimeTrackingUI.ts (the face and the settings behind
//! ⚙) plus the desktop half that used to live in Electron's main process ([`crate::tt_native`]).
//!
//! The panel is `"time"`, opened by walking up to a time-clock (`actionReady {kind:'timeClock'}`,
//! routed by the social area). It says one of three things, precisely:
//!
//! * browser build — there is no keychain to hold the password, so no TimeTracking at all;
//! * desktop, not set up — connect an account, here, on this machine;
//! * desktop, connected — today's total and the punch buttons.
//!
//! Whatever the account's state, the server learns only the one-word status (`workStatus`),
//! re-sent on every poll (the server's heartbeat), on reconnect, and blanked on disconnect.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
#[cfg(not(target_arch = "wasm32"))]
use pa_client_core::kit::Tone;
use pa_client_core::kit::{self, tok};
#[cfg(not(target_arch = "wasm32"))]
use pa_client_core::net::{Connection, Outbox};
#[cfg(not(target_arch = "wasm32"))]
use pa_client_core::server_io::ServerAccess;
use pa_client_core::{Panels, egui};
#[cfg(not(target_arch = "wasm32"))]
use serde_json::{Value, json};

#[cfg(not(target_arch = "wasm32"))]
use crate::tt_model::{SettingsView, Snapshot, WorkAction, format_worked_time};

/// The panel id this area draws.
pub const PANEL: &str = "time";

pub struct TimetrackingPlugin;

impl Plugin for TimetrackingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TimeClock>()
            .add_systems(EguiPrimaryContextPass, draw);
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(Update, native::tick);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum View {
    #[default]
    Clock,
    Settings,
}

#[derive(Resource, Default)]
pub struct TimeClock {
    #[cfg(not(target_arch = "wasm32"))]
    st: native::State,
    #[allow(dead_code)]
    view: View,
}

impl TimeClock {
    /// PROBE ONLY (`PIXEL_RS_PROBE`, `scripts/rust-ui-compare.sh`): put the panel into the state the
    /// original's shot stub describes, with no TimeTracking service and no keychain behind it:
    /// `unconfigured|nokeychain|loading|unknown|working|break|off|error|settings-new|
    /// settings-connected|settings-error|settings-suggest`. The running clock is pinned to the
    /// reference's 3:18 (3:07 booked plus 11 minutes running). Nothing runs this when the probe is off.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn probe_stage(&mut self, variant: &str) {
        native::probe_stage(self, variant);
    }
    #[cfg(target_arch = "wasm32")]
    pub fn probe_stage(&mut self, _variant: &str) {}
}

fn draw(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    #[allow(unused_mut)] mut clock: ResMut<TimeClock>,
    #[cfg(not(target_arch = "wasm32"))] access: Option<Res<ServerAccess>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let mut open = panels.is_open(PANEL);
    if !open {
        return Ok(());
    }
    kit::popover(&ctx, "pa-time", "Time Clock", true, &mut open, |ui| {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = &mut clock;
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "The time clock only works in the pixel-agents desktop app. Your TimeTracking password is kept \
                         in your computer's keychain, which a browser tab has no access to \u{2014} so there is nothing \
                         here to punch with.",
                    )
                    .color(tok::MUTED),
                )
                .wrap(),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        native::body(ui, &mut clock, access.as_deref());
    });
    #[cfg(not(target_arch = "wasm32"))]
    native::dialogs(&ctx, &mut clock);
    panels.set(PANEL, open);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::sync::{Arc, Mutex};

    use bevy::tasks::futures_lite::future::{block_on, poll_once};
    use bevy::tasks::{IoTaskPool, Task};

    use super::*;
    use crate::http;
    use crate::tt_native::{self, POLL_INTERVAL_MS, Service, now_ms};

    const SECRET_PLACEHOLDER: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

    pub enum Outcome {
        Loaded(SettingsView, Option<Snapshot>),
        Snapshot(Snapshot),
        Booked(Result<Snapshot, String>),
        Saved(Result<SettingsView, String>),
        Disconnected(SettingsView),
    }

    #[derive(Default)]
    pub struct State {
        service: Arc<Mutex<Service>>,
        settings: Option<SettingsView>,
        snapshot: Option<Snapshot>,
        task: Option<Task<Outcome>>,
        booking: bool,
        saving: bool,
        started: bool,
        last_poll: i64,
        panel_was_open: bool,
        /// The last status told to the server, re-sent on reconnect.
        reported: Option<String>,
        was_connected: bool,
        // The settings form.
        url: String,
        user: String,
        password: String,
        form_error: Option<String>,
        suggest: Option<http::Pending>,
        suggestion: Option<String>,
        alert: Option<String>,
        confirm_disconnect: bool,
        /// A probe staged the state: no service is read or polled.
        probe: bool,
    }

    /// See [`TimeClock::probe_stage`].
    pub fn probe_stage(clock: &mut TimeClock, variant: &str) {
        let connected = SettingsView {
            base_url: "https://tt.example.com".into(),
            username: "tester".into(),
            has_password: true,
            keychain_available: true,
            configured: true,
        };
        let empty = SettingsView { keychain_available: true, ..SettingsView::default() };
        let now = now_ms();
        let min = 60_000;
        let snap = |status, completed: i64, running: Option<i64>, can: [bool; 3], error: Option<&str>| Snapshot {
            configured: true,
            status,
            running_since: running,
            completed_ms: completed,
            can,
            as_of: now,
            error: error.map(str::to_owned),
        };
        use crate::tt_model::WorkStatus;
        let st = &mut clock.st;
        st.probe = true;
        st.started = true;
        st.snapshot = None;
        st.suggestion = None;
        st.form_error = None;
        st.alert = None;
        st.confirm_disconnect = false;
        clock.view = View::Clock;
        let (settings, snapshot, settings_view) = match variant {
            "unconfigured" => (empty, None, false),
            "nokeychain" => (SettingsView { keychain_available: false, ..empty }, None, false),
            "loading" => (connected, None, false),
            "unknown" => (connected, Some(snap(WorkStatus::None, 0, None, [false; 3], None)), false),
            "working" => (
                connected,
                Some(snap(WorkStatus::Working, (3 * 60 + 7) * min, Some(now - 11 * min), [false, true, true], None)),
                false,
            ),
            "break" => (
                connected,
                Some(snap(WorkStatus::Break, (4 * 60 + 30) * min, None, [true, false, true], None)),
                false,
            ),
            "off" => (connected, Some(snap(WorkStatus::Away, 8 * 60 * min, None, [true, false, false], None)), false),
            "error" => (
                connected,
                Some(snap(
                    WorkStatus::Working,
                    60 * min,
                    None,
                    [true; 3],
                    Some("TimeTracking did not answer. Check the server address and try again later."),
                )),
                false,
            ),
            "settings-new" | "settings-suggest" => (empty, None, true),
            "settings-connected" | "settings-error" => {
                (connected, Some(snap(WorkStatus::Working, 0, None, [true; 3], None)), true)
            }
            other => {
                warn!("probe: unknown time variant {other}");
                return;
            }
        };
        st.url = settings.base_url.clone();
        st.user = settings.username.clone();
        st.password.clear();
        st.settings = Some(settings);
        st.snapshot = snapshot;
        if settings_view {
            clock.view = View::Settings;
        }
        match variant {
            "settings-error" => clock.st.form_error = Some("Login failed: wrong username or password.".into()),
            "settings-suggest" => clock.st.suggestion = Some("https://timetracking.acme.example".into()),
            _ => {}
        }
    }

    fn spawn(st: &mut State, f: impl FnOnce(&mut Service) -> Outcome + Send + 'static) {
        let svc = st.service.clone();
        st.task = Some(IoTaskPool::get().spawn(async move {
            blocking::unblock(move || {
                let mut s = svc.lock().unwrap_or_else(|e| e.into_inner());
                f(&mut s)
            })
            .await
        }));
    }

    fn report(st: &mut State, out: &mut Outbox, snapshot: &Snapshot) {
        let status = if snapshot.configured {
            snapshot.status.as_str()
        } else {
            ""
        };
        out.send("workStatus", json!({ "status": status }));
        st.reported = Some(status.to_owned());
    }

    pub fn tick(
        mut clock: ResMut<TimeClock>,
        mut out: ResMut<Outbox>,
        panels: Res<Panels>,
        connection: Option<Res<Connection>>,
    ) {
        let clock = &mut *clock;
        let st = &mut clock.st;
        if st.probe {
            return;
        }
        let now = now_ms();
        if !st.started {
            st.started = true;
            // Boot: read the settings, and if an account is set up, its status at once — so the
            // glyph is live before anyone walks up to a clock.
            spawn(st, |s| {
                let view = tt_native::settings_view();
                let snap = view.configured.then(|| s.refresh_status());
                Outcome::Loaded(view, snap)
            });
            st.last_poll = now;
        }
        if let Some(t) = st.task.as_mut()
            && let Some(done) = block_on(poll_once(t))
        {
            st.task = None;
            match done {
                Outcome::Loaded(view, snap) => {
                    st.settings = Some(view);
                    if let Some(s) = snap {
                        report(st, &mut out, &s);
                        st.snapshot = Some(s);
                    }
                }
                Outcome::Snapshot(s) => {
                    report(st, &mut out, &s);
                    st.snapshot = Some(s);
                }
                Outcome::Booked(r) => {
                    st.booking = false;
                    match r {
                        Ok(s) => st.snapshot = Some(s),
                        Err(e) => st.alert = Some(e),
                    }
                    if let Some(s) = st.snapshot.clone() {
                        report(st, &mut out, &s);
                    }
                }
                Outcome::Saved(r) => {
                    st.saving = false;
                    match r {
                        Ok(view) => {
                            st.settings = Some(view);
                            clock.view = View::Clock;
                            let svc = st.service.clone();
                            let snap = svc.lock().map(|s| s.snapshot.clone()).unwrap_or_default();
                            report(st, &mut out, &snap);
                            st.snapshot = Some(snap);
                        }
                        Err(e) => st.form_error = Some(e),
                    }
                }
                Outcome::Disconnected(view) => {
                    st.settings = Some(view);
                    st.snapshot = None;
                    // Tell the server the glyph is gone, or it would linger until the session ends.
                    report(st, &mut out, &Snapshot::default());
                    clock.view = View::Clock;
                }
            }
        }

        // Walked up to a clock: the face, and a status that is at most a poll old.
        let open = panels.is_open(PANEL);
        if open && !st.panel_was_open {
            clock.view = View::Clock;
            if st.task.is_none() && st.settings.as_ref().is_some_and(|v| v.configured) {
                spawn(st, |s| Outcome::Snapshot(s.status()));
            }
        }
        st.panel_was_open = open;

        // The poller runs whenever an account is configured, panel open or not.
        if st.settings.as_ref().is_some_and(|v| v.configured)
            && now - st.last_poll >= POLL_INTERVAL_MS
            && st.task.is_none()
        {
            st.last_poll = now;
            spawn(st, |s| Outcome::Snapshot(s.refresh_status()));
        }

        // A (re)connect: the server forgot the status with the old session.
        let connected = connection.is_some_and(|c| *c == Connection::Connected);
        if connected
            && !st.was_connected
            && let Some(r) = st.reported.clone()
        {
            out.send("workStatus", json!({ "status": r }));
        }
        st.was_connected = connected;

        if let Some(p) = st.suggest.as_mut()
            && let Some(r) = p.poll()
        {
            st.suggest = None;
            st.suggestion = r
                .ok()
                .filter(|r| r.ok())
                .and_then(|r| r.json().get("baseUrl").and_then(Value::as_str).map(str::to_owned))
                .filter(|s| !s.is_empty());
        }
    }

    use egui::{Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
    use pa_client_core::emoji;

    const ERR: Color32 = Color32::from_rgb(0xf0, 0x69, 0x6e);
    const WARN_TEXT: Color32 = Color32::from_rgb(0xe0, 0xb0, 0x62);

    /// The body is laid out the way `TimeTrackingUI.ts`'s stylesheet does (every number is a rem of
    /// 20 px or a line height read off the original's boxes) and painted into rectangles.
    pub fn body(ui: &mut egui::Ui, clock: &mut TimeClock, access: Option<&ServerAccess>) {
        match clock.view {
            View::Clock => clock_view(ui, clock),
            View::Settings => settings_view(ui, clock, access),
        }
    }

    /// A rectangle on whole pixels, as the browser snaps a box.
    fn snap(r: Rect) -> Rect {
        Rect::from_min_max(pos2(r.min.x.round(), r.min.y.round()), pos2(r.max.x.round(), r.max.y.round()))
    }

    /// `opacity: .4` over the panel, applied to a colour (a disabled button is one group).
    fn fade(c: Color32, on: bool) -> Color32 {
        if !on {
            return c;
        }
        let bg = tok::SURFACE;
        let mix = |v: u8, b: u8| (f32::from(v) * 0.4 + f32::from(b) * 0.6).round() as u8;
        Color32::from_rgb(mix(c.r(), bg.r()), mix(c.g(), bg.g()), mix(c.b(), bg.b()))
    }

    /// Wrapped text, `line` px per line, left aligned in `rect`'s width; returns the height used.
    #[allow(clippy::too_many_arguments)]
    fn paragraph(ui: &egui::Ui, x: f32, y: f32, w: f32, text: &str, size: f32, line: f32, color: Color32) -> f32 {
        let font = FontId::proportional(size);
        let lines = kit::wrap_words(ui.painter(), text, &font, w);
        for (i, l) in lines.iter().enumerate() {
            emoji::paint_text(ui.painter(), x, y + line * i as f32 + line / 2.0, l, &font, color);
        }
        line * lines.len() as f32
    }

    fn paragraph_height(ui: &egui::Ui, w: f32, text: &str, size: f32, line: f32) -> f32 {
        line * kit::wrap_words(ui.painter(), text, &FontId::proportional(size), w).len() as f32
    }

    /// One of the original's buttons: 2 px border, bevel, label centred; `faded` is `:disabled`.
    #[allow(clippy::too_many_arguments)]
    fn btn(
        ui: &mut egui::Ui,
        rect: Rect,
        label: &str,
        size: f32,
        (fill, top, bottom, ink): (Color32, Color32, Color32, Color32),
        faded: bool,
        sense: bool,
    ) -> egui::Response {
        let rect = snap(rect);
        let resp = ui.interact(
            rect,
            ui.id().with(("tt-btn", label, rect.min.x as i32, rect.min.y as i32)),
            if sense { Sense::click() } else { Sense::hover() },
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, sense, label));
        ui.painter().rect(
            rect,
            CornerRadius::same(7),
            fade(fill, faded),
            Stroke::new(tok::BORDER_W, fade(tok::BORDER, faded)),
            StrokeKind::Inside,
        );
        kit::paint_bevel(ui, rect, fade(top, faded), fade(bottom, faded), 7);
        let font = FontId::proportional(size);
        let ink = fade(ink, faded);
        let tw = emoji::text_width(ui.painter(), label, &font, ink);
        emoji::paint_text(ui.painter(), (rect.center().x - tw / 2.0).round(), rect.center().y, label, &font, ink);
        resp
    }

    const PLAIN: (Color32, Color32, Color32, Color32) = (tok::INSET, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::TEXT);
    const CFG: (Color32, Color32, Color32, Color32) = (tok::INSET, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::MUTED);
    const SAVE: (Color32, Color32, Color32, Color32) = (
        Color32::from_rgb(0x29, 0x27, 0x25),
        tok::BEVEL_TOP,
        Color32::from_rgb(0x14, 0x12, 0x10),
        Color32::from_rgb(0xec, 0xe9, 0xe4),
    );
    const OFF: (Color32, Color32, Color32, Color32) =
        (tok::DANGER, tok::DANGER_TOP, tok::DANGER_BOTTOM, Color32::from_rgb(0xf1, 0xd0, 0xd6));

    fn open_settings(clock: &mut TimeClock) {
        let st = &mut clock.st;
        clock.view = View::Settings;
        st.url = st.settings.as_ref().map(|v| v.base_url.clone()).unwrap_or_default();
        st.user = st.settings.as_ref().map(|v| v.username.clone()).unwrap_or_default();
        st.password.clear();
        st.form_error = None;
        st.suggestion = None;
    }

    fn clock_view(ui: &mut egui::Ui, clock: &mut TimeClock) {
        let w = ui.available_width();
        let (ux, uw) = (ui.cursor().min.x, w);
        let st = &mut clock.st;
        let view = st.settings.clone();
        let configured = view.as_ref().is_some_and(|v| v.configured);
        let keychain = view.as_ref().is_none_or(|v| v.keychain_available);
        let snap_now = st.snapshot.clone();
        let now = now_ms();

        // `.unavailable`: .9 rem, line height 1.55, margin .2 / .8 rem.
        if !configured {
            let text = if view.is_none() {
                "Reading your card\u{2026}"
            } else if !keychain {
                "This system has no keychain, so a TimeTracking password cannot be stored safely. The clock stays \
                 unavailable until one is available."
            } else {
                "No card in this clock yet. Connect your TimeTracking account to punch in and out from the world."
            };
            let h = paragraph_height(ui, uw, text, 18.0, 27.9);
            let total = 4.0 + h + 16.0 + if keychain { 42.0 } else { 0.0 };
            let (rect, _) = ui.allocate_exact_size(vec2(uw, total), Sense::hover());
            // One pixel above the margin: where the browser's line box puts this size's glyphs.
            paragraph(ui, rect.left(), rect.top() + 3.0, uw, text, 18.0, 27.9, tok::MUTED);
            if keychain {
                let cfg = Rect::from_min_size(pos2(ux, rect.top() + 4.0 + h + 16.0), vec2(uw, 42.0));
                if btn(ui, cfg, "\u{2699} Connect your TimeTracking account", 17.0, CFG, false, true).clicked() {
                    open_settings(clock);
                }
            }
            return;
        }

        // `.err`: .8 rem, line height 1.45, margin .3 / .5 rem.
        let err = snap_now.as_ref().and_then(|s| s.error.clone());
        let err_h = err.as_deref().map_or(0.0, |e| paragraph_height(ui, uw, e, 16.0, 23.2));
        let clock_h = if snap_now.as_ref().is_some_and(|s| !s.status.icon().is_empty()) { 79.0 } else { 75.0 };
        let total = 4.0 + clock_h + 16.0 + if err.is_some() { err_h + 10.0 } else { 0.0 } + 43.0 + 14.0 + 42.0;
        let (rect, _) = ui.allocate_exact_size(vec2(uw, total), Sense::hover());
        let p = ui.painter().clone();
        let mut y = rect.top() + 4.0;

        // `.total`: 2.6 rem, 1 px letter spacing; `.state`: a glyph, .4 rem, the label, at .95 rem.
        let total_text = format_worked_time(snap_now.as_ref().map_or(0, |s| s.worked_ms(now)));
        let big = FontId::proportional(52.0);
        let tw = emoji::text_width(&p, &total_text, &big, tok::TEXT_BRIGHT) + total_text.chars().count() as f32;
        kit::paint_spaced(&p, (ux + (uw - tw) / 2.0).round(), y + 26.0, &total_text, &big, tok::TEXT_BRIGHT, 1.0);
        y += 52.0 + 4.0;
        let small = FontId::proportional(19.0);
        let (icon, label) = match &snap_now {
            Some(s) => (
                s.status.icon(),
                if s.status.label().is_empty() { "Unknown" } else { s.status.label() },
            ),
            None => ("", "Reading your card\u{2026}"),
        };
        let gw = if icon.is_empty() { 0.0 } else { emoji::text_width(&p, icon, &small, tok::MUTED) };
        let lw = emoji::text_width(&p, label, &small, tok::MUTED);
        let sw = gw + 8.0 + lw;
        let sx = ux + (uw - sw) / 2.0;
        let line_h = clock_h - 52.0 - 4.0;
        if !icon.is_empty() {
            emoji::paint_text(&p, sx, y + line_h / 2.0, icon, &small, tok::MUTED);
        }
        emoji::paint_text(&p, sx + gw + 8.0, y + line_h / 2.0, label, &small, tok::MUTED);
        y += line_h + 16.0;
        if let Some(e) = &err {
            paragraph(ui, ux, y, uw, e, 16.0, 23.2, ERR);
            y += err_h + 10.0;
        }

        // `.acts`: three equal buttons .4 rem apart, 43 px high, 40 % opaque when not allowed.
        let bw = (uw - 16.0) / 3.0;
        let mut book = None;
        for (i, (action, label)) in [
            (WorkAction::Start, "\u{25b6} Start"),
            (WorkAction::Pause, "\u{23f8} Pause"),
            (WorkAction::End, "\u{23f9} End"),
        ]
        .into_iter()
        .enumerate()
        {
            let r = Rect::from_min_size(pos2(ux + i as f32 * (bw + 8.0), y), vec2(bw, 43.0));
            let allowed = snap_now.as_ref().is_some_and(|s| s.can(action));
            let enabled = allowed && !st.booking;
            let resp = btn(ui, r, label, 17.0, PLAIN, !enabled, enabled);
            let resp = if !st.booking && !allowed {
                resp.on_hover_text("TimeTracking doesn't allow this right now")
            } else {
                resp
            };
            if resp.clicked() {
                book = Some(action);
            }
        }
        if let Some(a) = book
            && st.task.is_none()
        {
            st.booking = true;
            spawn(st, move |s| Outcome::Booked(s.book(a)));
        }
        y += 43.0 + 14.0;
        let cfg = Rect::from_min_size(pos2(ux, y), vec2(uw, 42.0));
        if btn(ui, cfg, "\u{2699} Your TimeTracking account", 17.0, CFG, false, true).clicked() {
            open_settings(clock);
        }
        // Only a running entry moves the number; repaint once a second while it does.
        if snap_now.is_some_and(|s| s.running_since.is_some()) {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    fn settings_view(ui: &mut egui::Ui, clock: &mut TimeClock, access: Option<&ServerAccess>) {
        let uw = ui.available_width();
        let st = &mut clock.st;
        let view = st.settings.clone().unwrap_or_default();
        if st.url.trim().is_empty() && st.suggestion.is_none() && st.suggest.is_none() && !st.probe {
            // The server may suggest the company's address (never a credential), once per open.
            if let Some(a) = access {
                st.suggest = Some(http::get(a, "/timetracking/config", None, 64 * 1024));
            }
        }
        let suggest = st.url.trim().is_empty().then(|| st.suggestion.clone()).flatten();
        const HINT: &str = "Stored on this computer only \u{2014} the address and username in the app's own data, the password in \
             your system keychain. The pixel-agents server never receives them; it only learns whether you are \
             working, on a break or off the clock, so your character can show it.";
        let hint_h = paragraph_height(ui, uw, HINT, 16.0, 24.0);
        let warn = !view.keychain_available;
        let err = st.form_error.clone();
        let err_h = err.as_deref().map_or(0.0, |e| paragraph_height(ui, uw, e, 16.0, 23.2));
        let off = view.has_password || !view.base_url.is_empty();

        // Heights, top to bottom (`#pa-tt` rules): subhead 48 + 11, three label+field pairs of 70,
        // the suggestion's 21, the hint, the warning, the error, the buttons .6 rem apart.
        let mut total = 48.0 + 11.0 + 70.0 * 3.0 - 11.0 + 10.0 + hint_h + 4.0;
        if suggest.is_some() {
            total += 21.0;
        }
        if warn {
            total += 6.0 + 23.2;
        }
        if err.is_some() {
            total += 2.0 + err_h + 10.0 - 4.0 + 4.0;
        }
        total += 12.0 + 43.0 + if off { 12.0 + 43.0 } else { 0.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(uw, total), Sense::hover());
        let ux = rect.left();
        let p = ui.painter().clone();
        let mut y = rect.top();

        // `.subhead`: the ◀ chip, the title, a 2 px rule with a lighter line above it.
        let back = Rect::from_min_size(pos2(ux, y), vec2(45.6, 36.0));
        if btn(ui, back, "\u{25c0}", 18.0, (tok::INSET, tok::INSET, tok::INSET, tok::TEXT), false, true)
            .on_hover_text("Back to the clock")
            .clicked()
        {
            clock.view = View::Clock;
            return;
        }
        emoji::paint_text(&p, ux + 45.6 + 10.0, y + 18.0, "Your TimeTracking account", &FontId::proportional(20.0), tok::TEXT);
        p.hline(rect.x_range(), y + 45.5, Stroke::new(1.0, Color32::from_rgb(0x2c, 0x2a, 0x28)));
        p.rect_filled(Rect::from_min_size(pos2(ux, y + 46.0), vec2(uw, 2.0)), 0, tok::BORDER);
        y += 48.0 + 11.0;

        let field = |ui: &mut egui::Ui, y: &mut f32, label: &str, text: &mut String, hint: &str, password: bool| {
            emoji::paint_text(ui.painter(), ux, *y + 8.5, label, &FontId::proportional(17.0), tok::DIM);
            let r = Rect::from_min_size(pos2(ux, *y + 20.0), vec2(uw, 39.0));
            kit::pa_input_id(ui, r, Some(ui.id().with(("tt-field", label))), text, hint, password, true, 300);
            *y += 20.0 + 39.0;
        };
        field(ui, &mut y, "Server", &mut st.url, "https://timetracking.example.com", false);
        if let Some(s) = &suggest {
            y += 5.0;
            let font = FontId::proportional(16.0);
            let lead = "Suggested: ";
            let lw = emoji::text_width(&p, lead, &font, tok::DIM);
            emoji::paint_text(&p, ux, y + 8.0, lead, &font, tok::DIM);
            let lx = ux + lw;
            let sw = emoji::text_width(&p, s, &font, tok::LINK);
            emoji::paint_text(&p, lx, y + 8.0, s, &font, tok::LINK);
            p.hline(lx..=lx + sw, y + 15.0, Stroke::new(1.0, tok::LINK));
            let r = ui.interact(Rect::from_min_size(pos2(lx, y), vec2(sw, 16.0)), ui.id().with("tt-suggest"), Sense::click());
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                st.url = s.clone();
            }
            y += 16.0;
        }
        y += 11.0;
        field(ui, &mut y, "Username", &mut st.user, "", false);
        y += 11.0;
        let pw_hint = if view.has_password { SECRET_PLACEHOLDER } else { "" };
        field(ui, &mut y, "Password", &mut st.password, pw_hint, true);
        y += 10.0;
        y += paragraph(ui, ux, y, uw, HINT, 16.0, 24.0, tok::DIM);
        let mut gap = 4.0;
        if warn {
            gap = 10.0;
            paragraph(
                ui,
                ux,
                y + gap,
                uw,
                "No system keychain \u{2014} the password can't be saved on this machine.",
                16.0,
                23.2,
                WARN_TEXT,
            );
            y += gap + 23.2;
            gap = 0.0;
        }
        if let Some(e) = &err {
            gap = gap.max(6.0);
            paragraph(ui, ux, y + gap, uw, e, 16.0, 23.2, ERR);
            y += gap + err_h;
            gap = 10.0;
        }
        y += gap + 12.0;
        let label = if st.saving {
            "Connecting\u{2026}"
        } else if view.configured {
            "Reconnect"
        } else {
            "Connect"
        };
        let ready = !st.saving && st.task.is_none();
        let save = Rect::from_min_size(pos2(ux, y), vec2(uw, 43.0));
        if btn(ui, save, label, 19.0, SAVE, st.saving, ready).clicked() {
            st.form_error = None;
            st.saving = true;
            let (url, user) = (st.url.trim().to_owned(), st.user.trim().to_owned());
            let pw = std::mem::take(&mut st.password);
            spawn(st, move |s| Outcome::Saved(s.set_settings(&url, &user, Some(&pw))));
        }
        if off {
            y += 43.0 + 12.0;
            let r = Rect::from_min_size(pos2(ux, y), vec2(uw, 43.0));
            if btn(ui, r, "Disconnect", 19.0, OFF, false, true).clicked() {
                st.confirm_disconnect = true;
            }
        }
    }

    /// The alert after a refused booking and the disconnect confirmation (house dialogs).
    pub fn dialogs(ctx: &egui::Context, clock: &mut TimeClock) {
        let st = &mut clock.st;
        if let Some(msg) = st.alert.clone()
            && kit::dialog(ctx, "pa-tt-alert", "Time Clock", &msg, &[("OK", Tone::Primary)]).is_some()
        {
            st.alert = None;
        }
        if st.confirm_disconnect {
            match kit::dialog(
                ctx,
                "pa-tt-disconnect",
                "Disconnect",
                "Disconnect TimeTracking? The stored login is deleted from this computer.",
                &[("Disconnect", Tone::Danger), ("Cancel", Tone::Plain)],
            ) {
                Some(0) => {
                    st.confirm_disconnect = false;
                    if st.task.is_none() {
                        spawn(st, |s| Outcome::Disconnected(s.disconnect()));
                    }
                }
                Some(_) => st.confirm_disconnect = false,
                None => {}
            }
        }
    }
}
