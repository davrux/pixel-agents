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
    let pos = egui::pos2(ctx.content_rect().right() - 26.0 * tok::REM, 4.0 * tok::REM);
    kit::panel(&ctx, "pa-time", "Time Clock", &mut open, pos, 22.0 * tok::REM, |ui| {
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

    fn muted(ui: &mut egui::Ui, text: &str) {
        ui.add(egui::Label::new(egui::RichText::new(text).color(tok::MUTED)).wrap());
    }

    pub fn body(ui: &mut egui::Ui, clock: &mut TimeClock, access: Option<&ServerAccess>) {
        match clock.view {
            View::Clock => clock_view(ui, clock),
            View::Settings => settings_view(ui, clock, access),
        }
    }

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
        let st = &mut clock.st;
        let Some(view) = st.settings.clone() else {
            muted(ui, "Reading your card\u{2026}");
            return;
        };
        if !view.configured {
            if !view.keychain_available {
                muted(
                    ui,
                    "This system has no keychain, so a TimeTracking password cannot be stored safely. The clock stays \
                     unavailable until one is available.",
                );
                return;
            }
            muted(
                ui,
                "No card in this clock yet. Connect your TimeTracking account to punch in and out from the world.",
            );
            ui.add_space(8.0);
            if kit::button_wide(ui, "\u{2699} Connect your TimeTracking account", Tone::Plain).clicked() {
                open_settings(clock);
            }
            return;
        }
        let snap = st.snapshot.clone();
        let now = now_ms();
        ui.vertical_centered(|ui| {
            let total = format_worked_time(snap.as_ref().map_or(0, |s| s.worked_ms(now)));
            ui.label(egui::RichText::new(total).size(42.0).color(tok::TEXT_BRIGHT));
            let state = match &snap {
                Some(s) => {
                    let label = if s.status.label().is_empty() {
                        "Unknown"
                    } else {
                        s.status.label()
                    };
                    format!("{} {label}", s.status.icon())
                }
                None => "Reading your card\u{2026}".into(),
            };
            ui.label(egui::RichText::new(state.trim()).color(tok::MUTED));
        });
        if let Some(e) = snap.as_ref().and_then(|s| s.error.clone()) {
            ui.label(
                egui::RichText::new(e)
                    .size(13.0)
                    .color(egui::Color32::from_rgb(0xf0, 0x69, 0x6e)),
            );
        }
        ui.add_space(8.0);
        let mut book = None;
        ui.columns(3, |cols| {
            for (i, (action, label)) in [
                (WorkAction::Start, "\u{25b6} Start"),
                (WorkAction::Pause, "\u{23f8} Pause"),
                (WorkAction::End, "\u{23f9} End"),
            ]
            .into_iter()
            .enumerate()
            {
                let allowed = snap.as_ref().is_some_and(|s| s.can(action));
                let enabled = allowed && !st.booking;
                let r = cols[i]
                    .add_enabled_ui(enabled, |ui| kit::button_wide(ui, label, Tone::Plain))
                    .inner;
                let r = if !st.booking && !allowed {
                    r.on_disabled_hover_text("TimeTracking doesn't allow this right now")
                } else {
                    r
                };
                if r.clicked() {
                    book = Some(action);
                }
            }
        });
        if let Some(a) = book
            && st.task.is_none()
        {
            st.booking = true;
            spawn(st, move |s| Outcome::Booked(s.book(a)));
        }
        ui.add_space(8.0);
        if kit::button_wide(ui, "\u{2699} Your TimeTracking account", Tone::Plain).clicked() {
            open_settings(clock);
        }
        // Only a running entry moves the number; repaint once a second while it does.
        if snap.is_some_and(|s| s.running_since.is_some()) {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    fn settings_view(ui: &mut egui::Ui, clock: &mut TimeClock, access: Option<&ServerAccess>) {
        let mut back = false;
        ui.horizontal(|ui| {
            if kit::button(ui, "\u{25c0}", Tone::Plain)
                .on_hover_text("Back to the clock")
                .clicked()
            {
                back = true;
            }
            ui.label(egui::RichText::new("Your TimeTracking account").color(tok::TEXT));
        });
        if back {
            clock.view = View::Clock;
            return;
        }
        let st = &mut clock.st;
        let view = st.settings.clone().unwrap_or_default();
        ui.separator();
        let w = ui.available_width();
        kit::caption(ui, "Server");
        kit::text_field(ui, &mut st.url, "https://timetracking.example.com", w);
        if st.url.trim().is_empty() {
            if st.suggestion.is_none() && st.suggest.is_none() {
                // The server may suggest the company's address (never a credential), once per open.
                if let Some(a) = access {
                    st.suggest = Some(http::get(a, "/timetracking/config", None, 64 * 1024));
                }
            }
            if let Some(s) = st.suggestion.clone() {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Suggested:").size(13.0).color(tok::DIM));
                    if ui.link(egui::RichText::new(&s).size(13.0)).clicked() {
                        st.url = s.clone();
                    }
                });
            }
        }
        kit::caption(ui, "Username");
        kit::text_field(ui, &mut st.user, "", w);
        kit::caption(ui, "Password");
        let hint = if view.has_password { SECRET_PLACEHOLDER } else { "" };
        ui.add(
            egui::TextEdit::singleline(&mut st.password)
                .password(true)
                .hint_text(egui::RichText::new(hint).color(tok::DIM))
                .desired_width(w)
                .background_color(tok::DEEP_INSET)
                .margin(egui::Margin::symmetric(8, 6)),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Stored on this computer only \u{2014} the address and username in the app's own data, the password in \
                     your system keychain. The pixel-agents server never receives them; it only learns whether you are \
                     working, on a break or off the clock, so your character can show it.",
                )
                .size(12.0)
                .color(tok::DIM),
            )
            .wrap(),
        );
        if !view.keychain_available {
            ui.label(
                egui::RichText::new("No system keychain \u{2014} the password can't be saved on this machine.")
                    .size(12.0)
                    .color(egui::Color32::from_rgb(0xe0, 0xb0, 0x62)),
            );
        }
        if let Some(e) = &st.form_error {
            ui.label(
                egui::RichText::new(e)
                    .size(13.0)
                    .color(egui::Color32::from_rgb(0xf0, 0x69, 0x6e)),
            );
        }
        ui.add_space(6.0);
        let label = if st.saving {
            "Connecting\u{2026}"
        } else if view.configured {
            "Reconnect"
        } else {
            "Connect"
        };
        if ui
            .add_enabled_ui(!st.saving && st.task.is_none(), |ui| {
                kit::button_wide(ui, label, Tone::Primary)
            })
            .inner
            .clicked()
        {
            st.form_error = None;
            st.saving = true;
            let (url, user) = (st.url.trim().to_owned(), st.user.trim().to_owned());
            let pw = std::mem::take(&mut st.password);
            spawn(st, move |s| Outcome::Saved(s.set_settings(&url, &user, Some(&pw))));
        }
        if (view.has_password || !view.base_url.is_empty())
            && kit::button_wide(ui, "Disconnect", Tone::Danger).clicked()
        {
            st.confirm_disconnect = true;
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
