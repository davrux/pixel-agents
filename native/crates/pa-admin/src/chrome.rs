//! The look of the admin page itself (`client/src/admin/main.ts`, its `STYLE` block). The page is a
//! stylesheet of its own, not the skin's `.pa-*` classes, and differs from them in ways that show:
//! a 1 px border where the skin has 2 px, `h2` and `th` in the synthetic bold a browser gives a font
//! that has only one weight, upper-case table heads with letter spacing, the browser's own tick box,
//! and tables whose rows are as tall as their tallest control. Everything here is that stylesheet;
//! the controls that ARE the skin (`.act` is `.pa-b`'s size and bevel) stay `pa-kit`'s.
//!
//! Sizes are the page's, in px at 1 rem = 20 px. A line is `size` tall because FS Pixel Sans has a
//! line box of one em; an emoji would make the original's line a few px taller, and that jitter is
//! not reproduced: each kind of row has one height.

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Layout, Pos2, Rect, Response, Role, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{KitIntent, RichText, TextHost, UserTextOpts, bevel_colored, user_text_ext};
use pa_text::{Align as TAlign, SpanStyle};

/// `--line`, the hairline between rows and around cards (`#0a0908`).
pub const LINE: Color32 = BORDER;
/// `.status-off` and the disabled `⛔` (`var(--danger)`, `#7c2634`).
pub const STATUS_OFF: Color32 = DANGER;
/// The toast's error colour and a disabled menu entry's (`#f0a6a2`).
pub const ERR: Color32 = Color32::from_rgb(0xf0, 0xa6, 0xa2);
/// `.quote-problems` (`#e2585a`).
pub const PROBLEM: Color32 = Color32::from_rgb(0xe2, 0x58, 0x5a);
/// `.warn` text (`#e6c48f`).
pub const WARN_TEXT: Color32 = Color32::from_rgb(0xe6, 0xc4, 0x8f);
/// `.lock` (`var(--accent2)`, `#3e7a30`).
pub const LOCK: Color32 = Color32::from_rgb(0x3e, 0x7a, 0x30);
/// A browser tick box that is ticked: Chromium's `accent-color: auto` blue (`#0075ff`).
const TICK_ON: Color32 = Color32::from_rgb(0x00, 0x75, 0xff);
/// An unticked one's border (`#767676`).
const TICK_BORDER: Color32 = Color32::from_rgb(0x76, 0x76, 0x76);

/// A radius in px for `CornerRadius`.
pub fn radius(px: f32) -> CornerRadius {
    CornerRadius::from(px)
}

/// One run of text: `size` px, a line box of `size`, no selection (the page's text is not selectable
/// in the way a chat is, and nothing here needs it).
pub fn text(ui: &mut Ui, s: &str, size: f32, color: Color32) -> Response {
    run(ui, RichText::plain(s), size, color, false)
}

/// [`text`] for a line made of runs (a bold value inside a hint).
pub fn rich(ui: &mut Ui, t: RichText, size: f32, color: Color32, wrap: bool) -> Response {
    run(ui, t, size, color, wrap)
}

/// [`text`] wrapped at the available width.
pub fn para(ui: &mut Ui, s: &str, size: f32, color: Color32) -> Response {
    run(ui, RichText::plain(s), size, color, true)
}

fn run(ui: &mut Ui, t: RichText, size: f32, color: Color32, wrap: bool) -> Response {
    let mut sink: Vec<KitIntent> = Vec::new();
    user_text_ext(
        ui,
        &t,
        &UserTextOpts {
            size,
            line_height: size,
            color,
            wrap,
            selectable: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// A bold run (`font-weight` above 400 on a font with one weight: the browser smears the glyphs).
pub fn bold() -> SpanStyle {
    SpanStyle {
        bold: true,
        ..SpanStyle::default()
    }
}

/// A run in the browser's monospace (`<code>`).
pub fn code() -> SpanStyle {
    SpanStyle {
        code: true,
        ..SpanStyle::default()
    }
}

/// Bold text in one line (`h2`, the brand).
pub fn heading(ui: &mut Ui, s: &str, size: f32, color: Color32) -> Response {
    let mut t = RichText::default();
    t.push(s, bold());
    run(ui, t, size, color, false)
}

/// `text-transform: uppercase; letter-spacing: <spacing>px` (a table head, a section title, a
/// field's label), optionally bold. egui has no letter spacing, so every glyph is placed on its own;
/// FS Pixel Sans has no kerning, so nothing is lost by it.
pub fn caps(
    ui: &mut Ui,
    s: &str,
    size: f32,
    color: Color32,
    spacing: f32,
    is_bold: bool,
) -> Response {
    let host = TextHost::of(ui.ctx());
    let upper = s.to_uppercase();
    let mut glyphs = Vec::new();
    let mut x = 0.0_f32;
    for ch in upper.chars() {
        let mut t = RichText::default();
        let style = if is_bold {
            bold()
        } else {
            SpanStyle::default()
        };
        t.push(ch.to_string(), style);
        let l = host.layout(ui.ctx(), &t, size, size, color, None, TAlign::Start);
        let (w, _) = l.size();
        glyphs.push((x, l));
        x += w + spacing;
    }
    let w = (x - spacing).max(0.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w.ceil(), size), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), s));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect.expand(2.0));
        for (gx, l) in &glyphs {
            host.paint(&painter, Pos2::new(rect.left() + gx, rect.top()), l, None);
        }
    }
    resp
}

