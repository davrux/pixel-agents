//! Small painting helpers shared by the views: avatars, emoji cells, popover placement.

use egui::{Color32, Pos2, Rect, Response, Sense, TextureId, Ui, Vec2, vec2};
use pa_kit::tokens::*;
use pa_kit::{TextHost, house_label};
use pa_matrix_model::compat::avatar::{avatar_tint, initials_of};
use pa_text::{Align, RichText};

/// The gap between an anchor and its popover.
pub const POP_GAP: f32 = 4.0;
/// The margin kept to the panel's edges.
pub const POP_EDGE: f32 = 6.0;

/// `#rrggbb` to a colour.
pub fn hex(s: &str) -> Color32 {
    let n = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0x818586);
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

/// Where a popover goes (messageMenu.ts / emojiPicker.ts `place`), as the popover's top-left in
/// the panel's coordinates. `prefer_above` is the emoji picker's rule (above when it fits or when
/// below does not), the message menu prefers below.
pub fn place_in_panel(anchor: Rect, size: Vec2, panel: Rect, prefer_above: bool) -> Pos2 {
    let below = anchor.bottom() - panel.top() + POP_GAP;
    let above = anchor.top() - panel.top() - size.y - POP_GAP;
    let height = panel.height();
    let top = if prefer_above {
        if above >= POP_EDGE || below + size.y + POP_EDGE > height {
            above
        } else {
            below
        }
    } else if below + size.y + POP_EDGE <= height || above < POP_EDGE {
        below
    } else {
        above
    };
    let top = top.min(height - size.y - POP_EDGE).max(POP_EDGE);
    let right = anchor.right() - panel.left();
    let left = (right - size.x)
        .max(POP_EDGE)
        .min((panel.width() - size.x - POP_EDGE).max(POP_EDGE));
    Pos2::new(panel.left() + left, panel.top() + top)
}

/// Paints the avatar square into `rect` (`mkAvatar`): the deep inset, the 2 px border, the ring of
/// the identity's tint inside it, and the picture over the initials; `font` sizes the initials.
pub fn paint_avatar(
    ui: &Ui,
    rect: Rect,
    radius: f32,
    font: f32,
    seed: &str,
    label: &str,
    texture: Option<TextureId>,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    p.rect_filled(rect, radius, DEEP_INSET);
    p.rect_stroke(
        rect,
        radius,
        egui::Stroke::new(BORDER_WIDTH, BORDER),
        egui::StrokeKind::Inside,
    );
    p.rect_stroke(
        rect.shrink(BORDER_WIDTH),
        radius.max(2.0) - 1.0,
        egui::Stroke::new(2.0, hex(avatar_tint(seed))),
        egui::StrokeKind::Inside,
    );
    match texture {
        Some(t) => {
            p.image(
                t,
                rect.shrink(BORDER_WIDTH),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            let text = initials_of(label);
            // `.mx-av{font-weight:600}`.
            let w = crate::paint::text_w(ui, &text, font, true);
            crate::paint::text(
                ui,
                rect.center() - vec2(w / 2.0, font / 2.0),
                &text,
                font,
                TEXT,
                true,
            );
        }
    }
}

/// A square avatar: initials over a per-identity tint, with the picture over them when loaded
/// (`mkAvatar`: 2 px border, inset ring in the tint).
pub fn avatar(
    ui: &mut Ui,
    side: f32,
    seed: &str,
    label: &str,
    texture: Option<TextureId>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    let radius = 0.35 * REM * side / (2.1 * REM);
    paint_avatar(
        ui,
        rect,
        radius,
        (side * 0.35).round().max(9.0),
        seed,
        label,
        texture,
    );
    resp.on_hover_ui(|ui| {
        house_label(ui, label, 16.0, TEXT);
    })
}

/// A clickable cell showing one emoji (or any short string) centred, drawn through pa-text so the
/// colour emoji font is used. Returns the response; `focused` draws the focus ring.
pub fn emoji_cell(ui: &mut Ui, text: &str, side: f32, focused: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if resp.hovered() || focused {
            p.rect_filled(rect, 4.0, HOVER_FILL_COLOR);
        }
        if focused {
            p.rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(2.0, LINK),
                egui::StrokeKind::Inside,
            );
        }
        let host = TextHost::of(ui.ctx());
        let layout = host.layout(
            ui.ctx(),
            &RichText::plain(text),
            side * 0.62,
            0.0,
            TEXT,
            None,
            Align::Start,
        );
        let (w, h) = layout.size();
        host.paint(p, rect.center() - vec2(w / 2.0, h / 2.0), &layout, None);
    }
    let name = if tooltip.is_empty() { text } else { tooltip };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_ui(|ui| {
            house_label(ui, tooltip, 16.0, TEXT);
        })
    }
}

