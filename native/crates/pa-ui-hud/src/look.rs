//! Small helpers shared by the HUD's widgets: house text for server strings, one-line ellipsis and
//! the bevelled boxes the CSS draws with `box-shadow: inset`.

use egui::epaint::RectShape;
use egui::{
    Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
    vec2,
};
use pa_kit::tokens::*;
use pa_kit::{TextHost, UserTextOpts, user_text_ext};
use pa_text::{Align, RichText};

/// A single line of server- or user-written text, not selectable, not wrapped.
pub fn text(ui: &mut Ui, s: &str, size: f32, color: Color32) -> Response {
    text_line(ui, s, size, size, color)
}

/// [`text`] in a line box of `line` px: the original's lines are as tall as their type, and a
/// symbol or emoji from another font does not make a row taller here.
pub fn text_line(ui: &mut Ui, s: &str, size: f32, line: f32, color: Color32) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(s),
        &UserTextOpts {
            size,
            line_height: line,
            color,
            wrap: false,
            selectable: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// A wrapped, non-selectable paragraph of text.
pub fn paragraph(ui: &mut Ui, s: &str, size: f32, color: Color32) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(s),
        &UserTextOpts {
            size,
            color,
            wrap: true,
            selectable: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// Paints `s` centred in `rect` as part of the widget that owns the rect: no label of its own,
/// so a button is one accessible node named by its owner.
pub fn paint_centered(ui: &Ui, rect: Rect, s: &str, size: f32, color: Color32) {
    let host = TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(s),
        size,
        0.0,
        color,
        None,
        Align::Start,
    );
    let (w, h) = layout.size();
    host.paint(
        ui.painter(),
        Pos2::new(rect.center().x - w / 2.0, rect.center().y - h / 2.0),
        &layout,
        None,
    );
}

/// The width a single line of `s` takes at `size`.
pub fn width_of(ui: &Ui, s: &str, size: f32) -> f32 {
    let host = TextHost::of(ui.ctx());
    host.layout(
        ui.ctx(),
        &RichText::plain(s),
        size,
        0.0,
        TEXT,
        None,
        Align::Start,
    )
    .size()
    .0
}

/// `text-overflow: ellipsis`: `s` cut on a character boundary and closed with `…` so it fits `max_w`.
pub fn ellipsize(ui: &Ui, s: &str, size: f32, max_w: f32) -> String {
    if width_of(ui, s, size) <= max_w {
        return s.to_owned();
    }
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cut = chars.get(mid).map_or(s.len(), |c| c.0);
        let cand = format!("{}\u{2026}", &s[..cut]);
        if width_of(ui, &cand, size) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let cut = chars.get(lo).map_or(s.len(), |c| c.0);
    format!("{}\u{2026}", &s[..cut])
}

/// The shapes of a bordered box with the control bevel: `border: 2px solid #0a0908` plus
/// `inset 0 2px 0 <top>, inset 0 -3px 0 <bottom>`.
pub fn bevel_shapes(
    rect: Rect,
    radius: f32,
    fill: Color32,
    top: Color32,
    bottom: Color32,
) -> Vec<Shape> {
    let mut v = vec![Shape::Rect(RectShape::new(
        rect,
        CornerRadius::from(radius),
        fill,
        Stroke::new(BORDER_WIDTH, BORDER),
        StrokeKind::Inside,
    ))];
    let inner = rect.shrink(BORDER_WIDTH);
    let inset = (radius - BORDER_WIDTH).max(0.0) * 0.55;
    let (x0, x1) = (inner.left() + inset, inner.right() - inset);
    if x1 > x0 {
        v.push(Shape::rect_filled(
            Rect::from_min_max(Pos2::new(x0, inner.top()), Pos2::new(x1, inner.top() + 2.0)),
            0.0,
            top,
        ));
        v.push(Shape::rect_filled(
            Rect::from_min_max(
                Pos2::new(x0, inner.bottom() - 3.0),
                Pos2::new(x1, inner.bottom()),
            ),
            0.0,
            bottom,
        ));
    }
    v
}

/// [`bevel_shapes`] painted now.
pub fn bevel_box(
    p: &Painter,
    rect: Rect,
    radius: f32,
    fill: Color32,
    top: Color32,
    bottom: Color32,
) {
    p.extend(bevel_shapes(rect, radius, fill, top, bottom));
}

/// How a small button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// `#242220` surface.
    Plain,
    /// "on" / primary red.
    On,
    /// Destructive.
    Danger,
    /// The HUD strip's pressed state (`#37342f`).
    Segment,
}

