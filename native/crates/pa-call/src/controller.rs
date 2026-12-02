//! The call state machine (conference.md 4.1, 4.2, 4.6; wire.md 4.5): who we are talking to, which
//! messages that sends, and what the views are told. No clocks, no network, no drawing: it consumes
//! server messages, scene intents and call events and returns [`Intent`]s for pa-app to execute.

use std::collections::HashMap;

use pa_conference::{CallEvent, DataPacket, TokenReply};
use pa_wire::{CallSource, ClientMsg, ServerMsg, Tile};
use serde_json::Value;

use crate::meeting::MeetingDialogs;
use crate::state::{CHAT_LOG_CAP, CallKey, CallState, ChatLine, NOT_CONFIGURED_TEXT, Phase, Toast};
use crate::{Intent, scene_input::SceneCallIntent};

/// A monitor the viewer agreed to join and walks to (`pendingConference`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingMonitor {
    /// Anchor.
    pub at: Tile,
    /// Label.
    pub label: String,
}

/// Call controller.
#[derive(Debug, Default)]
pub struct CallController {
    state: CallState,
    /// Kiosk dialogs (CONFERENCE-20..34).
    pub dialogs: MeetingDialogs,
    pending: Option<PendingMonitor>,
    /// `myMeetingAreaKey`: the address of the area roster we are in. Independent of the call:
    /// hanging up does not leave the area (CONFERENCE-05).
    area_key: Option<Tile>,
    area_names: HashMap<(i32, i32), String>,
    rng: u32,
}

fn tile_of(v: &Value) -> Option<Tile> {
    let col = v.get("col")?.as_i64()?;
    let row = v.get("row")?.as_i64()?;
    Some(Tile {
        col: i32::try_from(col).ok()?,
        row: i32::try_from(row).ok()?,
    })
}

fn id_is(v: &Value, own: i32) -> bool {
    v.as_i64() == Some(i64::from(own))
}

impl CallController {
    /// A controller with no call.
    pub fn new() -> Self {
        CallController {
            rng: 0x51a5e,
            ..CallController::default()
        }
    }

    /// The state.
    pub fn state(&self) -> &CallState {
        &self.state
    }

    /// The monitor we walk to, if any.
    pub fn pending(&self) -> Option<&PendingMonitor> {
        self.pending.as_ref()
    }

    /// The area roster address we are in (independent of whether a call runs).
    pub fn area_key(&self) -> Option<Tile> {
        self.area_key
    }

    /// The `meetingRoomName`s of the meeting-area tiles of the layout (CONFERENCE-13): the title of
    /// an area call comes from the layout, never from the server.
    pub fn set_area_names(&mut self, names: HashMap<(i32, i32), String>) {
        self.area_names = names;
    }

    /// Advances the clock, expiring toasts and reaction effects.
    pub fn set_now(&mut self, now_ms: u64) {
        self.state.now_ms = now_ms;
        if self
            .state
            .toast
            .as_ref()
            .is_some_and(|t| t.opacity(now_ms).is_none())
        {
            self.state.toast = None;
        }
        self.state.fx.prune(now_ms);
    }

    /// The next moment the controller's own state changes by itself (toast fade, effects).
    pub fn next_deadline(&self) -> Option<u64> {
        let t = self.state.toast.as_ref().map(|t| {
            let age = self.state.now_ms.saturating_sub(t.since_ms);
            if age < crate::state::TOAST_VISIBLE_MS {
                t.since_ms + crate::state::TOAST_VISIBLE_MS
            } else {
                t.since_ms + crate::state::TOAST_REMOVED_MS
            }
        });
        [t, self.state.fx.next_deadline()]
            .into_iter()
            .flatten()
            .min()
    }

    fn rnd(&mut self) -> f32 {
        // The LCG of the reaction effect (presentation only).
        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.rng as f32 / 4_294_967_296.0
    }

    // ------------------------------------------------------------------------- teardown

