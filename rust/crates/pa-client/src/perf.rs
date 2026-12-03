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
use pa_proto::{Character, Kart, Pet};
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
    pets: Query<(), With<Pet>>,
    karts: Query<(), With<Kart>>,
    sprites: Query<(), With<Sprite>>,
) -> Result {
    if !p.on {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let text = format!(
        "{:>3.0} fps · {:>5.2} ms · {:>2} chars · {} pets · {} karts · {:>4} sprites · {}",
        p.fps,
        p.ms_avg,
        chars.iter().count(),
        pets.iter().count(),
        karts.iter().count(),
        sprites.iter().count(),
        pace.label(),
    );
    egui::Area::new(egui::Id::new("pa-perf"))
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -6.0))
        .interactable(false)
        .order(egui::Order::Tooltip)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_unmultiplied(10, 12, 18, 204))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(text)
                            .monospace()
                            .size(11.5)
                            .color(egui::Color32::from_rgb(0x88, 0xff, 0xee)),
                    );
                });
        });
    Ok(())
}
