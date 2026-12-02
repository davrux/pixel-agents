//! Small widgets of the panel shell, in the house look (CLAUDE.md tokens). Code-written strings go
//! through `house_label`; everything a server or a user wrote goes through `user_text_ext`.

use egui::{
    Color32, CursorIcon, Frame, Margin, Pos2, Rect, Response, Role, Sense, Stroke, TextureId, Ui,
    UiBuilder, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{
    ButtonKind, ERROR_TEXT, HOVER_FILL, KitIntent, RichText, SEPARATOR, TextHost, UserTextOpts,
    btn, house_paragraph, icon_btn, user_text_ext,
};
use pa_matrix_model::compat::avatar::{avatar_tint, initials_of};
use pa_text::Align as TAlign;

/// The window width below which the panel is compact (23 rem, MATRIX-98).
pub const COMPACT_BELOW: f32 = 23.0 * REM;

/// MATRIX-98.
pub fn is_compact(width: f32) -> bool {
    width < COMPACT_BELOW
}

/// `#rrggbb` to a colour (the avatar tints).
pub fn hex(s: &str) -> Color32 {
    let n = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0x81_85_86);
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

/// Remote text, one block, `dir=auto`.
pub fn remote(
    ui: &mut Ui,
    s: &str,
    size: f32,
    color: Color32,
    wrap: bool,
    out: &mut Vec<KitIntent>,
) -> Response {
    user_text_ext(
        ui,
        &RichText::plain(s),
        &UserTextOpts {
            size,
            color,
            wrap,
            selectable: false,
            ..UserTextOpts::default()
        },
        out,
    )
}

/// Remote text clipped to the available width on one line (a name in a row).
pub fn remote_clipped(ui: &mut Ui, s: &str, size: f32, color: Color32, width: f32) -> Response {
    let rect = Rect::from_min_size(ui.cursor().min, vec2(width.max(8.0), size * 1.5));
    let mut sink = Vec::new();
    let resp = ui
        .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            remote(ui, s, size, color, false, &mut sink)
        })
        .inner;
    ui.advance_cursor_after_rect(
        resp.rect
            .union(Rect::from_min_size(rect.min, vec2(width, 0.0))),
    );
    resp
}

/// A group heading (`.grouplbl`): 14.4 px, letter-spaced, upper case, `margin:0.7rem 0.15rem
/// 0.25rem`.
pub fn grouplbl(ui: &mut Ui, text: &str, dim: bool) {
    grouplbl_colored(ui, text, if dim { DIM.gamma_multiply(0.7) } else { DIM });
}

/// [`grouplbl`] in another colour (the invitations' heading is the highlight yellow).
pub fn grouplbl_colored(ui: &mut Ui, text: &str, color: Color32) {
    ui.add_space(14.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 15.0), Sense::hover());
    crate::look::paint_caption(ui, rect.min + vec2(3.0, 0.0), text, 14.4, color);
    ui.add_space(5.0);
}

