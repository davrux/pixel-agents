//! The engine: one world, one visit, and the rules that turn what the workers post into what the
//! scene sees. It is the part of the application that is the same with or without a window, which
//! is why `--smoke` and the resource oracle can run the real thing.
//!
//! What it adds to [`World`]:
//!
//! * the **generation** of the visit, so an event of a cancelled visit is dropped;
//! * the mapping of session events to scene calls (`on_connected`, `on_join_failed`, `on_leave`) and
//!   the re-send of presence after every join (WIRE-31, UI-87);
//! * the verdicts a headless run reports (joined, loaded, decode errors, a refused join).

use std::sync::Arc;
use std::time::Instant;

use pa_assets::{ArtCache, LoadOutcome, LoadStep};
use pa_net::{CloseReason, Http, JoinFailure, SessionEvent};
use pa_scene::{JoinFailure as SceneJoinFailure, SceneIntent};
use pa_wire::DecodeReport;
use tokio::runtime::Handle;

use crate::events::Outbox;
use crate::hooks::Presence;
use crate::session::{AppEvent, Visit, art_net, start_visit};
use crate::world::World;

/// What a headless run needs to know afterwards.
#[derive(Debug, Default, Clone)]
pub struct Verdicts {
    /// `JOIN_ROOM` was acknowledged.
    pub joined: bool,
    /// The loading phase ended, and how.
    pub loaded: Option<LoadOutcome>,
    /// Every decode report seen.
    pub decode_reports: Vec<DecodeReport>,
    /// The join was refused, and why.
    pub join_failure: Option<JoinFailure>,
    /// The session closed, and why.
    pub closed: Option<CloseReason>,
    /// The last loading step announced.
    pub last_step: Option<LoadStep>,
    /// State patches applied.
    pub patches: u64,
    /// Room messages applied.
    pub messages: u64,
}

/// One visit and the world drawn from it.
pub struct Engine {
    /// The world.
    pub world: World,
    /// The network side of the visit.
    pub visit: Option<Visit>,
    /// The visit's generation.
    pub era: u64,
    /// Presence to re-send after a join.
    pub presence: Presence,
    /// What happened.
    pub verdicts: Verdicts,
    /// What the boot chrome must hear (joined, failed, closed, loading steps, the viewer's
    /// protocol): collected here, drained by whoever owns the controller.
    pub boot_events: Vec<pa_ui_boot::Event>,
    http: Option<Http>,
    rt: Handle,
    out: Outbox<AppEvent>,
    cache: Option<Arc<ArtCache>>,
    zone: String,
    /// The `pa-mem` upkeep thread (pa-platform::memory): asked for a pass when a visit has
    /// finished loading, which is when a burst of decode buffers and first-touch code ends.
    /// Set by the window and the probe; package E shares this handle.
    pub upkeep: Option<pa_platform::memory::UpkeepHandle>,
}

impl Engine {
    /// An engine over `world`, not yet joined.
    pub fn new(
        world: World,
        rt: Handle,
        out: Outbox<AppEvent>,
        cache: Option<Arc<ArtCache>>,
        zone: &str,
    ) -> Engine {
        Engine {
            world,
            visit: None,
            era: 0,
            presence: Presence::default(),
            verdicts: Verdicts::default(),
            boot_events: Vec::new(),
            http: None,
            rt,
            out,
            cache,
            zone: zone.to_owned(),
            upkeep: None,
        }
    }

    /// The zone of the current visit.
    pub fn zone(&self) -> &str {
        &self.zone
    }

    /// Replaces the HTTP client (a new server or a new bearer).
    pub fn set_http(&mut self, http: Http) {
        self.http = Some(http);
    }

    /// Replaces the art disk cache (a different server has a different cache).
    pub fn set_cache(&mut self, cache: Option<Arc<ArtCache>>) {
        self.cache = cache;
    }

    /// The HTTP client, once a server is configured.
    pub fn http(&self) -> Option<&Http> {
        self.http.as_ref()
    }

    /// Starts a visit to `zone`: the old one is ended, the world starts empty (RENDER-52) and the
    /// session and the loading phase begin together, as the 15 s deadline of the TypeScript covers
    /// the connect and the join too.
    pub fn begin_visit(
        &mut self,
        zone: &str,
        arrive: bool,
        password: Option<String>,
    ) -> Vec<SceneIntent> {
        if let Some(v) = self.visit.take() {
            v.end();
        }
        let Some(http) = self.http.clone() else {
            return Vec::new();
        };
        self.era += 1;
        self.zone = zone.to_owned();
        self.verdicts = Verdicts::default();
        self.boot_events.push(pa_ui_boot::Event::Loading(
            pa_ui_boot::LoadingEvent::Expect(5),
        ));
        let intents = self.world.restart_visit(zone);
        let net = art_net(&http, &self.rt, self.cache.clone(), &self.out);
        self.world.attach_net(net.clone());
        self.visit = Some(start_visit(
            &self.rt,
            &http,
            self.era,
            zone,
            arrive,
            password,
            &net,
            &self.world.art,
            &self.world.waits,
            &self.out,
        ));
        intents
    }

    /// Ends the visit without starting another (sign-out, quit).
    pub fn end_visit(&mut self) {
        if let Some(v) = self.visit.take() {
            v.end();
        }
        self.era += 1;
    }

