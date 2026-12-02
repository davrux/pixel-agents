//! The two panels this binary hosts itself: the time clock (UI-87) and the admin overlay (UI-77).
//!
//! Both follow the house rule of the architecture: the view is pure and returns intents, this file
//! is the one place that runs them. Answers come back through the mailbox as [`Answer`]s, so nothing
//! here blocks the loop and a slow install or admin route never delays a frame.

use std::collections::VecDeque;
use std::sync::Arc;

use pa_admin::{AdminCall, AdminState, Intent as AdminIntent};
use pa_kit::KitIntent;
use pa_shell::timetracking::PanelIntent;
use pa_shell::timetracking::service::WorkSnapshot;
use pa_ui_boot::Event as BootEvent;

use crate::hooks::{Answer, ClockAnswer};
use crate::session::AppEvent;
use crate::timeclock::TimeClock;
use crate::window::App;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

// ---- the time clock ------------------------------------------------------------------------------------

impl App {
    /// Starts the time-clock service (SHELL-36): its poller runs while an account is configured, and
    /// the first `getStatus` tells the room `''` when none is.
    pub(crate) fn start_time_clock(&mut self, secrets: Arc<dyn pa_platform::SecretStore>) {
        let mut clock = TimeClock::start(self.rt.handle(), &self.paths, secrets, &self.out);
        let first = clock.panel.start();
        self.clock = Some(clock);
        self.run_clock_intents(first);
    }

    /// A walk up to a time clock: the panel opens, refreshes and starts its ticker.
    pub(crate) fn open_time_clock(&mut self) {
        let Some(c) = &mut self.clock else {
            self.say_status("The time clock is not available.");
            return;
        };
        c.open = true;
        let i = c.panel.set_open(true);
        self.run_clock_intents(i);
    }

    /// The panel's close button.
    pub(crate) fn close_time_clock(&mut self) {
        if let Some(c) = &mut self.clock {
            c.open = false;
            let _ = c.panel.set_open(false);
        }
    }

    /// The status the room is told (`''` when no account is configured), remembered by the app so a
    /// window created later and a restart into another zone both send it (WIRE-31, UI-87).
    pub(crate) fn report_work_status(&mut self, snap: &WorkSnapshot) {
        let status = snap.reported_status().as_str().to_owned();
        self.reported_work_status = Some(status.clone());
        self.send_reported_work_status();
    }

    /// Hands the remembered status to the engine's presence (which sends it now and after every
    /// join).
    pub(crate) fn send_reported_work_status(&mut self) {
        let Some(status) = self.reported_work_status.clone() else {
            return;
        };
        let intents = match &mut self.win {
            Some(r) => r
                .engine
                .presence
                .work_status(&mut r.engine.world.scene, &status),
            None => return,
        };
        self.run_scene_intents(intents);
    }

    pub(crate) fn run_clock_intents(&mut self, intents: Vec<PanelIntent>) {
        let mut q: VecDeque<PanelIntent> = intents.into();
        while let Some(i) = q.pop_front() {
            let Some(handle) = self.clock.as_ref().map(|c| c.handle.clone()) else {
                return;
            };
            let out = self.out.clone();
            match i {
                PanelIntent::Kit(k) => self.run_kit(k),
                PanelIntent::Book(b) => {
                    self.rt.spawn(async move {
                        let r = handle.book(b).await;
                        out.post(AppEvent::Answer(Answer::Clock(ClockAnswer::Booked(Some(
                            r,
                        )))));
                    });
                }
                PanelIntent::Refresh => {
                    self.rt.spawn(async move {
                        let s = handle.get_status().await;
                        out.post(AppEvent::Answer(Answer::Clock(ClockAnswer::Snapshot(
                            Some(s),
                        ))));
                    });
                }
                PanelIntent::LoadSettings => {
                    let v = handle.get_settings();
                    if let Some(c) = &mut self.clock {
                        q.extend(c.panel.on_settings(Some(v)));
                    }
                }
                PanelIntent::Save(patch) => {
                    self.rt.spawn(async move {
                        let r = handle.set_settings(patch).await.map(|s| s.view);
                        out.post(AppEvent::Answer(Answer::Clock(ClockAnswer::Saved(Some(r)))));
                    });
                }
                PanelIntent::ConfirmDisconnect(text) => {
                    let o = pa_kit::dialogs::outcome();
                    self.modals.push(pa_kit::dialogs::confirm(
                        "Disconnect",
                        text,
                        "Disconnect",
                        true,
                        o.clone(),
                    ));
                    self.clock_confirm = Some(o);
                }
                PanelIntent::Disconnect => {
                    let v = handle.disconnect();
                    if let Some(c) = &mut self.clock {
                        q.extend(c.panel.on_disconnected(now_ms(), Some(v)));
                    }
                }
                PanelIntent::Alert(t) => self.modals_alert(&t),
                PanelIntent::FetchSuggestion => {
                    let Some(http) = self.http() else {
                        if let Some(c) = &mut self.clock {
                            c.panel.on_suggestion(None);
                        }
                        continue;
                    };
                    self.rt.spawn(async move {
                        let url = suggested_url(&http).await;
                        out.post(AppEvent::Answer(Answer::Clock(ClockAnswer::Suggestion(
                            url,
                        ))));
                    });
                }
                PanelIntent::Report(s) => self.report_work_status(&s),
                PanelIntent::RepaintAfter(ms) => self.run_kit(KitIntent::RepaintAfter(ms)),
            }
        }
    }

