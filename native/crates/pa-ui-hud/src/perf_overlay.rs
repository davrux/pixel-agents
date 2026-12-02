//! The perf overlay (UI-75, UI-83, RENDER-49, SCENE-64): F8 or `?perf=1` toggles one line at the
//! bottom centre, `<fps> fps · <ms> ms · <chars> chars · <tex> tex/<pages>p/<frames>f · <cull>
//! cull · <state>` with ` · <n> err` when the frame guard has skipped a frame.
//!
//! The field order and widths are the TypeScript's, so a checker can parse `state` and `fps`. Native
//! maps `tex` to its live GPU textures, `pages`/`frames` to the world atlas, and `cull` to the
//! statics submitted of those owned. A slept loop shows the frozen text of the frame that put it to
//! sleep, as the TS does; the host decides when to refresh the numbers.

use egui::{Align2, Area, Color32, Context, Frame, Id, Margin, Order, vec2};
use pa_kit::tokens::REM;

/// What the line shows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PerfNumbers {
    /// Frames per second.
    pub fps: f64,
    /// Rolling average of the scene's own update, ms (`avg += (cost - avg) * 0.1`).
    pub ms: f64,
    /// Characters known.
    pub characters: u32,
    /// Live textures.
    pub textures: u32,
    /// Atlas pages.
    pub pages: u32,
    /// Packed frames.
    pub frames: u32,
    /// Statics submitted.
    pub drawn: u32,
    /// Statics owned (0 shows `—`).
    pub total: u32,
    /// `asleep`, `idle` or `active`.
    pub state: LoopState,
    /// Frames the guard skipped.
    pub errors: u32,
}

/// What the render loop is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LoopState {
    /// Asleep (no frame is scheduled).
    Asleep,
    /// Nothing changes but the loop still runs briefly.
    Idle,
    /// Animating.
    #[default]
    Active,
}

impl LoopState {
    fn word(self) -> &'static str {
        match self {
            LoopState::Asleep => "asleep",
            LoopState::Idle => "idle",
            LoopState::Active => "active",
        }
    }
}

fn pad_start(s: String, width: usize) -> String {
    format!("{s:>width$}")
}

/// `Math.round(fps)` padded to 3.
fn fps_text(fps: f64) -> String {
    pad_start(
        pa_shared::js::number_to_string(pa_shared::js::math_round(fps)),
        3,
    )
}

/// The line, exactly as the TypeScript formats it.
pub fn format_line(n: &PerfNumbers) -> String {
    let drawn = if n.total == 0 {
        "  \u{2014}".to_owned()
    } else {
        format!("{}/{}", pad_start(n.drawn.to_string(), 5), n.total)
    };
    let mut s = format!(
        "{} fps \u{b7} {} ms \u{b7} {} chars \u{b7} {} tex/{}p/{}f \u{b7} {} cull \u{b7} {:<6}",
        fps_text(n.fps),
        pad_start(pa_shared::js::to_fixed(n.ms, 2), 5),
        pad_start(n.characters.to_string(), 2),
        pad_start(n.textures.to_string(), 3),
        pad_start(n.pages.to_string(), 2),
        pad_start(n.frames.to_string(), 4),
        drawn,
        n.state.word(),
    );
    if n.errors > 0 {
        s.push_str(&format!(" \u{b7} {} err", n.errors));
    }
    s
}

/// The rolling average of the scene's update cost.
pub fn rolling_ms(avg: f64, cost: f64) -> f64 {
    avg + (cost - avg) * 0.1
}

/// Draws the overlay (not interactive, bottom centre, 6 px up).
pub fn show(ctx: &Context, n: &PerfNumbers) {
    Area::new(Id::unique("pa-ui-hud/perf"))
        .order(Order::Tooltip)
        .interactable(false)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -6.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(Color32::from_rgba_unmultiplied(10, 12, 18, 204))
                .corner_radius(0.35 * REM)
                // `padding: .25rem .5rem`.
                .inner_margin(Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    // `font: 0.72rem ui-monospace; white-space: pre`: the bundle has no monospace
                    // face, so every character gets its own 0.6 em cell, which is what keeps the
                    // padded fields in line.
                    let line = format_line(n);
                    let cell = 14.4 * 0.6;
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(cell * line.chars().count() as f32, 19.0),
                        egui::Sense::hover(),
                    );
                    let color = Color32::from_rgb(0x88, 0xff, 0xee);
                    for (i, ch) in line.chars().enumerate().filter(|(_, c)| *c != ' ') {
                        let x = rect.left() + cell * i as f32;
                        let at = egui::Rect::from_min_size(
                            egui::pos2(x, rect.top()),
                            vec2(cell, rect.height()),
                        );
                        crate::look::paint_centered(ui, at, &ch.to_string(), 14.4, color);
                    }
                });
        });
}
