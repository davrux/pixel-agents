//! The meeting-area mini popup (CONFERENCE-106, 107, 135).

use egui::{Context, Id, Order, Pos2, Rect, Sense, vec2};
use pa_kit::tokens::*;
use pa_kit::{ButtonKind, KitIntent, RichText, btn, house_label, icon_btn, popover, user_text_ext};

use crate::Intent;
use crate::state::CallState;
use crate::tiles::{TexLookup, device_rows, draw_tile};

/// Popup width, 14 rem.
pub const POPUP_WIDTH: f32 = 14.0 * REM;
/// Stage max height, 14 rem.
pub const STAGE_MAX_HEIGHT: f32 = 14.0 * REM;
/// Inset from the window edge, 0.75 rem.
pub const POPUP_INSET: f32 = 0.75 * REM;

/// View state of the popup.
#[derive(Debug, Clone, Default)]
pub struct MiniView {
    /// Position (top-left) once dragged or restored; `None` = docked bottom-right.
    pub pos: Option<Pos2>,
    /// The popup's own device popover.
    pub devices_open: bool,
    /// Left shift for docked side windows, px.
    pub dock_shift: f32,
    size: Option<egui::Vec2>,
    last_shown: bool,
}

impl MiniView {
    /// Restores a stored position (`pa-meet-pos`); clamped to the window on every show.
    pub fn set_position(&mut self, left: f32, top: f32) {
        self.pos = Some(Pos2::new(left, top));
    }
}

/// The meeting-area mini popup.
pub struct MiniPopup;

fn clamp_pos(p: Pos2, size: egui::Vec2, screen: Rect) -> Pos2 {
    Pos2::new(
        p.x.clamp(screen.left(), (screen.right() - size.x).max(screen.left())),
        p.y.clamp(screen.top(), (screen.bottom() - size.y).max(screen.top())),
    )
}

impl MiniPopup {
    /// Draws.
    pub fn show(
        ctx: &Context,
        state: &CallState,
        view: &mut MiniView,
        tex: TexLookup<'_>,
    ) -> Vec<Intent> {
        let mut out = Vec::new();
        let shown = state.popup_open();
        if !shown {
            // The popover closes when the popup is hidden or minimised.
            view.devices_open = false;
            view.last_shown = false;
            return out;
        }
        view.last_shown = true;
        if state.minimised {
            view.devices_open = false;
        }
        let screen = ctx.content_rect();
        let size = view.size.unwrap_or(vec2(POPUP_WIDTH, 60.0));
        let pos = match view.pos {
            Some(p) => clamp_pos(p, size, screen),
            None => Pos2::new(
                screen.right() - POPUP_INSET - view.dock_shift - size.x,
                screen.bottom() - POPUP_INSET - size.y,
            ),
        };
        let mut dev_anchor = Rect::NOTHING;
        let area = egui::Area::new(Id::unique("pa-call/mini"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(egui::Stroke::new(BORDER_WIDTH, BORDER))
                    .corner_radius(PANEL_RADIUS)
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(POPUP_WIDTH - 16.0 - 2.0 * BORDER_WIDTH);
                        // Header: drag handle, title, status, minimise.
                        let head = ui.horizontal(|ui| {
                            let mut sink: Vec<KitIntent> = Vec::new();
                            let o = pa_kit::UserTextOpts {
                                size: 18.0,
                                selectable: false,
                                wrap: false,
                                color: TEXT_BRIGHT,
                                ..pa_kit::UserTextOpts::default()
                            };
                            user_text_ext(ui, &RichText::plain(state.popup_title()), &o, &mut sink);
                            let st = state.status();
                            let col = match st {
                                crate::state::Status::Live => LIVE,
                                crate::state::Status::Error(_) => pa_kit::ERROR_TEXT,
                                _ => MUTED,
                            };
                            house_label(ui, &st.text(), 15.0, col);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (g, tip) = if state.minimised {
                                        ("🗖", "Restore")
                                    } else {
                                        ("🗕", "Minimise (the call keeps running)")
                                    };
                                    if icon_btn(ui, g, tip, false).clicked() {
                                        out.push(Intent::MinimisePopup(!state.minimised));
                                    }
                                },
                            );
                        });
                        // Not over the minimise button (the later widget would take its clicks).
                        let mut handle = head.response.rect;
                        handle.set_right(handle.right() - 44.0);
                        let drag =
                            ui.interact(handle, Id::unique("pa-call/mini/drag"), Sense::drag());
                        if drag.dragged() {
                            let cur = view.pos.unwrap_or(pos);
                            view.pos = Some(clamp_pos(cur + drag.drag_delta(), size, screen));
                        }
                        if drag.drag_stopped()
                            && let Some(p) = view.pos
                        {
                            out.push(Intent::SavePopupPos(p.x, p.y));
                        }
                        if state.minimised {
                            return;
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            // Five buttons must fit the 14 rem the popup is: with the default gap
                            // the row measured 280 px against 260 and widened the whole frame.
                            ui.spacing_mut().item_spacing.x = 3.0;
                            let mic = state.engine.mic_on;
                            let cam = state.engine.cam_on;
                            if icon_btn(ui, if mic { "🎙" } else { "🔇" }, "Microphone", mic)
                                .clicked()
                            {
                                out.push(Intent::Mic(!mic));
                            }
                            if icon_btn(ui, if cam { "📷" } else { "🚫" }, "Camera", cam).clicked()
                            {
                                out.push(Intent::Camera(!cam));
                            }
                            let r = icon_btn(ui, "⚙", "Devices", view.devices_open);
                            dev_anchor = r.rect;
                            if r.clicked() {
                                view.devices_open = !view.devices_open;
                            }
                            if icon_btn(ui, "⛶", "Switch to full meeting view", false).clicked() {
                                out.push(Intent::Expand);
                            }
                            if btn(ui, "📵", ButtonKind::Danger, false)
                                .on_hover_text("Leave")
                                .clicked()
                            {
                                out.push(Intent::LeaveCall);
                            }
                        });
                        if let Some(line) = state.elsewhere_line() {
                            let all = state.elsewhere.join(", ");
                            house_label(ui, &line, 15.0, MUTED).on_hover_text(all);
                        }
                        // Stage: 2 columns of 4:3 tiles, scrolls past 14 rem. Screens never show here.
                        let cams: Vec<_> = state.tiles.iter().filter(|t| !t.screen).collect();
                        if !cams.is_empty() {
                            let w = (ui.available_width() - 6.0) / 2.0;
                            let h = w * 0.75;
                            egui::ScrollArea::vertical()
                                .max_height(STAGE_MAX_HEIGHT)
                                .show(ui, |ui| {
                                    for pair in cams.chunks(2) {
                                        ui.horizontal(|ui| {
                                            for t in pair {
                                                let (r, _) = ui.allocate_exact_size(
                                                    vec2(w, h),
                                                    Sense::hover(),
                                                );
                                                draw_tile(ui, r, state, t, tex, true);
                                            }
                                        });
                                    }
                                });
                        }
                    });
            });
        let sz = area.response.rect.size();
        if view.size != Some(sz) {
            view.size = Some(sz);
            ctx.request_repaint();
        }
        if view.devices_open {
            // Opened and closed by its own button only: no outside-click close here.
            popover(
                ctx,
                Id::unique("pa-call/mini/dev"),
                dev_anchor,
                300.0,
                |ui| {
                    let any = device_rows(ui, &state.devices, ["📷", "🎙", "🔊"], true, &mut out);
                    if !any {
                        house_label(ui, "No selectable devices.", 16.0, MUTED);
                    }
                },
            );
        }
        out
    }
}
