//! Pictures of this crate's surfaces (the HUD strip, the chat box, the online list, the hover
//! tooltip, the perf line) for `native/scripts/ui-compare.sh`, which sets them beside the original
//! client's.
//!
//!   cargo run -p pa-ui-hud --example ui_shots -- <out-dir> [shot ...]
//!
//! Every surface is drawn by `Hud::show` (the tooltip by the function it calls for the scene's
//! overlay), hosted as pa-app hosts it and in the state `native/tools/ui-compare/shots/hud.mts`
//! stages in the original. No window is opened and no server is contacted.

use std::path::Path;

use pa_kit::testing::{Cut, picture, run_pictures};
use pa_kit::tokens::REM;
use pa_scene::Tooltip;
use pa_ui_hud::chat::Now;
use pa_ui_hud::{Hud, HudState};
use pa_wire::{ServerMsg, ViewerIdentity};

/// 08:57 UTC on a day: the stamp the chat lines carry.
const AT: f64 = 8.0 * 3_600_000.0 + 57.0 * 60_000.0;

/// The scene right after the join: an account called `shots`, in zone `uponu`.
fn scene() -> pa_scene::Scene {
    let mut s = pa_scene::Scene::new("uponu");
    s.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
        user_id: "shots".into(),
        username: "shots".into(),
        is_admin: true,
        zone_admin: true,
        agent_token: "tok".into(),
        ..ViewerIdentity::default()
    }));
    s
}

fn hud() -> HudState {
    let mut h = HudState::default();
    h.now = Now {
        mono_ms: 0.0,
        epoch_ms: AT,
    };
    h.chat.active_until = f64::MAX;
    h
}

/// Draws the HUD every frame over `scene`, cut as `cut` says.
fn hud_shot(
    out: &Path,
    name: &str,
    cut: Cut,
    mut state: HudState,
    view: pa_scene::SceneView,
) -> Result<(), String> {
    picture(out, name, cut, |ctx| {
        let _ = Hud::show(ctx, &view, &mut state);
    })
}

fn online_users() -> serde_json::Value {
    serde_json::json!({"users": [
        {"userId": "shots", "name": "shots", "zone": "uponu", "zoneLabel": "uponu", "isAdmin": true, "voice": ""}
    ]})
}

fn main() {
    // The strip hangs at 0.5 rem from the left and bottom; a panel stands above it at 3.1 rem.
    let strip = Cut::LikeReferenceAt(0.5 * REM, 900.0 - 0.5 * REM - 2.2 * REM);
    run_pictures(&mut [
        ("hud-strip", &mut |out, name| {
            let view = scene().view().clone();
            hud_shot(out, name, strip, hud(), view)
        }),
        ("hud-strip-on", &mut |out, name| {
            let view = scene().view().clone();
            let mut h = hud();
            h.open_chat();
            hud_shot(out, name, strip, h, view)
        }),
        ("chat-empty", &mut |out, name| {
            let view = scene().view().clone();
            let mut h = hud();
            h.open_chat();
            let early = Now {
                epoch_ms: AT - 60_000.0,
                ..h.now
            };
            h.chat.add_system_line("shots entered the zone.", early);
            hud_shot(out, name, chat_cut(out, name), h, view)
        }),
        ("chat-lines", &mut |out, name| {
            let view = scene().view().clone();
            let mut h = hud();
            h.open_chat();
            let early = Now {
                epoch_ms: AT - 60_000.0,
                ..h.now
            };
            h.chat.add_system_line("shots entered the zone.", early);
            let now = h.now;
            h.chat
                .add_chat_line("shots", "hello there", Some(AT), false, now);
            h.chat.add_chat_line(
                "shots",
                "see https://example.com/some/path?x=1 for details",
                Some(AT),
                false,
                now,
            );
            h.chat.add_chat_line(
                "shots",
                "a much longer line that has to wrap around the edge of the log because it keeps going and going",
                Some(AT),
                false,
                now,
            );
            h.chat.input = "/help".into();
            let _ = h.chat.submit(true, true, now);
            h.chat.input = "half typed".into();
            hud_shot(out, name, chat_cut(out, name), h, view)
        }),
        ("online", &mut |out, name| {
            let view = scene().view().clone();
            let mut h = hud();
            h.online.set_users(&online_users());
            h.open_online();
            hud_shot(out, name, panel_cut(out, name), h, view)
        }),
        ("online-strip", &mut |out, name| {
            let view = scene().view().clone();
            let mut h = hud();
            h.online.set_users(&online_users());
            h.open_online();
            hud_shot(out, name, strip, h, view)
        }),
        ("tooltip", &mut |out, name| {
            let (w, h) = reference_size(out, name)?;
            let at = (700.0_f32, 500.0_f32);
            let tip = Tooltip {
                id: 1,
                world: (0.0, 0.0),
                screen: (at.0 as i32, at.1 as i32),
                act: Some("Editing OfficeRoom.ts".into()),
                name: "erin-Agent".into(),
                dot: Some("#4caf3f"),
                voice: None,
                work: None,
                fuel: Some((34.6, "#44cc44")),
            };
            let cut = Cut::Rect(egui::Rect::from_min_size(
                egui::pos2(at.0 - w / 2.0, at.1 - h),
                egui::vec2(w, h),
            ));
            picture(out, name, cut, |ctx| {
                pa_ui_hud::tooltip::show_tooltip(ctx, &tip, 0.0)
            })
        }),
        ("perf", &mut |out, name| {
            let (w, h) = reference_size(out, name)?;
            let n = pa_ui_hud::perf_overlay::PerfNumbers {
                fps: 45.0,
                ms: 0.2,
                characters: 9,
                textures: 19,
                pages: 1,
                frames: 120,
                drawn: 2091,
                total: 3300,
                state: pa_ui_hud::perf_overlay::LoopState::Active,
                errors: 0,
            };
            let cut = Cut::Rect(egui::Rect::from_min_size(
                egui::pos2((1600.0 - w) / 2.0, 900.0 - 6.0 - h),
                egui::vec2(w, h),
            ));
            picture(out, name, cut, |ctx| pa_ui_hud::perf_overlay::show(ctx, &n))
        }),
        ("hud-window", &mut |out, name| {
            let view = scene().view().clone();
            let mut h = hud();
            h.open_chat();
            hud_shot(out, name, Cut::Window, h, view)
        }),
    ]);
}

fn reference_size(out: &Path, name: &str) -> Result<(f32, f32), String> {
    let p = out.join("../electron").join(format!("{name}.png"));
    // The PNG header: signature, then the IHDR chunk with width and height as big-endian u32.
    let head = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let be = |at: usize| {
        head.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    match (be(16), be(20)) {
        (Some(w), Some(h)) => Ok((w as f32, h as f32)),
        _ => Err(format!("{} is not a PNG", p.display())),
    }
}

/// The chat box hangs above the strip: its left edge at 0.5 rem, its bottom at 3.1 rem.
fn chat_cut(out: &Path, name: &str) -> Cut {
    panel_cut(out, name)
}

fn panel_cut(out: &Path, name: &str) -> Cut {
    let (w, h) = reference_size(out, name).unwrap_or((480.0, 334.0));
    let h = h + std::env::var("PA_PAD")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(0.0);
    Cut::Rect(egui::Rect::from_min_size(
        egui::pos2(0.5 * REM, 900.0 - 3.1 * REM - h),
        egui::vec2(w, h),
    ))
}
