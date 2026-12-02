//! The portal destination picker (UI-26, SCENE-09): a centred card, `🚪 Travel to…`, one button per
//! destination and a `Cancel`. A button sends `portalGo {zone}` and closes the picker; the scene
//! closes it by itself when the avatar leaves the tile it opened on.

use egui::{Align2, Area, Context, Frame, Id, Margin, Order, Shape, Stroke, vec2};
use pa_kit::tokens::*;
use pa_scene::PortalPicker;

use crate::Intent;
use crate::look::{self, bevel_shapes};

/// The card's title.
pub const TITLE: &str = "\u{1F6AA} Travel to\u{2026}";

/// Draws the picker; returns [`Intent::PortalGo`] for a destination or [`Intent::PortalCancel`].
pub fn show_portal(ctx: &Context, picker: &PortalPicker) -> Vec<Intent> {
    let mut out = Vec::new();
    Area::new(Id::unique("pa-ui-hud/portal"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let bg = ui.painter().add(Shape::Noop);
            let r = Frame::new()
                .inner_margin(Margin::same(22))
                .stroke(Stroke::NONE)
                .show(ui, |ui| {
                    // `padding: 1rem` inside the 2 px border; `min-width: 12rem` is the content box.
                    ui.set_min_width(12.0 * REM);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.3 * REM);
                    ui.vertical_centered(|ui| {
                        look::text(ui, TITLE, 24.0, TEXT_BRIGHT);
                        ui.add_space(0.4 * REM);
                        for (id, label) in &picker.zones {
                            let w = ui.available_width();
                            let resp = ui
                                .scope(|ui| {
                                    ui.set_width(w);
                                    zone_button(ui, label)
                                })
                                .inner;
                            if resp.clicked() {
                                out.push(Intent::PortalGo(id.clone()));
                            }
                        }
                        ui.add_space(0.2 * REM);
                        if cancel_button(ui).clicked() {
                            out.push(Intent::PortalCancel);
                        }
                    });
                });
            let rect = r.response.rect;
            let shapes = bevel_shapes(
                rect,
                0.6 * REM,
                SURFACE,
                PANEL_BEVEL_TOP,
                PANEL_BEVEL_BOTTOM,
            );
            ui.painter().set(bg, Shape::Vec(shapes));
        });
    out
}

/// A full-width destination button (`padding: 0.55rem`).
fn zone_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let w = ui.available_width();
    let h = 20.0 + 2.0 * 0.55 * REM + 2.0 * BORDER_WIDTH;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() {
        pa_kit::HOVER_FILL
    } else {
        RAISED
    };
    ui.painter().extend(bevel_shapes(
        rect,
        0.45 * REM,
        fill,
        BEVEL_TOP,
        BEVEL_BOTTOM,
    ));
    look::paint_centered(ui, rect, label, 20.0, TEXT);
    resp
}

/// `Cancel`: `padding: 0.4rem 0.8rem`, `font: 0.9rem`, muted text on the inset surface.
fn cancel_button(ui: &mut egui::Ui) -> egui::Response {
    let w = look::width_of(ui, "Cancel", 18.0).ceil() + 2.0 * 0.8 * REM + 2.0 * BORDER_WIDTH;
    let h = 18.0 + 2.0 * 0.4 * REM + 2.0 * BORDER_WIDTH;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Cancel"));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().extend(bevel_shapes(
        rect,
        0.35 * REM,
        INSET,
        BEVEL_TOP,
        BEVEL_BOTTOM,
    ));
    look::paint_centered(ui, rect, "Cancel", 18.0, MUTED);
    resp
}