/// The width a run of `size` px text takes (what a table sizes a column from).
pub fn text_width(ui: &Ui, s: &str, size: f32) -> f32 {
    let host = TextHost::of(ui.ctx());
    let l = host.layout(
        ui.ctx(),
        &RichText::plain(s),
        size,
        size,
        TEXT,
        None,
        TAlign::Start,
    );
    l.size().0.ceil()
}

// ---- boxes ------------------------------------------------------------------------------------

/// A box with a 1 px `--line` border (`.pa-adm-card`, `.table-block`, `.arcade-cabinet`, `.chk-list`).
pub fn hairline_box(painter: &egui::Painter, rect: Rect, radius_px: f32, fill: Color32) {
    painter.rect(
        rect,
        radius(radius_px),
        fill,
        Stroke::new(1.0, LINE),
        StrokeKind::Inside,
    );
}

/// The page's control box with its 2 px border and both bevels, in the colours of a kind of button.
pub fn bevel_fill(painter: &egui::Painter, rect: Rect, radius_px: f32, fill: Color32) {
    bevel_colored(painter, rect, radius_px, fill, BEVEL_TOP, BEVEL_BOTTOM);
}

/// `#pa-adm-head button`: 0.85 rem type, padding 0.5 by 0.8 rem, radius 0.45 rem, 41 px tall.
pub fn header_button(ui: &mut Ui, label: &str, name: &str) -> Response {
    const FONT: f32 = 17.0;
    let host = TextHost::of(ui.ctx());
    let l = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        FONT,
        FONT,
        TEXT,
        None,
        TAlign::Start,
    );
    let (tw, th) = l.size();
    let size = vec2(tw.ceil() + 32.0 + 4.0, FONT + 20.0 + 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() {
            pa_kit::HOVER_FILL
        } else {
            INSET
        };
        bevel_fill(ui.painter(), rect, 0.45 * REM, fill);
        host.paint(
            ui.painter(),
            Pos2::new(rect.center().x - tw / 2.0, rect.center().y - th / 2.0),
            &l,
            None,
        );
    }
    resp
}

/// The browser's own tick box (the page's `input[type=checkbox]` is not skinned): 13 px, white with
/// a grey border, or the accent blue with a white tick.
pub fn tick_box(ui: &mut Ui, at: Rect, on: bool) {
    let p = ui.painter();
    let r = Rect::from_center_size(at.center(), vec2(13.0, 13.0));
    if on {
        p.rect_filled(r, radius(2.0), TICK_ON);
        let s = Stroke::new(2.0, Color32::WHITE);
        p.line_segment(
            [
                Pos2::new(r.left() + 3.0, r.top() + 6.5),
                Pos2::new(r.left() + 5.5, r.top() + 9.0),
            ],
            s,
        );
        p.line_segment(
            [
                Pos2::new(r.left() + 5.5, r.top() + 9.0),
                Pos2::new(r.left() + 10.0, r.top() + 4.0),
            ],
            s,
        );
    } else {
        p.rect(
            r,
            radius(2.0),
            Color32::WHITE,
            Stroke::new(1.0, TICK_BORDER),
            StrokeKind::Inside,
        );
    }
}

