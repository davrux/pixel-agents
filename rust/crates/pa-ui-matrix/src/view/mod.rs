//! The panel: a left dock (default 26 rem, min 20 rem, compact below 23 rem — MATRIX-98) holding
//! the strip and the view on top of the navigation stack, plus everything that floats over it.

pub mod manage;
pub mod misc;
pub mod paint;
pub mod popups;
pub mod room;
pub mod rooms;
pub mod session;
pub mod widgets;

use bevy_egui::egui::{self, Key, Rect, Sense, Stroke, Vec2, pos2, vec2};
use paint::G;
use pa_client_core::kit::{self, tok};
use pa_matrix::text::emoji::Recents;

use crate::media::MediaStore;
use crate::state::{Chat, Fx, Phase, View};

/// Default width.
pub const DEFAULT_W: f32 = 26.0 * tok::REM;
/// Minimum width.
pub const MIN_W: f32 = 20.0 * tok::REM;
/// Below this the layout is compact.
pub const COMPACT_BELOW: f32 = 23.0 * tok::REM;

/// What the frame needs besides the chat.
pub struct Frame<'a> {
    /// Pictures.
    pub media: &'a mut MediaStore,
    /// Emoji recents.
    pub recents: &'a mut Recents,
    /// The app window is focused and visible.
    pub app_visible: bool,
    /// The width the reader last gave the dock (`pa-mx-win-w`): where it opens the first time in
    /// a run. egui keeps a dragged width for the rest of the run itself.
    pub width: Option<f32>,
}

/// What a frame of the panel came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    /// Still open (its ✕ or Escape at the root closes it).
    pub open: bool,
    /// The width it takes from the left edge (the core's `Docks::left`).
    pub dock: f32,
    /// Its own width, which is what [`Frame::width`] takes back (egui's `default_width` sizes the
    /// whole window, so the content width — 4 px less, the stroke — would shrink it every start).
    pub width: f32,
}

/// `#pa-matrix-panel`: a left dock, `.pa-head` over a body that holds the strip and one view.
///
/// Drawn into rectangles at the stylesheet's own offsets (`matrixSkin.ts`, `dockWindow.ts`): the
/// content is `width` wide, the dock is that plus its 2 px right border.
pub fn panel(ctx: &egui::Context, chat: &mut Chat, f: Frame<'_>) -> Drawn {
    let screen = ctx.content_rect();
    let max_w = (screen.width() * 0.7).max(MIN_W);
    let width_id = egui::Id::new("pa-mx-width");
    // A width handed in anew (the stored one, or the probe's) replaces what a drag left.
    let fw_id = egui::Id::new("pa-mx-width-from");
    if ctx.data(|d| d.get_temp::<Option<u32>>(fw_id)) != Some(f.width.map(|w| w as u32)) {
        ctx.data_mut(|d| {
            d.insert_temp(fw_id, f.width.map(|w| w as u32));
            d.remove::<f32>(width_id);
        });
    }
    let width = ctx
        .data(|d| d.get_temp::<f32>(width_id))
        .or(f.width)
        .unwrap_or(DEFAULT_W)
        .clamp(MIN_W, max_w);
    let total = width + tok::BORDER_W;
    let win = Rect::from_min_size(pos2(0.0, 0.0), vec2(total, screen.height()));
    let g = G { w: width, compact: width < COMPACT_BELOW };
    let (head_h, head_top, head_side) = if g.compact { (56.0, 8.0, 10.0) } else { (68.0, 15.0, 17.0) };
    let mut open = true;
    let mut new_width = None;
    egui::Area::new(egui::Id::new("pa-mx-dock"))
        .order(egui::Order::Middle)
        .fixed_pos(win.min)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_clip_rect(win);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            // The area is as big as the window (everything below is painted, not allocated): an
            // area of no size does not count as "over the chrome", and a click or the wheel on
            // the dock would reach the world as well.
            ui.allocate_rect(win, Sense::hover());
            // The window swallows what is pressed on it.
            ui.interact(win, egui::Id::new("pa-mx-body"), Sense::click_and_drag());
            let p = ui.painter();
            p.rect_filled(win, 0, tok::SURFACE);
            // `.pa-head`: the title, the close chip, a 1 px light line and the 2 px rule under them.
            p.hline(0.0..=width, head_h - 2.5, Stroke::new(1.0, paint::HAIR));
            p.rect_filled(Rect::from_min_max(pos2(0.0, head_h - 2.0), pos2(width, head_h)), 0, tok::BORDER);
            paint::bold(ui, head_side, head_top + kit::PANEL_X / 2.0, "Matrix", 26.0, tok::TEXT_BRIGHT);
            let x_rect = Rect::from_min_size(pos2(width - head_side - kit::PANEL_X, head_top), Vec2::splat(kit::PANEL_X));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(x_rect));
            if kit::panel_close_button(&mut child).clicked() {
                open = false;
            }
            let body = Rect::from_min_max(pos2(0.0, head_h), pos2(width, win.bottom()));
            let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
            bui.set_clip_rect(body);
            bui.spacing_mut().item_spacing = Vec2::ZERO;
            self::body(&mut bui, chat, f.media, g, f.app_visible);
            // The window's right border, over everything that ran to the edge.
            let p = ui.painter();
            p.rect_filled(Rect::from_min_max(pos2(width, 0.0), pos2(total, win.bottom())), 0, tok::BORDER);
            // `.pa-win-grip`: a 9 px strip on the right edge that drags the width.
            let grip = Rect::from_min_size(pos2(width - 9.0, 0.0), vec2(9.0, win.height()));
            let r = ui.interact(grip, egui::Id::new("pa-mx-grip"), Sense::drag());
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if r.dragged()
                && let Some(pos) = r.interact_pointer_pos()
            {
                new_width = Some((pos.x + 1.0).clamp(MIN_W, max_w));
            }
        });
    if let Some(w) = new_width {
        ctx.data_mut(|d| d.insert_temp(width_id, w));
    } else if ctx.data(|d| d.get_temp::<f32>(width_id)).is_none() {
        ctx.data_mut(|d| d.insert_temp(width_id, width));
    }
    let rect = win;
    popups::popover(ctx, chat, f.media, f.recents, rect);
    popups::lightbox(ctx, chat, f.media);
    popups::upload_dialog(ctx, chat);
    popups::confirmations(ctx, chat);
    popups::toast(ctx, chat, rect);
    // Escape (MATRIX-06): popovers, dialogs and the composer took theirs already.
    let modal = chat.popover.is_some() || chat.lightbox.is_some() || chat.pending_file.is_some();
    let pointer_in = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p));
    let focus_in = ctx.memory(|m| m.focused().is_some());
    if !modal && (pointer_in || focus_in) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        if chat.nav.top().view == View::Rooms || !matches!(chat.phase, Phase::Ready { .. }) {
            chat.fx.push(Fx::ClosePanel);
        } else {
            chat.nav.back();
        }
    }
    Drawn {
        open,
        dock: total,
        width,
    }
}

