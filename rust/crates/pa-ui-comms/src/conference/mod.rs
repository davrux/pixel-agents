//! Meeting areas and video calls (LiveKit).
//!
//! Ports `client/src/conference/*` and `ui/meetingArea.ts` plus the conference half of
//! `OfficeScene` (conference.md, CONFERENCE-01..135): [`machine`] follows the server's rosters and
//! decides when to ask for a token, connect and tear down; [`media`] is the call as the UI sees it;
//! [`ui`] draws the meeting-area popup and the full call window. The media engine is the desktop's
//! LiveKit port (`native`, feature `calls`) or livekit-client in the browser (`web`).
//!
//! Messages: reads `meetingRoomMembers`, `meetingRoomToken`; sends `actionApproach`,
//! `meetingRoomLeave`, `meetingRoomToken` (exactly as `toggleConference` and
//! `joinMeetingAreaVideo` did). The world renderer hands over monitor clicks as
//! [`pa_world_render::input::ConferenceClick`].

pub mod machine;
pub mod media;
#[cfg(not(target_arch = "wasm32"))]
pub mod native;
pub mod ui;
pub mod view;
pub mod probe;
#[cfg(target_arch = "wasm32")]
pub mod web;

use std::collections::{HashMap, VecDeque};

use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;
use pa_client_core::net::{Outbox, ServerMsg, Viewer, ZoneData};
use pa_world_render::input::ConferenceClick;

use crate::VoiceSuspend;
use crate::audio_settings::{MicLevel, SharedAudio};
use machine::{Anchor, CallKind, Calls, Effect};
use media::*;

/// Chat lines kept (CONFERENCE-61).
pub const CHAT_CAP: usize = 200;
/// How long a toast stays (CONFERENCE-105), seconds.
pub const TOAST_SECS: f64 = 4.0;
/// Key of the remembered per-member volumes.
pub const PEER_VOLUME_KEY: &str = "pa-conf-peervol";

/// One chat line.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatLine {
    pub from: String,
    pub text: String,
    pub at: f64,
}

/// A reaction being shown: the hero emoji with its sender's name, and the badge on the tile.
#[derive(Debug, Clone)]
pub struct ShownReaction {
    pub emoji: &'static str,
    pub from: String,
    pub identity: String,
    pub started: f64,
    /// Seeded per particle (x, size, drift, duration, delay), drawn by the UI.
    pub particles: Vec<[f32; 5]>,
}

/// Everything the call UI draws.
#[derive(Resource, Default)]
pub struct Conference {
    pub calls: Calls,
    pub state: CallState,
    pub participants: Vec<Participant>,
    pub tiles: Vec<TileInfo>,
    pub devices: Devices,
    pub chat: VecDeque<ChatLine>,
    pub screens: usize,
    pub toast: Option<(String, f64)>,
    pub reactions: Vec<ShownReaction>,
    /// The confirm dialog of a monitor join (CONFERENCE-01).
    pub confirm: Option<Anchor>,
    /// The title the windows show.
    pub title: String,
    pub ui: ui::UiState,
    /// The last count of the head's `· N people` (never cleared, CONFERENCE-108).
    pub people: usize,
}

/// The running call's engine. Not `Send` in the browser (it holds JS objects), hence a non-send
/// resource on both platforms.
#[derive(Default)]
pub struct ActiveCall(pub Option<Box<dyn CallBackend>>);

pub struct ConferencePlugin;

impl Plugin for ConferencePlugin {
    fn build(&self, app: &mut App) {
        // Registered by the world renderer too; registering twice is a no-op.
        app.add_message::<ConferenceClick>()
            .init_resource::<Conference>()
            .init_resource::<ui::Textures>()
            .init_resource::<probe::ProbeCall>()
            .init_non_send::<ActiveCall>()
            .add_systems(Update, (on_server, poll_call, follow_settings).chain())
            .add_systems(Update, probe::apply.run_if(|r: Res<probe::ProbeCall>| r.0.is_some()))
            .add_systems(EguiPrimaryContextPass, ui::draw);
    }
}

fn now_secs(time: &Time<Real>) -> f64 {
    time.elapsed_secs_f64()
}

