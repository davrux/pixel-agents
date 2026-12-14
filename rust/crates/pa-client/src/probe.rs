//! Unattended checks for development (native only); nothing happens unless one of the variables
//! is set.
//!
//! - `PIXEL_RS_SCREENSHOT=<file.png>` saves the window after 7 s (`PIXEL_RS_SHOT_AT=<s>` moves it)
//!   and quits two seconds later.
//! - `PIXEL_RS_AUTOWALK=<col>,<row>` sends one walk request once connected.
//! - `PIXEL_RS_PROBE=<script>` runs steps, `;`-separated, each `<seconds>:<action>[ <arg>]`. Times
//!   count from the moment the world is connected — except `signin` and any time written `@<s>`,
//!   which count from start:
//!   - `signin <login>:<password>` fills the sign-in screen and presses Sign in;
//!   - `shot <file.png>`, `walk <col>,<row>`, `open <panel>`, `close <panel>`, `chat <text>`,
//!     `send <type> <json>`, `zone <id>` (travel), `drive <throttle>,<steer>,<seconds>` (kart
//!     controls every frame), `cpu <seconds>` (prints the process CPU share
//!     over that window, from `/proc/self/stat`), `hover <x>,<y>|center` (holds the window's cursor
//!     position there, in logical px, without moving the real pointer — for the hover tooltip),
//!     `totpform <off|off-error>` (the two-factor form, without an account that has 2FA on),
//!     `accountstub` (Settings' account block with 2FA on and a provider offered),
//!     `boot <screen> [provider] [busy]` / `booterr <message>` (the boot screens put into a state
//!     without a service), `loading <done>/<total> <note>`, `curtain lost|kicked|none` (the world's
//!     overlays held), `reload`, `signout`, `quit`; and, for `scripts/rust-ui-compare.sh` (`probe_dump.rs`, in the
//!     frame's own egui pass): `dump <file.json>` (every text, rectangle, image and area egui drew),
//!     `click <label>` / `click @<x>,<y>` / `hoverui <label>` (a pointer on a visible label, `label#2`
//!     for the second from the top), `key <Escape|Enter|…>`, `scroll <points>`, `text <typed>`,
//!     `matrix <variant> [compact]` (the Matrix window staged without a homeserver),
//!     `closeall` (every `Panels` flag), `mark <name>` (prints `PROBE_MARK`; a failed step prints
//!     `PROBE_FAIL`).
//! - `PIXEL_RS_ACTIVE=<col>,<row>;<col>,<row>` is a window in use, for the bench's `active` scenario
//!   (`scripts/rust-bench.sh`): the own avatar is sent to the two tiles in turn, a new target every
//!   [`ACTIVE_PERIOD_S`] (so it is redirected before it arrives and never stands), and the window is
//!   paced as a FOCUSED one. bevy_winit picks `focused_mode` or `unfocused_mode` from
//!   `Window::focused`; the bench may not take the keyboard focus of the person at the machine, so
//!   the probe holds that flag true. It is a variable of its own, not a step of `PIXEL_RS_PROBE`,
//!   because `PIXEL_RS_PROBE` also stages the app for a comparison picture (no Mumble from the
//!   files, alternative emoji text) and the scenario measures the daily state.
//! - `PIXEL_RS_NO_VSYNC=1` (read in `main.rs`) presents without vsync: with it, `cpu` divided by
//!   the frame rate is the CPU one frame costs, whatever the compositor would have allowed.

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use pa_client_core::Panels;
use pa_client_core::app::{AppControl, AppPhase};

use crate::boot::{Boot, Screen};
use crate::net::{Connection, Outbox};
use crate::probe_dump::Request;

pub struct ProbePlugin;

impl Plugin for ProbePlugin {
    fn build(&self, app: &mut App) {
        if std::env::var_os("PIXEL_RS_SCREENSHOT").is_some() || std::env::var_os("PIXEL_RS_AUTOWALK").is_some() {
            app.add_systems(Update, probe);
        }
        if let Some(targets) = std::env::var("PIXEL_RS_ACTIVE").ok().and_then(|v| parse_targets(&v)) {
            app.insert_resource(ActiveUse { targets, next_at: None, turn: 0 })
                .add_systems(Update, active_use);
        }
        if let Ok(script) = std::env::var("PIXEL_RS_PROBE") {
            app.insert_resource(Script::parse(&script))
                .add_plugins(crate::probe_dump::ProbeDumpPlugin)
                .add_systems(Update, run_script);
        }
    }
}

/// Seconds between two targets of `PIXEL_RS_ACTIVE`.
const ACTIVE_PERIOD_S: f32 = 3.0;

#[derive(Resource)]
struct ActiveUse {
    targets: [(i32, i32); 2],
    next_at: Option<f32>,
    turn: usize,
}