/// `.mx-notice`: a bevelled note (`No rooms yet.`), 0.85 rem on the inset fill.
pub fn notice(ui: &mut Ui, text: &str) {
    let w = ui.available_width();
    let inner_w = w - 2.0 * (12.0 + BORDER_WIDTH);
    let host = TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(text),
        17.0,
        17.0,
        MUTED,
        Some(inner_w),
        TAlign::Start,
    );
    let h = layout.size().1.ceil() + 20.0 + 2.0 * BORDER_WIDTH;
    let r = Rect::from_min_size(ui.cursor().min, vec2(w, h));
    let resp = ui.allocate_rect(r, Sense::hover());
    crate::look::notice_box(ui.painter(), r, INSET, BEVEL_TOP, BEVEL_BOTTOM);
    host.paint(
        ui.painter(),
        r.min + vec2(BORDER_WIDTH + 12.0, BORDER_WIDTH + 10.0),
        &layout,
        None,
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// A `.pa-b` of a size the layout dictates (`flex:1`, `width:100%`): the bevel in the colours of its
/// kind and the label centred in `font`. Returns the response; the accessible name is the label.
pub fn bevel_button(
    ui: &mut Ui,
    rect: Rect,
    label: &str,
    kind: ButtonKind,
    font: f32,
    enabled: bool,
) -> Response {
    let resp = ui.interact(
        rect,
        ui.scope_id()
            .with(("mx-bevel-btn", label, rect.min.x as i32, rect.min.y as i32)),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let hovered = resp.hovered() && enabled;
    let (fill, top, bottom, text) = match kind {
        ButtonKind::Normal => (
            if hovered { HOVER_FILL } else { INSET },
            BEVEL_TOP,
            BEVEL_BOTTOM,
            TEXT,
        ),
        ButtonKind::Primary => (
            if hovered {
                pa_kit::PRIMARY_HOVER
            } else {
                PRIMARY
            },
            PRIMARY_TOP,
            PRIMARY_BOTTOM,
            Color32::WHITE,
        ),
        ButtonKind::Danger => (DANGER, DANGER_TOP, DANGER_BOTTOM, pa_kit::DANGER_TEXT),
    };
    let fade = if enabled { 1.0 } else { 0.5 };
    pa_kit::bevel_colored(
        ui.painter(),
        rect,
        0.35 * REM,
        fill.gamma_multiply(fade),
        top.gamma_multiply(fade),
        bottom.gamma_multiply(fade),
    );
    let w = crate::look::text_w(ui, label, font, false);
    crate::look::paint_text(
        ui,
        Pos2::new(rect.center().x - w / 2.0, rect.center().y - font / 2.0),
        label,
        font,
        text.gamma_multiply(fade),
        false,
    );
    resp
}

/// A muted wrapped line.
pub fn muted(ui: &mut Ui, text: &str) {
    house_paragraph(ui, text, 17.0, MUTED);
    ui.add_space(4.0);
}

/// A hint under a field (`.mx-hint`).
pub fn hint(ui: &mut Ui, text: &str) {
    house_paragraph(ui, text, 16.0, DIM);
    ui.add_space(6.0);
}

/// An error line (`.mx-err`), announced as an alert.
pub fn error_line(ui: &mut Ui, text: &str) {
    let mut sink = Vec::new();
    let r = user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size: 17.0,
            color: ERROR_TEXT,
            selectable: true,
            ..UserTextOpts::default()
        },
        &mut sink,
    );
    r.widget_info(|| WidgetInfo::labeled(Role::Alert, true, text));
    ui.add_space(4.0);
}

/// A text link (`.mx-link`): `Retry`.
pub fn link(ui: &mut Ui, text: &str) -> Response {
    let host = TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(text),
        17.0,
        0.0,
        LINK,
        None,
        TAlign::Start,
    );
    let (w, h) = layout.size();
    let (rect, resp) = ui.allocate_exact_size(vec2(w.ceil() + 8.0, h.ceil() + 8.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let at = Pos2::new(rect.left() + 4.0, rect.center().y - h / 2.0);
    host.paint(ui.painter(), at, &layout, resp.hovered().then_some(TEXT));
    ui.painter().hline(
        at.x..=at.x + w,
        at.y + h.ceil() - 1.0,
        Stroke::new(1.0, LINK),
    );
    resp
}

/// `◀` with the name `name` and the same tooltip.
pub fn back_button(ui: &mut Ui, name: &str) -> bool {
    let r = btn(ui, "\u{25c0}", ButtonKind::Normal, false);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    r.on_hover_text(name).clicked()
}

/// A header button whose accessible name may differ from its tooltip.
pub fn tool_btn(
    ui: &mut Ui,
    glyph: &str,
    name: &str,
    tooltip: &str,
    on: bool,
    enabled: bool,
) -> Response {
    let r = ui
        .add_enabled_ui(enabled, |ui| {
            let mut look_ui = icon_btn(ui, glyph, "", on);
            look_ui = look_ui.on_hover_text(tooltip);
            look_ui
        })
        .inner;
    r.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::Button, enabled, name);
        i.selected = Some(on);
        i
    });
    r
}

/// Paints the avatar square into `rect` (`.mx-av`): the deep inset, the 2 px border, the ring of
/// the identity's tint inside it, then the picture over the initials. `font` is the initials' size
/// (they are `font-weight:600`).
pub fn avatar_box(
    ui: &Ui,
    rect: Rect,
    radius: f32,
    font: f32,
    seed: &str,
    label: &str,
    texture: Option<TextureId>,
) {
    avatar_box_ex(ui, rect, radius, font, false, seed, label, texture);
}

/// Advance of an upper-case letter or a digit in Arial Bold, em fractions: the face a browser
/// sets the initials of an avatar that sits inside a `<button>` in (a button does not inherit the
/// page's font family), which is what the rail, the strip and the room header are.
fn arial_bold_advance(c: char) -> f32 {
    match c {
        'A' | 'B' | 'C' | 'D' | 'H' | 'K' | 'N' | 'R' | 'U' => 0.722,
        'E' | 'P' | 'S' | 'V' | 'X' | 'Y' => 0.667,
        'F' | 'L' | 'T' | 'Z' | '?' => 0.611,
        'G' | 'O' | 'Q' => 0.778,
        'I' => 0.278,
        'J' => 0.556,
        'M' => 0.833,
        'W' => 0.944,
        '0'..='9' => 0.556,
        _ => 0.6,
    }
}

