//! The popover a channel row's `⋯` (or a right-click on the row) opens (`panelMenu.ts`): a heading
//! with the channel's name above one button per thing that may be done there.
//!
//! It is the floating surface every popover of the original shares (panel colour, panel bevel and
//! shadow, radius 0.6 rem) but not `pa_kit::popover`: this one is placed inside the PANEL (`#pa-mb`,
//! not the window), right-aligned to its button, and its entries are `0.88 rem` bevelled buttons
//! rather than `.pa-menurow`s. Nothing is drawn disabled: an entry that cannot be picked is not on
//! the list.

use egui::{
    Align, Area, Color32, Context, Id, Key, Layout, Order, Pos2, Rect, Response, Role, Sense,
    Shadow, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, vec2,
};
use pa_kit::tokens::*;

use crate::mumble_panel::line;

/// `min-width:10rem` plus the box's padding and border: 200 + 2 * (7 + 2).
const WIDTH: f32 = 218.0;
/// `padding:0.35rem`.
const PAD: f32 = 7.0;
/// The gap between the heading and the list, and between the entries (`gap:0.25rem`).
const GAP: f32 = 5.0;
/// The heading: a 15 px line with `0.1rem` of padding above and below.
const HEAD_H: f32 = 19.0;
/// One entry: a 23 px line (`1.3` of 0.88 rem) with `0.32rem` of padding and the 2 px border.
const ROW_H: f32 = 40.0;
/// `GAP` and `EDGE` of `panelMenu.ts`: the distance from the button, and the margin kept to the
/// panel's edges.
const BUTTON_GAP: f32 = 4.0;
const EDGE: f32 = 6.0;

/// One entry: what it says, its tooltip, and what picking it asks for.
pub struct MenuEntry<T> {
    /// The text on the button.
    pub label: &'static str,
    /// The tooltip (`title`).
    pub tip: String,
    /// Handed back when the entry is picked.
    pub value: T,
}

/// What the menu answered this frame.
pub struct MenuAnswer<T> {
    /// The entry that was picked.
    pub picked: Option<T>,
    /// Escape, or a press outside both the menu and its button: the owner closes it.
    pub dismissed: bool,
}

/// The menu's height for `n` entries.
fn height(n: usize) -> f32 {
    2.0 * (BORDER_WIDTH + PAD) + HEAD_H + GAP + n as f32 * ROW_H + n.saturating_sub(1) as f32 * GAP
}

/// Where the menu goes: below its button unless that does not fit and above does, right-aligned to
/// the button and clamped so a wide menu in a narrow panel slides left instead of overflowing.
fn place(anchor: Rect, size: egui::Vec2, container: Rect) -> Pos2 {
    let below = anchor.bottom() + BUTTON_GAP;
    let above = anchor.top() - size.y - BUTTON_GAP;
    let y = if below + size.y + EDGE <= container.bottom() || above < container.top() + EDGE {
        below
    } else {
        above
    };
    let max_y = (container.bottom() - size.y - EDGE).max(container.top() + EDGE);
    let max_x = (container.right() - size.x - EDGE).max(container.left() + EDGE);
    Pos2::new(
        (anchor.right() - size.x).clamp(container.left() + EDGE, max_x),
        y.clamp(container.top() + EDGE, max_y),
    )
}

