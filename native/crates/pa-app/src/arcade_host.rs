//! The arcade and in-world web pages (UI-77): the cabinet picker and lobby, the `pixel-webhost`
//! helper process, and the https-only iframe rule, hosted by the application.
//!
//! `pa-arcade` owns the state machine and the dialogs and returns intents; this file executes them:
//! the three downloads (catalog, allow-list, content, each with the bearer and each abortable
//! because the cabinet may close first), the room messages, and the poll that drains the helper's
//! pipe. Everything that can arrive late goes through the mailbox as an [`ArcadeAnswer`].
//!
//! Without the `webhost` feature the same entry points exist and say so on the status line, so the
//! rest of the application never branches on the feature.

use crate::hooks::ArcadeAnswer;
use crate::window::App;

/// What the arcade's views ask for (an empty list where the arcade is not built).
#[cfg(feature = "webhost")]
pub type Intents = Vec<pa_arcade::Intent>;
/// What the arcade's views ask for (an empty list where the arcade is not built).
#[cfg(not(feature = "webhost"))]
pub type Intents = Vec<()>;

#[cfg(feature = "webhost")]
mod host {
    use super::*;
    use crate::hooks::Answer;
    use crate::session::AppEvent;
    use pa_arcade::{Arcade, Intent};
    use std::collections::HashMap;

    /// The arcade controller and the downloads in flight.
    pub struct Host {
        /// The controller (created at first use: it spawns nothing until a cabinet opens).
        pub arcade: Option<Arcade>,
        /// Downloads that can still be aborted, by the request id of the intent.
        fetches: HashMap<u64, tokio::task::AbortHandle>,
        /// What the controller was last told about the application's other modals.
        pub other_modal: bool,
    }

    impl Default for Host {
        fn default() -> Host {
            Host::new()
        }
    }

    impl Host {
        /// No controller yet.
        pub fn new() -> Host {
            Host {
                arcade: None,
                fetches: HashMap::new(),
                other_modal: false,
            }
        }

        /// The world's keyboard belongs to a cabinet or an arcade dialog.
        pub fn keyboard_blocked(&self) -> bool {
            self.arcade.as_ref().is_some_and(Arcade::keyboard_blocked)
        }

        /// The next time the controller needs a poll, in the app's monotonic milliseconds.
        pub fn next_deadline_ms(&self) -> Option<f64> {
            self.arcade.as_ref().and_then(Arcade::next_deadline_ms)
        }
    }

    impl App {
        fn arcade_ctl(&mut self) -> &mut Arcade {
            let out = self.out.clone();
            let zone = self
                .win
                .as_ref()
                .map(|r| r.engine.zone().to_owned())
                .unwrap_or_default();
            self.arcade_host.arcade.get_or_insert_with(|| {
                let mut a = Arcade::default();
                // A helper's message wakes the loop; the loop then polls (nothing polls on a timer
                // while a connected cabinet is idle).
                a.set_waker(std::sync::Arc::new(move || {
                    out.post(AppEvent::Answer(Answer::Arcade(ArcadeAnswer::Poll)));
                }));
                a.set_zone(zone);
                a
            })
        }

        /// The cabinet at this anchor was reached (`actionReady arcade`). The picker is refused
        /// while any other modal is up (ARCADE-12), so the controller is told about the app's
        /// modals first.
        pub(crate) fn arcade_open(&mut self, col: i32, row: i32) {
            let other = self.other_modal_open();
            self.arcade_host.other_modal = other;
            let a = self.arcade_ctl();
            let mut i = a.set_other_modal_open(other);
            i.extend(a.open(col, row));
            self.run_arcade_intents(i);
        }

        /// A modal of the application (a portal picker, a television or Matrix dialog, a trust
        /// question, a call's kiosk dialog) opened or closed: the controller hears the change, and
        /// a picker or lobby of its own closes through its dismissal path, because only one modal
        /// exists at a time (ARCADE-51). Called every cycle; it acts on a change only.
        pub(crate) fn sync_arcade_modal(&mut self) {
            let other = self.other_modal_open();
            if other == self.arcade_host.other_modal {
                return;
            }
            self.arcade_host.other_modal = other;
            if let Some(a) = &mut self.arcade_host.arcade {
                let i = a.set_other_modal_open(other);
                self.run_arcade_intents(i);
            }
        }

        /// `arcadeLobby`, `arcadeLaunch`, `arcadeSaveData`.
        pub(crate) fn arcade_message(&mut self, msg: &pa_wire::ServerMsg) {
            if self.arcade_host.arcade.is_none() {
                return;
            }
            let i = self.arcade_ctl().on_server_msg(msg);
            self.run_arcade_intents(i);
        }

        /// An `iframe` action: https only, in a helper window or else the system browser.
        pub(crate) fn arcade_iframe(&mut self, url: &str) {
            let i = self.arcade_ctl().open_iframe(url, url);
            self.run_arcade_intents(i);
        }

        /// The zone of the new visit: the picker asks the allow-list per zone, and the cabinets of
        /// the old zone close (their saves are written first by the controller).
        pub(crate) fn arcade_new_visit(&mut self, zone: &str) {
            if let Some(a) = &mut self.arcade_host.arcade {
                let i = a.close_all();
                a.set_zone(zone);
                self.run_arcade_intents(i);
            }
        }

        /// Quit: every helper is killed.
        pub(crate) fn arcade_shutdown(&mut self) {
            if let Some(a) = &mut self.arcade_host.arcade {
                a.shutdown();
            }
        }