    /// `leaveConferenceLocal` / `leaveMeetingAreaLocal`: disconnect, close the window, resume
    /// Mumble. Does not send `meetingRoomLeave` (the caller decides).
    fn teardown(&mut self, out: &mut Vec<Intent>) {
        if self.state.active.is_none() {
            return;
        }
        if matches!(
            self.state.phase,
            Phase::Connecting | Phase::Connected | Phase::Dropped
        ) {
            out.push(Intent::Disconnect);
        }
        if self.state.mumble_suspended {
            out.push(Intent::SuspendMumble(false));
        }
        let epoch = self.state.window_epoch.wrapping_add(1);
        let (elsewhere, now) = (std::mem::take(&mut self.state.elsewhere), self.state.now_ms);
        self.state = CallState {
            // The elsewhere line is NOT cleared when the call ends (CONFERENCE-135).
            elsewhere,
            window_epoch: epoch,
            now_ms: now,
            ..CallState::default()
        };
    }

    fn begin(&mut self, source: CallSource, at: Tile, title: String) {
        let epoch = self.state.window_epoch.wrapping_add(1);
        let (elsewhere, now) = (std::mem::take(&mut self.state.elsewhere), self.state.now_ms);
        self.state = CallState {
            active: Some(CallKey { source, at }),
            phase: Phase::AwaitingToken,
            title,
            video: true,
            elsewhere,
            window_epoch: epoch,
            now_ms: now,
            engine: pa_conference::decide::CallState::default(),
            ..CallState::default()
        };
    }

    fn leave_monitor_if_any(&mut self, out: &mut Vec<Intent>) {
        if let Some(k) = self.state.active
            && k.source == CallSource::Furniture
        {
            out.push(Intent::Send(ClientMsg::MeetingRoomLeave(k.at)));
            self.teardown(out);
        }
    }

    // ------------------------------------------------------------------------ server messages

    /// `meetingRoomMembers`, `meetingRoomToken`, kiosk replies.
    pub fn on_server_msg(&mut self, msg: &ServerMsg, own_id: i32) -> Vec<Intent> {
        let mut out = Vec::new();
        match msg {
            ServerMsg::MeetingRoomMembers(v) => self.on_members(v, own_id, &mut out),
            ServerMsg::MeetingRoomToken(v) => self.on_token(v, &mut out),
            ServerMsg::ActionReady { kind, at, .. } if kind == "meetingManager" => {
                // CONFERENCE-31: arrival at a kiosk, then the list request.
                self.dialogs.kiosk = Some(*at);
                out.push(Intent::Send(ClientMsg::MeetingRoomList));
            }
            ServerMsg::MeetingRoomList(v) => self.dialogs.on_list(v),
            ServerMsg::MeetingRoomCreated(v) => self.dialogs.on_created(v),
            ServerMsg::MeetingRoomDeleted(v) => self.dialogs.on_deleted(v),
            _ => {}
        }
        out
    }