/// A tick box that is a whole control: the 13 px box, `gap`, and the label in the line box of
/// `size`. One node with one name (`<label><input>text</label>`). `row_h` is the height of the row.
pub fn tick_row(
    ui: &mut Ui,
    checked: &mut bool,
    label: &str,
    size: f32,
    gap: f32,
    row_h: f32,
) -> Response {
    let host = TextHost::of(ui.ctx());
    let l = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        size,
        size,
        TEXT,
        None,
        TAlign::Start,
    );
    let (tw, _) = l.size();
    let (rect, mut resp) =
        ui.allocate_exact_size(vec2(13.0 + gap + tw.ceil(), row_h), Sense::click());
    if resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let on = *checked;
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, label));
    if ui.is_rect_visible(rect) {
        let box_at = Rect::from_min_size(
            Pos2::new(rect.left(), rect.center().y - 6.5),
            vec2(13.0, 13.0),
        );
        tick_box(ui, box_at, on);
        host.paint(
            ui.painter(),
            Pos2::new(rect.left() + 13.0 + gap, rect.center().y - size / 2.0),
            &l,
            None,
        );
    }
    resp
}

// ---- tables -----------------------------------------------------------------------------------

/// `th, td { padding: 0.5rem }`.
pub const CELL_PAD: f32 = 10.0;
/// A `th` row: 14.4 px type, 10 px padding, the 1 px rule.
pub const HEAD_H: f32 = 35.5;

/// Splits `total` into column widths by `shares`.
pub fn widths(total: f32, shares: &[f32]) -> Vec<f32> {
    let sum: f32 = shares.iter().sum();
    shares.iter().map(|s| (total * s / sum).floor()).collect()
}

/// The head of a table: upper-case 14.4 px bold labels in `--muted`, the rule under them.
pub fn head_row(ui: &mut Ui, cols: &[f32], heads: &[&str]) {
    let total: f32 = cols.iter().sum();
    let (rect, _) = ui.allocate_exact_size(vec2(total, HEAD_H), Sense::hover());
    let mut x = rect.left();
    for (w, h) in cols.iter().zip(heads) {
        if !h.is_empty() {
            let cell = Rect::from_min_size(
                Pos2::new(x + CELL_PAD, rect.top()),
                vec2(w - 2.0 * CELL_PAD, HEAD_H - 1.0),
            );
            let mut c = ui.new_child(
                UiBuilder::new()
                    .id_salt(("pa-admin/th", *h))
                    .max_rect(cell)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            caps(&mut c, h, 14.4, DIM, 0.6, true);
        }
        x += w;
    }
    rule(ui, rect);
}

fn rule(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.left(), rect.bottom() - 1.0),
            rect.right_bottom(),
        ),
        0.0,
        LINE,
    );
}

/// One body row `h` tall: each column's content is laid out left to right and centred in its cell
/// (`vertical-align: middle`), 6 px between neighbours (an `.act` button's `margin-right`). Returns
/// the response of the row itself (a click on its empty part).
pub fn body_row(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    cols: &[f32],
    h: f32,
    sense: Sense,
    mut cell: impl FnMut(usize, &mut Ui),
) -> Response {
    let total: f32 = cols.iter().sum();
    let (rect, resp) = ui.allocate_exact_size(vec2(total, h), sense);
    if sense != Sense::hover() && resp.hovered() {
        ui.painter().rect_filled(rect, 0.0, INSET);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let id = ui.scope_id().with(&id);
    let mut x = rect.left();
    for (i, w) in cols.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(x + CELL_PAD, rect.top()),
            vec2(w - 2.0 * CELL_PAD, h - 1.0),
        );
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt((id, i))
                .max_rect(r)
                .layout(Layout::left_to_right(Align::Center)),
        );
        c.spacing_mut().item_spacing.x = 6.0;
        cell(i, &mut c);
        x += w;
    }
    rule(ui, rect);
    resp
}

