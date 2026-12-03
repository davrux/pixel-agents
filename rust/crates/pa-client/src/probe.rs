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
//!     `reload`, `signout`, `quit`.
//! - `PIXEL_RS_NO_VSYNC=1` (read in `main.rs`) presents without vsync: with it, `cpu` divided by
//!   the frame rate is the CPU one frame costs, whatever the compositor would have allowed.

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use pa_client_core::Panels;
use pa_client_core::app::{AppControl, AppPhase};

use crate::boot::{Boot, Screen};
use crate::net::{Connection, Outbox};

pub struct ProbePlugin;

impl Plugin for ProbePlugin {
    fn build(&self, app: &mut App) {
        if std::env::var_os("PIXEL_RS_SCREENSHOT").is_some() || std::env::var_os("PIXEL_RS_AUTOWALK").is_some() {
            app.add_systems(Update, probe);
        }
        if let Ok(script) = std::env::var("PIXEL_RS_PROBE") {
            app.insert_resource(Script::parse(&script))
                .add_systems(Update, run_script);
        }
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

#[allow(clippy::too_many_arguments)]
fn run_script(
    time: Res<Time<Real>>,
    mut script: ResMut<Script>,
    conn: Res<Connection>,
    phase: Res<AppPhase>,
    mut boot: ResMut<Boot>,
    mut outbox: ResMut<Outbox>,
    mut panels: ResMut<Panels>,
    mut control: MessageWriter<AppControl>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
    frames: Res<bevy::diagnostic::FrameCount>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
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
            "shot" => {
                commands
                    .spawn(Screenshot::primary_window())
                    .observe(save_to_disk(std::path::PathBuf::from(arg)));
            }
            "walk" => {
                if let Some((c, r)) = arg.split_once(',')
                    && let (Ok(col), Ok(row)) = (c.trim().parse::<i32>(), r.trim().parse::<i32>())
                {
                    outbox.send("playerMove", serde_json::json!({ "col": col, "row": row }));
                }
            }
            "open" => panels.open(arg),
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