fn body(ui: &mut egui::Ui, chat: &mut Chat, media: &mut MediaStore, g: G, app_visible: bool) {
    let w = g.w;
    match chat.phase.clone() {
        Phase::Starting => {
            let (px, py) = (g.pad().1, g.pad().0);
            ui.add_space(py);
            let r = paint::row(ui, w, 24.0);
            paint::text(ui, r.left() + px, r.center().y, "Connecting\u{2026}", 17.0, tok::DIM);
        }
        Phase::SignedOut => session::login(ui, chat, g),
        Phase::Ready { .. } => {
            session::strip(ui, chat, media, g);
            let top = chat.nav.top().clone();
            let room = top.room.clone().unwrap_or_default();
            match top.view {
                View::Rooms => rooms::rooms(ui, chat, media, g),
                View::Room => room::room(ui, chat, media, g, app_visible),
                View::Media => misc::media_view(ui, chat, media, g, &room),
                View::Threads => misc::threads(ui, chat, g, &room),
                View::Info => misc::info(ui, chat, media, g, &room),
                View::Members => manage::members(ui, chat, media, g, &room),
                View::NewDm => manage::new_dm(ui, chat, media, g),
                View::NewGroup => manage::new_group(ui, chat, g),
                View::Join => manage::join(ui, chat, g),
                View::Encryption => session::encryption(ui, chat, g),
                View::Notifications => session::notifications(ui, chat, g),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width the dock reports is the width it opened at, so a stored width comes back as it was
    /// instead of drifting by the frame's stroke every session.
    #[test]
    fn the_reported_width_is_the_width_it_opened_at() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
        let (mut chat, mut media, mut recents) = (Chat::default(), MediaStore::default(), Recents::default());
        let mut drawn = None;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let ctx = ui.ctx();
                drawn = Some(panel(
                    ctx,
                    &mut chat,
                    Frame {
                        media: &mut media,
                        recents: &mut recents,
                        app_visible: true,
                        width: Some(500.0),
                    },
                ));
            });
            // Nothing renders here: the textures are not uploaded anywhere.
            out.textures_delta.clear();
        }
        let d = drawn.expect("drawn");
        assert!(d.open);
        assert_eq!(d.width.round(), 500.0, "{d:?}");
        assert_eq!(d.dock.round(), 502.0, "{d:?}");
    }
}
