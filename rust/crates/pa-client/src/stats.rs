//! What the bench (`scripts/rust-bench.sh`) needs from the client, native only: nothing happens
//! unless `PIXEL_RS_STATS=<file>` is set.
//!
//! Once a second, and only from a main-schedule pass, the file is replaced (write + rename, so a
//! reader never sees half of it) with
//! `{"at": <s since start>, "passes": N, "frames": N, "tiers": {"idle": N, ...},
//!   "mumble": "connected"|"absent", "mumble_detail": {...},
//!   "matrix": "syncing"|"absent", "matrix_detail": {...}}`:
//! `passes` is main-schedule passes (what `FrameCount` counts), `frames` is passes the render world
//! ran to its end (a frame that went to the GPU), and `tiers` is the pace tier each pass chose for
//! the next one, and `late_frames` counts frames drawn more than [`LATE_FRAME_MS`] after the one
//! before (a stutter while something walks), `max_gap_ms` is the longest time between two frames so far,
//! `gaps` the last [`GAP_LOG`] of them that took at least [`GAP_LOG_MS`] (`[at, ms]`, `at` in s since start, when
//! the frame after the gap was drawn), `first_frame_s` when the first frame was drawn (s since start) and
//! `epoch_unix` the start these times count from, as UNIX time. A
//! reader takes the difference of two files over the span of their `at`, so the
//! second of staleness at either end does not skew the rate. There is no thread and no overlay:
//! the cost is a few atomic operations a frame.
//!
//! `mumble` and `matrix` are what the client itself holds, read from the two services' own models
//! and not from anything the bench started: Mumble is `connected` while its service reports a
//! synced session, Matrix is `syncing` while the session is signed in and its sync has completed.
//! The bench refuses to call a measurement "daily" unless both say so.
//!
//! `PIXEL_RS_USE=<rooms>` is a person at the docks, for the memory round of the bench (`scripts/rust-bench.sh
//! --with ui`): once Matrix is ready it opens the Matrix and Mumble docks, then one room of the list after
//! another, [`USE_STEP_S`] seconds each (`<rooms>` of them, spread over the list, the last one stays open), and
//! on the second room it opens the emoji picker for a while. Nothing else is touched, and no real pointer or
//! keyboard focus is involved.
//!
//! `PIXEL_RS_OPEN=<s>:<panel>[,<s>:<panel>…]` opens each panel at that second after start and closes it
//! [`OPEN_FOR_S`] seconds later: a feature first used late in a session, for the bench's stall check.
//!
//! `PIXEL_RS_MATRIX_LOGIN=<homeserver> <user> <password>` signs Matrix in once, when the login form
//! is what the session shows (the one thing a bench cannot do with a config file: the access token
//! lives in the OS keyring, which a bench has none of). Mumble needs no hook, it connects from
//! `mumble.json` and `comms-prefs.json`.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::{Render, RenderApp, RenderSystems};
use pa_ui_comms::voice::service::Mumble;
use pa_ui_matrix::matrix::MatrixUi;
use pa_ui_matrix::state::Phase;
use pa_world_render::pace::PaceInfo;

static FRAMES: AtomicU64 = AtomicU64::new(0);
/// A frame drawn this long after the previous one is late: more than two frames of the 60 Hz cap.
const LATE_FRAME_MS: u64 = 40;
static LATE_FRAMES: AtomicU64 = AtomicU64::new(0);
/// When the last frame was drawn, in µs from [`EPOCH`] (0: none yet).
static LAST_FRAME_US: AtomicU64 = AtomicU64::new(0);
/// When the first frame was drawn, in µs from [`EPOCH`] (0: none yet).
static FIRST_FRAME_US: AtomicU64 = AtomicU64::new(0);
static MAX_GAP_US: AtomicU64 = AtomicU64::new(0);
/// Set when the plugin is built, i.e. at start-up, before the first frame.
static EPOCH: OnceLock<Instant> = OnceLock::new();
/// [`EPOCH`] as UNIX time in seconds, so a reader can relate the times here to when it started the process.
static EPOCH_UNIX: OnceLock<f64> = OnceLock::new();
/// A gap between two frames this long is logged in `gaps`.
const GAP_LOG_MS: u64 = 50;
/// How many of those gaps are kept (the latest).
const GAP_LOG: usize = 64;
/// `(at µs, gap µs)` of the latest gaps of at least [`GAP_LOG_MS`].
static GAPS: Mutex<VecDeque<(u64, u64)>> = Mutex::new(VecDeque::new());
/// Seconds a panel of `PIXEL_RS_OPEN` stays open.
const OPEN_FOR_S: f32 = 10.0;