    /// An answer of the service.
    pub(crate) fn on_clock_answer(&mut self, a: ClockAnswer) {
        let Some(c) = &mut self.clock else { return };
        let intents = match a {
            ClockAnswer::Snapshot(s) => c.panel.on_snapshot(s),
            ClockAnswer::Booked(r) => c.panel.on_booked(r),
            ClockAnswer::Saved(r) => c.panel.on_saved(r),
            ClockAnswer::Suggestion(u) => {
                c.panel.on_suggestion(u);
                Vec::new()
            }
        };
        self.run_clock_intents(intents);
    }

    /// Reads the answer of the "Disconnect?" confirmation.
    pub(crate) fn settle_clock_confirm(&mut self) {
        let Some(o) = &self.clock_confirm else { return };
        let written = o
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let answer = match written {
            Some(a) => a,
            None if Arc::strong_count(o) == 1 => pa_kit::dialogs::DialogResult::Cancel,
            None => return,
        };
        self.clock_confirm = None;
        if matches!(answer, pa_kit::dialogs::DialogResult::Ok(_))
            && let Some(c) = &mut self.clock
        {
            let i = c.panel.disconnect_confirmed();
            self.run_clock_intents(i);
        }
    }
}

/// `GET /timetracking/config` for the address the server suggests; `None` for anything else
/// (unset, unauthorized, absent): it is purely optional.
async fn suggested_url(http: &pa_net::Http) -> Option<String> {
    let r = http.get("/timetracking/config", None).await.ok()?;
    if !r.is_ok() {
        return None;
    }
    let v = r.json()?;
    v.get("baseUrl")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

// ---- the admin overlay ------------------------------------------------------------------------------------

impl App {
    /// `/admin-site` and the Settings button: opens the overlay (one at a time).
    pub(crate) fn open_admin_overlay(&mut self) {
        if self.admin.is_some() {
            return;
        }
        let Some(origin) = self.origin.clone() else {
            self.say_status("Sign in to a server first.");
            return;
        };
        self.admin = Some(AdminState::new(&origin));
    }

    /// Runs what the overlay, or the zone widgets the Settings panel embeds, asked for.
    pub(crate) fn run_admin_intents(&mut self, intents: Vec<AdminIntent>) {
        let mut q: VecDeque<AdminIntent> = intents.into();
        while let Some(i) = q.pop_front() {
            match i {
                AdminIntent::Kit(k) => self.run_kit(k),
                AdminIntent::Admin(call) => self.run_admin_call(call),
                AdminIntent::SignOut | AdminIntent::Reauth => {
                    self.admin = None;
                    self.boot_event(BootEvent::SignOut);
                }
                AdminIntent::Close => self.admin = None,
            }
        }
    }

    fn run_admin_call(&mut self, call: AdminCall) {
        let Some(http) = self.http() else { return };
        let out = self.out.clone();
        self.rt.spawn(async move {
            let (id, result) = pa_admin::run_call(&http, &call).await;
            out.post(AppEvent::Answer(Answer::Admin { id, result }));
        });
    }

    /// An admin route answered: the overlay and the embedded widgets each take the ids they own.
    pub(crate) fn on_admin_answer(&mut self, id: u64, result: pa_net::routes::admin::ApiResult) {
        self.menus.on_admin_reply(id, &result);
        let follow = match &mut self.admin {
            Some(a) => a.on_reply(id, result),
            None => Vec::new(),
        };
        self.run_admin_intents(follow);
    }
}
