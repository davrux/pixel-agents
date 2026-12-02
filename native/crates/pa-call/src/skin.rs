//! Painting the call window the way `conference/ConferenceUI.ts` styles it. Its controls are not
//! the shared `.pa-*` classes: a fixed-size box with a centred icon over a centred label, a tab,
//! a card. Their geometry is read off `native/scripts/ui-compare.sh` pictures of the original
//! (1 rem = 20 px), so every box here is laid out by rectangle rather than by egui's flow.
//!
//! Text is shaped by pa-text through the kit's [`TextHost`] (emoji, any script), and each painted
//! string names itself to AccessKit with its logical text.

use std::hash::Hash;
use std::sync::Arc;

use egui::{
    Color32, CornerRadius, CursorIcon, Painter, Pos2, Rect, Response, Role, Sense, Shadow, Stroke,
    StrokeKind, Ui, WidgetInfo, vec2,
};
use pa_kit::TextHost;
use pa_kit::tokens::*;
use pa_text::{Align, Layout, RichText, Span, SpanStyle};

/// `#2c2a28`, the hairline under the head and over the bar.
pub(crate) const HAIRLINE: Color32 = Color32::from_rgb(0x2c, 0x2a, 0x28);
/// `#2e2b28`, the hover fill of a plain control.
pub(crate) const HOVER: Color32 = Color32::from_rgb(0x2e, 0x2b, 0x28);
/// `#37342f`, the hover fill of a card (a reaction, a filter, a tab that is on).
pub(crate) const CARD_HOVER: Color32 = Color32::from_rgb(0x37, 0x34, 0x2f);
/// `#e2585a`, the lit ring of a speaking tile and of a shared screen.
pub(crate) const RING: Color32 = Color32::from_rgb(0xe2, 0x58, 0x5a);
/// `#d7d9da`, the initials of the placeholder and the close glyph.
pub(crate) const SOFT: Color32 = Color32::from_rgb(0xd7, 0xd9, 0xda);
/// `#f2a1a1`, a notice that something failed (the status line).
pub(crate) const ERROR: Color32 = Color32::from_rgb(0xf2, 0xa1, 0xa1);
/// `#f1d0d6`, text on the leave button.
pub(crate) const LEAVE_TEXT: Color32 = Color32::from_rgb(0xf1, 0xd0, 0xd6);

fn rich(s: &str, bold: bool) -> RichText {
    if bold {
        RichText {
            spans: vec![Span {
                text: s.to_owned(),
                style: SpanStyle {
                    bold: true,
                    ..SpanStyle::default()
                },
            }],
        }
    } else {
        RichText::plain(s)
    }
}

/// One line of `s`: `line` is the CSS line box (0 = the type size, which is the font's own).
pub(crate) fn lay(
    ui: &Ui,
    s: &str,
    size: f32,
    line: f32,
    color: Color32,
    bold: bool,
) -> Arc<Layout> {
    TextHost::of(ui.ctx()).layout(
        ui.ctx(),
        &rich(s, bold),
        size,
        if line > 0.0 { line } else { size },
        color,
        None,
        Align::Start,
    )
}

/// Width of one line of `s`.
pub(crate) fn text_w(ui: &Ui, s: &str, size: f32, bold: bool) -> f32 {
    lay(ui, s, size, 0.0, TEXT, bold).size().0
}

/// Gives a painted string its AccessKit name (`logical`), over `rect`.
pub(crate) fn name_node(ui: &Ui, rect: Rect, logical: &str) {
    let id = ui.scope_id().with((
        "pa-call/text",
        logical,
        rect.min.x as i32,
        rect.min.y as i32,
    ));
    let r = ui.interact(rect, id, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, logical));
}

/// Paints `s` with the top-left of its line box at `pos`; returns the box.
#[allow(clippy::too_many_arguments)]
pub(crate) fn text(
    ui: &Ui,
    pos: Pos2,
    s: &str,
    size: f32,
    line: f32,
    color: Color32,
    bold: bool,
) -> Rect {
    let l = lay(ui, s, size, line, color, bold);
    let (w, h) = l.size();
    TextHost::of(ui.ctx()).paint(ui.painter(), pos, &l, None);
    let r = Rect::from_min_size(pos, vec2(w, h));
    name_node(ui, r, s);
    r
}

/// Paints `s` centred in `rect` (both ways).
pub(crate) fn text_centered(ui: &Ui, rect: Rect, s: &str, size: f32, color: Color32) -> Rect {
    let (w, h) = lay(ui, s, size, 0.0, color, false).size();
    text(
        ui,
        rect.center() - vec2(w / 2.0, h / 2.0),
        s,
        size,
        0.0,
        color,
        false,
    )
}

/// The same, with a hard shadow all round (`text-shadow:0 0 3px #000, 0 0 3px #000`), for a name
/// over a picture.
pub(crate) fn text_shadowed(
    ui: &Ui,
    pos: Pos2,
    s: &str,
    size: f32,
    line: f32,
    color: Color32,
) -> Rect {
    let host = TextHost::of(ui.ctx());
    let shade = lay(ui, s, size, line, Color32::from_black_alpha(190), false);
    for d in [
        vec2(-1.0, 0.0),
        vec2(1.0, 0.0),
        vec2(0.0, -1.0),
        vec2(0.0, 1.0),
    ] {
        host.paint(ui.painter(), pos + d, &shade, None);
    }
    text(ui, pos, s, size, line, color, false)
}