pub struct StatsPlugin;

impl Plugin for StatsPlugin {
    fn build(&self, app: &mut App) {
        let Some(path) = std::env::var_os("PIXEL_RS_STATS").map(PathBuf::from) else {
            return;
        };
        let started = *EPOCH.get_or_init(Instant::now);
        EPOCH_UNIX.get_or_init(|| {
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
        });
        app.insert_resource(Stats {
            path,
            started,
            last_write: None,
            passes: 0,
            tiers: BTreeMap::new(),
        })
        .add_systems(Last, record);
        if let Ok(v) = std::env::var("PIXEL_RS_MATRIX_LOGIN") {
            let mut parts = v.splitn(3, ' ');
            if let (Some(h), Some(u), Some(p)) = (parts.next(), parts.next(), parts.next()) {
                app.insert_resource(MatrixLogin {
                    homeserver: h.to_owned(),
                    user: u.to_owned(),
                    password: p.to_owned(),
                    sent: false,
                })
                .add_systems(Update, matrix_login);
            }
        }
        if let Some(rooms) = std::env::var("PIXEL_RS_USE").ok().and_then(|v| v.parse::<usize>().ok()) {
            app.insert_resource(UseTheDocks { rooms: rooms.max(1), ready_at: None, opened: None, picker: Picker::Unused })
                .add_systems(Update, use_the_docks);
        }
        if let Ok(v) = std::env::var("PIXEL_RS_OPEN") {
            let at: Vec<(f32, String)> = v
                .split(',')
                .filter_map(|e| e.split_once(':'))
                .filter_map(|(s, p)| Some((s.trim().parse().ok()?, p.trim().to_owned())))
                .collect();
            app.insert_resource(OpenLate(at)).add_systems(Update, open_late);
        }
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(Render, count_frame.in_set(RenderSystems::Cleanup));
        }
    }
}

#[derive(Resource)]
struct Stats {
    path: PathBuf,
    started: Instant,
    last_write: Option<Instant>,
    passes: u64,
    tiers: BTreeMap<&'static str, u64>,
}

#[derive(Resource)]
struct MatrixLogin {
    homeserver: String,
    user: String,
    password: String,
    sent: bool,
}

fn matrix_login(mut login: ResMut<MatrixLogin>, ui: Option<ResMut<MatrixUi>>) {
    if login.sent {
        return;
    }
    if let Some(mut ui) = ui
        && matches!(ui.chat().phase, Phase::SignedOut)
        && ui.sign_in(&login.homeserver, &login.user, &login.password)
    {
        login.sent = true;
    }
}

/// Seconds a room of `PIXEL_RS_USE` stays open before the next one.
const USE_STEP_S: f32 = 25.0;

#[derive(Resource)]
struct UseTheDocks {
    rooms: usize,
    ready_at: Option<f32>,
    opened: Option<usize>,
    picker: Picker,
}

#[derive(PartialEq)]
enum Picker {
    Unused,
    Open,
    Done,
}

fn use_the_docks(
    time: Res<Time<Real>>,
    mut state: ResMut<UseTheDocks>,
    mut panels: ResMut<pa_client_core::Panels>,
    mut ui: ResMut<MatrixUi>,
) {
    if !matches!(ui.chat().phase, Phase::Ready { .. }) || ui.chat().rooms.is_empty() {
        return;
    }
    let now = time.elapsed_secs();
    let start = *state.ready_at.get_or_insert(now + 5.0);
    if now < start {
        return;
    }
    let t = now - start;
    panels.open(pa_ui_matrix::matrix::PANEL);
    panels.open(pa_ui_comms::ids::MUMBLE);
    let step = ((t / USE_STEP_S) as usize).min(state.rooms - 1);
    if state.opened != Some(step) {
        let rows: Vec<String> = ui.chat().rooms.iter().filter(|r| !r.is_invite).map(|r| r.room_id.clone()).collect();
        if let Some(id) = rows.get(step * (rows.len() / state.rooms).max(1) % rows.len().max(1)) {
            ui.chat_mut().open_room(id);
        }
        state.opened = Some(step);
    }
    let into_step = t - step as f32 * USE_STEP_S;
    if step == 1.min(state.rooms - 1) {
        if into_step > 8.0 && state.picker == Picker::Unused {
            ui.chat_mut().popover = Some(pa_ui_matrix::state::Popover::Emoji { react_to: None, at: [300.0, 1000.0] });
            state.picker = Picker::Open;
        } else if into_step > 18.0 && state.picker == Picker::Open {
            ui.chat_mut().popover = None;
            state.picker = Picker::Done;
        }
    }
}

