//! The performance overlay — F8, or `PIXEL_RS_PERF=1` (native) / `?perf=1` (browser) at start —
//! the Rust form of the Phaser client's (OfficeScene `recordPerf`).
//!
//! `fps` counts frames the app actually RAN, not display refreshes, so it shows the pacer's tier
//! at work (10 idle, 30 with only pets moving, display rate in motion). `ms` is the CPU time of
//! one main-schedule pass (First → Last, rolling average), i.e. what a frame costs us — not the
//! interval between frames. The tier is `pa_world_render::pace`'s answer for the next frame.

use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use pa_client_core::UiFocus;
use pa_proto::Character;
use pa_world_render::pace::PaceInfo;

#[derive(Resource)]
struct Perf {
    on: bool,
    started: Option<Instant>,
    ms_avg: f32,
    frames: u32,
    window_start: Option<Instant>,
    fps: f32,
}

pub struct PerfPlugin;

impl Plugin for PerfPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Perf {
            on: requested_at_start(),
            started: None,
            ms_avg: 0.0,
            frames: 0,
            window_start: None,
            fps: 0.0,
        })
        .add_systems(First, begin)
        .add_systems(Update, toggle)
        .add_systems(Last, end)
        .add_systems(EguiPrimaryContextPass, draw);
    }
}

fn requested_at_start() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.location().search().ok())
            .is_some_and(|q| {
                q.trim_start_matches('?')
                    .split('&')
                    .any(|kv| kv == "perf" || kv.starts_with("perf="))
            })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var("PIXEL_RS_PERF").is_ok_and(|v| !v.is_empty() && v != "0")
    }
}

fn begin(mut p: ResMut<Perf>) {
    if p.on {
        p.started = Some(Instant::now());
    }
}

fn end(mut p: ResMut<Perf>) {
    if !p.on {
        return;
    }
    let now = Instant::now();
    if let Some(t0) = p.started.take() {
        let ms = (now - t0).as_secs_f32() * 1000.0;
        p.ms_avg += (ms - p.ms_avg) * 0.1;
    }
    p.frames += 1;
    let start = *p.window_start.get_or_insert(now);
    let span = (now - start).as_secs_f32();
    if span >= 1.0 {
        p.fps = p.frames as f32 / span;
        p.frames = 0;
        p.window_start = Some(now);
    }
}

fn toggle(keys: Res<ButtonInput<KeyCode>>, focus: Res<UiFocus>, mut p: ResMut<Perf>) {
    if keys.just_pressed(KeyCode::F8) && !focus.keyboard {
        p.on = !p.on;
        p.frames = 0;
        p.window_start = None;
    }
}

fn draw(
    mut contexts: EguiContexts,
    p: Res<Perf>,
    pace: Res<PaceInfo>,
    chars: Query<(), With<Character>>,
    images: Res<Assets<Image>>,
    layouts: Res<Assets<TextureAtlasLayout>>,
    sprites: Query<Option<&ViewVisibility>, With<Sprite>>,
) -> Result {
    if !p.on {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    // The original's line, field for field: `${fps} fps · ${ms} ms · ${chars} chars ·
    // ${tex} tex/${pages}p/${frames}f · ${drawn}/${total} cull · ${state}`, padded to the same
    // widths (`white-space: pre`), so the box is as wide as the original's and does not wobble.
    // tex / p / f read as images / atlas layouts / sprites here, cull as visible / all sprites.
    let total = sprites.iter().count();
    let drawn = sprites.iter().filter(|v| v.is_none_or(|v| v.get())).count();
    let cull = if total == 0 {
        "  —".to_string()
    } else {
        format!("{drawn:>5}/{total}")
    };
    // The original's state names (`asleep` / `idle` / `capN` / `active`, each at most six characters,
    // which is what the pad is for); `pace.label()` has its own words and `ambient` is seven.
    let state = match pace.label() {
        "motion" => "active".to_string(),
        "slow" => "cap30".to_string(),
        "ambient" => format!("cap{:.0}", (1000.0 / pace.wait_ms.max(1.0)).min(99.0)),
        other => other.to_string(),
    };
    let text = format!(
        "{:>3.0} fps · {:>5.2} ms · {:>2} chars · {:>3} tex/{:>2}p/{:>4}f · {} cull · {:<6}",
        p.fps,
        p.ms_avg,
        chars.iter().count(),
        images.len(),
        layouts.len(),
        total,
        cull,
        state,
    );
    // 0.72 rem monospace; Hack's advance is 0.602 em and the browser's monospace measures 8.634 px
    // a character at this size, so the size is the one that gives that advance.
    const ADVANCE: f32 = 8.634;
    let font = egui::FontId::new(ADVANCE / 0.602, egui::FontFamily::Name("code".into()));
    let w = 20.0 + ADVANCE * text.chars().count() as f32;
    egui::Area::new(egui::Id::new("pa-perf"))
        // Placed from the width computed here, not anchored: an anchored Area centres on its size
        // from the PREVIOUS frame, and the line's length changes (a cull total gains a digit), so for
        // that one frame the box sat half the difference off the centre (3.9 px measured).
        .fixed_pos(egui::pos2(
            ((ctx.content_rect().center().x - w / 2.0) * 64.0).round() / 64.0,
            ctx.content_rect().bottom() - 6.0 - 29.0,
        ))
        .interactable(false)
        .order(egui::Order::Tooltip)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 29.0), egui::Sense::hover());
            // rgba(10,12,18,.8), border-radius .35rem.
            ui.painter().rect_filled(
                rect,
                7.0,
                egui::Color32::from_rgba_unmultiplied(10, 12, 18, 204),
            );
            ui.painter().text(
                egui::pos2(rect.left() + 10.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                text,
                font,
                egui::Color32::from_rgb(0x88, 0xff, 0xee),
            );
        });
    Ok(())
}