/// The small bevelled button of the race panel and the HUD strip: `label` is drawn, `name` is what
/// a screen reader says.
pub fn small_button(
    ui: &mut Ui,
    label: &str,
    name: &str,
    tone: Tone,
    enabled: bool,
    size: f32,
    pad: egui::Vec2,
) -> Response {
    let w = width_of(ui, label, size);
    let h = size * 1.25;
    let (rect, resp) = ui.allocate_exact_size(
        vec2(
            w.ceil() + 2.0 * pad.x + 2.0 * BORDER_WIDTH,
            h.ceil() + 2.0 * pad.y + 2.0 * BORDER_WIDTH,
        ),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let (fill, hover, txt, top, bottom) = match tone {
        Tone::Plain => (RAISED, SEGMENT_ON, TEXT, BEVEL_TOP, BEVEL_BOTTOM),
        Tone::On => (PRIMARY, PRIMARY, TEXT, PRIMARY_TOP, PRIMARY_BOTTOM),
        Tone::Danger => (DANGER, DANGER, TEXT, DANGER_TOP, DANGER_BOTTOM),
        Tone::Segment => (SEGMENT_ON, SEGMENT_ON, TEXT, BEVEL_TOP, BEVEL_BOTTOM),
    };
    if ui.is_rect_visible(rect) {
        let (fill, txt) = if !enabled {
            (SURFACE, DIM)
        } else if resp.hovered() {
            (hover, txt)
        } else {
            (fill, txt)
        };
        if resp.hovered() && enabled {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        bevel_box(ui.painter(), rect, 0.35 * REM, fill, top, bottom);
        paint_centered(ui, rect, label, size, txt);
    }
    resp
}

/// The side of a close button that is a `<button>` (the chat box, the online list): 1.7 rem by
/// its border box, where the `<div>` chip of a panel head is 1.7 rem plus its border.
pub const CLOSE_BUTTON: f32 = 1.7 * REM;

/// The `.pa-x` close button of the corner panels, `size` large (`height:auto` stretches it in the
/// chat row). The cross is drawn: FS Pixel Sans has no U+2715.
pub fn close_button(ui: &mut Ui, size: egui::Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close"));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let (fill, color) = if resp.hovered() {
        (pa_kit::HOVER_FILL, TEXT_BRIGHT)
    } else {
        (INSET, pa_kit::CLOSE_GLYPH)
    };
    bevel_box(
        ui.painter(),
        rect,
        0.35 * REM,
        fill,
        BEVEL_TOP,
        BEVEL_BOTTOM,
    );
    let c = rect.center() - vec2(0.0, 0.5);
    let r = 5.0;
    let stroke = Stroke::new(2.0, color);
    ui.painter()
        .line_segment([c + vec2(-r, -r), c + vec2(r, r)], stroke);
    ui.painter()
        .line_segment([c + vec2(-r, r), c + vec2(r, -r)], stroke);
    resp
}

/// The two inset bars of a translucent box that already has its fill and border:
/// `inset 0 2px 0 <top>, inset 0 -3px 0 <bottom>`, shortened at the rounded corners.
pub fn inset_bars(p: &Painter, rect: Rect, radius: f32, top: Color32, bottom: Color32) {
    let inner = rect.shrink(BORDER_WIDTH);
    let inset = (radius - BORDER_WIDTH).max(0.0) * 0.55;
    let (x0, x1) = (inner.left() + inset, inner.right() - inset);
    if x1 > x0 {
        p.rect_filled(
            Rect::from_min_max(Pos2::new(x0, inner.top()), Pos2::new(x1, inner.top() + 2.0)),
            0.0,
            top,
        );
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(x0, inner.bottom() - 3.0),
                Pos2::new(x1, inner.bottom()),
            ),
            0.0,
            bottom,
        );
    }
}