/// Draws the menu for `head` anchored to `anchor` inside `container`, and answers what happened.
pub fn show<T: Clone>(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    container: Rect,
    head: &str,
    label: &str,
    entries: &[MenuEntry<T>],
) -> MenuAnswer<T> {
    let size = vec2(WIDTH, height(entries.len()));
    let pos = place(anchor, size, container);
    let mut picked = None;
    let area = Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Menu, true, label));
            let p = ui.painter();
            p.add(
                Shadow {
                    offset: [0, 12],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(140),
                }
                .as_shape(rect, PANEL_RADIUS),
            );
            p.rect(
                rect,
                PANEL_RADIUS,
                SURFACE,
                Stroke::new(BORDER_WIDTH, BORDER),
                StrokeKind::Inside,
            );
            // `inset 0 2px 0 #292725, inset 0 -3px 0 #030303`, clear of the rounded corners.
            let inner = rect.shrink(BORDER_WIDTH);
            let inset = PANEL_RADIUS * 0.55;
            p.rect_filled(
                Rect::from_min_size(
                    Pos2::new(inner.left() + inset, inner.top()),
                    vec2(inner.width() - 2.0 * inset, 2.0),
                ),
                0.0,
                PANEL_BEVEL_TOP,
            );
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
                    Pos2::new(inner.right() - inset, inner.bottom()),
                ),
                0.0,
                PANEL_BEVEL_BOTTOM,
            );

            let content = rect.shrink(BORDER_WIDTH + PAD);
            let head_rect = Rect::from_min_size(content.min, vec2(content.width(), HEAD_H));
            let mut c = child(ui, "head", head_rect);
            c.add_space(0.25 * REM);
            line(&mut c, head, 0.76 * REM, DIM).on_hover_text(head);
            let mut y = head_rect.bottom() + GAP;
            for (i, e) in entries.iter().enumerate() {
                let row =
                    Rect::from_min_size(Pos2::new(content.left(), y), vec2(content.width(), ROW_H));
                if entry(ui, i, row, e).clicked() {
                    picked = Some(e.value.clone());
                }
                y += ROW_H + GAP;
            }
        });
    let rect = area.response.rect;
    let dismissed = ctx.input(|i| {
        i.key_pressed(Key::Escape)
            || (i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !rect.contains(p) && !anchor.contains(p)))
    });
    MenuAnswer { picked, dismissed }
}

/// A child confined to `rect`, laid out left to right and centred.
fn child(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, rect: Rect) -> Ui {
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c.set_clip_rect(rect.intersect(ui.clip_rect()));
    c.spacing_mut().item_spacing = vec2(0.0, 0.0);
    c
}

/// `.mb-menu button`: `#242220` with the control bevel, `#37342f` under the pointer, the label
/// 0.5 rem in from the border.
fn entry<T>(ui: &mut Ui, index: usize, rect: Rect, e: &MenuEntry<T>) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(("entry", index)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::MenuItem, true, e.label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    pa_kit::bevel(
        ui.painter(),
        rect,
        0.45 * REM,
        if resp.hovered() { SEGMENT_ON } else { RAISED },
    );
    // Painted rather than laid out as a label: the button is one accessible node, named by its text.
    let host = pa_kit::TextHost::of(ui.ctx());
    let size = 0.88 * REM;
    let layout = host.layout(
        ui.ctx(),
        &pa_kit::RichText::plain(e.label),
        size,
        size.round(),
        TEXT,
        None,
        pa_text::Align::Start,
    );
    let (_, h) = layout.size();
    host.paint(
        ui.painter(),
        Pos2::new(
            rect.left() + BORDER_WIDTH + 0.5 * REM,
            rect.center().y - h / 2.0,
        ),
        &layout,
        None,
    );
    resp.on_hover_text(e.tip.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_21_menu_is_right_aligned_below_its_button_and_kept_in_the_panel() {
        let container = Rect::from_min_size(Pos2::new(20.0, 85.0), vec2(444.0, 795.0));
        let size = vec2(WIDTH, height(2));
        let button = Rect::from_min_size(Pos2::new(401.0, 728.0), vec2(32.0, 25.0));
        // Below the button would run past the panel, so it flips above, right edges level.
        let p = place(button, size, container);
        assert_eq!(p.x, button.right() - WIDTH);
        assert_eq!(p.y, button.top() - size.y - BUTTON_GAP);
        // Room below: it hangs from the button.
        let high = Rect::from_min_size(Pos2::new(401.0, 200.0), vec2(32.0, 25.0));
        assert_eq!(place(high, size, container).y, high.bottom() + BUTTON_GAP);
        // A button near the left edge slides the menu right, never past the panel's edge.
        let left = Rect::from_min_size(Pos2::new(30.0, 200.0), vec2(32.0, 25.0));
        assert_eq!(place(left, size, container).x, container.left() + EDGE);
    }

    #[test]
    fn mumble_21_menu_height_grows_by_one_row_and_one_gap() {
        assert_eq!(height(2) - height(1), ROW_H + GAP);
    }
}