/// Initials of an avatar in a button, at the CSS size `css`. FS Pixel Sans is the only face here;
/// its capitals are 7 px tall at 16 px where Arial's are 11.5, so the letters are set at 1.65 times
/// the size, bold, each one centred in the slot Arial would give it.
pub(crate) fn paint_button_initials(ui: &Ui, rect: Rect, initials: &str, css: f32, color: Color32) {
    let size = (css * 1.65).round();
    let total: f32 = initials.chars().map(|c| arial_bold_advance(c) * css).sum();
    let mut x = rect.center().x - total / 2.0;
    for c in initials.chars() {
        let slot = arial_bold_advance(c) * css;
        let s = c.to_string();
        let w = crate::look::text_w(ui, &s, size, true);
        crate::look::paint_text_on(
            ui.ctx(),
            ui.painter(),
            Pos2::new(
                (x + (slot - w) / 2.0).round(),
                (rect.center().y - size / 2.0 + AV_DY * size).round(),
            ),
            &s,
            size,
            color,
            true,
        );
        x += slot;
    }
}

/// Vertical trim of the capitals inside a line box, as a fraction of the size.
const AV_DY: f32 = -0.155;

/// [`avatar_box`]; `button` sets the initials the way a browser does inside a `<button>`.
#[allow(clippy::too_many_arguments)]
pub fn avatar_box_ex(
    ui: &Ui,
    rect: Rect,
    radius: f32,
    font: f32,
    button: bool,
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
        Stroke::new(BORDER_WIDTH, BORDER),
        egui::StrokeKind::Inside,
    );
    p.rect_stroke(
        rect.shrink(BORDER_WIDTH),
        (radius - 1.0).max(2.0),
        Stroke::new(2.0, hex(avatar_tint(seed))),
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
            let initials = initials_of(label);
            if button {
                paint_button_initials(ui, rect, &initials, font, TEXT);
                return;
            }
            // `.mx-av{font-weight:600}`.
            let w = crate::look::text_w(ui, &initials, font, true);
            crate::look::paint_text(
                ui,
                rect.center() - vec2(w / 2.0, font / 2.0),
                &initials,
                font,
                TEXT,
                true,
            );
        }
    }
}

/// [`avatar_box`] at the size of the list rows' (`.mx-av`: 2.1 rem, radius 0.35 rem, 0.8 rem
/// initials) scaled to `side`.
pub fn paint_avatar(ui: &Ui, rect: Rect, seed: &str, label: &str, texture: Option<TextureId>) {
    let side = rect.width();
    avatar_box(
        ui,
        rect,
        0.35 * REM,
        (side * 0.35).round().max(9.0),
        seed,
        label,
        texture,
    );
}

/// A square avatar: initials over a per-identity tint, the picture over them once it loaded
/// (`mkAvatar`). The tooltip and accessible name are `label`.
pub fn avatar(
    ui: &mut Ui,
    side: f32,
    seed: &str,
    label: &str,
    texture: Option<TextureId>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    paint_avatar(ui, rect, seed, label, texture);
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, label));
    resp.on_hover_text(label)
}

/// One list row (`.pa-list-row`): rule below, `here` and hover fills. `clickable` rows sense
/// clicks and take focus; an invitation row is neither (only its buttons are).
pub fn list_row<R>(
    ui: &mut Ui,
    clickable: bool,
    here: bool,
    body: impl FnOnce(&mut Ui) -> R,
) -> (Response, R) {
    let idx = ui.painter().add(egui::Shape::Noop);
    let width = ui.available_width();
    let sense = if clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let out = ui.scope_builder(UiBuilder::new().sense(sense), |ui| {
        ui.set_width(width);
        Frame::new()
            .inner_margin(Margin::symmetric(3, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.x = 0.55 * REM;
                ui.horizontal(|ui| {
                    ui.set_min_height(1.0);
                    body(ui)
                })
                .inner
            })
            .inner
    });
    let rect = out.response.rect;
    let fill = if here {
        INSET
    } else if clickable && out.response.hovered() {
        HOVER_FILL.gamma_multiply(0.6)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .set(idx, egui::Shape::rect_filled(rect, 0.0, fill));
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.left(), rect.bottom() - 1.0),
            rect.right_bottom(),
        ),
        0.0,
        SEPARATOR,
    );
    if clickable && out.response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    (out.response, out.inner)
}