        /// Drains the helpers (the waker fired, a deadline passed, or something was just sent).
        pub(crate) fn poll_arcade(&mut self) {
            let now = crate::exec::monotonic_ms();
            if let Some(a) = &mut self.arcade_host.arcade {
                let i = a.poll(now);
                self.run_arcade_intents(i);
            }
        }

        /// Draws the picker, lobby and notices.
        pub(crate) fn show_arcade(&mut self, ctx: &egui::Context) -> Vec<Intent> {
            match &mut self.arcade_host.arcade {
                Some(a) => a.show(ctx),
                None => Vec::new(),
            }
        }

        pub(crate) fn run_arcade_intents(&mut self, intents: Vec<Intent>) {
            for i in intents {
                match i {
                    Intent::Kit(k) => self.run_kit(k),
                    Intent::Send(m) => self.send(m),
                    Intent::OpenExternal(u) => {
                        let _ = pa_platform::open_external(&u);
                    }
                    // Read back through `keyboard_blocked` when the scene's focus is set.
                    Intent::WorldKeyboard(_) => {
                        if let Some(r) = &mut self.win {
                            r.ui_dirty = true;
                        }
                    }
                    Intent::FetchCatalog { ticket } => {
                        let Some(http) = self.http() else {
                            let i = self.arcade_ctl().on_catalog(ticket, Vec::new());
                            self.run_arcade_intents(i);
                            continue;
                        };
                        let out = self.out.clone();
                        self.rt.spawn(async move {
                            let games = pa_arcade::fetch_catalog(&http).await;
                            out.post(AppEvent::Answer(Answer::Arcade(ArcadeAnswer::Catalog {
                                ticket,
                                games,
                            })));
                        });
                    }
                    Intent::FetchAllowed {
                        ticket,
                        zone,
                        cabinet,
                    } => {
                        let Some(http) = self.http() else {
                            let i = self.arcade_ctl().on_allowed(ticket, None);
                            self.run_arcade_intents(i);
                            continue;
                        };
                        let out = self.out.clone();
                        self.rt.spawn(async move {
                            let allowed = pa_arcade::fetch_allowed(&http, &zone, &cabinet).await;
                            out.post(AppEvent::Answer(Answer::Arcade(ArcadeAnswer::Allowed {
                                ticket,
                                allowed,
                            })));
                        });
                    }
                    Intent::FetchContent { id, path } => {
                        let Some(http) = self.http() else {
                            let i = self
                                .arcade_ctl()
                                .on_content(id, pa_arcade::ContentResult::status(401));
                            self.run_arcade_intents(i);
                            continue;
                        };
                        let out = self.out.clone();
                        let h = self.rt.spawn(async move {
                            let result = pa_arcade::fetch_content(&http, &path).await;
                            out.post(AppEvent::Answer(Answer::Arcade(ArcadeAnswer::Content {
                                id,
                                result,
                            })));
                        });
                        self.arcade_host.fetches.insert(id, h.abort_handle());
                    }
                    Intent::AbortContent { id } => {
                        if let Some(h) = self.arcade_host.fetches.remove(&id) {
                            h.abort();
                        }
                    }
                }
            }
        }

        /// A download of the arcade finished.
        pub(crate) fn on_arcade_answer(&mut self, a: ArcadeAnswer) {
            let intents = match a {
                ArcadeAnswer::Poll => {
                    self.poll_arcade();
                    return;
                }
                ArcadeAnswer::Catalog { ticket, games } => {
                    self.arcade_ctl().on_catalog(ticket, games)
                }
                ArcadeAnswer::Allowed { ticket, allowed } => {
                    self.arcade_ctl().on_allowed(ticket, allowed)
                }
                ArcadeAnswer::Content { id, result } => {
                    self.arcade_host.fetches.remove(&id);
                    self.arcade_ctl().on_content(id, result)
                }
            };
            self.run_arcade_intents(intents);
            // What was just sent to a helper may be answered at once.
            self.poll_arcade();
        }
    }
}

#[cfg(not(feature = "webhost"))]
mod host {
    use super::*;

    /// A build without the arcade.
    pub struct Host;

    impl Default for Host {
        fn default() -> Host {
            Host
        }
    }

    impl Host {
        /// Nothing to hold.
        pub fn new() -> Host {
            Host
        }
        /// Never.
        pub fn keyboard_blocked(&self) -> bool {
            false
        }
        /// Never.
        pub fn next_deadline_ms(&self) -> Option<f64> {
            None
        }
    }

    impl App {
        pub(crate) fn arcade_open(&mut self, _col: i32, _row: i32) {
            self.say_status("Arcade cabinets are not in this build.");
        }
        pub(crate) fn arcade_message(&mut self, _msg: &pa_wire::ServerMsg) {}
        pub(crate) fn arcade_iframe(&mut self, url: &str) {
            // No helper window: an https page still opens, in the system browser.
            if url.starts_with("https://") {
                let _ = pa_platform::open_external(url);
            }
        }
        pub(crate) fn arcade_new_visit(&mut self, _zone: &str) {}
        pub(crate) fn arcade_shutdown(&mut self) {}
        pub(crate) fn sync_arcade_modal(&mut self) {}
        pub(crate) fn poll_arcade(&mut self) {}
        pub(crate) fn show_arcade(&mut self, _ctx: &egui::Context) -> Intents {
            Vec::new()
        }
        pub(crate) fn run_arcade_intents(&mut self, _i: Intents) {}
        pub(crate) fn on_arcade_answer(&mut self, _a: ArcadeAnswer) {}
    }
}

pub use host::Host;