/// The `meetingRoomName` of the meeting-area action at a tile (CONFERENCE-13): authored content
/// that arrives with the map, so no round trip.
fn area_name(zone: &ZoneData, col: i32, row: i32) -> Option<String> {
    let layout = zone.layout.as_ref()?;
    if col < 0 || row < 0 || col >= layout.cols || row >= layout.rows {
        return None;
    }
    match layout
        .tile_actions()
        .get((row * layout.cols + col) as usize)?
        .as_ref()?
    {
        pa_world::layout::Action::MeetingRoom { meeting_room_name, .. } => meeting_room_name.clone(),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn on_server(
    mut rx: MessageReader<ServerMsg>,
    mut clicks: MessageReader<ConferenceClick>,
    mut conf: ResMut<Conference>,
    mut call: NonSendMut<ActiveCall>,
    mut out: ResMut<Outbox>,
    mut suspend: MessageWriter<VoiceSuspend>,
    viewer: Res<Viewer>,
    zone: Res<ZoneData>,
    audio: Res<SharedAudio>,
    #[cfg(not(target_arch = "wasm32"))] engine: Option<Res<pa_client_core::audio::AudioEngineRes>>,
) {
    let me = viewer.player_id.map(i64::from);
    let mut effects = Vec::new();
    for m in rx.read() {
        match m.ty.as_str() {
            "meetingRoomMembers" => effects.extend(conf.calls.members(&m.body, me)),
            "meetingRoomToken" => effects.extend(conf.calls.token(&m.body)),
            // A new room (zone travel, reconnect): the server forgot every call of the old one.
            "viewerIdentity" if conf.calls.active().is_some() || conf.calls.pending.is_some() => {
                effects.extend(conf.calls.reset())
            }
            _ => {}
        }
    }
    for c in clicks.read() {
        effects.extend(conf.calls.click_monitor(Anchor {
            col: c.col,
            row: c.row,
            name: c.name.clone(),
        }));
    }
    for e in effects {
        match e {
            Effect::Send(ty, body) => out.send(ty, body),
            Effect::Confirm(a) => conf.confirm = Some(a),
            Effect::Connect {
                kind,
                url,
                token,
                video,
            } => {
                conf.title = title(&conf.calls, kind, &zone);
                conf.state = CallState::idle();
                suspend.write(VoiceSuspend {
                    reason: kind.suspend_reason(),
                    on: true,
                });
                let saved = saved_volumes(&audio);
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let handle = engine.as_ref().map(|e| &e.handle);
                    call.0 = Some(native::connect(&url, &token, video, handle, &audio.settings, saved));
                }
                #[cfg(target_arch = "wasm32")]
                {
                    call.0 = Some(web::connect(&url, &token, video, &audio.settings, saved));
                }
            }
            Effect::NotConfigured(kind) => {
                conf.title = title(&conf.calls, kind, &zone);
                conf.state = CallState {
                    error: Some("Video not configured on the server.".into()),
                    ..CallState::idle()
                };
            }
            Effect::TearDown(kind) => {
                if let Some(mut c) = call.0.take() {
                    c.leave();
                }
                conf.clear_call();
                suspend.write(VoiceSuspend {
                    reason: kind.suspend_reason(),
                    on: false,
                });
            }
        }
    }
    if let Some(kind) = conf.calls.active()
        && conf.title.is_empty()
    {
        conf.title = title(&conf.calls, kind, &zone);
    }
}

/// The window titles (CONFERENCE-13).
fn title(calls: &Calls, kind: CallKind, zone: &ZoneData) -> String {
    match kind {
        CallKind::Monitor => calls
            .conference
            .as_ref()
            .map(|c| machine::conference_label(c.name.as_deref(), c.col, c.row))
            .unwrap_or_default(),
        CallKind::Area => calls.area.and_then(|(c, r)| area_name(zone, c, r)).unwrap_or_default(),
    }
}

fn saved_volumes(audio: &SharedAudio) -> Vec<(String, f32)> {
    audio
        .prefs
        .get(PEER_VOLUME_KEY)
        .and_then(|j| serde_json::from_str::<HashMap<String, f32>>(&j).ok())
        .map(|m| {
            m.into_iter()
                .filter(|(_, v)| v.is_finite())
                .map(|(k, v)| (k, v.clamp(0.0, 1.0)))
                .collect()
        })
        .unwrap_or_default()
}

/// Remember a member's volume by display name, else identity (CONFERENCE-71).
pub fn remember_volume(audio: &SharedAudio, name: &str, identity: &str, v: f32) {
    let key = if name.trim().is_empty() { identity } else { name };
    let mut m: HashMap<String, f32> = audio
        .prefs
        .get(PEER_VOLUME_KEY)
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default();
    m.insert(key.to_owned(), v.clamp(0.0, 1.0));
    audio
        .prefs
        .set(PEER_VOLUME_KEY, &serde_json::to_string(&m).unwrap_or_default());
}

impl Conference {
    /// Back to "not in a call" (`leaveMeetingAreaLocal` / `leaveConferenceLocal`).
    pub fn clear_call(&mut self) {
        self.state = CallState::idle();
        self.participants.clear();
        self.tiles.clear();
        self.chat.clear();
        self.screens = 0;
        self.reactions.clear();
        self.title.clear();
        self.ui.reset_for_call();
    }

    pub fn notice(&mut self, text: impl Into<String>, now: f64) {
        self.toast = Some((text.into(), now));
    }
}

fn poll_call(
    mut conf: ResMut<Conference>,
    mut call: NonSendMut<ActiveCall>,
    mut level: ResMut<MicLevel>,
    time: Res<Time<Real>>,
    settings: Res<pa_client_core::settings::ViewerSettings>,
    #[cfg(not(target_arch = "wasm32"))] engine: Option<Res<pa_client_core::audio::AudioEngineRes>>,
) {
    let now = now_secs(&time);
    let Some(c) = call.0.as_mut() else {
        if level.from_call {
            *level = MicLevel::default();
        }
        return;
    };
    for ev in c.poll() {
        match ev {
            MediaEvent::State(s) => conf.state = s,
            MediaEvent::Participants(p) => {
                conf.people = p.len();
                conf.participants = p;
            }
            MediaEvent::Tiles(t) => {
                // CONFERENCE-103: a new screen share focuses itself once per share.
                for tile in t.iter().filter(|t| t.screen) {
                    if conf.ui.seen_shares.insert(tile.key.clone()) {
                        conf.ui.focus = Some(tile.key.clone());
                    }
                }
                if let Some(f) = conf.ui.focus.clone()
                    && !t.iter().any(|x| x.key == f)
                {
                    conf.ui.focus = t.iter().find(|x| x.screen).map(|x| x.key.clone());
                }
                conf.tiles = t;
            }
            MediaEvent::Screens(n) => {
                conf.screens = n;
                // CONFERENCE-107: the popup has no room for a share.
                if n > 0 && conf.calls.active() == Some(CallKind::Area) {
                    conf.calls.expand();
                }
            }
            MediaEvent::Chat { from, text, at } => {
                conf.chat.push_back(ChatLine { from, text, at });
                while conf.chat.len() > CHAT_CAP {
                    conf.chat.pop_front();
                }
                conf.ui.chat_unread = true;
            }
            MediaEvent::Reaction { from, identity, id } => {
                if let Some(emoji) = reaction_emoji(&id) {
                    let alive: usize = conf.reactions.iter().map(|r| r.particles.len()).sum();
                    let n = 11.min(90usize.saturating_sub(alive));
                    let seed = (now * 1000.0) as u64 ^ identity.len() as u64;
                    let particles = (0..n).map(|i| particle(seed, i as u64)).collect();
                    conf.reactions.push(ShownReaction {
                        emoji,
                        from,
                        identity,
                        started: now,
                        particles,
                    });
                    // The jingle (CONFERENCE-67): silent while sound is off, scaled by the volume.
                    if settings.sound_on {
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(e) = engine.as_deref() {
                            e.handle.sound().play_reaction(&id);
                        }
                        #[cfg(target_arch = "wasm32")]
                        web::jingle(&id, settings.volume);
                    }
                }
            }
            MediaEvent::Notice(t) => conf.notice(t, now),
            MediaEvent::Devices(d) => conf.devices = d,
            MediaEvent::MicLevel(l) => {
                *level = MicLevel {
                    level: l,
                    from_call: true,
                }
            }
            MediaEvent::Disconnected(_) => {
                // CONFERENCE-132: the window stays; the status reads `… connecting`.
                conf.state.connected = false;
                conf.tiles.clear();
            }
        }
    }
    // Reactions live 4.2 s at most (particles), the badge 2.6 s.
    conf.reactions.retain(|r| now - r.started < 4.2);
    if conf.toast.as_ref().is_some_and(|(_, t)| now - t > TOAST_SECS) {
        conf.toast = None;
    }
}

/// A particle's random-looking parameters from a seed: x 3..94 %, size 1.6..3.1 rem, drift
/// -90..90 px, duration 2.4..3.4 s, delay 0..0.5 s (`playReactionEffect`).
fn particle(seed: u64, i: u64) -> [f32; 5] {
    let mut x = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407 ^ (i * 7919));
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 10_000) as f32 / 10_000.0
    };
    [
        3.0 + next() * 91.0,
        1.6 + next() * 1.5,
        -90.0 + next() * 180.0,
        2.4 + next(),
        next() * 0.5,
    ]
}

/// A change of the shared audio settings reaches the running call (CONFERENCE-72).
fn follow_settings(audio: Res<SharedAudio>, mut call: NonSendMut<ActiveCall>) {
    if audio.is_changed()
        && !audio.is_added()
        && let Some(c) = call.0.as_mut()
    {
        c.apply_audio(&audio.settings);
    }
}