/// Paints `display` with `spacing` extra px after every letter (`letter-spacing`), naming the
/// whole `logical` string; returns the box.
pub(crate) fn text_spaced(
    ui: &Ui,
    pos: Pos2,
    display: &str,
    logical: &str,
    size: f32,
    color: Color32,
    spacing: f32,
) -> Rect {
    let host = TextHost::of(ui.ctx());
    let mut x = pos.x;
    let mut h = size;
    for ch in display.chars() {
        let s = ch.to_string();
        let l = lay(ui, &s, size, 0.0, color, false);
        let (w, lh) = l.size();
        host.paint(ui.painter(), Pos2::new(x, pos.y), &l, None);
        x += w + spacing;
        h = h.max(lh);
    }
    let r = Rect::from_min_max(pos, Pos2::new(x, pos.y + h));
    name_node(ui, r, logical);
    r
}

/// A bordered box with the inset bevel `inset 0 2px 0 <top>, inset 0 -3px 0 <bottom>`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bevel(
    p: &Painter,
    rect: Rect,
    radius: f32,
    fill: Color32,
    border: Color32,
    top: Color32,
    bottom: Color32,
) {
    p.rect(
        rect,
        CornerRadius::from(radius),
        fill,
        Stroke::new(BORDER_WIDTH, border),
        StrokeKind::Inside,
    );
    let inner = rect.shrink(BORDER_WIDTH);
    // The strips stop short of the rounded corners, as the CSS inset shadow's curve does.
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

/// The plain control box: `#0a0908` border, the grey bevel.
pub(crate) fn control(p: &Painter, rect: Rect, radius: f32, fill: Color32) {
    bevel(p, rect, radius, fill, BORDER, BEVEL_TOP, BEVEL_BOTTOM);
}

/// `.on`: the primary red with its own bevel.
pub(crate) fn control_on(p: &Painter, rect: Rect, radius: f32) {
    bevel(
        p,
        rect,
        radius,
        PRIMARY,
        BORDER,
        PRIMARY_TOP,
        PRIMARY_BOTTOM,
    );
}

/// A popover or toast: the surface, the 2 px border, the panel bevel and `0 12px 28px
/// rgba(0,0,0,.55)` under it.
pub(crate) fn panel_box(p: &Painter, rect: Rect, radius: f32) {
    p.add(
        Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(140),
        }
        .as_shape(rect, CornerRadius::from(radius)),
    );
    bevel(
        p,
        rect,
        radius,
        SURFACE,
        BORDER,
        PANEL_BEVEL_TOP,
        PANEL_BEVEL_BOTTOM,
    );
}

/// `opacity: a` over `backdrop`, for a control that is already painted (colour emoji cannot be
/// tinted, so the control is veiled instead).
pub(crate) fn veil(p: &Painter, rect: Rect, radius: f32, backdrop: Color32, a: f32) {
    p.rect_filled(
        rect,
        CornerRadius::from(radius),
        backdrop.gamma_multiply(1.0 - a),
    );
}

/// A hit area: a button named `name` to AccessKit, with the pointing hand.
pub(crate) fn hit(
    ui: &Ui,
    rect: Rect,
    salt: impl Hash + std::fmt::Debug,
    name: &str,
    enabled: bool,
) -> Response {
    let id = ui.scope_id().with(("pa-call/hit", salt));
    let r = ui.interact(
        rect,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if enabled && r.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    r
}

/// Paints `s` without naming it (text inside a control, which the control's own name covers).
pub(crate) fn ink(ui: &Ui, pos: Pos2, s: &str, size: f32, line: f32, color: Color32) -> Rect {
    let l = lay(ui, s, size, line, color, false);
    let (w, h) = l.size();
    TextHost::of(ui.ctx()).paint(ui.painter(), pos, &l, None);
    Rect::from_min_size(pos, vec2(w, h))
}

/// [`ink`] cut off at `rect` (`overflow:hidden; text-overflow:ellipsis` without the dots).
pub(crate) fn ink_clipped(ui: &Ui, rect: Rect, s: &str, size: f32, line: f32, color: Color32) {
    let p = ui.painter().with_clip_rect(rect.expand2(vec2(0.0, 2.0)));
    let l = lay(ui, s, size, line, color, false);
    TextHost::of(ui.ctx()).paint(&p, rect.min, &l, None);
}

/// [`text_centered`] without a name.
pub(crate) fn text_centered_ink(ui: &Ui, rect: Rect, s: &str, size: f32, color: Color32) {
    let (w, h) = lay(ui, s, size, 0.0, color, false).size();
    ink(
        ui,
        rect.center() - vec2(w / 2.0, h / 2.0),
        s,
        size,
        0.0,
        color,
    );
}

/// A string a user or a server wrote (a room's name), through pa-text's selectable text.
pub(crate) fn put_user(
    ui: &mut Ui,
    rect: Rect,
    s: &str,
    size: f32,
    line: f32,
    color: Color32,
    bold: bool,
) {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        let mut sink: Vec<pa_kit::KitIntent> = Vec::new();
        let o = pa_kit::UserTextOpts {
            size,
            line_height: line,
            color,
            wrap: false,
            selectable: false,
            ..pa_kit::UserTextOpts::default()
        };
        pa_kit::user_text_ext(ui, &rich(s, bold), &o, &mut sink);
    });
}