/// `.pa-btn` hover fill (the kit keeps its own copy private).
pub const HOVER_FILL_COLOR: Color32 = Color32::from_rgb(0x2e, 0x2b, 0x29);

/// Chromium's classic scroll bar on a dark page, as the original's panel shows it: a 15 px track
/// in the deep inset, a thumb 9 px wide inset 3 px, and a small arrow at each end. egui draws the
/// thumb; this sets its width and margins and paints the track under it. Call it before the
/// scroll area, and [`classic_scroll_arrows`] after it.
pub fn classic_scroll_bar(ui: &mut Ui, area: Rect) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.bar_width = 9.0;
    scroll.bar_inner_margin = 3.0;
    scroll.bar_outer_margin = 3.0;
    let track = Rect::from_min_max(
        Pos2::new(area.right() - 15.0, area.top()),
        area.right_bottom(),
    );
    ui.painter().rect_filled(track, 0.0, DEEP_INSET);
}

/// The two arrows of [`classic_scroll_bar`], over the bar.
pub fn classic_scroll_arrows(ui: &Ui, area: Rect) {
    let track = Rect::from_min_max(
        Pos2::new(area.right() - 15.0, area.top()),
        area.right_bottom(),
    );
    let p = ui.painter();
    let c = track.center().x;
    let arrow = Color32::from_rgb(0x3a, 0x38, 0x35);
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(c - 4.5, track.top() + 10.0),
            Pos2::new(c + 4.5, track.top() + 10.0),
            Pos2::new(c, track.top() + 5.0),
        ],
        arrow,
        egui::Stroke::NONE,
    ));
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(c - 4.5, track.bottom() - 10.0),
            Pos2::new(c + 4.5, track.bottom() - 10.0),
            Pos2::new(c, track.bottom() - 5.0),
        ],
        arrow,
        egui::Stroke::NONE,
    ));
}

/// `scroll.show_viewport(..)` with the classic bar over `area`, its track and arrows drawn only
/// while there is something to scroll (known from the previous frame, as egui itself knows it).
pub fn classic_scroll_area<R>(
    ui: &mut Ui,
    area: Rect,
    scroll: egui::ScrollArea,
    body: impl FnOnce(&mut Ui, Rect) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    let id = ui.scope_id().with("classic-scroll-overflow");
    let over = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if over {
        classic_scroll_bar(ui, area);
    } else {
        let s = &mut ui.spacing_mut().scroll;
        s.bar_width = 15.0;
        s.bar_inner_margin = 0.0;
        s.bar_outer_margin = 0.0;
    }
    let out = scroll.show_viewport(ui, body);
    let now = out.content_size.y > out.inner_rect.height() + 0.5;
    if now {
        classic_scroll_arrows(ui, area);
    }
    if now != over {
        ui.data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_repaint();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), vec2(400.0, 600.0))
    }

    #[test]
    fn the_picker_prefers_above_and_right_aligns() {
        // An anchor in the lower half: above it, right edge aligned with the anchor's.
        let anchor = Rect::from_min_size(Pos2::new(440.0, 580.0), vec2(40.0, 30.0));
        let p = place_in_panel(anchor, vec2(200.0, 150.0), panel(), true);
        assert_eq!(p.y, 580.0 - 150.0 - POP_GAP);
        assert_eq!(p.x, 480.0 - 200.0);
    }

    #[test]
    fn the_picker_goes_below_when_there_is_no_room_above_and_clamps_inside_the_panel() {
        let anchor = Rect::from_min_size(Pos2::new(110.0, 70.0), vec2(20.0, 20.0));
        let p = place_in_panel(anchor, vec2(200.0, 150.0), panel(), true);
        assert_eq!(p.y, 90.0 + POP_GAP, "below: above would leave the panel");
        assert_eq!(p.x, 100.0 + POP_EDGE, "clamped to the left edge");
        // Far too tall for either side: clamped 6 px inside the panel.
        let tall = place_in_panel(anchor, vec2(200.0, 700.0), panel(), true);
        assert_eq!(tall.y, 50.0 + POP_EDGE);
    }

    #[test]
    fn the_menu_prefers_below_and_flips_when_it_does_not_fit() {
        let near_top = Rect::from_min_size(Pos2::new(440.0, 100.0), vec2(26.0, 22.0));
        let p = place_in_panel(near_top, vec2(200.0, 200.0), panel(), false);
        assert_eq!(p.y, 122.0 + POP_GAP);
        let near_bottom = Rect::from_min_size(Pos2::new(440.0, 560.0), vec2(26.0, 22.0));
        let p = place_in_panel(near_bottom, vec2(200.0, 200.0), panel(), false);
        assert_eq!(p.y, 560.0 - 200.0 - POP_GAP);
    }
}
