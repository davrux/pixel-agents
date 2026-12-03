//! Every zone, every session, the agent registry, and what crosses zones: travel, the control bus,
//! the agent feed. Zones load on demand and unload when their last session leaves (the Colyseus
//! room's `autoDispose`); an agent re-seeds from the registry when its owner's zone reopens.
//!
//! Pure logic like `room.rs` — the Bevy layer calls in and delivers [`World::out`].

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use indexmap::IndexMap;
use pa_api::ApiState;
use pa_api::bus::ControlEvent;
use pa_api::ingest::FeedEvent;
use pa_api::zone_store::DEFAULT_ZONE;
use pa_sim::director::AgentDirector;
use pa_sim::protocol::AgentEvent;
use serde_json::{Value, json};

use crate::assets::SharedAssets;
use crate::room::{AuthInfo, Ctx, Out, Request, Sid, Zone, ZoneInvites};

/// Steps one zone may catch up in a frame before the rest of the backlog is dropped (a stalled
/// process must not answer with a burst of simulation).
const MAX_STEPS_PER_FRAME: u32 = 5;

/// `KICK_CLOSE_CODE`: the client must not reconnect.
pub const KICK_REASON: &str = "kicked";

/// One connection.
#[derive(Clone, Debug)]
pub struct Session {
    pub auth: AuthInfo,
    /// The zone it is in (None between leaving one and entering the next).
    pub zone: Option<String>,
}

pub struct World {
    pub api: Arc<ApiState>,
    pub assets: SharedAssets,
    pub repo: PathBuf,
    pub zones: IndexMap<String, Zone>,
    pub sessions: HashMap<Sid, Session>,
    pub director: AgentDirector,
    pub invites: ZoneInvites,
    pub out: Vec<(Sid, Out)>,
    pub version: String,
    pub voice_ns: String,
    /// The zone a connection lands in when it names none (`PIXEL_RS_ZONE`, else `uponu`).
    pub default_zone: String,
    /// Simulation steps the last `tick` ran, summed over zones (for the loop's aliasing counter).
    pub last_steps: u32,
}

pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

impl World {
    pub fn new(api: Arc<ApiState>, assets: SharedAssets, repo: PathBuf, version: String) -> World {
        let voice_ns = api.app.voice_ns();
        World {
            api,
            assets,
            repo,
            zones: IndexMap::new(),
            sessions: HashMap::new(),
            director: AgentDirector::new(),
            invites: ZoneInvites::default(),
            out: Vec::new(),
            version,
            voice_ns,
            default_zone: std::env::var("PIXEL_RS_ZONE")
                .ok()
                .filter(|z| !z.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_ZONE.to_owned()),
            last_steps: 0,
        }
    }

    /// Run `f` on one zone with a context over the rest of the world, then carry out what it
    /// asked for (travel, reroutes) — which may run more zones in turn.
    pub fn with_zone<R>(&mut self, id: &str, f: impl FnOnce(&mut Zone, &mut Ctx) -> R) -> Option<R> {
        let assets = self.assets.get();
        let merged = self.api.bundle.merged();
        let mut requests = Vec::new();
        let r = {
            let zone = self.zones.get_mut(id)?;
            let mut ctx = Ctx {
                api: &self.api,
                assets: &assets,
                merged,
                out: &mut self.out,
                requests: &mut requests,
                director: &mut self.director,
                invites: &mut self.invites,
                version: &self.version,
                voice_ns: &self.voice_ns,
                now_ms: now_ms(),
            };
            f(zone, &mut ctx)
        };
        self.run_requests(requests);
        Some(r)
    }

    fn run_requests(&mut self, requests: Vec<Request>) {
        let mut queue: VecDeque<Request> = requests.into();
        while let Some(r) = queue.pop_front() {
            match r {
                Request::Travel {
                    sid,
                    zone,
                    arrive,
                    password,
                } => self.travel(sid, &zone, arrive, password.as_deref()),
                Request::Reroute { owner } => {
                    let ids: Vec<String> = self.zones.keys().cloned().collect();
                    for id in ids {
                        let director = self.director.clone();
                        if let Some(z) = self.zones.get_mut(&id) {
                            z.on_reroute(&owner, &director);
                        }
                    }
                }
            }
        }
    }

    /// The session's identity, re-read from the account (a display name may have changed).
    pub fn auth_for(&self, user_id: &str) -> Option<AuthInfo> {
        let u = self.api.users.get(user_id).filter(|u| !u.disabled)?;
        Some(AuthInfo {
            username: u.display_name().to_owned(),
            is_admin: u.is_admin,
            role: u.role.as_str().to_owned(),
            user_id: u.user_id,
        })
    }