/// A `.badge`: 0.78 rem type, a pill with a 1 px border in the card's surface colour, `--muted` text.
pub fn badge(ui: &mut Ui, label: &str) -> Response {
    const FONT: f32 = 15.6;
    let host = TextHost::of(ui.ctx());
    let l = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        FONT,
        FONT,
        DIM,
        None,
        TAlign::Start,
    );
    let (tw, th) = l.size();
    let (rect, resp) = ui.allocate_exact_size(vec2(tw.ceil() + 22.0, 26.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
    if ui.is_rect_visible(rect) {
        hairline_box(ui.painter(), rect, 16.0, SURFACE);
        host.paint(
            ui.painter(),
            Pos2::new(rect.left() + 11.0, rect.center().y - th / 2.0),
            &l,
            None,
        );
    }
    resp
}

// ---- inputs -----------------------------------------------------------------------------------

/// The page's `input`: 0.9 rem type, padding 0.4 by 0.55 rem, a 2 px border that turns the accent
/// red while it has the focus (`input:focus{outline:none;border-color:var(--accent)}`), so it is not
/// the skin's white ring.
pub const INPUT_FONT: f32 = 18.0;
/// The height of that input: type, padding and border.
pub const INPUT_H: f32 = INPUT_FONT + 16.0 + 4.0;

/// What a text input is called and how it behaves.
#[derive(Debug, Clone, Copy, Default)]
pub struct InputSpec<'a> {
    /// The placeholder (`::placeholder`, Chromium's own grey).
    pub placeholder: &'a str,
    /// The accessible name; the placeholder when empty.
    pub label: &'a str,
    /// Mask as a password.
    pub password: bool,
    /// `maxlength` in UTF-16 units.
    pub max_utf16: Option<usize>,
    /// A fixed id, so a caller can focus it.
    pub id: Option<egui::Id>,
}

/// Draws one input `width` wide and [`INPUT_H`] tall editing `value`.
pub fn input(ui: &mut Ui, value: &mut String, spec: InputSpec<'_>, width: f32) -> Response {
    let id = spec.id.unwrap_or_else(|| ui.next_auto_id());
    let font = egui::FontId::new(INPUT_FONT, egui::FontFamily::Proportional);
    let row_h = ui.fonts_mut(|f| f.row_height(&font));
    let pad_y = ((INPUT_FONT + 16.0 - row_h) / 2.0).max(0.0);
    let inner_w = (width - 4.0 - 22.0).max(8.0);
    let frame = egui::Frame::new()
        .fill(INSET)
        .corner_radius(radius(0.35 * REM))
        .inner_margin(egui::Margin::symmetric(13, 2));
    let mut prepared = frame.begin(ui);
    let out = {
        let ui = &mut prepared.content_ui;
        ui.set_width(inner_w);
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        ui.vertical(|ui| {
            ui.add_space(pad_y);
            let mut edit = egui::TextEdit::singleline(value)
                .id(id)
                .password(spec.password)
                .frame(egui::Frame::NONE)
                .desired_width(inner_w)
                .font(font)
                .text_color(TEXT);
            if !spec.placeholder.is_empty() {
                // `::placeholder` is Chromium's own grey, not a skin token.
                edit = edit.hint_text(
                    egui::RichText::new(spec.placeholder)
                        .color(Color32::from_rgb(0x75, 0x75, 0x75)),
                );
            }
            if let Some(m) = spec.max_utf16 {
                edit = edit.char_limit(m);
            }
            let r = edit.show(ui);
            ui.add_space(pad_y);
            r
        })
        .inner
    };
    let outer = prepared.end(ui);
    let name = if spec.label.is_empty() {
        spec.placeholder
    } else {
        spec.label
    };
    if !name.is_empty() {
        ui.ctx().accesskit_node_builder(id, |n| n.set_label(name));
    }
    if let Some(m) = spec.max_utf16 {
        pa_kit::truncate_utf16(value, m);
    }
    let r = outer.rect;
    let focused = out.response.has_focus();
    paint_field(ui.painter(), r, 0.35 * REM, focused);
    out.response.response
}

/// The box of an input or a text area: fill, the 2 px border (accent red while focused) and the two
/// bevel strips, over whatever the content drew.
pub fn paint_field(p: &egui::Painter, r: Rect, radius_px: f32, focused: bool) {
    let border = if focused { PRIMARY } else { LINE };
    p.rect_stroke(
        r,
        radius(radius_px),
        Stroke::new(BORDER_WIDTH, border),
        StrokeKind::Inside,
    );
    let inner = r.shrink(BORDER_WIDTH);
    let inset = (radius_px - BORDER_WIDTH).max(0.0) * 0.55;
    let (x0, x1) = (inner.left() + inset, inner.right() - inset);
    p.rect_filled(
        Rect::from_min_max(Pos2::new(x0, inner.top()), Pos2::new(x1, inner.top() + 2.0)),
        0.0,
        BEVEL_TOP,
    );
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(x0, inner.bottom() - 3.0),
            Pos2::new(x1, inner.bottom()),
        ),
        0.0,
        BEVEL_BOTTOM,
    );
}

/// The width of an `.act` button: its label, 0.7 rem each side and the 2 px border.
pub fn act_width(ui: &Ui, label: &str) -> f32 {
    text_width(ui, label, 17.0) + 28.0 + 4.0
}