    /// Applies one posted event; returns what the scene asks for.
    pub fn handle(&mut self, ev: AppEvent, now: Instant) -> Vec<SceneIntent> {
        match ev {
            AppEvent::Session { era, ev } if era == self.era => self.on_session(ev, now),
            AppEvent::Loading { era, step } if era == self.era => {
                use pa_ui_boot::LoadingEvent as L;
                self.boot_events
                    .push(pa_ui_boot::Event::Loading(match &step {
                        s if s.is_status() => L::Say(s.text()),
                        s => L::Advance(Some(s.text())),
                    }));
                if matches!(step, LoadStep::FetchingMapArt) {
                    // The sixth step is announced once the map is known (LoadStep docs).
                    self.boot_events
                        .push(pa_ui_boot::Event::Loading(L::Expect(1)));
                }
                self.verdicts.last_step = Some(step);
                Vec::new()
            }
            AppEvent::LoadingDone { era, outcome } if era == self.era => {
                self.verdicts.loaded = Some(outcome);
                self.boot_events.push(pa_ui_boot::Event::Loaded);
                self.world.sync_sheet_columns();
                self.world.loading_finished();
                if let Some(u) = &self.upkeep {
                    u.request();
                }
                Vec::new()
            }
            AppEvent::Art(a) => {
                self.world.on_art_event(a);
                Vec::new()
            }
            // Stale (an old visit) or not the engine's (updater, answers): the caller routes those.
            _ => Vec::new(),
        }
    }

    fn on_session(&mut self, ev: SessionEvent, now: Instant) -> Vec<SceneIntent> {
        let Some(visit) = &self.visit else {
            return Vec::new();
        };
        let mirror = visit.mirror.clone();
        match ev {
            SessionEvent::Joined => {
                self.verdicts.joined = true;
                self.boot_events.push(pa_ui_boot::Event::Joined);
                self.presence.after_join(&mut self.world.scene)
            }
            SessionEvent::Reconnected => self.presence.after_join(&mut self.world.scene),
            SessionEvent::JoinFailed(f) => {
                self.verdicts.join_failure = Some(f.clone());
                self.boot_events.push(pa_ui_boot::Event::JoinFailed {
                    failure: f.clone(),
                    zone: self.zone.clone(),
                });
                let scene = match f {
                    JoinFailure::Auth => SceneJoinFailure::Auth,
                    JoinFailure::Forbidden => SceneJoinFailure::Forbidden,
                    JoinFailure::ZoneLocked => SceneJoinFailure::ZoneLocked(String::new()),
                    JoinFailure::Timeout => SceneJoinFailure::Other("timed out".to_owned()),
                    JoinFailure::Untrusted(_) => {
                        SceneJoinFailure::Other("the certificate needs your decision".to_owned())
                    }
                    JoinFailure::Other(m) => SceneJoinFailure::Other(m),
                };
                self.world.scene.on_join_failed(scene)
            }
            SessionEvent::Closed(reason) => {
                self.verdicts.closed = Some(reason.clone());
                self.boot_events
                    .push(pa_ui_boot::Event::Closed(reason.clone()));
                match reason {
                    CloseReason::Deliberate => Vec::new(),
                    CloseReason::Kicked => self.world.scene.on_leave(pa_net::KICK_CLOSE_CODE),
                    CloseReason::ServerGone => self.world.scene.on_leave(1006),
                    CloseReason::Code(c) => self.world.scene.on_leave(c),
                }
            }
            SessionEvent::DecodeReport(r) => {
                self.verdicts.decode_reports.push(r.clone());
                self.world
                    .on_session_event(SessionEvent::DecodeReport(r), &mirror, now)
                    .0
            }
            ev @ SessionEvent::State(_) => {
                self.verdicts.patches += 1;
                self.world.on_session_event(ev, &mirror, now).0
            }
            SessionEvent::ServerBack => {
                self.boot_events.push(pa_ui_boot::Event::ServerBack);
                Vec::new()
            }
            ev @ SessionEvent::Message(_) => {
                self.verdicts.messages += 1;
                if let SessionEvent::Message(pa_wire::ServerMsg::ViewerIdentity(id)) = &ev {
                    self.boot_events.push(pa_ui_boot::Event::Viewer {
                        protocol: id.protocol_known.then_some(id.protocol),
                        version: Some(id.version.clone()),
                    });
                }
                self.world.on_session_event(ev, &mirror, now).0
            }
            ev => self.world.on_session_event(ev, &mirror, now).0,
        }
    }

    /// Takes the events the boot chrome has not heard yet.
    pub fn drain_boot_events(&mut self) -> Vec<pa_ui_boot::Event> {
        std::mem::take(&mut self.boot_events)
    }

    /// An undecodable-state report reached the scene: the chip says so (UI-21).
    pub fn note_undecodable(&mut self, what: &str) {
        self.boot_events
            .push(pa_ui_boot::Event::Undecodable(what.to_owned()));
    }

    /// Sends a message to the room.
    pub fn send(&self, msg: pa_wire::ClientMsg) {
        if let Some(v) = &self.visit {
            v.handle.send(msg);
        }
    }
}