    /// `gateEntry`: a private zone admits only its owner, zone admins, ACL members and global
    /// admins (`forbidden`); a password-locked one wants the password unless you are an admin of
    /// it (`zone-locked`), with wrong guesses throttled per account.
    pub fn gate(&self, auth: &AuthInfo, zone: &str, password: Option<&str>) -> Result<(), &'static str> {
        let zones = &self.api.zones;
        let zone_admin = zones.is_zone_admin(zone, &auth.user_id);
        if !auth.is_admin && !zones.can_enter_private_zone(zone, &auth.user_id) {
            return Err("forbidden");
        }
        if zones.has_password(zone) && !auth.is_admin && !zone_admin {
            let key = format!("zone:{zone}:{}", auth.user_id);
            if self.api.auth.throttled(&key) {
                return Err("zone-locked");
            }
            match password {
                Some(p) if !p.is_empty() && zones.check_password(zone, p) => self.api.auth.clear_fails(&key),
                _ => {
                    self.api.auth.note_fail(&key);
                    return Err("zone-locked");
                }
            }
        }
        Ok(())
    }

    /// An id from outside resolved to a zone that exists — unknown ones land in the default.
    fn resolve_zone(&self, want: Option<&str>) -> String {
        want.filter(|z| self.api.zones.has(z))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if self.api.zones.has(&self.default_zone) {
                    self.default_zone.clone()
                } else {
                    DEFAULT_ZONE.to_owned()
                }
            })
    }

    /// A connection finished its handshake: who it is came from the connect token.
    pub fn connect(&mut self, sid: Sid, user_id: &str, want: Option<&str>, arrive: bool) -> bool {
        let Some(auth) = self.auth_for(user_id) else {
            self.out.push((sid, Out::Disconnect("unauthorized".into())));
            return false;
        };
        self.sessions.insert(
            sid,
            Session {
                auth: auth.clone(),
                zone: None,
            },
        );
        let zone = self.resolve_zone(want);
        let zone = match self.gate(&auth, &zone, None) {
            Ok(()) => zone,
            Err(reason) => {
                self.out.push((
                    sid,
                    Out::Event(json!({ "type": "zoneJoinRefused", "zone": zone, "reason": reason })),
                ));
                let fallback = self.resolve_zone(None);
                if fallback == zone || self.gate(&auth, &fallback, None).is_err() {
                    self.out.push((sid, Out::Disconnect(reason.into())));
                    return false;
                }
                fallback
            }
        };
        self.enter(sid, &zone, arrive);
        true
    }

    /// Load a zone (its row, its map, its engine) unless it is live.
    fn ensure_zone(&mut self, id: &str) -> bool {
        if self.zones.contains_key(id) {
            return true;
        }
        let Some(config) = self.api.zones.get(id) else {
            return false;
        };
        let assets = self.assets.get();
        let layout = crate::stores::load_zone_map(&self.api.maps, id, &assets, &self.repo);
        let merged = self.api.bundle.merged();
        let started = std::time::Instant::now();
        let zone = Zone::new(&self.api, &assets, &merged, &self.director, config, layout);
        bevy::log::info!(
            "[zone {id}] opened: {}×{}, {} placements, {} Hz, {:.1} ms",
            zone.os.layout.cols,
            zone.os.layout.rows,
            zone.os.layout.furniture.len(),
            zone.tick_hz,
            started.elapsed().as_secs_f64() * 1000.0
        );
        self.zones.insert(id.to_owned(), zone);
        true
    }

    fn enter(&mut self, sid: Sid, zone: &str, arrive: bool) {
        if !self.ensure_zone(zone) {
            return;
        }
        let Some(session) = self.sessions.get_mut(&sid) else {
            return;
        };
        session.zone = Some(zone.to_owned());
        let auth = session.auth.clone();
        self.with_zone(zone, |z, ctx| z.join(ctx, sid, auth, arrive));
    }

    /// Out of the current zone (the Colyseus `onLeave`), unloading it when it is now empty.
    fn leave_zone(&mut self, sid: Sid) {
        let Some(zone) = self.sessions.get_mut(&sid).and_then(|s| s.zone.take()) else {
            return;
        };
        self.with_zone(&zone, |z, ctx| z.leave(ctx, sid));
        if self.zones.get(&zone).is_some_and(|z| z.clients.is_empty()) {
            if let Some(z) = self.zones.shift_remove(&zone)
                && z.tick_errors > 0
            {
                bevy::log::warn!("[zone {zone}] disposing after {} failed tick(s)", z.tick_errors);
            }
            bevy::log::info!("[zone {zone}] closed (empty)");
        }
    }

    pub fn disconnect(&mut self, sid: Sid) {
        self.leave_zone(sid);
        self.sessions.remove(&sid);
    }

    /// Move a session into another zone: gate first (a refusal leaves it where it is), then the
    /// leave and the join — one connection moves where a Colyseus client reconnected.
    pub fn travel(&mut self, sid: Sid, zone: &str, arrive: bool, password: Option<&str>) {
        let Some(session) = self.sessions.get(&sid) else { return };
        if !self.api.zones.has(zone) || session.zone.as_deref() == Some(zone) {
            return;
        }
        let auth = self
            .auth_for(&session.auth.user_id)
            .unwrap_or_else(|| session.auth.clone());
        if let Err(reason) = self.gate(&auth, zone, password) {
            self.out.push((
                sid,
                Out::Event(json!({ "type": "zoneJoinRefused", "zone": zone, "reason": reason })),
            ));
            return;
        }
        self.out.push((
            sid,
            Out::Event(json!({ "type": "zoneTransition", "zone": zone, "moved": true })),
        ));
        self.leave_zone(sid);
        if let Some(s) = self.sessions.get_mut(&sid) {
            s.auth = auth;
        }
        self.enter(sid, zone, arrive);
    }

    /// One client command (`{"type": …, …payload}`). `joinZone` is the zone switcher — what a
    /// Colyseus client did by joining another room — and is handled here; the rest go to the
    /// session's zone.
    pub fn command(&mut self, sid: Sid, raw: &str) {
        if raw.len() > 1 << 20 {
            return;
        }
        let Ok(msg) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        let Some(ty) = msg.get("type").and_then(Value::as_str).map(str::to_owned) else {
            return;
        };
        if ty == "joinZone" {
            let Some(zone) = msg.get("zone").and_then(Value::as_str).map(str::to_owned) else {
                return;
            };
            let arrive = msg.get("arrive").and_then(Value::as_bool).unwrap_or(true);
            let password: Option<String> = msg
                .get("password")
                .and_then(Value::as_str)
                .map(|p| p.chars().take(256).collect());
            self.travel(sid, &zone, arrive, password.as_deref());
            return;
        }
        let Some(zone) = self.sessions.get(&sid).and_then(|s| s.zone.clone()) else {
            return;
        };
        self.with_zone(&zone, |z, ctx| z.handle(ctx, sid, &ty, &msg));
    }

    /// The fastest simulation rate among the loaded zones (0 with none loaded).
    pub fn max_tick_hz(&self) -> f64 {
        self.zones.values().map(|z| z.tick_hz).fold(0.0, f64::max)
    }

    /// Advance every zone by real time, each at its own rate.
    pub fn tick(&mut self, real_dt: f64) {
        self.last_steps = 0;
        let ids: Vec<String> = self.zones.keys().cloned().collect();
        for id in ids {
            let steps = {
                let Some(z) = self.zones.get_mut(&id) else { continue };
                let step = 1.0 / z.tick_hz;
                z.accumulator += real_dt;
                let mut n = 0;
                while z.accumulator >= step && n < MAX_STEPS_PER_FRAME {
                    z.accumulator -= step;
                    n += 1;
                }
                if n == MAX_STEPS_PER_FRAME {
                    z.accumulator = z.accumulator.min(step);
                }
                (n, step)
            };
            self.last_steps += steps.0;
            for _ in 0..steps.0 {
                self.with_zone(&id, |z, ctx| z.tick(ctx, steps.1));
            }
            self.with_zone(&id, |z, ctx| {
                if std::mem::take(&mut z.presence_dirty) {
                    z.broadcast_online_users(ctx);
                }
            });
        }
    }

    /// One agent event from the feed: into the registry, then to the zone hosting its owner.
    pub fn feed(&mut self, fe: FeedEvent) {
        let Some(ev) = serde_json::to_value(&fe.event)
            .ok()
            .and_then(|v| serde_json::from_value::<AgentEvent>(v).ok())
        else {
            return;
        };
        // The feed's own connection decided the owner; a `created` carries it as the label.
        let ev = match ev {
            AgentEvent::Created { id, is_external, .. } => AgentEvent::Created {
                id,
                label: Some(fe.owner.clone()),
                is_external,
            },
            other => other,
        };
        self.director.apply(&ev);
        let director = self.director.clone();
        for z in self.zones.values_mut() {
            z.on_agent_event(&ev, &director);
        }
    }

    fn sessions_of(&self, user_id: &str) -> Vec<Sid> {
        let mut v: Vec<Sid> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.auth.user_id == user_id)
            .map(|(sid, _)| *sid)
            .collect();
        v.sort_unstable();
        v
    }

    /// A control-bus event. Payloads name what changed; the stores say how it is now.
    pub fn control(&mut self, e: ControlEvent) {
        match &e {
            ControlEvent::Kick { user_id } => {
                for sid in self.sessions_of(user_id) {
                    self.out.push((
                        sid,
                        Out::Event(json!({ "type": "kicked", "code": pa_world::commands::KICK_CLOSE_CODE, "reason": KICK_REASON })),
                    ));
                    self.out.push((sid, Out::Disconnect(KICK_REASON.into())));
                }
            }
            ControlEvent::ZoneInvite {
                target_user_id,
                from_user_id,
                from_name,
                zone_id,
                zone_label,
            } => {
                for sid in self.sessions_of(target_user_id) {
                    self.out.push((
                        sid,
                        Out::Event(
                            json!({ "type": "zoneInvitePrompt", "fromUserId": from_user_id, "fromName": from_name,
                                           "zoneId": zone_id, "zoneLabel": zone_label }),
                        ),
                    ));
                }
            }
            ControlEvent::ZoneInviteResult {
                to_user_id,
                accepted,
                by_name,
                zone_label,
            } => {
                for sid in self.sessions_of(to_user_id) {
                    self.out.push((
                        sid,
                        Out::Event(json!({ "type": "zoneInviteResult", "accepted": accepted, "byName": by_name, "zoneLabel": zone_label })),
                    ));
                }
            }
            ControlEvent::ZoneDeleted { zone_id } => {
                let Some(z) = self.zones.get(zone_id) else { return };
                let mut sids: Vec<Sid> = z.clients.keys().copied().collect();
                sids.sort_unstable();
                let target = self.resolve_zone(None);
                for sid in sids {
                    // The zone row is gone, so the gate has nothing to refuse; go straight there.
                    self.out.push((
                        sid,
                        Out::Event(json!({ "type": "zoneTransition", "zone": target, "moved": true })),
                    ));
                    self.leave_zone(sid);
                    self.enter(sid, &target, true);
                }
            }
            ControlEvent::AssetChanged { asset_type } => {
                let ids: Vec<String> = self.zones.keys().cloned().collect();
                for id in ids {
                    self.with_zone(&id, |z, ctx| z.reapply_asset(ctx, asset_type));
                }
            }
            ControlEvent::ZoneLayoutChanged { zone_id } => {
                if !self.zones.contains_key(zone_id) {
                    return;
                }
                let assets = self.assets.get();
                let layout = crate::stores::load_zone_map(&self.api.maps, zone_id, &assets, &self.repo);
                let config = self.api.zones.get(zone_id);
                self.with_zone(zone_id, |z, ctx| {
                    if let Some(c) = config {
                        z.config = c;
                    }
                    z.apply_zone_map(ctx, layout);
                });
            }
            ControlEvent::TvScreenChanged { zone_id, screen } => {
                let api = self.api.clone();
                if let Some(z) = self.zones.get_mut(zone_id) {
                    z.on_tv_screen_changed(&api, screen);
                }
            }
            ControlEvent::UserDeleted { user_id } => self.invites.forget(user_id),
            ControlEvent::AvatarChanged { .. } | ControlEvent::Presence | ControlEvent::QuotesChanged => {
                let ids: Vec<String> = self.zones.keys().cloned().collect();
                for id in ids {
                    self.with_zone(&id, |z, ctx| z.on_control(ctx, &e));
                }
            }
        }
    }

    /// The bus lagged and events were lost: re-read what can be re-read.
    pub fn resync(&mut self) {
        self.control(ControlEvent::Presence);
        self.control(ControlEvent::QuotesChanged);
        let ids: Vec<String> = self.zones.keys().cloned().collect();
        for id in ids {
            let api = self.api.clone();
            if let Some(z) = self.zones.get_mut(&id) {
                z.sync_tv_screens(&api);
            }
        }
    }
}