/// The unread badge: red, yellow for a highlight; the accessible name is `<n> unread`.
pub fn badge(ui: &mut Ui, unread: u32, highlight: bool) {
    let text = unread.to_string();
    let host = TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(&text),
        15.0,
        0.0,
        if highlight {
            Color32::BLACK
        } else {
            Color32::WHITE
        },
        None,
        TAlign::Start,
    );
    let (w, h) = layout.size();
    let size = vec2((w + 14.0).max(22.0), (h + 4.0).max(20.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(
        rect,
        size.y / 2.0,
        if highlight { HIGHLIGHT } else { PRIMARY },
    );
    host.paint(
        ui.painter(),
        rect.center() - vec2(w / 2.0, h / 2.0),
        &layout,
        None,
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, crate::texts::unread_name(unread)));
}

/// A checkbox row whose label is part of the hit target (`.mx-chk`): the label is a flex row of
/// `0.9 rem` text (line box 1.4, so 25.2 px) with `margin:0.2rem 0`, the input is 0.95 rem wide
/// with the browser's own `4px 3px 3px` margin, then a 0.5 rem gap. A box is white with a grey
/// rim, or the primary red with a white tick; a disabled row sits at 45 % (`.mx-chk.off`). Returns
/// the new value when toggled.
pub fn check_row(ui: &mut Ui, label: &str, value: bool, enabled: bool) -> Option<bool> {
    const LINE: f32 = 25.2;
    const MARGIN: f32 = 4.0;
    const SIDE: f32 = 19.0;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (outer, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), LINE + 2.0 * MARGIN), sense);
    resp.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::CheckBox, enabled, label);
        i.selected = Some(value);
        i
    });
    let row = Rect::from_min_size(outer.min + vec2(0.0, MARGIN), vec2(outer.width(), LINE));
    let fade = if enabled { 1.0 } else { 0.45 };
    let b = Rect::from_min_size(
        Pos2::new(row.left() + 4.0, row.center().y - SIDE / 2.0),
        vec2(SIDE, SIDE),
    );
    let p = ui.painter();
    if value {
        p.rect_filled(b, 3.0, PRIMARY.gamma_multiply(fade));
        let tick = Stroke::new(3.0, Color32::WHITE.gamma_multiply(fade));
        let (l, t) = (b.left(), b.top());
        let at = |x: f32, y: f32| Pos2::new(l + x * SIDE, t + y * SIDE);
        p.line_segment([at(0.19, 0.56), at(0.39, 0.76)], tick);
        p.line_segment([at(0.39, 0.76), at(0.78, 0.24)], tick);
    } else {
        p.rect(
            b,
            3.0,
            Color32::WHITE.gamma_multiply(fade),
            Stroke::new(
                1.0,
                Color32::from_rgb(0x76, 0x76, 0x76).gamma_multiply(fade),
            ),
            egui::StrokeKind::Inside,
        );
    }
    crate::look::paint_glyph(
        ui,
        Pos2::new(
            b.right() + 3.0 + 10.0,
            (row.top() + (LINE - 18.0) / 2.0).floor(),
        ),
        label,
        18.0,
        TEXT.gamma_multiply(fade),
    );
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    (resp.clicked() && enabled).then_some(!value)
}

/// A wrapped paragraph whose line box is its type size (the browser's, for this font), in `color`.
pub fn para(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    para_lh(ui, text, size, size, color);
}

/// [`para`] on a taller line (a line holding a glyph from the fallback font is taller than the
/// text face's own).
pub fn para_lh(ui: &mut Ui, text: &str, size: f32, line_height: f32, color: Color32) {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size,
            line_height,
            color,
            wrap: true,
            selectable: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    );
}

/// The `.pa-b` that is the only thing in a form's first row (`◀`, no title): a flex item of the
/// section column, so it stretches over its whole width. 43 px (4 px border, 0.4 rem padding and
/// the arrow's fallback-font line). Returns true when pressed.
pub fn back_bar(ui: &mut Ui, name: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 43.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    paint_back(ui, rect, resp.hovered());
    resp.on_hover_text(name).clicked()
}

/// A `.pa-b` holding `◀` over `rect`.
pub fn paint_back(ui: &Ui, rect: Rect, hovered: bool) {
    pa_kit::bevel(
        ui.painter(),
        rect,
        0.35 * REM,
        if hovered { HOVER_FILL } else { INSET },
    );
    paint_arrow_left(ui, rect, TEXT);
}