fn parse_targets(v: &str) -> Option<[(i32, i32); 2]> {
    let tile = |t: &str| {
        let (c, r) = t.split_once(',')?;
        Some((c.trim().parse().ok()?, r.trim().parse().ok()?))
    };
    let (a, b) = v.split_once(';')?;
    Some([tile(a)?, tile(b)?])
}

/// A window in use: paced as focused, and the own avatar always walking.
fn active_use(
    time: Res<Time<Real>>,
    mut state: ResMut<ActiveUse>,
    conn: Res<Connection>,
    mut outbox: ResMut<Outbox>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
) {
    if let Ok(mut w) = windows.single_mut()
        && !w.focused
    {
        // Past change detection, like the cursor in `run_script`: nothing is sent to the compositor.
        w.bypass_change_detection().focused = true;
    }
    if *conn != Connection::Connected {
        return;
    }
    let now = time.elapsed_secs();
    if now >= *state.next_at.get_or_insert(now) {
        let (col, row) = state.targets[state.turn % 2];
        outbox.send("playerMove", serde_json::json!({ "col": col, "row": row }));
        state.turn += 1;
        state.next_at = Some(now + ACTIVE_PERIOD_S);
    }
}

fn probe(
    time: Res<Time>,
    mut walked: Local<bool>,
    mut shot: Local<bool>,
    mut outbox: ResMut<Outbox>,
    conn: Res<Connection>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    let t = time.elapsed_secs();
    if !*walked
        && t > 3.0
        && let Some((c, r)) = std::env::var("PIXEL_RS_AUTOWALK").ok().and_then(|v| {
            v.split_once(',')
                .map(|(a, b)| (a.parse::<i32>().ok(), b.parse::<i32>().ok()))
        })
        && let (Some(col), Some(row)) = (c, r)
        && *conn == Connection::Connected
    {
        outbox.send("playerMove", serde_json::json!({ "col": col, "row": row }));
        *walked = true;
        info!("probe: walk to {col},{row}");
    }
    if let Ok(path) = std::env::var("PIXEL_RS_SCREENSHOT") {
        let at = std::env::var("PIXEL_RS_SHOT_AT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(7.0);
        if !*shot && t > at {
            *shot = true;
            commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
        }
        if t > at + 2.0 {
            exit.write(AppExit::Success);
        }
    }
}

struct Step {
    at: f32,
    from_start: bool,
    action: String,
    arg: String,
    done: bool,
}

#[derive(Resource)]
struct Script {
    steps: Vec<Step>,
    connected_at: Option<f32>,
    cpu: Option<(f32, f32, f64)>,
    cpu_frames: u32,
    /// `drive`: throttle, steer, until.
    drive: Option<(f32, f32, f32)>,
    /// `hover`: the cursor position held every frame (`None` = the window's centre).
    hover: Option<Option<Vec2>>,
}

impl Script {
    fn parse(s: &str) -> Script {
        let steps = s
            .split(';')
            .filter_map(|part| {
                let (t, rest) = part.trim().split_once(':')?;
                let (action, arg) = rest.split_once(' ').unwrap_or((rest, ""));
                let t = t.trim();
                Some(Step {
                    from_start: t.starts_with('@'),
                    at: t.trim_start_matches('@').parse().ok()?,
                    action: action.trim().to_owned(),
                    arg: arg.trim().to_owned(),
                    done: false,
                })
            })
            .collect();
        Script {
            steps,
            connected_at: None,
            cpu: None,
            cpu_frames: 0,
            drive: None,
            hover: None,
        }
    }
}

/// User + system CPU seconds of this process so far (`/proc/self/stat`, Linux).
fn cpu_seconds() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let after = &stat[stat.rfind(')')? + 2..];
    let f: Vec<&str> = after.split_whitespace().collect();
    let ticks: f64 = f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?;
    Some(ticks / 100.0)
}

