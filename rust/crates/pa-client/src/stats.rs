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
//! the next one. A reader takes the difference of two files over the span of their `at`, so the
//! second of staleness at either end does not skew the rate. There is no thread and no overlay:
//! the cost is two atomic adds a frame.
//!
//! `mumble` and `matrix` are what the client itself holds, read from the two services' own models
//! and not from anything the bench started: Mumble is `connected` while its service reports a
//! synced session, Matrix is `syncing` while the session is signed in and its sync has completed.
//! The bench refuses to call a measurement "daily" unless both say so.
//!
//! `PIXEL_RS_MATRIX_LOGIN=<homeserver> <user> <password>` signs Matrix in once, when the login form
//! is what the session shows (the one thing a bench cannot do with a config file: the access token
//! lives in the OS keyring, which a bench has none of). Mumble needs no hook, it connects from
//! `mumble.json` and `comms-prefs.json`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::{Render, RenderApp, RenderSystems};
use pa_ui_comms::voice::service::Mumble;
use pa_ui_matrix::matrix::MatrixUi;
use pa_ui_matrix::state::Phase;
use pa_world_render::pace::PaceInfo;

static FRAMES: AtomicU64 = AtomicU64::new(0);

pub struct StatsPlugin;

impl Plugin for StatsPlugin {
    fn build(&self, app: &mut App) {
        let Some(path) = std::env::var_os("PIXEL_RS_STATS").map(PathBuf::from) else {
            return;
        };
        app.insert_resource(Stats {
            path,
            started: Instant::now(),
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

fn count_frame() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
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
