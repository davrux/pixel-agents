//! Popover placement and the popover container.

use egui::{Area, Context, Frame, Id, Margin, Order, Pos2, Rect, Stroke, Ui, Vec2, vec2};

use crate::tokens::*;

/// Popover/tooltip placement: keeps `size` inside `screen`, preferring below `anchor`, flipping
/// above when it does not fit below and fits above, otherwise clamped inside the screen. The
/// left edge follows the anchor's, shifted left as far as needed.
pub fn place_popover(anchor: Rect, size: Vec2, screen: Rect) -> Pos2 {
    let gap = 4.0;
    let below = anchor.bottom() + gap;
    let above = anchor.top() - gap - size.y;
    let y = if below + size.y <= screen.bottom() {
        below
    } else if above >= screen.top() {
        above
    } else {
        below
    };
    let x = anchor.left();
    let max_x = (screen.right() - size.x).max(screen.left());
    let max_y = (screen.bottom() - size.y).max(screen.top());
    Pos2::new(x.clamp(screen.left(), max_x), y.clamp(screen.top(), max_y))
}

/// What a popover reported this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopoverResult {
    /// A press landed outside both the popover and its anchor: the owner closes it (UI-29).
    pub dismissed: bool,
}

/// Shows a `.pa-panel`-looking popover under `anchor`, kept on screen. The size of the previous
/// frame places it (the first frame is drawn in the right place for the common case and a repaint
/// is requested so it settles).
pub fn popover(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    width: f32,
    add_contents: impl FnOnce(&mut Ui),
) -> PopoverResult {
    let size_id = id.with("size");
    let known: Option<Vec2> = ctx.data(|d| d.get_temp(size_id));
    let screen = ctx.content_rect();
    let pos = place_popover(anchor, known.unwrap_or(vec2(width, 100.0)), screen);
    let out = Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(pos)
        .constrain(true)
        .show(ctx, |ui| {
            Frame::new()
                .fill(SURFACE)
                .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                .corner_radius(PANEL_RADIUS)
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(width - 24.0 - 2.0 * BORDER_WIDTH);
                    add_contents(ui);
                });
        });
    let size = out.response.rect.size();
    if known != Some(size) {
        ctx.data_mut(|d| d.insert_temp(size_id, size));
        ctx.request_repaint();
    }
    let dismissed = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !out.response.rect.contains(p) && !anchor.contains(p))
    });
    PopoverResult { dismissed }
}