/// The time clock, when the build has one (`time` step).
#[derive(bevy::ecs::system::SystemParam)]
struct TimeProbe<'w> {
    #[cfg(feature = "arcade")]
    clock: Option<ResMut<'w, pa_ui_arcade::timetracking::TimeClock>>,
    #[cfg(not(feature = "arcade"))]
    _marker: std::marker::PhantomData<&'w ()>,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn run_script(
    time: Res<Time<Real>>,
    mut script: ResMut<Script>,
    conn: Res<Connection>,
    phase: Res<AppPhase>,
    mut boot: ResMut<Boot>,
    mut outbox: ResMut<Outbox>,
    mut panels: ResMut<Panels>,
    mut modals: ResMut<pa_ui_panels::Modals>,
    mut settings_ui: ResMut<pa_ui_panels::settings::SettingsUi>,
    mut requests: ResMut<crate::probe_dump::Requests>,
    mut control: MessageWriter<AppControl>,
    mut exit: MessageWriter<AppExit>,
    frames: Res<bevy::diagnostic::FrameCount>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
    (mut loading, mut curtain): (ResMut<pa_ui_panels::overlays::Loading>, ResMut<pa_ui_panels::overlays::Curtain>),
    (mut key_out, mut probe_docks, window_ids, mut probe_voice, mut probe_matrix, mut probe_time, mut probe_call): (
        MessageWriter<bevy::input::keyboard::KeyboardInput>,
        ResMut<pa_client_core::ProbeDocks>,
        Query<Entity, With<bevy::window::PrimaryWindow>>,
        Option<ResMut<pa_ui_comms::ProbeVoice>>,
        ResMut<pa_ui_matrix::matrix::MatrixUi>,
        TimeProbe,
        ResMut<pa_ui_comms::ProbeCall>,
    ),
) {
    let now = time.elapsed_secs();
    if let Some(at) = script.hover
        && let Ok(mut w) = windows.single_mut()
    {
        let at = at.unwrap_or_else(|| w.size() / 2.0);
        // Past change detection: a changed cursor position is one bevy_winit warps the real
        // pointer to, and the probe must not move the pointer of the person at the machine.
        w.bypass_change_detection().set_cursor_position(Some(at));
    }
    if script.connected_at.is_none() && *conn == Connection::Connected {
        script.connected_at = Some(now);
        info!("probe: connected at {now:.1} s");
    }
    if let Some((until, start_t, start_cpu)) = script.cpu
        && now >= until
        && let Some(c) = cpu_seconds()
    {
        let share = (c - start_cpu) / f64::from(now - start_t) * 100.0;
        let fps = frames.0.wrapping_sub(script.cpu_frames) as f32 / (now - start_t);
        info!(
            "probe: cpu {share:.1} % of one core over {:.1} s, {fps:.1} frames/s",
            now - start_t
        );
        println!("PROBE_CPU {share:.2} FPS {fps:.1}");
        script.cpu = None;
    }
    if let Some((t, st, until)) = script.drive {
        if now < until {
            outbox.kart_input(serde_json::json!({ "throttle": t, "steer": st }));
        } else {
            outbox.kart_input(serde_json::json!({ "throttle": 0, "steer": 0 }));
            script.drive = None;
        }
    }
    let connected_at = script.connected_at;
    let mut drive = None;
    let mut cpu_start = None;
    let mut hover = None;
    for step in script.steps.iter_mut().filter(|s| !s.done) {
        let base = if step.action == "signin" || step.from_start {
            Some(0.0)
        } else {
            connected_at
        };
        let Some(base) = base else { continue };
        if now < base + step.at {
            continue;
        }
        let arg = step.arg.as_str();
        match step.action.as_str() {
            "signin" => {
                if *phase != AppPhase::SignIn || boot.screen != Screen::SignIn || boot.busy() {
                    continue;
                }
                let (u, p) = arg.split_once(':').unwrap_or((arg, ""));
                boot.login = u.to_owned();
                boot.password = p.to_owned();
                boot.submit();
            }
            // These go through the queue in `probe_dump.rs`, which works it in the frame's own
            // egui pass: a click is three frames, a dump and a shot of one step are one frame.
            "shot" => requests.push(Request::Shot(arg.into())),
            "dump" => requests.push(Request::Dump(arg.into())),
            "click" => requests.push(Request::Click(arg.to_owned())),
            "hoverui" => requests.push(Request::HoverText(arg.to_owned())),
            "key" => requests.push(Request::Key(arg.to_owned())),
            "scroll" => requests.push(Request::Wheel(arg.parse().unwrap_or(0.0))),
            "text" => requests.push(Request::Text(arg.to_owned())),
            "mark" => requests.push(Request::Mark(arg.to_owned())),
            // A key to BEVY's keyboard input (`key` reaches egui only): F8 is the perf overlay.
            "bevykey" => {
                use bevy::input::{ButtonState, keyboard::{Key, KeyboardInput}};
                if let Ok(window) = window_ids.single() {
                    let (key_code, logical_key) = match arg {
                        "F8" => (KeyCode::F8, Key::F8),
                        _ => (KeyCode::F9, Key::F9),
                    };
                    for state in [ButtonState::Pressed, ButtonState::Released] {
                        key_out.write(KeyboardInput { key_code, logical_key: logical_key.clone(), state, text: None, repeat: false, window });
                    }
                }
            }
            // `docks <left>,<right>`: the dock widths the bar is laid out inside, forced (`none` clears).
            "docks" => {
                probe_docks.0 = arg.split_once(',').and_then(|(l, r)| {
                    Some(pa_client_core::Docks { left: l.trim().parse().ok()?, right: r.trim().parse().ok()? })
                });
            }
            // The boot screens without a service (`Boot::probe_state`): `boot connect|signin|register|
            // totp|pairing [provider] [busy]`, and `booterr <message>` for a refusal.
            "boot" => boot.probe_state(arg),
            "booterr" => boot.probe_error(arg),
            // The world overlays held in a state (`Loading::probe_state`, `Curtain::probe_state`):
            // `loading <done>/<total> <note>` | `loading none`, `curtain lost|kicked|none`.
            "loading" => loading.probe_state(arg),
            "curtain" => curtain.probe_state(arg),
            // The Mumble window staged without a service: `mumble off|connected|error [ears perm
            // activity talk note compact blank nokeychain]` (`pa_ui_comms::voice::probe`).
            "mumble" => {
                if let Some(v) = probe_voice.as_mut() {
                    v.0 = Some(arg.to_owned());
                }
            }
            // The Matrix window staged without a homeserver: `matrix login|rooms|groups|empty|
            // nomatch|room [info|members|threads|media]|newchat|newgroup|join|notifications
            // [compact]` (`pa_ui_matrix::probe`).
            "matrix" => {
                probe_matrix.probe_stage(arg);
                panels.open(pa_ui_matrix::matrix::PANEL);
            }
            // The time clock staged without a TimeTracking service (`pa_ui_arcade::timetracking::
            // TimeClock::probe_stage`): `time working|break|off|error|loading|unknown|unconfigured|
            // nokeychain|settings-new|settings-connected|settings-error|settings-suggest`.
            "time" => {
                #[cfg(feature = "arcade")]
                if let Some(t) = probe_time.clock.as_mut() {
                    t.probe_stage(arg);
                    panels.open(pa_ui_arcade::timetracking::PANEL);
                }
                #[cfg(not(feature = "arcade"))]
                let _ = &mut probe_time;
            }
            // The call window staged without LiveKit: `call grid|grid3|chat|people|react|filter|
            // devices|focus|camera` | `call none` (`pa_ui_comms::conference::probe`).
            "call" => probe_call.0 = Some(arg.to_owned()),
            "closeall" => {
                for id in panels.open_ids() {
                    panels.close(&id);
                }
            }
            "walk" => {
                if let Some((c, r)) = arg.split_once(',')
                    && let (Ok(col), Ok(row)) = (c.trim().parse::<i32>(), r.trim().parse::<i32>())
                {
                    outbox.send("playerMove", serde_json::json!({ "col": col, "row": row }));
                }
            }
            "open" => panels.open(arg),
            "accountstub" => {
                // The account block as the original's `ACCOUNT_STUBS` shows it: 2FA on, a sign-in provider offered.
                settings_ui.totp = Some(pa_ui_panels::settings::TotpStatus {
                    enabled: true,
                    recovery_codes_left: 8,
                    has_password: true,
                });
                settings_ui.sso = Some(pa_ui_panels::settings::SsoStatus {
                    enabled: true,
                    label: "Zitadel".into(),
                    linked: false,
                    can_disconnect: true,
                    reason: None,
                });
            }
            "totpform" => pa_ui_panels::settings::probe_totp_form(&mut modals, arg.trim_end_matches("-error"), arg.ends_with("-error")),
            "close" => panels.close(arg),
            "chat" => outbox.send("chat", serde_json::json!({ "text": arg })),
            "send" => {
                let (ty, body) = arg.split_once(' ').unwrap_or((arg, "{}"));
                let v = serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
                outbox.send(ty, v);
            }
            "drive" => {
                let v: Vec<f32> = arg.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if let [t, st, secs] = v[..] {
                    drive = Some((t, st, now + secs));
                }
            }
            "zone" => outbox.send("joinZone", serde_json::json!({ "zone": arg, "arrive": true })),
            "cpu" => {
                let secs = arg.parse::<f32>().unwrap_or(10.0);
                if let Some(c) = cpu_seconds() {
                    cpu_start = Some((now + secs, now, c));
                }
            }
            "hover" => {
                hover = Some(
                    arg.split_once(',')
                        .and_then(|(x, y)| Some(Vec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?))),
                );
            }
            "reload" => {
                control.write(AppControl::Reload);
            }
            "signout" => {
                control.write(AppControl::SignOut);
            }
            "quit" => {
                exit.write(AppExit::Success);
            }
            other => warn!("probe: unknown step {other}"),
        }
        info!("probe: {} {}", step.action, step.arg);
        step.done = true;
    }
    if drive.is_some() {
        script.drive = drive;
    }
    if hover.is_some() {
        script.hover = hover;
    }
    if cpu_start.is_some() {
        script.cpu = cpu_start;
        script.cpu_frames = frames.0;
    }
}