/// Panels of `PIXEL_RS_OPEN`: (second after start, panel id); an entry is removed once closed.
#[derive(Resource)]
struct OpenLate(Vec<(f32, String)>);

fn open_late(time: Res<Time<Real>>, mut late: ResMut<OpenLate>, mut panels: ResMut<pa_client_core::Panels>) {
    let now = time.elapsed_secs();
    late.0.retain(|(at, panel)| {
        if now >= at + OPEN_FOR_S {
            panels.close(panel);
            return false;
        }
        if now >= *at && !panels.is_open(panel) {
            panels.open(panel);
        }
        true
    });
}

fn count_frame() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
    let us = EPOCH.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1;
    let prev = LAST_FRAME_US.swap(us, Ordering::Relaxed);
    if prev == 0 {
        FIRST_FRAME_US.store(us, Ordering::Relaxed);
        return;
    }
    let gap = us.saturating_sub(prev);
    if gap > LATE_FRAME_MS * 1000 {
        LATE_FRAMES.fetch_add(1, Ordering::Relaxed);
    }
    MAX_GAP_US.fetch_max(gap, Ordering::Relaxed);
    if gap >= GAP_LOG_MS * 1000
        && let Ok(mut log) = GAPS.lock()
    {
        if log.len() == GAP_LOG {
            log.pop_front();
        }
        log.push_back((us, gap));
    }
}

fn record(
    mut s: ResMut<Stats>,
    pace: Option<Res<PaceInfo>>,
    mumble: Option<Res<Mumble>>,
    matrix: Option<Res<MatrixUi>>,
) {
    s.passes += 1;
    if let Some(p) = pace {
        *s.tiers.entry(p.label()).or_default() += 1;
    }
    let now = Instant::now();
    if s.last_write.is_some_and(|t| (now - t).as_secs_f32() < 1.0) {
        return;
    }
    s.last_write = Some(now);
    let tiers: serde_json::Map<String, serde_json::Value> =
        s.tiers.iter().map(|(k, v)| ((*k).to_owned(), (*v).into())).collect();
    let voice = mumble.as_deref().and_then(|m| m.model.state.as_ref().map(|v| (v, m.model.roster.users.len())));
    let chat = matrix.as_deref().map(MatrixUi::chat);
    // `ConnStatus` lives in pa-matrix, which this crate does not depend on: its name is what is read.
    let syncing = chat.is_some_and(|c| {
        matches!(c.phase, Phase::Ready { .. }) && matches!(&c.conn, Some((st, _)) if format!("{st:?}") == "Connected")
    });
    let body = serde_json::json!({
        "at": (now - s.started).as_secs_f64(),
        "passes": s.passes,
        "frames": FRAMES.load(Ordering::Relaxed),
        "late_frames": LATE_FRAMES.load(Ordering::Relaxed),
        "max_gap_ms": MAX_GAP_US.load(Ordering::Relaxed) as f64 / 1000.0,
        "gaps": GAPS.lock().map(|g| g.iter().map(|&(at, ms)| [at as f64 / 1e6, ms as f64 / 1000.0]).collect::<Vec<_>>()).unwrap_or_default(),
        "epoch_unix": EPOCH_UNIX.get().copied(),
        "first_frame_s": match FIRST_FRAME_US.load(Ordering::Relaxed) { 0 => None, us => Some(us as f64 / 1e6) },
        "tiers": tiers,
        "mumble": if voice.is_some_and(|(v, _)| v.connected) { "connected" } else { "absent" },
        "mumble_detail": voice.map(|(v, users)| serde_json::json!({
            "enabled": v.enabled, "connecting": v.connecting, "mic_on": v.mic_on,
            "host": v.host, "channel": v.channel_name, "users": users, "error": v.error,
        })),
        "matrix": if syncing { "syncing" } else { "absent" },
        "matrix_detail": chat.map(|c| serde_json::json!({
            "phase": format!("{:?}", c.phase),
            "conn": c.conn.as_ref().map(|(st, d)| format!("{st:?} {}", d.as_deref().unwrap_or(""))),
            "rooms": c.rooms.len(),
        })),
    });
    let tmp = s.path.with_extension("tmp");
    if std::fs::write(&tmp, body.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &s.path);
    }
}
