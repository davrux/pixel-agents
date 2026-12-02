//! The hover / selection tooltip (UI-64, SCENE-34): the activity line, the name, the Mumble
//! channel, the work-status glyph and the token fuel bar, hung above the character's head.
//!
//! The content and the anchor are the scene's ([`pa_scene::Tooltip`], placed by
//! `Scene::update_overlays`); this draws them. It is not interactive: a pointer over it reaches
//! the world.

use egui::{Align2, Area, Color32, Context, Frame, Id, Margin, Order, Rect, Shape, Ui, vec2};
use pa_kit::tokens::*;
use pa_scene::Tooltip;

use crate::look::{self, bevel_shapes};

/// The fuel bar's size, 3.25 rem by 0.32 rem.
pub const FUEL_SIZE: (f32, f32) = (3.25 * REM, 0.32 * REM);

/// `#rrggbb` to a colour; anything else is `None`.
pub fn hex(s: &str) -> Option<Color32> {
    Color32::from_hex(s).ok()
}

/// Draws the tooltip anchored at its position (bottom centre of the box).
///
/// `tip.screen` is a position in the WORLD's own picture, and the world is drawn to the right of
/// the left docked window: `dock_l` is that window's width, the same shift the world's blit takes.
/// Without it the tooltip stood that far to the left of its character whenever Matrix was docked.
pub fn show_tooltip(ctx: &Context, tip: &Tooltip, dock_l: f32) {
    Area::new(Id::unique("pa-ui-hud/tooltip"))
        .order(Order::Middle)
        .interactable(false)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(egui::pos2(
            tip.screen.0 as f32 + dock_l,
            tip.screen.1 as f32,
        ))
        .show(ctx, |ui| body(ui, tip));
}

fn body(ui: &mut Ui, tip: &Tooltip) {
    ui.spacing_mut().item_spacing = vec2(0.45 * REM, 0.0);
    // The box is painted behind its content, once the content has said how big it is.
    let bg = ui.painter().add(Shape::Noop);
    let out = Frame::new()
        // `padding: 0.4rem 0.7rem` inside the 2 px border.
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            // `align-items: center`: the dot and the glyph sit at the middle of the text column.
            let column = tip.act.as_ref().map_or(0.0, |_| 24.0 * 1.15)
                + 18.0 * 1.15
                + tip.voice.as_ref().map_or(0.0, |_| 17.0 * 1.25);
            ui.horizontal(|ui| {
                if let Some(c) = tip.dot.and_then(hex) {
                    let side = 0.65 * REM;
                    ui.vertical(|ui| {
                        ui.add_space((column - side) / 2.0);
                        let (r, _) = ui.allocate_exact_size(vec2(side, side), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), side / 2.0, c);
                    });
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if let Some(a) = &tip.act {
                        look::text_line(ui, a, 24.0, 24.0 * 1.15, TEXT);
                    }
                    look::text_line(ui, &tip.name, 18.0, 18.0 * 1.15, MUTED);
                    if let Some(v) = &tip.voice {
                        look::text_line(ui, v, 17.0, 17.0 * 1.25, DIM);
                    }
                });
                if let Some((glyph, label)) = tip.work {
                    ui.add_space(0.15 * REM);
                    ui.vertical(|ui| {
                        ui.add_space((column - 20.0) / 2.0);
                        look::text(ui, glyph, 20.0, TEXT).on_hover_text(label);
                    });
                }
            });
        });
    // `box-shadow: ..., 0 2px 0 rgba(0,0,0,.4)` under the bevel.
    let mut shapes = vec![Shape::rect_filled(
        out.response.rect.translate(vec2(0.0, 2.0)),
        0.35 * REM,
        Color32::from_black_alpha(102),
    )];
    shapes.extend(bevel_shapes(
        out.response.rect,
        0.35 * REM,
        SURFACE,
        BEVEL_TOP,
        BEVEL_BOTTOM,
    ));
    ui.painter().set(bg, Shape::Vec(shapes));
    if let Some((pct, color)) = tip.fuel {
        let (w, h) = FUEL_SIZE;
        ui.add_space(0.2 * REM);
        let x = out.response.rect.center().x - w / 2.0;
        let (bar, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
        let bar = bar.translate(vec2(x - bar.min.x, 0.0));
        ui.painter().rect_filled(bar, 0.0, DEEP_INSET);
        let fill = (pct.clamp(0.0, 100.0) / 100.0) as f32;
        ui.painter().rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * fill, h)),
            0.0,
            hex(color).unwrap_or(LIVE),
        );
    }
}