/// The `◀` of a button over `rect`. It is drawn rather than set: the fallback font the browser
/// takes it from has a 9.5 x 10 px triangle at 17 px, and none of the bundled fonts has the same.
pub fn paint_arrow_left(ui: &Ui, rect: Rect, color: Color32) {
    let c = rect.center();
    let top = (c.y + 1.25 - 5.0).round();
    let cx = c.x.round();
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(cx + 4.75, top),
            Pos2::new(cx + 4.75, top + 10.0),
            Pos2::new(cx - 4.75, top + 5.0),
        ],
        color,
        Stroke::NONE,
    ));
}

/// Paints `text` through pa-text (egui's own font path has no emoji) with its anchor point at
/// `at`: `h` and `v` are 0.0 (left/top), 0.5 (centre) or 1.0 (right/bottom).
pub fn paint_glyph(ui: &Ui, at: Pos2, h: f32, v: f32, text: &str, size: f32, color: Color32) {
    let host = TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(text),
        size,
        0.0,
        color,
        None,
        TAlign::Start,
    );
    let (w, hgt) = layout.size();
    host.paint(ui.painter(), at - vec2(w * h, hgt * v), &layout, None);
}

/// The pictogram in front of a page title.
#[derive(Clone, Copy)]
pub enum TitleIcon {
    /// ℹ️.
    Info,
    /// 🧵.
    Thread,
}

impl TitleIcon {
    /// The emoji as text (the page title's accessible name starts with it).
    pub fn glyph(self) -> &'static str {
        match self {
            TitleIcon::Info => "\u{2139}\u{fe0f}",
            TitleIcon::Thread => "\u{1f9f5}",
        }
    }
}

/// Paints the colour emoji of `icon` with its left edge at `at.x` and centred on `at.y`; returns
/// how far the title moves right (the emoji's advance and the space after it).
pub fn paint_title_icon(ui: &Ui, at: Pos2, icon: TitleIcon) -> f32 {
    match icon {
        TitleIcon::Info => {
            paint_info_emoji(
                ui,
                Rect::from_center_size(at + vec2(10.0, 1.0), vec2(19.0, 20.0)),
            );
            26.0
        }
        TitleIcon::Thread => {
            crate::look::paint_text(
                ui,
                Pos2::new(at.x, at.y - 10.0),
                "\u{1f9f5}",
                20.0,
                TEXT,
                false,
            );
            crate::look::text_w(ui, "\u{1f9f5} ", 20.0, false)
        }
    }
}

/// ℹ️ in the colour-emoji face: a blue-grey square with a white i. None of the bundled colour
/// fonts draws it as the browser's does, so it is drawn.
pub fn paint_info_emoji(ui: &Ui, sq: Rect) {
    let p = ui.painter();
    p.rect_filled(sq, 1.5, Color32::from_rgb(0x8a, 0xae, 0xc0));
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(sq.left(), sq.bottom() - sq.height() * 0.1),
            sq.max,
        ),
        1.0,
        Color32::from_rgb(0x5f, 0x84, 0x97),
    );
    p.rect_filled(
        Rect::from_min_size(sq.min + vec2(1.0, 1.0), vec2(sq.width() / 3.0, 2.0)),
        0.0,
        Color32::from_rgb(0xa0, 0xc4, 0xd6),
    );
    let k = sq.height() / 19.0;
    let mid = sq.center().x;
    let white = Color32::WHITE;
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(mid - 2.0 * k, sq.top() + 2.0 * k),
            vec2(4.0 * k, 3.0 * k),
        ),
        0.0,
        white,
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(mid - 2.0 * k, sq.top() + 7.0 * k),
            vec2(4.0 * k, 9.0 * k),
        ),
        0.0,
        white,
    );
}

/// 🖼 as the text face sets it: a white frame with a hill and a sun in it, in `color`, centred on
/// `c`, `k` times the size it has in a 17 px button.
pub fn paint_frame_icon(ui: &Ui, c: Pos2, color: Color32, k: f32) {
    let f = Rect::from_center_size(c, vec2(17.0, 13.0) * k);
    let p = ui.painter();
    p.rect_stroke(
        f,
        0.0,
        Stroke::new(2.0 * k, color),
        egui::StrokeKind::Inside,
    );
    let inner = f.shrink(2.0 * k);
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + 6.0 * k, inner.bottom() - 4.0 * k),
            inner.max,
        ),
        0.0,
        color,
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(inner.left() + 2.0 * k, inner.top() + 2.0 * k),
            vec2(3.0, 2.0) * k,
        ),
        0.0,
        color,
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(inner.right() - 4.0 * k, inner.top() + k),
            vec2(2.0, 2.0) * k,
        ),
        0.0,
        color,
    );
}