    fn on_members(&mut self, v: &Value, own_id: i32, out: &mut Vec<Intent>) {
        let Some(at) = tile_of(v) else { return };
        let members: &[Value] = v
            .get("members")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice);
        let i_am_in = members
            .iter()
            .any(|m| m.get("id").is_some_and(|i| id_is(i, own_id)));
        if v.get("source").and_then(Value::as_str) == Some("tile") {
            self.on_area_members(at, members, i_am_in, own_id, out);
        } else {
            self.on_monitor_members(at, i_am_in, out);
        }
    }

    /// Furniture rosters (4.1). The roster map nothing reads is not kept (CONFERENCE-17).
    fn on_monitor_members(&mut self, at: Tile, i_am_in: bool, out: &mut Vec<Intent>) {
        let key = format!("{},{}", at.col, at.row);
        let active_monitor = matches!(
            self.state.active,
            Some(k) if k.source == CallSource::Furniture
        );
        let pending_key = self
            .pending
            .as_ref()
            .map(|p| format!("{},{}", p.at.col, p.at.row));
        // CONFERENCE-03: media connects only after the roster shows us AND a pending monitor with
        // the same key exists. No pending (cleared by another click) -> nothing (CONFERENCE-15).
        if !active_monitor
            && pa_conference::decide::monitor_may_request_token(
                i_am_in,
                pending_key.as_deref(),
                &key,
            )
            && let Some(p) = self.pending.take()
        {
            // A monitor starts while we were in an area call locally: `confirm_join` already left it.
            self.begin(CallSource::Furniture, p.at, p.label);
            out.push(Intent::Send(ClientMsg::MeetingRoomToken {
                source: CallSource::Furniture,
                at: p.at,
            }));
            return;
        }
        // CONFERENCE-06: the server removed us from our own call.
        if let Some(k) = self.state.active
            && k.source == CallSource::Furniture
            && k.at == at
            && !i_am_in
        {
            self.teardown(out);
        }
    }

    /// Area rosters (4.2, WIRE-42).
    fn on_area_members(
        &mut self,
        at: Tile,
        members: &[Value],
        i_am_in: bool,
        own_id: i32,
        out: &mut Vec<Intent>,
    ) {
        if i_am_in {
            // The "elsewhere" line, recomputed on every roster that contains us (CONFERENCE-12).
            let mine = members
                .iter()
                .find(|m| m.get("id").is_some_and(|i| id_is(i, own_id)))
                .and_then(tile_of);
            self.state.elsewhere = members
                .iter()
                .filter(|m| !m.get("id").is_some_and(|i| id_is(i, own_id)))
                .filter_map(|m| {
                    let theirs = tile_of(m)?;
                    let mine = mine?;
                    (theirs != mine).then(|| {
                        m.get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned()
                    })
                })
                .collect();
            let entering = self.area_key != Some(at);
            self.area_key = Some(at);
            if entering {
                self.join_area(at, out);
            }
        } else if self.area_key == Some(at) {
            self.area_key = None;
        }
        // CONFERENCE-05/06/16: dropped from our own call's area -> local teardown (no
        // meetingRoomLeave: the server already dropped us).
        if let Some(k) = self.state.active
            && k.source == CallSource::Tile
            && k.at == at
            && !i_am_in
        {
            self.teardown(out);
        }
    }

    /// `joinMeetingAreaVideo`: leaves a MONITOR call, not a previous area call (CONFERENCE-16).
    fn join_area(&mut self, at: Tile, out: &mut Vec<Intent>) {
        if matches!(self.state.active, Some(k) if k.source == CallSource::Tile && k.at == at) {
            return;
        }
        self.leave_monitor_if_any(out);
        // The server broadcasts the old area's roster first (CONFERENCE-16), so normally nothing is
        // left here; if the order is ever the other way round the old call must not leak.
        if matches!(self.state.active, Some(k) if k.source == CallSource::Tile) {
            self.teardown(out);
        }
        let title = self
            .area_names
            .get(&(at.col, at.row))
            .cloned()
            .unwrap_or_default();
        self.begin(CallSource::Tile, at, title);
        out.push(Intent::Send(ClientMsg::MeetingRoomToken {
            source: CallSource::Tile,
            at,
        }));
    }

    /// The token reply (CONFERENCE-09, 10, 11), matched on `(col, row)` of the current call. Mumble
    /// is suspended before connect; `not-configured` never suspends.
    fn on_token(&mut self, v: &Value, out: &mut Vec<Intent>) {
        let Some(k) = self.state.active else { return };
        let Some(at) = tile_of(v) else { return };
        let tile_reply = v.get("source").and_then(Value::as_str) == Some("tile");
        // `source` decides which handler the original runs; anything but 'tile' is furniture.
        if at != k.at || tile_reply != (k.source == CallSource::Tile) {
            return;
        }
        if self.state.phase != Phase::AwaitingToken {
            // A second reply for a call already being set up must not connect twice.
            return;
        }
        match TokenReply::from_json(v) {
            Err(_) => {
                self.state.phase = Phase::Unconfigured;
            }
            Ok(reply) => {
                self.state.video = reply.video;
                self.state.phase = Phase::Connecting;
                self.state.mumble_suspended = true;
                out.push(Intent::SuspendMumble(true));
                out.push(Intent::Connect(reply));
            }
        }
    }

    // ------------------------------------------------------------------------- scene intents

    /// Scene intents that concern calls (clicking a monitor, clearing the pending join, the M key).
    pub fn on_scene_intent(&mut self, intent: &SceneCallIntent) -> Vec<Intent> {
        let mut out = Vec::new();
        match intent {
            SceneCallIntent::ClickMonitor { at, label } => {
                // CONFERENCE-02: clicking the monitor again while joined leaves.
                if matches!(
                    self.state.active,
                    Some(k) if k.source == CallSource::Furniture && k.at == *at
                ) {
                    out.push(Intent::Send(ClientMsg::MeetingRoomLeave(*at)));
                    self.pending = None;
                    self.teardown(&mut out);
                } else {
                    // CONFERENCE-01: the confirm dialog first.
                    self.dialogs.ask_join(*at, label);
                }
            }
            SceneCallIntent::ClearPending => self.pending = None,
            SceneCallIntent::Reset => {
                // Despawn, zone change: everything local goes (CONFERENCE-06).
                self.pending = None;
                self.area_key = None;
                self.state.elsewhere.clear();
                self.teardown(&mut out);
            }
            SceneCallIntent::MicKey => {
                // CONFERENCE-74: needs an active CALL object, not a connected one.
                if self.state.active.is_some()
                    && !matches!(self.state.phase, Phase::AwaitingToken | Phase::Unconfigured)
                {
                    out.push(Intent::Mic(!self.state.engine.mic_on));
                }
            }
            SceneCallIntent::Expand => out.extend(self.process(vec![Intent::Expand])),
            SceneCallIntent::Minimise => out.extend(self.process(vec![Intent::Minimise])),
        }
        out
    }

    /// The viewer confirmed the join dialog (CONFERENCE-01, 07): leave any current call, remember
    /// the pending monitor, walk to it.
    pub fn confirm_join(&mut self, at: Tile, label: &str) -> Vec<Intent> {
        let mut out = Vec::new();
        self.leave_monitor_if_any(&mut out);
        if matches!(self.state.active, Some(k) if k.source == CallSource::Tile) {
            self.teardown(&mut out); // local only: the area is left by walking out
        }
        self.pending = Some(PendingMonitor {
            at,
            label: label.to_owned(),
        });
        out.push(Intent::Send(ClientMsg::ActionApproach(at)));
        out
    }

    /// Draws the kiosk and join dialogs and executes the ones that are the controller's own.
    pub fn show_dialogs(&mut self, ctx: &egui::Context, server_origin: &str) -> Vec<Intent> {
        let raw = self.dialogs.show(ctx, server_origin);
        self.process(raw)
    }

    /// Handles the intents that change controller state (leave, expand, minimise, join confirmed)
    /// and passes every other one through unchanged. pa-app feeds the intents of the windows here.
    pub fn process(&mut self, intents: Vec<Intent>) -> Vec<Intent> {
        let mut out = Vec::new();
        for i in intents {
            match i {
                Intent::JoinConfirmed { at, label } => out.extend(self.confirm_join(at, &label)),
                Intent::LeaveCall => {
                    match self.state.active {
                        Some(k) if k.source == CallSource::Furniture => {
                            out.push(Intent::Send(ClientMsg::MeetingRoomLeave(k.at)));
                        }
                        _ => {}
                    }
                    self.pending = None;
                    // An area call: local teardown only; `area_key` stays (CONFERENCE-05).
                    self.teardown(&mut out);
                }
                Intent::Expand => {
                    if matches!(self.state.active, Some(k) if k.source == CallSource::Tile)
                        && !self.state.expanded
                    {
                        self.state.expanded = true;
                        self.state.minimised = false;
                        self.state.window_epoch = self.state.window_epoch.wrapping_add(1);
                    }
                }
                Intent::Minimise => {
                    if matches!(self.state.active, Some(k) if k.source == CallSource::Tile)
                        && self.state.expanded
                    {
                        self.state.expanded = false;
                        self.state.window_epoch = self.state.window_epoch.wrapping_add(1);
                    }
                }
                Intent::MinimisePopup(m) => self.state.minimised = m,
                other => out.push(other),
            }
        }
        out
    }

    // ---------------------------------------------------------------------------- call events

    fn toast(&mut self, text: String) {
        self.state.toast = Some(Toast {
            text,
            since_ms: self.state.now_ms,
        });
    }

    /// A LiveKit event. Ignored while no call is up (a late event of a torn-down instance).
    pub fn on_call_event(&mut self, ev: &CallEvent) -> Vec<Intent> {
        let mut out = Vec::new();
        if self.state.active.is_none() {
            return out;
        }
        match ev {
            CallEvent::Connected => {
                if self.state.phase == Phase::Connecting {
                    self.state.phase = Phase::Connected;
                }
            }
            CallEvent::State(s) => {
                self.state.engine = s.clone();
                if s.connected {
                    self.state.phase = Phase::Connected;
                } else if self.state.phase == Phase::Connected {
                    // Unrequested: leave Mumble suspended and the window up (CONFERENCE-132).
                    self.state.phase = Phase::Dropped;
                }
            }
            CallEvent::Participants(p) => self.state.participants = p.clone(),
            CallEvent::Tiles(t) => self.state.tiles = t.clone(),
            CallEvent::Screens(n) => {
                let was = self.state.screens;
                self.state.screens = *n;
                // CONFERENCE-107: a share appearing while the popup shows forces expand.
                if was == 0 && *n > 0 {
                    out.extend(self.process(vec![Intent::Expand]));
                }
            }
            CallEvent::Data {
                from,
                identity,
                packet,
                ..
            } => match packet {
                DataPacket::Chat { text, at } => {
                    self.state.chat.push_back(ChatLine {
                        from: from.clone(),
                        text: text.clone(),
                        at_ms: at.unwrap_or(self.state.now_ms as f64),
                        local: matches!(ev, CallEvent::Data { local: true, .. }),
                    });
                    while self.state.chat.len() > CHAT_LOG_CAP {
                        self.state.chat.pop_front();
                    }
                }
                DataPacket::Reaction { r } => {
                    if crate::state::reaction_emoji(r).is_some() {
                        let now = self.state.now_ms;
                        let mut fx = std::mem::take(&mut self.state.fx);
                        fx.spawn(r, from, identity, now, &mut || self.rnd());
                        self.state.fx = fx;
                        // The jingle plays even while the window is hidden (CONFERENCE-67).
                        out.push(Intent::Jingle(r.clone()));
                    }
                }
                DataPacket::Mute { .. } => {}
            },
            CallEvent::Notice(t) => self.toast(t.clone()),
            CallEvent::Devices(d) => self.state.devices = d.clone(),
            CallEvent::Filter(f) => self.state.filter = *f,
            CallEvent::FilterFellBack(t) => {
                self.state.filter = pa_conference::BgFilter::None;
                self.toast(t.clone());
            }
            CallEvent::MicLevel(l) => self.state.mic_level = *l,
            CallEvent::Disconnected(_) => {
                if matches!(self.state.phase, Phase::Connected | Phase::Connecting) {
                    self.state.phase = Phase::Dropped;
                }
                self.state.engine.connected = false;
            }
        }
        out
    }
}

/// Used by tests and by pa-app to show the same text the status line shows for an unconfigured
/// server.
pub const UNCONFIGURED: &str = NOT_CONFIGURED_TEXT;
